//! What the server's files say about its NPCs: what kind each one is, and what a
//! shop NPC sells and buys.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ware {
    pub item: u16,
    /// What the NPC charges; 0 when it does not sell this.
    pub charges: u32,
    /// What the NPC pays; 0 when it does not buy this.
    pub pays: u32,
}

/// A passage a captain sells to anybody who asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sail {
    /// What one says to ask for it: the name of where it goes.
    pub word: String,
    pub price: u32,
    /// Where one comes ashore: x, y and floor.
    pub to: (u16, u16, u8),
}

/// What a player asks for and hears when buying a promotion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promotion {
    pub level: u16,
    pub price: u32,
    /// None for the ordinary greeting.
    pub greeting: Option<String>,
    pub word: String,
    pub question: String,
    pub confirm: String,
    pub done: Option<String>,
}

/// What is known of one NPC before anyone has talked to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Npc {
    /// What it is there for, in the server's own word: "shops", "bank", "travel", ...
    /// `None` when the server's files do not say.
    pub kind: Option<String>,
    /// What it deals in; nothing for an NPC without a shop.
    pub wares: Vec<Ware>,
    /// Where it takes people; nothing for one that is no captain.
    pub sails: Vec<Sail>,
    pub promotion: Option<Promotion>,
}

/// The NPCs that stand somewhere on the map, by lower-case name.
#[derive(Clone, Debug, Default)]
pub struct Npcs {
    by_name: HashMap<String, Npc>,
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

impl Npcs {
    pub fn add(&mut self, name: &str, npc: Npc) {
        self.by_name.insert(key(name), npc);
    }

    pub fn get(&self, name: &str) -> Option<&Npc> {
        self.by_name.get(&key(name))
    }

    /// The kind of the NPC of this name; `None` when nothing is known of it.
    pub fn kind(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(|npc| npc.kind.as_deref())
    }

    /// What the NPC of this name deals in; nothing when nothing is known of it.
    pub fn wares(&self, name: &str) -> &[Ware] {
        self.get(name).map_or(&[], |npc| npc.wares.as_slice())
    }

    /// Where the NPC of this name takes people; nothing when it takes nobody.
    pub fn sails(&self, name: &str) -> &[Sail] {
        self.get(name).map_or(&[], |npc| npc.sails.as_slice())
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    /// Every NPC with its lower-case name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Npc)> {
        self.by_name.iter().map(|(name, npc)| (name.as_str(), npc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_npc_is_found_by_its_name_whatever_the_case() {
        let mut npcs = Npcs::default();
        let wares = vec![Ware { item: 2854, charges: 20, pays: 0 }];
        npcs.add("Dark Rodo", Npc { kind: Some("shops".into()), wares: wares.clone(), ..Npc::default() });
        npcs.add("Oldrak", Npc::default());
        assert_eq!(npcs.kind(" dark RODO"), Some("shops"));
        assert_eq!(npcs.wares("Dark Rodo"), wares);
        assert_eq!((npcs.kind("Oldrak"), npcs.wares("Oldrak").len()), (None, 0));
        assert_eq!((npcs.kind("Nobody"), npcs.wares("Nobody").len()), (None, 0));
        assert_eq!(npcs.len(), 2);
    }
}
