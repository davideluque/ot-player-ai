//! What stands in the only way and has not struck: many a thrower keeps its
//! distance, and stands there for minutes. The bot fights it for as long as it closes the
//! way, and no longer. A harmless animal only when making way for it was no use.

use ot_game::{CreatureKind, Position};

use super::hunting::{self, Hunter};
use crate::knowledge::Knowledge;
use crate::mover::Mover;
use crate::world::{Creature, World};

/// Whether the way is still closed is another search for one: not oftener than this.
const LOOK_SECONDS: f64 = 1.0;
/// So many looks at one way that is closed, whoever stands there by turns, and there is no
/// getting through by force ...
const LOOKS: u32 = 120;
/// ... nor is it tried again for this long.
const LEFT_SECONDS: f64 = 600.0;
/// Ends of the way as near to each other as this belong to the same one.
const SAME_WAY_TILES: u32 = 8;

pub struct Eye<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub mover: &'a Mover,
    pub hunter: &'a Hunter,
    pub now: f64,
}

#[derive(Default)]
pub struct Clearing {
    /// Who closes the way now, where the bot was walking, and how near.
    closes: Option<(u32, (Position, u32))>,
    look_at: f64,
    /// The way it last fought for: where to, how many looks long, and when it last did.
    way: Option<(Position, u32, f64)>,
}

impl Clearing {
    /// The monster to fight for the way, if there is one. `ours` are the players that go
    /// with the bot: with anybody else in sight it leaves the monster to them. (A summoned
    /// one whose owner is out of sight looks like any other.)
    pub fn tick(&mut self, eye: &Eye, ours: impl Fn(&str) -> bool) -> Option<u32> {
        let Eye { world, now, .. } = *eye;
        let here = world.pos?;
        let mut players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.pos.z == here.z);
        if players.any(|c| c.id != world.player_id && !ours(&c.name)) {
            self.closes = None;
            return None;
        }
        if now < self.look_at {
            return self.closes.map(|(id, _)| id);
        }
        let to = self.closes.take().map(|(_, to)| to).or(eye.mover.held_up())?;
        self.look_at = now + LOOK_SECONDS;
        let same = |at: Position| at.z == to.0.z && at.distance(to.0) <= SAME_WAY_TILES;
        let way = self.way.filter(|(at, _, last)| same(*at) && now - last < LEFT_SECONDS);
        let (at, looks, _) = way.unwrap_or((to.0, 0, now));
        let foe = world.creatures.get(&eye.mover.who_closes(world, to)?)?;
        if looks >= LOOKS || !is_up_to(eye, foe) {
            return None;
        }
        self.way = Some((at, looks + 1, now));
        self.closes = Some((foe.id, to));
        Some(foe.id)
    }

    pub fn forget(&mut self) {
        self.closes = None;
    }
}

/// Whether the bot takes on this one together with all that bite around it.
fn is_up_to(eye: &Eye, foe: &Creature) -> bool {
    let bites = |c: &Creature| eye.knowledge.beast(&c.name).is_none_or(|beast| beast.worst_hit > 0);
    let around = eye
        .world
        .visible_creatures()
        .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == foe.pos.z && c.health_percent > 0 && bites(c));
    let mut names: Vec<&str> = around.map(|c| c.name.as_str()).collect();
    names.sort_unstable();
    (bites(foe) || eye.mover.made_way_in_vain(foe.pos, eye.now))
        && !eye.knowledge.is_safe(foe.pos)
        && (names.is_empty() || hunting::takes_on_all(eye.knowledge, &names, eye.hunter))
}
