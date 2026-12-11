//! Contract tests of the power line occupant, through the test facade only (docs/CONTRACT-TESTS.md).

use av_testkit::api::*;
use av_testkit::original;

/// PowerLineOccupant's CLSID (COMDirector table).
const CLSID_POWER_LINE_OCCUPANT: u32 = 0xc9c0_5c5d;

/// `SetPosition` stores the three floats as given and derives the cell from x and z times 1/16, truncated toward zero (not floored): x = -8 is cell 0, x = -24 is cell -1 (`GetCell` returns it as an unsigned value, 0xffffffff). y does not affect the cell. `GetBoundingBox` returns the position as both corners.
/// Why: the power network maps a line to its cell through `GetCell`; flooring would move a line placed just west or north of the origin (the map edge) into another cell.
#[test]
fn set_position_truncates_the_cell_toward_zero_and_the_box_is_the_point() {
    let trunc =
        original!("cSC4PowerLineOccupant::SetPosition", "the cell is cvttss2si(x * 0.0625): truncated toward zero");
    let cell =
        original!("cSC4PowerLineOccupant::GetCell", "GetCell answers the two cells stored by SetPosition as unsigned");
    let bbox = original!("cSC4PowerLineOccupant::GetBoundingBox", "both bounding box corners are the position");

    let w = World::builder().classes(av_networks::CLASSES).build();
    let line = w.create::<dyn PowerLineOccupantInterface>(CLSID_POWER_LINE_OCCUPANT).expect("cISC4PowerLineOccupant");
    let occ = w.role::<dyn OccupantInterface, _>(&line).expect("cISC4Occupant");

    let cell_of = |p: [f32; 3]| {
        occ.set_position(&p);
        let (mut x, mut z) = (0u32, 0u32);
        line.get_cell(&mut x, &mut z);
        (x, z)
    };
    assert_eq!(cell_of([100.0, 9999.0, 40.0]), (6, 2), "{trunc}");
    assert_eq!(cell_of([-8.0, 0.0, 1000.9]), (0, 62), "{trunc}");
    assert_eq!(cell_of([-24.0, 0.0, -0.5]), (u32::MAX, 0), "{cell}");

    let p = [-24.0, 3.5, -0.5];
    occ.set_position(&p);
    let mut got = [0.0f32; 3];
    occ.get_position(&mut got);
    assert_eq!(got, p, "{bbox}");
    let (mut lo, mut hi) = ([1.0f32; 3], [2.0f32; 3]);
    occ.get_bounding_box(&mut lo, &mut hi);
    assert_eq!((lo, hi), (p, p), "{bbox}");
}
