//! People who play come first: when the machine or the server gets slow, fewer
//! bots play, and when it is quiet again for a while they come back.
//!
//! What the machine does is read from the system. How the server is, only the
//! server knows: where it has a page about its health on this machine, the
//! settings name it.

use crate::config::Limits;
use crate::roster::Roster;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const LOOK_EVERY: Duration = Duration::from_secs(30);
/// The server can show the same pause for a minute, or two looks.
const SEVERE_LOOKS: u32 = 3;
const BAD_LOOKS: u32 = 5;
/// And so many must be good before some come back.
const GOOD_LOOKS: u32 = 20;
/// This share of the bots stays, each time.
const STAY: f64 = 0.7;
/// And so many come back at a time.
const COME_BACK: usize = 2;
const PATIENCE: Duration = Duration::from_secs(5);
/// Nobody's health takes more words than this.
const LONGEST_ANSWER: u64 = 64 * 1024;

/// One look at the machine and the server. What could not be seen is left out,
/// and counts as well.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub load_per_processor: Option<f64>,
    pub free_memory_mb: Option<u64>,
    pub server_pause_ms: Option<f64>,
}

impl Look {
    /// Say what caused a cut, giving the most serious trouble first.
    fn trouble(&self, limits: &Limits) -> Option<(String, bool)> {
        let pause = self.server_pause_ms.filter(|pause| *pause > limits.max_server_pause_ms);
        let free = self.free_memory_mb.filter(|free| *free < limits.min_free_memory_mb);
        let short = free.is_some_and(|mb| mb < limits.min_free_memory_mb.div_ceil(2));
        if let Some(pause) = pause {
            let long = pause > 2.0 * limits.max_server_pause_ms;
            if long || !short {
                return Some((format!("the server stood still for {pause:.0} ms"), long));
            }
        }
        if let Some(free) = free {
            return Some((format!("only {free} MB of memory are free"), short));
        }
        let load = self.load_per_processor.filter(|load| *load > limits.max_load_per_processor)?;
        Some((format!("{load:.1} programs wait for each processor"), false))
    }
}

/// Counts consecutive looks. Only a severe shortage calls for several
/// departures at once.
#[derive(Default)]
pub(crate) struct Judge {
    bad: u32,
    severe: u32,
    good: u32,
}

impl Judge {
    /// True when all the bots over the new limit should be asked at once.
    pub fn look(&mut self, seen: Look, limits: &Limits, roster: &Roster) -> bool {
        if roster.is_resting() {
            *self = Self::default();
            return false;
        }
        let Some((why, severe)) = seen.trouble(limits) else {
            self.bad = 0;
            self.severe = 0;
            self.good += 1;
            // Keep lifting the limit even when people occupy those places.
            if self.good >= GOOD_LOOKS && roster.limit() < roster.wanted() {
                self.good = 0;
                let more = roster.limit().saturating_add(COME_BACK);
                if more >= roster.wanted() {
                    roster.set_limit(usize::MAX, "the server is well again");
                } else {
                    roster.set_limit(more, "the server is recovering");
                }
            }
            return false;
        };

        self.good = 0;
        self.bad += 1;
        // A quick cut must have been met before the next one. Until then the
        // ordinary cut goes on, should somebody never get out.
        let met = roster.holding() <= roster.limit();
        self.severe = if severe && met && roster.players_enabled() { self.severe + 1 } else { 0 };
        let hurry = self.severe >= SEVERE_LOOKS && roster.holding() > 1;
        if !hurry && self.bad < BAD_LOOKS {
            return false;
        }
        self.bad = 0;
        let stay = if hurry {
            self.severe = 0;
            roster.holding().min(roster.room()) / 2
        } else {
            (roster.room() as f64 * STAY) as usize
        };
        // Keep the last bot and never raise a lower limit.
        if stay == 0 || stay >= roster.room() {
            return false;
        }
        roster.set_limit(stay, &why);
        hurry
    }
}

/// Watches for as long as the program runs. A slow page never holds up the manager.
pub(crate) async fn watch(limits: Limits, seen: tokio::sync::mpsc::UnboundedSender<Look>) {
    let mut every = tokio::time::interval(LOOK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if seen.send(look(&limits).await).is_err() {
            return;
        }
    }
}

async fn look(limits: &Limits) -> Look {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    // All of the machine's, as the load is the whole machine's: this program may
    // be allowed fewer.
    let processors = read("/proc/stat").map_or(1.0, |text| processors(&text));
    Look {
        load_per_processor: read("/proc/loadavg").and_then(|text| first_load(&text)).map(|load| load / processors),
        free_memory_mb: read("/proc/meminfo").and_then(|text| free_memory_mb(&text)),
        server_pause_ms: match address(&limits.server_health) {
            Some((host, page)) => ask(&host, &page).await.and_then(|body| number(&body, &limits.server_pause_field)),
            None => None,
        },
    }
}

fn first_load(text: &str) -> Option<f64> {
    // The second number is over five minutes: a build next door is no trouble yet.
    text.split_whitespace().nth(1)?.parse().ok()
}

fn processors(text: &str) -> f64 {
    let own = |line: &&str| line.strip_prefix("cpu").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    text.lines().filter(own).count().max(1) as f64
}

fn free_memory_mb(text: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? / 1024)
}

/// Host with port, and page, of an http address on this machine; nothing for any other.
pub fn address(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host, page) = rest.split_once('/').unwrap_or((rest, ""));
    let (name, port) = host.split_once(':').unwrap_or((host, "80"));
    if !matches!(name, "127.0.0.1" | "localhost") || page.contains(char::is_whitespace) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    Some((format!("127.0.0.1:{port}"), format!("/{page}")))
}

pub(crate) async fn ask(host: &str, page: &str) -> Option<String> {
    let asked = async {
        let mut stream = TcpStream::connect(host).await.ok()?;
        let request = format!("GET {page} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut answer = Vec::new();
        stream.take(LONGEST_ANSWER).read_to_end(&mut answer).await.ok()?;
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let (head, body) = answer.split_once("\r\n\r\n")?;
        head.lines().next()?.contains(" 200 ").then(|| body.to_string())
    };
    tokio::time::timeout(PATIENCE, asked).await.ok()?
}

fn number(body: &str, field: &str) -> Option<f64> {
    json(body)?.get(field)?.as_f64()
}

pub(crate) fn json(body: &str) -> Option<serde_json::Value> {
    // From brace to brace: an answer in chunks has their lengths around it.
    let (from, to) = (body.find('{')?, body.rfind('}')?);
    serde_json::from_str(body.get(from..=to)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fewer_play_only_when_it_stays_slow_and_they_come_back_little_by_little() {
        let mut judge = Judge::default();
        let roster = Roster::new(15);
        let mut look = |trouble: bool, times: u32| {
            let seen = Look { load_per_processor: trouble.then_some(9.0), ..Look::default() };
            for _ in 0..times {
                assert!(!judge.look(seen, &Limits::default(), &roster));
            }
            roster.limit()
        };
        assert_eq!(look(true, BAD_LOOKS - 1), usize::MAX, "a short peak is no trouble");
        assert_eq!(look(false, 1), usize::MAX);
        assert_eq!(look(true, BAD_LOOKS), 10);
        assert_eq!(look(true, BAD_LOOKS), 7);
        assert_eq!(look(true, 100 * BAD_LOOKS), 1, "the last one stays");
        assert_eq!(look(false, GOOD_LOOKS), 3);
        assert_eq!(look(false, 5 * GOOD_LOOKS), 13);
        assert_eq!(look(false, GOOD_LOOKS), usize::MAX);
    }

    #[test]
    fn ordinary_trouble_still_cuts_the_allowed_places_even_when_some_are_empty() {
        let roster = Roster::new(12).with_players(4);
        roster.count_people(2, 10);
        let mut judge = Judge::default();
        let seen = Look { server_pause_ms: Some(400.0), ..Look::default() };
        for _ in 0..BAD_LOOKS {
            assert!(!judge.look(seen, &Limits::default(), &roster));
        }
        assert_eq!(roster.room(), 7);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn three_severe_looks_halve_the_holders_and_wait_for_them_to_leave() {
        let roster = Roster::new(12).with_players(4);
        roster.count_people(2, 10);
        let (_stop, mut stop) = tokio::sync::watch::channel(false);
        for name in ["Ana", "Ben", "Cyd", "Dee", "Eve", "Fay"] {
            assert!(roster.take_place(name, &mut stop).await);
        }
        let mut judge = Judge::default();
        let mut look = |pause, free| {
            let seen = Look { server_pause_ms: Some(pause), free_memory_mb: Some(free), ..Look::default() };
            judge.look(seen, &Limits::default(), &roster)
        };
        assert!(!look(640.0, 500) && !look(640.0, 500), "one save seen twice");
        assert_eq!(roster.room(), 10);
        assert!(!look(600.0, 250), "exactly twice and exactly half are ordinary trouble");
        assert!(!look(20.0, 500));
        assert!(!look(640.0, 500) && !look(640.0, 500));
        assert!(look(640.0, 500));
        assert_eq!(roster.allowance(), "3 allowed: the server stood still for 640 ms");
        for name in ["Ana", "Ben", "Cyd"] {
            roster.ask_to_leave(name);
        }
        roster.give_up_place("Ana");
        for _ in 0..3 {
            assert!(!look(310.0, 249));
        }
        assert_eq!(roster.room(), 3, "Ben and Cyd are still leaving");
        roster.give_up_place("Ben");
        roster.give_up_place("Cyd");
        assert!(!look(20.0, 500));
        roster.set_wanted(8);
        assert_eq!(roster.room(), 3, "a fixed number still yields to pressure");
        assert!(!look(310.0, 249) && !look(310.0, 249));
        assert!(look(310.0, 249));
        assert_eq!(roster.allowance(), "1 allowed: only 249 MB of memory are free");
        for _ in 0..GOOD_LOOKS {
            assert!(!look(20.0, 500));
        }
        assert_eq!(roster.room(), 3);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn one_that_never_gets_out_does_not_hold_back_the_ordinary_cut() {
        let roster = Roster::new(8).with_players(2);
        roster.count_people(0, 8);
        let (_stop, mut stop) = tokio::sync::watch::channel(false);
        for n in 0..8 {
            assert!(roster.take_place(&format!("Bot {n}"), &mut stop).await);
        }
        let mut judge = Judge::default();
        let mut rooms = Vec::new();
        for _ in 0..8 {
            let seen = Look { server_pause_ms: Some(700.0), ..Look::default() };
            judge.look(seen, &Limits::default(), &roster);
            rooms.push(roster.room());
        }
        assert_eq!(rooms, [8, 8, 4, 4, 4, 4, 4, 2], "half at the third look, 30% five looks later");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_quick_cut_goes_below_what_people_leave_free_already() {
        let roster = Roster::new(12).with_players(4);
        roster.count_people(0, 12);
        let (_stop, mut stop) = tokio::sync::watch::channel(false);
        for n in 0..12 {
            assert!(roster.take_place(&format!("Bot {n}"), &mut stop).await);
        }
        roster.count_people(8, 4);
        let mut judge = Judge::default();
        let seen = Look { server_pause_ms: Some(700.0), ..Look::default() };
        let quick: Vec<_> = (0..3).map(|_| judge.look(seen, &Limits::default(), &roster)).collect();
        assert_eq!((quick, roster.room()), (vec![false, false, true], 2));
    }

    #[test]
    fn a_restart_forgets_bad_looks_and_neither_cuts_nor_recovers_during_the_rest() {
        let roster = Roster::new(10);
        let mut judge = Judge::default();
        let mut look = |bad: bool, times| {
            let seen = Look { load_per_processor: bad.then_some(9.0), ..Look::default() };
            for _ in 0..times {
                judge.look(seen, &Limits::default(), &roster);
            }
            roster.limit()
        };
        assert_eq!(look(true, BAD_LOOKS - 1), usize::MAX);
        roster.rest(Duration::ZERO);
        assert_eq!(look(true, BAD_LOOKS), usize::MAX);
        assert!(roster.wake());
        assert_eq!(look(true, 1), usize::MAX);
        assert_eq!(look(true, BAD_LOOKS - 1), 7);
        roster.rest(Duration::ZERO);
        assert_eq!(look(false, GOOD_LOOKS), 7);
        assert!(roster.wake());
        assert_eq!(look(false, GOOD_LOOKS - 1), 7);
        assert_eq!(look(false, 1), 9);
    }

    #[test]
    fn pressure_lifts_two_places_at_a_time_even_while_people_fill_them() {
        let roster = Roster::new(12).with_players(4);
        roster.set_limit(2, "only 100 MB of memory are free");
        roster.count_people(10, 4);
        let mut judge = Judge::default();
        for _ in 0..GOOD_LOOKS {
            judge.look(Look::default(), &Limits::default(), &roster);
        }
        assert_eq!(roster.limit(), 4);
        roster.count_people(7, 5);
        assert_eq!(roster.room(), 4);
        for _ in 0..GOOD_LOOKS {
            judge.look(Look::default(), &Limits::default(), &roster);
        }
        assert_eq!(roster.room(), 5);
    }

    #[test]
    fn without_the_players_page_even_a_long_pause_takes_five_looks() {
        let roster = Roster::new(10);
        let mut judge = Judge::default();
        let seen = Look { server_pause_ms: Some(900.0), ..Look::default() };
        for _ in 0..BAD_LOOKS - 1 {
            assert!(!judge.look(seen, &Limits::default(), &roster));
            assert_eq!(roster.room(), 10);
        }
        assert!(!judge.look(seen, &Limits::default(), &roster));
        assert_eq!(roster.room(), 7);
    }

    #[test]
    fn what_is_seen_is_measured_against_the_limits() {
        let limits = Limits::default();
        assert_eq!(Look::default().trouble(&limits), None, "what cannot be seen is no trouble");
        let fine = Look { load_per_processor: Some(1.0), free_memory_mb: Some(4000), server_pause_ms: Some(20.0) };
        assert_eq!(fine.trouble(&limits), None);
        assert!(Look { server_pause_ms: Some(900.0), ..fine }.trouble(&limits).unwrap().0.contains("900 ms"));
        assert!(Look { free_memory_mb: Some(100), ..fine }.trouble(&limits).is_some());
        assert!(Look { load_per_processor: Some(9.0), ..fine }.trouble(&limits).is_some());
        assert_eq!(first_load("8.82 7.26 6.18 3/900 1234\n"), Some(7.26));
        assert_eq!(processors("cpu  1 2\ncpu0 1 2\ncpu1 1 2\nintr 5\n"), 2.0);
        assert_eq!(free_memory_mb("MemTotal: 9 kB\nMemAvailable:   2048000 kB\n"), Some(2000));
    }

    #[test]
    fn only_a_page_on_this_machine_is_asked() {
        let page = address("http://localhost:7180/v1/health");
        assert_eq!(page, Some(("127.0.0.1:7180".into(), "/v1/health".into())));
        for other in
            ["", "https://127.0.0.1/x", "http://example.org/x", "http://127.0.0.1:99999/", "http://127.0.0.1/a b"]
        {
            assert_eq!(address(other), None, "{other}");
        }
        assert_eq!(number("{\"longest_pause_ms\": 12, \"ok\": true}", "longest_pause_ms"), Some(12.0));
        assert_eq!(number("1f\r\n{\"longest_pause_ms\": 12}\r\n0\r\n", "longest_pause_ms"), Some(12.0));
        assert_eq!(number("not found", "longest_pause_ms"), None);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_page_is_read_from_a_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let served = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 512];
            let read = stream.read(&mut request).await.unwrap();
            assert!(request[..read].starts_with(b"GET /health "));
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"pause\": 7}").await.unwrap();
        };
        let (body, ()) = tokio::join!(ask(&host, "/health"), served);
        assert_eq!(number(&body.unwrap(), "pause"), Some(7.0));
    }
}
