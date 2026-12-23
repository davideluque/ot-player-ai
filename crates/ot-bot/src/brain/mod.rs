//! The bot's mind: the systems that decide what it does. They read the senses
//! (`World`) and act only through the movement and voice channels.
//!
//! Logic lives in Rust (`pieces`, `tree`, `goals`, `needs`); what the bots actually
//! do is described in data files (`data`), which only name those pieces.

pub mod data;
pub mod goals;
pub mod needs;
pub mod pieces;
pub mod tree;

use crate::config::Personality;
use crate::mover::Mover;
use crate::rng::Rng;
use crate::voice::Voice;
use crate::world::{Event, World};
use data::Behavior;
use goals::{Chooser, ScoreLine};
use needs::Needs;
use ot_protocol::game::ClientMsg;
use pieces::Mind;
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use tree::{Ctx, Node, Status};

/// A bot that took a step this recently counts as on the move: a stroll with short
/// pauses is still a stroll.
const ON_THE_MOVE_SECONDS: f64 = 8.0;
/// Goals are re-scored this often, and at once when a plan ends.
const EVALUATE_EVERY: f64 = 1.0;

/// What the debug view shows about one bot's mind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MindStatus {
    pub goal: Option<String>,
    /// Why this goal was chosen, in words.
    pub reason: String,
    /// The plan steps being run right now.
    pub activity: String,
    pub scores: Vec<ScoreLine>,
    pub needs: Vec<(String, f64)>,
}

pub struct Brain {
    behavior: Rc<Behavior>,
    /// One plan per goal, in the order of `behavior.goals`.
    plans: Vec<Node>,
    chooser: Chooser,
    needs: Needs,
    personality: Personality,
    rng: Rng,
    next_evaluation: f64,
    last_tick: Option<f64>,
    last_step: f64,
    pub mover: Mover,
    pub voice: Voice,
    pub status: MindStatus,
}

impl Brain {
    pub fn new(behavior: Rc<Behavior>, personality: Personality, blocked_words: Vec<String>, mut rng: Rng) -> Brain {
        let plans = behavior.goals.iter().map(|g| Node::build(&behavior, &g.plan)).collect();
        let chooser = Chooser::new(behavior.goals.len());
        let needs = Needs::new(&mut rng);
        Brain {
            behavior,
            plans,
            chooser,
            needs,
            personality,
            rng,
            next_evaluation: 0.0,
            last_tick: None,
            last_step: f64::NEG_INFINITY,
            mover: Mover::new(),
            voice: Voice::new(blocked_words),
            status: MindStatus::default(),
        }
    }

    /// Swaps in reloaded data files. The bot drops what it was doing and chooses again;
    /// its needs carry over.
    pub fn set_behavior(&mut self, behavior: Rc<Behavior>) {
        if let Some(cur) = self.chooser.current {
            self.plans[cur].reset(&mut self.mover);
        }
        self.plans = behavior.goals.iter().map(|g| Node::build(&behavior, &g.plan)).collect();
        self.chooser = Chooser::new(behavior.goals.len());
        self.behavior = behavior;
        self.next_evaluation = 0.0;
    }

    pub fn needs_mut(&mut self) -> &mut Needs {
        &mut self.needs
    }

    pub fn on_events(&mut self, events: &[Event], now: f64) {
        for event in events {
            if matches!(event, Event::SelfMoved { .. }) {
                self.last_step = now;
            }
            self.mover.on_event(event, now, &mut self.rng);
        }
    }

    /// One thinking step: update needs, choose a goal if it is time, advance its plan,
    /// then move and speak.
    pub fn tick(&mut self, world: &World, now: f64, out: &mut Vec<ClientMsg>) {
        if world.pos.is_none() {
            return;
        }
        let elapsed = self.last_tick.map_or(0.0, |t| (now - t).clamp(0.0, 5.0));
        self.last_tick = Some(now);
        let on_the_move = now - self.last_step < ON_THE_MOVE_SECONDS;
        self.needs.update(elapsed, on_the_move, &self.behavior.needs, &self.personality);

        let goals = &self.behavior.goals;
        if now >= self.next_evaluation || self.chooser.current.is_none() {
            self.next_evaluation = now + EVALUATE_EVERY;
            let before = self.chooser.current;
            let mind = Mind { world, personality: &self.personality, needs: &self.needs, now };
            if self.chooser.evaluate(goals, &mind, &mut self.rng).is_some() {
                if let Some(old) = before {
                    self.plans[old].reset(&mut self.mover);
                }
            }
            self.status.scores = self.chooser.last.clone();
            self.status.reason = self.chooser.reason.clone();
            self.status.goal = self.chooser.current.map(|i| goals[i].name.clone());
            self.status.needs = needs::Need::ALL.iter().map(|n| (n.name().to_string(), self.needs.get(*n))).collect();
        }
        self.status.activity.clear();
        if let Some(cur) = self.chooser.current {
            let mut ctx = Ctx {
                now,
                world,
                rng: &mut self.rng,
                mover: &mut self.mover,
                voice: &mut self.voice,
                out,
                trail: vec![goals[cur].name.clone()],
                activity: String::new(),
            };
            let status = self.plans[cur].tick(&mut ctx);
            let activity = std::mem::take(&mut ctx.activity);
            match status {
                Status::Running => self.status.activity = activity,
                done => self.chooser.finished(goals, done == Status::Failure, now),
            }
        }
        self.mover.tick(world, now, &mut self.rng, out);
        self.voice.tick(now, out);
    }
}
