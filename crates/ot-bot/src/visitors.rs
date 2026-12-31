//! People take one place each. Only the manager sees where they play, so it can
//! give a resting bot near their level and city a turn sooner.

use crate::config::LifeAroundPlayers;
use crate::log;
use crate::pressure;
use crate::rng::Rng;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// The server hears from its players about once a minute.
pub(crate) const LOOK_EVERY: Duration = Duration::from_secs(60);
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
    last_answer: Instant,
    missing: bool,
    /// Previous counts and when each ended.
    recent: Vec<(Instant, usize)>,
    allowed: Option<usize>,
    next_change: Instant,
}

impl Attendance {
    pub fn new(play: usize, fewest: usize) -> Self {
        let now = Instant::now();
        Self {
            play,
            fewest,
            count: 0,
            last_answer: now,
            missing: false,
            recent: Vec::new(),
            allowed: None,
            next_change: now,
        }
    }

    fn look(&mut self, now: Instant, answer: Option<People>) -> Option<(People, usize)> {
        let people = if let Some(people) = answer {
            self.last_answer = now;
            if self.missing {
                log::line("otbot", "the players page answers again");
                self.missing = false;
            }
            people
        } else {
            if !self.missing && now - self.last_answer >= KEEP_COUNT {
                log::line("otbot", "no answer from the players page for ten minutes, counting nobody");
                self.missing = true;
            }
            // Until the first answer the manager handles the one-minute wait.
            self.allowed?;
            People { count: if self.missing { 0 } else { self.count }, near: Vec::new() }
        };

        let places = |count| self.play.saturating_sub(count).max(self.fewest);
        let target = places(people.count);
        let allowed = self.allowed.get_or_insert(target);
        if people.count != self.count {
            self.recent.push((now, self.count));
            if target < *allowed && places(self.count) >= *allowed {
                self.next_change = now + ONE_PLACE;
            }
            self.count = people.count;
        }
        self.recent.retain(|(until, _)| now - *until < BEFORE_RETURN);
        // Arrivals count at once. For returns use the busiest moment of the
        // last ten minutes, so each departure has its own wait.
        let most = self.recent.iter().fold(self.count, |most, &(_, count)| most.max(count));
        if now >= self.next_change && (*allowed > target || *allowed < places(most)) {
            if *allowed > target {
                *allowed -= 1;
            } else {
                *allowed += 1;
            }
            self.next_change = now + ONE_PLACE;
        }
        Some((people, *allowed))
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
        if let Some(update) = attendance.look(now, answer) {
            if seen.send(update).is_err() {
                return;
            }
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
        let Some(name) = player.get("name").and_then(|name| name.as_str()) else { continue };
        if !name.is_empty() && !bots.contains(&name.to_lowercase()) {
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

    fn places(play: usize, fewest: usize) -> impl FnMut(u64, usize) -> usize {
        let start = Instant::now();
        let mut attendance = Attendance::new(play, fewest);
        move |minute, count| {
            let people = People { count, near: Vec::new() };
            attendance.look(start + Duration::from_secs(minute * 60), Some(people)).unwrap().1
        }
    }

    #[test]
    fn the_first_answer_sets_the_number_and_later_arrivals_take_one_place_every_two_minutes() {
        let mut allowed = places(6, 2);
        assert_eq!(allowed(0, 1), 5);
        assert_eq!(allowed(1, 3), 5);
        assert_eq!(allowed(2, 4), 5);
        assert_eq!(allowed(3, 10), 4);
        assert_eq!(allowed(4, 10), 4);
        assert_eq!(allowed(5, 10), 3);
        assert_eq!(allowed(7, 10), 2);
        assert_eq!(allowed(9, 10), 2);
        assert_eq!(places(6, 2)(0, 20), 2);
    }

    #[test]
    fn when_one_person_leaves_every_eight_minutes_each_place_comes_back_ten_minutes_later() {
        let mut allowed = places(10, 3);
        for minute in 0u64..=34 {
            let count = 4 - (minute / 8).min(3) as usize;
            let back = [18, 26, 34].into_iter().filter(|at| minute >= *at).count();
            assert_eq!(allowed(minute, count), 6 + back, "minute {minute}");
        }
    }

    #[test]
    fn one_person_comes_and_goes_every_five_minutes_while_two_stay() {
        let mut allowed = places(10, 3);
        for minute in 0..30 {
            let count = if minute % 10 < 5 { 3 } else { 2 };
            assert_eq!(allowed(minute, count), 7, "minute {minute}");
        }
        assert_eq!(allowed(35, 2), 8);
        assert_eq!(allowed(36, 0), 8);
        assert_eq!(allowed(46, 0), 9);
        assert_eq!(allowed(47, 0), 9);
        assert_eq!(allowed(48, 0), 10);
    }

    #[test]
    fn a_short_visit_changes_nothing_and_a_longer_one_can_take_the_last_place() {
        let mut allowed = places(1, 0);
        assert_eq!(allowed(0, 0), 1);
        assert_eq!(allowed(1, 1), 1);
        assert_eq!(allowed(2, 0), 1);
        assert_eq!(allowed(3, 1), 1);
        assert_eq!(allowed(4, 1), 1);
        assert_eq!(allowed(5, 1), 0);
        assert_eq!(allowed(6, 0), 0);
        assert_eq!(allowed(16, 0), 1);
    }

    #[test]
    fn a_missing_page_keeps_the_count_for_ten_minutes() {
        let mut attendance = Attendance::new(3, 1);
        let start = Instant::now();
        let minute = |n: u64| start + Duration::from_secs(n * 60);
        let one = || People { count: 1, near: vec![at(0, 12)] };
        assert_eq!(attendance.look(start, None), None);
        assert_eq!(attendance.look(minute(2), Some(one())), Some((one(), 2)));
        assert_eq!(attendance.look(minute(11), None), Some((People { count: 1, near: vec![] }, 2)));
        assert!(!attendance.missing);
        assert_eq!(attendance.look(minute(12), None), Some((People::default(), 2)));
        assert!(attendance.missing);
        assert_eq!(attendance.look(minute(21), None), Some((People::default(), 2)));
        assert_eq!(attendance.look(minute(22), None), Some((People::default(), 3)));
        assert_eq!(attendance.look(minute(23), Some(one())), Some((one(), 3)));
        assert!(!attendance.missing);
    }

    #[test]
    fn the_page_tells_city_and_level_of_people_and_leaves_out_the_bots() {
        let cities = ["Thais", "Carlin", "Port Hope"].map(String::from);
        let bots = HashSet::from(["bot one".to_string()]);
        let body = r#"{"players": [
            {"name": "Ana", "level": 12, "position": {"near": "west of Carlin"}},
            {"name": "Bot One", "level": 30, "position": {"near": "Thais"}},
            {"name": "Ben", "level": 40, "position": null},
            {"level": 33, "position": {"near": "Thais"}},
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
