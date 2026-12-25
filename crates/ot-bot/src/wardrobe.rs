//! What each bot wears. A bot that has never chosen opens the outfit window, as
//! a player does, and picks a style and four colours from what the server says
//! its character may wear. The choice is written to a small file beside the
//! program's other running state, so it is the same bot after a restart; once
//! in many days it changes its look, as people do.

use crate::rng::Rng;
use crate::world::{Event, World};
use ot_data::Sex;
use ot_game::Deed;
use ot_game::Outfit;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A bot that has just come into the game looks at itself after this long.
const SETTLE_SECONDS: f64 = 12.0;
/// How long the outfit window is waited for, and when it is asked for again.
const ANSWER_SECONDS: f64 = 10.0;
const AGAIN_SECONDS: f64 = 600.0;
const DAY: f64 = 86_400.0;

/// How often bots change their look: `[looks.outfit]` in the behavior files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutfitDefs {
    /// A look is kept for a number of days between these two.
    pub keep_days: (f64, f64),
    /// How likely a change of style comes with new colours.
    pub new_colours: f64,
}

impl Default for OutfitDefs {
    fn default() -> Self {
        Self { keep_days: (10.0, 45.0), new_colours: 0.4 }
    }
}

/// One bot's look, and when it will want another (seconds since 1970).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub outfit: Outfit,
    pub until: u64,
}

/// Who a bot is, as far as clothes go.
#[derive(Clone, Debug, Default)]
pub struct Figure {
    /// From the bots file. `None` in tests that are not about clothes.
    pub sex: Option<Sex>,
    /// Whose looks are whose, from the server's files.
    pub looks: Rc<HashMap<u16, Sex>>,
}

impl Figure {
    /// Whether it wears this style. One the files do not know is nobody's in
    /// particular.
    fn wears(&self, style: u16) -> bool {
        match (self.sex, self.looks.get(&style)) {
            (Some(sex), Some(whose)) => sex == *whose,
            _ => true,
        }
    }
}

/// The looks of all bots, by lower-case name, and the file they are kept in.
#[derive(Debug, Default)]
pub struct Wardrobe {
    path: Option<PathBuf>,
    looks: BTreeMap<String, Look>,
}

impl Wardrobe {
    /// Reads the file; one that is not there yet is an empty wardrobe.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Self { path: Some(path.to_path_buf()), looks: text.lines().filter_map(parse).collect() }
    }

    pub fn look(&self, name: &str) -> Option<Look> {
        self.looks.get(&name.to_lowercase()).copied()
    }

    /// Remembers the look and writes the file. A file that cannot be written
    /// costs the bot its memory of the look, nothing else.
    pub fn keep(&mut self, name: &str, look: Look) {
        self.looks.insert(name.to_lowercase(), look);
        self.write();
    }

    /// Hands the looks of renamed characters, `(old, new)`, to their new names.
    pub fn rename(&mut self, names: &[(String, String)]) {
        let mut moved = false;
        for (old, new) in names.iter().filter(|(old, new)| !old.eq_ignore_ascii_case(new)) {
            if let Some(look) = self.looks.remove(&old.to_lowercase()) {
                self.looks.insert(new.to_lowercase(), look);
                moved = true;
            }
        }
        if moved {
            self.write();
        }
    }

    fn write(&self) {
        if let Some(path) = &self.path {
            let lines: Vec<String> = self.looks.iter().map(|(name, look)| line(name, look)).collect();
            let fresh = path.with_extension("new");
            let written = std::fs::write(&fresh, lines.join("\n") + "\n").and_then(|()| std::fs::rename(&fresh, path));
            if let Err(error) = written {
                crate::log::line("otbot", format!("could not write {}: {error}", path.display()));
            }
        }
    }
}

fn line(name: &str, look: &Look) -> String {
    let o = &look.outfit;
    format!("{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", o.look_type, o.head, o.body, o.legs, o.feet, o.addons, look.until)
}

fn parse(line: &str) -> Option<(String, Look)> {
    let mut parts = line.split('\t');
    let name = parts.next().filter(|name| !name.is_empty())?.to_string();
    let mut number = || parts.next()?.trim().parse::<u64>().ok();
    let (look_type, head, body, legs, feet, addons, until) =
        (number()?, number()?, number()?, number()?, number()?, number()?, number()?);
    let byte = |n: u64| u8::try_from(n).ok();
    let outfit = Outfit {
        look_type: u16::try_from(look_type).ok()?,
        head: byte(head)?,
        body: byte(body)?,
        legs: byte(legs)?,
        feet: byte(feet)?,
        addons: byte(addons)?,
        ..Outfit::default()
    };
    Some((name, Look { outfit, until }))
}

/// Seconds since 1970, by the machine's clock.
pub fn today() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Whether two outfits look the same to somebody standing next to them.
fn same(a: &Outfit, b: &Outfit) -> bool {
    (a.look_type, a.head, a.body, a.legs, a.feet, a.addons) == (b.look_type, b.head, b.body, b.legs, b.feet, b.addons)
}

/// The look to take from what the server offers: `(style, name, addons)` each.
/// A bot with a look keeps its colours unless the dice say otherwise, and
/// takes another style when there is one. The colours of the game's palette
/// are numbered 0 to `last_colour`.
pub fn choose(
    offered: &[(u16, String, u8)],
    old: Option<Outfit>,
    defs: &OutfitDefs,
    last_colour: u8,
    rng: &mut Rng,
) -> Option<Outfit> {
    let other: Vec<&(u16, String, u8)> =
        offered.iter().filter(|(style, _, _)| old.is_none_or(|old| old.look_type != *style)).collect();
    let styles: Vec<&(u16, String, u8)> = if other.is_empty() { offered.iter().collect() } else { other };
    let (look_type, _, addons) = *styles.get(rng.int(0, styles.len() as i64 - 1).max(0) as usize)?;
    let mut colour = || rng.int(0, i64::from(last_colour)) as u8;
    let fresh = Outfit {
        look_type: *look_type,
        head: colour(),
        body: colour(),
        legs: colour(),
        feet: colour(),
        addons: *addons,
        ..Outfit::default()
    };
    Some(match old {
        Some(old) if !rng.chance(defs.new_colours) => {
            Outfit { head: old.head, body: old.body, legs: old.legs, feet: old.feet, ..fresh }
        }
        _ => fresh,
    })
}

/// Sees to one bot's look for one session.
#[derive(Debug, Default)]
pub struct Dresser {
    since: Option<f64>,
    asked: Option<f64>,
    next_look: f64,
    done: bool,
}

impl Dresser {
    /// Looks at what the bot wears, once it has settled in and nothing is at
    /// it: puts on again what it chose before, or asks for the outfit window
    /// when it has never chosen or the time for a change has come. Says so
    /// when it had to put its look on again.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        world: &World,
        name: &str,
        figure: &Figure,
        wardrobe: &RefCell<Wardrobe>,
        calm: bool,
        now: f64,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        let since = *self.since.get_or_insert(now);
        if self.done || !calm || now - since < SETTLE_SECONDS || now < self.next_look {
            return None;
        }
        if let Some(asked) = self.asked {
            if now - asked > ANSWER_SECONDS {
                (self.asked, self.next_look) = (None, now + AGAIN_SECONDS);
            }
            return None;
        }
        let wears = world.me().map(|me| me.outfit)?;
        match wardrobe.borrow().look(name) {
            Some(look) if today() < look.until && figure.wears(look.outfit.look_type) => {
                self.done = true;
                if !same(&wears, &look.outfit) {
                    out.push(Deed::SetOutfit(look.outfit));
                    return Some("puts on their own outfit again".into());
                }
            }
            _ => {
                out.push(Deed::RequestOutfit);
                self.asked = Some(now);
            }
        }
        None
    }

    /// The outfit window, if the bot asked for it: the choice is made, sent and
    /// remembered. Says what was chosen, for the log.
    #[allow(clippy::too_many_arguments)]
    pub fn on_events(
        &mut self,
        events: &[Event],
        name: &str,
        figure: &Figure,
        wardrobe: &RefCell<Wardrobe>,
        defs: &OutfitDefs,
        last_colour: u8,
        rng: &mut Rng,
        out: &mut Vec<Deed>,
    ) -> Option<String> {
        self.asked?;
        let offered = events.iter().find_map(|event| match event {
            Event::OutfitsOffered { outfits, .. } => Some(outfits),
            _ => None,
        })?;
        (self.asked, self.done) = (None, true);
        let old = wardrobe.borrow().look(name).map(|look| look.outfit);
        let own: Vec<(u16, String, u8)> =
            offered.iter().filter(|(style, _, _)| figure.wears(*style)).cloned().collect();
        if own.is_empty() {
            // The server takes the character for somebody else; nothing a player
            // can do about it.
            let sex = figure.sex.map_or("", Sex::name);
            return Some(format!("finds no {sex} outfit in the outfit window, and changes nothing"));
        }
        let outfit = choose(&own, old, defs, last_colour, rng)?;
        let days = rng.range(defs.keep_days.0, defs.keep_days.1.max(defs.keep_days.0));
        out.push(Deed::SetOutfit(outfit));
        wardrobe.borrow_mut().keep(name, Look { outfit, until: today() + (days * DAY) as u64 });
        let style = offered.iter().find(|(style, _, _)| *style == outfit.look_type).map_or("?", |(_, name, _)| name);
        Some(format!("{} outfit: {style}", if old.is_some() { "changes its" } else { "chooses an" }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last colour of the palette, under the rules of the default profile.
    fn last_colour() -> u8 {
        crate::profile::rules().characters.last_colour
    }

    fn offered() -> Vec<(u16, String, u8)> {
        vec![(128, "Citizen".into(), 0), (129, "Hunter".into(), 3), (131, "Knight".into(), 1)]
    }

    #[test]
    fn a_new_bot_takes_a_style_it_is_offered_and_colours_of_the_palette() {
        let mut rng = Rng::seeded(7);
        let mut styles = std::collections::HashSet::new();
        for _ in 0..200 {
            let outfit = choose(&offered(), None, &OutfitDefs::default(), last_colour(), &mut rng).unwrap();
            let (_, _, addons) =
                offered().into_iter().find(|(style, _, _)| *style == outfit.look_type).expect("offered");
            assert_eq!(outfit.addons, addons);
            assert!([outfit.head, outfit.body, outfit.legs, outfit.feet].iter().all(|c| *c <= last_colour()));
            styles.insert((outfit.look_type, outfit.head));
        }
        assert!(styles.len() > 100, "the same few looks again and again");
        assert_eq!(choose(&[], None, &OutfitDefs::default(), last_colour(), &mut rng), None);
    }

    #[test]
    fn a_renamed_bot_wears_what_it_wore() {
        let look = Look { outfit: Outfit { look_type: 129, head: 10, ..Outfit::default() }, until: 5 };
        let mut wardrobe = Wardrobe::default();
        wardrobe.keep("Bot One", look);
        for _ in 0..2 {
            wardrobe.rename(&[("Bot One".into(), "Edda Rook".into())]);
            assert_eq!((wardrobe.look("edda rook"), wardrobe.look("Bot One")), (Some(look), None));
        }
    }

    #[test]
    fn a_change_is_another_style_and_often_the_old_colours() {
        let mut rng = Rng::seeded(7);
        let old = Outfit { look_type: 129, head: 10, body: 20, legs: 30, feet: 40, addons: 3, ..Outfit::default() };
        let defs = OutfitDefs { new_colours: 0.0, ..OutfitDefs::default() };
        for _ in 0..50 {
            let new = choose(&offered(), Some(old), &defs, last_colour(), &mut rng).unwrap();
            assert_ne!(new.look_type, old.look_type);
            assert_eq!((new.head, new.body, new.legs, new.feet), (10, 20, 30, 40));
        }
        // With one style to its name, the bot keeps it.
        let only = [(129, "Hunter".to_string(), 3)];
        assert_eq!(choose(&only, Some(old), &defs, last_colour(), &mut rng), Some(old));
    }

    #[test]
    fn the_wardrobe_is_the_same_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("otbot-wardrobe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wardrobe.txt");
        let look = Look {
            outfit: Outfit { look_type: 131, head: 1, body: 2, legs: 3, feet: 132, addons: 1, ..Outfit::default() },
            until: 2_000_000_000,
        };
        let mut wardrobe = Wardrobe::load(&path);
        assert_eq!(wardrobe.look("Ana Rook"), None);
        wardrobe.keep("Ana Rook", look);
        wardrobe.keep("Bo", Look { until: 5, ..look });
        let again = Wardrobe::load(&path);
        assert_eq!(again.look("ana rook"), Some(look));
        assert_eq!(again.look("Bo").map(|look| look.until), Some(5));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bot_wears_only_what_fits_who_it_is() {
        let looks = [(128, Sex::Male), (129, Sex::Male), (136, Sex::Female), (137, Sex::Female)];
        let figure = Figure { sex: Some(Sex::Female), looks: Rc::new(looks.into()) };
        let mans = Outfit { look_type: 128, head: 9, ..Outfit::default() };
        let wardrobe = RefCell::new(Wardrobe::default());
        wardrobe.borrow_mut().keep("Mira", Look { outfit: mans, until: u64::MAX });
        let world = crate::world::tests::world();
        let mut rng = Rng::seeded(3);
        // What she wore before is not hers: she looks for something else at once.
        let mut ask = |styles: &[u16]| {
            let (mut dresser, mut out) = (Dresser::default(), Vec::new());
            dresser.tick(&world, "Mira", &figure, &wardrobe, true, 0.0, &mut out);
            dresser.tick(&world, "Mira", &figure, &wardrobe, true, SETTLE_SECONDS, &mut out);
            assert_eq!(out, [Deed::RequestOutfit]);
            let outfits = styles.iter().map(|style| (*style, format!("Style {style}"), 0)).collect();
            let offer = Event::OutfitsOffered { current: mans, outfits };
            out.clear();
            let defs = OutfitDefs::default();
            let said =
                dresser.on_events(&[offer], "Mira", &figure, &wardrobe, &defs, last_colour(), &mut rng, &mut out);
            (said.unwrap(), out)
        };
        let (said, out) = ask(&[128, 129]);
        assert!(said.contains("no female outfit") && out.is_empty(), "{said}");
        let (_, out) = ask(&[128, 129, 136, 137]);
        assert!(matches!(out[..], [Deed::SetOutfit(outfit)] if [136, 137].contains(&outfit.look_type)), "{out:?}");
    }
}
