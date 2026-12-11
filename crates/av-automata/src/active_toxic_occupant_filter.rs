//! ActiveToxicOccupantFilter: port of the original game module (sheet R3-O0-07).

use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

/// Occupant type identifier of the toxic occupant. Equivalent to the signed value -1409708876.
pub const TYPE_TOXIC_OCCUPANT: u32 = 0xabf98cb4;

/// Has no destructor logic: the body is empty and no `Drop` is implemented.
pub struct ActiveToxicOccupantFilter {
    /// The base occupant filter that this filter extends.
    pub base: OccupantFilter,
}

impl ActiveToxicOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

::av_lib::occupant_filter_com!(ActiveToxicOccupantFilter, unknown);

impl OccupantFilterInterface for ActiveToxicOccupantFilter {
    /// Checks whether the occupant's type is the toxic occupant type, by calling its `get_type` accessor. There is no null check.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        occupant.expect("cISC4Occupant*").get_type() == TYPE_TOXIC_OCCUPANT
    }
    framework::delegate! { to self.base;
        /// The base's IsOccupantTypeIncluded (true).
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        /// The base's IsPropertyHolderIncluded (true).
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}
