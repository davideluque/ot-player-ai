//! A tiny 8.60 game server for tests. It speaks the same wire format as the real
//! server (through `ot-protocol`) over a real TCP socket on 127.0.0.1, in a small
//! made-up world, and records what its players did so tests can check it.
//!
//! It is not a game: no monsters, no items to pick up, no rules beyond walls,
//! one creature per tile and the things a bot must cope with (pings, refused steps,
//! a refused logout).

use ot_data::items::{flag, ItemGroup, ItemType, ItemTypes};
use ot_protocol::frame::{self, FrameBuffer};
use ot_protocol::game::client::Speech;
use ot_protocol::game::numbers::kind_of;
use ot_protocol::game::server::{self, can_see, Notice, PlayerStats, ServerMsg, Speak, TileChange, Voice};
use ot_protocol::game::{ClientMsg, ClientWire, ServerWire};
use ot_protocol::login::{self, Challenge};
use ot_protocol::rsa::{test_key, RsaPrivateKey};
use ot_protocol::wire::Writer;
use ot_protocol::xtea::XteaKey;
use ot_protocol::{
    CreatureBlock, CreatureIntro, Direction, Item, Outfit, PartyMark, Place, Position, Skull, Slot, Thing,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

pub const GROUND: u16 = 100;
pub const WALL: u16 = 200;
pub const COINS: u16 = 300;
pub const TELEPORT: u16 = 400;

/// The arena: floor 7, walls all around, a few pillars and a wall with one gap.
pub const WEST: u16 = 990;
pub const EAST: u16 = 1020;
pub const NORTH: u16 = 990;
pub const SOUTH: u16 = 1010;
pub const FLOOR: u8 = 7;
/// The wall across the arena and the only way through it.
pub const DIVIDER_X: u16 = 1010;
pub const GAP: Position = Position::new(DIVIDER_X, 1000, FLOOR);
/// A walkable tile with a pile of coins on it.
pub const COINS_AT: Position = Position::new(1003, 1002, FLOOR);

/// Stepping here moves the player to `TELEPORT_TO`, as a scripted tile would. Like the
/// real thing it is marked "avoid when pathing", and it sits right next to the spawn.
pub const TELEPORT_AT: Position = Position::new(1001, 1002, FLOOR);
pub const TELEPORT_TO: Position = Position::new(1015, 1005, FLOOR);

/// Depot lockers set into the north wall of the eastern half.
pub const LOCKER: u16 = 500;
pub const CHEST: u16 = 501;
pub const BOX_I: u16 = 502;
pub const DEPOT: ot_game::rules::Depot =
    ot_game::rules::Depot { lockers: &[LOCKER], windows: [LOCKER, CHEST, BOX_I], anywhere: 255 };
pub const LOCKERS: [Position; 2] = [Position::new(1013, NORTH, FLOOR), Position::new(1015, NORTH, FLOOR)];
/// A shopkeeper who never moves.
pub const NPC_NAME: &str = "Rashid";
pub const NPC_AT: Position = Position::new(1018, 1008, FLOOR);
/// The town's temple, in a protection zone in the north-west corner.
pub const TOWN_NAME: &str = "Simville";
pub const TEMPLE: Position = Position::new(994, 994, FLOOR);

pub fn is_safe(pos: Position) -> bool {
    pos.z == FLOOR && (991..=997).contains(&pos.x) && (991..=997).contains(&pos.y)
}

pub fn is_locker(pos: Position) -> bool {
    LOCKERS.contains(&pos)
}

/// What the server's `items.xml` would say about the sim's items.
pub const ITEMS_XML: &str = r#"<?xml version="1.0"?>
<items>
	<item id="100" name="grass" />
	<item id="200" name="stone wall" />
	<item id="300" name="gold coin" />
	<item id="400" name="magic forcefield"><attribute key="type" value="teleport" /></item>
	<item id="500" name="locker"><attribute key="type" value="depot" /></item>
	<item id="501" name="chest" />
	<item id="502" name="box I" />
	<item id="600" name="dead rat" />
	<item id="700" name="health potion" />
	<item id="710" name="backpack" />
	<item id="720" name="cheese" />
	<item id="730" name="rat pelt"><attribute key="weight" value="100" /></item>
	<item id="740" name="sword"><attribute key="weaponType" value="sword" /></item>
	<item id="750" name="steel helmet">
		<attribute key="weight" value="4600" />
		<attribute key="armor" value="6" />
		<attribute key="script">
			<attribute key="slot" value="head" />
			<attribute key="level" value="9" />
			<attribute key="vocation" value="knight" />
		</attribute>
	</item>
</items>
"#;

/// The sim's world as the map file a real server would load.
pub fn map() -> ot_data::Map {
    use ot_data::map::{tile_flag, MapItem, MapTile, Town};
    let mut map = ot_data::Map {
        width: 2048,
        height: 2048,
        description: "the test arena".into(),
        spawn_file: "world-spawn.xml".into(),
        ..ot_data::Map::default()
    };
    for x in WEST..=WILDS_EAST {
        for y in NORTH..=SOUTH {
            let pos = Position::new(x, y, FLOOR);
            if !in_arena(pos) {
                continue;
            }
            let mut tile = MapTile { items: vec![MapItem::new(GROUND)], ..MapTile::default() };
            if is_locker(pos) {
                tile.items.push(MapItem { id: LOCKER, depot_id: Some(1), ..MapItem::default() });
            } else if is_wall(pos) {
                tile.items.push(MapItem::new(WALL));
            }
            if pos == TELEPORT_AT {
                let to = (TELEPORT_TO.x, TELEPORT_TO.y, TELEPORT_TO.z);
                tile.items.push(MapItem { id: TELEPORT, teleport_to: Some(to), ..MapItem::default() });
            }
            if is_safe(pos) {
                tile.flags = tile_flag::PROTECTION_ZONE;
            }
            map.tiles.insert((x, y, FLOOR), tile);
        }
    }
    map.towns.push(Town { id: 1, name: TOWN_NAME.into(), temple: (TEMPLE.x, TEMPLE.y, TEMPLE.z) });
    map
}

/// Writes a server data folder for the sim's world: item files, the map, its spawn
/// file and the NPC's script, laid out as a real server lays them out.
pub fn write_data_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("items"))?;
    std::fs::create_dir_all(dir.join("world"))?;
    std::fs::create_dir_all(dir.join("npc/shops"))?;
    std::fs::write(dir.join("items/items.otb"), ot_data::tfs::items::write_otb(&item_types()))?;
    std::fs::write(dir.join("items/items.xml"), ITEMS_XML)?;
    std::fs::create_dir_all(dir.join("scripts/actions/others"))?;
    std::fs::write(dir.join("scripts/actions/others/food.lua"), FOOD_LUA)?;
    std::fs::write(dir.join("world/world.otbm"), ot_data::tfs::map::to_otbm(&map()))?;
    let rats: String = RATS
        .iter()
        .map(|rat| {
            let (x, y) = (i32::from(rat.x) - i32::from(RATS[0].x), i32::from(rat.y) - i32::from(RATS[0].y));
            format!("\t\t<monster name=\"Rat\" x=\"{x}\" y=\"{y}\" z=\"{FLOOR}\" spawntime=\"60\" />\n")
        })
        .collect();
    let spawns = format!(
        "<?xml version=\"1.0\"?>\n<spawns>\n\t<spawn centerx=\"{}\" centery=\"{}\" centerz=\"{}\" radius=\"1\">\n\t\t<npc name=\"{NPC_NAME}\" x=\"0\" y=\"0\" z=\"{}\" spawntime=\"60\" />\n\t</spawn>\n\t<spawn centerx=\"{}\" centery=\"{}\" centerz=\"{FLOOR}\" radius=\"4\">\n{rats}\t</spawn>\n</spawns>\n",
        NPC_AT.x, NPC_AT.y, NPC_AT.z, NPC_AT.z, RATS[0].x, RATS[0].y
    );
    std::fs::create_dir_all(dir.join("monsters"))?;
    std::fs::write(dir.join("monsters/rat.lua"), RAT_LUA)?;
    std::fs::write(dir.join("world/world-spawn.xml"), spawns)?;
    std::fs::create_dir_all(dir.join("scripts/spells/healing"))?;
    std::fs::write(dir.join("scripts/spells/healing/wound_cleansing.lua"), SPELL_LUA)?;
    std::fs::write(dir.join(format!("npc/shops/{}.lua", NPC_NAME.to_lowercase())), format!(
            "-- a shopkeeper\nlocal shop = NpcShop(\"{NPC_NAME}\", 1)\nshop:addItem({CHEESE}, {CHEESE_COSTS}, 0) -- cheese\nshop:addItem({PELT}, 0, {PELT_PAYS}) -- rat pelt\n"
        ))
}

pub const LOGOUT_REFUSED: &str = "You may not logout during or immediately after a fight!";

/// The rat as a real server's monster file describes one.
const RAT_LUA: &str = r#"local mType = Game.createMonsterType("Rat")
local monster = {}

monster.name = "Rat"
monster.description = "a rat"
monster.experience = 5
monster.health = 30
monster.maxHealth = 30
monster.corpse = 600
monster.speed = 67

monster.flags = {
	attackable = true,
	hostile = true,
	targetDistance = 1,
	runHealth = 0,
}

monster.attacks = {
	{ name = "melee", interval = 2000, chance = 100, minDamage = 0, maxDamage = -4 },
}

monster.loot = {
	{ name = "gold coin", chance = 100000, maxCount = 4 },
}

mType:register(monster)
"#;

/// The one spell of the sim's world, for knights, as a real server's script states it.
pub const SPELL_WORDS: &str = "exura ico";
pub const SPELL_MANA: u32 = 40;
pub const SPELL_HEALS: u32 = 30;
pub const POTION_HEALS: u32 = 50;
const SPELL_LUA: &str = r#"local combat = Combat()
combat:setParameter(COMBAT_PARAM_TYPE, COMBAT_HEALING)

local spell = Spell("instant")
function spell.onCastSpell(creature, variant)
	return true
end

spell:name("Wound Cleansing")
spell:words("exura ico")
spell:group("healing")
spell:vocation("knight;true", "elite knight;true")
spell:cooldown(1 * 1000)
spell:groupCooldown(1 * 1000)
spell:level(8)
spell:mana(40)
spell:isSelfTarget(true)
spell:isAggressive(false)
spell:needLearn(false)
spell:register()
"#;

/// What the server's food script would say: how filling each food is.
pub const FOOD_LUA: &str = r#"local action = Action()

local foods = {
	[720] = {9, "Smack."}, -- cheese
}

function action.onUse(player, item, fromPosition, target, toPosition, isHotkey)
	return true
end
"#;

/// The item types of the sim's world, as the bot would read them from `items.otb`.
pub fn item_types() -> Vec<ItemType> {
    let item =
        |id, group, flags, speed, top_order| ItemType { id, group, flags, speed, top_order, ..ItemType::default() };
    vec![
        item(GROUND, ItemGroup::Ground, 0, 150, 0),
        item(
            WALL,
            ItemGroup::None,
            flag::BLOCK_SOLID | flag::BLOCK_PROJECTILE | flag::BLOCK_PATHFIND | flag::ALWAYS_ON_TOP,
            0,
            3,
        ),
        item(TELEPORT, ItemGroup::None, flag::BLOCK_PATHFIND | flag::ALWAYS_ON_TOP, 0, 2),
        item(COINS, ItemGroup::None, flag::STACKABLE | flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
        item(LOCKER, ItemGroup::Container, flag::BLOCK_SOLID | flag::BLOCK_PROJECTILE | flag::BLOCK_PATHFIND, 0, 0),
        item(CHEST, ItemGroup::Container, 0, 0, 0),
        item(BOX_I, ItemGroup::Container, 0, 0, 0),
        item(CORPSE, ItemGroup::Container, 0, 0, 0),
        item(POTION, ItemGroup::None, flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
        item(BACKPACK, ItemGroup::Container, flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
        item(CHEESE, ItemGroup::None, flag::STACKABLE | flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
        item(PELT, ItemGroup::None, flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
        item(SWORD, ItemGroup::None, flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
        item(HELMET, ItemGroup::None, flag::PICKUPABLE | flag::MOVEABLE, 0, 0),
    ]
}

/// The way out of town: a gate in the east wall, a road, and at its end a field
/// where rats live.
pub const GATE: Position = Position::new(EAST, 1000, FLOOR);
pub const WILDS_WEST: u16 = 1045;
pub const WILDS_EAST: u16 = 1057;
/// Where the rats of the field start out. They are only there when the sim is
/// started with `wildlife`.
pub const RATS: [Position; 3] =
    [Position::new(1051, 1000, FLOOR), Position::new(1053, 1003, FLOOR), Position::new(1050, 997, FLOOR)];
pub const RAT_HEALTH: u32 = 30;

fn in_town(pos: Position) -> bool {
    pos.z == FLOOR && (WEST..=EAST).contains(&pos.x) && (NORTH..=SOUTH).contains(&pos.y)
}

pub fn is_wall(pos: Position) -> bool {
    if !in_town(pos) {
        return false;
    }
    let edge = (pos.x == WEST || pos.x == EAST || pos.y == NORTH || pos.y == SOUTH) && pos != GATE;
    let divider = pos.x == DIVIDER_X && pos != GAP;
    let pillar = pos.x < DIVIDER_X && pos.x.is_multiple_of(4) && pos.y.is_multiple_of(4);
    edge || divider || pillar
}

pub fn in_arena(pos: Position) -> bool {
    let road = (EAST..WILDS_WEST).contains(&pos.x) && (GATE.y - 1..=GATE.y + 1).contains(&pos.y);
    let field = (WILDS_WEST..=WILDS_EAST).contains(&pos.x) && (GATE.y - 6..=GATE.y + 6).contains(&pos.y);
    in_town(pos) || (pos.z == FLOOR && (road || field))
}

#[derive(Clone, Debug)]
pub struct Account {
    pub account: String,
    pub password: String,
    pub character: String,
    pub spawn: Position,
}

impl Account {
    pub fn new(account: &str, password: &str, character: &str, spawn: Position) -> Self {
        Self { account: account.into(), password: password.into(), character: character.into(), spawn }
    }
}

#[derive(Clone, Debug)]
pub struct SimConfig {
    pub accounts: Vec<Account>,
    /// The real server pings every 5 seconds.
    pub ping_every: Duration,
    /// How long a step takes: like the real server, the sim carries out the next
    /// step only when the one before is over (three times as long diagonally). The
    /// default is what the real server gives a level 8 character on plain ground.
    pub step_time: Duration,
    /// Every player's first this-many logout requests are refused, as after a fight.
    pub logout_refusals: u32,
    /// How often a creature in a fight strikes. The real server: every 2 seconds.
    pub fight_turn: Duration,
    /// The least and the most a player's blow takes off a monster.
    pub player_hit: (u32, u32),
    /// What every player logs in with.
    pub mana: u32,
    pub potions: u32,
    /// Whether the rats of the field outside town are there.
    pub wildlife: bool,
    /// The wildlife keeps to itself: it neither comes for anybody nor bites.
    pub tame: bool,
    /// What lies in the body of every monster that dies.
    pub loot: Vec<Item>,
    /// The coins every player logs in with.
    pub coins: u8,
    /// Every player logs in with a sword in the right hand.
    pub armed: bool,
    /// So many of the first shop windows shut by themselves after a moment.
    pub windows_that_shut: u32,
    /// What these characters have in the backpack besides, by name.
    pub bags: Vec<(String, Vec<Item>)>,
    /// Whoever logs in with a character that is still in the game gets it as it stands
    /// there. Without this such a login is refused.
    pub hands_over: bool,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            ping_every: Duration::from_millis(500),
            step_time: Duration::from_millis(680),
            logout_refusals: 0,
            fight_turn: Duration::from_millis(2000),
            player_hit: (6, 10),
            mana: 35,
            potions: 0,
            armed: false,
            wildlife: false,
            tame: false,
            loot: Vec::new(),
            coins: 0,
            windows_that_shut: 0,
            bags: Vec::new(),
            hands_over: false,
        }
    }
}

/// What happened, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SimEvent {
    Login(String),
    LoginRefused {
        character: String,
        reason: String,
    },
    Step {
        who: String,
        to: Position,
    },
    StepRefused {
        who: String,
        to: Position,
    },
    Turn {
        who: String,
        dir: Direction,
    },
    Said {
        who: String,
        text: String,
    },
    /// A private message.
    Whispered {
        who: String,
        to: String,
        text: String,
    },
    /// The player answered a ping.
    Pong(String),
    LogoutRefused(String),
    Logout(String),
    /// The player stepped on the teleport.
    Teleported(String),
    /// The player chose a creature to attack.
    Attack {
        who: String,
        target: String,
    },
    /// A monster's blow landed on a player.
    Hurt {
        who: String,
        by: String,
        damage: u32,
    },
    Killed {
        monster: String,
        by: String,
    },
    /// The player said a spell's words and the spell worked.
    Cast {
        who: String,
        words: String,
    },
    JoinedParty(String),
    LeftParty(String),
    /// The player drank a potion.
    Drank(String),
    /// The player used a potion on another one.
    Healed {
        who: String,
        whom: String,
    },
    /// The player threw something out of its backpack on the ground.
    Threw {
        who: String,
        item: u16,
        count: u32,
        at: Position,
    },
    /// The player picked something up from the ground.
    PickedUp {
        who: String,
        item: u16,
        count: u32,
    },
    /// The player took something out of the body that lies there.
    Looted {
        who: String,
        at: Position,
        item: u16,
        count: u32,
    },
    /// The player ate.
    Ate(String),
    /// The player sold something to the shopkeeper.
    Sold {
        who: String,
        item: u16,
        count: u32,
    },
    /// The player bought something from the shopkeeper.
    Bought {
        who: String,
        item: u16,
        count: u32,
    },
    /// The shop window the player had open was closed.
    ShopClosed(String),
    /// The player's health ran out.
    Died(String),
    /// The connection closed without a logout.
    Dropped(String),
    /// Somebody logged in with a character that was still in the game.
    TakenOver(String),
    /// A message the sim does not act on.
    Other {
        who: String,
        msg: String,
    },
}

struct Player {
    id: u32,
    name: String,
    pos: Position,
    facing: Direction,
    /// Lower arrived earlier on its tile; fixes the order of creatures in a stack.
    arrival: u64,
    /// Creatures this client has been introduced to.
    known: HashSet<u32>,
    logout_refusals_left: u32,
    /// Payloads for this player's connection; `None` for a puppet.
    tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    /// Counts its connections: only the newest one may take it out of the game.
    line: u32,
    is_npc: bool,
    health: u32,
    max_health: u32,
    /// What makes this creature a monster.
    beast: Option<Beast>,
    /// The creature it attacks whenever that one is next to it.
    target: Option<u32>,
    mana: u32,
    potions: u32,
    next_spell: Option<tokio::time::Instant>,
    next_blow: Option<tokio::time::Instant>,
    next_move: Option<tokio::time::Instant>,
    /// What is in the backpack, the first slot first.
    bag: Vec<Item>,
    level: u16,
    helmet: Option<Item>,
    /// The containers this client has open, by the number it gave each.
    open: Vec<(u8, Open)>,
    /// Food keeps healing until then.
    fed_until: Option<tokio::time::Instant>,
    next_regen: Option<tokio::time::Instant>,
    /// The shopkeeper is listening to this player; with its window open.
    greeted: bool,
    shop_open: bool,
    /// When the window shuts by itself.
    shuts_at: Option<tokio::time::Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Bag,
    /// The body with this place in `State::corpses`.
    Body(usize),
    Depot(u16),
}

struct Corpse {
    at: Position,
    loot: Vec<Item>,
}

#[derive(Clone, Copy, Debug)]
struct Beast {
    max_hit: u32,
    experience: u32,
}

const PLAYER_HEALTH: u32 = 185;
/// What a player has when the sim starts, and what each death takes away.
const EXPERIENCE: u32 = 5000;
const DEATH_COSTS: u32 = 400;
/// What a dead monster leaves on its tile.
pub const CORPSE: u16 = 600;
pub const POTION: u16 = 700;
/// What every player carries on its back.
pub const BACKPACK: u16 = 710;
pub const CHEESE: u16 = 720;
/// Something a monster leaves that the shopkeeper pays for.
pub const PELT: u16 = 730;
pub const SWORD: u16 = 740;
pub const HELMET: u16 = 750;
/// What the shopkeeper charges for a piece of cheese, and pays for a pelt.
pub const CHEESE_COSTS: u32 = 5;
pub const PELT_PAYS: u32 = 4;
/// The shopkeeper hears a player this far off.
const EARSHOT: u32 = 3;
/// How long one piece of food keeps healing, and how much each second.
const FOOD_LASTS: Duration = Duration::from_secs(60);
const FOOD_HEALS: u32 = 2;
/// With this much eaten ahead, nobody can eat more.
const FULL: Duration = Duration::from_secs(150);
/// A monster notices players this close.
const MONSTER_SIGHT: u32 = 5;

#[derive(Default)]
struct State {
    players: Vec<Player>,
    events: Vec<SimEvent>,
    refuse_next_login: bool,
    next_id: u32,
    arrivals: u64,
    /// Where dead monsters lie, oldest first.
    corpses: Vec<Corpse>,
    /// What every body holds.
    loot: Vec<Item>,
    dice: u64,
    /// The mana and the potions a player logs in with.
    purse: (u32, u32),
    armed: bool,
    coins: u8,
    windows_that_shut: u32,
    bags: Vec<(String, Vec<Item>)>,
    depots: HashMap<String, Vec<Item>>,
    /// What was thrown on the ground, the newest last.
    lying: Vec<(Position, Item)>,
    /// Who has died, once for each time: they come back in the temple, with less experience.
    died: Vec<String>,
    /// Who invited whom into a party, and who is in whose: (leader, the other).
    invitations: Vec<(u32, u32)>,
    members: Vec<(u32, u32)>,
}

impl State {
    fn index(&self, id: u32) -> Option<usize> {
        self.players.iter().position(|p| p.id == id)
    }

    /// The creatures on a tile, in stack order.
    fn creatures_at(&self, pos: Position) -> Vec<&Player> {
        let mut found: Vec<&Player> = self.players.iter().filter(|p| p.pos == pos).collect();
        found.sort_by_key(|p| p.arrival);
        found
    }

    fn walkable(&self, pos: Position) -> bool {
        in_arena(pos) && !is_wall(pos) && self.creatures_at(pos).is_empty()
    }

    /// Stack position of a creature: after the ground and anything drawn on top of it.
    fn stack_pos(&self, id: u32) -> u8 {
        let Some(p) = self.index(id).map(|i| &self.players[i]) else { return 1 };
        let below = 1 + u8::from(p.pos == TELEPORT_AT);
        below + self.creatures_at(p.pos).iter().position(|c| c.id == id).unwrap_or(0) as u8
    }

    /// Moves a player somewhere out of step range, as a teleport does: it vanishes
    /// for those who saw it, gets a whole new map, and appears for those who see it now.
    fn teleport(&mut self, id: u32, to: Position) {
        let Some(who) = self.index(id) else { return };
        let (from, stack_pos) = (self.players[who].pos, self.stack_pos(id));
        for viewer in 0..self.players.len() {
            if viewer != who && can_see(self.players[viewer].pos, from) {
                self.send_msg(viewer, &ServerMsg::TileRemove { pos: from, stack_pos });
            }
        }
        self.arrivals += 1;
        self.players[who].pos = to;
        self.players[who].arrival = self.arrivals;
        let payload = self.with_known(who, |state, known| {
            let mut w = Writer::new();
            let cell = std::cell::RefCell::new(known);
            server::write_map_description(
                &mut w,
                &|p: Position| state.tile_for(state.players[who].id, p, &mut cell.borrow_mut()),
                to,
            );
            w.into_bytes()
        });
        self.send(who, payload);
        self.announce_arrival(who);
    }

    /// How `subject` stands to `viewer`, as the shield next to its name shows.
    fn party_mark(&self, viewer: u32, subject: u32) -> PartyMark {
        let leader = |id: u32| {
            let member = self.members.iter().find(|(_, member)| *member == id).map(|(leader, _)| *leader);
            member.or_else(|| self.members.iter().any(|(leader, _)| *leader == id).then_some(id))
        };
        if leader(subject).is_some() && leader(subject) == leader(viewer) {
            return if leader(subject) == Some(subject) { PartyMark::Leader } else { PartyMark::Member };
        }
        if self.invitations.contains(&(subject, viewer)) {
            PartyMark::Inviting
        } else if self.invitations.contains(&(viewer, subject)) {
            PartyMark::Invited
        } else {
            PartyMark::None
        }
    }

    /// Everybody is told how everybody stands now.
    fn tell_parties(&mut self) {
        for viewer in 0..self.players.len() {
            let known: Vec<u32> = self.players[viewer].known.iter().copied().collect();
            for id in known {
                let shield = self.party_mark(self.players[viewer].id, id);
                self.send_msg(viewer, &ServerMsg::CreatureShield { id, shield });
            }
        }
    }

    fn invite(&mut self, leader: u32, guest: u32) {
        self.invitations.push((leader, guest));
        self.tell_parties();
    }

    fn join_party(&mut self, id: u32, leader: u32) {
        let Some(who) = self.index(id) else { return };
        let before = self.invitations.len();
        self.invitations.retain(|invitation| *invitation != (leader, id));
        if self.invitations.len() < before {
            self.members.push((leader, id));
            self.events.push(SimEvent::JoinedParty(self.players[who].name.clone()));
            self.tell_parties();
        }
    }

    fn leave_party(&mut self, id: u32) {
        let Some(who) = self.index(id) else { return };
        let before = self.members.len();
        self.members.retain(|(_, member)| *member != id);
        if self.members.len() < before {
            self.events.push(SimEvent::LeftParty(self.players[who].name.clone()));
            self.tell_parties();
        }
    }

    fn block(&self, viewer: u32, subject: &Player, known: &mut HashSet<u32>) -> CreatureBlock {
        let intro = known.insert(subject.id).then(|| CreatureIntro {
            forget_id: 0,
            name: subject.name.clone(),
            guild_emblem: 0,
        });
        CreatureBlock {
            id: subject.id,
            kind: kind_of(subject.id),
            intro,
            health_percent: (subject.health * 100).div_ceil(subject.max_health.max(1)).min(100) as u8,
            facing: Some(subject.facing),
            outfit: Outfit { look_type: 128, head: 78, body: 69, legs: 58, feet: 76, addons: 0, ..Outfit::default() },
            light_level: 0,
            light_color: 0,
            speed: 220,
            skull: Skull::None,
            party_shield: self.party_mark(viewer, subject.id),
            blocks_path: true,
        }
    }

    /// The things on a tile as `viewer` is told about them. Introduces creatures.
    fn tile_for(&self, viewer: u32, pos: Position, known: &mut HashSet<u32>) -> Option<Vec<Thing>> {
        if !in_arena(pos) {
            return None;
        }
        let mut things = vec![Thing::Item(Item::new(GROUND))];
        if is_wall(pos) && !is_locker(pos) {
            things.push(Thing::Item(Item::new(WALL)));
        }
        if pos == TELEPORT_AT {
            things.push(Thing::Item(Item::new(TELEPORT)));
        }
        for creature in self.creatures_at(pos) {
            things.push(Thing::Creature(self.block(viewer, creature, known)));
        }
        // The newest lies on top.
        for (_, item) in self.lying.iter().rev().filter(|(at, _)| *at == pos) {
            things.push(Thing::Item(*item));
        }
        for _ in self.corpses.iter().filter(|c| c.at == pos) {
            things.push(Thing::Item(Item::new(CORPSE)));
        }
        if pos == COINS_AT {
            things.push(Thing::Item(Item { id: COINS, subtype: Some(37) }));
        }
        if is_locker(pos) {
            things.push(Thing::Item(Item::new(LOCKER)));
        }
        Some(things)
    }

    fn send(&self, to: usize, payload: Vec<u8>) {
        if let Some(tx) = &self.players[to].tx {
            let _ = tx.send(payload);
        }
    }

    fn send_msg(&self, to: usize, msg: &ServerMsg) {
        let mut w = Writer::new();
        msg.encode(&mut w);
        self.send(to, w.into_bytes());
    }

    /// Writes with the viewer's knowledge of creatures, which the closure may extend.
    fn with_known<R>(&mut self, viewer: usize, f: impl FnOnce(&State, &mut HashSet<u32>) -> R) -> R {
        let mut known = std::mem::take(&mut self.players[viewer].known);
        let result = f(self, &mut known);
        self.players[viewer].known = known;
        result
    }

    fn add_player(
        &mut self,
        name: &str,
        pos: Position,
        refusals: u32,
        tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    ) -> u32 {
        self.add_creature(0x1000_0000, None, name, pos, refusals, tx)
    }

    /// Clients tell players, monsters and NPCs apart by the range their ids are in.
    fn add_creature(
        &mut self,
        id_range: u32,
        beast: Option<(u32, Beast)>,
        name: &str,
        pos: Position,
        refusals: u32,
        tx: Option<mpsc::UnboundedSender<Vec<u8>>>,
    ) -> u32 {
        self.next_id += 1;
        self.arrivals += 1;
        let id = id_range + self.next_id;
        let health = beast.map_or(PLAYER_HEALTH, |(health, _)| health);
        self.players.push(Player {
            id,
            name: name.into(),
            pos,
            facing: Direction::South,
            arrival: self.arrivals,
            known: HashSet::new(),
            logout_refusals_left: refusals,
            tx,
            line: 0,
            is_npc: false,
            health,
            max_health: health,
            beast: beast.map(|(_, beast)| beast),
            target: None,
            mana: self.purse.0,
            potions: self.purse.1,
            next_spell: None,
            next_blow: None,
            next_move: None,
            level: 8,
            helmet: None,
            bag: {
                let coins = (self.coins > 0).then_some(Item { id: COINS, subtype: Some(self.coins) });
                let more = self.bags.iter().find(|(who, _)| who == name).map(|(_, items)| items.clone());
                coins.into_iter().chain(more.into_iter().flatten()).collect()
            },
            open: Vec::new(),
            fed_until: None,
            next_regen: None,
            greeted: false,
            shop_open: false,
            shuts_at: None,
        });
        let me = self.players.len() - 1;
        if self.players[me].tx.is_some() {
            self.welcome(me);
        }
        self.announce_arrival(me);
        id
    }

    /// The first packet of a client: itself, the map around it, and how it is.
    fn welcome(&mut self, me: usize) {
        let payload = self.with_known(me, |state, known| {
            let player = &state.players[me];
            let mut w = Writer::new();
            ServerMsg::SelfAppear { player_id: player.id, can_report_bugs: false }.encode(&mut w);
            let cell = std::cell::RefCell::new(known);
            server::write_map_description(
                &mut w,
                &|p: Position| state.tile_for(player.id, p, &mut cell.borrow_mut()),
                player.pos,
            );
            state.stats(me).encode(&mut w);
            ServerMsg::InventorySet { slot: Slot::Back, item: Item::new(BACKPACK) }.encode(&mut w);
            if let Some(item) = player.helmet {
                ServerMsg::InventorySet { slot: Slot::Head, item }.encode(&mut w);
            }
            if state.armed {
                ServerMsg::InventorySet { slot: Slot::RightHand, item: Item::new(SWORD) }.encode(&mut w);
            }
            ServerMsg::TextMessage { class: Notice::Status, text: "Welcome to the test arena.".into() }.encode(&mut w);
            w.into_bytes()
        });
        self.send(me, payload);
    }

    fn deaths(&self, name: &str) -> usize {
        self.died.iter().filter(|who| *who == name).count()
    }

    fn stats(&self, who: usize) -> ServerMsg {
        let player = &self.players[who];
        ServerMsg::Stats(PlayerStats {
            health: player.health,
            max_health: PLAYER_HEALTH,
            free_capacity: 47000,
            experience: EXPERIENCE.saturating_sub(DEATH_COSTS * self.deaths(&player.name) as u32),
            level: player.level,
            mana: player.mana.min(u32::from(u16::MAX)) as _,
            max_mana: 90,
            soul: 100,
            stamina_minutes: 2520,
            ..PlayerStats::default()
        })
    }

    /// A player dies and is gone from the world until it logs in again.
    fn dies(&mut self, who: usize) {
        let (id, name) = (self.players[who].id, self.players[who].name.clone());
        self.died.push(name.clone());
        self.events.push(SimEvent::Died(name));
        self.send_msg(who, &ServerMsg::Death);
        self.remove_player(id);
    }

    /// Gives a character that is still in the game to a new connection. The old one, if
    /// there is one yet, is closed. Returns the character's id and the new one's number.
    fn hand_over(&mut self, who: usize, tx: mpsc::UnboundedSender<Vec<u8>>) -> (u32, u32) {
        let player = &mut self.players[who];
        player.tx = Some(tx);
        player.line += 1;
        player.known.clear();
        player.open.clear();
        player.target = None;
        self.welcome(who);
        (self.players[who].id, self.players[who].line)
    }

    /// The connection with this number has ended, by a logout or without one. A character
    /// that is no longer its own stays as it is.
    fn line_ended(&mut self, id: u32, line: u32, name: String, logout: bool) {
        if self.index(id).is_some_and(|who| self.players[who].line != line) {
            return;
        }
        self.remove_player(id);
        self.events.push(if logout { SimEvent::Logout(name) } else { SimEvent::Dropped(name) });
    }

    /// Tells everyone who can see it that `who` now stands where it stands.
    fn announce_arrival(&mut self, who: usize) {
        let (id, pos) = (self.players[who].id, self.players[who].pos);
        let stack_pos = self.stack_pos(id);
        for viewer in 0..self.players.len() {
            if viewer != who && can_see(self.players[viewer].pos, pos) {
                let thing = self.with_known(viewer, |state, known| {
                    Thing::Creature(state.block(state.players[viewer].id, &state.players[who], known))
                });
                self.send_msg(viewer, &ServerMsg::TileAdd { pos, stack_pos, thing });
            }
        }
    }

    fn remove_player(&mut self, id: u32) {
        let Some(who) = self.index(id) else { return };
        let (pos, stack_pos) = (self.players[who].pos, self.stack_pos(id));
        for viewer in 0..self.players.len() {
            if viewer != who && can_see(self.players[viewer].pos, pos) {
                self.send_msg(viewer, &ServerMsg::TileRemove { pos, stack_pos });
            }
        }
        self.players.remove(who);
    }

    fn step(&mut self, id: u32, dir: Direction) {
        let Some(who) = self.index(id) else { return };
        let name = self.players[who].name.clone();
        let from = self.players[who].pos;
        let Some(to) = from.step(dir).filter(|to| self.walkable(*to)) else {
            let to = from.step(dir).unwrap_or(from);
            if self.players[who].beast.is_some() {
                return;
            }
            self.events.push(SimEvent::StepRefused { who: name, to });
            self.send_msg(who, &ServerMsg::CancelWalk { facing: Some(self.players[who].facing) });
            return;
        };
        let old_stack = self.stack_pos(id);
        self.arrivals += 1;
        self.players[who].pos = to;
        self.players[who].arrival = self.arrivals;
        self.players[who].facing = match dir.delta() {
            (dx, _) if dx > 0 => Direction::East,
            (dx, _) if dx < 0 => Direction::West,
            (_, dy) if dy < 0 => Direction::North,
            _ => Direction::South,
        };
        let new_stack = self.stack_pos(id);
        // What monsters do is told by what happens to players.
        if self.players[who].beast.is_none() {
            self.events.push(SimEvent::Step { who: name, to });
        }
        for viewer in 0..self.players.len() {
            if viewer == who {
                let payload = self.with_known(viewer, |state, known| {
                    let mut w = Writer::new();
                    ServerMsg::CreatureMove { from, stack_pos: old_stack, to }.encode(&mut w);
                    let cell = std::cell::RefCell::new(known);
                    server::write_step_strips(
                        &mut w,
                        &|p: Position| state.tile_for(state.players[viewer].id, p, &mut cell.borrow_mut()),
                        from,
                        to,
                    );
                    w.into_bytes()
                });
                self.send(viewer, payload);
                continue;
            }
            let at = self.players[viewer].pos;
            match (can_see(at, from), can_see(at, to)) {
                (true, true) => self.send_msg(viewer, &ServerMsg::CreatureMove { from, stack_pos: old_stack, to }),
                (true, false) => self.send_msg(viewer, &ServerMsg::TileRemove { pos: from, stack_pos: old_stack }),
                (false, true) => {
                    let thing = self.with_known(viewer, |state, known| {
                        Thing::Creature(state.block(state.players[viewer].id, &state.players[who], known))
                    });
                    self.send_msg(viewer, &ServerMsg::TileAdd { pos: to, stack_pos: new_stack, thing });
                }
                (false, false) => {}
            }
        }
        if to == TELEPORT_AT {
            self.events.push(SimEvent::Teleported(self.players[who].name.clone()));
            self.teleport(id, TELEPORT_TO);
        }
    }

    fn turn(&mut self, id: u32, dir: Direction) {
        let Some(who) = self.index(id) else { return };
        self.players[who].facing = dir;
        let (pos, stack_pos) = (self.players[who].pos, self.stack_pos(id));
        self.events.push(SimEvent::Turn { who: self.players[who].name.clone(), dir });
        for viewer in 0..self.players.len() {
            if can_see(self.players[viewer].pos, pos) {
                self.send_msg(
                    viewer,
                    &ServerMsg::TileChange {
                        pos,
                        stack_pos,
                        change: TileChange::Turn { creature_id: id, facing: Some(dir) },
                    },
                );
            }
        }
    }

    fn say(&mut self, id: u32, text: &str) {
        let Some(who) = self.index(id) else { return };
        let (pos, name) = (self.players[who].pos, self.players[who].name.clone());
        self.events.push(SimEvent::Said { who: name.clone(), text: text.into() });
        let msg = ServerMsg::Speak(Speak {
            statement_id: 0,
            speaker: name,
            level: 8,
            class: Voice::Say,
            pos: Some(pos),
            channel: None,
            text: text.into(),
        });
        for viewer in 0..self.players.len() {
            let at = self.players[viewer].pos;
            if at.z == pos.z && at.distance(pos) <= 7 {
                self.send_msg(viewer, &msg);
            }
        }
    }

    /// A private message reaches the one it is for, wherever they are.
    fn whisper(&mut self, id: u32, to: &str, text: &str) {
        let Some(who) = self.index(id) else { return };
        let name = self.players[who].name.clone();
        self.events.push(SimEvent::Whispered { who: name.clone(), to: to.into(), text: text.into() });
        let msg = ServerMsg::Speak(Speak {
            statement_id: 0,
            speaker: name,
            level: 8,
            class: Voice::Private,
            pos: None,
            channel: None,
            text: text.into(),
        });
        if let Some(viewer) = self.players.iter().position(|p| p.name.eq_ignore_ascii_case(to)) {
            self.send_msg(viewer, &msg);
        }
    }
}

fn points(n: u32) -> String {
    format!("{n} hitpoint{}", if n == 1 { "" } else { "s" })
}

/// Fights: monsters go for the nearest player and bite; a player's target is hit
/// whenever it stands next to the player.
impl State {
    fn roll(&mut self, low: u32, high: u32) -> u32 {
        self.dice = self.dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        low + ((self.dice >> 33) % u64::from(high.saturating_sub(low) + 1)) as u32
    }

    fn add_monster(&mut self, name: &str, pos: Position, health: u32, max_hit: u32) -> u32 {
        let beast = Beast { max_hit, experience: health / 2 };
        self.add_creature(0x4000_0000, Some((health, beast)), name, pos, 0, None)
    }

    /// Tells everyone in sight how healthy a creature looks now.
    fn show_health(&self, who: usize) {
        let subject = &self.players[who];
        let percent = (subject.health * 100).div_ceil(subject.max_health.max(1)).min(100) as u8;
        for viewer in 0..self.players.len() {
            if can_see(self.players[viewer].pos, subject.pos) {
                self.send_msg(viewer, &ServerMsg::CreatureHealth { id: subject.id, percent });
            }
        }
    }

    fn attack(&mut self, id: u32, target: u32) {
        let Some(who) = self.index(id) else { return };
        let whom = self.index(target);
        if let Some(t) = whom {
            let event = SimEvent::Attack { who: self.players[who].name.clone(), target: self.players[t].name.clone() };
            self.events.push(event);
        }
        // Here players cannot be fought, but the asking is on record.
        match whom.filter(|t| self.players[*t].beast.is_some()) {
            Some(_) => self.players[who].target = Some(target),
            None => {
                self.players[who].target = None;
                if target != 0 {
                    self.send_msg(who, &ServerMsg::CancelTarget);
                }
            }
        }
    }

    /// Whether these were a spell's words, and so not something said to anyone.
    fn cast(&mut self, id: u32, text: &str, now: tokio::time::Instant) -> bool {
        let Some(who) = self.index(id).filter(|_| text.trim().eq_ignore_ascii_case(SPELL_WORDS)) else {
            return false;
        };
        let refusal = if self.players[who].next_spell.is_some_and(|t| now < t) {
            Some("You are exhausted.")
        } else if self.players[who].mana < SPELL_MANA {
            Some("You do not have enough mana.")
        } else {
            None
        };
        if let Some(text) = refusal {
            self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Small, text: text.into() });
            return true;
        }
        self.players[who].mana -= SPELL_MANA;
        self.players[who].next_spell = Some(now + Duration::from_millis(1000));
        self.events.push(SimEvent::Cast { who: self.players[who].name.clone(), words: SPELL_WORDS.into() });
        self.heal(who, SPELL_HEALS, "You healed yourself for");
        let (pos, speaker) = (self.players[who].pos, self.players[who].name.clone());
        let class = Voice::Say;
        let said =
            Speak { statement_id: 0, speaker, level: 8, class, pos: Some(pos), channel: None, text: text.into() };
        for viewer in 0..self.players.len() {
            if can_see(self.players[viewer].pos, pos) {
                self.send_msg(viewer, &ServerMsg::Speak(said.clone()));
            }
        }
        true
    }

    /// A player uses something it carries on a creature, as with a hotkey.
    fn use_on(&mut self, id: u32, item_id: u16, target: u32) {
        let Some(who) = self.index(id) else { return };
        // Anybody right beside the player can be given one.
        let at = self.players[who].pos;
        let patient = self.index(target).filter(|t| {
            let them = &self.players[*t];
            them.beast.is_none() && !them.is_npc && them.pos.z == at.z && them.pos.distance(at) <= 1
        });
        let (Some(patient), true, true) = (patient, item_id == POTION, self.players[who].potions > 0) else {
            let text = "Sorry, not possible.".to_string();
            self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Small, text });
            return;
        };
        let text = match self.players[who].potions {
            1 => "Using the last health potion...".to_string(),
            n => format!("Using one of {n} health potions..."),
        };
        self.players[who].potions -= 1;
        self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Look, text });
        let healer = self.players[who].name.clone();
        if patient == who {
            self.events.push(SimEvent::Drank(healer));
            self.heal(who, POTION_HEALS, "You gained");
        } else {
            self.heal(patient, POTION_HEALS, &format!("You were healed by {healer} for"));
            self.events.push(SimEvent::Healed { who: healer, whom: self.players[patient].name.clone() });
        }
    }

    fn refuse(&self, who: usize, text: &str) {
        self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Small, text: text.into() });
    }

    /// The client's number for the backpack, when it has it open.
    fn bag_open(&self, who: usize) -> Option<u8> {
        self.players[who].open.iter().find(|(_, open)| *open == Open::Bag).map(|(cid, _)| *cid)
    }

    fn open_depot(&mut self, who: usize, at: Place, item_id: u16, index: u8) {
        let player = &self.players[who];
        let near = |pos: Position| player.pos.z == pos.z && player.pos.distance(pos) <= 1;
        let inside = |outer| {
            matches!(at, Place::Held { container, index: 0 }
            if player.open.contains(&(container, Open::Depot(outer))))
        };
        let (name, capacity, items) = match item_id {
            LOCKER if matches!(at, Place::Ground { pos, stack: 1 } if is_locker(pos) && near(pos)) => {
                ("locker", 3, vec![Item::new(CHEST)])
            }
            CHEST if inside(LOCKER) => ("chest", 20, vec![Item::new(BOX_I)]),
            BOX_I if inside(CHEST) => ("box I", 32, self.depots.get(&player.name).cloned().unwrap_or_default()),
            _ => return self.refuse(who, "Sorry, not possible."),
        };
        let open = &mut self.players[who].open;
        open.retain(|(n, _)| *n != index);
        open.push((index, Open::Depot(item_id)));
        self.send_msg(
            who,
            &ServerMsg::ContainerOpen {
                id: index,
                item: Item::new(item_id),
                name: name.into(),
                capacity,
                has_parent: item_id != LOCKER,
                items,
            },
        );
    }

    fn use_item(&mut self, id: u32, at: Place, item_id: u16, index: u8, now: tokio::time::Instant) {
        let Some(who) = self.index(id) else { return };
        if DEPOT.windows.contains(&item_id) {
            return self.open_depot(who, at, item_id, index);
        }
        let Place::Ground { pos, .. } = at else {
            if at == Place::Worn(Slot::Back) && item_id == BACKPACK {
                // Using an open container closes it.
                if let Some(cid) = self.bag_open(who) {
                    self.close_container(id, cid);
                    return;
                }
                self.players[who].open.retain(|(cid, _)| *cid != index);
                self.players[who].open.push((index, Open::Bag));
                let (item, name, items) = (Item::new(BACKPACK), "backpack".to_string(), self.players[who].bag.clone());
                let open = ServerMsg::ContainerOpen { id: index, item, name, capacity: 20, has_parent: false, items };
                self.send_msg(who, &open);
            } else if at == Place::Anywhere && item_id == CHEESE {
                self.eat(who, now);
            } else {
                self.refuse(who, "Sorry, not possible.");
            }
            return;
        };
        // The newest body on the tile, and only from next to it.
        let at = self.players[who].pos;
        let body = self.corpses.iter().rposition(|c| c.at == pos);
        match body {
            Some(body) if item_id == CORPSE && at.z == pos.z && at.distance(pos) <= 1 => {
                if self.corpses[body].loot.is_empty() {
                    return self.refuse(who, "You cannot use this object.");
                }
                self.players[who].open.retain(|(cid, _)| *cid != index);
                self.players[who].open.push((index, Open::Body(body)));
                let (item, name, items) = (Item::new(CORPSE), "dead rat".to_string(), self.corpses[body].loot.clone());
                let open = ServerMsg::ContainerOpen { id: index, item, name, capacity: 5, has_parent: false, items };
                self.send_msg(who, &open);
            }
            _ => self.refuse(who, "Sorry, not possible."),
        }
    }

    fn close_container(&mut self, id: u32, cid: u8) {
        let Some(who) = self.index(id) else { return };
        let before = self.players[who].open.len();
        self.players[who].open.retain(|(open, _)| *open != cid);
        if self.players[who].open.len() < before {
            self.send_msg(who, &ServerMsg::ContainerClose(cid));
        }
    }

    /// Shows everybody in sight that something lies on a tile, or no longer does.
    fn show_lying(&self, pos: Position, thing: Option<Item>) {
        let stack_pos = 1 + u8::from(pos == TELEPORT_AT) + self.creatures_at(pos).len() as u8;
        for viewer in (0..self.players.len()).filter(|v| can_see(self.players[*v].pos, pos)) {
            let msg = match thing {
                Some(item) => ServerMsg::TileAdd { pos, stack_pos, thing: Thing::Item(item) },
                None => ServerMsg::TileRemove { pos, stack_pos },
            };
            self.send_msg(viewer, &msg);
        }
    }

    fn remove_from_slot(&mut self, who: usize, slot: u8, item: Item, count: u32) {
        let cid = self.bag_open(who).expect("the bag is open");
        if count == item.count() {
            self.players[who].bag.remove(usize::from(slot));
            self.send_msg(who, &ServerMsg::ContainerRemove { id: cid, slot });
        } else {
            let rest = Item { id: item.id, subtype: Some((item.count() - count) as u8) };
            self.players[who].bag[usize::from(slot)] = rest;
            self.send_msg(who, &ServerMsg::ContainerUpdate { id: cid, slot, item: rest });
        }
    }

    /// Out of the backpack on the ground.
    fn throw(&mut self, who: usize, slot: u8, item_id: u16, count: u8, at: Position) {
        let item = self.players[who].bag.get(usize::from(slot)).copied().filter(|item| item.id == item_id);
        let here = self.players[who].pos;
        let (Some(item), true) = (item, in_arena(at) && !is_wall(at) && at.z == here.z && at.distance(here) <= 7)
        else {
            return self.refuse(who, "Sorry, not possible.");
        };
        let count = u32::from(count).clamp(1, item.count());
        self.remove_from_slot(who, slot, item, count);
        let thrown = Item { id: item.id, subtype: item.subtype.map(|_| count as u8) };
        self.lying.push((at, thrown));
        self.show_lying(at, Some(thrown));
        let who = self.players[who].name.clone();
        self.events.push(SimEvent::Threw { who, item: item_id, count, at });
    }

    /// What lies on top of a tile into the backpack, the whole pile.
    fn pick_up(&mut self, who: usize, item_id: u16, at: Position) {
        let near = self.players[who].pos.z == at.z && self.players[who].pos.distance(at) <= 1;
        let top = self.lying.iter().rposition(|(pos, _)| *pos == at);
        let Some(top) = top.filter(|i| near && self.lying[*i].1.id == item_id) else {
            return self.refuse(who, "Sorry, not possible.");
        };
        let (_, item) = self.lying.remove(top);
        self.show_lying(at, None);
        self.put_in_bag(who, item);
        let who = self.players[who].name.clone();
        self.events.push(SimEvent::PickedUp { who, item: item_id, count: item.count() });
    }

    fn deposit(&mut self, who: usize, slot: u8, id: u16, count: u8, window: u8) {
        let player = &self.players[who];
        let Some(item) = player.bag.get(usize::from(slot)).copied().filter(|it| it.id == id) else {
            return self.refuse(who, "Sorry, not possible.");
        };
        if !player.open.contains(&(window, Open::Depot(BOX_I)))
            || count == 0
            || u32::from(count) > item.count()
            || !LOCKERS.iter().any(|at| player.pos.z == at.z && player.pos.distance(*at) <= 1)
        {
            return self.refuse(who, "Sorry, not possible.");
        }
        let contents = self.depots.entry(player.name.clone()).or_default();
        if contents.len() >= 32 {
            return self.refuse(who, "There is not enough room.");
        }
        let moved = Item { id, subtype: item.subtype.map(|_| count) };
        let pile =
            contents.iter().position(|it| it.id == id && it.subtype.is_some() && it.count() + moved.count() <= 100);
        let change = if let Some(i) = pile {
            contents[i].subtype = Some((contents[i].count() + moved.count()) as u8);
            ServerMsg::ContainerUpdate { id: window, slot: i as u8, item: contents[i] }
        } else {
            contents.insert(0, moved);
            ServerMsg::ContainerAdd { id: window, item: moved }
        };
        self.remove_from_slot(who, slot, item, u32::from(count));
        self.send_msg(who, &change);
    }

    /// Out of an open body into the backpack, out of that on the ground, and back.
    fn move_thing(&mut self, id: u32, from: Place, item_id: u16, to: Place, count: u8) {
        let Some(who) = self.index(id) else { return };
        let player = &self.players[who];
        match (from, to) {
            (Place::Held { container, index }, Place::Held { container: bag, index: 255 })
                if self.bag_open(who) == Some(bag) && player.open.contains(&(container, Open::Depot(BOX_I))) =>
            {
                let contents = self.depots.entry(player.name.clone()).or_default();
                let slot = usize::from(index);
                if count != 1
                    || contents.get(slot) != Some(&Item::new(item_id))
                    || player.bag.len() >= 20
                    || !LOCKERS.iter().any(|at| player.pos.z == at.z && player.pos.distance(*at) <= 1)
                {
                    return self.refuse(who, "Sorry, not possible.");
                }
                let item = contents.remove(slot);
                self.send_msg(who, &ServerMsg::ContainerRemove { id: container, slot: index });
                return self.put_in_bag(who, item);
            }
            (Place::Held { container, index }, Place::Worn(Slot::Head)) if self.bag_open(who) == Some(container) => {
                let item = Item::new(HELMET);
                if count != 1
                    || item_id != HELMET
                    || player.level < 9
                    || player.bag.get(usize::from(index)) != Some(&item)
                {
                    return self.refuse(who, "Sorry, not possible.");
                }
                let mut slot = index;
                if let Some(old) = player.helmet {
                    if player.bag.len() >= 20 {
                        return self.refuse(who, "There is not enough room.");
                    }
                    self.put_in_bag(who, old);
                    slot += 1;
                }
                self.remove_from_slot(who, slot, item, 1);
                self.players[who].helmet = Some(item);
                return self.send_msg(who, &ServerMsg::InventorySet { slot: Slot::Head, item });
            }
            (Place::Held { container, index }, Place::Held { container: window, index: 255 })
                if self.bag_open(who) == Some(container) =>
            {
                return self.deposit(who, index, item_id, count, window);
            }
            (Place::Held { container, index }, Place::Ground { pos, .. }) if self.bag_open(who) == Some(container) => {
                return self.throw(who, index, item_id, count, pos);
            }
            (Place::Ground { pos, .. }, Place::Worn(Slot::Back)) => return self.pick_up(who, item_id, pos),
            _ => {}
        }
        let Place::Held { container: cid, index } = from else {
            return self.refuse(who, "Sorry, not possible.");
        };
        let body = self.players[who].open.iter().find(|(open, _)| *open == cid).map(|(_, what)| *what);
        let Some(Open::Body(body)) = body else {
            return self.refuse(who, "Sorry, not possible.");
        };
        let slot = usize::from(index);
        let item = self.corpses[body].loot.get(slot).copied().filter(|item| item.id == item_id);
        let (Some(item), true) = (item, to == Place::Worn(Slot::Back)) else {
            return self.refuse(who, "Sorry, not possible.");
        };
        self.corpses[body].loot.remove(slot);
        self.send_msg(who, &ServerMsg::ContainerRemove { id: cid, slot: slot as u8 });
        self.put_in_bag(who, item);
        let who = self.players[who].name.clone();
        self.events.push(SimEvent::Looted { who, at: self.corpses[body].at, item: item.id, count: item.count() });
    }

    /// Coins and food pile up; anything else takes the first slot.
    fn put_in_bag(&mut self, who: usize, item: Item) {
        let bag = self.bag_open(who);
        let pile = self.players[who].bag.iter().position(|have| have.id == item.id && item.subtype.is_some());
        match pile {
            Some(slot) => {
                // A pile holds a hundred; what is over starts a new one.
                let together = self.players[who].bag[slot].count() + item.count();
                self.players[who].bag[slot].subtype = Some(together.min(100) as u8);
                let pile = self.players[who].bag[slot];
                if let Some(id) = bag {
                    self.send_msg(who, &ServerMsg::ContainerUpdate { id, slot: slot as u8, item: pile });
                }
                if together > 100 {
                    let rest = Item { id: item.id, subtype: Some((together - 100) as u8) };
                    self.players[who].bag.insert(0, rest);
                    if let Some(id) = bag {
                        self.send_msg(who, &ServerMsg::ContainerAdd { id, item: rest });
                    }
                }
            }
            None => {
                self.players[who].bag.insert(0, item);
                if let Some(id) = bag {
                    self.send_msg(who, &ServerMsg::ContainerAdd { id, item });
                }
            }
        }
    }

    /// Takes up to `count` of an item out of the backpack; says how many it got.
    fn take_from_bag(&mut self, who: usize, item: u16, count: u32) -> u32 {
        let bag = self.bag_open(who);
        let mut left = count;
        for slot in (0..self.players[who].bag.len()).rev() {
            if left == 0 || self.players[who].bag[slot].id != item {
                continue;
            }
            let here = self.players[who].bag[slot].count();
            if here <= left {
                self.players[who].bag.remove(slot);
                left -= here;
                if let Some(id) = bag {
                    self.send_msg(who, &ServerMsg::ContainerRemove { id, slot: slot as u8 });
                }
            } else {
                self.players[who].bag[slot].subtype = Some((here - left) as u8);
                left = 0;
                let item = self.players[who].bag[slot];
                if let Some(id) = bag {
                    self.send_msg(who, &ServerMsg::ContainerUpdate { id, slot: slot as u8, item });
                }
            }
        }
        count - left
    }

    fn carries(&self, who: usize, item: u16) -> u32 {
        self.players[who].bag.iter().filter(|have| have.id == item).map(Item::count).sum()
    }

    fn npc_says(&self, who: usize, text: String) {
        let speak = Speak {
            statement_id: 0,
            speaker: NPC_NAME.into(),
            level: 0,
            class: Voice::FromNpc,
            pos: Some(NPC_AT),
            channel: None,
            text,
        };
        self.send_msg(who, &ServerMsg::Speak(speak));
    }

    fn shop_goods(&self, who: usize) {
        let pelts = self.carries(who, PELT).min(100) as u8;
        let sellable = if pelts > 0 { vec![(PELT, pelts)] } else { Vec::new() };
        self.send_msg(who, &ServerMsg::ShopGoods { money: self.carries(who, COINS).into(), sellable });
    }

    /// A greeting said aloud near the shopkeeper makes it listen.
    fn greet(&mut self, id: u32, text: &str) {
        let Some(who) = self.index(id) else { return };
        let at = self.players[who].pos;
        let near = at.z == NPC_AT.z && at.distance(NPC_AT) <= EARSHOT;
        if near && matches!(text.trim().to_lowercase().as_str(), "hi" | "hello") {
            self.players[who].greeted = true;
            self.npc_says(who, format!("Hello {}. Say {{trade}}!", self.players[who].name));
        }
    }

    /// What a player says to the shopkeeper once it listens.
    fn tell_npc(&mut self, id: u32, text: &str) {
        let Some(who) = self.index(id) else { return };
        if !self.players[who].greeted {
            return;
        }
        match text.trim().to_lowercase().as_str() {
            "trade" => {
                let offer = |item_id, name: &str, buy_price, sell_price| server::ShopOffer {
                    item_id,
                    subtype: 0,
                    name: name.into(),
                    weight: 100,
                    buy_price,
                    sell_price,
                };
                let offers = vec![offer(CHEESE, "cheese", CHEESE_COSTS, 0), offer(PELT, "rat pelt", 0, PELT_PAYS)];
                self.players[who].shop_open = true;
                if self.windows_that_shut > 0 {
                    self.windows_that_shut -= 1;
                    self.players[who].shuts_at = Some(tokio::time::Instant::now() + Duration::from_millis(500));
                }
                self.send_msg(who, &ServerMsg::ShopOpen(offers));
                self.shop_goods(who);
                self.npc_says(who, "Here is what I offer!".into());
            }
            "bye" => self.shop_close(id),
            _ => {}
        }
    }

    fn shop_close(&mut self, id: u32) {
        let Some(who) = self.index(id) else { return };
        if std::mem::take(&mut self.players[who].shop_open) {
            self.send_msg(who, &ServerMsg::ShopClose);
            self.events.push(SimEvent::ShopClosed(self.players[who].name.clone()));
        }
        self.players[who].greeted = false;
    }

    fn shop_sell(&mut self, id: u32, item: u16, amount: u8) {
        let Some(who) = self.index(id) else { return };
        if !self.players[who].shop_open || item != PELT {
            return self.refuse(who, "Sorry, not possible.");
        }
        // All that was offered, or nothing: as the real server has it.
        let sold = u32::from(amount);
        if sold == 0 || self.carries(who, PELT) < sold {
            return self.refuse(who, "Sorry, not possible.");
        }
        self.take_from_bag(who, PELT, sold);
        let mut owed = sold * PELT_PAYS;
        while owed > 0 {
            let pile = owed.min(100);
            self.put_in_bag(who, Item { id: COINS, subtype: Some(pile as u8) });
            owed -= pile;
        }
        self.shop_goods(who);
        self.npc_says(who, format!("You sold {sold} rat pelt(s) for {} gold.", sold * PELT_PAYS));
        let who = self.players[who].name.clone();
        self.events.push(SimEvent::Sold { who, item, count: sold });
    }

    fn shop_buy(&mut self, id: u32, item: u16, amount: u8) {
        let Some(who) = self.index(id) else { return };
        let cost = u32::from(amount) * CHEESE_COSTS;
        if !self.players[who].shop_open || item != CHEESE || amount == 0 || self.carries(who, COINS) < cost {
            return self.refuse(who, "Sorry, not possible.");
        }
        self.take_from_bag(who, COINS, cost);
        self.put_in_bag(who, Item { id: CHEESE, subtype: Some(amount) });
        self.shop_goods(who);
        self.npc_says(who, format!("You bought {amount} cheese(s) for {cost} gold."));
        let who = self.players[who].name.clone();
        self.events.push(SimEvent::Bought { who, item, count: u32::from(amount) });
    }

    fn eat(&mut self, who: usize, now: tokio::time::Instant) {
        let Some(slot) = self.players[who].bag.iter().position(|item| item.id == CHEESE) else {
            return self.refuse(who, "Sorry, not possible.");
        };
        if self.players[who].fed_until.is_some_and(|until| until > now + FULL) {
            return self.refuse(who, "You are full.");
        }
        let text = match self.players[who].bag[slot].count() {
            1 => "Using the last cheese...".to_string(),
            n => format!("Using one of {n} cheese..."),
        };
        self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Look, text });
        let bag = self.bag_open(who);
        let left = self.players[who].bag[slot].count() - 1;
        if left == 0 {
            self.players[who].bag.remove(slot);
            if let Some(id) = bag {
                self.send_msg(who, &ServerMsg::ContainerRemove { id, slot: slot as u8 });
            }
        } else {
            self.players[who].bag[slot].subtype = Some(left as u8);
            let item = self.players[who].bag[slot];
            if let Some(id) = bag {
                self.send_msg(who, &ServerMsg::ContainerUpdate { id, slot: slot as u8, item });
            }
        }
        let player = &mut self.players[who];
        player.fed_until = Some(player.fed_until.map_or(now, |until| until.max(now)) + FOOD_LASTS);
        self.events.push(SimEvent::Ate(self.players[who].name.clone()));
    }

    /// What time does to a player: food at work, a little health every second
    /// while it lasts, and a window that shuts by itself.
    fn digest(&mut self, who: usize, now: tokio::time::Instant) {
        let player = &mut self.players[who];
        if player.shuts_at.is_some_and(|at| at <= now) {
            player.shuts_at = None;
            let id = player.id;
            self.shop_close(id);
        }
        let player = &mut self.players[who];
        let fed = player.fed_until.is_some_and(|until| until > now);
        if !fed || player.health >= player.max_health || player.next_regen.is_some_and(|at| now < at) {
            return;
        }
        player.next_regen = Some(now + Duration::from_secs(1));
        player.health = (player.health + FOOD_HEALS).min(player.max_health);
        self.send_msg(who, &self.stats(who));
        self.show_health(who);
    }

    fn heal(&mut self, who: usize, points_healed: u32, words: &str) {
        let player = &mut self.players[who];
        let gained = points_healed.min(player.max_health - player.health);
        player.health += gained;
        self.send_msg(who, &self.stats(who));
        self.show_health(who);
        let text = format!("{words} {gained} hitpoints.");
        self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Status, text });
    }

    fn tick(&mut self, now: tokio::time::Instant, config: &SimConfig) {
        let ids: Vec<u32> = self.players.iter().map(|p| p.id).collect();
        for id in ids {
            let Some(who) = self.index(id) else { continue };
            if self.players[who].beast.is_some() {
                self.monster_turn(who, now, config);
                continue;
            }
            self.digest(who, now);
            if let Some(target) = self.players[who].target {
                self.player_turn(who, target, now, config);
            }
        }
    }

    fn monster_turn(&mut self, who: usize, now: tokio::time::Instant, config: &SimConfig) {
        // One that cannot hurt anybody does not try.
        if self.players[who].beast.is_some_and(|b| b.max_hit == 0) {
            return;
        }
        let (at, beast) = (self.players[who].pos, self.players[who].beast.expect("a monster"));
        let prey = self
            .players
            .iter()
            .filter(|p| p.beast.is_none() && !p.is_npc && p.pos.z == at.z && !is_safe(p.pos))
            .filter(|p| p.pos.distance(at) <= MONSTER_SIGHT)
            .min_by_key(|p| (p.pos.distance(at), p.id))
            .map(|p| (p.id, p.pos));
        let Some((prey_id, prey_at)) = prey else { return };
        if prey_at.distance(at) > 1 {
            if self.players[who].next_move.is_none_or(|t| now >= t) {
                self.players[who].next_move = Some(now + config.step_time * 2);
                let (dx, dy) = (i32::from(prey_at.x) - i32::from(at.x), i32::from(prey_at.y) - i32::from(at.y));
                // Straight at it, or along either side when something is in the way.
                let ways = [(dx.signum(), dy.signum()), (dx.signum(), 0), (0, dy.signum())];
                let free = ways
                    .into_iter()
                    .filter_map(|(x, y)| Direction::from_delta(x, y))
                    .find(|dir| at.step(*dir).is_some_and(|to| self.walkable(to) && !is_safe(to) && to != TELEPORT_AT));
                if let Some(dir) = free {
                    self.step(self.players[who].id, dir);
                }
            }
            return;
        }
        if self.players[who].next_blow.is_some_and(|t| now < t) {
            return;
        }
        self.players[who].next_blow = Some(now + config.fight_turn);
        let Some(victim) = self.index(prey_id) else { return };
        let monster_id = self.players[who].id;
        self.send_msg(victim, &ServerMsg::CreatureSquare { id: monster_id, mark: ot_game::Square::Attacking });
        let damage = self.roll(0, beast.max_hit).min(self.players[victim].health);
        if damage == 0 {
            return;
        }
        let by = self.players[who].name.to_lowercase();
        self.players[victim].health -= damage;
        let health = self.players[victim].health;
        self.events.push(SimEvent::Hurt { who: self.players[victim].name.clone(), by: by.clone(), damage });
        let text = format!("You lose {} due to an attack by a {by}.", points(damage));
        self.send_msg(victim, &ServerMsg::TextMessage { class: Notice::Status, text });
        self.send_msg(victim, &self.stats(victim));
        self.show_health(victim);
        if health == 0 {
            self.dies(victim);
        }
    }

    fn player_turn(&mut self, who: usize, target: u32, now: tokio::time::Instant, config: &SimConfig) {
        let Some(prey) = self.index(target) else {
            self.players[who].target = None;
            self.send_msg(who, &ServerMsg::CancelTarget);
            return;
        };
        let (at, prey_at) = (self.players[who].pos, self.players[prey].pos);
        if at.z != prey_at.z || at.distance(prey_at) > 1 || self.players[who].next_blow.is_some_and(|t| now < t) {
            return;
        }
        self.players[who].next_blow = Some(now + config.fight_turn);
        let damage = self.roll(config.player_hit.0, config.player_hit.1).min(self.players[prey].health);
        self.players[prey].health -= damage;
        let name = self.players[prey].name.clone();
        let text = format!("A {} loses {} due to your attack.", name.to_lowercase(), points(damage));
        self.send_msg(who, &ServerMsg::TextMessage { class: Notice::Status, text });
        self.show_health(prey);
        if self.players[prey].health > 0 {
            return;
        }
        let experience = self.players[prey].beast.map_or(0, |b| b.experience);
        let by = self.players[who].name.clone();
        self.remove_player(target);
        // The body: on top of whatever lies there, below nobody.
        self.corpses.push(Corpse { at: prey_at, loot: self.loot.clone() });
        let stack_pos = 1 + u8::from(prey_at == TELEPORT_AT) + self.creatures_at(prey_at).len() as u8;
        for viewer in 0..self.players.len() {
            if can_see(self.players[viewer].pos, prey_at) {
                let thing = Thing::Item(Item::new(CORPSE));
                self.send_msg(viewer, &ServerMsg::TileAdd { pos: prey_at, stack_pos, thing });
            }
            if self.players[viewer].target == Some(target) {
                self.players[viewer].target = None;
                self.send_msg(viewer, &ServerMsg::CancelTarget);
            }
        }
        if let Some(killer) = self.players.iter().position(|p| p.name == by) {
            let text = format!("You gained {experience} experience points for killing {name}.");
            self.send_msg(killer, &ServerMsg::TextMessage { class: Notice::Status, text });
        }
        self.events.push(SimEvent::Killed { monster: name, by });
    }
}

/// A running sim. Dropping it stops the server.
pub struct Sim {
    address: String,
    state: Arc<Mutex<State>>,
    accept: tokio::task::JoinHandle<()>,
    clock: tokio::task::JoinHandle<()>,
}

impl Drop for Sim {
    fn drop(&mut self) {
        self.accept.abort();
        self.clock.abort();
    }
}

impl Sim {
    pub async fn start(config: SimConfig) -> Sim {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind a local port");
        let address = listener.local_addr().expect("local address").to_string();
        let state = Arc::new(Mutex::new(State {
            purse: (config.mana, config.potions),
            armed: config.armed,
            loot: config.loot.clone(),
            coins: config.coins,
            windows_that_shut: config.windows_that_shut,
            bags: config.bags.clone(),
            ..State::default()
        }));
        {
            // The shopkeeper: a creature like any other, with an id from the NPCs' range.
            let mut state = state.lock().unwrap();
            let id = state.add_creature(0x8000_0000, None, NPC_NAME, NPC_AT, 0, None);
            if let Some(npc) = state.index(id).map(|i| &mut state.players[i]) {
                npc.is_npc = true;
            }
            if config.wildlife {
                for rat in RATS {
                    state.add_monster("Rat", rat, RAT_HEALTH, if config.tame { 0 } else { 3 });
                }
            }
        }
        let config = Arc::new(config);
        let (shared, settings) = (Arc::clone(&state), Arc::clone(&config));
        let accept = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                tasks.spawn(serve(stream, Arc::clone(&shared), Arc::clone(&settings)));
            }
        });
        // The world's own clock: fights go on whoever sends what.
        let shared = Arc::clone(&state);
        let clock = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(50));
            loop {
                let now = tick.tick().await;
                shared.lock().unwrap().tick(now, &config);
            }
        });
        Sim { address, state, accept, clock }
    }

    /// `127.0.0.1:port`.
    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn port(&self) -> u16 {
        self.address.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(0)
    }

    /// The public half of the key the sim decrypts logins with.
    pub fn rsa_modulus() -> &'static str {
        test_key::MODULUS_HEX
    }

    pub fn item_types() -> ItemTypes {
        let mut types = ItemTypes::from_types(item_types());
        ot_data::tfs::items::apply_xml(&mut types, ITEMS_XML).expect("the sim's own items.xml");
        types
    }

    pub fn events(&self) -> Vec<SimEvent> {
        self.state.lock().unwrap().events.clone()
    }

    pub fn online(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state.players.iter().filter(|p| !p.is_npc && p.beast.is_none()).map(|p| p.name.clone()).collect()
    }

    pub fn position_of(&self, name: &str) -> Option<Position> {
        self.state.lock().unwrap().players.iter().find(|p| p.name == name).map(|p| p.pos)
    }

    /// Waits until `condition` holds for the sim's events, or panics after `timeout`.
    pub async fn wait_for(&self, what: &str, timeout: Duration, condition: impl Fn(&[SimEvent]) -> bool) {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let events = self.events();
            if condition(&events) {
                return;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("timed out waiting for {what}; events so far: {events:#?}");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Adds a character with no connection behind it, moved by the test: a stand-in
    /// for a real player. Returns its creature id.
    pub fn add_puppet(&self, name: &str, pos: Position) -> u32 {
        self.state.lock().unwrap().add_player(name, pos, 0, None)
    }

    /// Adds a monster that goes for any player it notices outside the temple and
    /// bites for up to `max_hit`. Returns its creature id.
    pub fn add_monster(&self, name: &str, pos: Position, health: u32, max_hit: u32) -> u32 {
        self.state.lock().unwrap().add_monster(name, pos, health, max_hit)
    }

    pub fn give(&self, name: &str, item: Item) {
        let mut state = self.state.lock().unwrap();
        let who = state.players.iter().position(|p| p.name == name).expect("player online");
        state.put_in_bag(who, item);
    }

    /// The character keeps this box across logins.
    pub fn depot_of(&self, name: &str) -> Vec<Item> {
        self.state.lock().unwrap().depots.get(name).cloned().unwrap_or_default()
    }

    /// What the player carries in its backpack.
    pub fn bag_of(&self, name: &str) -> Vec<Item> {
        let state = self.state.lock().unwrap();
        state.players.iter().find(|p| p.name == name).map(|p| p.bag.clone()).unwrap_or_default()
    }

    pub fn health_of(&self, name: &str) -> Option<u32> {
        self.state.lock().unwrap().players.iter().find(|p| p.name == name).map(|p| p.health)
    }

    pub fn helmet_of(&self, name: &str) -> Option<Item> {
        self.state.lock().unwrap().players.iter().find(|p| p.name == name)?.helmet
    }

    pub fn set_level(&self, name: &str, level: u16) {
        let mut state = self.state.lock().unwrap();
        let who = state.players.iter().position(|p| p.name == name).expect("player online");
        state.players[who].level = level;
        state.send_msg(who, &state.stats(who));
    }

    /// Puts a character's health at this, as if something had happened to it.
    pub fn set_health(&self, name: &str, health: u32) {
        let mut state = self.state.lock().unwrap();
        if let Some(who) = state.players.iter().position(|p| p.name == name) {
            state.players[who].health = health;
            state.send_msg(who, &state.stats(who));
            state.show_health(who);
        }
    }

    /// Cuts a character's connection. The character stays in the game, as on the real
    /// server; here for as long as the test lasts.
    pub fn cut_line(&self, name: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(who) = state.players.iter().position(|p| p.name == name) {
            state.players[who].tx = None;
            state.players[who].line += 1;
        }
    }

    /// Turns away the next player who tries to log in, just once.
    pub fn refuse_next_login(&self) {
        self.state.lock().unwrap().refuse_next_login = true;
    }

    /// From now on the server refuses to let a character out, as in a fight.
    pub fn refuse_logouts(&self, name: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(player) = state.players.iter_mut().find(|p| p.name == name) {
            player.logout_refusals_left = u32::MAX;
        }
    }

    /// Kills a character, whether anybody is connected to it or not.
    pub fn kill(&self, name: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(who) = state.players.iter().position(|p| p.name == name) {
            state.dies(who);
        }
    }

    /// Puts a character somewhere else, as a gamemaster would.
    pub fn carry(&self, name: &str, to: Position) {
        let mut state = self.state.lock().unwrap();
        if let Some(id) = state.players.iter().find(|p| p.name == name).map(|p| p.id) {
            state.teleport(id, to);
        }
    }

    /// Shows a character these marks beside its inventory, such as the crossed swords.
    pub fn show_conditions(&self, name: &str, conditions: ot_game::Conditions) {
        let state = self.state.lock().unwrap();
        if let Some(who) = state.players.iter().position(|p| p.name == name) {
            state.send_msg(who, &ServerMsg::Conditions(conditions));
        }
    }

    /// The server tells everybody something, as before it restarts.
    pub fn announce(&self, text: &str) {
        let state = self.state.lock().unwrap();
        for who in 0..state.players.len() {
            state.send_msg(who, &ServerMsg::TextMessage { class: Notice::Status, text: text.into() });
        }
    }

    pub fn puppet_step(&self, id: u32, dir: Direction) {
        self.state.lock().unwrap().step(id, dir);
    }

    pub fn puppet_say(&self, id: u32, text: &str) {
        self.state.lock().unwrap().say(id, text);
    }

    /// The puppet asks this player into its party.
    pub fn puppet_invite(&self, id: u32, name: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(guest) = state.players.iter().find(|p| p.name == name).map(|p| p.id) {
            state.invite(id, guest);
        }
    }

    pub fn remove_puppet(&self, id: u32) {
        self.state.lock().unwrap().remove_player(id);
    }
}

async fn read_frame(stream: &mut TcpStream, frames: &mut FrameBuffer) -> Option<Vec<u8>> {
    let mut buf = [0u8; 4096];
    loop {
        if let Some(frame) = frames.next_frame() {
            return Some(frame);
        }
        match stream.read(&mut buf).await {
            Ok(n) if n > 0 => frames.extend(&buf[..n]),
            _ => return None,
        }
    }
}

async fn refuse(stream: &mut TcpStream, key: &XteaKey, reason: &str) {
    let mut w = Writer::new();
    ServerMsg::Disconnect(reason.into()).encode(&mut w);
    if let Ok(sealed) = frame::seal(w.as_slice(), key) {
        let _ = stream.write_all(&sealed).await;
    }
}

async fn serve(mut stream: TcpStream, state: Arc<Mutex<State>>, config: Arc<SimConfig>) {
    let _ = stream.set_nodelay(true);
    let challenge = Challenge { timestamp: 0x5E0F_F1CE, random: 0x42 };
    let Ok(hello) = frame::seal_plain(&login::challenge_body(challenge)) else { return };
    if stream.write_all(&hello).await.is_err() {
        return;
    }
    let mut frames = FrameBuffer::new();
    let Some(first) = read_frame(&mut stream, &mut frames).await else { return };
    let private = RsaPrivateKey::from_hex(test_key::MODULUS_HEX, test_key::PRIVATE_EXPONENT_HEX).expect("the test key");
    let Ok(request) = frame::open_plain(&first)
        .map_err(|_| ())
        .and_then(|body| login::parse_game_login(body, &private).map_err(|_| ()))
    else {
        return;
    };
    let key = request.key;
    let refusal = if request.version != login::PROTOCOL_VERSION {
        Some("Only clients with protocol 8.60 allowed!")
    } else if request.challenge != challenge {
        Some("Wrong challenge.")
    } else {
        None
    };
    let account = config
        .accounts
        .iter()
        .find(|a| a.account == request.account && a.password == request.password && a.character == request.character);
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let joined = {
        let mut state = state.lock().unwrap();
        let already = state.players.iter().position(|p| p.name == request.character);
        match (refusal, account) {
            (Some(reason), _) => Err(reason),
            (None, None) => Err("Account name or password is not correct."),
            (None, Some(_)) if std::mem::take(&mut state.refuse_next_login) => Err("Please try again later."),
            (None, Some(account)) if already.is_some() => match already.filter(|_| config.hands_over) {
                Some(who) => {
                    state.events.push(SimEvent::TakenOver(account.character.clone()));
                    let (id, line) = state.hand_over(who, tx);
                    Ok((id, line, account.character.clone()))
                }
                None => Err("You are already logged in."),
            },
            (None, Some(account)) => {
                state.events.push(SimEvent::Login(account.character.clone()));
                let spawn = if state.deaths(&account.character) > 0 { TEMPLE } else { account.spawn };
                Ok((
                    state.add_player(&account.character, spawn, config.logout_refusals, Some(tx)),
                    0,
                    account.character.clone(),
                ))
            }
        }
    };
    let (id, line, name) = match joined {
        Ok(joined) => joined,
        Err(reason) => {
            state
                .lock()
                .unwrap()
                .events
                .push(SimEvent::LoginRefused { character: request.character.clone(), reason: reason.into() });
            refuse(&mut stream, &key, reason).await;
            return;
        }
    };

    let mut ping = tokio::time::interval(config.ping_every);
    ping.tick().await;
    // The step asked for and not yet carried out, and when the last one is over.
    let mut queued_step: Option<Direction> = None;
    let mut walking_until = tokio::time::Instant::now();
    let clean = loop {
        tokio::select! {
            _ = tokio::time::sleep_until(walking_until), if queued_step.is_some() => {
                let dir = queued_step.take().expect("checked by the guard");
                state.lock().unwrap().step(id, dir);
                walking_until = tokio::time::Instant::now() + config.step_time * if dir.is_diagonal() { 3 } else { 1 };
            }
            payload = rx.recv() => {
                // No sender left: the character died and is gone from the world. The
                // death notice went out before; the client is left to hang up.
                let Some(payload) = payload else { break None };
                let Ok(sealed) = frame::seal(&payload, &key) else { break Some(false) };
                if stream.write_all(&sealed).await.is_err() {
                    break Some(false);
                }
            }
            _ = ping.tick() => {
                let mut w = Writer::new();
                ServerMsg::Ping.encode(&mut w);
                let Ok(sealed) = frame::seal(w.as_slice(), &key) else { break Some(false) };
                if stream.write_all(&sealed).await.is_err() {
                    break Some(false);
                }
            }
            incoming = read_frame(&mut stream, &mut frames) => {
                let Some(sealed) = incoming else { break Some(false) };
                let Ok(msg) = frame::open(&sealed, &key).map_err(|_| ()).and_then(|p| ClientMsg::decode(&p).map_err(|_| ())) else { break Some(false) };
                match msg {
                    ClientMsg::Walk(dir) => queued_step = Some(dir),
                    ClientMsg::Turn(dir) => state.lock().unwrap().turn(id, dir),
                    ClientMsg::Attack(target) => state.lock().unwrap().attack(id, target),
                    ClientMsg::FightModes { .. } => {}
                    ClientMsg::Say(Speech::Say(text)) => {
                        let mut state = state.lock().unwrap();
                        if !state.cast(id, &text, tokio::time::Instant::now()) {
                            state.say(id, &text);
                            state.greet(id, &text);
                        }
                    }
                    ClientMsg::Say(Speech::Private { to, text }) => state.lock().unwrap().whisper(id, &to, &text),
                    ClientMsg::Say(Speech::ToNpc(text)) => state.lock().unwrap().tell_npc(id, &text),
                    ClientMsg::ShopSell { item_id, amount, .. } => state.lock().unwrap().shop_sell(id, item_id, amount),
                    ClientMsg::ShopBuy { item_id, amount, .. } => state.lock().unwrap().shop_buy(id, item_id, amount),
                    ClientMsg::PartyJoin(leader) => state.lock().unwrap().join_party(id, leader),
                    ClientMsg::PartyInvite(guest) => state.lock().unwrap().invite(id, guest),
                    ClientMsg::PartyLeave => state.lock().unwrap().leave_party(id),
                    ClientMsg::ShopClose => state.lock().unwrap().shop_close(id),
                    ClientMsg::UseOnCreature { item_id, creature_id, .. } => {
                        state.lock().unwrap().use_on(id, item_id, creature_id)
                    }
                    ClientMsg::UseItem { at, item_id, index } => {
                        state.lock().unwrap().use_item(id, at, item_id, index, tokio::time::Instant::now())
                    }
                    ClientMsg::MoveThing { from, item_id, to, count } => {
                        state.lock().unwrap().move_thing(id, from, item_id, to, count)
                    }
                    ClientMsg::CloseContainer(cid) => state.lock().unwrap().close_container(id, cid),
                    ClientMsg::Ping => state.lock().unwrap().events.push(SimEvent::Pong(name.clone())),
                    ClientMsg::Logout => {
                        let mut state = state.lock().unwrap();
                        let Some(who) = state.index(id) else { break Some(false) };
                        if state.players[who].logout_refusals_left > 0 {
                            state.players[who].logout_refusals_left -= 1;
                            state.events.push(SimEvent::LogoutRefused(name.clone()));
                            state.send_msg(who, &ServerMsg::TextMessage { class: Notice::Small, text: LOGOUT_REFUSED.into() });
                        } else {
                            break Some(true);
                        }
                    }
                    other => state.lock().unwrap().events.push(SimEvent::Other { who: name.clone(), msg: format!("{other:?}") }),
                }
            }
        }
    };
    let Some(clean) = clean else { return };
    // The real server confirms a logout by closing the connection, with no message.
    state.lock().unwrap().line_ended(id, line, name, clean);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_helmet_needs_room_before_the_new_one_leaves_the_bag() {
        let mut state = State::default();
        let id = state.add_player("Bot 1", TEMPLE, 0, None);
        let who = state.index(id).unwrap();
        let player = &mut state.players[who];
        player.level = 9;
        player.open.push((0, Open::Bag));
        player.helmet = Some(Item::new(HELMET));
        player.bag = vec![Item::new(PELT); 20];
        player.bag[1] = Item::new(HELMET);
        let swap = |state: &mut State| {
            state.move_thing(id, Place::Held { container: 0, index: 1 }, HELMET, Place::Worn(Slot::Head), 1);
        };
        swap(&mut state);
        assert_eq!(state.players[who].bag[1].id, HELMET);
        state.players[who].bag.pop();
        swap(&mut state);
        assert_eq!(state.players[who].bag[0].id, HELMET);
        assert_eq!(state.players[who].bag[1].id, PELT);
    }

    #[test]
    fn an_old_connection_cannot_take_out_the_character_that_a_new_one_has() {
        let mut state = State::default();
        let (old, _old) = mpsc::unbounded_channel();
        let id = state.add_player("Bot 1", Position::new(1000, 1000, FLOOR), 0, Some(old));
        let (new, _new) = mpsc::unbounded_channel();
        let who = state.index(id).unwrap();
        assert_eq!(state.hand_over(who, new), (id, 1));
        // Whichever way the old one ends.
        state.line_ended(id, 0, "Bot 1".into(), true);
        state.line_ended(id, 0, "Bot 1".into(), false);
        assert!(state.index(id).is_some() && state.events.is_empty());
        state.line_ended(id, 1, "Bot 1".into(), true);
        assert!(state.index(id).is_none());
        assert_eq!(state.events, [SimEvent::Logout("Bot 1".into())]);
    }
}
