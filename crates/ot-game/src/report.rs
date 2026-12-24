//! What a server reports to a player: what came into view, what moved, what was
//! said, what the player has on it.

use crate::things::{Item, Outfit, Position, Thing};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileData {
    pub pos: Position,
    pub things: Vec<Thing>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

/// Level and progress for fist, club, sword, axe, distance, shielding, fishing.
pub type PlayerSkills = [(u8, u8); 7];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Speak {
    pub statement_id: u32,
    pub speaker: String,
    pub level: u16,
    pub class: u8,
    /// Where it was said, for speech heard on the map.
    pub pos: Option<Position>,
    pub channel: Option<u16>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileChange {
    Thing(Thing),
    Turn { creature_id: u32, facing: u8 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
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
        slot: u8,
        item: Item,
    },
    InventoryClear(u8),
    ShopOpen(Vec<ShopOffer>),
    /// Money at hand (bank included) and what the player could sell: (item id, amount).
    ShopGoods {
        money: u32,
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
    CreatureSquare {
        id: u32,
        color: u8,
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
        skull: u8,
    },
    CreatureShield {
        id: u32,
        shield: u8,
    },
    CreaturePassable {
        id: u32,
        blocks_path: bool,
    },
    TextWindow {
        window_id: u32,
        item_id: u16,
        max_length: u16,
        text: String,
        writer: String,
        date: String,
    },
    HouseWindow {
        door: u8,
        window_id: u32,
        text: String,
    },
    Stats(PlayerStats),
    Skills(PlayerSkills),
    /// Condition bit mask (poisoned, in fight, in protection zone, ...).
    Icons(u16),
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
        class: u8,
        text: String,
    },
    /// A step was refused; the byte is the direction the character now faces.
    CancelWalk {
        facing: u8,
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

/// The kinds of line a server writes on the screen, by number.
pub mod message_class {
    pub const STATUS_CONSOLE_RED: u8 = 18;
    pub const EVENT_ORANGE: u8 = 19;
    pub const STATUS_CONSOLE_ORANGE: u8 = 20;
    pub const STATUS_WARNING: u8 = 21;
    pub const EVENT_ADVANCE: u8 = 22;
    pub const EVENT_DEFAULT: u8 = 23;
    pub const STATUS_DEFAULT: u8 = 24;
    pub const INFO_DESCR: u8 = 25;
    pub const STATUS_SMALL: u8 = 26;
    pub const STATUS_CONSOLE_BLUE: u8 = 27;
}
