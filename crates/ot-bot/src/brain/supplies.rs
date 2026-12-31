//! What the bot has to fight and heal with, and where that lets it hunt.

use super::{hunting, pack, reflexes, shopping, spent, tree, Behavior, Brain, World, SETTLE_IN_SECONDS};
use ot_game::rules::FightsWith;
use ot_game::Deed;

/// With this many spears left, or fewer, a bot is as good as bare-handed.
const LAST_THROWS: u32 = 1;

pub(super) struct Stock {
    pub(super) arrived: f64,
    pub(super) kit: pack::Kit,
    pub(super) mana: f64,
    pub(super) by_wand: bool,
    pub(super) keeps_mana: Option<u32>,
}

impl Brain {
    pub(super) fn see_to_gear(&mut self, world: &World, now: f64, out: &mut Vec<Deed>) {
        if let Some((new, old)) = self.pack.dressed.take() {
            let name = |item: u16| world.items().name(item).to_string();
            let instead = old.map_or(String::new(), |old| format!(" instead of its {}", name(old)));
            self.shared
                .people
                .borrow_mut()
                .tell_for_good(format!("puts on better equipment: {}{instead}", name(new)), now);
        }
        // What it wears is seen to in town, not on a hunt.
        let in_town = self.trip.is_none();
        if let Some(dressed) =
            self.dresser.tick(world, &self.shared.name, &self.shared.figure, &self.shared.wardrobe, in_town, now, out)
        {
            self.shared.people.borrow_mut().tell(dressed, now);
        }
    }

    pub(super) fn take_stock(&mut self, world: &World, behavior: &Behavior, now: f64) -> Stock {
        // Just arrived, the bot has not yet seen all it has on it: nothing is
        // called missing before that.
        let arrived = *self.in_the_game_since.get_or_insert(now);
        let kit = if now - arrived < SETTLE_IN_SECONDS {
            pack::Kit { bag: true, armed: pack::Armed::Ready, food: 1, archer: false }
        } else {
            if let Some(loot) = &behavior.pack.loot {
                self.pack.count_sales(loot, world, &self.shared.knowledge);
            }
            self.pack.kit(world, &self.shared.knowledge)
        };
        // Mana is to a wand what arrows are to a bow, and what a mage heals itself
        // with besides. One that is down to its last goes home, and stays there
        // until it is as good as back: not out again for every drop that returns.
        let mana = f64::from(world.stats.mana) / f64::from(world.stats.max_mana.max(1));
        let by_wand = now - arrived >= SETTLE_IN_SECONDS
            && world.stats.max_mana > 0
            && self.pack.fights_with(world) == Some(ot_data::items::WeaponKind::Wand);
        // On a hunt it drinks against that, as long as it has something to drink.
        let on_a_hunt =
            self.hunting_ground().is_some() && !self.shared.knowledge.is_safe(world.pos.unwrap_or_default());
        let keeps_mana = (by_wand && on_a_hunt).then(|| {
            let (defs, around) = (&self.behavior.reflexes, (world, &*self.shared.knowledge));
            self.reflexes.keeps_mana(defs, around, self.pack.vocation(), self.pack.at_hand(world), now)
        });
        let keeps_mana = keeps_mana.flatten();
        // Waiting brings nothing back to one with nothing to eat and no money for
        // food: such a bot hunts on with the mana it has, for the gold that feeds it.
        if now - arrived >= SETTLE_IN_SECONDS {
            self.drained = spent(self.drained, by_wand && (self.drained || keeps_mana.is_none()), mana);
        }
        self.spent = self.drained && by_wand && !self.wont_mend;
        // Who has nothing to heal with and has lost blood: home. Not when waiting there
        // mends nothing either.
        self.bare = self.reflexes.has_nothing_left(
            &self.behavior.reflexes,
            world,
            self.pack.vocation(),
            self.pack.at_hand(world),
        ) && reflexes::health_share(world) < tree::BARE_SHARE
            && !self.wont_mend;
        Stock { arrived, kit, mana, by_wand, keeps_mana }
    }

    pub(super) fn hunter(
        &mut self,
        world: &World,
        behavior: &Behavior,
        kit: pack::Kit,
        careful: bool,
        hunt_share: f64,
        now: f64,
    ) -> (Option<FightsWith>, hunting::Hunter) {
        // Health that is not coming back is all the health there is: in tenths, so
        // that every scratch does not mean thinking the hunting grounds over.
        let tenth = (world.stats.max_health / 10).max(1);
        let lasting = if self.wont_mend { world.stats.health / tenth * tenth } else { world.stats.max_health };
        let level = u32::from(world.stats.level);
        let with = world.rules.characters.fights_with(self.pack.vocation());
        let style = with.unwrap_or(ot_game::rules::FightsWith::Melee);
        let hunter = hunting::Hunter {
            max_health: lasting,
            level: if self.wont_mend { 0 } else { level },
            with: style,
            party: 1,
            supported: false,
            courage: self.behavior.courage,
            daring: self.daring && self.trip.is_some(),
            brave: self.personality.brave,
            died_at: self.shared.death_place.filter(|_| careful),
            pushy: self.temper.takes_monsters,
            // The last spear may break with the next throw: whoever is down to
            // it goes only where fists would do as well.
            bare_handed: kit.armed == pack::Armed::Not
                || self.pack.throws_left(world).is_some_and(|left| left <= LAST_THROWS),
            spent: self.spent,
            turn_seconds: world.rules.fights.turn_seconds,
            hits_harder: world.rules.fights.hits_harder,
            helped_by: 0.0,
            hunt_cut: hunting::armed_cut(world.rules, style, level, lasting),
            hunt_minutes: behavior.hunt_minutes,
            walk_cost: hunting::walk_cost(world.rules.walking, level, behavior.hunt_minutes),
            wants_gold: hunting::wants_gold(
                shopping::gold(world, self.pack.carried(world)).saturating_add(self.savings().unwrap_or(0)),
                self.personality.greedy,
                level,
            ),
        };
        // With others, it plans for all of them.
        self.tell_the_others(world, &kit, hunt_share > 0.0, hunter.hunt_damage(), now);
        let hunter = self.shared.bands.borrow().together(self.shared.owner, hunter);
        (with, hunter)
    }
}
