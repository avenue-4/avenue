//! Exercises initialisation end to end with a mock driver and display: the Mac resolution choice, the pixel format taken from the video mode, the screen buffer it creates, and the format that "native" buffers resolve to.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use graphic::simgl::graphic_system::{
    CanvasInterface, DisplayMetrics, GraphicSystemImpl, PlatformDisplay, pre_init_set_desired_game_resolution,
    pre_init_set_windowed_mode,
};
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct, services};
use support::driver;

struct Display {
    window_max: (i32, i32),
}
impl PlatformDisplay for Display {
    fn current_mode(&self) -> (u32, u32, u32) {
        (2560, 1600, 32)
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        self.window_max
    }
    fn nth_native_resolution(&self, n: usize) -> (u32, u32) {
        [(2560, 1600), (1920, 1200)][n]
    }
}

#[derive(Default)]
struct Canvas {
    paints: Cell<u32>,
}
impl CanvasInterface for Canvas {
    fn uninitialize(&self) -> bool {
        true
    }
    fn restore(&self) -> bool {
        true
    }
    fn force_full_system_redraw(&self) {
        self.paints.set(self.paints.get() + 1);
    }
    fn last_cursor_position_x(&self) -> i32 {
        0
    }
    fn last_cursor_position_y(&self) -> i32 {
        0
    }
    fn add_listener(&self, _listener: std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
    fn remove_listener(&self, _listener: &std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
}

fn graphic_system(
    desired: DisplayMetrics,
    window_modes: &[(u32, u32, u32, bool)],
    window_max: (i32, i32),
) -> (Rc<GraphicSystemImpl>, Rc<Canvas>) {
    pre_init_set_windowed_mode(true);
    pre_init_set_desired_game_resolution(desired);
    let gs = GraphicSystemImpl::new();
    // Checks that the system service lookup finds the graphic system, which buffer pixel-format determination queries for the screen format.
    services::register_graphic_system(&gs);
    gs.set_platform(Rc::new(Display { window_max }));
    let canvas = Rc::new(Canvas::default());
    gs.set_canvas(Some(canvas.clone()));
    let d = driver(window_modes);
    gs.add_gdriver(d);
    (gs, canvas)
}

#[test]
fn mac_init_takes_the_window_size_for_640x480() {
    // Windowed 640×480x32 on a 2560×1600 display: the Mac build swaps the
    // classic size for the largest window (window max size).
    let (gs, canvas) = graphic_system(DisplayMetrics::new(640, 480, 32), &[(2560, 1500, 32, false)], (2560, 1500));
    assert!(gs.init());
    assert_eq!(gs.get_game_metrics().width, 2560);
    assert_eq!(gs.get_game_metrics().height, 1500);
    let sb = gs.screen_buffer().expect("screen buffer");
    // Screen depth 32 → native color types become ARGB8888.
    assert_eq!(sb.get_color_type(), BufferColorType::new(ct::ARGB8888, 32));
    assert_eq!(gs.get_screen_color_type(), BufferColorType::new(ct::ARGB8888, 32));
    let b = PixelBuffer::new();
    assert!(b.init(8, 8, BufferColorType::default()));
    assert_eq!(b.get_color_type(), BufferColorType::new(ct::ARGB8888, 32));
    // Draw asks the canvas to paint.
    gs.draw();
    assert_eq!(canvas.paints.get(), 1);
    assert!(gs.shutdown());
}

#[test]
fn init_fails_without_a_matching_video_mode() {
    let (gs, _canvas) = graphic_system(DisplayMetrics::new(1280, 800, 32), &[(1024, 768, 32, false)], (2560, 1500));
    assert!(!gs.init());
}
