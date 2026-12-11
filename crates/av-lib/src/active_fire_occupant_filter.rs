//! Filter that selects only active fire occupants. Both the fire crews and planes (av_automata) and the fire disaster (av_disasters) use it.

use std::rc::Rc;

use av_iface::*;

use crate::occupant_filter::OccupantFilter;

/// Occupant type ID that identifies fire occupants.
pub const TYPE_FIRE_OCCUPANT: u32 = 0x69d25c5f;

/// Filter that extends the base occupant filter with its own inclusion test.
/// Dropping it needs no extra cleanup beyond the base filter's.
pub struct ActiveFireOccupantFilter {
    pub base: OccupantFilter,
}

impl ActiveFireOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

impl Object for ActiveFireOccupantFilter {
    // Exposes the serializable, unknown and occupant-filter interfaces, inherited from the base filter.
    // Release uses the default Object behaviour and does no extra work.
    framework::interfaces! { ActiveFireOccupantFilter {
        dyn Serializable,
        dyn Object,
        dyn OccupantFilterInterface,
    } }
}

impl Serializable for ActiveFireOccupantFilter {
    framework::delegate! { to self.base;
        /// Writing is inherited from the base occupant filter.
        fn write(&self, ostream: &dyn OStream) -> bool;
        /// Reading is inherited from the base occupant filter.
        fn read(&self, istream: &dyn IStream) -> bool;
        /// Class ID is inherited from the base occupant filter: 0xa9c74dc9.
        fn get_gzclsid(&self) -> u32;
    }
}

impl OccupantFilterInterface for ActiveFireOccupantFilter {
    /// Includes only fire occupants. The occupant's type must be the fire occupant type, and it must expose the fire occupant interface with a target.
    /// The fire occupant interface reference is released after the check.
    /// The occupant is dereferenced without a null check.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let a2 = occupant.expect("cISC4Occupant*");
        if a2.get_type() != TYPE_FIRE_OCCUPANT {
            return false;
        }
        let Some(l24) = a2.as_fire_occupant() else {
            return false;
        };
        // The interface lookup's AddRef and the Release after GetTarget cancel (the Rc's drop).
        l24.get_target().is_some()
    }
    framework::delegate! { to self.base;
        /// The base's IsOccupantTypeIncluded (true).
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        /// The base's IsPropertyHolderIncluded (true).
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use av_testkit::original;
    use framework::object::RoleLookup as _;

    /// Answers queries for the serializable, unknown and occupant-filter interfaces and no others. Writing, reading and class ID come from the base filter.
    /// Querying for the serializable interface must succeed, since fire crews hold the filter as an occupant filter and it must be savable.
    #[test]
    fn answers_cigzserializable_like_its_base() {
        let qi = original!(
            "cSC4OccupantFilter::InterfaceLookup",
            "cIGZSerializable 0xe4fda3d4 is the first IID the inherited InterfaceLookup answers"
        );
        let f = ActiveFireOccupantFilter::new();
        let s = f.role::<dyn Serializable>().unwrap_or_else(|| panic!("{qi}"));
        assert_eq!(Rc::as_ptr(&s).cast::<u8>(), Rc::as_ptr(&f).cast::<u8>(), "{qi}: one object");
        assert_eq!(s.get_gzclsid(), 0xa9c7_4dc9, "{qi}: the base's GetGZCLSID");
        assert!(f.role::<dyn Object>().is_some(), "{qi}");
        assert!(f.role::<dyn OccupantFilterInterface>().is_some(), "{qi}");
        assert!(f.role::<dyn FireOccupantInterface>().is_none(), "{qi}: nothing else");
    }
}
