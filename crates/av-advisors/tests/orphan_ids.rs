//! B0033: the catalog-view interface the tutorial's button enumerators QI for had a wrong ID (0x49d9b464).

use av_advisors::tutorial_ui_win_proc::IID_TUTORIAL_CATALOG_WIN;

/// The button-enable callback looks up the catalog view window by its ID. The alternate ID matched no window, so the tutorial never enabled or disabled catalog items.
#[test]
fn tutorial_catalog_iid_is_the_original_immediate() {
    assert_eq!(IID_TUTORIAL_CATALOG_WIN, 0x49d9_8264);
}
