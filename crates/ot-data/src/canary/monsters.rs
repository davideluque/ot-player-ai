//! The monster scripts are written as at The Forgotten Server, but for the name: the
//! spawn file knows a monster by the name it was made with, and a few show another one
//! over their heads (`monster.name`). "Old Wolf" is one more "Wolf" to whoever meets it.

use crate::monsters::Monsters;
use crate::tfs::monsters::{each_script, made_as, parse_named};
use crate::DataError;
use std::collections::HashMap;
use std::path::Path;

/// Every monster by the name players see, and that name for each lower-case name of the
/// spawn file that differs from it.
pub fn load(dir: &Path) -> Result<(Monsters, HashMap<String, String>), DataError> {
    let (mut monsters, mut shown) = (Monsters::default(), HashMap::new());
    let mut disguised = Vec::new();
    each_script(dir, |text| {
        let read = text.and_then(|text| {
            let made = made_as(text)?.trim();
            Some((made, parse_named(text, Some(made))?))
        });
        match read {
            Some((made, monster)) if !made.eq_ignore_ascii_case(&monster.name) => {
                shown.insert(made.to_lowercase(), monster.name.clone());
                disguised.push(monster);
            }
            Some((_, monster)) => monsters.add(monster),
            None => monsters.skipped += 1,
        }
    })?;
    // The one that goes by its own name is what the name stands for.
    for monster in disguised {
        if monsters.get(&monster.name).is_none() {
            monsters.add(monster);
        } else {
            monsters.add_other(monster);
        }
    }
    Ok((monsters, shown))
}
