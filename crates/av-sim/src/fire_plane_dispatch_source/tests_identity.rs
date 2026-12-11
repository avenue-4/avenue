//! What identifies the fire plane source: its ids, dispatch type, property ids and the version
//! the save accepts.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

/// Behaviour: the source reports the fire plane class id. Why: the original returns 0x4c0ae114 from its class id method.
#[test]
fn class_id_is_the_originals() {
    let s = Source::new();
    assert_eq!(Serializable::get_gzclsid(&*s), 0x4c0a_e114);
}

/// Behaviour: fire planes are dispatch type 5. Why: the original constructor stores 5 as the dispatch type.
#[test]
fn dispatch_type_is_five() {
    let s = Source::new();
    assert_eq!(s.dispatch_type.get(), 5);
    assert!(s.can_handle_dispatch_type(5));
    assert!(!s.can_handle_dispatch_type(6));
}

/// Behaviour: stations keep their planes under the original's three property ids. Why: the original reads the count, the mask and the first index from these exact ids.
#[test]
fn station_property_ids_are_the_originals() {
    assert_eq!(PROP_DISPATCH_COUNT, 0x0c0a_fdd7);
    assert_eq!(PROP_DISPATCH_AVAILABLE_MASK, 0xcc0a_fddb);
    assert_eq!(PROP_DISPATCH_FIRST_INDEX, 0x0c0a_ff3f);
    assert_eq!(PROP_IGNORED_OCCUPANT, 0x0292_44db);
    assert_eq!(OCCUPANT_TYPE_BUILDING, 0x2781_28a0);
}

/// Behaviour: the automata properties are the fire plane group, a zero key and the value 0x11882. Why: the original stores 17155, a zero resource key and 71810.
#[test]
fn automata_properties_are_the_originals() {
    let s = Source::new();
    let (mut group, mut count) = (0u32, 0u32);
    let mut key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    assert!(s.get_dispatch_automata_properties(None, &mut group, &mut key, &mut count, &Vector3::default()));
    assert_eq!((group, count), (17155, 71810));
    assert_eq!((key.type_id, key.group_id, key.instance_id), (0, 0, 0));
}

/// Behaviour: version 0 and version 2 records are refused, version 1 is read. Why: the original accepts only a format version equal to 1.
#[test]
fn only_version_one_is_accepted() {
    let seg = RamSegment::new();
    for (version, accepted) in [(0u8, false), (1, true), (2, false)] {
        seg.set_record(1, 0, 1, vec![version, 0, 0, 0, 0, 0, 9, 0, 0, 0]);
        let s = Source::new();
        assert_eq!(seg.read(&*s, 1, 0, 1), accepted, "version {version}");
        assert_eq!(s.next_dispatch_index.get(), if accepted { 9 } else { 1 });
    }
}
