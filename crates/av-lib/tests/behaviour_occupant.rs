//! Behaviour tests of the occupant base type: its COM interface faces, the messages it posts when it starts, stops, changes visibility or highlight or joins an occupant group, its flags and removal counters, and its save record.
//! Exercised through the test facade only (docs/CONTRACT-TESTS.md); the behaviour inventory is tests/BEHAVIOURS.md.

use std::collections::BTreeSet;
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{RamSegment, World};

const CLSID_OCCUPANT: u32 = 0xa9bc_9ab6;
/// The occupant constructor stores this type id.
const OCCUPANT_TYPE: u32 = 0x7475_8925;
/// The occupant groups property.
const PROP_GROUPS: u32 = 0xaa1d_d396;

fn world() -> World {
    World::builder().classes(av_lib::CLASSES).bus().build()
}

fn occupant(w: &World) -> Rc<dyn OccupantInterface> {
    w.create::<dyn OccupantInterface>(CLSID_OCCUPANT).expect("GZCOM_CreatecSC4Occupant")
}

fn same<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The class object answers the interface faces `Serializable`, OccupantInterface and Object, and through its property holder cISCExemplarPropertyHolder and cISCPropertyHolder, which is the holder that `AsPropertyHolder` returns.
/// A fresh occupant has type 0x74758925, flag 4 (visible) and nothing else (the flags word is 0x04000000), and class 0xa9bc9ab6.
#[test]
fn a_new_occupant_answers_its_faces_and_starts_visible() {
    let w = world();
    let o = occupant(&w);
    assert!(o.role::<dyn Serializable>().is_some());
    assert!(o.role::<dyn Object>().is_some());
    let holder = o.as_property_holder().expect("AsPropertyHolder");
    let face = o.role::<dyn PropertyHolderInterface>().expect("cISCPropertyHolder through the holder");
    assert!(same(&face, &holder), "InterfaceLookup(0x25216283) gives the holder at +0x10");
    assert!(o.role::<dyn ExemplarPropertyHolderInterface>().is_some());
    assert!(o.role::<dyn OccupantFilterInterface>().is_none());
    assert_eq!(o.get_type(), OCCUPANT_TYPE);
    assert_eq!(o.get_flags(), 4);
    assert!(!o.is_initialized());
    assert_eq!(o.get_highlight(), 0);
    assert_eq!(o.role::<dyn Serializable>().unwrap().get_gzclsid(), CLSID_OCCUPANT);
    let mut bbox = [0u8; 4];
    assert!(!o.get_occupant_manager_b_box(&mut bbox), "bbox byte 0 is 0xff: unset");
    assert!(o.get_placeable_object().is_none());
}

/// Init of an occupant that was not loaded posts 0x99ef1140 with the occupant (`SetVoid1` and `SetUnknown`), IsFlagSet(4), `GetType` and 0; a second Init posts nothing.
/// Shutdown posts 0x99ef1141 the same way and only once.
#[test]
fn init_and_shutdown_post_the_occupant_messages() {
    let w = world();
    let o = occupant(&w);
    assert!(o.init());
    assert!(o.is_initialized());
    assert!(o.init(), "already initialized: true, nothing posted");
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].posted, "MessagePost, not MessageSend");
    let m = sent[0].take::<msg::OccupantInit>().expect("0x99ef1140");
    assert!(same(m.occupant.as_ref().unwrap(), &o));
    assert_eq!(m.occupant_ptr, Rc::as_ptr(&o).cast::<()>() as u64);
    assert!(m.flag4);
    assert_eq!(m.occupant_type, OCCUPANT_TYPE);
    assert_eq!(m.data, 0);

    w.clear_sent();
    assert!(o.shutdown());
    assert!(!o.is_initialized());
    assert!(o.shutdown());
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    let m = sent[0].take::<msg::OccupantShutdown>().expect("0x99ef1141");
    assert!(same(m.occupant.as_ref().unwrap(), &o));
}

/// `SetHighlight` of an initialized occupant stores the value in bits 4..7 of the highlight byte
/// and posts 0xe6e85114 with the occupant, the old highlight (data 2) and the new one (data 3).
/// With `post` set it posts 0x99ef1145 instead; the same value posts nothing; an occupant not
/// initialized changes silently.
#[test]
fn set_highlight_posts_the_old_and_new_values() {
    let w = world();
    let o = occupant(&w);
    o.set_highlight(3, false);
    assert_eq!(o.get_highlight(), 3);
    assert!(w.sent().is_empty(), "not initialized: no message");
    o.init();
    w.clear_sent();
    o.set_highlight(5, false);
    o.set_highlight(5, false);
    let sent = w.sent();
    assert_eq!(sent.len(), 1, "the same value again posts nothing");
    let m = sent[0].take::<msg::OccupantHighlight>().expect("0xe6e85114");
    assert_eq!((m.old_highlight, m.highlight), (3, 5));
    assert!(same(m.occupant.as_ref().unwrap(), &o));

    w.clear_sent();
    o.set_highlight(1, true);
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    let m = sent[0].take::<msg::OccupantChanged>().expect("0x99ef1145");
    assert!(same(m.occupant.as_ref().unwrap(), &o));
    assert_eq!(o.get_highlight(), 1);
}

/// `SetVisibility` changes flag 4 and, with `post`, posts 0x99ef1145 with IsFlagSet(4) as it is after the change; no change posts nothing.
#[test]
fn set_visibility_flips_flag_4_and_posts_the_change() {
    let w = world();
    let o = occupant(&w);
    o.set_visibility(true, true);
    assert!(w.sent().is_empty(), "already visible");
    o.set_visibility(false, false);
    assert!(!o.is_flag_set(4));
    assert!(w.sent().is_empty(), "no post asked");
    o.set_visibility(true, true);
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    let m = sent[0].take::<msg::OccupantChanged>().expect("0x99ef1145");
    assert!(m.flag4);
    assert_eq!(m.data, 0);
}

/// PostOccupantMessage(0x99ef1146) goes by `MessageSend` when the occupant has a placeable object and by MessagePost(msg, false) otherwise; every other type is posted.
/// `GetOrCreatePlaceableObject` makes the object once.
#[test]
fn moved_is_sent_at_once_only_with_a_placeable_object() {
    let w = world();
    let o = occupant(&w);
    o.post_occupant_message(<msg::OccupantMoved as MessageId>::ID, 7);
    let p = o.get_or_create_placeable_object().expect("a new cSC43DPlaceableObject");
    let again = o.get_or_create_placeable_object().unwrap();
    assert!(same(&p, &again), "the same object the second time");
    o.post_occupant_message(<msg::OccupantMoved as MessageId>::ID, 8);
    o.post_occupant_message(<msg::OccupantChanged as MessageId>::ID, 9);
    let sent = w.sent();
    let got: Vec<(u32, bool, u64)> = sent.iter().map(|s| (s.id, s.posted, s.data(4))).collect();
    assert_eq!(
        got,
        vec![(0x99ef_1146, true, 7), (0x99ef_1146, false, 8), (0x99ef_1145, true, 9)],
        "0x99ef1146 with a placeable object is MessageSend"
    );
}

/// `AddOccupantGroup` appends a new group to property 0xaa1dd396 and posts 0xebff18a3 with the group in data 4; a group it already has is ignored.
/// `IsOccupantGroup` searches the property; `GetOccupantGroups` gives the nonzero groups and answers whether there is one.
#[test]
fn add_occupant_group_stores_the_group_and_posts_it() {
    let w = world();
    let o = occupant(&w);
    let mut set = BTreeSet::new();
    assert!(!o.get_occupant_groups(&mut set), "no groups: false");
    assert!(!o.is_occupant_group(0x1500));
    o.add_occupant_group(0x1500);
    o.add_occupant_group(0x1501);
    o.add_occupant_group(0x1500);
    assert!(o.is_occupant_group(0x1500) && o.is_occupant_group(0x1501));
    assert!(!o.is_occupant_group(0x1502));
    assert!(o.get_occupant_groups(&mut set));
    assert_eq!(set.into_iter().collect::<Vec<_>>(), vec![0x1500, 0x1501]);
    assert!(o.as_property_holder().unwrap().has_property(PROP_GROUPS));
    let sent = w.sent();
    let groups: Vec<u32> =
        sent.iter().map(|s| s.take::<msg::OccupantGroupAdded>().expect("0xebff18a3").group).collect();
    assert_eq!(groups, vec![0x1500, 0x1501], "the group already there posts nothing");
}

/// SetFlag/ClearFlag change the flag byte (through `SetAllFlags`, and only on a change);
/// `IsFlagSet` needs every bit.
#[test]
fn flags_set_clear_and_test_every_bit() {
    let w = world();
    let o = occupant(&w);
    o.set_flag(0x11);
    assert_eq!(o.get_flags(), 0x15);
    assert!(o.is_flag_set(0x14));
    assert!(!o.is_flag_set(0x18), "IsFlagSet wants all the bits");
    o.clear_flag(0x05);
    assert_eq!(o.get_flags(), 0x10);
    o.set_all_flags(0x1ff);
    assert_eq!(o.get_flags(), 0xff, "the flags are one byte");
}

/// The removal counters: flag 1 counts in one byte, flag 2 in another.
/// CanRemove(1) is true while flag 1's byte is 0 (the word below 256),
/// CanRemove(2) while flag 2's byte is 0, and CanRemove(0) is true.
#[test]
fn removal_flags_count_per_flag() {
    let w = world();
    let o = occupant(&w);
    assert!(o.can_remove(1) && o.can_remove(2));
    o.set_removal_flags(3);
    o.set_removal_flags(1);
    assert!(!o.can_remove(1) && !o.can_remove(2));
    assert!(o.can_remove(0));
    o.unset_removal_flags(2);
    assert!(o.can_remove(2) && !o.can_remove(1));
    o.unset_removal_flags(1);
    assert!(!o.can_remove(1), "flag 1 was set twice");
    o.unset_removal_flags(1);
    assert!(o.can_remove(1));
}

/// Write is version 4, the removal word (u16), the highlight and `flags & 0xdd` (u8 each), the type (u32), the four bbox bytes and the property holder.
/// Read takes them back: the state becomes `highlight << 4 | 2` (loaded, not initialized), so the loaded occupant's Init posts no 0x99ef1140 and clears the highlight.
/// A record of another version is refused.
#[test]
fn the_save_record_round_trips_and_a_loaded_occupant_inits_silently() {
    let w = world();
    let o = occupant(&w);
    o.set_flag(0x22 | 0x01);
    o.set_highlight(2, false);
    o.set_occupant_manager_b_box(&[1, 2, 3, 4]);
    o.set_removal_flags(2);
    let seg = RamSegment::new();
    assert!(seg.write(&*o.role::<dyn Serializable>().unwrap(), 1, 2, 3));
    let rec = seg.record(1, 2, 3).unwrap();
    assert_eq!(
        &rec[..12],
        &[4, 0, 1, 0, 2, 0x05, 0x25, 0x89, 0x75, 0x74, 1, 2][..],
        "version, removal, highlight, flags & 0xdd, type"
    );
    assert_eq!(rec[0x5], 0x27 & 0xdd);

    let back = occupant(&w);
    w.clear_sent();
    assert!(seg.read(&*back.role::<dyn Serializable>().unwrap(), 1, 2, 3));
    assert_eq!(back.get_flags(), 0x05);
    assert_eq!(back.get_highlight(), 2);
    assert!(!back.is_initialized());
    assert!(!back.can_remove(2));
    let mut bbox = [0u8; 4];
    assert!(back.get_occupant_manager_b_box(&mut bbox));
    assert_eq!(bbox, [1, 2, 3, 4]);
    assert!(back.init());
    // Init of a loaded occupant is SetHighlight(0, false): bit 0 is already on, so the saved highlight 2 going to 0 posts 0xe6e85114, and no 0x99ef1140.
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    let m = sent[0].take::<msg::OccupantHighlight>().expect("0xe6e85114, not 0x99ef1140");
    assert_eq!((m.old_highlight, m.highlight), (2, 0));
    assert_eq!(back.get_highlight(), 0);

    let mut bad = rec.clone();
    bad[0] = 3;
    seg.set_record(1, 2, 4, bad);
    assert!(!seg.read(&*occupant(&w).role::<dyn Serializable>().unwrap(), 1, 2, 4), "version 3: false");
}
