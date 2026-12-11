//! Tests for the civic building simulator's own state: the excluded-building set, the conditional building statuses, the landmark count and the save record. Everything that needs the budget or the lot manager is out of scope here.
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_CIVIC_BUILDING_SIMULATOR, 0, 1);

fn status(category: u8, count: u16, name: &str) -> Status {
    let mut s = new_status();
    s.category = category;
    s.value_u16_2 = count;
    s.name = EngineString::from_str(name);
    s
}

fn segment() -> Rc<RamSegment> {
    RamSegment::new()
}

/// Behaviour: a new simulator excludes no building and has no landmark. Why: the constructor leaves the set, the map and the lists empty and the landmark count is the size of the landmark list.
#[test]
fn new_simulator_is_empty() {
    let t = CivicBuildingSimulator::new();
    assert!(!t.is_building_excluded(0));
    assert!(!t.is_building_excluded(0x1234));
    assert_eq!(t.get_landmark_count(), 0);
    assert!(t.ape_escape_occupants().is_empty());
    assert!(t.landmark_occupants().is_empty());
}

/// Behaviour: asking for the status of a building that has none gives nothing. Why: the original looks the id up in its map and answers null when the lookup finds no node.
#[test]
fn unknown_conditional_status_is_none() {
    let t = CivicBuildingSimulator::new();
    assert!(t.get_conditional_building_status(0xdead_beef).is_none());
}

/// Behaviour: a status stored for a building is returned with the same category, count and name. Why: `UpdateConditionalBuildingStatus` copies the whole record into the map entry for that id.
#[test]
fn updated_status_is_returned_by_id() {
    let t = CivicBuildingSimulator::new();
    t.update_conditional_building_status(7, &status(3, 12, "Stadium"));
    let got = t.get_conditional_building_status(7).expect("stored");
    assert_eq!(got.category, 3);
    assert_eq!(got.value_u16_2, 12);
    assert_eq!(got.name.as_str(), "Stadium");
}

/// Behaviour: statuses of different buildings do not mix. Why: the map is keyed by the building id, one entry per id.
#[test]
fn statuses_are_kept_per_building() {
    let t = CivicBuildingSimulator::new();
    t.update_conditional_building_status(1, &status(1, 10, "A"));
    t.update_conditional_building_status(2, &status(2, 20, "B"));
    assert_eq!(t.get_conditional_building_status(1).unwrap().value_u16_2, 10);
    assert_eq!(t.get_conditional_building_status(2).unwrap().value_u16_2, 20);
    assert_eq!(t.get_conditional_building_status(2).unwrap().name.as_str(), "B");
    assert!(t.get_conditional_building_status(3).is_none());
}

/// Behaviour: updating an id twice keeps only the second status. Why: the update assigns into the existing map entry (the map's subscript operator), it does not add a second one.
#[test]
fn second_update_replaces_the_first() {
    let t = CivicBuildingSimulator::new();
    t.update_conditional_building_status(5, &status(1, 1, "old"));
    t.update_conditional_building_status(5, &status(9, 99, "new"));
    let got = t.get_conditional_building_status(5).unwrap();
    assert_eq!((got.category, got.value_u16_2, got.name.as_str()), (9, 99, "new"));
    assert_eq!(t.conditional.borrow().len(), 1);
}

/// Behaviour: the status returned is a copy; changing it does not change the stored one. Why: the lookup hands back the data by value in this port, and the stored string is copied on update, so later edits by the caller never leak into the map.
#[test]
fn returned_status_is_a_copy() {
    let t = CivicBuildingSimulator::new();
    let mut s = status(1, 4, "keep");
    t.update_conditional_building_status(8, &s);
    s.value_u16_2 = 100;
    s.name = EngineString::from_str("changed");
    let mut got = t.get_conditional_building_status(8).unwrap();
    assert_eq!((got.value_u16_2, got.name.as_str()), (4, "keep"));
    got.value_u16_2 = 55;
    assert_eq!(t.get_conditional_building_status(8).unwrap().value_u16_2, 4);
}

/// Behaviour: a status with an empty name and zero count is stored like any other. Why: the update copies the fields unconditionally, so an all-zero status still creates the entry.
#[test]
fn zero_status_still_creates_an_entry() {
    let t = CivicBuildingSimulator::new();
    t.update_conditional_building_status(0, &status(0, 0, ""));
    assert!(t.get_conditional_building_status(0).is_some());
}

/// Behaviour: a building id in the excluded set is reported as excluded, others are not. Why: `IsBuildingExcluded` is a plain membership test on the set.
#[test]
fn excluded_set_membership() {
    let t = CivicBuildingSimulator::new();
    t.excluded.borrow_mut().insert(0x42);
    assert!(t.is_building_excluded(0x42));
    assert!(!t.is_building_excluded(0x43));
}

/// Behaviour: inserting the same id twice keeps one entry; removing it makes the building eligible again. Why: the excluded ids live in a set; the occupant-removed message erases the id again.
#[test]
fn excluded_set_has_set_semantics() {
    let t = CivicBuildingSimulator::new();
    t.excluded.borrow_mut().insert(9);
    t.excluded.borrow_mut().insert(9);
    assert_eq!(t.excluded.borrow().len(), 1);
    t.excluded.borrow_mut().remove(&9);
    assert!(!t.is_building_excluded(9));
}

/// Behaviour: the landmark count follows the number of landmarks in the list. Why: `GetLandmarkCount` returns the size of the landmark list, which grows when a landmark lot activates and shrinks when it is removed.
#[test]
fn landmark_count_is_the_list_size() {
    let t = CivicBuildingSimulator::new();
    for n in 0..3 {
        assert_eq!(t.get_landmark_count(), n);
        t.landmarks.borrow_mut().push(None);
    }
    assert_eq!(t.get_landmark_count(), 3);
    t.landmarks.borrow_mut().pop();
    assert_eq!(t.get_landmark_count(), 2);
}

/// Behaviour: the landmark count command with no simulator behind the entry answers 0 through the helper, and the helper on a live simulator answers its count. Why: the command handler reads the count from the simulator held by the registry entry; the count helper is what it calls.
#[test]
fn landmark_count_helper_matches_the_interface() {
    let t = CivicBuildingSimulator::new();
    t.landmarks.borrow_mut().push(None);
    t.landmarks.borrow_mut().push(None);
    assert_eq!(t.get_landmark_count_impl(), t.get_landmark_count());
    assert_eq!(t.get_landmark_count_impl(), 2);
}

/// Behaviour: an empty simulator saves version 6 as a 16-bit value, then a zero excluded count, then a zero status count. Why: Write begins with the version, then the set size, then the map size, and writes nothing for empty tables.
#[test]
fn empty_save_record_starts_with_version_and_counts() {
    let t = CivicBuildingSimulator::new();
    let seg = segment();
    assert!(seg.write(&*t, KEY.0, KEY.1, KEY.2), "Write answers true without a stream error");
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &6u16.to_le_bytes());
    assert_eq!(&rec[2..6], &0u32.to_le_bytes());
    assert_eq!(&rec[6..10], &0u32.to_le_bytes());
}

/// Behaviour: one excluded id is saved as a count of 1 followed by the id. Why: Write walks the set writing the size first and then each id as a 32-bit value.
#[test]
fn excluded_id_is_saved_after_its_count() {
    let t = CivicBuildingSimulator::new();
    t.excluded.borrow_mut().insert(0x0abc_def0);
    let seg = segment();
    assert!(seg.write(&*t, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[2..6], &1u32.to_le_bytes());
    assert_eq!(&rec[6..10], &0x0abc_def0u32.to_le_bytes());
    assert_eq!(&rec[10..14], &0u32.to_le_bytes(), "then the empty status map");
}

/// Behaviour: one status is saved as key, category byte, 16-bit count, then the name. Why: Write emits for each map entry the building id, the first field as one byte, the second as two bytes, then the string.
#[test]
fn status_is_saved_as_key_byte_word_and_name() {
    let t = CivicBuildingSimulator::new();
    t.update_conditional_building_status(0x77, &status(5, 0x0102, "x"));
    let seg = segment();
    assert!(seg.write(&*t, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[2..6], &0u32.to_le_bytes());
    assert_eq!(&rec[6..10], &1u32.to_le_bytes());
    assert_eq!(&rec[10..14], &0x77u32.to_le_bytes());
    assert_eq!(rec[14], 5);
    assert_eq!(&rec[15..17], &0x0102u16.to_le_bytes());
}

/// Behaviour: a save followed by a load gives back the excluded ids and the statuses. Why: Read is the mirror of Write: the version check, the set, the map, then the lists.
#[test]
fn save_then_load_round_trips_state() {
    let a = CivicBuildingSimulator::new();
    for id in [1u32, 0x1917, 0xffff_ffff] {
        a.excluded.borrow_mut().insert(id);
    }
    a.update_conditional_building_status(10, &status(1, 3, "Zoo"));
    a.update_conditional_building_status(11, &status(2, 0xffff, "Park"));
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = CivicBuildingSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2), "Read answers true");
    for id in [1u32, 0x1917, 0xffff_ffff] {
        assert!(b.is_building_excluded(id));
    }
    assert!(!b.is_building_excluded(2));
    let s = b.get_conditional_building_status(10).unwrap();
    assert_eq!((s.category, s.value_u16_2, s.name.as_str()), (1, 3, "Zoo"));
    let s = b.get_conditional_building_status(11).unwrap();
    assert_eq!((s.category, s.value_u16_2, s.name.as_str()), (2, 0xffff, "Park"));
    assert_eq!(b.get_landmark_count(), 0);
}

/// Behaviour: write, read, write gives the same record. Why: a reloaded city must save exactly what it loaded.
#[test]
fn reloaded_simulator_saves_the_same_record() {
    let a = CivicBuildingSimulator::new();
    a.excluded.borrow_mut().insert(33);
    a.update_conditional_building_status(44, &status(7, 8, "Mayor house"));
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = CivicBuildingSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let seg2 = segment();
    assert!(seg2.write(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg2.records(), seg.records());
}

/// Behaviour: a record with a version other than 6 is refused and nothing is loaded. Why: Read compares the version and returns false at once on a mismatch.
#[test]
fn wrong_version_is_refused() {
    for v in [0u16, 5, 7, 0xffff] {
        let seg = segment();
        let mut bytes = v.to_le_bytes().to_vec();
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&99u32.to_le_bytes());
        seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
        let t = CivicBuildingSimulator::new();
        assert!(!seg.read(&*t, KEY.0, KEY.1, KEY.2), "version {v} is not read");
        assert!(!t.is_building_excluded(99));
    }
}

fn load(rec: Vec<u8>) -> (bool, Rc<CivicBuildingSimulator>) {
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let t = CivicBuildingSimulator::new();
    let ok = seg.read(&*t, KEY.0, KEY.1, KEY.2);
    (ok, t)
}

/// Behaviour: an excluded-id count the record cannot supply fails the load without inserting an id. Why: the original writes one id per counted entry, so such a count is a broken record.
#[test]
fn excluded_count_past_the_record_inserts_nothing() {
    let mut rec = 6u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&100_000u32.to_le_bytes());
    let (ok, t) = load(rec);
    assert!(!ok);
    assert!(!t.is_building_excluded(0));
}

/// Behaviour: a status count the record cannot supply fails the load without adding a status. Why: the original writes one status per counted entry, so such a count is a broken record.
#[test]
fn status_count_past_the_record_adds_nothing() {
    let mut rec = 6u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&0u32.to_le_bytes()); // excluded ids
    rec.extend_from_slice(&100_000u32.to_le_bytes()); // statuses
    let (ok, t) = load(rec);
    assert!(!ok);
    assert!(t.conditional_states().is_empty());
}

/// Behaviour: a landmark list count above 9,999,999 fails the load. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_occupant_list_count_fails_the_load() {
    let seg = segment();
    assert!(seg.write(&*CivicBuildingSimulator::new(), KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    // The record ends with the two empty list counts.
    let at = rec.len() - 8;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    assert!(!load(rec).0);
}

/// Behaviour: loading adds to the excluded set without clearing what was there. Why: Read inserts the saved ids into the existing set and never empties it first.
#[test]
fn load_keeps_ids_already_excluded() {
    let a = CivicBuildingSimulator::new();
    a.excluded.borrow_mut().insert(1);
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = CivicBuildingSimulator::new();
    b.excluded.borrow_mut().insert(2);
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.is_building_excluded(1));
    assert!(b.is_building_excluded(2));
}

/// Behaviour: the simulator reports the civic building simulator class id. Why: the class id is the key the save record is filed under (0x0a413481, decimal 172045441 in the original).
#[test]
fn class_id_is_the_civic_simulator_id() {
    let t = CivicBuildingSimulator::new();
    assert_eq!(Serializable::get_gzclsid(&*t), 172_045_441);
}

/// Behaviour: shutdown and init on a simulator that never ran Init do nothing and answer true. Why: Shutdown tests the "initialized" flag first and returns true when it is clear.
#[test]
fn shutdown_without_init_is_a_no_op() {
    let t = CivicBuildingSimulator::new();
    t.excluded.borrow_mut().insert(5);
    assert!(t.shutdown());
    assert!(t.is_building_excluded(5));
}

/// Behaviour: the dump's view of the reward buildings lists every building with a status, by id,
/// with the first byte of its status, and a stored status is found again through its interface.
/// Why: the original keeps one status per conditional building in a hash map keyed by building id;
/// its first byte holds the state flags the reward queries read, and the map's own order is the
/// hash order, so the dump sorts the ids.
#[test]
fn conditional_states_list_every_status_by_id() {
    let t = CivicBuildingSimulator::new();
    t.update_conditional_building_status(0x9000_0001, &status(4, 1, "b"));
    t.update_conditional_building_status(0x0000_0002, &status(0, 0, "a"));
    t.update_conditional_building_status(0x7000_0003, &status(5, 2, "c"));
    assert_eq!(t.conditional_states(), vec![(0x0000_0002, 0), (0x7000_0003, 5), (0x9000_0001, 4)]);
    let handle: Rc<dyn CivicBuildingSimulatorInterface> = t.clone();
    assert!(CivicBuildingSimulator::concrete(&handle).is_some_and(|c| Rc::ptr_eq(&c, &t)));
}
