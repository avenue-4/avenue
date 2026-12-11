//! Occupants carry a creation serial, so the sets and maps the game keys by occupant pointer can be
//! walked in creation order (owner decision, B0617 to B0619).
use super::*;

/// Behaviour: each occupant built takes a larger creation serial than every occupant built before
/// it, and the occupant interface answers its base's serial. Why: the game walks some occupant
/// sets in an order that follows heap addresses, which the port replaces with creation order; the
/// serial is what that order sorts by.
#[test]
fn later_occupants_have_larger_creation_serials() {
    let a = OccupantObject::new();
    let b = OccupantObject::new();
    let (sa, sb) = (OccupantInterface::creation_serial(&*a), OccupantInterface::creation_serial(&*b));
    assert!(sa > 0, "a built occupant has a serial");
    assert!(sb > sa, "{sb} after {sa}");
    assert_eq!(sa, a.occ.creation_serial());
}
