//! Port of the original game (sheet R2-O0-07).
//! Everything but network occupants.

use std::rc::Rc;

use av_iface::*;

/// `(anonymous namespace)::cDestroyBuildingFilter`.
pub struct DestroyBuildingFilter {
    // The counted object's count is not kept: releasing it has no side effect.
}

impl DestroyBuildingFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(DestroyBuildingFilter {})
    }
}

impl Drop for DestroyBuildingFilter {
    /// Nothing is owned by this filter, so dropping it only tears down the base COM object.
    fn drop(&mut self) {}
}

impl Object for DestroyBuildingFilter {
    // Interface queries are delegated to the base unknown object, which answers only interface ID 1.
    // AddRef and Release use the base defaults.
    framework::interfaces! { DestroyBuildingFilter {
        dyn Object,
    } }
}

impl OccupantFilterInterface for DestroyBuildingFilter {
    /// Includes every occupant unless it also implements the network occupant interface (IID 0xa821ef94).
    fn is_occupant_included(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        occ.is_none_or(|o| o.as_network_occupant().is_none())
    }

    /// Always false: no occupant type is included.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        false
    }

    /// Always false: no property holder is included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}
