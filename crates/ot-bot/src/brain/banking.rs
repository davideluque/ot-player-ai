//! A visit to the bank, the way a player makes it: "hi", "balance", and when
//! there is more gold in the backpack than a bot needs on it, "deposit 230" and
//! "yes". What dies with a bot is what it carries; what is in the bank is still
//! there afterwards, and the shops of this kind of server take it as payment.
//!
//! The bot knows what it has in the bank from what the banker tells it, and
//! from the money a shop window shows.

use super::pack::Pack;
use super::shopping::gold;
use super::tree::{Ctx, Status};
use crate::knowledge::PlaceKind;
use crate::mover::MoveState;
use ot_protocol::game::client::Speech;
use ot_protocol::game::ClientMsg;
use ot_protocol::CreatureKind;

/// A bot talks to a banker from this close.
const EARSHOT: u32 = 3;
/// The whole visit, from setting out, takes no longer than this.
const VISIT_SECONDS: f64 = 240.0;
/// How long an answer is waited for.
const ANSWER_SECONDS: f64 = 6.0;
/// How long to wait for a banker that has strolled out of earshot.
const STROLL_SECONDS: f64 = 20.0;

/// What a bot keeps on it and what it takes to the bank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Savings {
    /// Gold a bot keeps on it.
    pub pocket: u32,
    /// With more than this on it, it takes the rest to the bank.
    pub above: u32,
}

#[derive(Debug, Default)]
enum Stage {
    #[default]
    Walking,
    Greet,
    Balance,
    Deposit,
    Confirm,
    Leave,
}

#[derive(Debug, Default)]
pub struct Banking {
    started: bool,
    npc: String,
    stage: Stage,
    since: f64,
    next_at: f64,
    /// When the last thing was said that the banker has to answer.
    asked_at: f64,
    waited: bool,
    went_closer: bool,
}

/// What the bot would put in the bank right now.
pub fn surplus(pack: &Pack, world: &crate::world::World, savings: Option<Savings>) -> u32 {
    let (Some(savings), true) = (savings, pack.knows_its_bag(world)) else { return 0 };
    let on_it = gold(world, pack.carried(world));
    if on_it > savings.above {
        on_it - savings.pocket.min(on_it)
    } else {
        0
    }
}

impl Banking {
    pub fn started(&self) -> bool {
        self.started
    }

    /// `ask`: go also when there is nothing to deposit, to hear what the account
    /// holds, if the bot does not know.
    pub fn tick(&mut self, ask: bool, ctx: &mut Ctx) -> Status {
        ctx.banking = true;
        let (world, now) = (ctx.world, ctx.now);
        let Some(here) = world.pos else { return Status::Failure };
        let savings = ctx.pack_defs.savings;
        if !self.started {
            let unknown = ask && ctx.pack.shops.balance().is_none();
            if surplus(ctx.pack, world, savings) == 0 && !unknown {
                return Status::Success;
            }
            let Some(bank) = ctx.knowledge.places_of(PlaceKind::Bank, here).into_iter().next() else {
                return Status::Success;
            };
            match bank.spots.first() {
                Some(spot) => ctx.mover.go(spot.pos, 1, now),
                None => ctx.mover.go(bank.center, EARSHOT, now),
            }
            *self = Self { started: true, npc: bank.name.clone(), since: now, ..Self::default() };
        }
        ctx.activity = format!("{} > at the bank: {}", ctx.trail.join(" > "), self.npc);
        if now - self.since > VISIT_SECONDS {
            *self = Self::default();
            return Status::Success;
        }
        let banker = world
            .visible_creatures()
            .find(|c| c.kind == CreatureKind::Npc && c.name.eq_ignore_ascii_case(&self.npc) && c.pos.z == here.z)
            .map(|c| c.pos);
        let say = |ctx: &mut Ctx, words: String| ctx.out.push(ClientMsg::Say(Speech::ToNpc(words)));
        // The banker has answered what was last said to it; or it never will.
        let spoke = ctx.pack.shops.npc_spoke_at(&self.npc) >= self.asked_at;
        let silent = !spoke && now - self.asked_at > ANSWER_SECONDS;
        if silent && !matches!(self.stage, Stage::Walking | Stage::Greet) {
            // Nothing is asked of, and nothing confirmed to, somebody who does not answer.
            ctx.people.tell(format!("gets nowhere with {}", self.npc), now);
            *self = Self::default();
            return Status::Success;
        }
        match self.stage {
            Stage::Walking => match (ctx.mover.state(), banker) {
                (MoveState::Moving, _) => {}
                (_, Some(at)) if at.distance(here) <= EARSHOT => {
                    self.stage = Stage::Greet;
                    self.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                // Too far to be heard from where customers stand: right up to it.
                (MoveState::Arrived(_), Some(at)) if !self.went_closer => {
                    self.went_closer = true;
                    ctx.mover.go(at, 2, now);
                }
                // Out of earshot behind its counter: it will stroll back.
                (_, Some(_)) if !self.waited => {
                    self.waited = true;
                    self.next_at = now + STROLL_SECONDS;
                }
                (_, Some(_)) if now < self.next_at => {}
                _ => {
                    ctx.people.tell(format!("gets nowhere with {}", self.npc), now);
                    *self = Self::default();
                    return Status::Success;
                }
            },
            Stage::Greet if now >= self.next_at => {
                ctx.out.push(ClientMsg::Say(Speech::Say("hi".into())));
                self.stage = Stage::Balance;
                self.asked_at = now;
                self.next_at = now + ctx.rng.range(1.3, 2.4);
            }
            // Not before the banker has said its welcome: it hears nobody it has not greeted.
            Stage::Balance if now >= self.next_at && spoke => {
                say(ctx, "balance".into());
                self.asked_at = now;
                self.stage = Stage::Deposit;
            }
            Stage::Deposit if spoke && now >= self.asked_at + 1.0 => {
                match surplus(ctx.pack, world, savings) {
                    0 => self.stage = Stage::Leave,
                    amount => {
                        say(ctx, format!("deposit {amount}"));
                        self.asked_at = now;
                        self.stage = Stage::Confirm;
                    }
                }
                self.next_at = now + ctx.rng.range(1.5, 2.6);
            }
            Stage::Confirm if now >= self.next_at && spoke => {
                say(ctx, "yes".into());
                self.asked_at = now;
                self.stage = Stage::Leave;
                self.next_at = now + ctx.rng.range(1.5, 2.6);
            }
            Stage::Leave if now >= self.next_at && spoke => {
                say(ctx, "bye".into());
                *self = Self::default();
                return Status::Success;
            }
            _ => {}
        }
        Status::Running
    }
}

/// What a banker's line says about the account: the balance it names, or the
/// change a deposit or a withdrawal made to an account whose balance is known.
pub fn account(line: &str, known: Option<u32>) -> Option<u32> {
    let number_after = |marker: &str| {
        let (_, rest) = line.split_once(marker)?;
        rest.trim_start().chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>().ok()
    };
    if let Some(balance) = number_after("account balance is") {
        return Some(balance);
    }
    if let Some(amount) = number_after("You have deposited") {
        return Some(known?.saturating_add(amount));
    }
    Some(known?.saturating_sub(number_after("You have withdrawn")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bankers_lines_say_what_the_account_holds() {
        assert_eq!(account("Your account balance is 94 gold.", None), Some(94));
        assert_eq!(
            account("You certainly have made a pretty penny. Your account balance is 120000 gold.", Some(3)),
            Some(120_000)
        );
        assert_eq!(account("You have deposited 230 gold coins into your bank account.", Some(94)), Some(324));
        assert_eq!(account("You have deposited 230 gold coins into your bank account.", None), None, "of how much?");
        assert_eq!(account("You have withdrawn 10 gold coins from your bank account.", Some(94)), Some(84));
        assert_eq!(account("You want to deposit 230 gold coins into your bank account?", Some(94)), None);
        assert_eq!(account("Hello! Welcome to the bank.", Some(94)), None);
    }
}
