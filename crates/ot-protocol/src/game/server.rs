//! Server → client game packets, as TFS 1.8 "Downgrade 8.60" writes them for a plain
//! client (operating system 2, no OTClient marker).
//!
//! One frame holds several messages back to back, and nothing says how long a message
//! is: a parser must know every layout or lose the rest of the frame. Map packets are
//! relative to where the server believes the player stands, so the parser keeps that
//! position (`center`).

use crate::types::{CreatureBlock, CreatureIntro, Item, ItemLayout, Outfit, Position, Thing};
use crate::wire::{Reader, WireError, WireResult, Writer};

/// The server describes this many tiles west/north of the player, and one more east/south.
pub const VIEW_X: i32 = 8;
pub const VIEW_Y: i32 = 6;
pub const VIEW_WIDTH: i32 = VIEW_X * 2 + 2;
pub const VIEW_HEIGHT: i32 = VIEW_Y * 2 + 2;
pub const SURFACE_FLOOR: u8 = 7;
pub const MAX_FLOOR: u8 = 15;
/// A tile description never holds more things than this.
pub const MAX_TILE_THINGS: usize = 10;

const MARK_UNKNOWN_CREATURE: u16 = 0x61;
const MARK_KNOWN_CREATURE: u16 = 0x62;
const MARK_CREATURE_TURN: u16 = 0x63;

/// Floors a client standing on `z` is told about, in the order the server sends them.
pub fn visible_floors(z: u8) -> Vec<u8> {
    if z > SURFACE_FLOOR {
        (z - 2..=z.saturating_add(2).min(MAX_FLOOR)).collect()
    } else {
        (0..=SURFACE_FLOOR).rev().collect()
    }
}

/// Whether the server keeps a client at `center` informed about `pos`.
pub fn can_see(center: Position, pos: Position) -> bool {
    if center.z > SURFACE_FLOOR {
        if (i32::from(center.z) - i32::from(pos.z)).abs() > 2 {
            return false;
        }
    } else if pos.z > SURFACE_FLOOR {
        return false;
    }
    let offset = i32::from(center.z) - i32::from(pos.z);
    let dx = i32::from(pos.x) - i32::from(center.x) - offset;
    let dy = i32::from(pos.y) - i32::from(center.y) - offset;
    (-VIEW_X..=VIEW_X + 1).contains(&dx) && (-VIEW_Y..=VIEW_Y + 1).contains(&dy)
}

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
pub enum ServerMsg {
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

/// Text message classes (server `MessageClasses`).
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

/// What a frame held. Messages before a parse error are still valid.
#[derive(Debug, Default)]
pub struct Parsed {
    pub msgs: Vec<ServerMsg>,
    pub error: Option<WireError>,
}

/// Parses game frames and tracks the map center across them.
#[derive(Clone, Debug, Default)]
pub struct GameParser {
    center: Option<Position>,
}

impl GameParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the server last placed the player, once a map description has arrived.
    pub fn center(&self) -> Option<Position> {
        self.center
    }

    pub fn parse(&mut self, payload: &[u8], items: &dyn ItemLayout) -> Parsed {
        let mut r = Reader::new(payload);
        let mut out = Parsed::default();
        while !r.is_empty() {
            match self.message(&mut r, items) {
                Ok(msg) => out.msgs.push(msg),
                Err(err) => {
                    out.error = Some(err);
                    break;
                }
            }
        }
        out
    }

    fn need_center(&self) -> WireResult<Position> {
        self.center.ok_or(WireError::Invalid("map update before the first map description"))
    }

    fn message(&mut self, r: &mut Reader, items: &dyn ItemLayout) -> WireResult<ServerMsg> {
        let offset = r.offset();
        let opcode = r.u8()?;
        Ok(match opcode {
            0x0A => {
                let player_id = r.u32()?;
                r.u16()?; // beat duration, always 50
                ServerMsg::SelfAppear { player_id, can_report_bugs: r.u8()? != 0 }
            }
            0x14 => ServerMsg::Disconnect(r.string()?),
            0x15 => ServerMsg::InfoBox(r.string()?),
            0x16 => ServerMsg::WaitList { message: r.string()?, retry_seconds: r.u8()? },
            0x1E => ServerMsg::Ping,
            0x28 => ServerMsg::Death,
            0x64 => {
                let center = r.position()?;
                if center.z > MAX_FLOOR {
                    return Err(WireError::Invalid("map description on a floor that does not exist"));
                }
                let origin = (i32::from(center.x) - VIEW_X, i32::from(center.y) - VIEW_Y);
                let tiles = read_map_area(r, items, origin, center.z, VIEW_WIDTH, VIEW_HEIGHT)?;
                self.center = Some(center);
                ServerMsg::MapDescription { center, tiles }
            }
            0x65..=0x68 => {
                let mut c = self.need_center()?;
                let (dx, dy) = [(0, -1), (1, 0), (0, 1), (-1, 0)][usize::from(opcode - 0x65)];
                c = c.offset(dx, dy).ok_or(WireError::Invalid("map strip beyond the edge of the map"))?;
                let (x, y) = (i32::from(c.x), i32::from(c.y));
                let (origin, w, h) = match opcode {
                    0x65 => ((x - VIEW_X, y - VIEW_Y), VIEW_WIDTH, 1),
                    0x66 => ((x + VIEW_X + 1, y - VIEW_Y), 1, VIEW_HEIGHT),
                    0x67 => ((x - VIEW_X, y + VIEW_Y + 1), VIEW_WIDTH, 1),
                    _ => ((x - VIEW_X, y - VIEW_Y), 1, VIEW_HEIGHT),
                };
                let tiles = read_map_area(r, items, origin, c.z, w, h)?;
                self.center = Some(c);
                ServerMsg::MapStrip { center: c, tiles }
            }
            0xBE | 0xBF => {
                let old = self.need_center()?;
                let origin = (i32::from(old.x) - VIEW_X, i32::from(old.y) - VIEW_Y);
                let up = opcode == 0xBE;
                if (up && old.z == 0) || (!up && old.z >= MAX_FLOOR) {
                    return Err(WireError::Invalid("floor change beyond the map"));
                }
                let new_z = if up { old.z - 1 } else { old.z + 1 };
                // (floor, offset) pairs, as MoveUpCreature / MoveDownCreature write them.
                let floors: Vec<(u8, i32)> = if up {
                    if new_z == SURFACE_FLOOR {
                        (0..=5u8).rev().map(|z| (z, 8 - i32::from(z))).collect()
                    } else if new_z > SURFACE_FLOOR {
                        vec![(old.z - 3, 3)]
                    } else {
                        vec![]
                    }
                } else if new_z == SURFACE_FLOOR + 1 {
                    (0..3u8).map(|i| (new_z + i, -i32::from(i) - 1)).collect()
                } else if new_z > SURFACE_FLOOR + 1 && new_z < 14 {
                    vec![(new_z + 2, -3)]
                } else {
                    vec![]
                };
                let tiles = if floors.is_empty() {
                    Vec::new()
                } else {
                    read_floors(r, items, origin, &floors, VIEW_WIDTH, VIEW_HEIGHT)?
                };
                // The view is anchored one tile diagonally off until the two strips that follow.
                let shift = if up { 1 } else { -1 };
                let mut c =
                    old.offset(shift, shift).ok_or(WireError::Invalid("floor change beyond the edge of the map"))?;
                c.z = new_z;
                self.center = Some(c);
                ServerMsg::FloorChange { center: c, tiles }
            }
            0x69 => {
                let pos = r.position()?;
                let (things, marker) = read_tile_things(r, items)?;
                // `01 FF` marks a tile that does not exist; a real tile ends with `00 FF`.
                let things = (!(things.is_empty() && marker == 1)).then_some(things);
                ServerMsg::TileReplace { pos, things }
            }
            0x6A => ServerMsg::TileAdd { pos: r.position()?, stack_pos: r.u8()?, thing: read_thing(r, items)? },
            0x6B => {
                let pos = r.position()?;
                let stack_pos = r.u8()?;
                let change = if r.peek_u16()? == MARK_CREATURE_TURN {
                    r.u16()?;
                    TileChange::Turn { creature_id: r.u32()?, facing: r.u8()? }
                } else {
                    TileChange::Thing(read_thing(r, items)?)
                };
                ServerMsg::TileChange { pos, stack_pos, change }
            }
            0x6C => ServerMsg::TileRemove { pos: r.position()?, stack_pos: r.u8()? },
            0x6D => ServerMsg::CreatureMove { from: r.position()?, stack_pos: r.u8()?, to: r.position()? },
            0x6E => {
                let id = r.u8()?;
                let item = read_item(r, items)?;
                let name = r.string()?;
                let capacity = r.u8()?;
                let has_parent = r.u8()? != 0;
                let items = read_items(r, items)?;
                ServerMsg::ContainerOpen { id, item, name, capacity, has_parent, items }
            }
            0x6F => ServerMsg::ContainerClose(r.u8()?),
            0x70 => ServerMsg::ContainerAdd { id: r.u8()?, item: read_item(r, items)? },
            0x71 => ServerMsg::ContainerUpdate { id: r.u8()?, slot: r.u8()?, item: read_item(r, items)? },
            0x72 => ServerMsg::ContainerRemove { id: r.u8()?, slot: r.u8()? },
            0x78 => ServerMsg::InventorySet { slot: r.u8()?, item: read_item(r, items)? },
            0x79 => ServerMsg::InventoryClear(r.u8()?),
            0x7A => {
                let count = r.u8()?;
                let mut offers = Vec::with_capacity(count.into());
                for _ in 0..count {
                    offers.push(ShopOffer {
                        item_id: r.u16()?,
                        subtype: r.u8()?,
                        name: r.string()?,
                        weight: r.u32()?,
                        buy_price: r.u32()?,
                        sell_price: r.u32()?,
                    });
                }
                ServerMsg::ShopOpen(offers)
            }
            0x7B => {
                let money = r.u32()?;
                let count = r.u8()?;
                let mut sellable = Vec::with_capacity(count.into());
                for _ in 0..count {
                    sellable.push((r.u16()?, r.u8()?));
                }
                ServerMsg::ShopGoods { money, sellable }
            }
            0x7C => ServerMsg::ShopClose,
            0x7D | 0x7E => {
                ServerMsg::TradeOffer { counter_offer: opcode == 0x7E, name: r.string()?, items: read_items(r, items)? }
            }
            0x7F => ServerMsg::TradeClose,
            0x82 => ServerMsg::WorldLight { level: r.u8()?, color: r.u8()? },
            0x83 => ServerMsg::MagicEffect { pos: r.position()?, effect: r.u16()? },
            0x84 => ServerMsg::AnimatedText { pos: r.position()?, color: r.u8()?, text: r.string()? },
            0x85 => ServerMsg::DistanceShot { from: r.position()?, to: r.position()?, missile: r.u16()? },
            0x86 => ServerMsg::CreatureSquare { id: r.u32()?, color: r.u8()? },
            0x8C => ServerMsg::CreatureHealth { id: r.u32()?, percent: r.u8()? },
            0x8D => ServerMsg::CreatureLight { id: r.u32()?, level: r.u8()?, color: r.u8()? },
            0x8E => ServerMsg::CreatureOutfit { id: r.u32()?, outfit: read_outfit(r)? },
            0x8F => ServerMsg::CreatureSpeed { id: r.u32()?, speed: r.u16()? },
            0x90 => ServerMsg::CreatureSkull { id: r.u32()?, skull: r.u8()? },
            0x91 => ServerMsg::CreatureShield { id: r.u32()?, shield: r.u8()? },
            0x92 => ServerMsg::CreaturePassable { id: r.u32()?, blocks_path: r.u8()? != 0 },
            0x96 => ServerMsg::TextWindow {
                window_id: r.u32()?,
                item_id: r.u16()?,
                max_length: r.u16()?,
                text: r.string()?,
                writer: r.string()?,
                date: r.string()?,
            },
            0x97 => ServerMsg::HouseWindow { door: r.u8()?, window_id: r.u32()?, text: r.string()? },
            0xA0 => ServerMsg::Stats(PlayerStats {
                health: r.u32()?,
                max_health: r.u32()?,
                free_capacity: r.u32()?,
                experience: r.u32()?,
                level: r.u16()?,
                level_percent: r.u8()?,
                mana: r.u32()?,
                max_mana: r.u32()?,
                magic_level: r.u8()?,
                magic_level_percent: r.u8()?,
                soul: r.u8()?,
                stamina_minutes: r.u16()?,
            }),
            0xA1 => {
                let mut skills = [(0, 0); 7];
                for skill in &mut skills {
                    *skill = (r.u8()?, r.u8()?);
                }
                ServerMsg::Skills(skills)
            }
            0xA2 => ServerMsg::Icons(r.u16()?),
            0xA3 => {
                r.u32()?;
                ServerMsg::CancelTarget
            }
            0xAA => ServerMsg::Speak(read_speak(r)?),
            0xAB => {
                let count = r.u8()?;
                let mut channels = Vec::with_capacity(count.into());
                for _ in 0..count {
                    channels.push((r.u16()?, r.string()?));
                }
                ServerMsg::ChannelList(channels)
            }
            0xAC => ServerMsg::ChannelOpen { id: r.u16()?, name: r.string()? },
            0xAD => ServerMsg::PrivateChannelOpen(r.string()?),
            0xB2 => ServerMsg::OwnChannelCreated { id: r.u16()?, name: r.string()? },
            0xB3 => ServerMsg::ChannelClose(r.u16()?),
            0xB4 => ServerMsg::TextMessage { class: r.u8()?, text: r.string()? },
            0xB5 => ServerMsg::CancelWalk { facing: r.u8()? },
            0xC8 => {
                let current = read_outfit(r)?;
                let count = r.u16()?;
                let mut outfits = Vec::with_capacity(count.into());
                for _ in 0..count {
                    outfits.push((r.u16()?, r.string()?, r.u8()?));
                }
                let count = r.u8()?;
                let mut mounts = Vec::with_capacity(count.into());
                for _ in 0..count {
                    mounts.push((r.u16()?, r.string()?));
                }
                ServerMsg::OutfitWindow { current, outfits, mounts }
            }
            0xD2 => ServerMsg::VipState { guid: r.u32()?, name: r.string()?, online: r.u8()? != 0 },
            0xD3 => ServerMsg::VipLogin(r.u32()?),
            0xD4 => ServerMsg::VipLogout(r.u32()?),
            0xDC => ServerMsg::Tutorial(r.u8()?),
            0xDD => ServerMsg::MinimapMark { pos: r.position()?, icon: r.u8()?, text: r.string()? },
            0xE7 => ServerMsg::PreyTimeLeft { slot: r.u8()?, seconds: r.u16()? },
            opcode => return Err(WireError::UnknownOpcode { opcode, offset }),
        })
    }
}

fn read_speak(r: &mut Reader) -> WireResult<Speak> {
    use super::client::speak::*;
    let statement_id = r.u32()?;
    let speaker = r.string()?;
    // Anonymous red channel text has no level field: `"" , u8 13, u16 channel, text`
    // (sendToChannel). Read the usual way, its class byte is the channel's high byte,
    // which is no speak class, so the two layouts can be told apart.
    if speaker.is_empty() && r.remaining() >= 3 {
        let mut ahead = r.clone();
        let (first, class_if_normal) = (ahead.u8()?, {
            ahead.u8()?;
            ahead.u8()?
        });
        if first == CHANNEL_RED && !(1..=MONSTER_YELL).contains(&class_if_normal) {
            r.u8()?;
            let channel = Some(r.u16()?);
            return Ok(Speak {
                statement_id,
                speaker,
                level: 0,
                class: CHANNEL_RED_ANONYMOUS,
                pos: None,
                channel,
                text: r.string()?,
            });
        }
    }
    let level = r.u16()?;
    let class = r.u8()?;
    let (mut pos, mut channel) = (None, None);
    match class {
        SAY | WHISPER | YELL | PRIVATE_FROM_NPC | MONSTER_SAY | MONSTER_YELL => pos = Some(r.position()?),
        CHANNEL_YELLOW | CHANNEL_WHITE | CHANNEL_RED | CHANNEL_ORANGE | CHANNEL_RED_ANONYMOUS => {
            channel = Some(r.u16()?)
        }
        RVR_CHANNEL => r.skip(4)?,
        _ => {}
    }
    Ok(Speak { statement_id, speaker, level, class, pos, channel, text: r.string()? })
}

fn read_outfit(r: &mut Reader) -> WireResult<Outfit> {
    let mut outfit = Outfit { look_type: r.u16()?, ..Outfit::default() };
    if outfit.look_type != 0 {
        outfit.head = r.u8()?;
        outfit.body = r.u8()?;
        outfit.legs = r.u8()?;
        outfit.feet = r.u8()?;
        outfit.addons = r.u8()?;
    } else {
        outfit.look_item = r.u16()?;
    }
    outfit.mount = r.u16()?;
    Ok(outfit)
}

fn read_item(r: &mut Reader, items: &dyn ItemLayout) -> WireResult<Item> {
    let id = r.u16()?;
    let subtype = if items.has_subtype(id) { Some(r.u8()?) } else { None };
    Ok(Item { id, subtype })
}

fn read_items(r: &mut Reader, items: &dyn ItemLayout) -> WireResult<Vec<Item>> {
    let count = r.u8()?;
    (0..count).map(|_| read_item(r, items)).collect()
}

fn read_creature(r: &mut Reader, known: bool) -> WireResult<CreatureBlock> {
    let (forget_id, id, name) = if known { (0, r.u32()?, None) } else { (r.u32()?, r.u32()?, Some(r.string()?)) };
    let health_percent = r.u8()?;
    let facing = r.u8()?;
    let outfit = read_outfit(r)?;
    let light_level = r.u8()?;
    let light_color = r.u8()?;
    let speed = r.u16()?;
    let skull = r.u8()?;
    let party_shield = r.u8()?;
    let intro = match name {
        Some(name) => Some(CreatureIntro { forget_id, name, guild_emblem: r.u8()? }),
        None => None,
    };
    let blocks_path = r.u8()? != 0;
    Ok(CreatureBlock {
        id,
        intro,
        health_percent,
        facing,
        outfit,
        light_level,
        light_color,
        speed,
        skull,
        party_shield,
        blocks_path,
    })
}

fn read_thing(r: &mut Reader, items: &dyn ItemLayout) -> WireResult<Thing> {
    match r.peek_u16()? {
        MARK_UNKNOWN_CREATURE | MARK_KNOWN_CREATURE => {
            let known = r.u16()? == MARK_KNOWN_CREATURE;
            Ok(Thing::Creature(read_creature(r, known)?))
        }
        _ => Ok(Thing::Item(read_item(r, items)?)),
    }
}

/// Reads things up to the `[count, 0xFF]` marker that ends every tile slot; returns the count.
fn read_tile_things(r: &mut Reader, items: &dyn ItemLayout) -> WireResult<(Vec<Thing>, u8)> {
    let mut things = Vec::new();
    loop {
        let peek = r.peek_u16()?;
        if peek >= 0xFF00 {
            r.u16()?;
            return Ok((things, (peek & 0xFF) as u8));
        }
        if things.len() >= MAX_TILE_THINGS * 2 {
            return Err(WireError::Invalid("tile holds more things than a tile can"));
        }
        things.push(read_thing(r, items)?);
    }
}

fn read_map_area(
    r: &mut Reader,
    items: &dyn ItemLayout,
    origin: (i32, i32),
    z: u8,
    w: i32,
    h: i32,
) -> WireResult<Vec<TileData>> {
    let floors: Vec<(u8, i32)> = visible_floors(z).into_iter().map(|nz| (nz, i32::from(z) - i32::from(nz))).collect();
    read_floors(r, items, origin, &floors, w, h)
}

/// `GetFloorDescription` over several floors that share one skip counter.
fn read_floors(
    r: &mut Reader,
    items: &dyn ItemLayout,
    origin: (i32, i32),
    floors: &[(u8, i32)],
    w: i32,
    h: i32,
) -> WireResult<Vec<TileData>> {
    let mut tiles = Vec::new();
    let mut skip = 0u32;
    for &(z, offset) in floors {
        for nx in 0..w {
            for ny in 0..h {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let (things, count) = read_tile_things(r, items)?;
                skip = u32::from(count);
                if things.is_empty() {
                    continue;
                }
                let (x, y) = (origin.0 + nx + offset, origin.1 + ny + offset);
                match (u16::try_from(x), u16::try_from(y)) {
                    (Ok(x), Ok(y)) => tiles.push(TileData { pos: Position { x, y, z }, things }),
                    _ => return Err(WireError::Invalid("tile outside the map")),
                }
            }
        }
    }
    Ok(tiles)
}

// ---------------------------------------------------------------------------------------
// Writing: what a server (or a test that plays one) needs.

fn write_outfit(w: &mut Writer, outfit: &Outfit) {
    w.u16(outfit.look_type);
    if outfit.look_type != 0 {
        w.u8(outfit.head).u8(outfit.body).u8(outfit.legs).u8(outfit.feet).u8(outfit.addons);
    } else {
        w.u16(outfit.look_item);
    }
    w.u16(outfit.mount);
}

fn write_item(w: &mut Writer, item: &Item) {
    w.u16(item.id);
    if let Some(subtype) = item.subtype {
        w.u8(subtype);
    }
}

fn write_items(w: &mut Writer, items: &[Item]) {
    w.u8(items.len().min(255) as u8);
    for item in items.iter().take(255) {
        write_item(w, item);
    }
}

pub fn write_thing(w: &mut Writer, thing: &Thing) {
    match thing {
        Thing::Item(item) => write_item(w, item),
        Thing::Creature(c) => {
            match &c.intro {
                Some(intro) => w.u16(MARK_UNKNOWN_CREATURE).u32(intro.forget_id).u32(c.id).string(&intro.name),
                None => w.u16(MARK_KNOWN_CREATURE).u32(c.id),
            };
            w.u8(c.health_percent).u8(c.facing);
            write_outfit(w, &c.outfit);
            w.u8(c.light_level).u8(c.light_color).u16(c.speed).u8(c.skull).u8(c.party_shield);
            if let Some(intro) = &c.intro {
                w.u8(intro.guild_emblem);
            }
            w.u8(u8::from(c.blocks_path));
        }
    }
}

/// What a map writer needs to know about the world: the things on a tile, if it exists.
pub trait TileSource {
    fn tile(&self, pos: Position) -> Option<Vec<Thing>>;
}

impl<F: Fn(Position) -> Option<Vec<Thing>>> TileSource for F {
    fn tile(&self, pos: Position) -> Option<Vec<Thing>> {
        self(pos)
    }
}

fn write_floors(
    w: &mut Writer,
    world: &dyn TileSource,
    origin: (i32, i32),
    floors: &[(u8, i32)],
    width: i32,
    height: i32,
) {
    let mut skip: i32 = -1;
    for &(z, offset) in floors {
        for nx in 0..width {
            for ny in 0..height {
                let (x, y) = (origin.0 + nx + offset, origin.1 + ny + offset);
                let tile = match (u16::try_from(x), u16::try_from(y)) {
                    (Ok(x), Ok(y)) => world.tile(Position { x, y, z }).filter(|things| !things.is_empty()),
                    _ => None,
                };
                if let Some(things) = tile {
                    if skip >= 0 {
                        w.u8(skip as u8).u8(0xFF);
                    }
                    skip = 0;
                    for thing in things.iter().take(MAX_TILE_THINGS) {
                        write_thing(w, thing);
                    }
                } else if skip == 0xFE {
                    w.u8(0xFF).u8(0xFF);
                    skip = -1;
                } else {
                    skip += 1;
                }
            }
        }
    }
    if skip >= 0 {
        w.u8(skip as u8).u8(0xFF);
    }
}

fn write_map_area(w: &mut Writer, world: &dyn TileSource, origin: (i32, i32), z: u8, width: i32, height: i32) {
    let floors: Vec<(u8, i32)> = visible_floors(z).into_iter().map(|nz| (nz, i32::from(z) - i32::from(nz))).collect();
    write_floors(w, world, origin, &floors, width, height);
}

/// 0x64: everything in view of `center`.
pub fn write_map_description(w: &mut Writer, world: &dyn TileSource, center: Position) {
    w.u8(0x64).position(center);
    write_map_area(
        w,
        world,
        (i32::from(center.x) - VIEW_X, i32::from(center.y) - VIEW_Y),
        center.z,
        VIEW_WIDTH,
        VIEW_HEIGHT,
    );
}

/// 0x65..0x68: the strips that come into view after a step from `old` to `new` on one floor.
pub fn write_step_strips(w: &mut Writer, world: &dyn TileSource, old: Position, new: Position) {
    let (ox, nx, ny) = (i32::from(old.x), i32::from(new.x), i32::from(new.y));
    if old.y > new.y {
        w.u8(0x65);
        write_map_area(w, world, (ox - VIEW_X, ny - VIEW_Y), new.z, VIEW_WIDTH, 1);
    } else if old.y < new.y {
        w.u8(0x67);
        write_map_area(w, world, (ox - VIEW_X, ny + VIEW_Y + 1), new.z, VIEW_WIDTH, 1);
    }
    if old.x < new.x {
        w.u8(0x66);
        write_map_area(w, world, (nx + VIEW_X + 1, ny - VIEW_Y), new.z, 1, VIEW_HEIGHT);
    } else if old.x > new.x {
        w.u8(0x68);
        write_map_area(w, world, (nx - VIEW_X, ny - VIEW_Y), new.z, 1, VIEW_HEIGHT);
    }
}

/// 0xBE / 0xBF with the two strips that re-anchor the view, for a player whose floor
/// changed from `old.z` to `new.z` (one floor). Follow it with `write_step_strips`.
pub fn write_floor_change(w: &mut Writer, world: &dyn TileSource, old: Position, new: Position) {
    let (ox, oy) = (i32::from(old.x), i32::from(old.y));
    let origin = (ox - VIEW_X, oy - VIEW_Y);
    if new.z < old.z {
        w.u8(0xBE);
        if new.z == SURFACE_FLOOR {
            let floors: Vec<(u8, i32)> = (0..=5u8).rev().map(|z| (z, 8 - i32::from(z))).collect();
            write_floors(w, world, origin, &floors, VIEW_WIDTH, VIEW_HEIGHT);
        } else if new.z > SURFACE_FLOOR {
            write_floors(w, world, origin, &[(old.z - 3, 3)], VIEW_WIDTH, VIEW_HEIGHT);
        }
        w.u8(0x68);
        write_map_area(w, world, (ox - VIEW_X, oy - (VIEW_Y - 1)), new.z, 1, VIEW_HEIGHT);
        w.u8(0x65);
        write_map_area(w, world, (ox - VIEW_X, oy - VIEW_Y), new.z, VIEW_WIDTH, 1);
    } else {
        w.u8(0xBF);
        if new.z == SURFACE_FLOOR + 1 {
            let floors: Vec<(u8, i32)> = (0..3u8).map(|i| (new.z + i, -i32::from(i) - 1)).collect();
            write_floors(w, world, origin, &floors, VIEW_WIDTH, VIEW_HEIGHT);
        } else if new.z > SURFACE_FLOOR + 1 && new.z < 14 {
            write_floors(w, world, origin, &[(new.z + 2, -3)], VIEW_WIDTH, VIEW_HEIGHT);
        }
        w.u8(0x66);
        write_map_area(w, world, (ox + VIEW_X + 1, oy - (VIEW_Y + 1)), new.z, 1, VIEW_HEIGHT);
        w.u8(0x67);
        write_map_area(w, world, (ox - VIEW_X, oy + VIEW_Y + 1), new.z, VIEW_WIDTH, 1);
    }
}

impl ServerMsg {
    /// Writes every message except the map ones, which need the world
    /// (`write_map_description`, `write_step_strips`, `write_floor_change`).
    pub fn encode(&self, w: &mut Writer) {
        match self {
            ServerMsg::MapDescription { .. } | ServerMsg::MapStrip { .. } | ServerMsg::FloorChange { .. } => {
                panic!("map messages are written from the world, not from a parsed message")
            }
            ServerMsg::SelfAppear { player_id, can_report_bugs } => {
                w.u8(0x0A).u32(*player_id).u16(50).u8(u8::from(*can_report_bugs));
            }
            ServerMsg::Disconnect(text) => {
                w.u8(0x14).string(text);
            }
            ServerMsg::InfoBox(text) => {
                w.u8(0x15).string(text);
            }
            ServerMsg::WaitList { message, retry_seconds } => {
                w.u8(0x16).string(message).u8(*retry_seconds);
            }
            ServerMsg::Ping => {
                w.u8(0x1E);
            }
            ServerMsg::Death => {
                w.u8(0x28);
            }
            ServerMsg::TileReplace { pos, things } => {
                w.u8(0x69).position(*pos);
                match things {
                    Some(things) => {
                        things.iter().for_each(|t| write_thing(w, t));
                        w.u8(0).u8(0xFF);
                    }
                    None => {
                        w.u8(1).u8(0xFF);
                    }
                }
            }
            ServerMsg::TileAdd { pos, stack_pos, thing } => {
                w.u8(0x6A).position(*pos).u8(*stack_pos);
                write_thing(w, thing);
            }
            ServerMsg::TileChange { pos, stack_pos, change } => {
                w.u8(0x6B).position(*pos).u8(*stack_pos);
                match change {
                    TileChange::Thing(thing) => write_thing(w, thing),
                    TileChange::Turn { creature_id, facing } => {
                        w.u16(MARK_CREATURE_TURN).u32(*creature_id).u8(*facing);
                    }
                }
            }
            ServerMsg::TileRemove { pos, stack_pos } => {
                w.u8(0x6C).position(*pos).u8(*stack_pos);
            }
            ServerMsg::CreatureMove { from, stack_pos, to } => {
                w.u8(0x6D).position(*from).u8(*stack_pos).position(*to);
            }
            ServerMsg::ContainerOpen { id, item, name, capacity, has_parent, items } => {
                w.u8(0x6E).u8(*id);
                write_item(w, item);
                w.string(name).u8(*capacity).u8(u8::from(*has_parent));
                write_items(w, items);
            }
            ServerMsg::ContainerClose(id) => {
                w.u8(0x6F).u8(*id);
            }
            ServerMsg::ContainerAdd { id, item } => {
                w.u8(0x70).u8(*id);
                write_item(w, item);
            }
            ServerMsg::ContainerUpdate { id, slot, item } => {
                w.u8(0x71).u8(*id).u8(*slot);
                write_item(w, item);
            }
            ServerMsg::ContainerRemove { id, slot } => {
                w.u8(0x72).u8(*id).u8(*slot);
            }
            ServerMsg::InventorySet { slot, item } => {
                w.u8(0x78).u8(*slot);
                write_item(w, item);
            }
            ServerMsg::InventoryClear(slot) => {
                w.u8(0x79).u8(*slot);
            }
            ServerMsg::ShopOpen(offers) => {
                w.u8(0x7A).u8(offers.len().min(255) as u8);
                for o in offers.iter().take(255) {
                    w.u16(o.item_id).u8(o.subtype).string(&o.name).u32(o.weight).u32(o.buy_price).u32(o.sell_price);
                }
            }
            ServerMsg::ShopGoods { money, sellable } => {
                w.u8(0x7B).u32(*money).u8(sellable.len().min(255) as u8);
                for (id, amount) in sellable.iter().take(255) {
                    w.u16(*id).u8(*amount);
                }
            }
            ServerMsg::ShopClose => {
                w.u8(0x7C);
            }
            ServerMsg::TradeOffer { counter_offer, name, items } => {
                w.u8(if *counter_offer { 0x7E } else { 0x7D }).string(name);
                write_items(w, items);
            }
            ServerMsg::TradeClose => {
                w.u8(0x7F);
            }
            ServerMsg::WorldLight { level, color } => {
                w.u8(0x82).u8(*level).u8(*color);
            }
            ServerMsg::MagicEffect { pos, effect } => {
                w.u8(0x83).position(*pos).u16(*effect);
            }
            ServerMsg::AnimatedText { pos, color, text } => {
                w.u8(0x84).position(*pos).u8(*color).string(text);
            }
            ServerMsg::DistanceShot { from, to, missile } => {
                w.u8(0x85).position(*from).position(*to).u16(*missile);
            }
            ServerMsg::CreatureSquare { id, color } => {
                w.u8(0x86).u32(*id).u8(*color);
            }
            ServerMsg::CreatureHealth { id, percent } => {
                w.u8(0x8C).u32(*id).u8(*percent);
            }
            ServerMsg::CreatureLight { id, level, color } => {
                w.u8(0x8D).u32(*id).u8(*level).u8(*color);
            }
            ServerMsg::CreatureOutfit { id, outfit } => {
                w.u8(0x8E).u32(*id);
                write_outfit(w, outfit);
            }
            ServerMsg::CreatureSpeed { id, speed } => {
                w.u8(0x8F).u32(*id).u16(*speed);
            }
            ServerMsg::CreatureSkull { id, skull } => {
                w.u8(0x90).u32(*id).u8(*skull);
            }
            ServerMsg::CreatureShield { id, shield } => {
                w.u8(0x91).u32(*id).u8(*shield);
            }
            ServerMsg::CreaturePassable { id, blocks_path } => {
                w.u8(0x92).u32(*id).u8(u8::from(*blocks_path));
            }
            ServerMsg::TextWindow { window_id, item_id, max_length, text, writer, date } => {
                w.u8(0x96).u32(*window_id).u16(*item_id).u16(*max_length).string(text).string(writer).string(date);
            }
            ServerMsg::HouseWindow { door, window_id, text } => {
                w.u8(0x97).u8(*door).u32(*window_id).string(text);
            }
            ServerMsg::Stats(s) => {
                w.u8(0xA0).u32(s.health).u32(s.max_health).u32(s.free_capacity).u32(s.experience);
                w.u16(s.level).u8(s.level_percent).u32(s.mana).u32(s.max_mana);
                w.u8(s.magic_level).u8(s.magic_level_percent).u8(s.soul).u16(s.stamina_minutes);
            }
            ServerMsg::Skills(skills) => {
                w.u8(0xA1);
                for (level, percent) in skills {
                    w.u8(*level).u8(*percent);
                }
            }
            ServerMsg::Icons(mask) => {
                w.u8(0xA2).u16(*mask);
            }
            ServerMsg::CancelTarget => {
                w.u8(0xA3).u32(0);
            }
            ServerMsg::Speak(s) => {
                if s.class == super::client::speak::CHANNEL_RED_ANONYMOUS {
                    w.u8(0xAA).u32(s.statement_id).string("").u8(super::client::speak::CHANNEL_RED);
                    w.u16(s.channel.unwrap_or(0)).string(&s.text);
                    return;
                }
                w.u8(0xAA).u32(s.statement_id).string(&s.speaker).u16(s.level).u8(s.class);
                if let Some(pos) = s.pos {
                    w.position(pos);
                }
                if let Some(channel) = s.channel {
                    w.u16(channel);
                }
                w.string(&s.text);
            }
            ServerMsg::ChannelList(channels) => {
                w.u8(0xAB).u8(channels.len().min(255) as u8);
                for (id, name) in channels.iter().take(255) {
                    w.u16(*id).string(name);
                }
            }
            ServerMsg::ChannelOpen { id, name } => {
                w.u8(0xAC).u16(*id).string(name);
            }
            ServerMsg::PrivateChannelOpen(name) => {
                w.u8(0xAD).string(name);
            }
            ServerMsg::OwnChannelCreated { id, name } => {
                w.u8(0xB2).u16(*id).string(name);
            }
            ServerMsg::ChannelClose(id) => {
                w.u8(0xB3).u16(*id);
            }
            ServerMsg::TextMessage { class, text } => {
                w.u8(0xB4).u8(*class).string(text);
            }
            ServerMsg::CancelWalk { facing } => {
                w.u8(0xB5).u8(*facing);
            }
            ServerMsg::OutfitWindow { current, outfits, mounts } => {
                w.u8(0xC8);
                write_outfit(w, current);
                w.u16(outfits.len() as u16);
                for (look_type, name, addons) in outfits {
                    w.u16(*look_type).string(name).u8(*addons);
                }
                w.u8(mounts.len().min(255) as u8);
                for (id, name) in mounts.iter().take(255) {
                    w.u16(*id).string(name);
                }
            }
            ServerMsg::VipState { guid, name, online } => {
                w.u8(0xD2).u32(*guid).string(name).u8(u8::from(*online));
            }
            ServerMsg::VipLogin(guid) => {
                w.u8(0xD3).u32(*guid);
            }
            ServerMsg::VipLogout(guid) => {
                w.u8(0xD4).u32(*guid);
            }
            ServerMsg::Tutorial(id) => {
                w.u8(0xDC).u8(*id);
            }
            ServerMsg::MinimapMark { pos, icon, text } => {
                w.u8(0xDD).position(*pos).u8(*icon).string(text);
            }
            ServerMsg::PreyTimeLeft { slot, seconds } => {
                w.u8(0xE7).u8(*slot).u16(*seconds);
            }
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
