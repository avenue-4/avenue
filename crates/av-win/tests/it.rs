//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). Helper files included by #[path] are skipped.

// Each test file declares the shared helper modules it uses, so in this one-binary harness a helper file is
// loaded once per test file that needs it.
#![allow(clippy::duplicate_mod)]

#[path = "bmp.rs"]
mod bmp;
#[path = "btn.rs"]
mod btn;
#[path = "combo.rs"]
mod combo;
#[path = "controls_bridges.rs"]
mod controls_bridges;
#[path = "controls_together.rs"]
mod controls_together;
#[path = "core_routing.rs"]
mod core_routing;
#[path = "ctrl_mgr_factory.rs"]
mod ctrl_mgr_factory;
#[path = "custom.rs"]
mod custom;
#[path = "dlg.rs"]
mod dlg;
#[path = "dnd.rs"]
mod dnd;
#[path = "draw_support.rs"]
mod draw_support;
#[path = "file_browser.rs"]
mod file_browser;
#[path = "flat_rect.rs"]
mod flat_rect;
#[path = "folders.rs"]
mod folders;
#[path = "gen.rs"]
mod r#gen;
#[path = "gen_dlg.rs"]
mod gen_dlg;
#[path = "graph.rs"]
mod graph;
#[path = "graphic_path.rs"]
mod graphic_path;
#[path = "grid.rs"]
mod grid;
#[path = "grid_review.rs"]
mod grid_review;
#[path = "html_doc.rs"]
mod html_doc;
#[path = "html_set_url.rs"]
mod html_set_url;
#[path = "html_window.rs"]
mod html_window;
#[path = "ime.rs"]
mod ime;
#[path = "line_input.rs"]
mod line_input;
#[path = "list_box.rs"]
mod list_box;
#[path = "list_box_review.rs"]
mod list_box_review;
#[path = "message_encoding.rs"]
mod message_encoding;
#[path = "modal_framework.rs"]
mod modal_framework;
#[path = "msg_box.rs"]
mod msg_box;
#[path = "opt_grp.rs"]
mod opt_grp;
#[path = "outline.rs"]
mod outline;
#[path = "parsers.rs"]
mod parsers;
#[path = "pie_menu.rs"]
mod pie_menu;
#[path = "platform_events.rs"]
mod platform_events;
#[path = "question.rs"]
mod question;
#[path = "scrollbar.rs"]
mod scrollbar;
#[path = "scrollbar2.rs"]
mod scrollbar2;
#[path = "slider.rs"]
mod slider;
#[path = "spinner.rs"]
mod spinner;
#[path = "text.rs"]
mod text;
#[path = "text_edit.rs"]
mod text_edit;
#[path = "text_edit_string_helpers.rs"]
mod text_edit_string_helpers;
#[path = "text_ticker.rs"]
mod text_ticker;
#[path = "tooltip.rs"]
mod tooltip;
#[path = "tree_view.rs"]
mod tree_view;
#[path = "ui_scripts_real.rs"]
mod ui_scripts_real;
#[path = "utils.rs"]
mod utils;
#[path = "window_gate.rs"]
mod window_gate;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let helpers: &[&str] = &[];
    for e in std::fs::read_dir("tests").unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        if let Some(stem) = name.strip_suffix(".rs")
            && stem != "it"
            && !helpers.contains(&stem)
        {
            assert!(
                src.contains(&format!("mod {stem};")) || src.contains(&format!("mod r#{stem};")),
                "tests/{name} is not listed in tests/it.rs"
            );
        }
    }
}
#[path = "modal_dialog_close.rs"]
mod modal_dialog_close;
#[path = "orphan_ids.rs"]
mod orphan_ids;
