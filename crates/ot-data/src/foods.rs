//! What can be eaten.

/// One food: the item, and how filling it is (the server feeds a player twelve
/// seconds for every point).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Food {
    pub item: u16,
    pub filling: u32,
}
