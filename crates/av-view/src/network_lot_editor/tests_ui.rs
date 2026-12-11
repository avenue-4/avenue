use super::*;

/// Lays the original's stores (offset, value, width) into a `std::string` buffer and reads the
/// short string (size << 1 in byte 0, data from +1) or `n` bytes from +0 (a heap buffer).
fn decode(stores: &[(usize, u64, usize)], from: usize, n: usize) -> String {
    let mut b = [0u8; 32];
    for &(off, v, w) in stores {
        b[off..off + w].copy_from_slice(&v.to_le_bytes()[..w]);
    }
    String::from_utf8(b[from..from + n].to_vec()).unwrap()
}

/// Checks the menu items and wealth rows against the values the reference layout stores: the first field is 32, item 1 lives in a heap buffer with its field at offset 28, the "---" separator uses 2960685, item 4 uses 30, item 5 uses 40, and item 2 is copied from a literal.
#[test]
fn inline_strings_match_the_decompile() {
    let m = &NETWORK_EDIT_AREA_MENU;
    assert_eq!(
        m[0],
        decode(&[(0, 32, 1), (9, 1869771886, 4), (13, 693316972, 4), (1, 1702256979, 4), (5, 1866672160, 4)], 1, 16)
    );
    assert_eq!(
        m[1],
        decode(
            &[
                (16, 7379544170876923762, 8),
                (8, 8389765490064502318, 8),
                (0, 3347090555463426387, 8),
                (24, 693316980, 4)
            ],
            0,
            28
        )
    );
    assert_eq!(m[2], "Save a Copy As... (Control-Alt-S)");
    for i in [3, 7, 10, 13] {
        assert_eq!(m[i], decode(&[(1, 2960685, 4)], 1, 3));
    }
    assert_eq!(m[4], decode(&[(8, 3327648187835043360, 8), (1, 2338616479264826707, 8)], 1, 30 >> 1));
    assert_eq!(
        m[5],
        decode(&[(9, 7162246575264854639, 8), (1, 8607616174038213971, 8), (17, 1682514021, 4)], 1, 40 >> 1)
    );
    let w = &NETWORK_WEALTH_NAMES;
    assert_eq!(w[0], decode(&[(1, 1461743438, 4), (5, 1953259877, 4), (9, 104, 2)], 1, 18 >> 1));
    assert_eq!(w[1], decode(&[(1, 544698188, 4), (5, 1818322263, 4), (9, 26740, 2)], 1, 20 >> 1));
    assert_eq!(
        w[2],
        decode(&[(6, 1700208749, 4), (10, 1752460385, 4), (1, 1768187213, 4), (5, 1461742965, 4)], 1, 26 >> 1)
    );
    assert_eq!(w[3], decode(&[(1, 1751607624, 4), (5, 1634031392, 4), (9, 6845548, 4)], 1, 22 >> 1));
}

/// The IDs (the original's signed literals and the `movl $imm` of the machine code).
#[test]
fn ids_match_the_decompile() {
    assert_eq!(u64::from(COMPAT_UI_SCRIPT_KEY.group_id) * (1 << 32), (-7593061618762645504i64).cast_unsigned());
    assert_eq!(COMPAT_UI_SCRIPT_KEY.instance_id, 1238719592);
    assert_eq!(ID_COMPAT_UI_WIN, 1238719592);
    assert_eq!(COMPAT_TILE_BTN_BASE, 1238721904);
    // The tile button id is `4 * row + (1238721904 + col)`: the row scaled by four, plus a base offset, plus the column.
    assert_eq!(compat_tile_btn_id(0, 0), 0x49d5_6570);
    assert_eq!(compat_tile_btn_id(3, 2), 0x49d5_6570 + 11);
    assert_eq!(COMPAT_ROTATION_BTN_BASE.cast_signed(), -1942235431);
    assert_eq!(ID_COMPAT_FLIP_OPT_GRP, 742278441);
    assert_eq!(av_win::controls::opt_grp::IID_IGZWINOPTGRP.cast_signed(), -1590465344);
    assert_eq!(ID_COMPAT_PERIOD_SPINNER.cast_signed(), -1434338698);
    assert_eq!(ID_COMPAT_MIN_SLOPE_SPINNER.cast_signed(), -1441687442);
    assert_eq!(ID_COMPAT_MAX_SLOPE_SPINNER.cast_signed(), -1441687441);
    assert_eq!(ID_COMPAT_ZONE_GRID, 1228952384);
    assert_eq!(ID_COMPAT_WEALTH_GRID, 1228952386);
    assert_eq!(IID_IGZWINGRID.cast_signed(), -626607682);
    assert_eq!(COMPAT_SPINNER_FLAG, 16384);
    assert_eq!(ID_TILE_UI_OK, 1119339350);
}

/// The flip rule: the stored row byte is zero-extended and incremented before being passed to `SetValue`, so 255 becomes 256. Converting back adds 255 and stores the result as a byte. The tile bit is tested with `btl` on the zero-extended row byte, so bit `col` of that row is checked.
#[test]
fn flip_rule_and_tile_bits() {
    assert_eq!(flip_rule_to_opt(0), 1);
    assert_eq!(flip_rule_to_opt(2), 3);
    assert_eq!(flip_rule_to_opt(255), 256);
    assert_eq!(opt_to_flip_rule(1), 0);
    assert_eq!(opt_to_flip_rule(3), 2);
    assert_eq!(opt_to_flip_rule(0), 255);
    assert!(compat_tile_bit(0b0100, 2));
    assert!(!compat_tile_bit(0b0100, 1));
    assert!(!compat_tile_bit(0x0f, 4));
}
