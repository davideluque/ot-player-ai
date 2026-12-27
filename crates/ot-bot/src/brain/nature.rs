//! What one bot does sooner and another later, by its character: when it sees that
//! somebody needs help, how long it lets a warning work, how fast it is gone when it was
//! asked to leave. In the middle of each stands what is usual.

/// Below which share of their health a bot sees that somebody is in trouble, or that a
/// friend needs a potion: the sociable have an eye on others, the rest notice late.
/// `usual` is the share for one in between.
pub fn sees_need_below(usual: f64, social: f64) -> f64 {
    (usual * between(0.7, 1.3, social)).min(usual.max(0.95))
}

/// How long a warning is given to work, in seconds.
pub fn warning_seconds(patient: f64) -> f64 {
    between(3.0, 9.0, patient)
}

/// Asked to leave a hunting place, it has this long for its fight and its loot. Then it
/// goes, whatever is still at it. The lazy take their time.
pub fn goes_within_seconds(lazy: f64) -> f64 {
    between(16.0, 44.0, lazy)
}

/// How long a bot goes on with something that gets it nowhere, whatever the reason.
pub fn gives_up_seconds(patient: f64) -> f64 {
    between(160.0, 300.0, patient)
}

fn between(least: f64, most: f64, trait_: f64) -> f64 {
    least + (most - least) * trait_.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_has_a_measure_of_their_own_around_what_is_usual() {
        assert!((sees_need_below(0.4, 0.5) - 0.4).abs() < 1e-9);
        assert!(sees_need_below(0.4, 0.1) < 0.33 && sees_need_below(0.4, 0.9) > 0.47);
        assert!(sees_need_below(0.9, 1.0) < 1.0, "nobody needs help in full health");
        assert_eq!(sees_need_below(1.0, 0.5), 1.0, "what the files say holds for one in between");
        assert_eq!((warning_seconds(0.0), warning_seconds(0.5), warning_seconds(1.0)), (3.0, 6.0, 9.0));
        assert_eq!((goes_within_seconds(0.0), goes_within_seconds(0.5)), (16.0, 30.0));
        assert_eq!((gives_up_seconds(0.0), gives_up_seconds(1.0)), (160.0, 300.0));
        assert_eq!(goes_within_seconds(7.0), 44.0, "whatever the file says");
    }
}
