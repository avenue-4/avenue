//! The plain-data records of the traffic map: `Send + Sync`, a byte-identical save round trip, typed load errors
//! and the safe automaton counters.
use super::*;
use av_testkit::RamSegment;

fn assert_send_sync<T: Send + Sync>() {}

const KEY: (u32, u32, u32) = (0x1234_5678, 0x2, 0x3);

/// Serializable stand-in that runs the map's checked read and keeps its result.
struct ReadProbe {
    map: Rc<TrafficNetworkMap>,
    result: RefCell<Option<Result<(), LoadError>>>,
}

impl Object for ReadProbe {
    framework::interfaces! { ReadProbe {
        dyn Serializable,
        dyn Object,
    } }
}

impl Serializable for ReadProbe {
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.map.write(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        let r = self.map.read_checked(istream);
        let ok = r.is_ok();
        *self.result.borrow_mut() = Some(r);
        ok
    }
    fn get_gzclsid(&self) -> u32 {
        0
    }
}

fn load(bytes: Vec<u8>) -> (Rc<TrafficNetworkMap>, Result<(), LoadError>) {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
    let probe = ReadProbe { map: TrafficNetworkMap::new(), result: RefCell::new(None) };
    seg.read(&probe, KEY.0, KEY.1, KEY.2);
    let r = probe.result.borrow_mut().take().expect("read ran");
    (probe.map, r)
}

fn header(version: u16, n_tiles: u32) -> Vec<u8> {
    let mut b = version.to_le_bytes().to_vec();
    b.extend(n_tiles.to_le_bytes());
    b
}

fn two_by_two_map() -> Rc<TrafficNetworkMap> {
    let map = TrafficNetworkMap::new();
    {
        let mut st = map.st.borrow_mut();
        st.cell_count_x = 2;
        st.cell_count_z = 2;
        st.street_cycle_time = 1.5;
        st.avenue_cycle_time = 2.5;
        st.visible_x2 = 9;
    }
    *map.tiles.borrow_mut() = Some(vec![None; 4]);
    let ti = Rc::new(TileInfo::default());
    *ti.data.borrow_mut() = TileData {
        purpose_mask_50: 0x11,
        wealth_mask: 0x2200,
        purpose_mask_58: 0x33_0000,
        a5c: [1, 2, 3, 4],
        trip_edge_density: [[5, 6, 7, 8]; 4],
    };
    ti.lane_ticks.borrow_mut().push(vec![LaneTickEntry { key: 0x0100_0203, tick: 4.5, ..LaneTickEntry::default() }]);
    ti.freq.borrow_mut().push(FrequencyEntry { path_type: 3, autos_per_second: 1.25, count: 6 });
    map.append_tile(2, &ti);
    map
}

/// Behaviour: the extracted map state and the tile data are `Send + Sync`. Why: they hold only plain data.
#[test]
fn plain_records_are_send_and_sync() {
    assert_send_sync::<TrafficNetworkMapState>();
    assert_send_sync::<TileData>();
}

/// Behaviour: a map with a tile saves, loads and saves again to identical bytes, with the same tile data. Why: the save format must stay exactly the original's.
#[test]
fn save_load_save_is_byte_identical() {
    let map = two_by_two_map();
    let seg = RamSegment::new();
    assert!(seg.write(&*map, KEY.0, KEY.1, KEY.2));
    let first = seg.record(KEY.0, KEY.1, KEY.2).expect("record");
    let (back, r) = load(first.clone());
    assert_eq!(r, Ok(()));
    {
        let mut st = back.st.borrow_mut();
        st.cell_count_x = 2;
        st.cell_count_z = 2;
    }
    let seg2 = RamSegment::new();
    assert!(seg2.write(&*back, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg2.record(KEY.0, KEY.1, KEY.2).expect("record"), first);
    let ti = back.tiles.borrow().as_ref().expect("table")[2].clone().expect("tile 2");
    assert_eq!(ti.data.borrow().a5c, [1, 2, 3, 4]);
    assert_eq!(ti.data.borrow().purpose_mask_58, 0x33_0000);
    assert_eq!(back.st.borrow().street_cycle_time, 1.5);
    assert_eq!(back.st.borrow().visible_x2, 9);
}

/// Behaviour: a version below 3 is `UnsupportedVersion`, an oversized table count is `CountExceedsLimit`, a short stream is `StreamError`. Why: the reader must refuse bad saves without panicking.
#[test]
fn bad_version_count_and_truncation_are_typed_errors() {
    let (_, r) = load(header(2, 0));
    assert_eq!(r, Err(LoadError::UnsupportedVersion { expected: 3, got: 2 }));
    let (_, r) = load(header(3, u32::MAX));
    assert_eq!(r, Err(LoadError::CountExceedsLimit { count: u32::MAX, max: MAX_TILE_CELLS }));
    let (_, r) = load(vec![3]);
    assert_eq!(r, Err(LoadError::StreamError));
}

/// Behaviour: the walk's running total lives in one tile's data and reads back as that same value. Why: the walk may loop back to its own tile, and the safe accumulator has to see the updated value.
#[test]
fn automaton_counters_saturate_without_raw_pointers() {
    let ti = TileInfo::default();
    let key = 0x0100_0203;
    for _ in 0..3 {
        with_lane_entry(&ti, 1, key, |e| bump_count(&mut e.count, true));
    }
    assert_eq!(with_lane_entry(&ti, 1, key, |e| e.count), 3);
    with_lane_entry(&ti, 1, key, |e| e.count = u16::MAX);
    with_lane_entry(&ti, 1, key, |e| bump_count(&mut e.count, true));
    assert_eq!(with_lane_entry(&ti, 1, key, |e| e.count), u16::MAX);
    with_freq_entry(&ti, 1, |e| bump_count(&mut e.count, false));
    assert_eq!(with_freq_entry(&ti, 1, |e| e.count), 0);
    // The pointer API still addresses the same entries.
    let p = lane_entry(&ti, 1, key);
    assert_eq!(with_lane_entry(&ti, 1, key, |e| std::ptr::from_mut(e)), p);
}
