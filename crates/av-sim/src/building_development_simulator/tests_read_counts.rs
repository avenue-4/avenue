//! The version 4 save record of the building development simulator: list counts the record cannot
//! supply.
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_BUILDING_DEVELOPMENT_SIMULATOR, 0, 1);

/// A record that holds the version, a null building map and a null demand, then `words` as
/// little-endian u32s.
fn record(words: &[u32]) -> Vec<u8> {
    let mut rec = 4u16.to_le_bytes().to_vec();
    for w in [0, 0].iter().chain(words) {
        rec.extend_from_slice(&w.to_le_bytes());
    }
    rec
}

/// Reads `rec` into a new simulator (the growth marks cleared first): the read's result and the
/// simulator.
fn read(rec: Vec<u8>) -> (bool, Rc<BuildingDevelopmentSimulator>) {
    GROWTH_MARKS.with(|m| m.borrow_mut().clear());
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = BuildingDevelopmentSimulator::new();
    (seg.read(&*b, KEY.0, KEY.1, KEY.2), b)
}

/// Behaviour: a developer count the record cannot supply fails the load and adds no developer. Why:
/// each developer takes a key and an object reference from the record; the old loop inserted a
/// default entry and kept looping for the whole stored count.
#[test]
fn developer_count_past_the_record_adds_nothing() {
    let (ok, b) = read(record(&[100_000]));
    assert!(!ok);
    assert!(b.developers.borrow().is_empty());
}

/// Behaviour: a special-building count the record cannot supply fails the load and adds no entry.
/// Why: the old loop pushed a null building for every stored count.
#[test]
fn special_building_count_past_the_record_adds_nothing() {
    let (ok, b) = read(record(&[0, 100_000]));
    assert!(!ok);
    assert!(b.special_buildings.borrow().is_empty());
}

/// Behaviour: a developer-status count the record cannot supply fails the load and adds no entry.
/// Why: as for the developers.
#[test]
fn developer_status_count_past_the_record_adds_nothing() {
    let (ok, b) = read(record(&[0, 0, 100_000]));
    assert!(!ok);
    assert!(b.map_a0_ref().is_empty());
}

/// Behaviour: a growth-mark key count, or one key's pair count, the record cannot supply fails the
/// load and adds no mark. Why: the old loops created an entry and inserted a (0, 0) mark for a
/// stored count past the record.
#[test]
fn growth_mark_counts_past_the_record_add_nothing() {
    for words in [&[0, 0, 0, 100_000][..], &[0, 0, 0, 1, 7, 100_000][..]] {
        let (ok, _b) = read(record(words));
        assert!(!ok, "{words:?}");
        let marks = GROWTH_MARKS.with(|m| m.borrow().values().map(BTreeSet::len).sum::<usize>());
        assert_eq!(marks, 0, "{words:?}");
    }
}

/// Behaviour: a growth-profile count the record cannot supply fails the load and adds no profile.
/// Why: the old loop inserted a default profile for a stored count past the record.
#[test]
fn growth_profile_count_past_the_record_adds_nothing() {
    let (ok, b) = read(record(&[0, 0, 0, 0, 100_000]));
    assert!(!ok);
    assert!(b.growth_profiles.borrow().is_empty());
}

/// Behaviour: a complete record with entries in every list still loads and writes back the same
/// bytes. Why: the count checks only stop at a stream error, which a record Write produced never
/// reaches.
#[test]
fn written_record_loads_and_saves_the_same_bytes() {
    let a = BuildingDevelopmentSimulator::new();
    a.special_buildings.borrow_mut().push(None);
    a.map_a0_mut().insert(BuildingDevelopmentSimulator_DeveloperType(3), 1);
    a.developers.borrow_mut().insert(9, None);
    GROWTH_MARKS.with(|m| {
        let mut m = m.borrow_mut();
        m.clear();
        m.entry(5).or_default().insert((1, 2));
    });
    let seg = RamSegment::new();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    let (ok, b) = read(rec.clone());
    assert!(ok);
    assert_eq!(b.special_buildings.borrow().len(), 1);
    assert_eq!(b.map_a0_ref().get(&BuildingDevelopmentSimulator_DeveloperType(3)), Some(&1));
    assert!(b.developers.borrow().contains_key(&9));
    let again = RamSegment::new();
    assert!(again.write(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(again.record(KEY.0, KEY.1, KEY.2), Some(rec));
}
