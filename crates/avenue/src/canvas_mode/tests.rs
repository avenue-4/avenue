use super::*;
use graphic::simgl::graphic_system::{
    DisplayMetrics, pre_init_set_desired_game_resolution, pre_init_set_windowed_mode,
};
use std::cell::Cell;

fn mode(w: u32, h: u32, depth: u32, full_screen: bool) -> GDMode {
    GDMode { width: w, height: h, depth, full_screen, ..GDMode::default() }
}

/// Behaviour: the largest window is the usable bounds minus the left and right borders, and
/// minus the top border, the bottom border and 32 more pixels of height.
/// Why: the top border is padded by 32 pixels before the borders are summed; the window border setter then keeps `right - left` and `bottom - top` of the summed borders and usable size.
#[test]
fn window_max_is_the_usable_bounds_minus_the_borders_and_32() {
    // A macOS titled window: a 28 point title bar, no side or bottom borders.
    assert_eq!(window_max_sizes((1728, 1079), Borders { top: 28, ..Borders::default() }), (1728, 1019));
    assert_eq!(window_max_sizes((1920, 1175), Borders { top: 1, left: 2, bottom: 3, right: 4 }), (1914, 1139));
    // The full screen intro window has no borders: only the 32.
    assert_eq!(window_max_sizes((1920, 1200), Borders::default()), (1920, 1168));
}

/// Behaviour: the canvas takes the first driver mode matching its size, the graphic system's full-screen flag and the screen pixel format's depth; if none matches, there is no mode.
/// Why: the search compares width, height, full-screen flag and the format depth (`& 0x3f`) in turn.
#[test]
fn canvas_mode_is_the_first_of_its_size_flag_and_depth() {
    let modes =
        [mode(1280, 800, 32, true), mode(1280, 800, 16, false), mode(1280, 800, 32, false), mode(1280, 800, 32, false)];
    assert_eq!(pick_canvas_video_mode(modes, 1280, 800, false, 32), Some(2));
    assert_eq!(pick_canvas_video_mode(modes, 1280, 800, true, 32), Some(0));
    assert_eq!(pick_canvas_video_mode(modes, 1280, 800, false, 16), Some(1));
    assert_eq!(pick_canvas_video_mode(modes, 1024, 768, false, 32), None);
}

thread_local! {
    /// The canvas messages the last [`boot`] saw, in order.
    static CANVAS_MSGS: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records every canvas message into [`CANVAS_MSGS`].
struct CanvasRecorder;
impl graphic::simgl::canvas::CanvasListener for CanvasRecorder {
    fn on_canvas_message(&self, msg_type: u32) {
        CANVAS_MSGS.with(|v| v.borrow_mut().push(msg_type));
    }
}

/// The display of a 1728x1117 Mac, as `crate::platform::FixedDisplay` hands it in.
fn display(window_max: (i32, i32)) -> Rc<crate::platform::FixedDisplay> {
    Rc::new(crate::platform::FixedDisplay {
        current: (1728, 1117, 32),
        window_max,
        natives: vec![(800, 600), (1024, 768), (1280, 1024), (1728, 1117)],
    })
}

/// What the boot reports: the canvas rectangle, the size, the fullscreen mode (if any) and a flag.
type BootResult = (framework::math::Rect, (u32, u32), Option<(u32, u32, bool)>, bool);

/// Initialises the graphics system, then the canvas, against a null driver offering the display's modes; returns the canvas rect, the driver's back buffer and what the screen hook received.
fn boot(want: (u32, u32), windowed: bool, window_max: (i32, i32)) -> BootResult {
    graphic::services::clear();
    let ds = graphic::draw::DrawSystemImpl::new();
    ds.init();
    graphic::draw::system::register_draw_system(&ds);
    pre_init_set_windowed_mode(windowed);
    pre_init_set_desired_game_resolution(DisplayMetrics::new(want.0, want.1, 32));
    let gs = GraphicSystemImpl::new();
    graphic::services::register_graphic_system(&gs);
    gs.set_platform(display(window_max));
    let modes = vec![(1024, 768, 32), (1280, 800, 32), (1728, 1117, 32)];
    let drv = graphic::wgpu_driver::NullDriver::new_null_display_ready(
        modes,
        (window_max.0.cast_unsigned(), window_max.1.cast_unsigned()),
    );
    gs.set_gdriver(Some(drv.clone()));
    let canvas = graphic::simgl::canvas::WindowCanvas::new();
    CANVAS_MSGS.with(|v| v.borrow_mut().clear());
    canvas.add_listener(Rc::new(CanvasRecorder));
    gs.set_canvas(Some(canvas.clone()));
    assert!(gs.init(), "cGZGraphicSystem::Init");
    let got = Rc::new(Cell::new(None));
    let g = got.clone();
    set_screen_hook(Some(Rc::new(move |w, h, f| g.set(Some((w, h, f))))));
    let ok = canvas_init(&canvas);
    set_screen_hook(None);
    let r = (gs.canvas_rect(), drv.size(), got.get(), ok);
    std::mem::forget((gs, ds, drv));
    r
}

/// Behaviour: once the canvas has set the driver's mode it announces itself, first the
/// window-created message and then the init message, and the graphic system acts on the init
/// (windowed, its `OnCanvasInit` drops the flipping preference).
/// Why: CanvasW32's window setup posts the window-created message once the mode is set, and its
/// Init then posts the init message the graphic system and the window manager subscribe to (B0144).
#[test]
fn canvas_init_announces_the_window_then_the_init() {
    use graphic::simgl::canvas::canvas_msg;
    use graphic::simgl::graphic_system::desired_prefer_flipping;
    assert!(desired_prefer_flipping());
    let (.., ok) = boot((1280, 800), true, (1728, 1019));
    assert!(ok);
    assert_eq!(CANVAS_MSGS.with(|v| v.borrow().clone()), vec![canvas_msg::WINDOW_CREATED, canvas_msg::INIT]);
    assert!(!desired_prefer_flipping(), "the graphic system's OnCanvasInit ran");
}

/// Behaviour: with the default 1024x768 windowed preference the game runs in the largest window (the driver's back buffer and the window get that size), not at 1024x768.
/// Why: on Mac, a desired 640x480 or 1024x768 windowed size is replaced by the maximum window size when windowed; the canvas then sets the driver mode of that size. Previously this always ran at 1024x768.
#[test]
fn default_windowed_preference_takes_the_largest_window() {
    let (rect, back, hook, ok) = boot((1024, 768), true, (1728, 1019));
    assert!(ok);
    assert_eq!((rect.right, rect.bottom), (1728, 1019));
    assert_eq!(back, (1728, 1019));
    assert_eq!(hook, Some((1728, 1019, false)));
}

/// Behaviour: a windowed resolution that fits the largest window is used as it is.
/// Why: `GraphicSystemImpl::init` keeps the desired size when it fits in `NCT_GetWindowMaxSizes`
/// and is not one of the two swapped classic sizes.
#[test]
fn a_fitting_windowed_resolution_is_kept() {
    let (rect, back, hook, ok) = boot((1280, 800), true, (1728, 1019));
    assert!(ok);
    assert_eq!((rect.right, rect.bottom), (1280, 800));
    assert_eq!(back, (1280, 800));
    assert_eq!(hook, Some((1280, 800, false)));
}

/// Behaviour: full screen at a display mode renders at that mode and asks the front end for a
/// full screen window.
/// Why: in full screen Init keeps an available display mode and the canvas takes the driver's
/// full screen mode of that size.
#[test]
fn full_screen_takes_the_display_mode() {
    let (rect, back, hook, ok) = boot((1280, 800), false, (1728, 1019));
    assert!(ok);
    assert_eq!((rect.right, rect.bottom), (1280, 800));
    assert_eq!(back, (1280, 800));
    assert_eq!(hook, Some((1280, 800, true)));
}

/// Behaviour: a wide desktop shorter than 768 (1080p at 150% DPI) is fitted to a 768-tall screen of its own aspect ratio.
/// Why: the panels need 768 rows; stretching a 4:3 mode over the display would distort them.
#[test]
fn a_short_wide_desktop_gets_an_aspect_preserving_screen() {
    assert_eq!(native_startup_resolution((1280, 720)), Some((1366, 768)));
    assert_eq!(letterbox_resolution((1280, 720)), Some((1366, 768)));
    assert_eq!(letterbox_resolution((1152, 648)), Some((1366, 768)));
    // Not short, not wide enough, or too tiny: the usual rules.
    assert_eq!(letterbox_resolution((1920, 1080)), None);
    assert_eq!(letterbox_resolution((800, 600)), None);
    assert_eq!(letterbox_resolution((1280, 400)), None);
    assert_eq!(native_startup_resolution((1920, 1080)), Some((1920, 1080)));
    assert_eq!(native_startup_resolution((800, 600)), None);
}

/// Behaviour: physical monitor modes become logical ones that fit the logical desktop, each size once.
/// Why: at 150% a 1920x1080 mode is 1280x720 of the desktop; a list in physical pixels offers sizes bigger than the screen.
#[test]
fn display_modes_are_listed_in_logical_pixels_and_fit_the_screen() {
    let modes = [(1920, 1080, 32), (1280, 720, 32), (1024, 768, 32), (800, 600, 16), (1920, 1080, 32)];
    // 1920x1080 at 150%: the desktop is 1280x720.
    let got = logical_display_modes(modes, (1280, 720), 1.5);
    assert_eq!(got, [(1280, 720, 32), (853, 480, 32), (683, 512, 32), (533, 400, 16)]);
    assert!(got.iter().all(|&(w, h, _)| w <= 1280 && h <= 720));
    // Scale 1 only drops what does not fit and duplicates.
    assert_eq!(logical_display_modes(modes, (1280, 720), 1.0), [(1280, 720, 32), (800, 600, 16)]);
    // A nonsense scale counts as 1.
    assert_eq!(logical_display_modes(modes, (1920, 1080), 0.0).len(), 4);
    assert_eq!(logical_display_modes(modes, (1920, 1080), f64::NAN).len(), 4);
}
