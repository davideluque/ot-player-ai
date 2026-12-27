//! What a bot calls somebody it knows: a friend, a regular hunting partner, a
//! rival, an enemy. It follows from the score between the two and from how often
//! they hunted together lately; where the lines are drawn stands in
//! `behavior/relations.toml`.
//!
//! None of this begins a fight by itself. A grudge keeps a bot away from somebody; what
//! it makes of it when they meet is in `quarrel`, and whom it may strike is the business
//! of `temperament` and `duel`.

/// What somebody is to the bot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tie {
    /// Nobody in particular.
    #[default]
    Stranger,
    Friend,
    /// They hunt together again and again.
    Partner,
    Rival,
    Enemy,
}

impl Tie {
    pub const NAMES: &'static str = "stranger, friend, partner, rival, enemy";

    pub fn name(self) -> &'static str {
        match self {
            Tie::Stranger => "stranger",
            Tie::Friend => "friend",
            Tie::Partner => "partner",
            Tie::Rival => "rival",
            Tie::Enemy => "enemy",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        let all = [Tie::Stranger, Tie::Friend, Tie::Partner, Tie::Rival, Tie::Enemy];
        all.into_iter().find(|tie| tie.name() == name)
    }

    /// The name, for those who are somebody to the bot.
    pub fn known(self) -> Option<&'static str> {
        (self != Tie::Stranger).then(|| self.name())
    }

    /// A friend or a regular partner.
    pub fn good(self) -> bool {
        matches!(self, Tie::Friend | Tie::Partner)
    }

    /// The bot holds something against them.
    pub fn grudge(self) -> bool {
        matches!(self, Tie::Rival | Tie::Enemy)
    }

    /// In a sentence: "a friend".
    pub fn in_words(self) -> &'static str {
        match self {
            Tie::Stranger => "nobody in particular",
            Tie::Friend => "a friend",
            Tie::Partner => "a regular hunting partner",
            Tie::Rival => "a rival",
            Tie::Enemy => "an enemy",
        }
    }
}

/// Where the lines are drawn, and what follows from it.
#[derive(Clone, Debug, PartialEq)]
pub struct RelationDefs {
    /// From this score on, somebody is a friend.
    pub friend: f64,
    /// At these scores or below, somebody is a rival, and an enemy.
    pub rival: f64,
    pub enemy: f64,
    /// Whoever it hunted with so many times within so many days is a partner.
    pub partner_hunts: u32,
    pub partner_days: f64,
    /// How likely the bot helps a friend it sees in trouble.
    pub help_friends: f64,
    /// How likely a bot looking for a place to stand in town goes and stands with one.
    pub stand_with_friends: f64,
    /// `None`: the bots give each other nothing.
    pub gifts: Option<super::gifts::GiftDefs>,
}

impl Default for RelationDefs {
    fn default() -> Self {
        Self {
            friend: 2.0,
            rival: -2.0,
            enemy: -6.0,
            partner_hunts: 3,
            partner_days: 14.0,
            help_friends: 0.95,
            stand_with_friends: 0.0,
            gifts: None,
        }
    }
}

impl RelationDefs {
    /// What somebody with this score is, with so many hunts together lately.
    pub fn tie(&self, score: f64, hunts: u32) -> Tie {
        if score <= self.enemy {
            Tie::Enemy
        } else if score <= self.rival {
            Tie::Rival
        } else if hunts >= self.partner_hunts && score > 0.0 {
            Tie::Partner
        } else if score >= self.friend {
            Tie::Friend
        } else {
            Tie::Stranger
        }
    }

    /// From when on, in seconds since 1970, a hunt together counts as lately.
    pub fn lately(&self, now: u64) -> u64 {
        now.saturating_sub((self.partner_days * 86_400.0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grudge_goes_before_everything_and_a_partner_before_a_friend() {
        let defs = RelationDefs::default();
        assert_eq!(defs.tie(0.0, 0), Tie::Stranger);
        assert_eq!(defs.tie(1.9, 2), Tie::Stranger);
        assert_eq!(defs.tie(2.0, 0), Tie::Friend);
        assert_eq!((defs.tie(1.5, 3), defs.tie(9.0, 3)), (Tie::Partner, Tie::Partner));
        // Whoever turned on the bot is no partner, however often they hunted.
        assert_eq!((defs.tie(-1.0, 9), defs.tie(-2.0, 9), defs.tie(-6.0, 9)), (Tie::Stranger, Tie::Rival, Tie::Enemy));
    }

    #[test]
    fn names_lead_back_to_what_they_name() {
        for name in Tie::NAMES.split(", ") {
            assert_eq!(Tie::parse(name).map(Tie::name), Some(name));
        }
        assert_eq!((Tie::parse("chum"), Tie::Stranger.known(), Tie::Rival.known()), (None, None, Some("rival")));
    }
}
