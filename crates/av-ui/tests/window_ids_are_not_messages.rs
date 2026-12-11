//! The dialogs' window and control IDs are window IDs, not Message2 types: they stay in each
//! dialog's own table and out of the message catalog (`av_api::msg::CATALOG`).

use av_iface::msg::CATALOG;

fn in_catalog(id: u32) -> bool {
    CATALOG.iter().any(|&(v, _)| v == id)
}

/// The children that the video preferences dialog, the budget, and the graphs view link to their dialog are window IDs of that dialog's own tables, not entries in the catalog.
/// Why: an earlier catalog codemod turned 59+ of them into messages (e.g. `Msgea57da6f`), but these IDs are looked up as child windows by ID, not sent through the message server.
#[test]
fn dialog_window_ids_are_not_in_the_message_catalog() {
    use av_ui::{budget_ui_win_proc as budget, graphs_view_win_proc as graphs, video_preferences as video};
    let ids = video::id::NOTIFY
        .iter()
        .chain(budget::INIT_NOTIFY_IDS.iter())
        .chain(budget::INIT_NOTIFY_IDS_2.iter())
        .chain([graphs::ID_NOTIFY_28, graphs::ID_NOTIFY_30, graphs::ID_NOTIFY_BOTH].iter());
    let named: Vec<String> = ids.filter(|&&id| in_catalog(id)).map(|id| format!("{id:#010x}")).collect();
    assert!(named.is_empty(), "window IDs in the message catalog: {named:?}");
}
