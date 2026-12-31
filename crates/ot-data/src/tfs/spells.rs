//! The server's spells and runes, read from `scripts/spells` and `scripts/runes`.
//!
//! A spell script is a program, and this does not run it. It only picks out the
//! plain facts the script states about its spell, each on a line of its own:
//! `spell:words("exura")`, `spell:level(8)`, `spell:mana(20)`.

use super::lua_table::{parse_value, Value};
use crate::spells::{Spell, Spells};
use crate::DataError;
use std::path::Path;

/// A spell before its script has said anything about it.
fn blank(rune: bool) -> Spell {
    Spell {
        // What the server assumes of a spell that does not say.
        aggressive: true,
        cooldown_ms: 1000,
        group_cooldown_ms: 1000,
        rune,
        ..Spell::default()
    }
}

pub(super) fn element(name: &str) -> Option<String> {
    Some(name.trim().strip_prefix("COMBAT_")?.trim_end_matches("DAMAGE").to_lowercase())
}

/// Every spell a script file registers.
pub fn parse_all(source: &str) -> Vec<Spell> {
    let mut open: Vec<(String, Spell)> = Vec::new();
    let mut done: Vec<Spell> = Vec::new();
    // What the script's effect is made of, said once for the whole file.
    let mut restores_health = false;
    let mut damage = None;
    let (mut areas, mut directed) = (Vec::new(), false);
    let mut cures: Vec<String> = Vec::new();
    for line in source.lines() {
        let line = line.trim();
        if let Some((_, kind)) = line.split_once("COMBAT_PARAM_TYPE,") {
            damage = kind.split_once(')').and_then(|(name, _)| element(name));
        }
        if line.contains("COMBAT_PARAM_TYPE") && line.contains("COMBAT_HEALING") {
            restores_health = true;
        }
        if let Some(area) = line.split("createCombatArea(").nth(1) {
            areas.push(area.split([')', ',']).next().unwrap_or("").trim().to_string());
        }
        if let Some(condition) =
            line.split("COMBAT_PARAM_DISPEL").nth(1).and_then(|rest| rest.split("CONDITION_").nth(1))
        {
            let name: String = condition.chars().take_while(|c| c.is_ascii_alphabetic() || *c == '_').collect();
            cures.push(name.to_lowercase());
        }
        if let Some(rest) = line.strip_prefix("local ") {
            // local spell = Spell("instant")
            let Some((name, value)) = rest.split_once('=') else { continue };
            let Some(kind) = value.trim().strip_prefix("Spell(").and_then(|v| v.split(')').next()) else {
                continue;
            };
            let rune = kind.to_lowercase().contains("rune");
            open.retain(|(n, _)| n != name.trim());
            open.push((name.trim().to_string(), blank(rune)));
            continue;
        }
        let Some((object, call)) = line.split_once(':') else { continue };
        let Some(at) = open.iter().position(|(name, _)| name == object) else { continue };
        let Some((method, rest)) = call.split_once('(') else { continue };
        let Some(end) = rest.rfind(')') else { continue };
        let args = arguments(&rest[..end]);
        if method == "register" {
            done.push(open.remove(at).1);
            continue;
        }
        let spell = &mut open[at].1;
        let text = args.first().and_then(|v| v.as_text()).map(str::to_string);
        let number = args.first().and_then(|v| v.as_number()).filter(|n| *n >= 0.0).map(|n| n as u32);
        let flag = match args.first() {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        };
        match (method, text, number, flag) {
            ("name", Some(t), _, _) => spell.name = t,
            ("runeId", _, Some(n), _) => spell.rune_id = u16::try_from(n).unwrap_or(0),
            ("allowFarUse", _, _, Some(b)) => spell.far_use = b,
            ("words", Some(t), _, _) => spell.words = t,
            ("group", Some(t), _, _) => spell.group = t.to_lowercase(),
            ("level", _, Some(n), _) => spell.level = n,
            ("magicLevel", _, Some(n), _) => spell.magic_level = n,
            ("mana", _, Some(n), _) => spell.mana = n,
            ("soul", _, Some(n), _) => spell.soul = n,
            ("cooldown", _, Some(n), _) => spell.cooldown_ms = n,
            ("groupCooldown", _, Some(n), _) => spell.group_cooldown_ms = n,
            ("needLearn", _, _, Some(b)) => spell.need_learn = b,
            ("isPremium", _, _, Some(b)) => spell.premium = b,
            ("isSelfTarget", _, _, Some(b)) => spell.self_target = b,
            ("needTarget", _, _, Some(b)) => (spell.need_target, spell.at_the_target) = (b, spell.at_the_target || b),
            ("needCasterTargetOrDirection", _, _, Some(b)) => spell.at_the_target |= b,
            ("range", _, Some(n), _) => spell.range = n,
            ("needDirection", _, _, Some(true)) => directed = true,
            ("hasParams", _, _, Some(b)) => spell.has_params |= b,
            ("hasPlayerNameParam", _, _, Some(b)) => {
                spell.has_params |= b;
                spell.player_name = b;
            }
            ("isAggressive", _, _, Some(b)) => spell.aggressive = b,
            ("vocation", _, _, _) => {
                // "knight;true": the part after the semicolon is for the spell list shown to players.
                let names = args.iter().filter_map(|v| v.as_text());
                spell.vocations = names.map(|v| v.split(';').next().unwrap_or(v).trim().to_lowercase()).collect();
            }
            _ => {}
        }
    }
    let spreads = !areas.is_empty() || source.contains("setArea") || source.contains("CHAIN");
    let single = !spreads && !source.contains("COMBAT_PARAM_CREATEITEM") && !source.contains("addCondition");
    // A target may only be the centre of an area, or optional when facing a tile.
    // For defence recognise only scripts that pass the target straight through.
    let cast = source.lines().map(str::trim).skip_while(|line| !line.contains(".onCastSpell(")).skip(1);
    let direct = single
        && done.len() == 1
        && !directed
        && !source.contains("needCasterTargetOrDirection")
        && !source.contains("addEvent")
        && cast.take(2).eq(["return combat:execute(creature, var)", "end"]);
    for spell in &mut done {
        spell.damage = damage.clone().unwrap_or_default();
        if spell.rune {
            spell.at_the_target = spell.need_target && single;
        } else if spreads {
            spell.at_the_target = false;
        }
        spell.direct_hit = direct && spell.need_target && !spell.self_target && !spell.damage.is_empty();
        spell.restores_health = restores_health;
        spell.player_name &= single && !directed;
        spell.around_the_caster = areas == ["AREA_SQUARE1X1"] && !directed && !spell.need_target;
        spell.cures = cures.clone();
    }
    done
}

/// Splits `"a", 2 * 1000, true` at the commas that are not inside a string.
fn arguments(text: &str) -> Vec<Value> {
    let (mut parts, mut start, mut quote) = (Vec::new(), 0, None);
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, ',') => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts.into_iter().filter_map(|part| parse_value(part.trim())).collect()
}

/// Reads the spell folder and the optional rune folder beside it.
pub fn load(dir: &Path) -> Result<Spells, DataError> {
    let mut spells = Spells::default();
    let mut folders = vec![dir.with_file_name("runes"), dir.to_path_buf()];
    let mut first = true;
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(source) if first => return Err(DataError::Io { path: folder.display().to_string(), source }),
            Err(_) => continue,
        };
        first = false;
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|x| x == "lua") {
                if let Ok(bytes) = std::fs::read(&path) {
                    for spell in parse_all(&String::from_utf8_lossy(&bytes)) {
                        spells.add(spell);
                    }
                }
            }
        }
    }
    Ok(spells)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIGHT_HEALING: &str = r#"
local combat = Combat()
combat:setParameter(COMBAT_PARAM_TYPE, COMBAT_HEALING)

local function callback(player, level, magicLevel)
	local min = (level / 5) + (magicLevel * 1.4) + 8
	return min, min
end

local spell = Spell("instant")
function spell.onCastSpell(creature, variant)
	return combat:execute(creature, variant)
end

spell:group("healing")
spell:id(126)
spell:name("Light Healing")
spell:castSound(SOUND_EFFECT_TYPE_SPELL_LIGHT_HEALING)
spell:words("exura")
spell:level(8)
spell:mana(20)
spell:isSelfTarget(true)
spell:cooldown(1 * 1000)
spell:groupCooldown(2 * 1000) -- slower, on this server
spell:needLearn(false)
spell:isAggressive(false)
spell:vocation("druid", "elder druid;true", "paladin")
spell:register()
"#;

    #[test]
    fn reads_what_a_spell_script_states() {
        let spells = parse_all(LIGHT_HEALING);
        assert_eq!(spells.len(), 1);
        let s = &spells[0];
        assert_eq!((s.name.as_str(), s.words.as_str(), s.group.as_str()), ("Light Healing", "exura", "healing"));
        assert_eq!((s.level, s.mana, s.cooldown_ms, s.group_cooldown_ms), (8, 20, 1000, 2000));
        assert_eq!(s.vocations, ["druid", "elder druid", "paladin"]);
        assert!(s.heals_the_caster() && !s.rune && !s.need_learn);
        assert!(s.cures.is_empty());
        assert!(s.castable_by("Druid", 8) && s.castable_by("elder druid", 50));
        assert!(!s.castable_by("druid", 7), "too low a level");
        assert!(!s.castable_by("knight", 100), "the wrong vocation");
    }

    #[test]
    fn a_cure_in_the_healing_group_is_not_a_heal() {
        let source = r#"
local combat = Combat()
combat:setParameter(COMBAT_PARAM_EFFECT, CONST_ME_MAGIC_BLUE)
combat:setParameter(COMBAT_PARAM_DISPEL, CONDITION_POISON)
combat:setParameter(COMBAT_PARAM_AGGRESSIVE, false)

local spell = Spell("instant")
spell:name("Cure Poison")
spell:words("exana pox")
spell:group("healing")
spell:level(10)
spell:mana(30)
spell:isSelfTarget(true)
spell:isAggressive(false)
spell:register()
"#;
        let spells = parse_all(source);
        assert!(!spells[0].heals_the_caster());
        assert_eq!(spells[0].cures, ["poison"]);
    }

    #[test]
    fn a_required_target_alone_does_not_make_a_direct_hit() {
        for kind in ["instant", "rune"] {
            let direct = |extra: &str| {
                let source = format!(
                    r#"local combat = Combat()
combat:setParameter(COMBAT_PARAM_TYPE, COMBAT_FIREDAMAGE)
local spell = Spell("{kind}")
function spell.onCastSpell(creature, var)
    return combat:execute(creature, var)
end
spell:group("attack")
spell:needTarget(true)
{extra}
spell:register()"#
                );
                parse_all(&source)[0].direct_hit
            };
            assert!(direct(""));
            for extra in [
                "combat:setArea(createCombatArea(AREA_CIRCLE3X3))",
                "combat:setArea(createCombatArea(AREA_WAVE4))",
                "combat:setArea(createCombatArea(AREA_BEAM5))",
                "combat:setCallback(CALLBACK_PARAM_CHAINVALUE, \"chain\")",
                "spell:needDirection(true)",
                "spell:needCasterTargetOrDirection(true)",
                "combat:addCondition(burn)",
                "combat:setParameter(COMBAT_PARAM_CREATEITEM, 42)",
                "spell:isSelfTarget(true)",
                "spell:needTarget(false)",
            ] {
                assert!(!direct(extra), "{kind}: {extra}");
            }
        }
    }

    #[test]
    fn an_area_field_or_condition_is_never_a_single_hit_even_with_a_target() {
        for effect in [
            "combat:setArea(createCombatArea(AREA_CIRCLE3X3))",
            "combat:setParameter(COMBAT_PARAM_CREATEITEM, 42)",
            "combat:addCondition(burn)",
        ] {
            let script = format!(
                r#"combat:setParameter(COMBAT_PARAM_TYPE, COMBAT_FIREDAMAGE)
{effect}
local rune = Spell("rune")
rune:group("attack")
rune:needTarget(true)
rune:register()"#
            );
            assert!(!parse_all(&script)[0].strikes_one());
        }
    }

    #[test]
    fn only_a_heal_for_one_named_player_is_for_a_friend() {
        let script = LIGHT_HEALING.replace("isSelfTarget", "hasPlayerNameParam");
        assert!(parse_all(&script)[0].heals_a_friend());
        assert!(!parse_all(&script.replace("hasPlayerNameParam", "hasParams"))[0].heals_a_friend());
        assert!(!parse_all(&script.replace("COMBAT_HEALING", "COMBAT_FIRE"))[0].heals_a_friend());
        assert!(!parse_all(&format!("{script}\ncombat:setArea(area)"))[0].heals_a_friend());
    }

    #[test]
    fn tells_runes_monster_spells_and_spells_for_others_apart() {
        let source = r####"
local rune = Spell("rune")
rune:group("healing")
rune:name("Intense Healing Rune")
rune:runeId(3152)
rune:isAggressive(false)
rune:register()

local spell = Spell("instant")
spell:name("heal friend")
spell:words("exura sio")
spell:group("healing")
spell:isAggressive(false)
spell:hasPlayerNameParam(true)
spell:register()

local spell = Spell("instant")
spell:name("a monster's bite")
spell:words("###123")
spell:needLearn(true)
spell:register()

local unfinished = Spell("instant")
unfinished:name("never registered")
"####;
        let spells = parse_all(source);
        assert_eq!(spells.len(), 3, "{spells:#?}");
        assert!(spells[0].rune && !spells[0].castable_by("druid", 100));
        assert!(spells[1].castable_by("druid", 100) && !spells[1].heals_the_caster(), "it heals someone else");
        assert!(!spells[2].castable_by("druid", 100) && spells[2].aggressive);
    }
}
