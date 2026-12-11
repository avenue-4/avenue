use super::*;
use av_iface::prelude::ctx;

fn lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn show_and_hide_count_and_level() {
    let _g = lock();
    reset_for_test();
    let g0 = platform_cursor().generation;
    show_cursor();
    assert_eq!(hide_count(), 0, "sHideCount is floored at 0");
    assert_eq!(platform_cursor().hide_level, 0);
    hide_cursor();
    hide_cursor();
    assert_eq!(hide_count(), 2);
    assert_eq!(platform_cursor().hide_level, 2);
    show_cursor();
    assert_eq!(hide_count(), 1);
    let s = platform_cursor();
    assert_eq!(s.hide_level, 1);
    assert_eq!(s.generation, g0.wrapping_add(4));
    assert!(take_platform_cursor(s.generation).is_none(), "nothing new since the last generation");
    assert_eq!(take_platform_cursor(g0), Some(s));
}

#[test]
fn system_cursors_by_id() {
    let _g = lock();
    reset_for_test();
    for (id, c) in [
        (0, SystemCursor::Arrow),
        (7, SystemCursor::Arrow),
        (18, SystemCursor::OperationNotAllowed),
        (4, SystemCursor::IBeam),
        (5, SystemCursor::Crosshair),
        (10, SystemCursor::PointingHand),
    ] {
        asl_cocoa_set_system_cursor(id);
        assert_eq!(platform_cursor().shape, Some(CursorShape::System(c)), "id {id}");
    }
    let before = platform_cursor();
    asl_cocoa_set_system_cursor(3);
    assert_eq!(platform_cursor(), before, "an unexpected id changes nothing");
}

#[test]
fn named_cursors() {
    let _g = lock();
    reset_for_test();
    assert!(!mac_set_named_cursor(b"0-SC4\0"));
    assert_eq!(platform_cursor().shape, None);
    let img = CursorImage::create(1, 1, 4, &[1, 2, 3, 4]).unwrap();
    mac_add_named_cursor(b"0-SC4\0junk", &img, (3.0, 5.0));
    assert!(mac_set_named_cursor(b"0-SC4"));
    let Some(CursorShape::Named(c)) = platform_cursor().shape else { panic!("named cursor") };
    assert_eq!(c.hot_spot, (3.0, 5.0));
    assert_eq!(c.to_rgba(), vec![3, 2, 1, 4]);
}

#[test]
fn cg_image_create_checks_rows_and_size() {
    assert!(CursorImage::create(2, 2, 7, &[0; 16]).is_none(), "row shorter than the width");
    assert!(CursorImage::create(2, 2, 8, &[0; 15]).is_none(), "provider too short");
    assert!(CursorImage::create(0, 2, 8, &[0; 16]).is_none());
    let i = CursorImage::create(1, 2, 8, &[1, 2, 3, 4, 9, 9, 9, 9, 5, 6, 7, 8]).unwrap();
    assert_eq!(i.to_rgba(), vec![3, 2, 1, 4, 7, 6, 5, 8], "rows at the stride");
}

#[test]
fn hardware_cursor_flag() {
    let _g = lock();
    reset_for_test();
    assert!(!mac_hardware_cursor_set());
    set_mac_hardware_cursor_set(true);
    assert!(mac_hardware_cursor_set());
}

/// A test graphic system that only implements `IsFullScreenMode`; `SetCursorBuffer` is accepted.
struct Gs(bool);
impl av_iface::sl::GraphicSystemInterface for Gs {
    fn create_buffer(&self) -> Option<std::rc::Rc<dyn graphic::BufferInterface>> {
        unreachable!()
    }
    fn active_draw_buffer(&self) -> Option<std::rc::Rc<dyn graphic::BufferInterface>> {
        unreachable!()
    }
    fn is_full_screen_mode(&self) -> bool {
        self.0
    }
    fn draw(&self) -> bool {
        unreachable!()
    }
    fn pause_draw(&self) -> i32 {
        unreachable!()
    }
    fn unpause_draw(&self) -> i32 {
        unreachable!()
    }
    fn show_cursor(&self, _show: bool) {
        unreachable!()
    }
    fn set_cursor_buffer(&self, _b: Option<&std::rc::Rc<dyn graphic::BufferInterface>>, _x: i32, _y: i32) {}
    fn convert_rgb_value_to_native(&self, _r: u8, _g: u8, _b: u8) -> u32 {
        unreachable!()
    }
    fn convert_native_value_to_rgb(&self, _value: u32) -> (u8, u8, u8) {
        unreachable!()
    }
}

fn with_gs(full: Option<bool>) {
    ctx().set_gs(full.map(|f| std::rc::Rc::new(Gs(f)) as std::rc::Rc<dyn av_iface::sl::GraphicSystemInterface>));
}

/// The run loop's startup shows the cursor only when the window is windowed and the hardware cursor flag is set.
#[test]
fn run_show_cursor_needs_window_mode_and_a_hardware_cursor() {
    let _g = lock();
    for (gs, hw, shows) in
        [(None, true, false), (Some(true), true, false), (Some(false), false, false), (Some(false), true, true)]
    {
        reset_for_test();
        with_gs(gs);
        hide_cursor();
        set_mac_hardware_cursor_set(hw);
        assert_eq!(is_window_mode(), gs == Some(false));
        run_show_cursor();
        assert_eq!(hide_count(), i64::from(!shows), "gs {gs:?} hw {hw}");
    }
    with_gs(None);
}

/// Showing, hiding and setting the cursor all go through the installed platform layer. The stock cursors created at init show the system cursors, with the system cursor id taken as `handle - 1`.
#[test]
fn cursor_manager_reaches_the_mac_cursor() {
    let _g = lock();
    reset_for_test();
    with_gs(Some(false));
    crate::view_input_control::install_cursor_platform();
    let m = av_win::rz::CursorManager::new();
    assert!(m.init());
    assert_eq!(
        platform_cursor().shape,
        Some(CursorShape::System(SystemCursor::Arrow)),
        "Init sets the arrow (handle 1)"
    );
    assert!(mac_hardware_cursor_set());
    assert!(m.set_cursor_id(17));
    assert_eq!(platform_cursor().shape, Some(CursorShape::System(SystemCursor::PointingHand)), "17: handle 11");
    assert!(m.set_cursor_id(3));
    assert_eq!(platform_cursor().shape, Some(CursorShape::System(SystemCursor::IBeam)), "3: handle 5");
    m.hide_cursor();
    m.hide_cursor();
    assert_eq!((hide_count(), platform_cursor().hide_level), (2, 2));
    m.show_cursor();
    assert_eq!((hide_count(), platform_cursor().hide_level), (1, 1));
    // A cursor without handle or image: the flag is set, the shape stays.
    set_mac_hardware_cursor_set(false);
    let plain = m.add_cursor(40);
    assert!(m.set_cursor(Some(plain)));
    assert!(mac_hardware_cursor_set());
    assert_eq!(platform_cursor().shape, Some(CursorShape::System(SystemCursor::IBeam)));
    av_win::rz::set_cursor_platform(None);
    with_gs(None);
}
