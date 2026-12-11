//! Exercises `RestoreDeals`, `CreateSubBudgetWindow`, `end_dialog` and `on_shutdown` using real av_win windows.
use super::*;

thread_local! { static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }

/// Creates the sub-budget window and places it in `out`.
/// Window flags: 0x100 set, `0x1_0000` cleared, 4 set, 0x800 cleared.
/// Sets the window ID to 0x423278f, and three fields hold a, c, b.
#[test]
fn create_sub_budget_window_flags_id_and_fields() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let s = SubBudgetWindow::blank();
    let mut out = None;
    assert!(s.create_sub_budget_window(&mut out, 11, 22, 33, None));
    let w = out.expect("window");
    assert!(Rc::ptr_eq(&w, s.window.borrow().as_ref().unwrap()));
    assert_eq!(w.get_id(), ID_SUB_BUDGET_WINDOW);
    assert!(w.get_flag(av_win::flags::MOVEABLE));
    assert!(!w.get_flag(av_win::flags::PRIVATE_BUFFER));
    assert!(w.get_flag(av_win::flags::ALPHA_BLEND));
    assert!(!w.get_flag(av_win::flags::SORTABLE));
    assert_eq!((s.group_id(), s.department_id(), s.yearly_mode()), (11, 33, 22));
}

/// `end_dialog` returns false for a null window.
/// `on_shutdown` does nothing when the optional inner object is absent; when it is present, it
/// empties the vectors and releases the two handles it holds.
#[test]
fn end_dialog_null_and_on_shutdown() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let s = SubBudgetWindow::blank();
    assert!(!s.end_dialog(None, 3));
    let w: WinRef = av_win::controls::r#gen::WinGen::new();
    *s.window.borrow_mut() = Some(w.clone());
    s.vector_d8.borrow_mut().push(7);
    s.ordinance_ids.borrow_mut().push(5);
    assert!(s.on_shutdown(None));
    assert!(s.window.borrow().is_some());
    s.put_initialized(1);
    assert!(s.on_shutdown(None));
    assert_eq!(s.initialized(), 0);
    assert!(s.window.borrow().is_none());
    assert!(s.vector_d8.borrow().is_empty());
    assert!(s.ordinance_ids.borrow().is_empty());
    assert_eq!(s.ref_count(), 0);
}
