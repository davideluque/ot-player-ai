//! What stands in the only way to a hunt and has not struck: many a thrower keeps its
//! distance, and stands there for minutes. The bot fights it for as long as it closes the
//! way, and no longer.

use std::collections::HashMap;

use ot_game::{CreatureKind, Position};

use super::hunting::{self, Hunter};
use crate::knowledge::Knowledge;
use crate::mover::Mover;
use crate::world::{Creature, World};

/// Whether the way is still closed is another search for one: not oftener than this.
const LOOK_SECONDS: f64 = 1.0;
/// With no wound in so long there is no getting past it by force ...
const NO_WOUND_SECONDS: f64 = 20.0;
/// ... nor is it tried again for this long.
const LEFT_SECONDS: f64 = 600.0;
/// One that closes the way again within this time is still the same trouble.
const SAME_SECONDS: f64 = 60.0;

pub struct Eye<'a> {
    pub world: &'a World,
    pub knowledge: &'a Knowledge,
    pub mover: &'a Mover,
    pub hunter: &'a Hunter,
    pub now: f64,
}

#[derive(Default)]
pub struct Clearing {
    /// The last one that closed the way, and whether it does so now.
    last: Option<Closes>,
    closed: bool,
    look_at: f64,
    /// Those it got nowhere with, and until when it leaves them alone.
    left: HashMap<u32, f64>,
}

#[derive(Clone, Copy)]
struct Closes {
    id: u32,
    /// Where the bot was walking, and how near.
    to: (Position, u32),
    seen_at: f64,
    /// Its health then, and since when that has not become less.
    health: u8,
    since: f64,
}

impl Clearing {
    /// The monster to fight for the way, if there is one. `ours` are the players that go
    /// with the bot: with anybody else in sight it leaves the monster to them.
    pub fn tick(&mut self, eye: &Eye, ours: impl Fn(&str) -> bool) -> Option<u32> {
        let Eye { world, now, .. } = *eye;
        let here = world.pos?;
        let mut players = world.visible_creatures().filter(|c| c.kind == CreatureKind::Player && c.pos.z == here.z);
        if players.any(|c| c.id != world.player_id && !ours(&c.name)) {
            self.closed = false;
            return None;
        }
        let fought = self.last.filter(|_| self.closed);
        if now < self.look_at {
            return fought.map(|last| last.id);
        }
        let to = fought.map(|last| last.to).or(eye.mover.held_up())?;
        self.look_at = now + LOOK_SECONDS;
        self.closed = false;
        self.left.retain(|_, until| now < *until);
        let foe = world.creatures.get(&eye.mover.who_closes(world, to)?)?;
        let (id, health) = (foe.id, foe.health_percent);
        let no_wound = |last: &Closes| last.id == id && health >= last.health && now - last.seen_at < SAME_SECONDS;
        let since = self.last.filter(no_wound).map_or(now, |last| last.since);
        if now - since > NO_WOUND_SECONDS {
            self.left.insert(id, now + LEFT_SECONDS);
        }
        if self.left.contains_key(&id) || !is_up_to(eye, foe) {
            return None;
        }
        self.last = Some(Closes { id, to, seen_at: now, health, since });
        self.closed = true;
        Some(id)
    }

    pub fn forget(&mut self) {
        self.closed = false;
    }
}

/// Whether the bot takes on this one together with all that bite around it.
fn is_up_to(eye: &Eye, foe: &Creature) -> bool {
    let bites = |c: &Creature| eye.knowledge.beast(&c.name).is_none_or(|beast| beast.worst_hit > 0);
    let around = eye
        .world
        .visible_creatures()
        .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == foe.pos.z && c.health_percent > 0 && bites(c));
    let names: Vec<&str> = around.map(|c| c.name.as_str()).collect();
    bites(foe) && !eye.knowledge.is_safe(foe.pos) && hunting::takes_on_all(eye.knowledge, &names, eye.hunter)
}
