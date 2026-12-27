//! A switch, off unless the settings turn it on: where people play, a bot near their
//! level that is resting there comes back into the game a little sooner.
//!
//! This part is outside of the bots. It learns from the game server's page about who is
//! online in which city somebody plays and at about which level, keeps no more than
//! that, and for no longer than until the next look. The bot that comes back is told
//! nothing: it is as free as all the others.

use crate::config::LifeAroundPlayers;
use crate::pressure;
use crate::rng::Rng;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::mpsc;

/// The server hears from its players about once a minute.
const LOOK_EVERY: Duration = Duration::from_secs(60);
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
    fn suits(&self, other: &Whereabouts) -> bool {
        let band = |level: u32| BANDS.iter().filter(|start| **start <= level).count();
        self.city == other.city && band(self.level) == band(other.level)
    }
}

/// Reads the page for as long as the program runs, and passes on where people play.
pub async fn watch(
    settings: LifeAroundPlayers,
    bots: Rc<RefCell<HashSet<String>>>,
    cities: Vec<String>,
    seen: mpsc::UnboundedSender<Vec<Whereabouts>>,
) {
    let Some((host, page)) = pressure::address(&settings.players_page) else { return };
    let mut every = tokio::time::interval(LOOK_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        // No answer, or one that cannot be read, is no news.
        let Some(body) = pressure::ask(&host, &page).await else { continue };
        let people = read(&body, &bots.borrow(), &cities);
        if !people.is_empty() && seen.send(people).is_err() {
            return;
        }
    }
}

/// Where the people on this page are, without the program's own `bots` (small letters).
/// Whoever it does not say a known city of is left out.
fn read(body: &str, bots: &HashSet<String>, cities: &[String]) -> Vec<Whereabouts> {
    let page = pressure::json(body);
    let players = page.as_ref().and_then(|page| page.get("players")?.as_array());
    let whereabouts = |player: &serde_json::Value| {
        if bots.contains(&player.get("name")?.as_str()?.to_lowercase()) {
            return None;
        }
        let near = player.get("position")?.get("near")?.as_str()?.to_lowercase();
        let named = cities.iter().enumerate().filter(|(_, city)| near.contains(&city.to_lowercase()));
        let (city, _) = named.max_by_key(|(_, city)| city.len())?;
        Some(Whereabouts { city, level: u32::try_from(player.get("level")?.as_u64()?).ok()? })
    };
    players.into_iter().flatten().filter_map(whereabouts).collect()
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

    fn at(city: usize, level: u32) -> Whereabouts {
        Whereabouts { city, level }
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
        assert_eq!(read(body, &bots, &cities), [at(1, 12), at(2, 55)]);
        for other in ["", "{}", "{\"players\": 3}", "busy"] {
            assert_eq!(read(other, &bots, &cities), [], "{other}");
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
