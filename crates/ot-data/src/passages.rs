//! Ways through things that the map alone shows as closed: ladders and grates
//! that take one to another floor when used, not when stepped on, and doors that
//! open for whoever uses them.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Passages {
    /// Used, these take one up a floor.
    pub up: Vec<u16>,
    /// Used, these take one down a floor.
    pub down: Vec<u16>,
    /// Closed doors that anyone can open.
    pub doors: Vec<u16>,
    /// The same doors standing open: anyone may close them again.
    pub open_doors: Vec<u16>,
}
