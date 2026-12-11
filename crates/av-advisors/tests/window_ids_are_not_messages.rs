//! The advisor panel's window IDs are window IDs, not Message2 types (`av_api::msg::CATALOG`).

/// The 22 windows whose notification target becomes the advisor panel are none of them in the message catalog.
/// A catalog conversion wrongly turned them into messages (`Msgca19dd28`, ...).
/// The advisor window procedure passes them to a child-window lookup by ID, not to the message server.
#[test]
fn advisor_panel_window_ids_are_not_in_the_message_catalog() {
    let named: Vec<String> = av_advisors::advisor_ui_advisor_win_proc::NOTIFY_WIN_IDS
        .iter()
        .filter(|&&id| av_api::msg::CATALOG.iter().any(|&(v, _)| v == id))
        .map(|id| format!("{id:#010x}"))
        .collect();
    assert!(named.is_empty(), "window IDs in the message catalog: {named:?}");
}
