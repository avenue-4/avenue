//! GraphicSystemImpl's lifecycle around the canvas, as the review against
//! the binary ran it on the original: `OnCanvasInit` in fullscreen,
//! `SetFullScreenMode`'s screen-buffer reset, `OnCanvasShutdown`'s cache
//! flush, `FreeAllDrivers`, canvas messages before Init, the screen buffer's
//! shared reference count and `ModifyAppWindow`; and the float colour-space
//! functions on NaN and out-of-range inputs.

mod support;

use std::cell::Cell;
use std::rc::{Rc, Weak};

use framework::Object;
use framework::math::Rect;
use graphic::buffer::{BufferHardwareCache, BufferInterface};
use graphic::draw::{DrawSystemImpl, DrawSystemInterface};
use graphic::simgl::canvas::{CanvasListener, canvas_msg};
use graphic::simgl::colorspace::{hls_to_rgb_f, hsb_to_rgb_f};
use graphic::simgl::graphic_system::{
    CanvasInterface, DisplayMetrics, GraphicSystemImpl, PlatformDisplay, desired_prefer_flipping,
    pre_init_set_desired_game_resolution, pre_init_set_windowed_mode,
};
use graphic::{BufferColorType, services};
use support::{RecordingDriver, driver};

struct Display;
impl PlatformDisplay for Display {
    fn current_mode(&self) -> (u32, u32, u32) {
        (1024, 768, 32)
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        (9999, 9999)
    }
    fn nth_native_resolution(&self, _n: usize) -> (u32, u32) {
        (1024, 768)
    }
}

#[derive(Default)]
struct Canvas;
impl CanvasInterface for Canvas {
    fn uninitialize(&self) -> bool {
        true
    }
    fn restore(&self) -> bool {
        true
    }
    fn force_full_system_redraw(&self) {}
    fn last_cursor_position_x(&self) -> i32 {
        0
    }
    fn last_cursor_position_y(&self) -> i32 {
        0
    }
    fn add_listener(&self, _listener: std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
    fn remove_listener(&self, _listener: &std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
}

/// A hardware cache that counts `ShutdownCache` (what `FlushBufferCaches`
/// calls on every registered cache).
#[derive(Default)]
struct CountingCache {
    shutdowns: Cell<u32>,
}
impl Object for CountingCache {}
impl BufferHardwareCache for CountingCache {
    fn init(&self, _buffer: Weak<dyn BufferInterface>) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn init_cache(&self, _arg: u32) -> bool {
        true
    }
    fn shutdown_cache(&self) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
    fn is_dirty(&self) -> bool {
        false
    }
    fn invalidate(&self) {}
    fn is_allocated(&self) -> bool {
        true
    }
    fn refresh(&self, _arg: u32) -> bool {
        true
    }
    fn get_last_access(&self) -> u32 {
        0
    }
}

fn setup(windowed: bool) -> (Rc<GraphicSystemImpl>, Rc<RecordingDriver>, Rc<DrawSystemImpl>, Rc<CountingCache>) {
    services::clear();
    let ds = DrawSystemImpl::new();
    ds.init();
    graphic::draw::system::register_draw_system(&ds);
    let cache = Rc::new(CountingCache::default());
    let c: Rc<dyn BufferHardwareCache> = cache.clone();
    ds.register_buffer_cache(Rc::downgrade(&c));
    std::mem::forget(c);
    pre_init_set_windowed_mode(windowed);
    pre_init_set_desired_game_resolution(DisplayMetrics::new(1024, 768, 32));
    let gs = GraphicSystemImpl::new();
    services::register_graphic_system(&gs);
    gs.set_platform(Rc::new(Display));
    gs.set_canvas(Some(Rc::new(Canvas)));
    let d = driver(&[(1024, 768, 32, true), (1024, 768, 32, false)]);
    gs.add_gdriver(d.clone());
    (gs, d, ds, cache)
}

/// Fullscreen: `OnCanvasInit` clears isFullScreenMode and sets it again with
/// SetFullScreenMode(1), leaving mbDesiredPreferFlipping alone; that call
/// runs after the canvas state left 1, so the screen buffer is
/// uninitialised (original: preferFlipping 1, byte 0x10a 1, screen-buffer
/// slot 7 called).
#[test]
fn canvas_init_in_fullscreen_keeps_flipping_and_resets_the_screen() {
    let (gs, ..) = setup(false);
    assert!(gs.init());
    assert!(gs.is_full_screen_mode());
    let sb = gs.screen_buffer().unwrap();
    assert!(sb.is_ready());
    gs.on_canvas_message(canvas_msg::INIT);
    assert!(desired_prefer_flipping());
    assert!(gs.is_full_screen_mode());
    // The canvas state was 1 (never initialised) during that call.
    assert!(sb.is_ready());
    // Shutdown: state 2, SetFullScreenMode(false) uninitialises the screen.
    gs.on_canvas_message(canvas_msg::SHUTDOWN);
    assert!(!gs.is_full_screen_mode());
    assert!(!sb.is_ready());
    // Its Init returns early (still initialised): it stays not ready.
    gs.on_canvas_message(canvas_msg::INIT);
    assert!(!sb.is_ready());
}

/// Windowed: `OnCanvasInit` drops mbDesiredPreferFlipping.
#[test]
fn canvas_init_windowed_drops_flipping() {
    let (gs, ..) = setup(true);
    assert!(gs.init());
    assert!(!gs.is_full_screen_mode());
    gs.on_canvas_message(canvas_msg::INIT);
    assert!(!desired_prefer_flipping());
}

/// `OnCanvasShutdown` flushes the draw system's buffer caches (slot 9), in
/// any mode; so does DoMessage(0x8acaa95f).
#[test]
fn canvas_shutdown_and_the_flush_message_flush_caches() {
    let (gs, _d, _ds, cache) = setup(true);
    assert!(gs.init());
    gs.on_canvas_message(canvas_msg::INIT);
    assert_eq!(cache.shutdowns.get(), 0);
    gs.on_canvas_message(canvas_msg::SHUTDOWN);
    assert_eq!(cache.shutdowns.get(), 1);
    assert!(gs.do_message(graphic::simgl::graphic_system::MSG_FLUSH_BUFFER_CACHES));
    assert_eq!(cache.shutdowns.get(), 2);
    assert!(gs.do_message(1234));
    assert_eq!(cache.shutdowns.get(), 2);
}

/// Canvas messages before Init succeeds are ignored (the target's back
/// pointer is null until then).
#[test]
fn canvas_messages_before_init_are_ignored() {
    let (gs, _d, _ds, cache) = setup(true);
    gs.on_canvas_message(canvas_msg::SHUTDOWN);
    gs.on_canvas_message(canvas_msg::RESTORE);
    assert_eq!(cache.shutdowns.get(), 0);
}

/// Behaviour: once Init has succeeded the graphic system hears the canvas's own messages. The canvas
/// announcing its init runs `OnCanvasInit` (windowed: the flipping preference drops) and the canvas
/// shutting down runs `OnCanvasShutdown` (the buffer caches are flushed). After the graphic system's
/// Shutdown the canvas no longer holds its target.
/// Why: `GraphicSystemImpl::Init` subscribes its canvas message target to the canvas's message server
/// for the canvas message, and Shutdown removes it; without the subscription neither handler ever
/// runs in the game (B0144).
#[test]
fn init_subscribes_the_graphic_system_to_the_canvas_messages() {
    let (gs, _d, _ds, cache) = setup(true);
    let canvas = graphic::simgl::canvas::WindowCanvas::new();
    gs.set_canvas(Some(canvas.clone()));
    assert!(desired_prefer_flipping());
    assert!(gs.init());
    assert_eq!(canvas.listener_count(), 1);
    canvas.post_init();
    assert!(!desired_prefer_flipping(), "OnCanvasInit ran");
    assert_eq!(cache.shutdowns.get(), 0);
    canvas.shutdown();
    assert_eq!(cache.shutdowns.get(), 1, "OnCanvasShutdown ran");
    assert!(gs.shutdown());
    assert_eq!(canvas.listener_count(), 0);
}

/// Shutdown → `FreeAllDrivers`: SetGDriver(0), then Shutdown and Release of
/// every driver (original: drv.slot80, drv.slot2).
#[test]
fn shutdown_frees_every_driver() {
    let (gs, d, ..) = setup(true);
    assert!(gs.init());
    let releases = d.releases.get();
    assert!(gs.shutdown());
    assert_eq!(d.shutdowns.get(), 1);
    assert!(d.releases.get() > releases);
    assert_eq!(graphic::simgl::graphic_system::GraphicSystem2Interface::get_gdriver_count(gs.as_ref()), 0);
}

/// ScreenBuffer answers its PixelBuffer part's BufferInterface face and its own ScreenBufferInterface
/// face. Its one reference count (its PixelBuffer part's) is the `Rc` since step 5.
#[test]
fn screen_buffer_answers_its_buffer_and_screen_faces() {
    use framework::object::RoleLookup;
    let (gs, ..) = setup(true);
    assert!(gs.init());
    let sb = gs.screen_buffer().unwrap();
    assert!(sb.role::<dyn BufferInterface>().is_some(), "cIGZBuffer");
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    assert!(sb.role::<dyn graphic::simgl::screen_buffer::ScreenBufferInterface>().is_some(), "cIGZScreenBuffer");
}

/// `ModifyAppWindow` resizes the screen buffer and has the active draw
/// buffer (a DrawContextAsBuffer) run `ResetSize`, so it takes the new
/// area.
#[test]
fn modify_app_window_resets_the_active_draw_buffer() {
    let (gs, ..) = setup(true);
    assert!(gs.init());
    let sb = gs.screen_buffer().unwrap();
    let active = sb.active_draw_buffer();
    assert_eq!(active.get_buffer_area(), Rect::new(0, 0, 1024, 768));
    assert!(sb.modify_app_window(Rect::new(10, 20, 810, 620)));
    assert_eq!(sb.get_buffer_area(), Rect::new(0, 0, 800, 600));
    assert_eq!(active.get_buffer_area(), Rect::new(0, 0, 800, 600));
    let _ = BufferColorType::default();
}

/// HSBToRGB(float) and HLSToRGB(float) convert with cvttss2si: NaN and
/// out-of-range values become 0x80000000 (low byte 0), and a NaN hue takes
/// the default sector (values from the original).
#[test]
fn float_colour_space_on_nan_and_overflow() {
    assert_eq!(hsb_to_rgb_f(f32::NAN, 0.7838, 0.7734), (0xc5, 0x2a, 0x00));
    assert_eq!(hsb_to_rgb_f(83.385, 0.8806, 9.22e18), (0, 0, 0));
    assert_eq!(hls_to_rgb_f(521.893, 0.9597, 2.147e9), (0, 0, 0));
}

/// Init hooks the message server for 0x8acaa95f: once the `SimGL` driver
/// posts it (after a device restore) and the server dispatches it, the
/// draw system's buffer caches are flushed.
#[test]
fn the_restore_message_reaches_the_graphic_system() {
    let (gs, _d, _ds, cache) = setup(true);
    let server: services::MessageServer = framework::message2::MessageServer2::new();
    services::register(framework::accessor::SVC_MESSAGE_SERVER2.service_id, server.clone());
    assert!(gs.init());
    let flush = || services::post_message(graphic::simgl::graphic_system::MSG_FLUSH_BUFFER_CACHES);
    flush();
    assert_eq!(cache.shutdowns.get(), 0);
    server.on_tick(0);
    assert_eq!(cache.shutdowns.get(), 1);
    // After Shutdown the target no longer answers.
    assert!(gs.shutdown());
    flush();
    server.on_tick(0);
    assert_eq!(cache.shutdowns.get(), 1);
}

/// After init the message server has exactly one registered target for the graphic system's message id, and shutdown removes it again.
#[test]
fn init_subscribes_one_target_for_flush_buffer_caches_and_shutdown_removes_it() {
    let (gs, _d, _ds, _cache) = setup(true);
    let server = framework::message2::MessageServer2::new();
    let ms: services::MessageServer = server.clone();
    services::register(framework::accessor::SVC_MESSAGE_SERVER2.service_id, ms);
    assert!(gs.init());
    let count = |s: &framework::message2::MessageServer2| {
        use framework::message2::MessageServer2Interface;
        s.census_notifications().unwrap().0.iter().find(|(t, _)| *t == 0x8acaa95f).map_or(0, |(_, l)| l.len())
    };
    assert_eq!(count(&server), 1);
    assert!(gs.shutdown());
    assert_eq!(count(&server), 0);
}

/// With a video mode that marks the driver as blitting itself, the buffer is sent to `BitBlt` when the sizes match, or to `StretchBlt` when they differ and the stretch flag is set. The format, type and bytes-per-pixel lookup tables and the color key are used, and alpha types use the `AlphaModulate` variants with white. Nothing is drawn through the `SimGL` cache in this case.
#[test]
fn render_buffer_to_screen_blt_branch() {
    use graphic::simgl::graphic_system::GraphicSystem2Interface;
    let (gs, d, ..) = setup(true);
    assert!(gs.init());
    let mut mode = support::mode(0, 1024, 768, 32, false);
    mode.flag_2d = 1;
    *d.current_mode.borrow_mut() = Some(mode);
    gs.on_canvas_message(canvas_msg::INIT);
    gs.set_gdriver(Some(d.clone()));
    let b = graphic::PixelBuffer::new();
    // RGB555 (types 3 and 5 are refused before either branch).
    assert!(b.init(16, 8, BufferColorType::of(graphic::ct::RGB555)));
    b.set_transparency(0x1234);
    let r = Rect::new(2, 1, 10, 5);
    assert!(gs.render_buffer_to_screen(&*b, &r, &Rect::new(100, 50, 108, 54)));
    // Not stretchable: a scaled one is dropped.
    assert!(gs.render_buffer_to_screen(&*b, &r, &Rect::new(0, 0, 16, 8)));
    mode.flag_2e = 1;
    *d.current_mode.borrow_mut() = Some(mode);
    gs.on_canvas_message(canvas_msg::INIT);
    assert!(gs.render_buffer_to_screen(&*b, &r, &Rect::new(0, 0, 16, 8)));
    let a = graphic::PixelBuffer::new();
    assert!(a.init(4, 4, BufferColorType::of(graphic::ct::ARGB8888)));
    assert!(gs.render_buffer_to_screen(&*a, &Rect::new(0, 0, 4, 4), &Rect::new(0, 0, 4, 4)));
    // Offsets: row 1 * stride 32 + column 2 * 2 bytes = 36 of 256.
    assert_eq!(
        *d.blts.borrow(),
        vec![
            "BitBlt 100 50 8 4 3 10 220 true 1234".to_string(),
            "StretchBlt 0 0 16 8 8 4 3 10 220 true 1234".to_string(),
            "BitBltAlphaModulate 0 0 4 4 3 1 64 false 0 ffffffff".to_string(),
        ]
    );
    let _ = GraphicSystem2Interface::get_gdriver_count(gs.as_ref());
}

/// The driver's texture counters: (created, deleted, loads, element draws).
fn texture_work(d: &RecordingDriver) -> [u32; 4] {
    [d.textures_created.get(), d.textures_deleted.get(), d.texture_loads.get(), d.element_draws.get()]
}

fn since(now: [u32; 4], then: [u32; 4]) -> [u32; 4] {
    [now[0] - then[0], now[1] - then[1], now[2] - then[2], now[3] - then[3]]
}

/// Rendering a buffer that has no hardware cache creates a `SimGL` cache for it. One such cache is kept per buffer, so its tile textures are created once instead of being created and deleted on every call. Each call still uploads the buffer's pixels and draws the same tiles. A buffer that has gone away frees its textures at the next call. This is kept for speed; see [`FallbackCache`].
#[test]
fn render_buffer_to_screen_reuses_the_cache_textures() {
    let (gs, d, ..) = setup(true);
    assert!(gs.init());
    gs.on_canvas_message(canvas_msg::INIT);
    gs.set_gdriver(Some(d.clone()));
    let b = graphic::PixelBuffer::new();
    assert!(b.init(300, 40, BufferColorType::of(graphic::ct::ARGB8888)));
    let r = b.get_buffer_area();
    let start = texture_work(&d);
    assert!(gs.render_buffer_to_screen(&*b, &r, &r));
    let one = since(texture_work(&d), start);
    assert!(one[0] > 0 && one[2] > 0 && one[3] > 0, "a first call makes, fills and draws the tiles: {one:?}");
    assert_eq!(one[1], 0);
    for _ in 0..3 {
        assert!(gs.render_buffer_to_screen(&*b, &r, &r));
    }
    let four = since(texture_work(&d), start);
    assert_eq!(four, [one[0], 0, one[2] * 4, one[3] * 4], "textures made once, pixels uploaded and drawn every call");
    assert_eq!(gs.fallback_cache_count(), 1);
    // The buffer goes: the next call (another buffer) frees its tiles.
    drop(b);
    let c = graphic::PixelBuffer::new();
    assert!(c.init(8, 8, BufferColorType::of(graphic::ct::ARGB8888)));
    let rc = c.get_buffer_area();
    assert!(gs.render_buffer_to_screen(&*c, &rc, &rc));
    assert_eq!(since(texture_work(&d), start)[1], one[0]);
    assert_eq!(gs.fallback_cache_count(), 1);
    // Shutdown frees the kept caches while the driver is still there.
    let before = texture_work(&d)[1];
    assert!(gs.shutdown());
    assert!(texture_work(&d)[1] > before);
    assert_eq!(gs.fallback_cache_count(), 0);
}

/// This exists only in Avenue, for speed: while the front end's compositor presents, the screen
/// buffer's swap makes the same driver state calls, in the same order, as the normal screen render,
/// without creating, uploading or drawing its tiles (the window never shows the driver's target
/// after the frame). Without the compositor, swap draws as before.
#[test]
fn screen_swap_under_the_compositor_keeps_the_state_and_draws_nothing() {
    use graphic::simgl::screen_buffer::set_presented_by_compositor;
    let (gs, d, ..) = setup(true);
    assert!(gs.init());
    gs.on_canvas_message(canvas_msg::INIT);
    gs.set_gdriver(Some(d.clone()));
    let sb = gs.screen_buffer().unwrap();
    assert!(sb.is_ready());
    assert!(sb.get_color_surface_bits().is_null(), "the Mac screen buffer has no pixels");

    d.log.borrow_mut().clear();
    let start = texture_work(&d);
    assert!(sb.swap());
    let drawn_log = std::mem::take(&mut *d.log.borrow_mut());
    let drawn = since(texture_work(&d), start);
    assert!(drawn[0] > 0 && drawn[3] > 0, "without the compositor the tiles are made and drawn: {drawn:?}");
    // A screen without pixels loads nothing (graphic's simgl_cache `upload_direct`).
    assert_eq!(drawn[2], 0);

    set_presented_by_compositor(true);
    let start = texture_work(&d);
    assert!(sb.swap());
    set_presented_by_compositor(false);
    let state_log = std::mem::take(&mut *d.log.borrow_mut());
    assert_eq!(since(texture_work(&d), start), [0; 4]);
    assert!(!drawn_log.is_empty());
    assert_eq!(state_log, drawn_log, "the same driver state calls");

    // Back without the compositor: the kept tiles are drawn again, none made.
    let start = texture_work(&d);
    assert!(sb.swap());
    assert_eq!(since(texture_work(&d), start), [0, 0, 0, drawn[3]]);
}
