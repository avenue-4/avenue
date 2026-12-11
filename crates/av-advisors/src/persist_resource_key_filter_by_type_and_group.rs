//! `PersistResourceKeyFilterByTypeAndGroup`: port of the original game module (sheet R3-O0-02).

use av_api::*;

pub struct PersistResourceKeyFilterByTypeAndGroup {
    // The reference count of the base filter is not kept: it belongs to the base object
    // and has no side effect.
    /// Type the filter accepts.
    pub type_id: u32,
    /// Group the filter accepts.
    pub group_id: u32,
}

impl PersistResourceKeyFilterByTypeAndGroup {
    /// Rust-only helper: the fields the original's (inline) constructor fills.
    pub fn new(type_id: u32, group_id: u32) -> Self {
        Self { type_id, group_id }
    }

    /// A key is included when its type (at offset 0) equals this filter's type field at offset 0xc, and its group (at offset 4) equals this filter's group field at offset 0x10.
    pub fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        if key.type_id != self.type_id {
            return false;
        }
        key.group_id == self.group_id
    }
}

/// Nothing needs releasing; the filter holds no resources, so the default drop is sufficient.
impl Drop for PersistResourceKeyFilterByTypeAndGroup {
    fn drop(&mut self) {}
}

/// The filter is a plain value passed by reference from the caller's stack, so it has no reference-counted handle to return from interface queries and no caller queries it for other interfaces. Only the default Object behaviour applies.
impl Object for PersistResourceKeyFilterByTypeAndGroup {}

impl PersistResourceKeyFilter for PersistResourceKeyFilterByTypeAndGroup {
    /// Interface method 3: reports whether a key is included by this filter.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        PersistResourceKeyFilterByTypeAndGroup::is_key_included(self, key)
    }
}
