//! Behaviour of the landfill tile occupant: construction, position and bounding box, orientation,
//! the empty-tile flag, the tile id and its default exemplar, and the version-3 save record.
use super::*;
use av_testkit::RamSegment;
use av_testkit::api::FakeResExemplarInterface;
use std::cell::RefCell;

const T: u32 = 0x1234_0000;
const G: u32 = 0x5678;
const I: u32 = 9;

/// The tail of a record: tile id, orientation, position (three floats) and the empty flag.
const TAIL: usize = 4 + 4 + 12 + 1;

/// An exemplar whose key can be read and written.
struct Exemplar(RefCell<PersistResourceKey>);
impl framework::Object for Exemplar {}
impl FakeResExemplarInterface for Exemplar {
    fn get_key(&self, out_key: &mut PersistResourceKey) -> bool {
        let k = self.0.borrow();
        *out_key = PersistResourceKey { type_id: k.type_id, group_id: k.group_id, instance_id: k.instance_id };
        true
    }
    fn set_key(&self, key: &PersistResourceKey) -> bool {
        *self.0.borrow_mut() =
            PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        true
    }
}

fn position(o: &LandfillOccupant) -> [f32; 3] {
    let mut p = [f32::NAN; 3];
    OccupantInterface::get_position(o, &mut p);
    p
}

fn bbox(o: &LandfillOccupant) -> ([f32; 3], [f32; 3]) {
    let (mut lo, mut hi) = ([f32::NAN; 3], [f32::NAN; 3]);
    OccupantInterface::get_bounding_box(o, &mut lo, &mut hi);
    (lo, hi)
}

/// An occupant at a position, with an orientation and the empty flag, saved into a fresh segment.
fn saved(tile: u32, orientation: i32, at: [f32; 3], empty: bool) -> (Rc<RamSegment>, Vec<u8>) {
    let o = LandfillOccupant::new(tile, orientation);
    OccupantInterface::set_position(&*o, &at);
    o.set_empty_landfill_tile(empty);
    let seg = RamSegment::new();
    assert!(seg.write(&*o, T, G, I));
    let bytes = seg.record(T, G, I).expect("record written");
    (seg, bytes)
}

/// Behaviour: a new occupant keeps its tile id and orientation, has the landfill occupant type, and starts at the origin with a zero box and the empty flag off.
/// Why: the original constructor stores the arguments, sets type 0x6a11bd2b and zeroes the position, box and flag.
#[test]
fn new_keeps_tile_and_orientation() {
    let o = LandfillOccupant::new(0x0abc_0001, 2);
    assert_eq!(o.tile_id(), 0x0abc_0001);
    assert_eq!(LandfillOccupantInterface::get_orientation(&*o), 2);
    assert_eq!(OccupantInterface::get_type(&*o), OCCUPANT_TYPE_LANDFILL);
    assert!(!LandfillOccupantInterface::is_empty_landfill_tile(&*o));
    assert_eq!(position(&o), [0.0; 3]);
    assert_eq!(bbox(&o), ([0.0; 3], [0.0; 3]));
}

/// Behaviour: the class-factory constructor uses tile 0x02f10000 and orientation 0.
/// Why: the default constructor the persistence factory calls passes those values to the full one.
#[test]
fn com_constructor_uses_the_default_tile() {
    let o = LandfillOccupant::new_com();
    assert_eq!(o.tile_id(), 0x02f1_0000);
    assert_eq!(LandfillOccupantInterface::get_orientation(&*o), 0);
    assert_eq!(Serializable::get_gzclsid(&*o), CLSID_LANDFILL_OCCUPANT);
    assert_eq!(CLSID_LANDFILL_OCCUPANT, 0x8a22_bebe);
}

/// Behaviour: setting the position rebuilds the box: 8 m each way in x and z, and from the ground up 16 m.
/// Why: a landfill tile is one 16 m cell; the original's SetPosition writes that box around the new centre.
#[test]
fn position_builds_a_one_cell_box() {
    let o = LandfillOccupant::new_com();
    OccupantInterface::set_position(&*o, &[104.0, 12.5, 200.0]);
    assert_eq!(position(&o), [104.0, 12.5, 200.0]);
    assert_eq!(bbox(&o), ([96.0, 12.5, 192.0], [112.0, 28.5, 208.0]));
}

/// Behaviour: the box follows the latest position, also below sea level and on negative coordinates.
/// Why: the box is recomputed from scratch on every SetPosition, never grown.
#[test]
fn box_follows_the_latest_position() {
    let o = LandfillOccupant::new_com();
    OccupantInterface::set_position(&*o, &[500.0, 300.0, 500.0]);
    OccupantInterface::set_position(&*o, &[-8.0, -4.0, 8.0]);
    assert_eq!(bbox(&o), ([-16.0, -4.0, 0.0], [0.0, 12.0, 16.0]));
}

/// Behaviour: the orientation can be set to any value and SetOrientation reports success.
/// Why: the original stores the value as given, with no range check, and returns true.
#[test]
fn orientation_is_stored_as_given() {
    let o = LandfillOccupant::new_com();
    for v in [3, -1, i32::MAX] {
        assert!(LandfillOccupantInterface::set_orientation(&*o, v));
        assert_eq!(LandfillOccupantInterface::get_orientation(&*o), v);
    }
}

/// Behaviour: the empty-tile flag reads back what the landfill zone wrote.
/// Why: the zone sets the flag directly on tiles it creates without garbage.
#[test]
fn empty_flag_reads_back() {
    let o = LandfillOccupant::new_com();
    o.set_empty_landfill_tile(true);
    assert!(LandfillOccupantInterface::is_empty_landfill_tile(&*o));
    o.set_empty_landfill_tile(false);
    assert!(!LandfillOccupantInterface::is_empty_landfill_tile(&*o));
}

/// Behaviour: the occupant hands itself out both as a plain occupant and as a landfill occupant.
/// Why: AsOccupant and the occupant's landfill accessor both return `this`.
#[test]
fn casts_return_the_same_object() {
    let o = LandfillOccupant::new_com();
    let occ = LandfillOccupantInterface::as_occupant(&*o).expect("as occupant");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&occ), Rc::as_ptr(&o)));
    let back = occ.as_landfill_occupant().expect("as landfill occupant");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&back), Rc::as_ptr(&o)));
}

/// Behaviour: setting the current tile id again returns it and touches nothing, even with no default exemplar.
/// Why: the original returns early when the id is unchanged, before reaching for the exemplar.
#[test]
fn same_tile_id_returns_early() {
    let o = LandfillOccupant::new(77, 0);
    assert_eq!(LandfillOccupantInterface::set_tile_id(&*o, 77), 77);
    assert_eq!(o.tile_id(), 77);
}

/// Behaviour: a new tile id is stored, the previous one returned, and the default exemplar's key gets the new instance, keeping its type and group.
/// Why: the original swaps the exemplar's instance so the tile's model follows the id.
#[test]
fn new_tile_id_rewrites_the_exemplar_instance() {
    let o = LandfillOccupant::new(77, 0);
    let ex =
        Rc::new(Exemplar(RefCell::new(PersistResourceKey { type_id: 0x6534_284a, group_id: 0x11, instance_id: 77 })));
    let dyn_ex: Rc<dyn ResExemplarInterface> = ex.clone();
    o.occ.holder().set_default_exemplar(Some(&dyn_ex));
    assert_eq!(LandfillOccupantInterface::set_tile_id(&*o, 0x02f1_0003), 77);
    assert_eq!(o.tile_id(), 0x02f1_0003);
    let k = ex.0.borrow();
    assert_eq!((k.type_id, k.group_id, k.instance_id), (0x6534_284a, 0x11, 0x02f1_0003));
}

/// Behaviour: a new tile id with no default exemplar panics.
/// Why: the original dereferences the exemplar without a check and crashes.
#[test]
#[should_panic(expected = "no default exemplar")]
fn new_tile_id_without_exemplar_panics() {
    let o = LandfillOccupant::new(77, 0);
    LandfillOccupantInterface::set_tile_id(&*o, 78);
}

/// Behaviour: the record starts with version 3 and the base occupant's version 4, carries the landfill type, and ends with the tile id, orientation, position and the flag byte.
/// Why: this is the original's save layout; saves must stay byte-identical.
#[test]
fn record_layout() {
    let (_seg, b) = saved(0x02f1_0005, -2, [24.0, 7.0, -40.0], true);
    assert_eq!(&b[..4], &[3, 0, 4, 0]);
    assert_eq!(&b[8..12], &OCCUPANT_TYPE_LANDFILL.to_le_bytes());
    let tail = &b[b.len() - TAIL..];
    assert_eq!(&tail[..4], &0x02f1_0005u32.to_le_bytes());
    assert_eq!(&tail[4..8], &(-2i32).to_le_bytes());
    assert_eq!(&tail[8..12], &24.0f32.to_le_bytes());
    assert_eq!(&tail[12..16], &7.0f32.to_le_bytes());
    assert_eq!(&tail[16..20], &(-40.0f32).to_le_bytes());
    assert_eq!(tail[20], 1);
}

/// Behaviour: a saved occupant loads back with its tile, orientation, position, flag and a box rebuilt from the position.
/// Why: the box is not saved; the original's Read recomputes it the same way SetPosition does.
#[test]
fn save_round_trip() {
    let (seg, _) = saved(0x02f1_0009, 1, [40.0, 3.0, 72.0], true);
    let o = LandfillOccupant::new_com();
    assert!(seg.read(&*o, T, G, I));
    assert_eq!(o.tile_id(), 0x02f1_0009);
    assert_eq!(LandfillOccupantInterface::get_orientation(&*o), 1);
    assert_eq!(position(&o), [40.0, 3.0, 72.0]);
    assert!(LandfillOccupantInterface::is_empty_landfill_tile(&*o));
    assert_eq!(bbox(&o), ([32.0, 3.0, 64.0], [48.0, 19.0, 80.0]));
    assert_eq!(OccupantInterface::get_type(&*o), OCCUPANT_TYPE_LANDFILL);
}

/// Behaviour: saving a loaded occupant writes the same bytes again.
/// Why: saves must stay byte-identical across a load and save.
#[test]
fn load_then_save_is_byte_identical() {
    let (seg, first) = saved(0x02f1_0001, 3, [8.0, 0.0, 8.0], false);
    let o = LandfillOccupant::new_com();
    assert!(seg.read(&*o, T, G, I));
    assert!(seg.write(&*o, T, G, I + 1));
    assert_eq!(seg.record(T, G, I + 1).unwrap(), first);
}

/// Behaviour: only a flag byte of exactly 1 loads as an empty tile.
/// Why: the original compares the byte with 1 rather than testing it for non-zero.
#[test]
fn only_flag_byte_one_is_empty() {
    for (byte, empty) in [(0u8, false), (1, true), (2, false), (0xff, false)] {
        let (seg, mut b) = saved(1, 0, [0.0; 3], false);
        *b.last_mut().unwrap() = byte;
        seg.set_record(T, G, I, b);
        let o = LandfillOccupant::new_com();
        o.set_empty_landfill_tile(!empty);
        assert!(seg.read(&*o, T, G, I));
        assert_eq!(LandfillOccupantInterface::is_empty_landfill_tile(&*o), empty, "byte {byte}");
    }
}

/// Behaviour: a record of another version is refused before anything is read.
/// Why: the original returns false when the leading u16 is not 3.
#[test]
fn read_refuses_other_versions() {
    for v in [0u8, 2, 4] {
        let (seg, mut b) = saved(5, 1, [16.0, 0.0, 16.0], true);
        b[0] = v;
        seg.set_record(T, G, I, b);
        let o = LandfillOccupant::new_com();
        assert!(!seg.read(&*o, T, G, I), "version {v}");
        assert_eq!(o.tile_id(), 0x02f1_0000);
        assert!(!LandfillOccupantInterface::is_empty_landfill_tile(&*o));
    }
}

/// Behaviour: a record whose base occupant part has another version is refused, leaving the landfill fields alone.
/// Why: the original returns false as soon as the base occupant's Read fails.
#[test]
fn read_refuses_a_bad_base_occupant() {
    let (seg, mut b) = saved(5, 1, [16.0, 0.0, 16.0], true);
    b[2] = 5;
    seg.set_record(T, G, I, b);
    let o = LandfillOccupant::new_com();
    assert!(!seg.read(&*o, T, G, I));
    assert_eq!(o.tile_id(), 0x02f1_0000);
    assert_eq!(position(&o), [0.0; 3]);
}

/// Behaviour: a record cut short fails to load.
/// Why: the result is the stream's error state, which a short read sets.
#[test]
fn truncated_record_fails() {
    for cut in [1, 5, TAIL] {
        let (seg, mut b) = saved(5, 1, [16.0, 0.0, 16.0], true);
        b.truncate(b.len() - cut);
        seg.set_record(T, G, I, b);
        assert!(!seg.read(&*LandfillOccupant::new_com(), T, G, I), "cut {cut}");
    }
}

/// Behaviour: an empty record fails to load.
/// Why: the version read fails and leaves 0, which is not 3.
#[test]
fn empty_record_fails() {
    let seg = RamSegment::new();
    seg.set_record(T, G, I, Vec::new());
    assert!(!seg.read(&*LandfillOccupant::new_com(), T, G, I));
}
