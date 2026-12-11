//! Tests of the landfill developer's own state: capacity totals, usage clamp, zone lookup by cell,
//! the saved header and the identifiers it reports. Nothing here needs the city or its simulators.
use super::*;
use crate::landfill_zone::ZoneCell;
use crate::landfill_zone::tests_support::{MemStream, region, zone_with_heaps};

fn zone(r: &CellRegion<i32>, connected: bool, fill: &[(u32, u32)]) -> ZoneRef {
    let mut z = zone_with_heaps(r, fill);
    z.connected = connected;
    Rc::new(ZoneCell::new(z))
}

/// Behaviour: the developer reports the landfill simulator type.
/// Why: the original returns the constant 708415190 (0x2a398ed6) for `GetSimulatorType`.
#[test]
fn simulator_type_is_the_landfill_constant() {
    let d = LandfillDeveloper::new();
    assert_eq!(d.get_simulator_type(), 708_415_190);
}

/// Behaviour: the developer reports its class id.
/// Why: the original's `GetCLSID` returns -368454482, which is 0xea09d4ae.
#[test]
fn class_id_is_the_landfill_developer_id() {
    let d = LandfillDeveloper::new();
    assert_eq!(LandfillDeveloperInterface::get_gzclsid(&*d), -368_454_482);
    assert_eq!(CLSID_LANDFILL_DEVELOPER, 0xea09_d4ae);
}

/// Behaviour: the maintenance cost is whatever was last stored.
/// Why: the original's getter returns the field and computes nothing.
#[test]
fn maintenance_costs_returns_the_stored_figure() {
    let d = LandfillDeveloper::new();
    assert_eq!(d.get_maintenance_costs(), 0);
    d.put_maintenance_costs(12_345);
    assert_eq!(d.get_maintenance_costs(), 12_345);
}

/// Behaviour: usage reports the stored total and used amounts.
/// Why: the original copies the two stored capacity numbers out.
#[test]
fn usage_reports_stored_numbers() {
    let d = LandfillDeveloper::new();
    d.put_total_capacity(1000);
    d.put_used_capacity(400);
    let (mut used, mut total) = (0, 0);
    d.get_landfill_usage(&mut used, &mut total);
    assert_eq!((used, total), (400, 1000));
}

/// Behaviour: used garbage is never reported above the total capacity.
/// Why: the original clamps the used number to the total with an unsigned compare.
#[test]
fn usage_is_clamped_to_total() {
    let d = LandfillDeveloper::new();
    d.put_total_capacity(300);
    d.put_used_capacity(900);
    let (mut used, mut total) = (0, 0);
    d.get_landfill_usage(&mut used, &mut total);
    assert_eq!((used, total), (300, 300));
}

/// Behaviour: an empty developer reports zero usage.
/// Why: both stored numbers start at 0.
#[test]
fn usage_of_new_developer_is_zero() {
    let d = LandfillDeveloper::new();
    let (mut used, mut total) = (5, 5);
    d.get_landfill_usage(&mut used, &mut total);
    assert_eq!((used, total), (0, 0));
}

/// Behaviour: capacity totals add up the used and total garbage of connected zones only.
/// Why: the original skips the capacity of a zone whose connected flag is clear.
#[test]
fn capacity_values_sum_connected_zones_only() {
    let d = LandfillDeveloper::new();
    let r = region(0, 0, 2, 2, &[]);
    d.zones.borrow_mut().push(zone(&r, true, &[(100, 40)]));
    d.zones.borrow_mut().push(zone(&r, false, &[(900, 800)]));
    let r2 = region(10, 10, 12, 11, &[]);
    d.zones.borrow_mut().push(zone(&r2, true, &[(50, 5), (50, 10)]));
    d.update_capacity_values();
    assert_eq!(d.total_capacity(), 200);
    assert_eq!(d.used_capacity(), 55);
}

/// Behaviour: recomputing the totals starts from zero each time.
/// Why: the original clears both sums before looping over the zones.
#[test]
fn capacity_values_are_recomputed_not_accumulated() {
    let d = LandfillDeveloper::new();
    d.zones.borrow_mut().push(zone(&region(0, 0, 2, 2, &[]), true, &[(100, 40)]));
    d.update_capacity_values();
    d.update_capacity_values();
    assert_eq!(d.total_capacity(), 100);
    assert_eq!(d.used_capacity(), 40);
}

/// Behaviour: with no zones the totals are zero.
/// Why: nothing is added to the cleared sums.
#[test]
fn capacity_values_without_zones_are_zero() {
    let d = LandfillDeveloper::new();
    d.put_total_capacity(9);
    d.put_used_capacity(9);
    d.update_capacity_values();
    assert_eq!((d.total_capacity(), d.used_capacity()), (0, 0));
}

/// Behaviour: the totals stop at the largest 32-bit number instead of wrapping.
/// Why: the original replaces a sum that overflowed with 0xffffffff.
#[test]
fn capacity_values_saturate() {
    let d = LandfillDeveloper::new();
    let r = region(0, 0, 2, 2, &[]);
    d.zones.borrow_mut().push(zone(&r, true, &[(2_000_000_000, 1_900_000_000)]));
    d.zones.borrow_mut().push(zone(&r, true, &[(2_000_000_000, 1_900_000_000)]));
    d.zones.borrow_mut().push(zone(&r, true, &[(2_000_000_000, 1_900_000_000)]));
    d.update_capacity_values();
    assert_eq!(d.total_capacity(), u32::MAX);
    assert_eq!(d.used_capacity(), u32::MAX);
}

/// Behaviour: looking up a cell finds the zone whose rectangle holds it.
/// Why: the original tests x1 <= x < x2 and y1 <= z < y2 on each zone's rectangle.
#[test]
fn zone_lookup_uses_half_open_bounds() {
    let d = LandfillDeveloper::new();
    let z = zone(&region(10, 20, 14, 24, &[]), true, &[]);
    d.zones.borrow_mut().push(z.clone());
    assert!(d.get_landfill_zone_from_cell(10, 20).is_some());
    assert!(d.get_landfill_zone_from_cell(13, 23).is_some());
    assert!(d.get_landfill_zone_from_cell(14, 22).is_none());
    assert!(d.get_landfill_zone_from_cell(12, 24).is_none());
    assert!(d.get_landfill_zone_from_cell(9, 22).is_none());
    assert!(d.get_landfill_zone_from_cell(12, 19).is_none());
}

/// Behaviour: the lookup returns the first zone in list order when two rectangles hold the cell.
/// Why: the original walks the list from the front and returns the first hit.
#[test]
fn zone_lookup_returns_first_match() {
    let d = LandfillDeveloper::new();
    let a = zone(&region(0, 0, 10, 10, &[]), true, &[]);
    let b = zone(&region(0, 0, 10, 10, &[]), true, &[]);
    d.zones.borrow_mut().push(a.clone());
    d.zones.borrow_mut().push(b);
    let found = d.get_landfill_zone_from_cell(5, 5).unwrap();
    assert!(std::ptr::eq(Rc::as_ptr(&found).cast::<u8>(), Rc::as_ptr(&a).cast::<u8>()));
}

/// Behaviour: with no zones the lookup finds nothing.
/// Why: the original's loop ends at once and returns null.
#[test]
fn zone_lookup_on_empty_list_is_none() {
    let d = LandfillDeveloper::new();
    assert!(d.get_landfill_zone_from_cell(0, 0).is_none());
}

/// Behaviour: an empty developer saves version 3 and a zone count of 0.
/// Why: the original writes a 16-bit version 3, then the 32-bit number of zones, then each zone.
#[test]
fn write_of_empty_developer_is_header_only() {
    let d = LandfillDeveloper::new();
    let s = MemStream::default();
    assert!(Serializable::write(&*d, &s));
    let mut expect = 3u16.to_le_bytes().to_vec();
    expect.extend_from_slice(&0i32.to_le_bytes());
    assert_eq!(s.bytes(), expect);
}

/// Behaviour: reading a save with another version fails, but the developer still counts as loaded from a save.
/// Why: the original sets its "from file" flag before it checks the version.
#[test]
fn read_wrong_version_fails_and_marks_loaded() {
    let d = LandfillDeveloper::new();
    let s = MemStream::default();
    av_testkit::api::OStream::set_uint16(&s, 2);
    av_testkit::api::OStream::set_sint32(&s, 0);
    assert!(!Serializable::read(&*d, &s));
    assert!(d.loaded_from_save());
    assert_eq!(s.pos.get(), 2);
}

/// Behaviour: reading a version 3 save with no zones empties the zone list.
/// Why: the original clears its list after reading the count, then reads that many zones.
#[test]
fn read_version_three_replaces_the_zone_list() {
    let d = LandfillDeveloper::new();
    d.zones.borrow_mut().push(zone(&region(0, 0, 2, 2, &[]), true, &[]));
    let s = MemStream::default();
    av_testkit::api::OStream::set_uint16(&s, 3);
    av_testkit::api::OStream::set_sint32(&s, 0);
    assert!(Serializable::read(&*d, &s));
    assert!(d.zones.borrow().is_empty());
    assert!(d.loaded_from_save());
}

/// Behaviour: reading from an empty stream fails.
/// Why: the version cannot be read, so it stays 0 and is not 3.
#[test]
fn read_empty_stream_fails() {
    let d = LandfillDeveloper::new();
    let s = MemStream::with_bytes(&[]);
    assert!(!Serializable::read(&*d, &s));
}

/// Behaviour: a new developer is not initialized and owns no zones.
/// Why: the class factory zeroes every field.
#[test]
fn new_developer_is_blank() {
    let d = LandfillDeveloper::new();
    assert!(!d.initialized());
    assert!(!d.loaded_from_save());
    assert!(d.zones.borrow().is_empty());
    assert_eq!((d.total_capacity(), d.used_capacity(), d.maintenance_costs()), (0, 0, 0));
}
