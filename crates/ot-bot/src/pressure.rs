//! People who play come first: when the machine or the server gets slow, fewer
//! bots play, and when it is quiet again for a while they come back.
//!
//! What the machine does is read from the system. How the server is, only the
//! server knows: where it has a page about its health on this machine, the
//! settings name it.

use crate::config::Limits;
use crate::log;
use crate::roster::Roster;
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const LOOK_EVERY: Duration = Duration::from_secs(30);
/// So many looks in a row must be bad before anybody has to go: a save, or a
/// program that starts, makes one bad look and no more.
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
    /// What is wrong, in words, if anything is.
    fn trouble(&self, limits: &Limits) -> Option<String> {
        if let Some(pause) = self.server_pause_ms.filter(|pause| *pause > limits.max_server_pause_ms) {
            return Some(format!("the server stood still for {pause:.0} ms"));
        }
        if let Some(free) = self.free_memory_mb.filter(|free| *free < limits.min_free_memory_mb) {
            return Some(format!("only {free} MB of memory are free"));
        }
        let load = self.load_per_processor.filter(|load| *load > limits.max_load_per_processor)?;
        Some(format!("{load:.1} programs wait for each processor"))
    }
}

/// Counts good and bad looks, and says how many bots may play.
#[derive(Default)]
struct Judge {
    bad: u32,
    good: u32,
}

impl Judge {
    /// The new limit, when there is to be one: `wanted` are to play, those called into the
    /// game beside the number asked for among them, so many `could`, and `limit` may at the
    /// moment.
    fn look(&mut self, trouble: bool, wanted: usize, could: usize, limit: usize) -> Option<usize> {
        if trouble {
            (self.bad, self.good) = (self.bad + 1, 0);
        } else {
            (self.bad, self.good) = (0, self.good + 1);
        }
        let now = wanted.min(limit);
        if self.bad >= BAD_LOOKS {
            self.bad = 0;
            return (now > 1).then(|| ((now as f64 * STAY) as usize).max(1));
        }
        // Also when nobody misses the places now, but somebody may be called later.
        if self.good >= GOOD_LOOKS && limit < could {
            self.good = 0;
            let more = limit + COME_BACK;
            return Some(if more >= wanted { usize::MAX } else { more });
        }
        None
    }
}

/// Watches for as long as the program runs.
pub async fn watch(limits: Limits, roster: Rc<Roster>) {
    watch_with(limits, roster, |_| {}).await;
}

pub(crate) async fn watch_with(limits: Limits, roster: Rc<Roster>, mut report: impl FnMut(Look)) {
    let mut judge = Judge::default();
    let mut every = tokio::time::interval(LOOK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let seen = look(&limits).await;
        report(seen);
        let trouble = seen.trouble(&limits);
        let (wanted, could) = (roster.asked_for(), roster.could_play());
        let Some(limit) = judge.look(trouble.is_some(), wanted, could, roster.limit()) else { continue };
        match trouble {
            Some(trouble) => log::line("otbot", format!("{trouble}: only {limit} play until it is better")),
            None if limit == usize::MAX => log::line("otbot", "all is well again: everybody may play"),
            None => log::line("otbot", format!("it is better: {limit} may play")),
        }
        roster.set_limit(limit);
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
        let mut limit = usize::MAX;
        let mut look = |trouble: bool, times: u32| {
            for _ in 0..times {
                limit = judge.look(trouble, 15, 15, limit).unwrap_or(limit);
            }
            limit
        };
        assert_eq!(look(true, BAD_LOOKS - 1), usize::MAX, "a short peak is no trouble");
        assert_eq!(look(false, 1), usize::MAX);
        assert_eq!(look(true, BAD_LOOKS), 10);
        assert_eq!(look(true, BAD_LOOKS), 7);
        assert_eq!(look(true, 100 * BAD_LOOKS), 1, "the last one stays");
        assert_eq!(look(false, GOOD_LOOKS), 3);
        assert_eq!(look(false, 5 * GOOD_LOOKS), 13);
        assert_eq!(look(false, GOOD_LOOKS), usize::MAX);
        assert_eq!(judge.look(false, 2, 5, usize::MAX), None);
        let mut lifted = |could: usize| (0..2 * GOOD_LOOKS).find_map(|_| judge.look(false, 2, could, 2));
        assert_eq!(lifted(2), None, "where nobody is called, nobody misses those places");
        assert_eq!(lifted(5), Some(usize::MAX), "those who were called have gone, and others may come");
    }

    #[test]
    fn what_is_seen_is_measured_against_the_limits() {
        let limits = Limits::default();
        assert_eq!(Look::default().trouble(&limits), None, "what cannot be seen is no trouble");
        let fine = Look { load_per_processor: Some(1.0), free_memory_mb: Some(4000), server_pause_ms: Some(20.0) };
        assert_eq!(fine.trouble(&limits), None);
        assert!(Look { server_pause_ms: Some(900.0), ..fine }.trouble(&limits).unwrap().contains("900 ms"));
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
