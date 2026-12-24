//! Two servers speak 8.60 to the bots, and not quite the same 8.60: a few
//! messages have other widths or one field more. Everything they disagree on is
//! in this file. A [`Reader`] or [`Writer`] knows whom it is talking to; the
//! rest of the wire is the same for both.

use super::server::{read_item, write_item};
use crate::wire::{Reader, WireResult, Writer};
use ot_game::report::{ChoiceWindow, PlayerStats};
use ot_game::{Item, ItemLayout, Outfit};

/// Whose 8.60 it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dialect {
    /// The Forgotten Server's "Downgrade 8.60".
    #[default]
    Tfs,
    /// Canary's 8.60 port, as Ardora's branch of it writes.
    Canary,
}

/// Health and mana.
fn read_points(r: &mut Reader) -> WireResult<u32> {
    match r.dialect() {
        Dialect::Tfs => r.u32(),
        Dialect::Canary => r.u16().map(u32::from),
    }
}

fn write_points(w: &mut Writer, points: u32) {
    match w.dialect() {
        Dialect::Tfs => w.u32(points),
        Dialect::Canary => w.u16(points.min(0xFFFF) as u16),
    };
}

pub fn read_stats(r: &mut Reader) -> WireResult<PlayerStats> {
    Ok(PlayerStats {
        health: read_points(r)?,
        max_health: read_points(r)?,
        free_capacity: r.u32()?,
        experience: r.u32()?,
        level: r.u16()?,
        level_percent: r.u8()?,
        mana: read_points(r)?,
        max_mana: read_points(r)?,
        magic_level: r.u8()?,
        magic_level_percent: r.u8()?,
        soul: r.u8()?,
        stamina_minutes: r.u16()?,
    })
}

pub fn write_stats(w: &mut Writer, s: &PlayerStats) {
    write_points(w, s.health);
    write_points(w, s.max_health);
    w.u32(s.free_capacity).u32(s.experience).u16(s.level).u8(s.level_percent);
    write_points(w, s.mana);
    write_points(w, s.max_mana);
    w.u8(s.magic_level).u8(s.magic_level_percent).u8(s.soul).u16(s.stamina_minutes);
}

/// What follows an outfit: The Forgotten Server adds what one rides on.
pub fn read_mount(r: &mut Reader) -> WireResult<u16> {
    match r.dialect() {
        Dialect::Tfs => r.u16(),
        Dialect::Canary => Ok(0),
    }
}

pub fn write_mount(w: &mut Writer, outfit: &Outfit) {
    if w.dialect() == Dialect::Tfs {
        w.u16(outfit.mount);
    }
}

/// How many outfits the outfit window offers.
pub fn read_outfit_count(r: &mut Reader) -> WireResult<u16> {
    match r.dialect() {
        Dialect::Tfs => r.u16(),
        Dialect::Canary => r.u8().map(u16::from),
    }
}

/// Writes the count, and says how many may follow it.
pub fn write_outfit_count(w: &mut Writer, count: usize) -> usize {
    let most = match w.dialect() {
        Dialect::Tfs => 0xFFFF,
        Dialect::Canary => 0xFF,
    };
    let count = count.min(most);
    match w.dialect() {
        Dialect::Tfs => w.u16(count as u16),
        Dialect::Canary => w.u8(count as u8),
    };
    count
}

/// What one can pay with in a shop. Canary counts the money in the bank too.
pub fn read_money(r: &mut Reader) -> WireResult<u64> {
    match r.dialect() {
        Dialect::Tfs => r.u32().map(u64::from),
        Dialect::Canary => r.u64(),
    }
}

pub fn write_money(w: &mut Writer, money: u64) {
    match w.dialect() {
        Dialect::Tfs => w.u32(u32::try_from(money).unwrap_or(u32::MAX)),
        Dialect::Canary => w.u64(money),
    };
}

/// What a text window is the text of: its number alone, or the whole item.
pub fn read_text_item(r: &mut Reader, items: &dyn ItemLayout) -> WireResult<Item> {
    match r.dialect() {
        Dialect::Tfs => Ok(Item { id: r.u16()?, subtype: None }),
        Dialect::Canary => read_item(r, items),
    }
}

pub fn write_text_item(w: &mut Writer, item: &Item) {
    match w.dialect() {
        Dialect::Tfs => {
            w.u16(item.id);
        }
        Dialect::Canary => write_item(w, item),
    }
}

/// A question with buttons and a list. Only Canary asks any.
pub fn read_choice_window(r: &mut Reader) -> WireResult<ChoiceWindow> {
    fn list(r: &mut Reader) -> WireResult<Vec<(String, u8)>> {
        let count = r.u8()?;
        (0..count).map(|_| Ok((r.string()?, r.u8()?))).collect()
    }
    Ok(ChoiceWindow {
        window_id: r.u32()?,
        title: r.string()?,
        text: r.string()?,
        buttons: list(r)?,
        choices: list(r)?,
        escape_button: r.u8()?,
        enter_button: r.u8()?,
        priority: r.u8()?,
    })
}

pub fn write_choice_window(w: &mut Writer, window: &ChoiceWindow) {
    w.u32(window.window_id).string(&window.title).string(&window.text);
    for list in [&window.buttons, &window.choices] {
        w.u8(list.len().min(255) as u8);
        for (text, id) in list.iter().take(255) {
            w.string(text).u8(*id);
        }
    }
    w.u8(window.escape_button).u8(window.enter_button).u8(window.priority);
}

/// The quest log (0xF0) and one quest of it (0xF1): answers to questions no bot
/// asks. They are read to their end, so that what follows is still good.
pub fn skip_quests(r: &mut Reader, opcode: u8) -> WireResult<()> {
    if opcode == 0xF0 {
        for _ in 0..r.u16()? {
            r.u16()?;
            r.string()?;
            r.u8()?;
        }
    } else {
        r.u16()?;
        for _ in 0..r.u8()? {
            r.string()?;
            r.string()?;
        }
    }
    Ok(())
}
