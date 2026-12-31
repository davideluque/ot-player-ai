//! Needs become goals here: score every goal, pick the best, and stay with it long
//! enough to matter.
//!
//! `score = weight × product of factors`, each factor between 0 and 1. A zero vetoes.
//! Goals sit in bands; a higher band always wins. Inside a band the running goal keeps
//! going unless a challenger is clearly better for several evaluations in a row.

use super::data::GoalDef;
use super::pieces::Mind;
use super::{needs, pack, pieces, shopping, supplies, Brain, Hunt, Needs, Story, World, EVALUATE_EVERY, MANA_BACK};
use crate::rng::Rng;
use ot_game::Deed;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    Casual,
    Important,
    Urgent,
}

impl Band {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "casual" => Some(Band::Casual),
            "important" => Some(Band::Important),
            "urgent" => Some(Band::Urgent),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Band::Casual => "casual",
            Band::Important => "important",
            Band::Urgent => "urgent",
        }
    }
}

/// How much better a challenger must score than the running goal.
pub const COMMITMENT_BONUS: f64 = 1.2;
/// For how many evaluations in a row it must stay ahead.
pub const CHALLENGER_LEADS: u32 = 3;
/// A fresh choice is random among goals scoring at least this share of the best.
pub const NEAR_TIE: f64 = 0.85;
/// A goal whose plan failed is not tried again for this long.
pub const FAILURE_REST_SECONDS: f64 = 8.0;

/// One goal's score at one evaluation, with everything that went into it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreLine {
    pub goal: String,
    pub band: String,
    pub score: f64,
    pub factors: Vec<(String, f64)>,
    /// Why the score is zero, when something other than a factor made it so.
    pub note: String,
}

fn score(goal: &GoalDef, mind: &Mind, resting_until: f64) -> ScoreLine {
    let mut line = ScoreLine { goal: goal.name.clone(), band: goal.band.name().into(), ..ScoreLine::default() };
    if mind.now < resting_until {
        line.note = format!("not again for {:.0} s", resting_until - mind.now);
        return line;
    }
    line.score = goal.weight;
    for c in &goal.score {
        let factor = c.floor + (1.0 - c.floor) * c.curve.apply(c.input.value(mind));
        line.score *= factor;
        line.factors.push((c.name.clone(), factor));
    }
    line
}

fn describe(line: &ScoreLine) -> String {
    let factors: Vec<String> = line.factors.iter().map(|(k, v)| format!("{k} {v:.2}")).collect();
    format!("{} {:.2} ({})", line.goal, line.score, factors.join(" × "))
}

#[derive(Default)]
pub struct Chooser {
    pub current: Option<usize>,
    since: f64,
    challenger: Option<(usize, u32)>,
    /// Per goal: not to be chosen before this time (after a failure, or its cooldown).
    resting_until: Vec<f64>,
    pub last: Vec<ScoreLine>,
    pub reason: String,
}

impl Chooser {
    pub fn new(goal_count: usize) -> Self {
        Self { resting_until: vec![f64::NEG_INFINITY; goal_count], ..Self::default() }
    }

    /// A fresh chooser for reloaded goals that remembers, by goal name, which of them
    /// are resting.
    pub fn carried_over(&self, old: &[GoalDef], new: &[GoalDef]) -> Chooser {
        let mut next = Chooser::new(new.len());
        for (i, goal) in new.iter().enumerate() {
            if let Some(j) = old.iter().position(|g| g.name == goal.name) {
                next.resting_until[i] = self.resting_until[j];
            }
        }
        next
    }

    /// Scores every goal. Returns `Some(new choice)` when the running goal changed;
    /// the caller then resets the old plan.
    pub fn evaluate(&mut self, goals: &[GoalDef], mind: &Mind, rng: &mut Rng) -> Option<Option<usize>> {
        let now = mind.now;
        self.last = goals.iter().zip(&self.resting_until).map(|(g, rest)| score(g, mind, *rest)).collect();
        let top_band = goals.iter().zip(&self.last).filter(|(_, l)| l.score > 0.0).map(|(g, _)| g.band).max();
        let Some(top_band) = top_band else {
            let changed = self.current.take().is_some();
            self.challenger = None;
            self.reason = "nothing is worth doing right now".into();
            return changed.then_some(None);
        };
        let candidates: Vec<usize> =
            (0..goals.len()).filter(|i| goals[*i].band == top_band && self.last[*i].score > 0.0).collect();
        let best = *candidates.iter().max_by(|a, b| self.last[**a].score.total_cmp(&self.last[**b].score)).unwrap();

        let Some(cur) = self.current else {
            let chosen = self.pick_fresh(&candidates, rng);
            return Some(self.switch(chosen, String::new(), now));
        };
        let cur_score = self.last[cur].score;
        if cur_score <= 0.0 {
            let chosen = self.pick_fresh(&candidates, rng);
            return Some(self.switch(chosen, format!("{} no longer applies; ", goals[cur].name), now));
        }
        if goals[cur].band < top_band {
            return Some(self.switch(
                best,
                format!("{} matters more than {}; ", top_band.name(), goals[cur].name),
                now,
            ));
        }
        if best == cur
            || now - self.since < goals[cur].min_seconds
            || self.last[best].score <= cur_score * COMMITMENT_BONUS
        {
            self.challenger = None;
            return None;
        }
        let leads = match self.challenger {
            Some((who, n)) if who == best => n + 1,
            _ => 1,
        };
        if leads < CHALLENGER_LEADS {
            self.challenger = Some((best, leads));
            return None;
        }
        let why = format!("it stayed clearly ahead of {}; ", describe(&self.last[cur]));
        Some(self.switch(best, why, now))
    }

    /// Weighted-random among the goals close to the best, so bots do not all do the same.
    fn pick_fresh(&self, candidates: &[usize], rng: &mut Rng) -> usize {
        let best = candidates.iter().map(|i| self.last[*i].score).fold(0.0, f64::max);
        let close: Vec<usize> = candidates.iter().copied().filter(|i| self.last[*i].score >= best * NEAR_TIE).collect();
        let total: f64 = close.iter().map(|i| self.last[*i].score).sum();
        let mut roll = rng.unit() * total;
        for i in &close {
            roll -= self.last[*i].score;
            if roll <= 0.0 {
                return *i;
            }
        }
        *close.last().unwrap()
    }

    fn switch(&mut self, chosen: usize, why: String, now: f64) -> Option<usize> {
        let others: Vec<String> = self
            .last
            .iter()
            .enumerate()
            .filter(|(i, l)| *i != chosen && l.score > 0.0)
            .map(|(_, l)| format!("{} {:.2}", l.goal, l.score))
            .collect();
        let over = if others.is_empty() { String::new() } else { format!(" over {}", others.join(", ")) };
        self.reason = format!("{why}chose {}{over}", describe(&self.last[chosen]));
        self.current = Some(chosen);
        self.since = now;
        self.challenger = None;
        Some(chosen)
    }

    /// When it turned to what it is at now.
    pub fn since(&self) -> f64 {
        self.since
    }

    #[cfg(test)]
    pub(crate) fn turned_for_tests(&mut self, goal: usize, now: f64) {
        (self.current, self.since) = (Some(goal), now);
    }

    /// Whether a goal that acts on this input is off cooldown.
    pub(super) fn ready_for(&self, goals: &[GoalDef], input: super::pieces::Input, now: f64) -> bool {
        goals
            .iter()
            .zip(&self.resting_until)
            .any(|(goal, until)| now >= *until && goal.score.iter().any(|factor| factor.input == input))
    }

    /// Not before then does it come back to this one.
    pub fn rests(&mut self, goal: usize, until: f64) {
        self.resting_until[goal] = self.resting_until[goal].max(until);
    }

    /// The running plan ended. A failed plan rests so the bot does not retry it in a
    /// loop; a finished one rests for the goal's own cooldown.
    pub fn finished(&mut self, goals: &[GoalDef], failed: bool, now: f64) {
        if let Some(cur) = self.current.take() {
            let rest = if failed {
                FAILURE_REST_SECONDS.max(goals[cur].cooldown_seconds.min(60.0))
            } else {
                goals[cur].cooldown_seconds
            };
            if rest > 0.0 {
                self.resting_until[cur] = now + rest;
            }
        }
        self.challenger = None;
    }
}

impl Brain {
    pub(super) fn evaluate_goals(
        &mut self,
        world: &World,
        goals: &[GoalDef],
        hunt: &Hunt,
        now: f64,
        out: &mut Vec<Deed>,
    ) {
        let Hunt { hunter, own_plans, .. } = *hunt;
        if now >= self.next_evaluation || (own_plans && self.chooser.current.is_none()) {
            self.next_evaluation = now + EVALUATE_EVERY;
            self.check_hunting_grounds(world, hunter, now);
            if !self.scouting.pending && self.check_errands(world, goals, &hunt.stock, now) {
                self.think_of_travelling(world, &hunter, now);
            }
            if self.scouting.pending {
                self.next_evaluation = now;
                return;
            }
            let needs = self.choose_goal(world, goals, hunt, now, out);
            self.renew_claims(world);
            self.report_goal(goals, &needs);
        }
    }

    fn choose_goal(&mut self, world: &World, goals: &[GoalDef], hunt: &Hunt, now: f64, out: &mut Vec<Deed>) -> Needs {
        let Hunt { own_plans, hunt_share, .. } = *hunt;
        let supplies::Stock { kit, mana, by_wand, .. } = hunt.stock;
        let before = self.chooser.current;
        // Nobody goes hunting with a bow and nothing to shoot, or with a wand and no
        // mana. Whoever runs out of it on a hunt finds that out there, and the way home
        // still belongs to the hunt.
        // Nor does anybody set out with a wand and only some of its mana, however it came
        // to that: after a flight it is rarely down to its last.
        let hunts = |goal: usize| goals[goal].satisfies.iter().any(|(need, _)| *need == needs::Need::Hunt);
        let sets_out = !before.is_some_and(hunts);
        let (knowledge, defs) = (&self.shared.knowledge, &self.behavior);
        // With nothing to eat and no money for it, the hunt is what feeds it.
        self.gathers_mana = by_wand
            && mana < MANA_BACK
            && shopping::mends(world, knowledge, &self.pack, &defs.pack, &defs.reflexes, now);
        let ran_out = kit.armed == pack::Armed::Empty || self.spent || (sets_out && self.gathers_mana);
        let may_hunt = self.trip_over || (self.can_hunt && !self.unload && (!ran_out || self.plan_fights));
        let mut needs = self.needs.clone();
        needs.set(needs::Need::Hunt, needs.get(needs::Need::Hunt) * hunt_share);
        let mind = Mind {
            world,
            personality: &self.personality,
            needs: &needs,
            now,
            can_hunt: may_hunt && !self.bare,
            needy: self.needy,
            wont_mend: self.wont_mend,
            errand: self.errand,
            savings: self.savings,
            journey: self.journey.is_some(),
            night: self.night().is_some_and(|night| night.left((self.clock)()).is_some()),
        };
        let chosen = if own_plans { self.chooser.evaluate(goals, &mind, &mut self.rng) } else { None };
        if let Some(chosen) = chosen {
            let goal = chosen.map(|i| goals[i].name.as_str());
            self.notes.push(Story::plan(goal, &self.chooser.reason));
            if let Some(old) = before {
                self.drop_old_plan(world, old, hunts, now, out);
            }
        }
        needs
    }

    fn drop_old_plan(
        &mut self,
        world: &World,
        old: usize,
        hunts: impl Fn(usize) -> bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) {
        self.scouting.cancel();
        self.status.changes_of_mind += 1;
        self.finds.forget_the_job();
        self.plans[old].reset(&mut self.mover, &mut self.voice);
        // With nothing left to heal with it goes to safety first, whatever comes next.
        let hunted = hunts(old);
        let safe = world.pos.is_some_and(|here| self.shared.knowledge.is_safe(here));
        if self.bare && hunted && !safe {
            self.gets_out = Some(now);
        }
        // The hunting trip, if there was one, is off.
        (self.trip, self.trip_over) = (None, false);
        if std::mem::take(&mut self.plan_fights) {
            self.reflexes.stand_down(&mut self.mover, out);
            self.pack.leave_the_bodies(out);
        }
    }

    fn renew_claims(&self, world: &World) {
        // Where it hunts, with everybody who came along, for the others who look for a
        // ground. Whoever goes along with a leader is counted there.
        let (owner, hunts) = (self.shared.owner, self.trip.filter(|_| !self.trip_over));
        let heads = {
            let bands = self.shared.bands.borrow();
            bands.goes_with(owner).is_none().then(|| bands.heads(owner))
        };
        match hunts.and_then(|i| self.shared.knowledge.grounds.get(i)).zip(heads) {
            Some((ground, heads)) => {
                self.shared.claims.borrow_mut().hunts_at(ground.center, owner, heads, pieces::CLAIM_HOLD);
            }
            None => self.shared.claims.borrow_mut().hunts_no_more(owner),
        }
        // A spot belongs to the bot while it walks there and while it stands on it;
        // a hunting ground, for the whole trip.
        let held = self.shared.claims.borrow().held_by(self.shared.owner);
        if let Some(spot) = held {
            let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i)).map(|g| g.center);
            // A few steps away for something on the floor, it still has its spot.
            let fetching = self.finds.home() == Some(spot);
            if self.mover.goal() == Some(spot) || world.pos == Some(spot) || ground == Some(spot) || fetching {
                self.shared.claims.borrow_mut().claim(spot, self.shared.owner, pieces::CLAIM_HOLD);
            } else {
                self.shared.claims.borrow_mut().release(self.shared.owner);
            }
        }
    }

    fn report_goal(&mut self, goals: &[GoalDef], needs: &Needs) {
        self.status.scores = self.chooser.last.clone();
        self.status.reason = self.chooser.reason.clone();
        self.status.goal = self.chooser.current.map(|i| goals[i].name.clone());
        self.status.needs = needs::Need::ALL.iter().map(|n| (n.name().to_string(), needs.get(*n))).collect();
        self.status.people = self.shared.people.borrow().summary();
    }

    pub(super) fn show_ground(&mut self) {
        self.status.activity.clear();
        let ground = self.trip.and_then(|i| self.shared.knowledge.grounds.get(i));
        if self.status.ground.is_empty() != ground.is_none() || self.ground_shown != self.trip {
            self.ground_shown = self.trip;
            self.status.ground =
                ground.map_or(Vec::new(), |g| g.monsters.iter().map(|(name, _)| name.clone()).collect());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::data::Behavior;
    use crate::brain::needs::{Need, Needs};
    use crate::config::Personality;
    use crate::world::tests::world;
    use std::path::Path;

    #[test]
    fn after_a_whole_hunt_a_bot_stays_in_town_to_the_end_and_after_a_short_one_it_does_not() {
        let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        let (goals, world, mut rng) = (&behavior.goals, world(), Rng::seeded(7));
        let personality = Personality::default();
        let mut needs = Needs::new(&mut Rng::seeded(7));
        needs.set(Need::Tired, 0.0);
        let mut choose = |chooser: &mut Chooser, hunt: f64, now: f64| {
            needs.set(Need::Hunt, hunt);
            let mind = Mind {
                world: &world,
                personality: &personality,
                needs: &needs,
                now,
                can_hunt: true,
                needy: false,
                wont_mend: false,
                errand: false,
                savings: false,
                journey: false,
                night: false,
            };
            chooser.evaluate(goals, &mind, &mut rng);
            goals[chooser.current.unwrap()].name.clone()
        };
        let hunt = goals.iter().position(|g| g.name == "hunt").unwrap();
        // Hunted to the end, it hardly wants to: it stays, also when the wish is
        // back to the full before the stay is over.
        let mut chooser = Chooser::new(goals.len());
        chooser.current = Some(hunt);
        chooser.finished(goals, false, 0.0);
        assert_eq!(choose(&mut chooser, 0.1, 1.0), "meet_people");
        assert_eq!(choose(&mut chooser, 1.0, 1200.0), "meet_people");
        assert_eq!(choose(&mut chooser, 1.0, 2100.0), "meet_people");
        // Cut short, it still wants to hunt: only a moment's standing about.
        let mut chooser = Chooser::new(goals.len());
        chooser.current = Some(hunt);
        chooser.finished(goals, false, 0.0);
        assert_eq!(choose(&mut chooser, 0.8, 1.0), "hang_out");
    }
}
