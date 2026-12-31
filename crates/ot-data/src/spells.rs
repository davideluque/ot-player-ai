//! The game's spoken spells and runes, who may cast them and what they cost.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spell {
    pub name: String,
    /// What a player says to cast it. Empty for runes and for monsters' spells.
    pub words: String,
    /// "healing", "attack", "support", ...
    pub group: String,
    pub level: u32,
    pub magic_level: u32,
    pub mana: u32,
    pub soul: u32,
    /// Lower-case vocation names. Empty: anyone.
    pub vocations: Vec<String>,
    /// Has to be bought from a teacher first.
    pub need_learn: bool,
    pub premium: bool,
    /// Works on the caster, with nothing to aim.
    pub self_target: bool,
    pub need_target: bool,
    /// Goes to the one creature its caster is attacking, up to `range` tiles off
    /// (0: the script does not say).
    pub at_the_target: bool,
    /// One immediate hit on a required target, with no fallback to a direction.
    pub direct_hit: bool,
    pub range: u32,
    /// Strikes everybody on the tiles right around its caster, and nobody else.
    pub around_the_caster: bool,
    /// Takes a name or more after the words.
    pub has_params: bool,
    /// Takes the name of one player.
    pub player_name: bool,
    pub aggressive: bool,
    pub cooldown_ms: u32,
    pub group_cooldown_ms: u32,
    pub rune: bool,
    pub rune_id: u16,
    pub far_use: bool,
    pub damage: String,
    /// Its script works a healing: the group alone also holds cures and blessings.
    pub restores_health: bool,
    /// The conditions it takes away, in lower case: "poison", "paralyze", ...
    pub cures: Vec<String>,
}

impl Spell {
    /// Whether a player of this vocation and level can simply say the words.
    pub fn castable_by(&self, vocation: &str, level: u32) -> bool {
        let vocation = vocation.to_lowercase();
        let said = !self.rune && !self.words.is_empty() && !self.words.starts_with('#');
        let allowed = self.vocations.is_empty() || self.vocations.contains(&vocation);
        said && !self.need_learn && allowed && level >= self.level
    }

    /// A spell that strikes the one creature its caster is fighting.
    pub fn strikes_one(&self) -> bool {
        self.group == "attack" && self.at_the_target && self.aggressive && !self.has_params
    }

    /// A spell that strikes whoever stands next to its caster.
    pub fn strikes_around(&self) -> bool {
        self.group == "attack" && self.around_the_caster && !self.at_the_target && self.aggressive && !self.has_params
    }

    /// A spell a player casts to get its own health back.
    pub fn heals_the_caster(&self) -> bool {
        let on_itself = self.self_target && !self.has_params && !self.need_target;
        self.group == "healing" && self.restores_health && on_itself && !self.aggressive
    }

    pub fn heals_a_friend(&self) -> bool {
        self.group == "healing"
            && self.restores_health
            && self.player_name
            && !self.self_target
            && !self.aggressive
            && !self.rune
    }
}

#[derive(Clone, Debug, Default)]
pub struct Spells {
    list: Vec<Spell>,
    pub runes: Vec<Spell>,
}

impl Spells {
    pub fn add(&mut self, spell: Spell) {
        if spell.rune {
            self.runes.push(spell);
        } else {
            self.list.push(spell);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Spell> {
        self.list.iter()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light_healing() -> Spell {
        Spell {
            name: "Light Healing".into(),
            words: "exura".into(),
            group: "healing".into(),
            level: 8,
            mana: 20,
            vocations: vec!["druid".into(), "elder druid".into(), "paladin".into()],
            self_target: true,
            restores_health: true,
            ..Spell::default()
        }
    }

    #[test]
    fn a_spell_is_cast_by_those_of_its_vocations_who_have_the_level() {
        let s = light_healing();
        assert!(s.castable_by("Druid", 8) && s.castable_by("elder druid", 50));
        assert!(!s.castable_by("druid", 7), "too low a level");
        assert!(!s.castable_by("knight", 100), "the wrong vocation");
        assert!(Spell { vocations: Vec::new(), ..light_healing() }.castable_by("knight", 8), "no list: anyone");
        assert!(!Spell { rune: true, ..light_healing() }.castable_by("druid", 100));
        assert!(!Spell { need_learn: true, ..light_healing() }.castable_by("druid", 100));
        assert!(!Spell { words: "###123".into(), ..light_healing() }.castable_by("druid", 100), "a monster's");
    }

    #[test]
    fn only_a_healing_of_the_caster_itself_heals_the_caster() {
        assert!(light_healing().heals_the_caster());
        assert!(!Spell { restores_health: false, ..light_healing() }.heals_the_caster(), "a cure");
        assert!(!Spell { has_params: true, ..light_healing() }.heals_the_caster(), "it heals someone else");
        assert!(!Spell { aggressive: true, ..light_healing() }.heals_the_caster());
        assert!(!Spell { group: "support".into(), ..light_healing() }.heals_the_caster());
    }
}
