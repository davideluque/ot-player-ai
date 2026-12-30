//! People take one place each. Only the manager sees where they play, so it can
//! give a resting bot near their level and city a turn sooner.

use crate::config::LifeAroundPlayers;
use crate::pressure;
use crate::rng::Rng;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// The server hears from its players about once a minute.
const LOOK_EVERY: Duration = Duration::from_secs(60);
pub(crate) const ONE_PLACE: Duration = Duration::from_secs(2 * 60);
const BEFORE_RETURN: Duration = Duration::from_secs(10 * 60);
const KEEP_COUNT: Duration = Duration::from_secs(10 * 60);
/// Where each band of levels begins: people of one band can hunt together.
const BANDS: [u32; 7] = [1, 8, 20, 50, 100, 200, 400];
/// How likely one comes at a look where nobody of that band is about. The more there
/// are, the less likely, but it is never settled how many.
const COMES: f64 = 0.25;

/// Somebody in the game, or a bot that could be: near which city, and at which level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Whereabouts {
    pub city: usize,
    pub level: u32,
}

impl Whereabouts {
    pub fn suits(&self, other: &Whereabouts) -> bool {
        let band = |level: u32| BANDS.iter().filter(|start| **start <= level).count();
        self.level > 0 && self.city == other.city && band(self.level) == band(other.level)
    }
}

/// Count everyone, even when the page cannot say where they are.
#[derive(Debug, Default, PartialEq)]
pub struct People {
    pub count: usize,
    pub near: Vec<Whereabouts>,
}

/// The number of bot places follows the page a little at a time.
/// No names or positions survive a look.
pub struct Attendance {
    play: usize,
    fewest: usize,
    count: usize,
    last_answer: Option<Instant>,
    allowed: usize,
    next_change: Option<Instant>,
}

impl Attendance {
    pub fn new(play: usize, fewest: usize) -> Self {
        Self { play, fewest, count: 0, last_answer: None, allowed: play, next_change: None }
    }

    fn look(&mut self, now: Instant, answer: Option<People>) -> (People, usize) {
        let people = match answer {
            Some(people) => {
                self.last_answer = Some(now);
                people
            }
            None if self.last_answer.is_some_and(|at| now - at < KEEP_COUNT) => {
                People { count: self.count, near: Vec::new() }
            }
            None => People::default(),
        };
        let places = |count| self.play.saturating_sub(count).max(self.fewest);
        let target = places(people.count);
        let before = places(self.count);
        // More arrivals do not put off a departure already due.
        if target == self.allowed {
            self.next_change = None;
        } else if target < self.allowed && before >= self.allowed {
            self.next_change = Some(now + ONE_PLACE);
        } else if target > self.allowed && people.count != self.count {
            self.next_change = Some(now + BEFORE_RETURN);
        }
        if self.next_change.is_some_and(|at| now >= at) {
            if target < self.allowed {
                self.allowed -= 1;
            } else {
                self.allowed += 1;
            }
            self.next_change = (self.allowed != target).then_some(now + ONE_PLACE);
        }
        self.count = people.count;
        (people, self.allowed)
    }
}

/// Reads the page for as long as the program runs, and passes on where people play.
pub async fn watch(
    settings: LifeAroundPlayers,
    bots: Rc<RefCell<HashSet<String>>>,
    cities: Vec<String>,
    mut attendance: Attendance,
    seen: mpsc::UnboundedSender<(People, usize)>,
) {
    let Some((host, page)) = pressure::address(&settings.players_page) else { return };
    let mut every = tokio::time::interval(LOOK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let now = every.tick().await;
        let body = pressure::ask(&host, &page).await;
        let answer = body.and_then(|body| read(&body, &bots.borrow(), &cities));
        if seen.send(attendance.look(now, answer)).is_err() {
            return;
        }
    }
}

/// Where the people on this page are, without the program's own `bots` (small letters).
/// `None` when it is no such page.
fn read(body: &str, bots: &HashSet<String>, cities: &[String]) -> Option<People> {
    let page = pressure::json(body)?;
    let players = page.get("players")?.as_array()?;
    let whereabouts = |player: &serde_json::Value| {
        let near = player.get("position")?.get("near")?.as_str()?.to_lowercase();
        let named = cities.iter().enumerate().filter(|(_, city)| near.contains(&city.to_lowercase()));
        let (city, _) = named.max_by_key(|(_, city)| city.len())?;
        // An unknown level still tells us which city to leave alone.
        let level = player.get("level").and_then(|n| n.as_u64()).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        Some(Whereabouts { city, level })
    };
    let mut people = People::default();
    for player in players {
        if !bots.contains(&player.get("name")?.as_str()?.to_lowercase()) {
            people.count += 1;
            people.near.extend(whereabouts(player));
        }
    }
    Some(people)
}

/// Who of those that `rest` comes back at this look, if anybody does: near one of the
/// `people`, where so many bots `play` already.
pub fn who_comes<'a>(
    people: &[Whereabouts],
    play: &[Whereabouts],
    rest: &'a [(String, Whereabouts)],
    rng: &mut Rng,
) -> Option<&'a str> {
    let one = *rng.pick(people)?;
    let about = play.iter().filter(|bot| bot.suits(&one)).count();
    if rng.range(0.0, 1.0) >= COMES / (1.0 + about as f64) {
        return None;
    }
    let suiting: Vec<&str> = rest.iter().filter(|(_, bot)| bot.suits(&one)).map(|(name, _)| name.as_str()).collect();
    rng.pick(&suiting).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn at(city: usize, level: u32) -> Whereabouts {
        Whereabouts { city, level }
    }

    #[test]
    fn one_place_every_two_minutes_and_ten_quiet_minutes_before_any_come_back() {
        let start = Instant::now();
        let mut attendance = Attendance::new(6, 2);
        let mut allowed = |minute: u64, count| {
            attendance.look(start + Duration::from_secs(minute * 60), Some(People { count, near: Vec::new() })).1
        };
        assert_eq!(allowed(0, 1), 6);
        assert_eq!(allowed(1, 3), 6);
        assert_eq!(allowed(2, 4), 5);
        assert_eq!(allowed(3, 10), 5);
        assert_eq!(allowed(4, 10), 4);
        assert_eq!(allowed(6, 10), 3);
        assert_eq!(allowed(8, 10), 2);
        assert_eq!(allowed(10, 10), 2, "even a full world keeps a few places");
        assert_eq!(allowed(11, 0), 2);
        assert_eq!(allowed(12, 10), 2, "somebody logged straight back in");
        assert_eq!(allowed(13, 1), 2);
        assert_eq!(allowed(22, 1), 2);
        assert_eq!(allowed(23, 1), 3);
        assert_eq!(allowed(24, 1), 3);
        assert_eq!(allowed(25, 1), 4);
        assert_eq!(allowed(27, 1), 5);
        assert_eq!(allowed(29, 1), 5);
        assert_eq!(allowed(30, 0), 5);
        assert_eq!(allowed(31, 4), 5);
        assert_eq!(allowed(33, 4), 4, "no wait for a return that is no longer wanted");
    }

    #[test]
    fn a_short_visit_changes_nothing_and_a_longer_one_can_take_the_last_place() {
        let start = Instant::now();
        let mut attendance = Attendance::new(1, 0);
        let mut places = |minute: u64, count| {
            let page = People { count, near: Vec::new() };
            attendance.look(start + Duration::from_secs(minute * 60), Some(page)).1
        };
        assert_eq!(places(0, 1), 1);
        assert_eq!(places(1, 0), 1);
        assert_eq!(places(2, 1), 1);
        assert_eq!(places(3, 1), 1);
        assert_eq!(places(4, 1), 0);
        assert_eq!(places(5, 0), 0);
        assert_eq!(places(15, 0), 1);
    }

    #[test]
    fn a_missing_page_keeps_the_count_for_ten_minutes() {
        let mut attendance = Attendance::new(3, 1);
        let start = Instant::now();
        let mut look = |minute: u64, page| attendance.look(start + Duration::from_secs(minute * 60), page);
        let one = People { count: 1, near: vec![at(0, 12)] };
        assert_eq!(look(0, Some(one)).1, 3);
        assert_eq!(look(2, None).1, 2);
        assert_eq!(look(9, None), (People { count: 1, near: vec![] }, 2));
        assert_eq!(look(10, None), (People::default(), 2));
        assert_eq!(look(19, None).1, 2);
        assert_eq!(look(20, None).1, 3);
    }

    #[test]
    fn the_page_tells_city_and_level_of_people_and_leaves_out_the_bots() {
        let cities = ["Thais", "Carlin", "Port Hope"].map(String::from);
        let bots = HashSet::from(["bot one".to_string()]);
        let body = r#"{"players": [
            {"name": "Ana", "level": 12, "position": {"near": "west of Carlin"}},
            {"name": "Bot One", "level": 30, "position": {"near": "Thais"}},
            {"name": "Ben", "level": 40, "position": null},
            {"name": "Cyd", "level": 55, "position": {"near": "Port Hope, underground"}},
            {"name": "Dee", "level": 9, "position": {"near": "somewhere else"}},
            {"name": "Eve", "position": {"near": "Thais"}}
        ]}"#;
        assert_eq!(read(body, &bots, &cities), Some(People { count: 5, near: vec![at(1, 12), at(2, 55), at(0, 0)] }));
        assert_eq!(read("{\"players\": []}", &bots, &cities), Some(People::default()), "nobody plays");
        for other in ["", "{}", "{\"players\": 3}", "busy"] {
            assert_eq!(read(other, &bots, &cities), None, "no news: {other}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn it_also_tells_that_nobody_plays_any_more() {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let players_page = format!("http://{}/players", server.local_addr().unwrap());
        let settings = LifeAroundPlayers { enabled: true, players_page };
        let (seen, mut told) = mpsc::unbounded_channel();
        let answered = async {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut request = [0u8; 512];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            stream.write_all(b"HTTP/1.0 200 OK\r\n\r\n{\"players\": []}").await.unwrap();
            drop(stream);
            told.recv().await
        };
        let watching = watch(settings, Rc::default(), Vec::new(), Attendance::new(3, 1), seen);
        tokio::select! {
            () = watching => panic!("it looks for as long as the program runs"),
            people = answered => assert_eq!(people, Some((People::default(), 3))),
        }
    }

    #[test]
    fn one_of_their_level_and_city_comes_and_seldom_where_there_are_many() {
        let mut rng = Rng::seeded(7);
        let rest = [("Far".to_string(), at(0, 12)), ("High".to_string(), at(1, 60)), ("Right".to_string(), at(1, 19))];
        let mut comes = |play: &[Whereabouts], rest: &[(String, Whereabouts)]| {
            let who = (0..1000).filter_map(|_| who_comes(&[at(1, 8)], play, rest, &mut rng).map(str::to_string));
            who.collect::<Vec<_>>()
        };
        let alone = comes(&[], &rest);
        assert!(alone.iter().all(|name| name == "Right") && (180..320).contains(&alone.len()), "{}", alone.len());
        let crowded = comes(&[at(1, 10); 4], &rest).len();
        assert!((20..90).contains(&crowded), "{crowded}");
        let elsewhere = comes(&[at(0, 10); 4], &rest).len();
        assert!((180..320).contains(&elsewhere), "those in another city do not count: {elsewhere}");
        assert!(comes(&[], &rest[..2]).is_empty());
        assert_eq!(who_comes(&[], &[], &rest, &mut Rng::seeded(1)), None, "nobody plays");
    }
}
