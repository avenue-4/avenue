//! A filter that matches resource keys by one fixed type ID and one fixed group ID. It is a refcounted object with an embedded key-filter subobject, and the type and group are stored as two plain words.
//! Slot 3 (`IsKeyIncluded`) is the inherent method below, reachable through both `PersistResourceKeyFilter` and `persist::ResourceKeyFilter`.

use std::rc::Rc;

use av_iface::*;

/// IID of the persist resource key filter interface (0x8865cd89):
/// the interface answers it with this object.
pub const IID_IGZ_PERSIST_RESOURCE_KEY_FILTER: u32 = 0x8865cd89;

pub struct ResFilterFixedGroupAndTypeId {
    // The reference count is not kept here (see the Object impl).
    /// The key's type must equal it.
    type_id: u32,
    /// The key's group must equal it.
    group_id: u32,
}

impl ResFilterFixedGroupAndTypeId {
    /// Creates the filter with a starting reference count of 0, storing the given type and group IDs.
    pub fn new(type_id: u32, group_id: u32) -> Rc<Self> {
        Rc::new(Self { type_id, group_id })
    }

    /// A key is included only when its type equals the stored type and its group equals the stored group.
    pub fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        if key.type_id != self.type_id {
            return false;
        }
        key.group_id == self.group_id
    }
}

// Nothing needs releasing; the Rust struct's `Drop` handles teardown.

impl Object for ResFilterFixedGroupAndTypeId {
    // Resolves the key-filter interface to the embedded subobject. Any other interface request is passed to the base unknown implementation.
    // Reference counting (`AddRef` and `Release`) uses the base defaults with no extra side effects.
    framework::interfaces! { ResFilterFixedGroupAndTypeId {
        dyn PersistResourceKeyFilter,
        dyn Object,
    } }
}

impl PersistResourceKeyFilter for ResFilterFixedGroupAndTypeId {
    /// Third method of the key-filter interface; forwards to `is_key_included`.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        ResFilterFixedGroupAndTypeId::is_key_included(self, key)
    }
}

impl persist::ResourceKeyFilter for ResFilterFixedGroupAndTypeId {
    /// Third method of the key-filter interface; forwards to `is_key_included`.
    fn is_key_included(&self, key: &PersistResourceKey) -> bool {
        ResFilterFixedGroupAndTypeId::is_key_included(self, key)
    }
}
