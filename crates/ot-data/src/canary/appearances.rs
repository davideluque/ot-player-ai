//! `items/appearances.dat`: what each item is to the client, in the binary form
//! of Protocol Buffers. Only what the bots need is read.
//!
//! A message is a list of fields, each a key (the field's number and how it is
//! written) and a value. The file holds one field 1 for every item, with the id in
//! its field 1 and its flags in field 3; a flag that is there is set.

use crate::items::{flag, ItemGroup, ItemType, ItemTypes};
use crate::DataError;

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

struct Fields<'a> {
    data: &'a [u8],
}

impl<'a> Fields<'a> {
    fn number(&mut self) -> Result<u64, DataError> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.data.split_first().ok_or_else(cut)?;
            self.data = rest;
            value |= u64::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DataError::format("a number that does not end"))
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], DataError> {
        if n > self.data.len() {
            return Err(cut());
        }
        let (out, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(out)
    }

    fn next(&mut self) -> Result<Option<(u64, Value<'a>)>, DataError> {
        if self.data.is_empty() {
            return Ok(None);
        }
        let key = self.number()?;
        let value = match key & 7 {
            0 => Value::Number(self.number()?),
            1 => Value::Bytes(self.bytes(8)?),
            2 => {
                let length = usize::try_from(self.number()?).map_err(|_| cut())?;
                Value::Bytes(self.bytes(length)?)
            }
            5 => Value::Bytes(self.bytes(4)?),
            _ => return Err(DataError::format("a field of a kind this reader does not know")),
        };
        Ok(Some((key >> 3, value)))
    }
}

fn cut() -> DataError {
    DataError::format("the file ends in the middle of a field")
}

const OBJECT: u64 = 1;
const OBJECT_ID: u64 = 1;
const OBJECT_FLAGS: u64 = 3;

/// The numbers of the flags.
mod mark {
    /// Ground; its value holds how slow it is.
    pub const GROUND: u64 = 1;
    /// Borders, things at the back of a tile, things over whoever stands there.
    pub const BORDER: u64 = 2;
    pub const BOTTOM: u64 = 3;
    pub const TOP: u64 = 4;
    pub const CONTAINER: u64 = 5;
    pub const PILE: u64 = 6;
    pub const FORCE_USE: u64 = 8;
    pub const USE_WITH: u64 = 9;
    pub const WRITE: u64 = 10;
    pub const WRITE_ONCE: u64 = 11;
    pub const SPLASH: u64 = 12;
    pub const SOLID: u64 = 13;
    pub const FIXED: u64 = 14;
    pub const STOPS_SHOTS: u64 = 15;
    pub const AVOIDED: u64 = 16;
    pub const CARRIED: u64 = 18;
    pub const FLUID: u64 = 19;
    pub const HANGS: u64 = 20;
    pub const TURNS: u64 = 22;
    pub const HEIGHT: u64 = 27;
}

pub fn parse(bytes: &[u8]) -> Result<ItemTypes, DataError> {
    let mut items = ItemTypes::default();
    let mut file = Fields { data: bytes };
    while let Some((field, value)) = file.next()? {
        if let (OBJECT, Value::Bytes(object)) = (field, value) {
            items.add(item(object)?);
        }
    }
    if items.is_empty() {
        return Err(DataError::format("there is no item in it"));
    }
    Ok(items)
}

fn item(object: &[u8]) -> Result<ItemType, DataError> {
    let mut item = ItemType { flags: flag::MOVEABLE, ..ItemType::default() };
    let mut fields = Fields { data: object };
    while let Some((field, value)) = fields.next()? {
        match (field, value) {
            (OBJECT_ID, Value::Number(id)) => {
                item.id = u16::try_from(id).map_err(|_| DataError::format(format!("item {id} is beyond 65535")))?;
            }
            (OBJECT_FLAGS, Value::Bytes(flags)) => {
                let mut flags = Fields { data: flags };
                while let Some((number, value)) = flags.next()? {
                    set(&mut item, number, value)?;
                }
            }
            _ => {}
        }
    }
    if item.id == 0 {
        return Err(DataError::format("an item without an id"));
    }
    Ok(item)
}

fn set(item: &mut ItemType, number: u64, value: Value) -> Result<(), DataError> {
    let on_top = |item: &mut ItemType, order| {
        item.flags |= flag::ALWAYS_ON_TOP;
        item.top_order = order;
    };
    match (number, value) {
        // A flag written out as "no".
        (_, Value::Number(0)) => {}
        (mark::GROUND, Value::Bytes(ground)) => {
            item.group = ItemGroup::Ground;
            let mut fields = Fields { data: ground };
            while let Some((field, value)) = fields.next()? {
                if let (1, Value::Number(speed)) = (field, value) {
                    item.speed = u16::try_from(speed).unwrap_or(u16::MAX);
                }
            }
        }
        (mark::BORDER, _) => on_top(item, 1),
        (mark::BOTTOM, _) => on_top(item, 2),
        (mark::TOP, _) => on_top(item, 3),
        (mark::CONTAINER, _) => item.group = ItemGroup::Container,
        (mark::SPLASH, _) => item.group = ItemGroup::Splash,
        (mark::FLUID, _) => item.group = ItemGroup::Fluid,
        (mark::PILE, _) => item.flags |= flag::STACKABLE,
        (mark::FORCE_USE, _) => item.flags |= flag::FORCE_USE,
        (mark::USE_WITH, _) => item.flags |= flag::USEABLE,
        (mark::WRITE | mark::WRITE_ONCE, _) => item.flags |= flag::READABLE,
        (mark::SOLID, _) => item.flags |= flag::BLOCK_SOLID,
        (mark::FIXED, _) => item.flags &= !flag::MOVEABLE,
        (mark::STOPS_SHOTS, _) => item.flags |= flag::BLOCK_PROJECTILE,
        (mark::AVOIDED, _) => item.flags |= flag::BLOCK_PATHFIND,
        (mark::CARRIED, _) => item.flags |= flag::PICKUPABLE,
        (mark::HANGS, _) => item.flags |= flag::HANGABLE,
        (mark::HEIGHT, _) => item.flags |= flag::HAS_HEIGHT,
        (mark::TURNS, _) => item.flags |= flag::ROTATABLE,
        _ => {}
    }
    Ok(())
}

/// An item's id and its flags.
#[cfg(test)]
type Marked<'a> = (u16, &'a [(u8, Option<u16>)]);

/// Writes such a file: for each item its id and its flags, those with a value of
/// their own (the ground's slowness) as `Some`. For tests.
#[cfg(test)]
pub fn write(items: &[Marked]) -> Vec<u8> {
    fn number(out: &mut Vec<u8>, mut n: u64) {
        while n >= 0x80 {
            out.push(n as u8 | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
    }
    fn block(out: &mut Vec<u8>, field: u64, data: &[u8]) {
        number(out, field << 3 | 2);
        number(out, data.len() as u64);
        out.extend(data);
    }
    let mut out = Vec::new();
    for (id, marks) in items {
        let mut flags = Vec::new();
        for (mark, value) in *marks {
            match value {
                Some(value) => {
                    let mut inner = vec![1 << 3];
                    number(&mut inner, u64::from(*value));
                    block(&mut flags, u64::from(*mark), &inner);
                }
                None => {
                    number(&mut flags, u64::from(*mark) << 3);
                    flags.push(1);
                }
            }
        }
        let mut object = vec![1 << 3];
        number(&mut object, u64::from(*id));
        // The pictures, which nobody here looks at.
        block(&mut object, 2, &[8, 0]);
        block(&mut object, 3, &flags);
        block(&mut out, OBJECT, &object);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_each_item_is() {
        let file = write(&[
            (410, &[(1, Some(100)), (14, None)]),
            (1948, &[(3, None), (14, None), (13, None)]),
            (2874, &[(18, None), (19, None)]),
            (3277, &[(6, None), (18, None)]),
        ]);
        let items = parse(&file).unwrap();
        assert_eq!(items.len(), 4);
        let floor = items.get(410).unwrap();
        assert!(floor.is_ground() && floor.speed == 100 && !floor.has(flag::MOVEABLE));
        let ladder = items.get(1948).unwrap();
        assert!(ladder.has(flag::BLOCK_SOLID) && ladder.has(flag::ALWAYS_ON_TOP) && ladder.top_order == 2);
        assert!(items.has_wire_subtype(2874), "a vial says what is in it");
        let spear = items.get(3277).unwrap();
        assert!(spear.is_stackable() && spear.has(flag::PICKUPABLE) && spear.has(flag::MOVEABLE));
    }

    #[test]
    fn an_empty_or_broken_file_is_an_error() {
        assert!(parse(&[]).is_err());
        let file = write(&[(410, &[(1, Some(100))])]);
        assert!(parse(&file[..file.len() - 1]).is_err());
    }
}
