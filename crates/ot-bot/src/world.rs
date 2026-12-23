//! Senses: what the bot knows about the world, built only from what the server sent,
//! which is what a player's client would show.

use ot_data::items::{flag, ItemGroup, StackClass};
use ot_data::ItemTypes;
use ot_protocol::game::server::{can_see, PlayerSkills, PlayerStats, ServerMsg, TileChange};
use ot_protocol::{CreatureBlock, CreatureKind, Direction, Item, Outfit, Position, Thing};
use std::collections::{BTreeMap, HashMap, HashSet};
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
    pub skull: u8,
    pub party_shield: u8,
    pub blocks_path: bool,
    /// When the bot last saw it take a step.
    pub last_moved: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(Item),
    Creature(u32),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Container {
    pub item: Option<Item>,
    pub name: String,
    pub capacity: u8,
    pub has_parent: bool,
    pub items: Vec<Item>,
}

/// Something the bot noticed. Systems react to these instead of to packets.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    EnteredGame,
    SelfMoved { from: Position, to: Position },
    WalkRefused,
    CreatureAppeared { id: u32 },
    CreatureGone { id: u32 },
    CreatureMoved { id: u32, from: Position, to: Position },
    CreatureHealth { id: u32, old: u8, new: u8 },
    Heard { speaker: String, class: u8, text: String, pos: Option<Position>, channel: Option<u16> },
    Message { class: u8, text: String },
    HealthChanged { old: u32, new: u32 },
    LevelChanged { old: u16, new: u16 },
    Died,
    Kicked { reason: String },
}

pub struct World {
    items: Rc<ItemTypes>,
    pub player_id: u32,
    /// Where the server places the bot. `None` until the first map description.
    pub pos: Option<Position>,
    pub stats: PlayerStats,
    pub skills: PlayerSkills,
    pub icons: u16,
    pub tiles: HashMap<Position, Vec<Entry>>,
    pub creatures: HashMap<u32, Creature>,
    /// Slots 1 to 10 (head, necklace, backpack, armor, right, left, legs, feet, ring, ammo).
    pub inventory: [Option<Item>; 11],
    pub containers: BTreeMap<u8, Container>,
    pub dead: bool,
    /// Times a packet referred to something the bot did not have; a health signal for the senses.
    pub desyncs: u64,
    frame_visible: HashSet<u32>,
    frame_pos: Option<Position>,
}

impl World {
    pub fn new(items: Rc<ItemTypes>) -> Self {
        Self {
            items,
            player_id: 0,
            pos: None,
            stats: PlayerStats::default(),
            skills: PlayerSkills::default(),
            icons: 0,
            tiles: HashMap::new(),
            creatures: HashMap::new(),
            inventory: [None; 11],
            containers: BTreeMap::new(),
            dead: false,
            desyncs: 0,
            frame_visible: HashSet::new(),
            frame_pos: None,
        }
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

    /// The creature standing on `pos`, if the bot sees one.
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
        self.passable(pos, false)
    }

    /// Whether the bot can step onto `pos` at all, for a plan that means to
    /// (taking a teleport or stairs).
    pub fn enterable(&self, pos: Position) -> bool {
        self.passable(pos, true)
    }

    fn passable(&self, pos: Position, on_purpose: bool) -> bool {
        let Some(entries) = self.tiles.get(&pos) else { return false };
        let mut has_ground = false;
        for entry in entries {
            match entry {
                Entry::Item(item) => match self.items.get(item.id) {
                    Some(t) => {
                        has_ground |= t.is_ground();
                        if t.has(flag::BLOCK_SOLID) || t.group == ItemGroup::MagicField {
                            return false;
                        }
                        if !on_purpose && (t.has(flag::BLOCK_PATHFIND) || t.group == ItemGroup::Teleport) {
                            return false;
                        }
                    }
                    // An item the server's files do not describe: do not trust the tile.
                    None => return false,
                },
                Entry::Creature(id) => {
                    if *id != self.player_id && self.creatures.get(id).is_some_and(|c| c.blocks_path) {
                        return false;
                    }
                }
            }
        }
        has_ground
    }

    /// Call before applying the messages of one frame.
    pub fn begin_frame(&mut self) {
        self.frame_visible = self.creatures.values().filter(|c| c.visible).map(|c| c.id).collect();
        self.frame_pos = self.pos;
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

    pub fn apply(&mut self, msg: ServerMsg, now: f64, events: &mut Vec<Event>) {
        match msg {
            ServerMsg::SelfAppear { player_id, .. } => {
                self.player_id = player_id;
                self.dead = false;
                events.push(Event::EnteredGame);
            }
            ServerMsg::MapDescription { center, tiles } => {
                self.tiles.clear();
                self.creatures.values_mut().for_each(|c| c.visible = false);
                self.pos = Some(center);
                for tile in tiles {
                    self.set_tile(tile.pos, tile.things);
                }
            }
            ServerMsg::MapStrip { center, tiles } | ServerMsg::FloorChange { center, tiles } => {
                self.pos = Some(center);
                let out_of_view: Vec<Position> = self.tiles.keys().filter(|p| !can_see(center, **p)).copied().collect();
                for pos in out_of_view {
                    self.drop_tile(pos);
                }
                for tile in tiles {
                    self.set_tile(tile.pos, tile.things);
                }
            }
            ServerMsg::TileReplace { pos, things } => match things {
                Some(things) => self.set_tile(pos, things),
                None => self.drop_tile(pos),
            },
            ServerMsg::TileAdd { pos, stack_pos, thing } => {
                let entry = self.learn(pos, thing);
                let tile = self.tiles.entry(pos).or_default();
                let index = usize::from(stack_pos).min(tile.len());
                tile.insert(index, entry);
            }
            ServerMsg::TileChange { pos, stack_pos, change } => match change {
                TileChange::Turn { creature_id, facing } => {
                    if let Some(c) = self.creatures.get_mut(&creature_id) {
                        c.facing = Direction::from_facing(facing);
                    }
                }
                TileChange::Thing(thing) => {
                    let entry = self.learn(pos, thing);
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
            ServerMsg::TileRemove { pos, stack_pos } => {
                let removed = self.tiles.get_mut(&pos).and_then(|tile| {
                    (usize::from(stack_pos) < tile.len()).then(|| tile.remove(usize::from(stack_pos)))
                });
                match removed {
                    Some(Entry::Creature(id)) => self.hide(id, pos),
                    Some(Entry::Item(_)) => {}
                    None => self.desyncs += 1,
                }
            }
            ServerMsg::CreatureMove { from, stack_pos, to } => self.move_creature(from, stack_pos, to, now, events),
            ServerMsg::CreatureHealth { id, percent } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    if c.health_percent != percent {
                        events.push(Event::CreatureHealth { id, old: c.health_percent, new: percent });
                        c.health_percent = percent;
                    }
                }
            }
            ServerMsg::CreatureOutfit { id, outfit } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.outfit = outfit;
                }
            }
            ServerMsg::CreatureSpeed { id, speed } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.speed = speed;
                }
            }
            ServerMsg::CreatureSkull { id, skull } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.skull = skull;
                }
            }
            ServerMsg::CreatureShield { id, shield } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.party_shield = shield;
                }
            }
            ServerMsg::CreaturePassable { id, blocks_path } => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.blocks_path = blocks_path;
                }
            }
            ServerMsg::Stats(stats) => {
                let old = std::mem::replace(&mut self.stats, stats);
                if old.max_health != 0 {
                    if old.health != stats.health {
                        events.push(Event::HealthChanged { old: old.health, new: stats.health });
                    }
                    if old.level != stats.level {
                        events.push(Event::LevelChanged { old: old.level, new: stats.level });
                    }
                }
            }
            ServerMsg::Skills(skills) => self.skills = skills,
            ServerMsg::Icons(icons) => self.icons = icons,
            ServerMsg::Speak(s) => events.push(Event::Heard {
                speaker: s.speaker,
                class: s.class,
                text: s.text,
                pos: s.pos,
                channel: s.channel,
            }),
            ServerMsg::TextMessage { class, text } => events.push(Event::Message { class, text }),
            ServerMsg::CancelWalk { facing } => {
                let id = self.player_id;
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.facing = Direction::from_facing(facing);
                }
                events.push(Event::WalkRefused);
            }
            ServerMsg::Death => {
                self.dead = true;
                events.push(Event::Died);
            }
            ServerMsg::Disconnect(reason) => events.push(Event::Kicked { reason }),
            ServerMsg::InventorySet { slot, item } => {
                if let Some(s) = self.inventory.get_mut(usize::from(slot)) {
                    *s = Some(item);
                }
            }
            ServerMsg::InventoryClear(slot) => {
                if let Some(s) = self.inventory.get_mut(usize::from(slot)) {
                    *s = None;
                }
            }
            ServerMsg::ContainerOpen { id, item, name, capacity, has_parent, items } => {
                self.containers.insert(id, Container { item: Some(item), name, capacity, has_parent, items });
            }
            ServerMsg::ContainerClose(id) => {
                self.containers.remove(&id);
            }
            ServerMsg::ContainerAdd { id, item } => {
                if let Some(c) = self.containers.get_mut(&id) {
                    c.items.insert(0, item);
                }
            }
            ServerMsg::ContainerUpdate { id, slot, item } => {
                if let Some(s) = self.containers.get_mut(&id).and_then(|c| c.items.get_mut(usize::from(slot))) {
                    *s = item;
                }
            }
            ServerMsg::ContainerRemove { id, slot } => {
                if let Some(c) = self.containers.get_mut(&id) {
                    if usize::from(slot) < c.items.len() {
                        c.items.remove(usize::from(slot));
                    }
                }
            }
            // Nothing the bot uses yet; they were parsed so the frame stays aligned.
            _ => {}
        }
    }

    fn set_tile(&mut self, pos: Position, things: Vec<Thing>) {
        self.drop_tile(pos);
        let entries: Vec<Entry> = things.into_iter().map(|thing| self.learn(pos, thing)).collect();
        self.tiles.insert(pos, entries);
    }

    fn drop_tile(&mut self, pos: Position) {
        if let Some(entries) = self.tiles.remove(&pos) {
            for entry in entries {
                if let Entry::Creature(id) = entry {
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
    fn learn(&mut self, pos: Position, thing: Thing) -> Entry {
        match thing {
            Thing::Item(item) => Entry::Item(item),
            Thing::Creature(block) => {
                let id = block.id;
                self.learn_creature(pos, block);
                Entry::Creature(id)
            }
        }
    }

    fn learn_creature(&mut self, pos: Position, block: CreatureBlock) {
        if let Some(intro) = &block.intro {
            if intro.forget_id != 0 && intro.forget_id != block.id {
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
            kind: CreatureKind::of(block.id),
            pos,
            visible: true,
            health_percent: block.health_percent,
            facing: Direction::from_facing(block.facing),
            outfit: block.outfit,
            speed: block.speed,
            skull: block.skull,
            party_shield: block.party_shield,
            blocks_path: block.blocks_path,
            last_moved: known.map_or(f64::NEG_INFINITY, |c| c.last_moved),
        };
        self.creatures.insert(block.id, creature);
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
        match self.tiles.get_mut(&to) {
            Some(dest) => {
                // After the creatures already there, before the items lying on the floor.
                let at = dest
                    .iter()
                    .position(|e| matches!(e, Entry::Item(item) if items.get(item.id).is_none_or(|t| t.stack_class() == StackClass::Down)))
                    .unwrap_or(dest.len());
                dest.insert(at, Entry::Creature(id));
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
            }
            None => {
                if let Some(c) = self.creatures.get_mut(&id) {
                    c.visible = false;
                }
            }
        }
    }
}
