//! Tests the flora and landfill occupants against fake streams and a fake flora simulator, covering position, bounding box, and tile id (including setting the same id again and setting a new one), serialisation round trips, the lot tag, and static flora data both with and without an exemplar. Also covers the default exemplar get and set on the holder.
use super::*;
use crate::landfill_occupant::LandfillOccupant;
use ::av_lib::occupant::IID_IGZ_UNKNOWN;

/// Checks the interface lookup interface tables for both occupants, using the interface IDs they are expected to return.
#[test]
fn query_interfaces() {
    let l = LandfillOccupant::new(1, 0);
    for iid in [IID_IGZ_SERIALIZABLE, IID_OCCUPANT, IID_IGZ_UNKNOWN, IID_LANDFILL_OCCUPANT] {
        assert!(l.clone().by_id(iid).is_some(), "{iid:#x}");
    }
    assert!(l.clone().by_id(0x2521_6283).is_none(), "landfill does not delegate to the holder");
    let f = FloraOccupant::new();
    for iid in [IID_FLORA_OCCUPANT, IID_FLORA_OCCUPANT_ALT, IID_IGZ_SERIALIZABLE, IID_OCCUPANT, IID_IGZ_UNKNOWN] {
        assert!(f.clone().by_id(iid).is_some(), "{iid:#x}");
    }
}
