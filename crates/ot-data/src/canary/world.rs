//! The files beside the map that put things on it when the server starts:
//! `<map>.world.json` names the layers, and each layer lists objects. Most tie a
//! script to an item that lies on the map: a door for a quest or a level, a
//! teleport, a floor that does something to whoever steps on it.

use crate::map::Xyz;
use crate::DataError;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

/// What the layers do to the map.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layers {
    /// Where a script has its hand on the floor or on what lies there. What it does
    /// to somebody who walks by is not known, so nobody should.
    pub scripted: HashSet<Xyz>,
    /// Items put on the map that the map file does not have.
    pub added: Vec<(Xyz, u16)>,
}

/// Steps whose script only shows a hint to somebody on a quest: the way into the
/// academy of Rookgaard, through its hall to the beginners' guide and down to the bank.
const ONLY_A_HINT: [u64; 3] = [50315, 50335, 50336];

fn place(value: &Value) -> Option<Xyz> {
    let number = |key: &str| value.get(key)?.as_u64();
    Some((number("x")?.try_into().ok()?, number("y")?.try_into().ok()?, number("z")?.try_into().ok()?))
}

fn add_layer(layers: &mut Layers, layer: &Value) -> Result<(), DataError> {
    let objects = layer.get("objects").and_then(Value::as_array).ok_or_else(|| DataError::format("no objects"))?;
    for object in objects {
        let Some(source) = object.get("source") else { continue };
        if let Some(at) = source.pointer("/selector/position").and_then(place) {
            let marked = |key: &str| object.pointer(&format!("/attributes/{key}")).is_some();
            let acts = object.get("behaviors").and_then(Value::as_array).is_some_and(|list| !list.is_empty());
            let hint =
                object.pointer("/attributes/aid").and_then(Value::as_u64).is_some_and(|id| ONLY_A_HINT.contains(&id));
            if (marked("aid") && !hint) || marked("uid") || acts {
                layers.scripted.insert(at);
            }
        }
        let item = source.get("itemId").and_then(Value::as_u64).and_then(|id| u16::try_from(id).ok());
        if let (Some(at), Some(item)) = (source.pointer("/placement/position").and_then(place), item) {
            layers.added.push((at, item));
        }
    }
    Ok(())
}

fn json(path: &Path) -> Result<Value, DataError> {
    serde_json::from_slice(&crate::read_file(path)?)
        .map_err(|e| DataError::format(format!("cannot read {}: {e}", path.display())))
}

/// Reads the layers that `world_file` switches on.
pub fn load(world_file: &Path) -> Result<Layers, DataError> {
    let bad = |path: &Path, what: &str| DataError::format(format!("cannot read {}: {what}", path.display()));
    let world = json(world_file)?;
    let named = world.get("layers").and_then(Value::as_array).ok_or_else(|| bad(world_file, "it names no layers"))?;
    let mut layers = Layers::default();
    for layer in named.iter().filter(|layer| layer.get("enabled").and_then(Value::as_bool) != Some(false)) {
        let file =
            layer.get("file").and_then(Value::as_str).ok_or_else(|| bad(world_file, "a layer without a file"))?;
        let path = world_file.with_file_name(file);
        add_layer(&mut layers, &json(&path)?).map_err(|e| bad(&path, &e.to_string()))?;
    }
    if layers.scripted.is_empty() {
        return Err(bad(world_file, "its layers hold nothing"));
    }
    Ok(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_where_scripts_are_and_what_is_put_on_the_map() {
        let layer = serde_json::json!({"objects": [
            {"kind": "item", "attributes": {"aid": 3001},
             "source": {"mode": "map", "selector": {"itemId": 5097, "part": "item", "position": {"x": 100, "y": 101, "z": 7}}}},
            {"kind": "item", "attributes": {"text": "Hello"},
             "source": {"mode": "map", "selector": {"itemId": 2000, "part": "item", "position": {"x": 102, "y": 101, "z": 7}}}},
            {"kind": "item", "source": {"mode": "create", "itemId": 4845, "placement": {"position": {"x": 103, "y": 101, "z": 7}}}},
            {"kind": "anchor"}
        ]});
        let mut layers = Layers::default();
        add_layer(&mut layers, &layer).unwrap();
        for id in [50315, 50335, 50336] {
            let hint = serde_json::json!({"objects": [{"kind": "item", "attributes": {"aid": id},
                "source": {"mode": "map", "selector": {"position": {"x": 104, "y": 101, "z": 7}}}}]});
            add_layer(&mut layers, &hint).unwrap();
        }
        assert_eq!(layers.scripted, HashSet::from([(100, 101, 7)]), "a text on a sign and a hint harm nobody");
        assert_eq!(layers.added, [((103, 101, 7), 4845)]);
        assert!(add_layer(&mut layers, &serde_json::json!({})).is_err());
    }
}
