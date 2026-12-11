//! Covers `HideWindow` and the sheet choice made by `ShowWindow` on real av_win windows: the dialog and the four budget windows under one parent, built the way the script builds them (`f20->AsWin()->GetParentWin()`).
use super::*;

fn win(parent: &WinRef, id: u32) -> WinRef {
    let w: WinRef = av_win::controls::r#gen::WinGen::new();
    w.init();
    w.set_id(id);
    parent.child_add(&w);
    w
}

/// The budget proc with its dialog and the windows `HideWindow` touches; all start visible. The
/// returned manager keeps the windows valid (`ChildAdd` asks it).
fn budget() -> (Rc<BudgetUIWinProc>, WinRef, Rc<av_win::mgr::WindowManager>) {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().expect("main window");
    let parent = win(&main, 0x0a3a_c0fe);
    let p = BudgetUIWinProc::zeroed();
    *p.win.borrow_mut() = Some(win(&parent, 0x0a3a_c0ff));
    for id in HIDE_WINDOW_IDS {
        win(&parent, id).set_flag(1, true);
    }
    (p, parent, wm)
}

fn shown(parent: &WinRef, id: u32) -> bool {
    parent.get_child_window_from_id_recursive(id).expect("budget window").get_flag(1)
}

/// The Mayor tab hides the budget (`HidePanel(1)` -> `ShowMayorSubPanel(0)` -> `HideWindow`), and the next Mayor tab shows it again (`ShowPanel(1)` -> `ShowMayorSubPanel` with the state at offset 0x52c equal to 65 -> `ShowWindow`).
/// `HideWindow` only clears flag 1 of the four windows and the byte at offset 0x1c5. The byte at offset 0x1bc is set to 1 by the expand button and survives hiding, so `ShowWindow` brings back the expanded sheet rather than the summary one.
#[test]
fn expanded_sheet_hidden_by_the_mayor_tab_comes_back_with_the_panel() {
    let (p, parent, _wm) = budget();
    p.st.borrow_mut().balance_sheet_page = true;
    p.st.borrow_mut().visible = true;

    p.hide_window();
    for id in HIDE_WINDOW_IDS {
        assert!(!shown(&parent, id), "HideWindow left 0x{id:08x} visible");
    }
    assert_eq!(p.st.borrow().visible, false);
    assert_eq!(p.st.borrow().balance_sheet_page, true, "HideWindow does not touch +0x1bc");

    p.show_sheet_of_page(&parent);
    assert!(shown(&parent, 0xaa3a_c001), "+0x1bc == 1 shows the expanded sheet");
    assert!(!shown(&parent, 0xaa3a_c000));
}

/// With `collapsed` set to false (the collapse button ID 0xaa3ac40f / 0x4a8879db), `ShowWindow`
/// shows the summary
/// sheet 0xaa3ac000 and hides the expanded one.
#[test]
fn summary_page_shows_the_summary_sheet() {
    let (p, parent, _wm) = budget();
    p.show_sheet_of_page(&parent);
    assert!(shown(&parent, 0xaa3a_c000));
    assert!(!shown(&parent, 0xaa3a_c001));
}
