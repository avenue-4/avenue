//! Filter that accepts every lot configuration.
//! Its layout is 16 bytes: a vtable pointer and a reference count at offset 8.

use std::rc::Rc;

use av_iface::*;

/// The other interface ID that interface lookup accepts, alongside the filter's own interface: the base Object interface.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;

/// The reference count is not behaviour here: the trait defaults apply.
pub struct LotConfigurationFilter {
    /// The reference count, following the usual pattern, kept because the differential tests
    /// recorded from the original read it; releasing it has no side effect.
    pub ref_count: framework::refcount::RefCount,
}

impl LotConfigurationFilter {
    /// Creates the filter with its reference count set to zero.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { ref_count: framework::refcount::RefCount::new(0) })
    }
}

// Dropping the filter has nothing to clean up; it owns no resources.

impl Object for LotConfigurationFilter {
    // `query_interface` answers the Object and LotConfigurationFilterInterface interface IDs with this object, adding a reference. Any other ID is rejected.
    // `AddRef` increments the count at offset 8.
    // `Release` frees the object once the count falls below 2; here the Rc's drop handles that.
    framework::interfaces! { LotConfigurationFilter {
        dyn Object,
        dyn LotConfigurationFilterInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.ref_count.add_ref(),
            framework::refcount::Op::Release => self.ref_count.release(|| ()),
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl LotConfigurationFilterInterface for LotConfigurationFilter {
    /// Accepts every lot configuration: always returns `true`.
    fn is_lot_configuration_included(&self, _a0: Option<&Rc<dyn LotConfigurationInterface>>) -> bool {
        true
    }
}
