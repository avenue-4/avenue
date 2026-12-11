//! Saving and loading the aura simulator.

use super::tests_support::*;
use super::*;
use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::sim_grid::SimGrid;
use av_testkit::RamSegment;
use av_testkit::ram::OBJECT_GROUP;

const KEY: (u32, u32, u32) = (CLSID_AURA_SIMULATOR, 0, 1);

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    let i8s = Serializable::get_gzclsid(&*SimGrid::<i8>::new());
    let i16s = Serializable::get_gzclsid(&*SimGrid::<i16>::new());
    seg.register_class(i8s, || SimGrid::<i8>::new() as Rc<dyn Serializable>);
    seg.register_class(i16s, || SimGrid::<i16>::new() as Rc<dyn Serializable>);
    seg
}

fn filled() -> Rc<AuraSimulator> {
    let s = AuraSimulator::new();
    for (slot, v) in [(&s.aura_grid, 1i8), (&s.grid_68, 2), (&s.transient_aura_grid, 3), (&s.grid_78, 4)] {
        *slot.borrow_mut() = Some(grid::<i8>(4, 8, v));
    }
    for (slot, v) in [(&s.park_map, 500i16), (&s.grid_80, 600), (&s.landmark_map, 700)] {
        *slot.borrow_mut() = Some(grid::<i16>(4, 8, v));
    }
    s.grid_map.borrow_mut().insert(42, Some(grid::<i16>(4, 8, -42)));
    s.set_value_d0(11);
    s.set_mayor_rating(-12);
    s.st.borrow_mut().max_rating_point = GridPoint { x: 6, y: 2 };
    s.set_max_rating(90);
    s.st.borrow_mut().min_rating_point = GridPoint { x: 2, y: 6 };
    s.set_min_rating(-90);
    s.st.borrow_mut().hotspot_list.push_back(Hotspot { x: 1, z: 2, value: 30 });
    s.st.borrow_mut().hotspot_list.push_back(Hotspot { x: 3, z: 4, value: 50 });
    s
}

/// Behaviour: records older than version 8 are refused. Why: the original returns false before reading anything else.
#[test]
fn old_records_are_rejected() {
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, 7u16.to_le_bytes().to_vec());
    let b = AuraSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.aura_grid.borrow().is_none());
}

/// A version-8 record: seven grids, one extra grid, the rating fields and no hotspots.
struct Version8;
impl Object for Version8 {}
impl Serializable for Version8 {
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(8);
        for _ in 0..7 {
            write_serializable_rc(s, None::<&Rc<dyn SimGridInterface<i8>>>);
        }
        let extra = grid::<i16>(4, 8, 1);
        write_serializable_rc(s, Some(&extra));
        for v in [21, 22, 23, 24] {
            s.set_sint32(v);
        }
        s.set_sint16(25);
        s.set_sint32(26);
        s.set_sint32(27);
        s.set_sint16(28);
        s.set_uint32(0);
        !s.get_error()
    }
    fn read(&self, _s: &dyn IStream) -> bool {
        false
    }
    framework::gzclsid! {
        /// The aura simulator's class.
        return CLSID_AURA_SIMULATOR
    }
}

/// Behaviour: a version-8 city loads and is marked for rebuilding its landmark grids. Why: the original reads one obsolete grid instead of the keyed grids, discards it and sets a flag.
#[test]
fn version_8_records_load_and_set_the_rebuild_flag() {
    let seg = segment();
    assert!(seg.write(&Version8, KEY.0, KEY.1, KEY.2));
    let b = AuraSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.loaded_version8());
    assert!(b.grid_map.borrow().is_empty());
    assert_eq!((b.value_d0(), b.mayor_rating()), (21, 22));
    assert_eq!((b.max_rating(), b.min_rating()), (25, 28));
}

/// Gives each of the four byte grids a cell value nothing else in the record holds, so a grid body can be told apart.
fn mark_grids(a: &AuraSimulator) {
    for (slot, v) in [(&a.aura_grid, 0x71i8), (&a.grid_68, 0x72), (&a.transient_aura_grid, 0x73), (&a.grid_78, 0x74)] {
        put(&slot.borrow().clone().unwrap(), 1, 1, v);
    }
}

/// The main record the original's Write produces for `filled()`: the object ids of the seven grids in the
/// original's order, then the keyed grid, the ratings and the hotspots (little endian).
fn golden_record() -> Vec<u8> {
    let mut e: Vec<u8> = Vec::new();
    let u32le = |e: &mut Vec<u8>, v: u32| e.extend_from_slice(&v.to_le_bytes());
    let i32le = |e: &mut Vec<u8>, v: i32| e.extend_from_slice(&v.to_le_bytes());
    e.extend_from_slice(&9u16.to_le_bytes()); // version
    for id in 1..=7u32 {
        u32le(&mut e, id); // aura grid, park map, grid 0x80, grid 0x68, transient aura grid, grid 0x78, landmark map
    }
    u32le(&mut e, 1); // keyed grid count
    u32le(&mut e, 42); // key
    u32le(&mut e, 8); // its grid
    i32le(&mut e, 11); // value at 0xd0
    i32le(&mut e, -12); // mayor rating
    i32le(&mut e, 6); // max rating point x
    i32le(&mut e, 2); // max rating point y
    e.extend_from_slice(&90i16.to_le_bytes()); // max rating (16 bits)
    i32le(&mut e, 2); // min rating point x
    i32le(&mut e, 6); // min rating point y
    e.extend_from_slice(&(-90i16).to_le_bytes()); // min rating (16 bits)
    u32le(&mut e, 2); // hotspot count
    for v in [1, 2, 30, 3, 4, 50] {
        i32le(&mut e, v); // hotspot x, z, value
    }
    e
}

/// Behaviour: the aura simulator saves its seven grids in the order aura grid, park map, grid 0x80, grid 0x68, transient grid, grid 0x78, landmark map, then the keyed grids and the ratings.
/// Why: the original Write emits the grids in that order (the park map and grid 0x80 come before grid 0x68), then the department grids by key, the rating fields and the hotspots.
#[test]
fn write_matches_original_byte_layout() {
    let a = filled();
    mark_grids(&a);
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg.record(KEY.0, KEY.1, KEY.2).unwrap(), golden_record());
    let i8s = Serializable::get_gzclsid(&*SimGrid::<i8>::new());
    let i16s = Serializable::get_gzclsid(&*SimGrid::<i16>::new());
    let body = |clsid: u32, id: u32| seg.record(clsid, OBJECT_GROUP, id).expect("grid record");
    // Object ids 1..=7 follow the write order: byte grid markers 0x71 (id 1), 0x72 (id 4), 0x73 (id 5), 0x74 (id 6).
    for (id, marker) in [(1u32, 0x71u8), (4, 0x72), (5, 0x73), (6, 0x74)] {
        assert!(body(i8s, id).contains(&marker), "grid {id} holds marker {marker:#x}");
    }
    for (id, marker) in [(2u32, 500i16), (3, 600), (7, 700), (8, -42)] {
        let pat = marker.to_le_bytes();
        assert!(body(i16s, id).windows(2).any(|w| w == pat), "grid {id} holds marker {marker}");
    }
}

/// Behaviour: a record laid out like the original's Write fills the rating fields, the keyed grid and the hotspots from their own positions.
/// Why: the original Read consumes the bytes in the order its Write produced them.
#[test]
fn read_of_original_byte_layout_fills_fields() {
    let a = filled();
    mark_grids(&a);
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2)); // creates the grid records the ids point at
    seg.set_record(KEY.0, KEY.1, KEY.2, golden_record());
    let b = AuraSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let grid8 = |s: &Grid8| get(&s.borrow().clone().unwrap(), 1, 1);
    let grid16 = |s: &Grid16| get(&s.borrow().clone().unwrap(), 1, 1);
    assert_eq!(
        (grid8(&b.aura_grid), grid8(&b.grid_68), grid8(&b.transient_aura_grid), grid8(&b.grid_78)),
        (0x71, 0x72, 0x73, 0x74)
    );
    assert_eq!((grid16(&b.park_map), grid16(&b.grid_80), grid16(&b.landmark_map)), (500, 600, 700));
    assert_eq!(get(&b.grid_map.borrow()[&42].clone().unwrap(), 0, 0), -42);
    assert_eq!((b.value_d0(), b.mayor_rating()), (11, -12));
    assert_eq!(b.st.borrow().max_rating_point, GridPoint { x: 6, y: 2 });
    assert_eq!(b.max_rating(), 90);
    assert_eq!(b.st.borrow().min_rating_point, GridPoint { x: 2, y: 6 });
    assert_eq!(b.min_rating(), -90);
    assert_eq!(
        b.st.borrow().hotspot_list.iter().copied().collect::<Vec<_>>(),
        vec![Hotspot { x: 1, z: 2, value: 30 }, Hotspot { x: 3, z: 4, value: 50 }]
    );
}
