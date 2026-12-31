//! A visit to the bank, the way a player makes it: "hi", "balance", and when
//! there is more gold in the backpack than a bot needs on it, "deposit 230" and
//! "yes" (or whatever the rules of the game have for these words). What dies
//! with a bot is what it carries; what is in the bank is still there afterwards,
//! and the shops of this kind of server take it as payment.
//!
//! The bot knows what it has in the bank from what the banker tells it, and
//! from the money a shop window shows.

use super::counter::{self, Approach, Coming};
use super::pack::Pack;
use super::shopping::gold;
use super::shopping::Memory;
use super::tree::{Ctx, Reason, Status};
use crate::api::stories::Topic;
use crate::day::{Fact, Fault};
use crate::knowledge::{Knowledge, Place, PlaceKind};
use ot_game::rules::Lines;
use ot_game::Deed;
use ot_game::Position;

/// The whole visit, from setting out, takes no longer than this.
const VISIT_SECONDS: f64 = 240.0;
/// How long an answer is waited for.
const ANSWER_SECONDS: f64 = 6.0;
/// A banker that has answered "balance" with anything but a balance for this
/// long keeps no account for the bot.
const NO_BALANCE_SECONDS: f64 = 4.0;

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
    /// Where the banker has its place.
    at: Option<Position>,
    stage: Stage,
    since: f64,
    next_at: f64,
    /// When the last thing was said that the banker has to answer.
    asked_at: f64,
    approach: Approach,
    greetings: u8,
}

/// The nearest banker that the bot has not found to be none for it: not every
/// NPC in a bank keeps accounts for everybody.
pub fn bank<'a>(knowledge: &'a Knowledge, memory: &Memory, here: Position) -> Option<&'a Place> {
    knowledge.places_of(PlaceKind::Bank, here).into_iter().find(|place| !memory.is_no_bank(place.center))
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

    fn give_up(&mut self, why: &str, ctx: &mut Ctx) -> Status {
        ctx.people.tell(Topic::Trade.failed(format!("gets nowhere with {}", self.npc), why), ctx.now);
        *self = Self::default();
        Status::Success
    }

    /// `ask`: go also when there is nothing to deposit, to hear what the account
    /// holds, if the bot does not know.
    pub fn tick(&mut self, ask: bool, ctx: &mut Ctx) -> Status {
        // Leaving the island costs nothing, and its bank may be out of reach.
        if !ask && ctx.journey.as_ref().is_some_and(|j| matches!(j.why, super::travel::Why::GrownUp(_))) {
            return Status::Success;
        }
        ctx.banking = true;
        let (world, now) = (ctx.world, ctx.now);
        let Some(here) = world.pos else { return Status::Failure(Reason::NoPosition) };
        // A bot talks to a banker from where the banker hears it, in the game's words.
        let (earshot, words) = (world.rules.talk.npc_hears, &world.rules.words);
        let savings = ctx.pack_defs.savings;
        if !self.started {
            let unknown = (ask && ctx.pack.shops.balance().is_none())
                || (savings.is_some() && ctx.pack.shops.check_savings(ctx.knowledge, world.stats.level));
            if surplus(ctx.pack, world, savings) == 0 && !unknown {
                return Status::Success;
            }
            let Some(bank) = bank(ctx.knowledge, &ctx.pack.shops, here) else {
                return Status::Success;
            };
            let (stand, near) = match bank.spots.first() {
                Some(spot) => (spot.pos, 1),
                None => (bank.center, earshot),
            };
            *self = Self {
                started: true,
                npc: bank.name.clone(),
                at: Some(bank.center),
                since: now,
                approach: Approach::set_out(stand, near, ctx.mover, now),
                ..Self::default()
            };
        }
        ctx.activity = format!("{} > at the bank: {}", ctx.trail.join(" > "), self.npc);
        if now - self.since > VISIT_SECONDS {
            *self = Self::default();
            return Status::Success;
        }
        let banker = counter::npc_at(world, &self.npc);
        let say = |ctx: &mut Ctx, text: String| ctx.out.push(Deed::Say(words.to_npc(text)));
        // The banker has answered what was last said to it; or it never will.
        let spoke = ctx.pack.shops.npc_spoke_at(&self.npc) > self.asked_at;
        let silent = !spoke && now - self.asked_at > ANSWER_SECONDS;
        if silent && !matches!(self.stage, Stage::Walking | Stage::Greet) {
            if self.greetings < counter::GREETINGS {
                // It was busy, or did not hear: up to it and from the start, as
                // anybody would. What is there to deposit is looked at afresh.
                self.stage = Stage::Walking;
                self.approach.again();
                return Status::Running;
            }
            // Nothing is asked of, and nothing confirmed to, somebody who does not answer.
            let fault = Fact::unanswered(ctx.knowledge, Fault::Banker, self.at, &self.npc);
            ctx.people.facts.push(fault);
            return self.give_up("it does not answer", ctx);
        }
        match self.stage {
            Stage::Walking => match self.approach.tick(banker, world, &ctx.pack.shops, ctx.mover, now) {
                Coming::OnTheWay => {}
                Coming::Near => {
                    self.stage = Stage::Greet;
                    self.next_at = now + ctx.rng.range(0.6, 1.6);
                }
                Coming::Never(why) => return self.give_up(why, ctx),
            },
            // It has strolled off while the bot made up its mind to speak.
            Stage::Greet if !counter::hears(world, banker) => self.stage = Stage::Walking,
            Stage::Greet if now >= self.next_at => {
                ctx.out.push(Deed::Say(words.greet()));
                self.greetings += 1;
                self.stage = Stage::Balance;
                self.asked_at = now;
                self.next_at = now + ctx.rng.range(1.3, 2.4);
            }
            // Not before the banker has said its welcome: it hears nobody it has not greeted.
            Stage::Balance if now >= self.next_at && spoke => {
                say(ctx, words.balance.into());
                self.asked_at = now;
                self.stage = Stage::Deposit;
            }
            Stage::Deposit if spoke && now >= self.asked_at + 1.0 => {
                let told = ctx.pack.shops.balance_heard_at() >= self.asked_at;
                match surplus(ctx.pack, world, savings) {
                    // It answered, but not with what the account holds.
                    _ if !told && now < self.asked_at + NO_BALANCE_SECONDS => return Status::Running,
                    // Still not: this one keeps no account for the bot (a guild's
                    // banker, say). Nothing is handed to it, and it is not asked again.
                    _ if !told => {
                        ctx.pack.shops.learn_it_is_no_bank(self.at.unwrap_or(here));
                        ctx.people.tell(
                            Topic::Trade.story(format!("learns that {} keeps no account for them", self.npc)),
                            now,
                        );
                        self.stage = Stage::Leave;
                    }
                    0 => self.stage = Stage::Leave,
                    amount => {
                        say(ctx, words.deposit_of(amount));
                        self.asked_at = now;
                        self.stage = Stage::Confirm;
                    }
                }
                self.next_at = now + ctx.rng.range(1.5, 2.6);
            }
            Stage::Confirm if now >= self.next_at && spoke => {
                say(ctx, words.yes.into());
                self.asked_at = now;
                self.stage = Stage::Leave;
                self.next_at = now + ctx.rng.range(1.5, 2.6);
            }
            Stage::Leave if now >= self.next_at && spoke => {
                say(ctx, words.farewell.into());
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
/// `lines` are the words bankers use for it in this game.
pub fn account(lines: &Lines, line: &str, known: Option<u32>) -> Option<u32> {
    let number_after = |marker: &str| {
        let (_, rest) = line.split_once(marker)?;
        let rest = rest.trim_start();
        let rest = rest.strip_prefix(lines.balance_now).unwrap_or(rest);
        rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>().ok()
    };
    if let Some(balance) = number_after(lines.balance_is) {
        return Some(balance);
    }
    if let Some(amount) = number_after(lines.deposited) {
        return Some(known?.saturating_add(amount));
    }
    Some(known?.saturating_sub(number_after(lines.withdrawn)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_banker_that_keeps_no_account_for_the_bot_is_not_gone_to_again() {
        // Two NPCs in the bank: the guilds' banker is the nearer one.
        let rows = ["##########", "#..g...B.#", "#........#", "##########"];
        let knowledge = crate::knowledge::tests::knowledge(&rows);
        let here = Position::new(102, 102, 7);
        let mut memory = Memory::default();
        let first = bank(&knowledge, &memory, here).expect("a bank");
        assert_eq!(first.name, "Guild Banker");
        memory.learn_it_is_no_bank(first.center);
        assert_eq!(bank(&knowledge, &memory, here).map(|place| place.name.as_str()), Some("Banker"));
        let other = bank(&knowledge, &memory, here).unwrap().center;
        memory.learn_it_is_no_bank(other);
        assert!(bank(&knowledge, &memory, here).is_none(), "no bank for it in this town");
    }

    #[test]
    fn a_bankers_lines_say_what_the_account_holds() {
        let account = |line: &str, known: Option<u32>| account(&crate::profile::rules().lines, line, known);
        assert_eq!(account("Your account balance is 94 gold.", None), Some(94));
        assert_eq!(account("Your account balance is now 12 gold.", Some(94)), Some(12));
        let guilds = "I'm busy serving guilds. My colleague the {Banker} can assist with personal accounts.";
        assert_eq!(account(guilds, None), None);
        assert_eq!(
            account("You certainly have made a pretty penny. Your account balance is 120000 gold.", Some(3)),
            Some(120_000)
        );
        assert_eq!(account("You have deposited 230 gold coins into your bank account.", Some(94)), Some(324));
        assert_eq!(account("You have deposited 230 gold coins into your bank account.", None), None, "of how much?");
        let canary = &crate::profile::Profile::named("canary-860").unwrap().rules().lines;
        let paid_in = "Alright, we have added the amount of 230 gold to your {balance}.";
        assert_eq!(super::account(canary, paid_in, Some(94)), Some(324));
        assert_eq!(super::account(canary, "Here you are, 10 gold. Please let me know.", Some(94)), Some(84));
        assert_eq!(super::account(canary, "Your account balance is 94 gold.", None), Some(94));
        assert_eq!(super::account(canary, "Would you really like to deposit 10 gold?", Some(94)), None);
        assert_eq!(account("You have withdrawn 10 gold coins from your bank account.", Some(94)), Some(84));
        assert_eq!(account("You want to deposit 230 gold coins into your bank account?", Some(94)), None);
        assert_eq!(account("Hello! Welcome to the bank.", Some(94)), None);
    }
}
