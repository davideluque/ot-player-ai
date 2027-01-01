//! Senses: what the bot knows about the world, built only from what the server sent,
//! which is what a player's client would show.

use ot_data::items::{flag, ItemGroup, StackClass};
use ot_data::{ItemKind, ItemTypes};
use ot_game::report::{Conditions, Notice, PlayerSkills, PlayerStats, Report, ShopOffer, Square, TileChange, Voice};
use ot_game::{CreatureBlock, CreatureKind, Direction, Item, Outfit, PartyMark, Position, Rules, Skull, Slot, Thing};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::{Index, IndexMut};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Creature {
    pub id: u32,
    pub name: String,
    pub kind: CreatureKind,
    pub pos: Position,
    /// False once it left the bot's view; the record stays because the server may
    /// mention the creature again by id alone.
    pub visible: bool,
    pub health_percent: u8,
    pub facing: Option<Direction>,
    pub outfit: Outfit,
    pub speed: u16,
    pub skull: Skull,
    pub party_shield: PartyMark,
    pub blocks_path: bool,
    /// When the bot last saw it take a step.
    pub last_moved: f64,
}

/// A gray shield belongs to somebody else's party.
pub(crate) fn our_party(mark: PartyMark) -> bool {
    !matches!(mark, PartyMark::None | PartyMark::Other(_))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(Item),
    Creature(u32),
}

/// What the character wears and holds: one thing or nothing in every slot of
/// its body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inventory {
    worn: [Option<Item>; Slot::ALL.len()],
}

impl Inventory {
    /// Every slot with what is in it, from the head down.
    pub fn slots(&self) -> impl Iterator<Item = (Slot, Option<Item>)> + '_ {
        Slot::ALL.into_iter().map(|slot| (slot, self[slot]))
    }

    /// Everything worn or held, from the head down.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.worn.iter().flatten()
    }
}

impl Index<Slot> for Inventory {
    type Output = Option<Item>;

    fn index(&self, slot: Slot) -> &Option<Item> {
        // The slots are kept in the order `Slot` names them.
        &self.worn[slot as usize]
    }
}

impl IndexMut<Slot> for Inventory {
    fn index_mut(&mut self, slot: Slot) -> &mut Option<Item> {
        &mut self.worn[slot as usize]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Container {
    pub item: Option<Item>,
    pub name: String,
    pub capacity: u8,
    pub has_parent: bool,
    pub items: Vec<Item>,
}

/// An NPC's shop window: what it deals in, the money the bot has at hand, and
/// what of the bot's things it would buy (item, how many).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shop {
    pub offers: Vec<ShopOffer>,
    pub money: u32,
    pub sellable: Vec<(u16, u8)>,
    /// How often the server has said what the bot has: it does after every deal.
    pub updates: u32,
}

/// Something the bot noticed. Systems react to these instead of to packets.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    EnteredGame,
    SelfMoved {
        from: Position,
        to: Position,
    },
    WalkRefused,
    CreatureAppeared {
        id: u32,
    },
    CreatureGone {
        id: u32,
    },
    CreatureMoved {
        id: u32,
        from: Position,
        to: Position,
    },
    CreatureHealth {
        id: u32,
        old: u8,
        new: u8,
    },
    Heard {
        speaker: String,
        class: Voice,
        text: String,
        pos: Option<Position>,
        channel: Option<u16>,
    },
    Message {
        class: Notice,
        text: String,
    },
    HealthChanged {
        old: u32,
        new: u32,
    },
    ManaSpent {
        amount: u32,
    },
    LevelChanged {
        old: u16,
        new: u16,
    },
    Died,
    /// The outfit window: what the character wears, and the styles it may
    /// wear, each with its name and the addons it has.
    OutfitsOffered {
        current: Outfit,
        outfits: Vec<(u16, String, u8)>,
    },
    /// The server marked this creature as attacking the bot (it does so on every
    /// blow, whether it lands or not).
    AttackedBy {
        id: u32,
    },
    /// The server dropped the bot's attack target: it died, got away, or may not be attacked.
    TargetLost,
    Kicked {
        reason: String,
    },
}

#[derive(Clone, Debug)]
pub struct Watched {
    pub name: String,
    pub online: bool,
    /// Only a login we witnessed, never the initial list.
    pub(crate) login_at: Option<f64>,
    pub(crate) reported_at: f64,
}

pub struct World {
    items: Rc<ItemTypes>,
    /// The rules the game goes by in this world.
    pub rules: &'static Rules,
    pub player_id: u32,
    pub(crate) logged_in_at: f64,
    watched: BTreeMap<u32, Watched>,
    /// By name in small letters, and when it looked at them.
    levels: HashMap<String, (u16, f64)>,
    pub(crate) trading: bool,
    /// Where the server places the bot. `None` until the first map description.
    pub pos: Option<Position>,
    pub stats: PlayerStats,
    pub skills: PlayerSkills,
    /// What has hold of the bot right now: poison, a fight just fought, a
    /// protection zone.
    pub conditions: Conditions,
    pub tiles: HashMap<Position, Vec<Entry>>,
    pub creatures: HashMap<u32, Creature>,
    pub inventory: Inventory,
    pub containers: BTreeMap<u8, Container>,
    /// The shop window, while an NPC has one open for the bot.
    pub shop: Option<Shop>,
    pub dead: bool,
    /// Times a packet referred to something the bot did not have; a health signal for the senses.
    pub desyncs: u64,
    frame_visible: HashSet<u32>,
    frame_pos: Option<Position>,
    /// Also report health lost between drawings of the same creature.
    pub(crate) watch_losses: bool,
    pub(crate) watch_deaths: bool,
    /// Part of a frame was lost: what it knows of skulls may be out of date.
    pub(crate) unread: bool,
    frame_deaths: Vec<(usize, Vec<Creature>)>,
    /// Invitations and party shields can be gone again by the end of the frame.
    pub(crate) frame_party: Vec<(String, PartyMark)>,
    /// The introduction was lost. Keep the warning until another report settles it.
    pub(crate) unknown_party: HashSet<u32>,
}

fn moves_you(t: &ot_data::ItemType) -> bool {
    t.group == ItemGroup::Teleport || t.kind == ItemKind::Teleport || t.floor_change
}

impl World {
    pub fn new(items: Rc<ItemTypes>, rules: &'static Rules) -> Self {
        Self {
            items,
            rules,
            player_id: 0,
            logged_in_at: 0.0,
            watched: BTreeMap::new(),
            levels: HashMap::new(),
            trading: false,
            pos: None,
            stats: PlayerStats::default(),
            skills: PlayerSkills::default(),
            conditions: Conditions::NONE,
            tiles: HashMap::new(),
            creatures: HashMap::new(),
            inventory: Inventory::default(),
            containers: BTreeMap::new(),
            shop: None,
            dead: false,
            desyncs: 0,
            frame_visible: HashSet::new(),
            frame_pos: None,
            watch_losses: false,
            watch_deaths: false,
            unread: false,
            frame_deaths: Vec::new(),
            frame_party: Vec::new(),
            unknown_party: HashSet::new(),
        }
    }

    /// The level of a player it has looked at.
    pub fn level(&self, name: &str) -> Option<u16> {
        self.levels.get(&name.to_lowercase()).map(|(level, _)| *level)
    }

    pub fn level_read_at(&self, name: &str) -> Option<f64> {
        self.levels.get(&name.to_lowercase()).map(|(_, at)| *at)
    }

    /// By permanent player number, independent of creatures in view.
    pub fn watchlist(&self) -> &BTreeMap<u32, Watched> {
        &self.watched
    }

    pub fn watching(&self, name: &str) -> Option<&Watched> {
        let key = name.to_lowercase();
        self.watched.values().find(|entry| entry.name.to_lowercase() == key)
    }

    pub fn online(&self, name: &str) -> bool {
        self.watching(name).is_some_and(|entry| entry.online)
    }

    /// The server sends no confirmation of a removal.
    pub(crate) fn stop_watching(&mut self, guid: u32) -> Option<String> {
        self.watched.remove(&guid).map(|entry| entry.name)
    }

    pub fn items(&self) -> &ItemTypes {
        &self.items
    }

    pub fn me(&self) -> Option<&Creature> {
        self.creatures.get(&self.player_id)
    }

    pub fn visible_creatures(&self) -> impl Iterator<Item = &Creature> {
        self.creatures.values().filter(|c| c.visible)
    }

    /// Zero health and removal can arrive in one frame. Removal alone proves nothing.
    pub(crate) fn dead_creature(&self, id: u32) -> Option<&Creature> {
        self.creatures.get(&id).filter(|c| c.health_percent == 0)
    }

    /// The creature standing on `pos`, if the bot sees one.
    #[cfg(test)]
    pub(crate) fn set_items_for_tests(&mut self, items: Rc<ItemTypes>) {
        self.items = items;
    }

    pub fn item_types(&self) -> &ItemTypes {
        &self.items
    }

    pub fn creature_at(&self, pos: Position) -> Option<&Creature> {
        self.tiles.get(&pos)?.iter().find_map(|e| match e {
            Entry::Creature(id) => self.creatures.get(id),
            Entry::Item(_) => None,
        })
    }

    /// Whether the bot may walk over `pos` on its way somewhere: free ground with
    /// nothing on it that would do something to it. Like the server's own path finder,
    /// this leaves out tiles marked "avoid when pathing": teleports, stairs, holes and
    /// fields. A bot that walks over those by accident ends up somewhere else.
    pub fn walkable(&self, pos: Position) -> bool {
        self.passable(pos, false, false, false)
    }

    /// Whether the bot can step onto `pos` at all, for a plan that means to
    /// (taking a teleport or stairs).
    pub fn enterable(&self, pos: Position) -> bool {
        self.passable(pos, true, false, false)
    }

    /// The same as `walkable`, but through fire, poison and the like, which hurt and stop
    /// nobody: for one that has no other way out.
    pub fn crossable(&self, pos: Position) -> bool {
        self.passable(pos, false, true, false)
    }

    /// Whether `pos` would be `walkable` if nobody stood there.
    pub fn walkable_when_left(&self, pos: Position) -> bool {
        self.passable(pos, false, false, true)
    }

    /// Stairs, holes and teleports visible on this tile.
    pub(crate) fn changes_place(&self, pos: Position) -> bool {
        self.tiles.get(&pos).is_some_and(|stack| {
            stack.iter().any(|entry| match entry {
                Entry::Item(item) => self.items.get(item.id).is_some_and(moves_you),
                Entry::Creature(_) => false,
            })
        })
    }

    fn passable(&self, pos: Position, on_purpose: bool, through_fire: bool, when_left: bool) -> bool {
        let Some(entries) = self.tiles.get(&pos) else { return false };
        let (mut has_ground, mut no_walk_stack, mut someone) = (false, false, false);
        for entry in entries {
            match entry {
                Entry::Item(item) => match self.items.get(item.id) {
                    Some(t) => {
                        has_ground |= t.is_ground();
                        no_walk_stack |= t.no_walk_stack;
                        let burns = t.group == ItemGroup::MagicField || t.kind == ItemKind::MagicField;
                        if t.has(flag::BLOCK_SOLID) || (burns && !through_fire) {
                            return false;
                        }
                        // Tiles that take whoever steps on them somewhere else are
                        // only entered deliberately.
                        if !on_purpose && ((t.has(flag::BLOCK_PATHFIND) && !burns) || moves_you(t)) {
                            return false;
                        }
                    }
                    // An item the server's files do not describe: do not trust the tile.
                    None => return false,
                },
                Entry::Creature(id) => {
                    if *id != self.player_id && !when_left {
                        someone = true;
                        // A creature the bot sees standing there but knows nothing
                        // more about is taken to be in the way.
                        if self.creatures.get(id).is_none_or(|c| c.blocks_path) {
                            return false;
                        }
                    }
                }
            }
        }
        // Even a player the server lets others walk through blocks on some grounds.
        if someone && no_walk_stack {
            return false;
        }
        has_ground
    }

    /// Call before applying the messages of one frame.
    pub fn begin_frame(&mut self) {
        self.frame_visible = self.creatures.values().filter(|c| c.visible).map(|c| c.id).collect();
        self.frame_pos = self.pos;
        self.frame_deaths.clear();
        self.frame_party.clear();
    }

    // A skull, a name or who is in sight can change again before end_frame.
    fn player_fell(&mut self, event: usize) {
        if self.watch_deaths {
            let seen = self.visible_creatures().cloned().collect();
            self.frame_deaths.push((event, seen));
        }
    }

    pub(crate) fn at_death(&self, event: usize) -> &[Creature] {
        self.frame_deaths.iter().find(|(i, _)| *i == event).map_or(&[], |(_, seen)| seen)
    }

    fn health_changed(&mut self, id: u32, old: u8, new: u8, events: &mut Vec<Event>) {
        events.push(Event::CreatureHealth { id, old, new });
        if new == 0 && id != self.player_id && self.creatures[&id].kind == CreatureKind::Player {
            self.player_fell(events.len() - 1);
        }
    }

    /// Call after the last message of a frame: reports who came into and went out of view.
    pub fn end_frame(&mut self, events: &mut Vec<Event>) {
        let now_visible: HashSet<u32> = self.creatures.values().filter(|c| c.visible).map(|c| c.id).collect();
        let mut appeared: Vec<u32> = now_visible.difference(&self.frame_visible).copied().collect();
        let mut gone: Vec<u32> = self.frame_visible.difference(&now_visible).copied().collect();
        appeared.sort_unstable();
        gone.sort_unstable();
        events.extend(appeared.into_iter().filter(|id| *id != self.player_id).map(|id| Event::CreatureAppeared { id }));
        events.extend(gone.into_iter().filter(|id| *id != self.player_id).map(|id| Event::CreatureGone { id }));
        if let (Some(from), Some(to)) = (self.frame_pos, self.pos) {
            if from != to {
                events.push(Event::SelfMoved { from, to });
            }
        }
    }

    pub fn apply(&mut self, msg: Report, now: f64, events: &mut Vec<Event>) {
        match msg {
            Report::SelfAppear { player_id, .. } => {
                self.player_id = player_id;
                self.logged_in_at = now;
                self.watched.clear();
                self.levels.clear();
                self.trading = false;
                self.dead = false;
                events.push(Event::EnteredGame);
            }
            Report::VipState { guid, name, online } if self.rules.watchlist => {
                self.watched.insert(guid, Watched { name, online, login_at: None, reported_at: now });
            }
            Report::VipLogin(guid) | Report::VipLogout(guid) => {
                if let Some(entry) = self.watched.get_mut(&guid) {
                    let online = matches!(msg, Report::VipLogin(_));
                    // Told again of somebody already online, they may have died and come back.
                    entry.login_at = (online && !entry.online).then_some(now);
                    entry.online = online;
                }
            }
            Report::TradeOffer { .. } => self.trading = true,
            Report::TradeClose => self.trading = false,
            Report::MapDescription { center, tiles } => {
                self.tiles.clear();
                self.creatures.values_mut().for_each(|c| c.visible = false);
                self.pos = Some(center);
                for tile in tiles {
                    self.set_tile(tile.pos, tile.things, events);
                }
            }
            Report::MapStrip { center, tiles } | Report::FloorChange { center, tiles } => {
                self.pos = Some(center);
                let sight = self.rules.sight;
                let out_of_view: Vec<Position> =
                    self.tiles.keys().filter(|p| !sight.can_see(center, **p)).copied().collect();
                for pos in out_of_view {
                    self.drop_tile(pos, &[]);
                }
                for tile in tiles {
                    self.set_tile(tile.pos, tile.things, events);
                }
            }
            Report::TileReplace { pos, things } => match things {
                Some(things) => self.set_tile(pos, things, events),
                None => self.drop_tile(pos, &[]),
            },
            Report::TileAdd { pos, stack_pos, thing } => {
                let entry = self.learn(pos, thing, events);
                self.insert_bounded(pos, usize::from(stack_pos), entry);
            }
            Report::TileChange { pos, stack_pos, change } => match change {
                TileChange::Turn { creature_id, facing } => {
                    if let Some(c) = self.creatures.get_mut(&creature_id) {
                        c.facing = facing;
                    }
                }
                TileChange::Thing(thing) => {
                    let entry = self.learn(pos, thing, events);
                    let tile = self.tiles.entry(pos).or_default();
                    match tile.get_mut(usize::from(stack_pos)) {
                        Some(slot) => {
                            let old = std::mem::replace(slot, entry);
                            if let (Entry::Creature(old_id), true) = (old, old != entry) {
                                self.hide(old_id, pos);
                            }
                        }
                        None => {
                            self.desyncs += 1;
                            tile.push(entry);
                        }
                    }
                }
            },
            Report::TileRemove { pos, stack_pos } => {
                let removed = self.tiles.get_mut(&pos).and_then(|tile| {
                    (usize::from(stack_pos) < tile.len()).then(|| tile.remove(usize::from(stack_pos)))
                });
                match removed {
                    Some(Entry::Creature(id)) => self.hide(id, pos),
                    Some(Entry::Item(_)) => {}
                    None => self.desyncs += 1,
                }
            }
            Report::CreatureMove { from, stack_pos, to } => self.move_creature(from, stack_pos, to, now, events),
            Report::CreatureHealth { id, percent } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    if c.health_percent != percent {
                        let old = std::mem::replace(&mut c.health_percent, percent);
                        self.health_changed(id, old, percent, events);
                    }
                }
            }
            Report::OutfitWindow { current, outfits, .. } => {
                events.push(Event::OutfitsOffered { current, outfits });
            }
            Report::CreatureOutfit { id, outfit } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.outfit = outfit;
                }
            }
            Report::CreatureSpeed { id, speed } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.speed = speed;
                }
            }
            Report::CreatureSkull { id, skull } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.skull = skull;
                }
            }
            Report::CreatureShield { id, shield } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.party_shield = shield;
                }
                self.note_shield(id, shield);
            }
            Report::CreaturePassable { id, blocks_path } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.blocks_path = blocks_path;
                }
            }
            Report::Stats(stats) => {
                let old = std::mem::replace(&mut self.stats, stats);
                if stats.mana < old.mana {
                    events.push(Event::ManaSpent { amount: old.mana - stats.mana });
                }
                if old.max_health != 0 {
                    if old.health != stats.health {
                        events.push(Event::HealthChanged { old: old.health, new: stats.health });
                    }
                    if old.level != stats.level {
                        events.push(Event::LevelChanged { old: old.level, new: stats.level });
                    }
                }
            }
            Report::Skills(skills) => self.skills = skills,
            Report::Conditions(conditions) => self.conditions = conditions,
            Report::Speak(s) => events.push(Event::Heard {
                speaker: s.speaker,
                class: s.class,
                text: s.text,
                pos: s.pos,
                channel: s.channel,
            }),
            Report::TextMessage { class, text } => {
                if class == ot_game::Notice::Look {
                    if let Some((name, level)) = self.rules.looks.and_then(|looks| looks.read(&text)) {
                        self.levels.insert(name.to_lowercase(), (level, now));
                    }
                }
                events.push(Event::Message { class, text });
            }
            Report::CancelWalk { facing } => {
                let id = self.player_id;
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.facing = facing;
                }
                events.push(Event::WalkRefused);
            }
            Report::Death => {
                self.dead = true;
                self.player_fell(events.len());
                events.push(Event::Died);
            }
            // A square is drawn around whoever attacks the player.
            Report::CreatureSquare { id, mark: Square::Attacking } => events.push(Event::AttackedBy { id }),
            Report::CancelTarget => events.push(Event::TargetLost),
            Report::Disconnect(reason) => events.push(Event::Kicked { reason }),
            Report::InventorySet { slot, item } => self.inventory[slot] = Some(item),
            Report::InventoryClear(slot) => self.inventory[slot] = None,
            Report::ContainerOpen { id, item, name, capacity, has_parent, items } => {
                self.containers.insert(id, Container { item: Some(item), name, capacity, has_parent, items });
            }
            Report::ContainerClose(id) => {
                self.containers.remove(&id);
            }
            Report::ContainerAdd { id, item } => {
                if let Some(c) = self.containers.get_mut(&id) {
                    c.items.insert(0, item);
                }
            }
            Report::ContainerUpdate { id, slot, item } => {
                if let Some(s) = self.containers.get_mut(&id).and_then(|c| c.items.get_mut(usize::from(slot))) {
                    *s = item;
                }
            }
            Report::ContainerRemove { id, slot } => {
                if let Some(c) = self.containers.get_mut(&id) {
                    if usize::from(slot) < c.items.len() {
                        c.items.remove(usize::from(slot));
                    }
                }
            }
            Report::ShopOpen(offers) => self.shop = Some(Shop { offers, ..Shop::default() }),
            Report::ShopGoods { money, sellable } => {
                if let Some(shop) = &mut self.shop {
                    // Nobody spends more than this in a shop.
                    let money = u32::try_from(money).unwrap_or(u32::MAX);
                    (shop.money, shop.sellable, shop.updates) = (money, sellable, shop.updates + 1);
                }
            }
            Report::ShopClose => self.shop = None,
            // Nothing the bot uses yet; they were parsed so the frame stays aligned.
            _ => {}
        }
    }

    /// Puts `entry` into the stack at `index`. A tile shows only so many things; the
    /// server and the client both drop the rest. A full tile drops its last thing, as
    /// the server's view of it does; a creature dropped that way is no longer seen.
    fn insert_bounded(&mut self, pos: Position, index: usize, entry: Entry) {
        let most = self.rules.sight.tile_things;
        let tile = self.tiles.entry(pos).or_default();
        tile.insert(index.min(tile.len()), entry);
        let dropped: Vec<Entry> = if tile.len() > most { tile.drain(most..).collect() } else { Vec::new() };
        for entry in dropped {
            if let Entry::Creature(id) = entry {
                self.hide(id, pos);
            }
        }
    }

    /// Whether nothing the bot sees stands in the way of a shot from `from` to
    /// `to`: no tile on the straight line between them holds a wall, a tree or
    /// the like. A tile the bot does not see counts as in the way.
    pub fn clear_shot(&self, from: Position, to: Position) -> bool {
        let (dx, dy) = (i32::from(to.x) - i32::from(from.x), i32::from(to.y) - i32::from(from.y));
        let steps = dx.abs().max(dy.abs());
        (1..steps).all(|step| {
            let along = |start: u16, delta: i32| {
                (f64::from(start) + f64::from(delta) * f64::from(step) / f64::from(steps)).round() as u16
            };
            let pos = Position::new(along(from.x, dx), along(from.y, dy), from.z);
            self.tiles.get(&pos).is_some_and(|stack| {
                !stack.iter().any(|entry| match entry {
                    Entry::Item(item) => self.items.get(item.id).is_some_and(|t| t.flags & flag::BLOCK_PROJECTILE != 0),
                    Entry::Creature(_) => false,
                })
            })
        })
    }

    /// Whether `pos` is on the bot's screen right now.
    pub fn sees(&self, pos: Position) -> bool {
        self.tiles.contains_key(&pos)
    }

    /// The speed of the ground at `pos` (lower is faster), if the bot sees that tile.
    pub fn ground_speed(&self, pos: Position) -> Option<u16> {
        self.tiles.get(&pos)?.iter().find_map(|e| match e {
            Entry::Item(item) => self.items.get(item.id).filter(|t| t.is_ground()).map(|t| t.speed),
            Entry::Creature(_) => None,
        })
    }

    /// Whether `pos` is a place to stop at: walkable, and nobody stands there. A bot
    /// may pass a player the server lets it walk through, but it does not stop on them.
    pub fn standable(&self, pos: Position) -> bool {
        self.walkable(pos)
            && self
                .tiles
                .get(&pos)
                .is_some_and(|stack| !stack.iter().any(|e| matches!(e, Entry::Creature(id) if *id != self.player_id)))
    }

    fn set_tile(&mut self, pos: Position, things: Vec<Thing>, events: &mut Vec<Event>) {
        self.drop_tile(pos, &things);
        let entries: Vec<Entry> = things.into_iter().map(|thing| self.learn(pos, thing, events)).collect();
        self.tiles.insert(pos, entries);
    }

    fn drop_tile(&mut self, pos: Position, redraw: &[Thing]) {
        if let Some(entries) = self.tiles.remove(&pos) {
            for entry in entries {
                if let Entry::Creature(id) = entry {
                    // Even a creature first seen in this frame can already have lost health.
                    if self.watch_losses && redraw.iter().any(|t| matches!(t, Thing::Creature(c) if c.id == id)) {
                        continue;
                    }
                    self.hide(id, pos);
                }
            }
        }
    }

    /// The creature left `pos`; if that is still where the bot believes it is, it is out of view.
    fn hide(&mut self, id: u32, pos: Position) {
        if let Some(c) = self.creatures.get_mut(&id) {
            if c.pos == pos {
                c.visible = false;
            }
        }
    }

    /// Records a thing seen on `pos` and returns its stack entry.
    fn learn(&mut self, pos: Position, thing: Thing, events: &mut Vec<Event>) -> Entry {
        match thing {
            Thing::Item(item) => Entry::Item(item),
            Thing::Creature(block) => {
                let id = block.id;
                self.learn_creature(pos, block, events);
                Entry::Creature(id)
            }
        }
    }

    fn learn_creature(&mut self, pos: Position, block: CreatureBlock, events: &mut Vec<Event>) {
        if let Some(intro) = &block.intro {
            // The server reuses a slot in its list of creatures this client knows. If the
            // creature is still in view it is still there; only its record of being
            // "known" is gone, which matters to the server, not to the bot.
            if intro.forget_id != 0
                && intro.forget_id != block.id
                && self.creatures.get(&intro.forget_id).is_some_and(|c| !c.visible)
            {
                self.creatures.remove(&intro.forget_id);
            }
        } else if !self.creatures.contains_key(&block.id) {
            // The server thinks the bot knows this creature; it does not.
            self.desyncs += 1;
        }
        let known = self.creatures.get(&block.id);
        let creature = Creature {
            id: block.id,
            name: block.intro.map(|i| i.name).or_else(|| known.map(|c| c.name.clone())).unwrap_or_default(),
            kind: block.kind,
            pos,
            visible: true,
            health_percent: block.health_percent,
            facing: block.facing,
            outfit: block.outfit,
            speed: block.speed,
            skull: block.skull,
            party_shield: block.party_shield,
            blocks_path: block.blocks_path,
            last_moved: known.map_or(f64::NEG_INFINITY, |c| c.last_moved),
        };
        // A full map description hides everyone before redrawing the screen.
        let hurt = known
            .filter(|c| {
                self.watch_losses
                    && c.health_percent > block.health_percent
                    && (c.visible || self.frame_visible.contains(&c.id))
                    && c.name == creature.name
                    && c.kind == creature.kind
            })
            .map(|c| c.health_percent);
        self.creatures.insert(block.id, creature);
        if let Some(old) = hurt {
            self.health_changed(block.id, old, block.health_percent, events);
        }
        self.note_shield(block.id, block.party_shield);
    }

    fn note_shield(&mut self, id: u32, mark: PartyMark) {
        self.unknown_party.remove(&id);
        if id == self.player_id || !our_party(mark) {
            return;
        }
        let name = match self.creatures.get(&id) {
            Some(c) if c.kind != CreatureKind::Player => return,
            Some(c) => c.name.to_lowercase(),
            None => String::new(),
        };
        if name.is_empty() {
            self.unknown_party.insert(id);
        }
        self.frame_party.push((name, mark));
    }

    fn move_creature(&mut self, from: Position, stack_pos: u8, to: Position, now: f64, events: &mut Vec<Event>) {
        let index = usize::from(stack_pos);
        let Some(tile) = self.tiles.get_mut(&from) else {
            self.desyncs += 1;
            return;
        };
        // The stack position should name a creature. If the bot's stack drifted, the
        // nearest creature on that tile is the best guess.
        let found = match tile.get(index) {
            Some(Entry::Creature(_)) => Some(index),
            _ => {
                self.desyncs += 1;
                (0..tile.len()).filter(|i| matches!(tile[*i], Entry::Creature(_))).min_by_key(|i| i.abs_diff(index))
            }
        };
        let Some(found) = found else { return };
        let Entry::Creature(id) = tile.remove(found) else { return };
        let items = Rc::clone(&self.items);
        match self.tiles.get(&to) {
            Some(dest) => {
                // After the creatures already there, before the items lying on the floor.
                let at = dest
                    .iter()
                    .position(|e| matches!(e, Entry::Item(item) if items.get(item.id).is_none_or(|t| t.stack_class() == StackClass::Down)))
                    .unwrap_or(dest.len());
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.pos = to;
                    c.visible = true;
                    c.last_moved = now;
                    if from.z == to.z {
                        // The server turns east or west on a diagonal step.
                        let (dx, dy) = (i32::from(to.x) - i32::from(from.x), i32::from(to.y) - i32::from(from.y));
                        c.facing = Direction::from_delta(dx.signum(), 0)
                            .or(Direction::from_delta(0, dy.signum()))
                            .or(c.facing);
                    }
                    if id != self.player_id {
                        events.push(Event::CreatureMoved { id, from, to });
                    }
                }
                self.insert_bounded(to, at, Entry::Creature(id));
            }
            None => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.visible = false;
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ot_data::items::floor;
    use ot_data::ItemType;
    use ot_game::report::TileData;
    use ot_game::{CreatureBlock, CreatureIntro, Item, Outfit};

    /// The tests give their creatures ids the way the server the bots grew up
    /// on does, so an id is enough to say what a creature is: monsters from
    /// 0x40000000, NPCs from 0x80000000, players below.
    fn kind_by_id(id: u32) -> CreatureKind {
        match id {
            0x8000_0000.. => CreatureKind::Npc,
            0x4000_0000.. => CreatureKind::Monster,
            _ => CreatureKind::Player,
        }
    }

    pub(crate) const ME: u32 = 0x1000_0001;
    pub(crate) const GROUND: u16 = 100;
    pub(crate) const HOLE: u16 = 293;
    const NO_STACK_GROUND: u16 = 419;
    pub(crate) const XML_TELEPORT: u16 = 516;
    pub(crate) const FIRE: u16 = 2120;
    const COIN: u16 = 3031;
    pub(crate) const POTION: u16 = 266;
    pub(crate) const MANA_POTION: u16 = 791;
    pub(crate) const WALL: u16 = 1000;
    /// Two things one can pick up: one worth having, one not.
    pub(crate) const NUGGET: u16 = 3040;
    pub(crate) const OLD_SHOE: u16 = 3041;
    pub(crate) const DEAD_RAT: u16 = 7301;
    pub(crate) const DEAD_HUMAN: u16 = 7302;
    pub(crate) const ROD: u16 = 3066;
    pub(crate) const CLUB: u16 = 3270;
    pub(crate) const BOW: u16 = 3350;
    pub(crate) const ARROW: u16 = 3447;

    pub(crate) fn item_types() -> Rc<ItemTypes> {
        let ground = |id| ItemType { id, group: ItemGroup::Ground, speed: 150, ..ItemType::default() };
        let mut types = ItemTypes::from_types([
            ground(GROUND),
            ItemType { floor_change: true, floor: floor::DOWN, ..ground(HOLE) },
            ItemType { no_walk_stack: true, ..ground(NO_STACK_GROUND) },
            // A teleport by what it is, though its group says ground.
            ItemType { kind: ItemKind::Teleport, ..ground(XML_TELEPORT) },
            ItemType { id: WALL, flags: flag::BLOCK_SOLID | flag::BLOCK_PROJECTILE, ..ItemType::default() },
            ItemType { id: FIRE, kind: ItemKind::MagicField, flags: flag::BLOCK_PATHFIND, ..ItemType::default() },
            ItemType { id: COIN, ..ItemType::default() },
            ItemType { id: POTION, ..ItemType::default() },
            ItemType { id: MANA_POTION, ..ItemType::default() },
            ItemType { id: NUGGET, flags: flag::PICKUPABLE | flag::MOVEABLE, ..ItemType::default() },
            ItemType { id: OLD_SHOE, flags: flag::PICKUPABLE | flag::MOVEABLE, ..ItemType::default() },
            ItemType { id: DEAD_RAT, group: ItemGroup::Container, ..ItemType::default() },
            ItemType { id: DEAD_HUMAN, group: ItemGroup::Container, ..ItemType::default() },
            ItemType { id: ROD, ..ItemType::default() },
            ItemType { id: CLUB, ..ItemType::default() },
            ItemType { id: BOW, ..ItemType::default() },
            ItemType { id: ARROW, flags: flag::STACKABLE, ..ItemType::default() },
        ]);
        let names = [
            (HOLE, "grass"),
            (NO_STACK_GROUND, "floor"),
            (XML_TELEPORT, "carved stone tile"),
            (FIRE, "fire field"),
            (POTION, "health potion"),
            (MANA_POTION, "mana potion"),
            (DEAD_RAT, "dead rat"),
            (DEAD_HUMAN, "dead human"),
            (NUGGET, "gold nugget"),
            (OLD_SHOE, "old shoe"),
            (ROD, "rod"),
            (CLUB, "club"),
            (BOW, "bow"),
            (ARROW, "arrow"),
        ];
        for (id, name) in names {
            types.set_name(id, name);
        }
        let arms = |kind, range| ot_data::Arms {
            kind,
            range,
            ammo: None,
            two_handed: false,
            level: 0,
            attack: 0,
            elemental: 0,
        };
        types.set_arms(ROD, arms(ot_data::WeaponKind::Wand, 3));
        types.set_arms(CLUB, arms(ot_data::WeaponKind::Melee, 0));
        let shoots = |kind, range| ot_data::Arms { ammo: Some("arrow".into()), ..arms(kind, range) };
        types.set_arms(BOW, shoots(ot_data::WeaponKind::Distance, 6));
        types.set_arms(ARROW, shoots(ot_data::WeaponKind::Ammunition, 0));
        Rc::new(types)
    }

    pub(crate) fn creature(id: u32, name: &str, blocks_path: bool, forget_id: u32) -> Thing {
        Thing::Creature(CreatureBlock {
            id,
            kind: kind_by_id(id),
            intro: Some(CreatureIntro { forget_id, name: name.into(), guild_emblem: 0 }),
            health_percent: 100,
            facing: Some(Direction::South),
            outfit: Outfit::default(),
            light_level: 0,
            light_color: 0,
            speed: 220,
            skull: Skull::None,
            party_shield: PartyMark::None,
            blocks_path,
        })
    }

    fn item(id: u16) -> Thing {
        Thing::Item(Item { id, subtype: None })
    }

    /// A world of plain ground around the bot at 100,100,7.
    pub(crate) fn world() -> World {
        let mut world = World::new(item_types(), crate::profile::rules());
        world.apply(Report::SelfAppear { player_id: ME, can_report_bugs: false }, 0.0, &mut Vec::new());
        stand_at(&mut world, Position::new(100, 100, 7));
        world
    }

    /// The bot is there now, on plain ground, and sees nobody.
    pub(crate) fn stand_at(world: &mut World, center: Position) {
        let mut tiles = Vec::new();
        for x in center.x - 5..=center.x + 5 {
            for y in center.y - 5..=center.y + 5 {
                let pos = Position::new(x, y, center.z);
                let mut things = vec![item(GROUND)];
                if pos == center {
                    things.push(creature(ME, "Me", true, 0));
                }
                tiles.push(TileData { pos, things });
            }
        }
        world.apply(Report::MapDescription { center, tiles }, 0.0, &mut Vec::new());
    }

    #[test]
    fn the_watchlist_is_rebuilt_at_each_login() {
        let mut world = world();
        let mut events = Vec::new();
        world.apply(Report::VipState { guid: 7, name: "Ana".into(), online: false }, 0.0, &mut events);
        world.apply(Report::VipState { guid: 8, name: "Ben".into(), online: true }, 0.0, &mut events);
        assert_eq!(world.watchlist()[&7].name, "Ana");
        assert!(world.watching("ANA").is_some() && !world.online("Ana"));
        world.apply(Report::VipLogin(7), 1.0, &mut events);
        world.apply(Report::VipLogout(8), 2.0, &mut events);
        world.apply(Report::VipLogin(9), 3.0, &mut events);
        assert!(world.online("ana") && !world.online("Ben"));
        assert_eq!(world.watchlist().len(), 2);
        world.apply(Report::SelfAppear { player_id: ME, can_report_bugs: false }, 4.0, &mut events);
        assert!(world.watchlist().is_empty());
    }

    fn put(world: &mut World, pos: Position, things: Vec<Thing>) {
        world.apply(Report::TileReplace { pos, things: Some(things) }, 0.0, &mut Vec::new());
    }

    #[test]
    fn a_wall_between_stops_a_shot() {
        let mut world = world();
        let me = Position::new(100, 100, 7);
        put(&mut world, Position::new(102, 100, 7), vec![item(GROUND), item(WALL)]);
        put(&mut world, Position::new(100, 98, 7), vec![item(GROUND), item(COIN)]);
        assert!(!world.clear_shot(me, Position::new(104, 100, 7)), "straight through the wall");
        assert!(world.clear_shot(me, Position::new(104, 102, 7)), "the line passes beside it");
        assert!(world.clear_shot(me, Position::new(101, 100, 7)), "next to the bot, before the wall");
        assert!(world.clear_shot(me, Position::new(102, 100, 7)), "what stands in the wall's place is the target");
        assert!(world.clear_shot(me, Position::new(100, 96, 7)), "a coin on the ground stops nothing");
        assert!(world.clear_shot(me, Position::new(103, 104, 7)));
        assert!(!world.clear_shot(me, Position::new(100, 110, 7)), "past what the bot sees");
    }

    #[test]
    fn tiles_that_take_you_elsewhere_or_burn_are_not_walked_onto_by_accident() {
        let mut world = world();
        let at = |x| Position::new(x, 98, 7);
        put(&mut world, at(96), vec![item(HOLE)]);
        put(&mut world, at(97), vec![item(XML_TELEPORT)]);
        put(&mut world, at(98), vec![item(GROUND), item(FIRE)]);
        put(&mut world, at(99), vec![item(GROUND), item(COIN)]);
        // Each of these looks like plain ground in items.otb.
        assert!(!world.walkable(at(96)) && world.enterable(at(96)), "a hole");
        assert!(!world.walkable(at(97)) && world.enterable(at(97)), "a teleport");
        assert!(!world.walkable(at(98)) && !world.enterable(at(98)), "a fire field");
        assert!(world.walkable(at(99)) && world.standable(at(99)), "a coin on the floor");
        assert_eq!(world.ground_speed(at(99)), Some(150));
    }

    #[test]
    fn a_player_one_may_walk_through_is_passed_but_not_stood_on() {
        let mut world = world();
        let (plain, no_stack) = (Position::new(101, 100, 7), Position::new(102, 100, 7));
        put(&mut world, plain, vec![item(GROUND), creature(7, "Ana", false, 0)]);
        put(&mut world, no_stack, vec![item(NO_STACK_GROUND), creature(8, "Bo", false, 0)]);
        assert!(world.walkable(plain) && !world.standable(plain));
        assert!(!world.walkable(no_stack), "this ground does not let players share a tile");
    }

    #[test]
    fn a_full_tile_drops_its_last_thing() {
        let mut world = world();
        let pos = Position::new(103, 103, 7);
        let mut things = vec![item(GROUND)];
        things.extend((0..9).map(|i| creature(20 + i, "Rat", true, 0)));
        put(&mut world, pos, things);
        assert_eq!(world.visible_creatures().filter(|c| c.pos == pos).count(), 9);
        let add = Report::TileAdd { pos, stack_pos: 1, thing: creature(40, "Cat", true, 0) };
        world.apply(add, 0.0, &mut Vec::new());
        assert_eq!(world.tiles[&pos].len(), world.rules.sight.tile_things);
        let seen: Vec<u32> = world.visible_creatures().filter(|c| c.pos == pos).map(|c| c.id).collect();
        assert!(seen.contains(&40) && !seen.contains(&28), "the last one fell off the stack: {seen:?}");
        // The same when a creature walks onto a full tile.
        let from = Position::new(102, 103, 7);
        put(&mut world, from, vec![item(GROUND), creature(50, "Dog", true, 0)]);
        world.apply(Report::CreatureMove { from, stack_pos: 1, to: pos }, 1.0, &mut Vec::new());
        assert_eq!(world.tiles[&pos].len(), world.rules.sight.tile_things);
        assert_eq!(world.creature_at(from).map(|c| c.id), None);
    }

    #[test]
    fn a_creature_the_server_forgets_while_in_view_is_still_there() {
        let mut world = world();
        let (first, second) = (Position::new(101, 101, 7), Position::new(99, 99, 7));
        put(&mut world, first, vec![item(GROUND), creature(7, "Ana", true, 0)]);
        // The server reuses Ana's slot in the list of creatures the client knows.
        put(&mut world, second, vec![item(GROUND), creature(8, "Bo", true, 7)]);
        assert_eq!(world.creature_at(first).map(|c| c.name.as_str()), Some("Ana"));
        assert!(!world.walkable(first));
    }
}
