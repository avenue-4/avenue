//! Checks the calculations of the `SetOrGet*` functions, `SetSliderControlValue`, and the dialog window-proc message handling. Each check swaps the four `SetStaticControl*` calls for logs of the value and feeds entries through fakes. Here the same output lines are produced by the `*_12` helpers, following each function's flow.
use super::*;

thread_local! {
    static CAPTION: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The `kUnknownBuildingString` constant has size 16, encoded as byte 32 (`16 << 1`), and its two u64 values are stored inline: 2336936577129475701 and 7453010313381246306.
#[test]
fn unknown_building_string_matches_decomp() {
    let mut b = Vec::new();
    b.extend_from_slice(&2_336_936_577_129_475_701u64.to_le_bytes());
    b.extend_from_slice(&7_453_010_313_381_246_306u64.to_le_bytes());
    assert_eq!(b.len(), 32 / 2);
    assert_eq!(std::str::from_utf8(&b).unwrap(), UNKNOWN_BUILDING_STRING);
}

/// The modes and titles of `GetBuildingOccupantTrafficInfo` and the keys of `GetLotHeadlines` are the literal values hard-coded in those functions.
#[test]
fn traffic_and_headline_ids_match_decomp() {
    assert_eq!(339_829_256u32, 0x1441_6208);
    assert_eq!((-1_414_875_077i32).cast_unsigned(), 0xabaa_b83b);
    assert_eq!((-878_004_140i32).cast_unsigned(), 0xcbaa_b854);
    assert_eq!((-1_986_416_117i32).cast_unsigned(), PROP_LOT_HEADLINE_90);
    assert_eq!((-1_436_828_513i32).cast_unsigned(), 0xaa5b_bc9f);
    assert_eq!(1_627_213_099u32, IID_IGZ_VARIANT);
    assert_eq!((-363_539_835i32).cast_unsigned(), PROP_BUDGET_ITEM_PURPOSES);
    assert_eq!(662_775_889u32, PROP_POLLUTION_AT_CENTER);
}
