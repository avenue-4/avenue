use super::*;

/// Matches C-style conversion of `double` to `unsigned long`: negative values truncate to i64 (−1.5 → 0xffff...ff), NaN and values ≥ 2^64 produce the integer indefinite 0x8000000000000000, and values in [2^63, 2^64) go through a subtraction.
#[test]
fn d2u64_matches_clang_sequence() {
    assert_eq!(d2u64(0.0), 0);
    assert_eq!(d2u64(41.9), 41);
    assert_eq!(d2u64(-1.5), u64::MAX);
    assert_eq!(d2u64(f64::NAN), 0x8000_0000_0000_0000);
    assert_eq!(d2u64(9.223_372_036_854_776e18), 0x8000_0000_0000_0000);
    assert_eq!(d2u64(1.5e19), 15_000_000_000_000_000_000);
    assert_eq!(d2u64(2.0e19), 0x8000_0000_0000_0000 ^ 0x8000_0000_0000_0000);
    assert_eq!(d2u64(-1.0e19), 0x8000_0000_0000_0000);
}

#[test]
fn ids_from_binary() {
    assert_eq!(IID_IGZ_WIN_MESSAGE_FILTER, (-961_646_459i32).cast_unsigned());
    assert_eq!(CMD_TOOL_BUTTON, 678_582_774);
    assert_eq!(CMD_TOOL_PLOP, 1_238_995_924);
}

/// The vector the game reads already contains the UI extensions: both static initializers run before `main`, the core advisor entries first and then the UI ones.
/// Without them the advisors' text links (`game.tool_plop_zone(...)`, run by the link handler) call a nil field and do nothing. A fresh thread gets a fresh vector.
#[test]
fn first_use_has_the_ui_extensions() {
    let names = std::thread::spawn(|| with_g_lua_extensions(|v| v.iter().map(|e| e.name).collect::<Vec<_>>()))
        .join()
        .expect("thread");
    assert_eq!(names.len(), 38 + 9, "{names:?}");
    assert_eq!(&names[38..40], &["tool_plop_network", "tool_plop_zone"]);
}

/// The UI collector appends its 9 entries after the 38 core entries, in constructor order, with
/// the byte at that position zeroed.
#[test]
fn collector_appends_in_order() {
    crate::advice_api::global_init();
    global_init();
    let names: Vec<(&str, bool)> = with_g_lua_extensions(|v| v.iter().skip(38).map(|e| (e.name, e.global)).collect());
    let want = [
        "tool_plop_network",
        "tool_plop_zone",
        "tool_plop_building",
        "tool_plop_flora",
        "tool_button",
        "window_budget",
        "window_map",
        "window_query",
        "window_graph",
    ];
    assert_eq!(names, want.iter().map(|&n| (n, false)).collect::<Vec<_>>());
}
