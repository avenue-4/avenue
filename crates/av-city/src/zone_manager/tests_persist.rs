//! The saved form of the zone manager: byte layout, round trip, version check and the two maps.
use super::*;
use av_testkit::RamSegment;

fn save(m: &ZoneManager) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(m, 1, 2, 3));
    seg.record(1, 2, 3).unwrap()
}

fn load(m: &ZoneManager, bytes: Vec<u8>) -> bool {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    seg.read(m, 1, 2, 3)
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

/// Size of what a manager with no grid and no services writes besides the null markers: version,
/// three count tables, four ints, two size tables, two cost tables, two id tables, alpha, two map counts.
const FIXED: usize = 2 + 192 + 16 + 128 + 256 + 128 + 1 + 8;

/// Length of the marker the stream writes for an absent object (the grid and the five services).
fn marker_len(empty_save: &[u8]) -> usize {
    assert_eq!((empty_save.len() - FIXED) % 6, 0);
    (empty_save.len() - FIXED) / 6
}

/// Behaviour: the save holds the version, the grid, the three count tables, the four integers, the size tables, the cost tables, the texture and colour tables, the alpha, then the two maps. Why: Write emits them in exactly this order, with the costs as 64-bit values and the maps as a count and (zone, result, value) entries.
#[test]
fn save_layout_follows_the_original_order() {
    let m = ZoneManager::new();
    let base = 2 + marker_len(&save(&m));
    m.zone_counts.borrow_mut()[3] = 33;
    m.undeveloped_counts.borrow_mut()[5] = 55;
    m.total_counts.borrow_mut()[15] = 150;
    m.set_s_undeveloped_tile_count(7);
    m.set_s_abandoned_tile_count(9);
    m.min_zone_size.borrow_mut()[1] = -2;
    m.max_zone_size.borrow_mut()[2] = 22;
    m.zoning_cost.borrow_mut()[4] = 1 << 40;
    m.dezoning_cost.borrow_mut()[0] = -5;
    m.zone_textures.borrow_mut()[7] = 0xdead_beef;
    m.zone_drag_colors.borrow_mut()[8] = 0x00ff_00ff;
    m.set_s_zone_display_alpha(0x80);
    m.development_failures.borrow_mut().insert(ZoneDevelopmentResult { zone: 3, result: 2 }, 5);
    let b = save(&m);
    assert_eq!(b[..2], 1u16.to_le_bytes());
    assert_eq!(u32_at(&b, base + 4 * 3), 33);
    assert_eq!(u32_at(&b, base + 64 + 4 * 5), 55);
    assert_eq!(u32_at(&b, base + 128 + 4 * 15), 150);
    assert_eq!(u32_at(&b, base + 192), 7);
    assert_eq!(u32_at(&b, base + 200), 9);
    assert_eq!(u32_at(&b, base + 208 + 4).cast_signed(), -2);
    assert_eq!(u32_at(&b, base + 272 + 8), 22);
    assert_eq!(b[base + 336 + 32..base + 336 + 40], (1i64 << 40).to_le_bytes());
    assert_eq!(b[base + 464..base + 472], (-5i64).to_le_bytes());
    assert_eq!(u32_at(&b, base + 592 + 28), 0xdead_beef);
    assert_eq!(u32_at(&b, base + 656 + 32), 0x00ff_00ff);
    assert_eq!(b[base + 720], 0x80);
    assert_eq!(u32_at(&b, base + 721), 1);
    assert_eq!(b[base + 725..base + 727], [3, 2]);
    assert_eq!(u32_at(&b, base + 727), 5);
    assert_eq!(u32_at(&b, base + 731), 0);
}

/// Behaviour: a saved manager loads back with the same tables, counts, alpha and maps and saves to the same bytes. Why: Read is the inverse of Write.
#[test]
fn round_trip_keeps_the_state() {
    let a = ZoneManager::new();
    *a.zone_counts.borrow_mut() = std::array::from_fn(|i| i32::try_from(i).unwrap() * 3);
    *a.undeveloped_counts.borrow_mut() = std::array::from_fn(|i| 1000 - i32::try_from(i).unwrap());
    a.set_s_undeveloped_tile_count(321);
    a.set_s_abandoned_tile_count(-4);
    *a.zoning_cost.borrow_mut() = std::array::from_fn(|i| i64::try_from(i).unwrap() << 33);
    a.set_s_zone_display_alpha(99);
    a.development_failures.borrow_mut().insert(ZoneDevelopmentResult { zone: 1, result: 2 }, 3);
    a.development_failures.borrow_mut().insert(ZoneDevelopmentResult { zone: -1, result: 18 }, 4);
    a.development_results2.borrow_mut().insert(ZoneDevelopmentResult { zone: 9, result: 0 }, 8);
    let bytes = save(&a);
    let b = ZoneManager::new();
    assert!(load(&b, bytes.clone()));
    assert_eq!(*b.zone_counts.borrow(), *a.zone_counts.borrow());
    assert_eq!(*b.undeveloped_counts.borrow(), *a.undeveloped_counts.borrow());
    assert_eq!(b.get_undeveloped_tile_count(), 321);
    assert_eq!(b.get_abandoned_tile_count(), -4);
    assert_eq!(*b.zoning_cost.borrow(), *a.zoning_cost.borrow());
    assert_eq!(b.get_zone_display_alpha(), 99);
    assert_eq!(*b.development_failures.borrow(), *a.development_failures.borrow());
    assert_eq!(*b.development_results2.borrow(), *a.development_results2.borrow());
    assert_eq!(save(&b), bytes);
}

/// Behaviour: loading marks the manager as loaded, so a later Init keeps the loaded counts. Why: Read sets the loaded flag first thing.
#[test]
fn read_marks_the_manager_as_loaded() {
    let a = ZoneManager::new();
    let b = ZoneManager::new();
    assert!(!b.s_loaded());
    assert!(load(&b, save(&a)));
    assert!(b.s_loaded());
}

/// Behaviour: a save of another format version is refused and nothing is read. Why: Read returns false unless the 16-bit version is 1 (after setting the loaded flag).
#[test]
fn read_refuses_another_version() {
    let a = ZoneManager::new();
    a.zone_counts.borrow_mut()[0] = 5;
    let mut bytes = save(&a);
    bytes[..2].copy_from_slice(&2u16.to_le_bytes());
    let b = ZoneManager::new();
    assert!(!load(&b, bytes));
    assert_eq!(b.get_zone_count(0), 0);
    assert!(b.s_loaded());
}

/// Behaviour: loading replaces the maps the manager already had. Why: Read destroys both maps before filling them from the stream.
#[test]
fn read_clears_the_maps_first() {
    let a = ZoneManager::new();
    let b = ZoneManager::new();
    b.development_failures.borrow_mut().insert(ZoneDevelopmentResult { zone: 5, result: 5 }, 5);
    b.development_results2.borrow_mut().insert(ZoneDevelopmentResult { zone: 6, result: 6 }, 6);
    assert!(load(&b, save(&a)));
    assert!(b.development_failures.borrow().is_empty());
    assert!(b.development_results2.borrow().is_empty());
}

/// Behaviour: a pair repeated in the stream keeps its first value. Why: Read adds an entry only when its key is not in the map yet.
#[test]
fn read_keeps_the_first_of_a_repeated_pair() {
    let a = ZoneManager::new();
    let empty = save(&a);
    let at = 2 + marker_len(&empty) + 721;
    let mut bytes = empty[..at].to_vec();
    bytes.extend(2u32.to_le_bytes());
    bytes.extend([3, 2]);
    bytes.extend(5u32.to_le_bytes());
    bytes.extend([3, 2]);
    bytes.extend(9u32.to_le_bytes());
    bytes.extend(&empty[at + 4..]);
    let b = ZoneManager::new();
    assert!(load(&b, bytes));
    assert_eq!(b.development_failures.borrow().len(), 1);
    assert_eq!(b.get_development_failure_count(3, 2), 5);
}
