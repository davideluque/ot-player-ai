//! What a server reports to a player: what came into view, what moved, what was
//! said, what the player has on it.

use crate::things::{Direction, Item, Outfit, PartyMark, Position, Skull, Slot, Thing};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileData {
    pub pos: Position,
    pub things: Vec<Thing>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayerStats {
    pub health: u32,
    pub max_health: u32,
    /// Hundredths of an ounce.
    pub free_capacity: u32,
    pub experience: u32,
    pub level: u16,
    pub level_percent: u8,
    pub mana: u32,
    pub max_mana: u32,
    pub magic_level: u8,
    pub magic_level_percent: u8,
    pub soul: u8,
    pub stamina_minutes: u16,
}

/// What a character gets better at by doing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skill {
    Fist,
    Club,
    Sword,
    Axe,
    Distance,
    Shielding,
    Fishing,
}

impl Skill {
    pub const ALL: [Skill; 7] =
        [Skill::Fist, Skill::Club, Skill::Sword, Skill::Axe, Skill::Distance, Skill::Shielding, Skill::Fishing];
}

/// How good a character is at one thing, and how far along to the next level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillLevel {
    pub skill: Skill,
    pub level: u8,
    pub percent: u8,
}

/// The skills the server told of; none before it has.
pub type PlayerSkills = Vec<SkillLevel>;

/// Something that has hold of a character for a while: what the icons under
/// its health and mana show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Poisoned,
    Burning,
    Electrified,
    Drunk,
    MagicShield,
    Paralysed,
    Hasted,
    /// It fought a moment ago, whoever began: the crossed swords. Nobody logs
    /// off with these up.
    InAFight,
    Drowning,
    Freezing,
    Dazzled,
    Cursed,
    /// Made stronger by a spell of its party.
    Strengthened,
    /// It attacked a player and may not step into a protection zone.
    ProtectionZoneBlock,
    /// It stands where nobody can be attacked.
    InProtectionZone,
    Bleeding,
}

impl Condition {
    pub const ALL: [Condition; 16] = [
        Condition::Poisoned,
        Condition::Burning,
        Condition::Electrified,
        Condition::Drunk,
        Condition::MagicShield,
        Condition::Paralysed,
        Condition::Hasted,
        Condition::InAFight,
        Condition::Drowning,
        Condition::Freezing,
        Condition::Dazzled,
        Condition::Cursed,
        Condition::Strengthened,
        Condition::ProtectionZoneBlock,
        Condition::InProtectionZone,
        Condition::Bleeding,
    ];

    /// This condition's place in the set; nothing outside this crate sees it.
    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// The conditions a character is under, all at once. Written out as the list
/// of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "Vec<Condition>", into = "Vec<Condition>")]
pub struct Conditions {
    set: u16,
}

impl Conditions {
    /// Whether something goes on hurting it after the blow that brought it.
    pub fn lingers(self) -> bool {
        use Condition::{Bleeding, Burning, Cursed, Dazzled, Electrified, Freezing, Poisoned};
        [Bleeding, Burning, Cursed, Dazzled, Electrified, Freezing, Poisoned].into_iter().any(|c| self.has(c))
    }

    /// Under no condition at all.
    pub const NONE: Conditions = Conditions { set: 0 };

    pub const fn has(self, condition: Condition) -> bool {
        self.set & condition.bit() != 0
    }

    /// The same set with `condition` in it.
    #[must_use]
    pub const fn with(self, condition: Condition) -> Self {
        Conditions { set: self.set | condition.bit() }
    }

    /// The conditions in the set, in the order `Condition::ALL` has them.
    pub fn iter(self) -> impl Iterator<Item = Condition> {
        Condition::ALL.into_iter().filter(move |condition| self.has(*condition))
    }
}

impl FromIterator<Condition> for Conditions {
    fn from_iter<I: IntoIterator<Item = Condition>>(conditions: I) -> Self {
        conditions.into_iter().fold(Conditions::NONE, Conditions::with)
    }
}

impl From<Vec<Condition>> for Conditions {
    fn from(conditions: Vec<Condition>) -> Self {
        conditions.into_iter().collect()
    }
}

impl From<Conditions> for Vec<Condition> {
    fn from(conditions: Conditions) -> Self {
        conditions.iter().collect()
    }
}

/// The way something was said, as far as a listener can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Voice {
    Say,
    Whisper,
    Yell,
    /// A player to NPCs only: nearby players do not see it.
    ToNpc,
    /// An NPC to the one player it is dealing with.
    FromNpc,
    /// One player to another, wherever they are.
    Private,
    /// A private message from someone who runs the game, in red.
    PrivateRed,
    /// In a channel, as anybody writes there.
    Channel,
    /// In a channel, in white.
    ChannelWhite,
    /// In a channel, in red: someone who runs the game.
    ChannelRed,
    /// In a channel, in orange: a helper or a guide.
    ChannelOrange,
    /// In a channel, in red and without a name.
    ChannelAnonymous,
    /// To everybody in the game at once.
    Broadcast,
    MonsterSay,
    MonsterYell,
    /// In the channel where rule violations are reported.
    RuleViolation,
    /// A way this crate has no word for; the number is the wire's own.
    Other(u8),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speak {
    pub statement_id: u32,
    pub speaker: String,
    pub level: u16,
    pub class: Voice,
    /// Where it was said, for speech heard on the map.
    pub pos: Option<Position>,
    pub channel: Option<u16>,
    pub text: String,
}

/// A question of the server with buttons, and a list to choose from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceWindow {
    pub window_id: u32,
    pub title: String,
    pub text: String,
    /// What is written on each button, and its number.
    pub buttons: Vec<(String, u8)>,
    /// The lines of the list, and their numbers.
    pub choices: Vec<(String, u8)>,
    /// The buttons that the keys Escape and Enter press.
    pub escape_button: u8,
    pub enter_button: u8,
    pub priority: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShopOffer {
    pub item_id: u16,
    pub subtype: u8,
    pub name: String,
    pub weight: u32,
    /// What the NPC charges; 0 when it does not sell this.
    pub buy_price: u32,
    /// What the NPC pays; 0 when it does not buy this.
    pub sell_price: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileChange {
    Thing(Thing),
    /// `None` when the server named no direction the game has.
    Turn {
        creature_id: u32,
        facing: Option<Direction>,
    },
}

/// The kind of line a server writes on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    /// Red, in the console.
    ConsoleRed,
    /// Orange, in the console: what a creature near by does or says.
    EventOrange,
    /// Orange, in the console.
    ConsoleOrange,
    /// Red, in the middle of the screen and in the console: a warning.
    Warning,
    /// White, in the middle of the screen and in the console: a level or a
    /// skill gained.
    Advance,
    /// White, at the bottom of the screen and in the console: something that
    /// happened to the character.
    Event,
    /// White, at the bottom of the screen and in the console: news about the
    /// character itself, such as "You healed yourself".
    Status,
    /// Green, in the middle of the screen and in the console: the words that
    /// come of looking at something or using it.
    Look,
    /// White, at the bottom of the screen only: what could not be done, such
    /// as "Sorry, not possible."
    Small,
    /// Blue, in the console.
    ConsoleBlue,
    /// A kind this crate has no word for; the number is the wire's own.
    Other(u8),
}

/// What a square drawn around a creature tells the player who sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Square {
    /// This creature attacks the player.
    Attacking,
    /// A square this crate has no word for; the number is the wire's own.
    Other(u8),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Report {
    SelfAppear {
        player_id: u32,
        can_report_bugs: bool,
    },
    /// The server ends the session and says why.
    Disconnect(String),
    InfoBox(String),
    WaitList {
        message: String,
        retry_seconds: u8,
    },
    Ping,
    /// The character died; only a logout is accepted from here on.
    Death,
    /// Everything in view. Whatever the client knew about the map before is stale.
    MapDescription {
        center: Position,
        tiles: Vec<TileData>,
    },
    /// The player moved one step; `tiles` is the row or column that came into view.
    MapStrip {
        center: Position,
        tiles: Vec<TileData>,
    },
    /// The player changed floor; `tiles` are the floors that came into view.
    FloorChange {
        center: Position,
        tiles: Vec<TileData>,
    },
    /// One tile resent whole; `None` when no tile exists there.
    TileReplace {
        pos: Position,
        things: Option<Vec<Thing>>,
    },
    TileAdd {
        pos: Position,
        stack_pos: u8,
        thing: Thing,
    },
    TileChange {
        pos: Position,
        stack_pos: u8,
        change: TileChange,
    },
    TileRemove {
        pos: Position,
        stack_pos: u8,
    },
    /// The creature at `stack_pos` of `from` stepped to `to`.
    CreatureMove {
        from: Position,
        stack_pos: u8,
        to: Position,
    },
    ContainerOpen {
        id: u8,
        item: Item,
        name: String,
        capacity: u8,
        has_parent: bool,
        items: Vec<Item>,
    },
    ContainerClose(u8),
    /// The item goes in at the front (slot 0).
    ContainerAdd {
        id: u8,
        item: Item,
    },
    ContainerUpdate {
        id: u8,
        slot: u8,
        item: Item,
    },
    ContainerRemove {
        id: u8,
        slot: u8,
    },
    InventorySet {
        slot: Slot,
        item: Item,
    },
    InventoryClear(Slot),
    ShopOpen(Vec<ShopOffer>),
    /// Money at hand (bank included) and what the player could sell: (item id, amount).
    ShopGoods {
        money: u64,
        sellable: Vec<(u16, u8)>,
    },
    ShopClose,
    TradeOffer {
        counter_offer: bool,
        name: String,
        items: Vec<Item>,
    },
    TradeClose,
    WorldLight {
        level: u8,
        color: u8,
    },
    MagicEffect {
        pos: Position,
        effect: u16,
    },
    AnimatedText {
        pos: Position,
        color: u8,
        text: String,
    },
    DistanceShot {
        from: Position,
        to: Position,
        missile: u16,
    },
    /// A square drawn around a creature for a moment.
    CreatureSquare {
        id: u32,
        mark: Square,
    },
    CreatureHealth {
        id: u32,
        percent: u8,
    },
    CreatureLight {
        id: u32,
        level: u8,
        color: u8,
    },
    CreatureOutfit {
        id: u32,
        outfit: Outfit,
    },
    CreatureSpeed {
        id: u32,
        speed: u16,
    },
    CreatureSkull {
        id: u32,
        skull: Skull,
    },
    CreatureShield {
        id: u32,
        shield: PartyMark,
    },
    CreaturePassable {
        id: u32,
        blocks_path: bool,
    },
    TextWindow {
        window_id: u32,
        /// What the text stands on.
        item: Item,
        max_length: u16,
        text: String,
        writer: String,
        date: String,
    },
    /// The server asks something and waits for one of the buttons.
    ChoiceWindow(ChoiceWindow),
    HouseWindow {
        door: u8,
        window_id: u32,
        text: String,
    },
    Stats(PlayerStats),
    Skills(PlayerSkills),
    /// Everything the character is under right now (poisoned, in a fight,
    /// in a protection zone, ...): what is not named has passed.
    Conditions(Conditions),
    CancelTarget,
    Speak(Speak),
    ChannelList(Vec<(u16, String)>),
    ChannelOpen {
        id: u16,
        name: String,
    },
    PrivateChannelOpen(String),
    OwnChannelCreated {
        id: u16,
        name: String,
    },
    ChannelClose(u16),
    TextMessage {
        class: Notice,
        text: String,
    },
    /// A step was refused; `facing` is the direction the character now faces,
    /// `None` when the server named none the game has.
    CancelWalk {
        facing: Option<Direction>,
    },
    OutfitWindow {
        current: Outfit,
        outfits: Vec<(u16, String, u8)>,
        mounts: Vec<(u16, String)>,
    },
    VipState {
        guid: u32,
        name: String,
        online: bool,
    },
    VipLogin(u32),
    VipLogout(u32),
    Tutorial(u8),
    MinimapMark {
        pos: Position,
        icon: u8,
        text: String,
    },
    PreyTimeLeft {
        slot: u8,
        seconds: u16,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_are_a_set_that_names_what_is_in_it() {
        assert_eq!(Conditions::default(), Conditions::NONE);
        assert_eq!(Conditions::NONE.iter().count(), 0);
        let some = Conditions::NONE.with(Condition::InAFight).with(Condition::Poisoned).with(Condition::InAFight);
        assert!(some.has(Condition::InAFight) && some.has(Condition::Poisoned) && !some.has(Condition::Burning));
        assert_eq!(some.iter().collect::<Vec<_>>(), [Condition::Poisoned, Condition::InAFight]);
        assert_eq!([Condition::InAFight, Condition::Poisoned].into_iter().collect::<Conditions>(), some);
        // Every condition has a place of its own in the set.
        let all: Conditions = Condition::ALL.into_iter().collect();
        assert_eq!(all.iter().collect::<Vec<_>>(), Condition::ALL);
        for condition in Condition::ALL {
            assert_eq!(Conditions::NONE.with(condition).iter().collect::<Vec<_>>(), [condition]);
        }
    }
}
