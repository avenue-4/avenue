//! Filter handed to the resource manager to list the keys of a single group.

use av_iface::PersistResourceKey;
use persist::resource::ResourceKeyFilter;

/// The value that persisted resource keys are filtered on.
#[derive(Debug, Default)]
pub struct PersistResourceKeyFilterByGroup {
    pub group: u32,
}

impl PersistResourceKeyFilterByGroup {
    pub fn new(group: u32) -> Self {
        PersistResourceKeyFilterByGroup { group }
    }
}

impl ResourceKeyFilter for PersistResourceKeyFilterByGroup {
    /// Includes a key only when its `group` matches the group this filter was built for.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        key.group_id == self.group
    }
}

// Nothing needs releasing beyond the struct's own drop; the filter holds no resources of its own.
