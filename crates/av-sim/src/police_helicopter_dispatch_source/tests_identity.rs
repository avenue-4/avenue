//! What identifies the police helicopter source: its ids, dispatch type, property ids and the
//! versions the save accepts.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

/// Behaviour: the source reports the police helicopter class id. Why: the original returns 0x0c0b06e8 from its class id method.
#[test]
fn class_id_is_the_originals() {
    let s = Source::new();
    assert_eq!(Serializable::get_gzclsid(&*s), 0x0c0b_06e8);
}

/// Behaviour: police helicopters are dispatch type 6. Why: the original constructor stores 6 as the dispatch type.
#[test]
fn dispatch_type_is_six() {
    let s = Source::new();
    assert_eq!(s.dispatch_type.get(), 6);
    assert!(s.can_handle_dispatch_type(6));
    assert!(!s.can_handle_dispatch_type(5));
}

/// Behaviour: stations keep their helicopters under the original's three property ids. Why: the original reads the count, the mask and the first index from these exact ids.
#[test]
fn station_property_ids_are_the_originals() {
    assert_eq!(PROP_DISPATCH_COUNT, 0xcc0b_0705);
    assert_eq!(PROP_DISPATCH_AVAILABLE_MASK, 0xec0b_0709);
    assert_eq!(PROP_DISPATCH_FIRST_INDEX, 0xac0b_070e);
    assert_eq!(PROP_IGNORED_OCCUPANT, 0x0292_44db);
    assert_eq!(OCCUPANT_TYPE_BUILDING, 0x2781_28a0);
}

/// Behaviour: the automata properties are the police helicopter group, a zero key and the value 0x11882. Why: the original stores 17153, a zero resource key and 71810.
#[test]
fn automata_properties_are_the_originals() {
    let s = Source::new();
    let (mut group, mut flags) = (0u32, 0u32);
    let mut key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    assert!(s.get_dispatch_automata_properties(None, &mut group, &mut key, &mut flags, &Vector3::default()));
    assert_eq!((group, flags), (17153, 71810));
    assert_eq!((key.type_id, key.group_id, key.instance_id), (0, 0, 0));
}

/// Behaviour: versions 0 and 1 are read, version 2 is refused. Why: the original refuses only a format version above 1, unlike the fire plane source.
#[test]
fn versions_up_to_one_are_accepted() {
    let seg = RamSegment::new();
    for (version, accepted) in [(0u8, true), (1, true), (2, false)] {
        seg.set_record(1, 0, 1, vec![version, 0, 0, 0, 0, 0, 9, 0, 0, 0]);
        let s = Source::new();
        assert_eq!(seg.read(&*s, 1, 0, 1), accepted, "version {version}");
        assert_eq!(s.next_dispatch_index.get(), if accepted { 9 } else { 1 });
    }
}
