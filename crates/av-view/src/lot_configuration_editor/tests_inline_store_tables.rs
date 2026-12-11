use super::*;

/// Lays the original's stores (offset, value, width) into a buffer and reads `n` bytes from
/// `from` (the short `std::string`'s data starts at +1, the long one's heap buffer at +0).
fn decode(stores: &[(usize, u64, usize)], from: usize, n: usize) -> String {
    let mut b = [0u8; 32];
    for &(off, v, w) in stores {
        b[off..off + w].copy_from_slice(&v.to_le_bytes()[..w]);
    }
    String::from_utf8(b[from..from + n].to_vec()).unwrap()
}
/// A short string: the first byte is the size << 1.
fn short(l0: usize, stores: &[(usize, u64, usize)]) -> String {
    decode(stores, 1, l0 >> 1)
}

/// Each name against the stores of the original (cpp lines of the reference dump: the heap
/// buffers of rows 0 and 5 are 23 B, rows 1, 2, 4 are memcpy literals).
#[test]
fn names_match_the_inline_stores() {
    let z = &LOT_COMPAT_ZONE_NAMES;
    assert_eq!(
        z[0],
        decode(
            &[(0, 8317696905076764492, 8), (8, 7598528399710712937, 8), (15, 1852138601, 4), (19, 1818323316, 4)],
            0,
            23
        )
    );
    assert_eq!(z[1], "Medium Density Residential");
    assert_eq!(z[2], "High Density Residential");
    assert_eq!(
        z[3],
        short(
            44,
            &[
                (15, 1919249773, 4),
                (19, 1818323299, 4),
                (9, 544830569, 4),
                (13, 1835888451, 4),
                (1, 544698188, 4),
                (5, 1936614724, 4)
            ]
        )
    );
    assert_eq!(z[4], "Medium Density Commercial");
    assert_eq!(
        z[5],
        decode(
            &[(0, 7954839222801099080, 8), (8, 7885595279304714611, 8), (15, 1919249773, 4), (19, 1818323299, 4)],
            0,
            23
        )
    );
    assert_eq!(
        z[6],
        short(38, &[(9, 1684949280, 4), (13, 1920234357, 4), (1, 1869833554, 4), (5, 1701016181, 4), (17, 7102825, 4)])
    );
    assert_eq!(z[7], short(32, &[(9, 1953723748, 4), (13, 1818323314, 4), (1, 1751607628, 4), (5, 1850286196, 4)]));
    assert_eq!(z[8], short(32, &[(9, 1953723748, 4), (13, 1818323314, 4), (1, 1986094408, 4), (5, 1850286201, 4)]));
    assert_eq!(z[9], short(16, &[(1, 1768712525, 4), (5, 2037539188, 4)]));
    assert_eq!(z[10], short(14, &[(7, 116, 1), (5, 29295, 2), (1, 1886546241, 4)]));
    assert_eq!(z[11], short(14, &[(7, 116, 1), (5, 29295, 2), (1, 1885431123, 4)]));
    assert_eq!(z[12], short(18, &[(1, 1667330131, 4), (5, 1919905893, 4), (9, 116, 2)]));
    assert_eq!(z[13], short(18, &[(1, 1851870240, 4), (5, 1818846820, 4), (9, 108, 2)]));
    assert_eq!(z[14], short(32, &[(9, 1818850626, 4), (13, 1735289188, 4), (1, 1886350416, 4), (5, 543450480, 4)]));
    let w = &LOT_COMPAT_WEALTH_NAMES;
    assert_eq!(w[0], short(20, &[(1, 544698188, 4), (5, 1818322263, 4), (9, 26740, 2)]));
    assert_eq!(w[1], short(26, &[(6, 1700208749, 4), (10, 1752460385, 4), (1, 1768187213, 4), (5, 1461742965, 4)]));
    assert_eq!(w[2], short(22, &[(1, 1751607624, 4), (5, 1634031392, 4), (9, 6845548, 4)]));
    let p = &LOT_COMPAT_PURPOSE_NAMES;
    assert_eq!(p[0], short(18, &[(1, 1769170258, 4), (5, 1668179300, 4), (9, 101, 2)]));
    assert_eq!(p[1], short(16, &[(1, 1987208531, 4), (5, 1936024425, 4)]));
    assert_eq!(p[2], short(12, &[(5, 25955, 2), (1, 1768318543, 4)]));
    assert_eq!(p[3], short(14, &[(7, 109, 1), (5, 29545, 2), (1, 1920298836, 4)]));
    assert_eq!(p[4], short(22, &[(1, 1769105217, 4), (5, 1953264995, 4), (9, 6648437, 4)]));
    assert_eq!(p[5], short(20, &[(1, 1668248144, 4), (5, 1769173861, 4), (9, 26478, 2)]));
    assert_eq!(p[6], short(26, &[(6, 1970561889, 4), (10, 1735289202, 4), (1, 1970168141, 4), (5, 1952670054, 4)]));
    assert_eq!(p[7], short(18, &[(1, 1751607624, 4), (5, 1667585056, 4), (9, 104, 2)]));
}

/// The ids and the key (the original's signed literals).
#[test]
fn ids_match_the_decompile() {
    assert_eq!(u64::from(COMPAT_KEY.group_id) * (1 << 32), (-7593061618762645504i64).cast_unsigned());
    assert_eq!(COMPAT_KEY.instance_id.cast_signed(), -383369907);
    assert_eq!(COMPAT_ID.cast_signed(), -383366327);
    assert_eq!(COMPAT_WATER_BTN.cast_signed(), 692081627);
    assert_eq!(COMPAT_SLOPE_BEFORE_FOUNDATION.cast_signed(), 692081626);
    assert_eq!(COMPAT_MAX_SLOPE.cast_signed(), -373717403);
    assert_eq!(COMPAT_MIN_SLOPE.cast_signed(), -373717402);
    assert_eq!(COMPAT_GROWTH_STAGE.cast_signed(), -910589495);
    assert_eq!(COMPAT_ZONE_GRID.cast_signed(), 1228952384);
    assert_eq!(COMPAT_WEALTH_GRID.cast_signed(), 1228952386);
    assert_eq!(COMPAT_PURPOSE_GRID.cast_signed(), 1228952387);
    assert_eq!(COMPAT_ROAD_BTN_BASE.cast_signed(), -901082470);
    assert_eq!(COMPAT_SPINNER_FLAG, 16384);
}

/// Row i is selected by bit i + 1 (cpp: `& 2` for row 0 up to `(short)word < 0` for row 14 of
/// the zone grid); bit 0 is never shown.
#[test]
fn row_i_is_bit_i_plus_1() {
    let mut bits = vec![false; 16];
    bits[0] = true;
    bits[15] = true;
    assert!(!lot_compat_bit(&bits, 0));
    assert!(lot_compat_bit(&bits, 14));
    assert!(!lot_compat_bit(&bits, 15));
    assert!(!lot_compat_bit(&[], 0));
}

/// `f64 = (u8)v; if (f64 <= 1) f64 = 1` (cpp: v406/v407 unsigned char).
#[test]
fn growth_stage_is_a_byte_at_least_1() {
    assert_eq!(lot_compat_growth_stage(0), 1);
    assert_eq!(lot_compat_growth_stage(1), 1);
    assert_eq!(lot_compat_growth_stage(2), 2);
    assert_eq!(lot_compat_growth_stage(255), 255);
    assert_eq!(lot_compat_growth_stage(256), 1);
    assert_eq!(lot_compat_growth_stage(-1), 255);
}

/// A real WinGrid filled and read back: the selected rows become bits row + 1, the others
/// (and the bits not shown, like bit 0) are cleared.
#[test]
fn grid_round_trip() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let g = av_win::controls::grid::WinGrid::new();
    let mut bits = vec![false; 9];
    bits[0] = true;
    bits[2] = true;
    bits[8] = true;
    fill_lot_compat_grid(&*g, &LOT_COMPAT_PURPOSE_NAMES, &bits);
    assert_eq!(g.get_cell_text_value(0, 0).as_deref(), Some("1"));
    assert_eq!(g.get_cell_text_value(1, 7).as_deref(), Some("High Tech"));
    assert_eq!(g.get_selection_count(), 2);
    g.add_cell_to_selection(0, 4, true);
    read_lot_compat_grid(&*g, &mut bits);
    let set: Vec<usize> = bits.iter().enumerate().filter(|(_, b)| **b).map(|(i, _)| i).collect();
    assert_eq!(set, vec![2, 5, 8]);
}
