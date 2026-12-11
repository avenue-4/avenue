//! Occupant types, groups and small helpers that the city's own filters use: the traffic network map, the demolition filter, and the city detail manager's lot walk.
//! They live here rather than in avenue because the view input controls sit above the city. `view_input_control_query` re-exports this module.

use av_iface::*;
use std::rc::Rc;

pub use ::av_lib::occupant_filter::OccupantFilter;

/// Network occupant type, compared with the occupant's `get_type` result.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772bf98;
/// Prop occupant type.
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823821e;
/// Building occupant type.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;
/// Flora occupant type.
pub const OCCUPANT_TYPE_FLORA: u32 = 0x2890d4de;
/// The other two occupant types handled by the hover check.
pub const OCCUPANT_TYPE_6A11BD2B: u32 = 0x6a11bd2b;
pub const OCCUPANT_TYPE_74758926: u32 = 0x74758926;
/// Occupant types that count as automatons for the automaton occupant filter.
pub const OCCUPANT_TYPE_AUTOMATON_A: u32 = 0xc7cc75f1;
pub const OCCUPANT_TYPE_AUTOMATON_B: u32 = 0x496e5783;
/// The interface lookup of the occupant that yields the NetworkOccupantInterface (NetworkOccupant).
pub const IID_NETWORK_OCCUPANT: u32 = ::av_lib::occupant_filter::IID_C_NETWORK_OCCUPANT;
/// Occupant groups of the traffic lights.
pub const GROUP_STOPLIGHT_A: u32 = 0x5002;
pub const GROUP_STOPLIGHT_B: u32 = 0x5003;
/// Properties tested with `has_property` on the property holder.
pub const PROP_QUERIABLE_HOVER: u32 = 0x8a416a99;
pub const PROP_NOT_QUERIABLE: u32 = 0xcaa9ab92;
/// Network types of the traffic query occupant filter, in the order the original tests them.
pub const TRAFFIC_QUERY_NETWORK_TYPES: [u32; 11] = [0, 1, 2, 3, 6, 7, 8, 9, 12, 10, 11];

pub fn occ_ref(o: Option<&Rc<dyn OccupantInterface>>) -> &Rc<dyn OccupantInterface> {
    o.expect("cISC4Occupant* null (the original dereferences without testing)")
}

/// `occ->the interface lookup (0xa821ef94, &net)`.
pub fn qi_network(occ: &dyn OccupantInterface) -> Option<Rc<dyn NetworkOccupantInterface>> {
    occ.as_network_occupant()
}

/// A stoplight prop is included when its group is 0x5002 or 0x5003. The stoplight prop occupant filter and the prop filter both apply this rule.
pub fn stoplight_prop_included(occ: &dyn OccupantInterface) -> bool {
    if occ.get_type() != OCCUPANT_TYPE_PROP {
        return false;
    }
    occ.is_occupant_group(GROUP_STOPLIGHT_A) || occ.is_occupant_group(GROUP_STOPLIGHT_B)
}

/// The loop over the safe lot iterator returned by `get_safe_lot_iterator` in
/// CalculateTripVolumeFromTrafficPaths(GridRect) and `ShowAllRoutesThatIntersectCityRect`: while
/// the current node is not the list's end, advance to the next node and only then visit that node's
/// lot (a Remove of a lot during the visit moves the iterator, as in the safe list).
/// The original does not release the iterator (it stays in the list of iterators forever);
/// the port takes it out of that list at the end, so it does not grow on every call. Unlike the
/// original game, this only affects memory use.
/// The iterator is the safe list iterator of av_iface (`safe_list`): `next_value`
/// advances before returning the lot, and Release takes it out of the list's iterator list.
pub fn walk_safe_lots(lm: &dyn LotManager, mut f: impl FnMut(Rc<dyn LotInterface>)) {
    let it = lm.get_safe_lot_iterator();
    while let Some(lot) = it.next_value() {
        f(lot.0);
    }
    it.release();
}
