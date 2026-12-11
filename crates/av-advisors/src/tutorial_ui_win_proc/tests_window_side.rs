//! Covers the window side of initialisation: the window procedure hookup and the HTML control, the catalog selection that disables buttons, the HTML text, message dispatch, and the exit-to-region path.
use super::*;
use av_iface::prelude::ctx;
use av_iface::{CatalogItemInterface, WinCatalogViewInterface};
use av_win::win::new_gzwin;

fn win(id: u32) -> WinRef {
    let w = new_gzwin() as WinRef;
    w.set_id(id);
    w
}

#[test]
fn panel_set_win_proc_installs_the_proc_and_attaches() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let panel =
        av_win::com::get_class_object(av_win::controls::r#gen::CLSID_GZWINGEN, av_win::controls::r#gen::IID_IGZWINGEN)
            .and_then(|o| o.as_win())
            .expect("cGZWinGen");
    let exit = win(EXIT_BUTTON_ID);
    panel.child_add(&exit);
    let ui = TutorialUIWinProc::new();
    *ui.panel.borrow_mut() = Some(panel.clone());
    env_panel_set_win_proc(&panel, &ui);
    let g = av_win::controls::r#gen::as_win_gen(&*panel).unwrap();
    let p = g.get_win_proc().expect("the win proc");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&p), Rc::as_ptr(&ui)));
    // ATTACH went to DoWinProcMessage: the exit button notifies the panel.
    assert!(exit.win().notification_target().is_some_and(|t| Rc::ptr_eq(&t, &panel)));
}

/// Behaviour: shutting the tutorial panel's procedure down destroys the panel window, not only detaches it from its parent (B0010).
/// After shutdown the panel is out of the window tree, its window procedure is gone (so broadcasts to the panel no longer
/// reach this procedure), and once the last reference is released the window leaves the manager's valid list.
/// Why: the original destroys the window through its window manager; a detached window that stays valid still gets broadcasts, and its procedure then reads the released panel.
/// A destroyed window stays in the valid list while someone still holds a reference to it (it leaves the list in its
/// destructor), so the test checks validity only after dropping its own reference.
#[test]
fn b0010_shutdown_destroys_the_panel() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let panel =
        av_win::com::get_class_object(av_win::controls::r#gen::CLSID_GZWINGEN, av_win::controls::r#gen::IID_IGZWINGEN)
            .and_then(|o| o.as_win())
            .expect("cGZWinGen");
    main.child_add(&panel);
    let ui = TutorialUIWinProc::new();
    *ui.panel.borrow_mut() = Some(panel.clone());
    env_panel_set_win_proc(&panel, &ui);
    assert!(wm.is_window_valid(Some(&panel)));
    assert!(ui.shutdown());
    assert!(ui.panel.borrow().is_none());
    assert!(!main.child_exists(&panel));
    assert!(panel.get_parent_win().is_none());
    assert!(av_win::controls::r#gen::as_win_gen(&*panel).unwrap().get_win_proc().is_none());
    let handle = panel.win().handle();
    drop(panel);
    assert!(wm.window_from_handle(handle).is_none());
}

#[test]
fn create_html_control_and_set_its_text() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    av_win::html::register_director();
    let host = win(PANEL_HTML_HOST_ID);
    host.set_area(0, 0, 300, 120);
    let panel = win(PANEL_WIN_ID);
    let h = env_create_html_control(&host, &panel).expect("the cGZWinHTML");
    let html = av_win::html::as_html(&*h).expect("cIGZWinHTML");
    assert_eq!((h.get_w(), h.get_h()), (300, 120));
    assert!(!html.is_html_flag_set(HTML_CLEARED_FLAG));
    assert!(h.get_parent_win().is_some_and(|p| Rc::ptr_eq(&p, &host)));
    assert!(h.win().notification_target().is_some_and(|t| Rc::ptr_eq(&t, &panel)));
    assert!(html.doc().is_none());
    env_html_set_text(&h, "<p>Build a road</p>", K_TUTORIAL_ADDR);
    assert!(html.doc().is_some());
}

#[test]
fn select_catalog_item_enables_all_but_the_item() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let v = crate::win_catalog_view::WinCatalogView::new();
    let mut items = Vec::new();
    for id in [7, 8, 9] {
        let it = crate::catalog_item::CatalogItem::new();
        it.item_id.set(id);
        it.enabled.set(true);
        let it: Rc<dyn CatalogItemInterface> = it;
        v.add_item(Some(&it));
        items.push(it);
    }
    let w: WinRef = v.clone();
    env_select_catalog_item(&w, 8, false);
    assert_eq!(items.iter().map(|i| i.get_enabled()).collect::<Vec<_>>(), vec![false, true, false]);
    env_select_catalog_item(&w, -1, true);
    assert!(items.iter().all(|i| i.get_enabled()));
}

/// An UIScriptService that builds the exit dialog: the three buttons and the two text
/// edits (flag 1 set) under a window added to `parent`.
struct DialogScript(RefCell<Vec<(PersistResourceKey, u32)>>);
impl ::av_lib::utility::UIScriptService for DialogScript {
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        parent: Option<&Rc<dyn WinInterface>>,
        id: u32,
    ) -> Option<Rc<dyn WinInterface>> {
        self.0.borrow_mut().push((*key, id));
        let d = win(id);
        for b in [EXIT_DIALOG_REGION_ID, EXIT_DIALOG_FINISH_ID, EXIT_DIALOG_CANCEL_ID] {
            d.child_add(&win(b));
        }
        for t in EXIT_DIALOG_TEXT_IDS {
            let e = av_win::controls::text_edit::new_text_edit(1) as WinRef;
            e.set_id(t);
            d.child_add(&e);
        }
        if let Some(p) = parent {
            p.child_add(&d);
        }
        Some(d)
    }
    fn create_window_from_script_iid(
        &self,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
        _: u32,
        _: *mut *mut std::ffi::c_void,
    ) -> bool {
        unreachable!()
    }
}

#[test]
fn exit_to_region_builds_the_dialog_once() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let ui = TutorialUIWinProc::new();
    // No panel: nothing.
    ui.exit_to_region();
    assert!(ui.exit_dialog.borrow().is_none());
    let panel = win(PANEL_WIN_ID);
    main.child_add(&panel);
    *ui.panel.borrow_mut() = Some(panel.clone());
    let script = Rc::new(DialogScript(RefCell::new(Vec::new())));
    ctx().add_service_face::<dyn ::av_lib::utility::UIScriptService>(
        ::av_lib::utility::SID_UI_SCRIPT_SERVICE,
        script.clone(),
    );
    ui.exit_to_region();
    let d = ui.exit_dialog.borrow().clone().expect("the dialog");
    assert_eq!(*script.0.borrow(), vec![(EXIT_DIALOG_KEY, EXIT_DIALOG_ID)]);
    assert_eq!((d.get_l(), d.get_t()), (EXIT_DIALOG_X, EXIT_DIALOG_Y));
    assert!(d.is_visible());
    let targets_panel = |w: &WinRef| w.win().notification_target().is_some_and(|t| Rc::ptr_eq(&t, &panel));
    assert!(targets_panel(&d));
    for b in [EXIT_DIALOG_REGION_ID, EXIT_DIALOG_FINISH_ID, EXIT_DIALOG_CANCEL_ID] {
        assert!(targets_panel(&d.get_child_window_from_id_recursive(b).unwrap()));
    }
    for t in EXIT_DIALOG_TEXT_IDS {
        let e = d.get_child_window_from_id_recursive(t).unwrap();
        assert!(!av_win::controls::text_edit::query_text_edit(&*e).unwrap().is_edit_flag_set(1));
    }
    // Again: the same dialog, shown again, no second script.
    d.hide_window();
    ui.exit_to_region();
    assert!(Rc::ptr_eq(&ui.exit_dialog.borrow().clone().unwrap(), &d));
    assert!(d.is_visible());
    assert_eq!(script.0.borrow().len(), 1);
    ctx().remove_service(::av_lib::utility::SID_UI_SCRIPT_SERVICE);
}

/// Behaviour: the enable-buttons pass queries each window for the catalog view interface and invokes its callback with `(-1, true)` to re-enable all catalog items.
#[test]
fn s_enum_func_enable_buttons_queries_catalog_view_iid() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let v = crate::win_catalog_view::WinCatalogView::new();
    let w: WinRef = v.clone();
    w.set_id(0x77b0_0033);
    assert!(w.query_interface(0x49d9_8264));

    let it = crate::catalog_item::CatalogItem::new();
    it.item_id.set(11);
    it.enabled.set(false);
    let it: Rc<dyn CatalogItemInterface> = it;
    v.add_item(Some(&it));
    assert!(!it.get_enabled());

    let mut called = 0;
    s_enum_func_enable_buttons(&w, &mut |cat| {
        called += 1;
        env_select_catalog_item(cat, -1, true);
    });
    assert_eq!(called, 1);
    assert!(it.get_enabled());
}
