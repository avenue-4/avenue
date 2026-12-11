use super::*;

/// Uses layer `layer - 1`. Any layer outside 0..12 is treated as 0 (unsigned comparison), and the vector grows to fit it. The key is `pt << 24 | a5 << 8 | a6`, which is the automata-count key with byte 2 masked out (`& 0xff00ffff`). A new entry `{key, 0, 0, 0}` is appended at the end, and the following search does the same. Entries are 16 B, and `FrequencyEntry` is 12 B. Serialised counts are the byte span divided by 16 for entries and by 12 for `FrequencyEntry`.
#[test]
fn lane_entry_layer_index_and_find_or_push() {
    let ti = TileInfo::default();
    let p = lane_entry(&ti, 3, lane_key(2, 1, 0));
    assert_eq!(ti.lane_ticks.borrow().len(), 3);
    assert_eq!(lane_entry(&ti, 3, lane_key(2, 1, 0)), p);
    // SAFETY: `p` is the entry `lane_entry` just returned, inside `ti.lane_ticks`, which nothing resizes meanwhile.
    unsafe { (*p).tick = 5.0 };
    assert_eq!(
        ti.lane_ticks.borrow()[2],
        vec![LaneTickEntry { key: 0x0200_0100, tick: 5.0, autos_per_second: 0.0, count: 0 }]
    );
    let _ = lane_entry(&ti, 0, 7);
    let _ = lane_entry(&ti, 13, 8);
    let _ = lane_entry(&ti, 12, 9);
    let lt = ti.lane_ticks.borrow();
    assert_eq!(lt[0].iter().map(|e| e.key).collect::<Vec<_>>(), vec![7, 8]);
    assert_eq!(lt.len(), 12);
    assert_eq!(lt[11][0].key, 9);
    assert_eq!(lane_key(2, 1, 3), 0x0200_0103);
    assert_eq!(0x02ab_0103 & AUTOMATA_COUNT_KEY_MASK, 0x0200_0103);
    assert_eq!(std::mem::size_of::<LaneTickEntry>(), 16);
    assert_eq!(std::mem::size_of::<FrequencyEntry>(), 12);
}

/// Returns the entry for the given path type. If none exists, appends `{pt, 0, 0}` at the end (a 12 B entry).
#[test]
fn freq_entry_find_or_push() {
    let ti = TileInfo::default();
    let a = freq_entry(&ti, 3);
    assert_eq!(freq_entry(&ti, 3), a);
    let b = freq_entry(&ti, 5);
    // SAFETY: `b` is the entry `freq_entry` just returned, inside `ti.freq`, which nothing resizes meanwhile.
    unsafe { (*b).count = 2 };
    assert_eq!(
        *ti.freq.borrow(),
        vec![
            FrequencyEntry { path_type: 3, autos_per_second: 0.0, count: 0 },
            FrequencyEntry { path_type: 5, autos_per_second: 0.0, count: 2 }
        ]
    );
}

/// Returns how many weights are above 1e-5. An edge holding all the weight comes out first, since its `weight / total` is 1.0, which is at least the uniform random draw. Each edge is emitted once: the chosen edge's weight becomes -1.0. The last of the zero-weight edges is emitted with probability 1/1. Negative weights never enter the selection (`v18 >= 0` check).
#[test]
fn choose_weighted_edge_single_weight_first() {
    let m = TrafficNetworkMap::new();
    for seed in [1u32, 2, 3, 77] {
        m.random.borrow_mut().seed(seed);
        let mut out = [9u8; 4];
        assert_eq!(m.choose_weighted_edge(&[0.0, 2.0, 0.0, 0.0], &mut out), 1);
        assert_eq!(out[0], 1);
        let mut s = out;
        s.sort_unstable();
        assert_eq!(s, [0, 1, 2, 3]);
    }
    let mut out = [9u8; 4];
    assert_eq!(m.choose_weighted_edge(&[-1.0, -1.0, -1.0, 4.0], &mut out), 1);
    assert_eq!(out, [3, 9, 9, 9]);
}
