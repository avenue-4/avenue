//! Covers the Init and Shutdown paths for the glyph texture manager, av_image factory, tool tip manager and debug display.
use super::*;
use av_iface::prelude::ctx;
use av_win::WinInterface;
use std::cell::Cell;

#[derive(Default)]
struct Rdd {
    shown: Cell<u32>,
    hidden: Cell<u32>,
}
impl framework::Object for Rdd {}
impl av_iface::sl::RealtimeDebugDisplay for Rdd {
    fn show(&self) -> bool {
        self.shown.set(self.shown.get() + 1);
        true
    }
    fn hide(&self) -> bool {
        self.hidden.set(self.hidden.get() + 1);
        true
    }
    fn add_line(&self, _: Option<&Rc<dyn framework::string::StringInterface>>) -> bool {
        unreachable!()
    }
    fn remove_line(&self, _: Option<&Rc<dyn framework::string::StringInterface>>) -> bool {
        unreachable!()
    }
}

/// Sets the main window's area to (4, 4, 8, 8) and its max text width to `width - 4`, which wraps if it underflows.
/// Turns off grow-upward, then adds the window as a child of the main window.
/// Shows it if the `kShowFps` preference is set, otherwise hides it.
#[test]
fn attach_debug_display_sets_the_overlay_and_shows_by_preference() {
    let app = Application::new("f07");
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    *app.main_window.borrow_mut() = Some(main.clone());
    let rdd = Rdd::default();
    let dd = av_win::tools_host::DebugDisplayWindow::new();
    app.attach_debug_display(&rdd, dd.clone(), 800);
    assert_eq!((dd.get_l(), dd.get_t(), dd.get_r(), dd.get_b()), (4, 4, 8, 8));
    assert_eq!(dd.overlay().max_text_width, 796);
    assert!(!dd.overlay().grow_upward);
    assert_eq!(main.get_child_count(), 1);
    assert_eq!((rdd.shown.get(), rdd.hidden.get()), (0, 1));
    app.preferences.borrow_mut().set_u8(0x498, 1);
    let dd2 = av_win::tools_host::DebugDisplayWindow::new();
    app.attach_debug_display(&rdd, dd2.clone(), 2);
    assert_eq!(dd2.overlay().max_text_width, u32::MAX - 1);
    assert_eq!((rdd.shown.get(), rdd.hidden.get()), (1, 1));
    assert_eq!(main.get_child_count(), 2);
}

/// `RDD()` null skips the block; with the service but no DebugDisplayWindow class (the
/// tools director is not added) `GetClassObject` fails and neither Show nor Hide runs.
#[test]
fn init_debug_display_needs_the_service_and_the_class() {
    let app = Application::new("f07");
    app.init_debug_display();
    let rdd = Rc::new(Rdd::default());
    av_iface::prelude::ctx().add_service_face_any(
        crate::ids::SID_REALTIME_DEBUG_DISPLAY,
        crate::ids::IID_IGZREALTIMEDEBUGDISPLAY,
        rdd.clone() as Rc<dyn av_iface::sl::RealtimeDebugDisplay>,
    );
    let _fw = av_base::Framework::new();
    app.init_debug_display();
    assert_eq!((rdd.shown.get(), rdd.hidden.get()), (0, 0));
}

/// Fetches the factory via `GetClassObject` only when the member is still unset. With the image director, the member holds the av_image factory and `GetImageFactory` returns it. A second call keeps the existing one.
#[test]
fn init_gimex_factory_from_gzcom() {
    let app = Application::new("f07");
    app.init_gimex_factory();
    assert!(av_iface::ApplicationInterface::get_gimex_factory(&*app).is_none());
    let fw = av_base::Framework::new();
    fn add(fw: &av_base::Framework, d: framework::class_registry::COMDllDirector) {
        fw.com().root_director_mut().add_director(d);
    }
    assert!(crate::com::directors::gimex(&fw, add));
    app.init_gimex_factory();
    let gf = av_iface::ApplicationInterface::get_gimex_factory(&*app).expect("cGZGimexFactory");
    app.init_gimex_factory();
    let again = av_iface::ApplicationInterface::get_gimex_factory(&*app).unwrap();
    assert!(Rc::ptr_eq(&gf, &again));
}

/// Creates a new manager on every call without checking the existing member, then initializes it. Shutdown shuts it down and clears the member.
#[test]
fn glyph_texture_manager_init_and_shutdown() {
    let app = Application::new("f07");
    let rp = crate::render_properties::RenderProperties::new();
    *app.render_properties.borrow_mut() = Some(rp);
    ctx().set_app(Some(app.clone() as Rc<dyn av_iface::ApplicationInterface>));
    app.init_glyph_texture_manager();
    let m = av_iface::ApplicationInterface::get_glyph_texture_manager(&*app).expect("manager");
    m.with_state(&mut |st| {
        assert!(st.initialized);
        let expected = if framework::clock::deterministic() { 1024 << 10 } else { (64 * 1024) << 10 };
        assert_eq!(st.memory_budget, expected);
    });
    app.shutdown_glyph_texture_manager();
    assert!(av_iface::ApplicationInterface::get_glyph_texture_manager(&*app).is_none());
    m.with_state(&mut |st| assert!(!st.initialized));
    ctx().set_app(None);
}

/// Created only when the member is null, then initialized. Without a window manager, `Init` returns immediately and the manager stays uninitialized. Shutdown shuts it down and clears the member.
/// The window-manager branch of `Init` is covered by the `view3_d_win` test.
#[test]
fn tool_tip_manager_init_and_shutdown() {
    let app = Application::new("f07");
    av_win::services::set_wm(None);
    app.init_tool_tip_manager();
    let t = app.tool_tip_manager.borrow().clone().expect("tool tip manager");
    assert!(!t.inited.get());
    t.inited.set(true);
    app.init_tool_tip_manager();
    assert!(Rc::ptr_eq(&t, app.tool_tip_manager.borrow().as_ref().unwrap()));
    app.shutdown_tool_tip_manager();
    assert!(app.tool_tip_manager.borrow().is_none());
    assert!(!t.inited.get());
    assert!(t.callout.borrow().is_none());
}
