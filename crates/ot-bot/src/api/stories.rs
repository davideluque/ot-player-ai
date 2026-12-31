//! A story has one line for the log and sometimes a shorter one for the reader.

use super::view::{Happening, Named};
use ot_game::Position;

#[derive(Clone, Debug)]
pub struct Story {
    pub(crate) log: String,
    text: Wording,
    topic: Option<Named>,
    kind: &'static str,
}

#[derive(Clone, Debug)]
enum Wording {
    Same,
    Rephrased(String),
    Shorter(String),
}

#[derive(Clone, Copy)]
pub(crate) enum Topic {
    Hunt,
    Fight,
    Help,
    Trade,
    Travel,
}

impl Topic {
    pub(crate) fn story(self, text: impl Into<Story>) -> Story {
        let id = match self {
            Self::Hunt => "hunt",
            Self::Fight => "fight",
            Self::Help => "help",
            Self::Trade => "trade",
            Self::Travel => "travel",
        };
        Story { topic: Some(Named::of(id)), ..text.into() }
    }

    pub(crate) fn failed(self, what: String, why: &str) -> Story {
        let log = format!("{what}: {why}");
        let reason = reason(why);
        if reason == why {
            self.story(log)
        } else {
            self.story(format!("{what}: {reason}")).in_log(log)
        }
    }
}

impl From<String> for Story {
    fn from(log: String) -> Self {
        #[cfg(test)]
        assert_plain(&log);
        Self { log, text: Wording::Same, topic: None, kind: "story" }
    }
}

impl From<&str> for Story {
    fn from(line: &str) -> Self {
        line.to_string().into()
    }
}

fn near(town: Option<&str>) -> String {
    town.filter(|name| !name.is_empty()).map_or(String::new(), |name| format!(" near {name}"))
}

fn reason(why: &str) -> &str {
    match why {
        "no way there that the bot knows of" | "there is no way" | "no route" => "finds no way there",
        "going in circles" => "keeps going in circles",
        "not getting anywhere" => "gets nowhere",
        _ => why,
    }
}

fn giving_up(goal: &str) -> String {
    match goal {
        "hang_out" => "standing about".into(),
        "hunt" => "hunting".into(),
        "shop" => "shopping".into(),
        "bank" => "going to the bank".into(),
        "meet_people" => "meeting people".into(),
        "travel" => "travelling".into(),
        "rest" => "resting".into(),
        "restock" => "stocking up".into(),
        "log_off" => "logging off".into(),
        "sleep" => "going to bed".into(),
        _ => format!("the plan to {}", Named::of(goal).label),
    }
}

impl Story {
    /// Only the wording changes. The log has nothing more to tell.
    pub(crate) fn in_log(mut self, log: String) -> Self {
        self.text = Wording::Rephrased(std::mem::replace(&mut self.log, log));
        self
    }

    fn detail(mut self, log: String) -> Self {
        if self.log != log {
            self.text = Wording::Shorter(std::mem::replace(&mut self.log, log));
        }
        self
    }

    pub(crate) fn plan(goal: Option<&str>, reason: &str) -> Self {
        let topic = goal.map(Named::of);
        let text = match &topic {
            Some(goal) if goal.id == "bank" => "wants to go to the bank now".into(),
            Some(goal) => format!("wants to {} now", goal.label),
            None => "has nothing in mind right now".into(),
        };
        let log = format!("turns to: {} ({reason})", goal.unwrap_or("nothing"));
        Self { topic, kind: "plan", ..Self::from(text).detail(log) }
    }

    /// `why` follows the rest of the sentence, or is empty.
    pub(crate) fn ground(at: Position, monster: Option<&str>, town: Option<&str>, why: &str) -> Self {
        let Position { x, y, z } = at;
        let most = monster.map(str::to_lowercase);
        let what = most.as_ref().map_or(String::new(), |name| format!(" ({name})"));
        let hunt = most.map_or("goes hunting".into(), |name| format!("hunts {name}"));
        Topic::Hunt
            .story(format!("{hunt}{}{why}", near(town)))
            .detail(format!("chooses the hunting ground at {x}, {y}, {z}{what}{why}"))
    }

    fn abandoned(goal: &str, text: String) -> Self {
        match goal {
            "hunt" => Topic::Hunt.story(text),
            "shop" | "bank" | "restock" => Topic::Trade.story(text),
            "travel" => Topic::Travel.story(text),
            _ => text.into(),
        }
    }

    pub(crate) fn gives_up(goal: &str, step: &str, walk: Option<String>, failure: Option<&str>) -> Self {
        let walk = walk.map(|why| format!("; the walk: {why}")).unwrap_or_default();
        let why = failure.map_or(String::new(), |why| format!(": {}", reason(why)));
        Self::abandoned(goal, format!("gives up {}{why}", giving_up(goal)))
            .detail(format!("gives up on {goal} (at: {step}{walk})"))
    }

    pub(crate) fn stuck(tries: u32, town: Option<&str>, log: String) -> Self {
        Self::from(format!("is stuck{} after {tries} tries", near(town))).detail(log)
    }

    pub(crate) fn stuck_on(goal: Option<&str>, town: Option<&str>, log: String) -> Self {
        let what = goal.map_or("the errand".into(), giving_up);
        Self::abandoned(goal.unwrap_or_default(), format!("gives up {what}{}: gets nowhere", near(town))).detail(log)
    }

    pub(crate) fn stuck_in_fight(running: bool, town: Option<&str>, log: String) -> Self {
        let what = if running { "tries another way to escape" } else { "gives up the fight" };
        Topic::Fight.story(format!("{what}{}: gets nowhere", near(town))).detail(log)
    }

    pub(crate) fn defence(text: String, odds: &str) -> Self {
        let log = format!("{text} ({odds})");
        Topic::Fight.story(text).detail(log)
    }

    pub(crate) fn attack(text: String, odds: &str) -> Self {
        let log = format!("{text}: {odds}");
        Topic::Fight.story(text).detail(log)
    }

    pub(crate) fn leaves_skull(colour: &str) -> Self {
        Topic::Hunt.story(format!("leaves because of a player with a {colour} skull"))
    }

    pub(crate) fn asked_to_leave(name: &str, action: &str) -> Self {
        let request = format!("asked by {name} to leave the place, and {action}");
        Topic::Hunt.story(format!("is {request}")).in_log(format!("was {request}"))
    }

    pub(crate) fn helped(name: &str) -> Self {
        Topic::Help.story(format!("gets help from {name}")).in_log(format!("{name} came to their help"))
    }

    pub(crate) fn at(self, place: Option<Position>) -> Happening {
        let (text, detail) = match self.text {
            Wording::Same => (self.log, None),
            Wording::Rephrased(text) => (text, None),
            Wording::Shorter(text) => (text, Some(self.log)),
        };
        Happening { topic: self.topic, detail, ..Happening::new(self.kind, text, place) }
    }
}

#[cfg(test)]
// Check every sentence made in the brain's tests too, even if nobody reads it.
pub(crate) fn assert_plain(text: &str) {
    let compact = text.replace(' ', "");
    let coordinates_or_score = compact
        .as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_digit() && matches!(w[1], b',' | b'.') && w[2].is_ascii_digit());
    let jargon = ["_", " > ", "(at:", " × ", "turns to:", " against about ", "need.", "personality."];
    assert!(!coordinates_or_score && !jargon.iter().any(|part| text.contains(*part)), "{text}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::data::Behavior;
    use crate::brain::temperament::People;
    use serde_json::json;

    #[test]
    fn plans_name_the_goal_and_only_the_log_has_scores() {
        let files = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../behavior");
        let behavior = Behavior::load(&files, &[], crate::profile::rules()).unwrap();
        for goal in &behavior.goals {
            let id = &goal.name;
            let reason = format!("chose {id} 0.70 (need.hunt 0.70) over hang_out 0.45");
            let plan = Story::plan(Some(id), &reason).at(None);
            assert_eq!(plan.kind, "plan");
            assert_eq!(plan.topic, Some(Named::of(id)));
            assert_eq!(plan.detail, Some(format!("turns to: {id} ({reason})")));
            assert_plain(&plan.text);
            let failure = Story::gives_up(id, "go_hunting > walk_to_ground", None, None).at(None);
            assert_plain(&failure.text);
        }
        let rest = Story::plan(Some("rest"), "chose rest 0.20 (always 1.00)").at(None);
        assert_eq!(rest.text, "wants to rest now");
        let idle = Story::plan(None, "nothing is worth doing right now").at(None);
        assert!(idle.topic.is_none());
        assert_plain(&idle.text);
    }

    #[test]
    fn the_ground_has_a_name_only_where_the_map_has_one() {
        let at = Position::new(1, 2, 7);
        let hunt = Story::ground(at, Some("Cyclops"), Some("Testville"), "").at(None);
        assert_eq!(
            serde_json::to_value(hunt).unwrap(),
            json!({
                "kind": "story", "text": "hunts cyclops near Testville",
                "topic": {"id": "hunt", "label": "hunt"},
                "detail": "chooses the hunting ground at 1, 2, 7 (cyclops)"
            })
        );
        let other = Story::ground(at, Some("Ghoul"), None, ", with nowhere else to go").at(None);
        assert_eq!(other.text, "hunts ghoul, with nowhere else to go");
        assert_eq!(
            other.detail.as_deref(),
            Some("chooses the hunting ground at 1, 2, 7 (ghoul), with nowhere else to go")
        );
        assert_eq!(Story::ground(at, None, None, "").at(None).text, "goes hunting");
    }

    #[test]
    fn giving_up_tells_what_and_why_without_steps_or_positions() {
        let why = "no way there that the bot knows of";
        let walk = format!("{why}: from 1,2,7 to 3,4,7");
        let step = "hang_out > stand_somewhere > find a place to stand";
        let failed = Story::gives_up("hang_out", step, Some(walk.clone()), Some(why)).at(None);
        assert_eq!(failed.text, "gives up standing about: finds no way there");
        assert_eq!(failed.detail, Some(format!("gives up on hang_out (at: {step}; the walk: {walk})")));
        let shop = Topic::Trade.failed("gets nowhere with Sam".into(), why);
        assert_eq!(shop.log, format!("gets nowhere with Sam: {why}"));
        assert_eq!(shop.at(None).text, "gets nowhere with Sam: finds no way there");
        let log = format!("gets nowhere for 2.5 minutes at 1, 2, 7 and gives up: {step}");
        for story in [
            Story::stuck_on(Some("hang_out"), None, log.clone()),
            Story::stuck_on(None, Some("Testville"), log.clone()),
            Story::stuck_in_fight(false, None, log.clone()),
            Story::stuck_in_fight(true, Some("Testville"), log.clone()),
            Story::stuck(3, None, "is stuck at 1, 2, 7: 3 things in a row have led to nothing".into()),
        ] {
            let event = story.at(None);
            assert!(event.detail.is_some());
            assert_plain(&event.text);
        }
    }

    #[test]
    fn only_extra_information_needs_a_detail() {
        let mut people = People::default();
        people.helped("Ana", 1.0);
        people.healed("Bea", 2.0);
        people.given("Cal", "2 apples", 3.0);
        people.hunts_with("Dan", 4.0);
        people.stole("Eve", 5.0);
        people.hurt("Fox", 6.0);
        people.died(Some("Fox"), 7.0);
        let stories = people.stories();
        assert_eq!(people.lasting(), stories.iter().map(|s| s.log.clone()).collect::<Vec<_>>());
        let help = stories[0].clone().at(None);
        assert_eq!(
            serde_json::to_value(help).unwrap(),
            json!({
                "kind": "story", "text": "gets help from Ana", "topic": {"id": "help", "label": "help"}
            })
        );
        for story in stories {
            assert_plain(&story.at(None).text);
        }
        let plain = Story::from("waits for Ana").at(None);
        assert_eq!(serde_json::to_value(plain).unwrap(), json!({"kind": "story", "text": "waits for Ana"}));
    }
}
