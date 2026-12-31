//! What a killer does before and after. It is in no hurry: somebody who is not alone it
//! follows for a while and strikes when nobody is left who could help, or it lets them go.
//! And once the server has marked it for a fight, it keeps out of everybody's sight until
//! the mark is gone. A few feel so strong that they hunt on with it.

use super::temperament::{People, Temperament};
use crate::knowledge::Knowledge;
use crate::mover::{MoveState, Mover};
use crate::rng::Rng;
use crate::world::{Creature, World};
use ot_game::{CreatureKind, Position};

/// It keeps about this far behind whom it follows: near enough to see them.
const BEHIND_TILES: u32 = 5;
/// Whoever has been out of its sight for this long has got away.
const LOST_SECONDS: f64 = 15.0;
/// Kept from it for longer than this, it has other things on its mind.
const KEPT_SECONDS: f64 = 60.0;
/// Nor does it follow the same one again for this long.
const LET_GO_SECONDS: f64 = 1800.0;
/// It looks this far for a quiet place.
const QUIET_TILES: u32 = 30;
/// It looks for a better place to hide this often while somebody sees it.
const HIDE_SECONDS: f64 = 4.0;
/// A skull alone only keeps it in hiding for so long.
const HIDES_AT_MOST_SECONDS: f64 = 1500.0;

/// Somebody it has its eye on.
#[derive(Clone, Debug, PartialEq)]
struct After {
    id: u32,
    name: String,
    until: f64,
    seen_at: f64,
    last: Position,
    /// When it last had time for them.
    looked_at: f64,
}

/// While the server's mark is on it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Marked {
    since: f64,
    /// It feels strong enough to hunt on.
    cares: bool,
    /// Where it is going to hide was chosen then.
    chose_at: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prowl {
    after: Option<After>,
    /// Whom it has let go, and until when.
    let_go: Vec<(String, f64)>,
    marked: Option<Marked>,
}

/// What it does about the players in sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// Goes on with what it was doing.
    Nothing,
    Follows,
    Strikes(u32),
}

/// The players of this floor that are in sight, but for the bot itself.
fn others(world: &World, here: Position) -> impl Iterator<Item = &Creature> {
    let me = world.player_id;
    world.visible_creatures().filter(move |c| c.kind == CreatureKind::Player && c.id != me && c.pos.z == here.z)
}

impl Prowl {
    /// Looks for somebody to go for, or goes on after the one it has chosen. `suits` says
    /// whom it may and can take on.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        world: &World,
        knowledge: &Knowledge,
        temper: &Temperament,
        suits: impl Fn(&Creature) -> bool,
        people: &mut People,
        mover: &mut Mover,
        rng: &mut Rng,
        now: f64,
    ) -> Move {
        let Some(here) = world.pos.filter(|here| !knowledge.is_safe(*here)) else {
            self.forget(mover);
            return Move::Nothing;
        };
        self.let_go.retain(|(_, until)| now < *until);
        let open = |c: &&Creature| !knowledge.is_safe(c.pos) && c.health_percent > 0;
        if self.after.is_none() {
            let new = |c: &&Creature| !self.let_go.iter().any(|(name, _)| *name == c.name);
            let nearest = others(world, here).filter(open).filter(new).filter(|c| suits(c));
            let Some(one) = nearest.min_by_key(|c| (c.pos.distance(here), c.id)) else { return Move::Nothing };
            let in_company = others(world, here).count() > 1;
            if in_company && temper.follows <= 0.0 {
                return Move::Nothing;
            }
            let until = now + temper.follows * 60.0 * rng.range(0.5, 1.5);
            self.after =
                Some(After { id: one.id, name: one.name.clone(), until, seen_at: now, last: one.pos, looked_at: now });
            if in_company {
                people.tell_for_good(format!("keeps an eye on {}, who is not alone", one.name), now);
            }
        }
        let Some(after) = self.after.as_mut() else { return Move::Nothing };
        let seen = others(world, here).find(|c| c.name == after.name);
        if let Some(one) = seen {
            (after.id, after.seen_at, after.last) = (one.id, now, one.pos);
        }
        let alone = seen.is_some() && others(world, here).count() == 1;
        let kept = now - std::mem::replace(&mut after.looked_at, now) > KEPT_SECONDS;
        let gives_up = match seen {
            _ if kept => Some("other things came first"),
            _ if world.dead_creature(after.id).is_some() => Some("they are dead"),
            Some(one) if knowledge.is_safe(one.pos) => Some("they are safe"),
            Some(one) if !suits(one) => Some("no easy win any more"),
            None if now - after.seen_at > LOST_SECONDS => Some("lost sight of them"),
            _ if !alone && now >= after.until => Some("they are never alone"),
            _ => None,
        };
        if let Some(why) = gives_up {
            people.tell_for_good(format!("lets {} go: {why}", after.name), now);
            self.let_go.push((after.name.clone(), now + LET_GO_SECONDS));
            self.after = None;
            mover.stop();
            return Move::Nothing;
        }
        if let Some(one) = seen.filter(|_| alone) {
            return Move::Strikes(one.id);
        }
        // Out of sight, it goes to where it saw them last.
        let near = if seen.is_some() { BEHIND_TILES } else { 1 };
        let there = after.last.distance(here) <= near;
        let on_its_way = *mover.state() == MoveState::Moving
            && mover.goal().is_some_and(|goal| goal.z == after.last.z && goal.distance(after.last) <= 2);
        if there && seen.is_some() {
            mover.stop();
        } else if !there && !on_its_way {
            mover.go(after.last, near.min(BEHIND_TILES - 1), now);
        }
        Move::Follows
    }

    /// Whom it follows is no longer its business.
    pub fn forget(&mut self, mover: &mut Mover) {
        if self.after.take().is_some() {
            mover.stop();
        }
    }

    /// Whether it follows somebody until they are alone, or hides until the mark is gone: it
    /// takes its time on purpose.
    pub fn lies_in_wait(&self) -> bool {
        self.after.is_some() || self.marked.as_ref().is_some_and(|marked| marked.cares)
    }

    /// It has gone for them.
    pub fn has_struck(&mut self) {
        self.after = None;
    }

    /// Whether it keeps out of sight now. `is_marked`: the server still holds a fight with
    /// a player against it.
    pub fn hides(
        &mut self,
        is_marked: bool,
        blocked: bool,
        temper: &Temperament,
        people: &mut People,
        rng: &mut Rng,
        now: f64,
    ) -> bool {
        if !is_marked && !blocked {
            if self.marked.take().is_some_and(|marked| marked.cares) {
                people.tell_for_good("comes out again: the mark is gone", now);
            }
            return false;
        }
        let marked = *self.marked.get_or_insert_with(|| {
            let cares = !rng.chance(temper.hunts_marked);
            let does = if cares { "keeps out of sight" } else { "hunts on" };
            people.tell_for_good(format!("{does} with the mark of a fight on them"), now);
            Marked { since: now, cares, chose_at: None }
        });
        marked.cares && (blocked || now - marked.since < HIDES_AT_MOST_SECONDS)
    }

    pub(super) fn stops_hunting(&mut self) {
        if let Some(marked) = &mut self.marked {
            marked.cares = true;
        }
    }

    /// Goes where nobody sees it, and stays there. From those it hunts with (`ours`) it has
    /// nothing to hide.
    pub fn hide(
        &mut self,
        world: &World,
        knowledge: &Knowledge,
        ours: impl Fn(&str) -> bool,
        mover: &mut Mover,
        rng: &mut Rng,
        now: f64,
    ) {
        self.forget(mover);
        let (Some(here), Some(marked)) = (world.pos, self.marked.as_mut()) else { return };
        let strangers = others(world, here).filter(|c| !ours(&c.name));
        let seen_by = strangers.min_by_key(|c| c.pos.distance(here)).map(|c| c.pos);
        let seen_by = seen_by.or_else(|| {
            if !super::duel::shut_out(world) {
                return None;
            }
            world
                .visible_creatures()
                .filter(|c| c.kind == CreatureKind::Monster && c.pos.z == here.z && c.health_percent > 0)
                .min_by_key(|c| (c.pos.distance(here), c.id))
                .map(|c| c.pos)
        });
        // Where monsters live is no place to wait either.
        if seen_by.is_none() && !knowledge.is_wild(here) {
            if *mover.state() == MoveState::Moving {
                mover.stop();
            }
            return;
        }
        let walks = *mover.state() == MoveState::Moving;
        let stale = marked.chose_at.is_none_or(|at| now - at > HIDE_SECONDS);
        if stale && (!walks || seen_by.is_some()) {
            marked.chose_at = Some(now);
            let quiet = |rng: &mut Rng| {
                let spots = (0..12).filter_map(|_| knowledge.roam_point(here, QUIET_TILES, rng));
                spots.filter(|p| !knowledge.is_wild(*p)).min_by_key(|p| p.distance(here))
            };
            let to = match seen_by {
                Some(them) => super::duel::way_out(world, knowledge, here, them, rng),
                None => quiet(rng),
            };
            if let Some(to) = to {
                mover.go(to, 0, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::hunting::tests::{scene, ANA, BRUNO};

    struct Stage {
        world: World,
        knowledge: Knowledge,
        temper: Temperament,
        prowl: Prowl,
        people: People,
        mover: Mover,
        rng: Rng,
    }

    impl Stage {
        fn new(who: &[(u32, &str, u16, u16, u8)]) -> Stage {
            let (world, knowledge) = scene(who);
            let mover = Mover::new(std::rc::Rc::new(scene(&[]).1));
            let temper = Temperament { attacks: true, follows: 4.0, hunts_marked: 0.0, ..Temperament::neutral() };
            let (prowl, people) = (Prowl::default(), People::default());
            Stage { world, knowledge, temper, prowl, people, mover, rng: Rng::seeded(3) }
        }

        fn at(&mut self, now: f64, suits: impl Fn(&Creature) -> bool) -> Move {
            let Stage { world, knowledge, temper, prowl, people, mover, rng } = self;
            prowl.tick(world, knowledge, temper, suits, people, mover, rng, now)
        }
    }

    const ANA_NEAR: (u32, &str, u16, u16, u8) = (ANA, "Ana", 103, 100, 100);
    const BRUNO_NEAR: (u32, &str, u16, u16, u8) = (BRUNO, "Bruno", 97, 100, 100);

    #[test]
    fn it_strikes_at_somebody_alone_whom_it_may_attack() {
        let mut stage = Stage::new(&[ANA_NEAR]);
        assert_eq!(stage.at(1.0, |c| c.name != "Ana"), Move::Nothing, "a real player, with the switch off");
        assert_eq!(stage.at(2.0, |_| true), Move::Strikes(ANA));
    }

    #[test]
    fn with_a_witness_it_waits_and_strikes_once_they_are_gone() {
        let mut stage = Stage::new(&[ANA_NEAR, BRUNO_NEAR]);
        let ana = |c: &Creature| c.name == "Ana";
        assert_eq!((stage.at(1.0, ana), stage.at(50.0, ana)), (Move::Follows, Move::Follows));
        stage.world.creatures.remove(&BRUNO);
        assert_eq!(stage.at(100.0, ana), Move::Strikes(ANA));
        // But not when it has had other things to do for minutes.
        let mut stage = Stage::new(&[ANA_NEAR, BRUNO_NEAR]);
        assert_eq!(stage.at(1.0, ana), Move::Follows);
        stage.world.creatures.remove(&BRUNO);
        assert_eq!((stage.at(100.0, ana), stage.at(101.0, ana)), (Move::Nothing, Move::Nothing));
    }

    #[test]
    fn it_does_not_wait_for_ever_and_not_again_soon() {
        let mut stage = Stage::new(&[ANA_NEAR, BRUNO_NEAR]);
        let ana = |c: &Creature| c.name == "Ana";
        assert_eq!(stage.at(1.0, ana), Move::Follows);
        let follows = (1..20).filter(|i| stage.at(f64::from(i * 25), ana) == Move::Follows).count();
        assert!((4..=14).contains(&follows), "two to six minutes: {follows}");
        stage.world.creatures.remove(&BRUNO);
        assert_eq!(stage.at(600.0, ana), Move::Nothing, "it has let her go");
        assert_eq!(stage.at(500.0 + LET_GO_SECONDS, ana), Move::Strikes(ANA));
        // One without that patience does not begin to follow at all.
        let mut stage = Stage::new(&[ANA_NEAR, BRUNO_NEAR]);
        stage.temper.follows = 0.0;
        assert_eq!(stage.at(1.0, ana), Move::Nothing);
    }

    #[test]
    fn it_goes_after_her_while_she_walks_off_and_gives_up_when_she_is_gone() {
        let mut stage = Stage::new(&[ANA_NEAR, BRUNO_NEAR]);
        let ana = |c: &Creature| c.name == "Ana";
        assert_eq!(stage.at(1.0, ana), Move::Follows);
        assert_eq!(stage.mover.goal(), None, "near enough");
        let far = Position::new(107, 100, 7);
        stage.world.creatures.get_mut(&ANA).unwrap().pos = far;
        assert_eq!((stage.at(2.0, ana), stage.mover.goal()), (Move::Follows, Some(far)));
        stage.world.creatures.remove(&ANA);
        assert_eq!((stage.at(10.0, ana), stage.at(20.0, ana)), (Move::Follows, Move::Nothing));
    }

    #[test]
    fn marked_it_goes_out_of_sight_of_strangers_but_not_of_those_it_hunts_with() {
        let looks_for_a_place = |ours: bool| {
            let mut stage = Stage::new(&[ANA_NEAR]);
            let temper = Temperament { hunts_marked: 0.0, ..stage.temper.clone() };
            assert!(stage.prowl.hides(true, false, &temper, &mut stage.people, &mut stage.rng, 1.0));
            stage.prowl.hide(&stage.world, &stage.knowledge, |_| ours, &mut stage.mover, &mut stage.rng, 1.0);
            stage.prowl.marked.unwrap().chose_at.is_some()
        };
        assert!(looks_for_a_place(false) && !looks_for_a_place(true));
    }

    #[test]
    fn marked_it_keeps_out_of_sight_until_the_mark_is_gone() {
        let mut stage = Stage::new(&[]);
        let mut hides = |hunts_marked: f64, is_marked: bool, now: f64| {
            let temper = Temperament { hunts_marked, ..stage.temper.clone() };
            stage.prowl.hides(is_marked, false, &temper, &mut stage.people, &mut stage.rng, now)
        };
        assert!(!hides(0.0, false, 0.0) && hides(0.0, true, 1.0) && hides(0.0, true, 900.0));
        assert!(!hides(0.0, true, 2.0 + HIDES_AT_MOST_SECONDS), "but not for ever");
        assert!(!hides(0.0, false, 3000.0));
        assert!(!hides(1.0, true, 3001.0) && !hides(0.0, true, 3002.0), "it made up its mind to hunt on");
    }
}
