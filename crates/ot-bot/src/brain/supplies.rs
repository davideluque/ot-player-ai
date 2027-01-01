//! What the bot has to fight and heal with, and where that lets it hunt.

use super::data::GoalDef;
use super::{banking, pieces, Hunt, MANA_OUT, MANA_SPENT, UNLOAD_PAUSE_SECONDS};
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

    pub(super) fn prepare_hunt(
        &mut self,
        world: &World,
        behavior: &Behavior,
        hunt_share: f64,
        hunt_pace: f64,
        now: f64,
    ) -> Hunt {
        let careful_for = self.behavior.reflexes.flee.as_ref().map_or(0.0, |flee| flee.careful_minutes * 60.0);
        let careful = self.shared.seconds_since_death.is_some_and(|s| s + now < careful_for);
        let stock = self.take_stock(world, behavior, now);
        let kit = stock.kit;
        let (with, hunter) = self.hunter(world, behavior, kit, careful, hunt_share, now);
        // Going along with somebody, it has no plans of its own.
        let own_plans = self.company.with().is_none();
        Hunt { stock, hunter, with, careful, own_plans, hunt_share, hunt_pace }
    }

    pub(super) fn settled(&self, now: f64) -> bool {
        self.in_the_game_since.is_some_and(|at| now - at >= SETTLE_IN_SECONDS)
    }

    pub(super) fn mana_and_wand(&self, world: &World, now: f64) -> (f64, bool) {
        let mana = f64::from(world.stats.mana) / f64::from(world.stats.max_mana.max(1));
        let by_wand = self.settled(now)
            && world.stats.max_mana > 0
            && self.pack.fights_with(world) == Some(ot_data::items::WeaponKind::Wand);
        (mana, by_wand)
    }

    fn take_stock(&mut self, world: &World, behavior: &Behavior, now: f64) -> Stock {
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
        let (mana, by_wand) = self.mana_and_wand(world, now);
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

    fn hunter(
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

    pub(super) fn check_errands(&mut self, world: &World, goals: &[GoalDef], stock: &Stock, now: f64) -> bool {
        let Stock { arrived, kit, .. } = *stock;
        let (settled, stuck) = if now - arrived < SETTLE_IN_SECONDS {
            (Vec::new(), Vec::new())
        } else {
            let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
            shopping::pressing(world, knowledge, &self.pack, &defs.pack, &defs.reflexes, now)
        };
        // With no money on it for what it lacks, there may be some in the bank:
        // a bot that does not know goes and asks.
        let (knowledge, savings) = (&self.shared.knowledge, self.behavior.pack.savings.is_some());
        let bank = world.pos.is_some_and(|here| banking::bank(knowledge, &self.pack.shops, here).is_some());
        let ask_the_bank = !stuck.is_empty() && savings && bank && self.pack.shops.balance().is_none();
        let needy_before = self.needy;
        self.needy = !settled.is_empty() || ask_the_bank;
        // Reasons for a walk to the shops or the bank, if there are any.
        let settled_in = now - arrived >= SETTLE_IN_SECONDS;
        let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
        // A visit under way is finished, deal and goodbye, though the reason
        // for it went with the deal: nobody walks off in the middle of one.
        let at_a_counter = self.at_a_counter;
        self.needy |= at_a_counter && needy_before;
        let errand = if settled_in {
            shopping::first_errand(world, knowledge, &self.pack, &defs.pack, &defs.reflexes, now)
        } else {
            None
        };
        let deposit = settled_in && bank && banking::surplus(&self.pack, world, defs.pack.savings) > 0;
        self.errand = (at_a_counter && self.errand) || errand.is_some();
        let ask = settled_in
            && savings
            && bank
            && self.trip.is_none()
            && self.pack.shops.check_savings(knowledge, world.stats.level);
        self.savings = (at_a_counter && self.savings) || deposit || ask;
        if settled_in {
            // Buying alone would only make it heavier.
            let sells = errand == Some(shopping::Errand::Sell);
            let can = (deposit && self.chooser.ready_for(goals, pieces::Input::Savings, now))
                || (sells && self.chooser.ready_for(goals, pieces::Input::Errand, now));
            if self.unload && !can && !at_a_counter {
                self.unload = false;
                self.unload_again_at = now + UNLOAD_PAUSE_SECONDS;
            } else if !self.unload && can && now >= self.unload_again_at && !self.pack.is_taking() {
                let heavy = defs.pack.loot.as_ref().is_some_and(|loot| !loot.has_room(world));
                self.unload = heavy || self.pack.bag_full(world);
            }
        }
        // Food presses only where nothing mends without it: the rules say.
        self.wont_mend = stuck.contains(&shopping::Errand::Food);
        self.status.kit = match (kit.missing(), stuck.is_empty()) {
            (missing, _) if missing.is_empty() => missing,
            (missing, true) => missing,
            (missing, false) => format!("{missing} (and no money to put it right)"),
        };
        settled_in
    }

    pub(super) fn is_harmless(&mut self, hunter: hunting::Hunter, stock: &Stock, now: f64) -> bool {
        let Stock { kit, mana, .. } = *stock;
        // A wand does nothing at all without mana: no standing off with it then.
        // Unless running gets it nowhere: to fight its way out a few shots are better than none.
        let still = self.dry && !self.reflexes.gets_nowhere(now);
        self.dry = self.spent && mana < if still { MANA_SPENT } else { MANA_OUT };
        let dry = self.dry;
        kit.armed == pack::Armed::Empty || (hunter.bare_handed && self.out_of_its_depth) || dry
    }
}
