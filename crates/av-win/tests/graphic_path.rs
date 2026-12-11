//! The window tree drawn through the Graphic crate (DrawContext over a
//! DrawContextAsBuffer screen, DrawSystemImpl private buffers) gives the
//! same pixels as the test rasteriser for flat fills and private-buffer
//! blits. Run with `cargo test -p av-win --features graphic --test graphic_path`.
#![cfg(feature = "graphic")]

use av_win::flags::PRIVATE_BUFFER;
use av_win::testing;
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use framework::math::Rect;

/// A window whose `Paint` fills its whole area with one colour.
struct Painter {
    win: Window,
    color: u32,
}

impl WinInterface for Painter {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
}

fn painter(parent: &WinRef, color: u32, l: i32, t: i32, r: i32, b: i32) -> WinRef {
    let p: WinRef = finish_new(Painter { win: Window::new(), color });
    p.init();
    p.set_area(l, t, r, b);
    parent.child_add(&p);
    p.show_window();
    p
}

/// red, blue over it, and a green private-buffer window with a yellow child.
fn scene(main: &WinRef) -> Vec<WinRef> {
    let a = painter(main, 0xFFFF0000, 10, 10, 60, 40);
    let b = painter(main, 0xFF0000FF, 30, 20, 90, 70);
    let c = painter(main, 0xFF00FF00, 100, 10, 150, 60);
    c.set_flag(PRIVATE_BUFFER, true);
    let d = painter(&c, 0xFFFFFF00, 10, 10, 20, 20);
    vec![a, b, c, d]
}

const W: u32 = 160;
const H: u32 = 80;

fn soft_pixels() -> Vec<(u8, u8, u8)> {
    let (wm, gs) = testing::setup(W, H);
    let main = wm.get_main_window().unwrap();
    let _keep = scene(&main);
    wm.invalidate_all_windows();
    wm.plot();
    gs.screen.to_rgba().chunks(4).map(|p| (p[0], p[1], p[2])).collect()
}

fn graphic_pixels() -> Vec<(u8, u8, u8)> {
    let (wm, gs) = av_win::graphic_bind::setup(W, H).expect("graphic setup");
    let main = wm.get_main_window().unwrap();
    let keep = scene(&main);
    // The private buffer is created by the draw system.
    let pb = keep[2].get_private_buffer().expect("private buffer");
    assert!((&*pb as &dyn std::any::Any).downcast_ref::<av_win::graphic_bind::GBuf>().is_some());
    assert!(pb.draw_context().is_some(), "a cGZDrawContextAsBuffer");
    wm.invalidate_all_windows();
    wm.plot();
    gs.screen_rgba().chunks(4).map(|p| (p[0], p[1], p[2])).collect()
}

#[test]
fn fills_and_private_buffers_match_the_test_rasteriser() {
    let soft = soft_pixels();
    let real = graphic_pixels();
    // Spot checks first (readable failures), then every pixel.
    let at = |v: &Vec<(u8, u8, u8)>, x: u32, y: u32| v[(y * W + x) as usize];
    for (x, y, want) in [
        (12, 12, (255, 0, 0)),
        (59, 39, (0, 0, 255)),
        (35, 25, (0, 0, 255)),
        (89, 69, (0, 0, 255)),
        (90, 70, (0, 0, 0)),
        (101, 11, (0, 255, 0)),
        (110, 20, (255, 255, 0)),
        (119, 29, (255, 255, 0)),
        (120, 30, (0, 255, 0)),
        (149, 59, (0, 255, 0)),
        (150, 60, (0, 0, 0)),
    ] {
        assert_eq!(at(&soft, x, y), want, "test rasteriser at ({x},{y})");
        assert_eq!(at(&real, x, y), want, "Graphic draw context at ({x},{y})");
    }
    let diff: Vec<(u32, u32)> =
        (0..W * H).filter(|&i| soft[i as usize] != real[i as usize]).map(|i| (i % W, i / W)).collect();
    assert!(diff.is_empty(), "{} pixels differ, first {:?}", diff.len(), &diff[..diff.len().min(10)]);
}

/// An A8R8G8B8 buffer blitted through the screen's draw context with
/// SetAlphaBlend(1) and SetBltModulate(true) keeps the destination where the
/// source is transparent (Graphic's `ModulateAlpha` blit).
#[test]
fn alpha_blit_through_the_draw_context() {
    use av_win::draw::{color_type, lock_flags};
    let (_wm, gs) = av_win::graphic_bind::setup(8, 4).expect("graphic setup");
    let screen = av_win::services::gs().unwrap().active_draw_buffer().unwrap();
    let dc = screen.draw_context().expect("screen context");
    dc.set_color(0xFF0000FF);
    dc.fill(&Rect::new(0, 0, 8, 4));
    let src = av_win::services::gs().unwrap().create_buffer().unwrap();
    assert!(src.init(2, 1, color_type::ARGB8888));
    src.lock(lock_flags::WRITE_DISCARD);
    src.set_pixel(0, 0, src.convert_rgba_value_to_native(0, 0, 0, 0));
    src.set_pixel(1, 0, src.convert_rgba_value_to_native(255, 0, 0, 255));
    src.unlock(lock_flags::WRITE_DISCARD);
    // ModulateAlpha with a white colour: the source's own alpha (the
    // ConstantAlpha mode would use the colour's alpha only).
    dc.push_state();
    dc.set_color(0xFFFF_FFFF);
    dc.set_blt_modulate(true);
    dc.set_alpha_blend(1);
    dc.blt(&src, &Rect::new(0, 0, 2, 1), &Rect::new(2, 1, 4, 2));
    dc.pop_state();
    dc.flush();
    let px = gs.screen_rgba();
    let at = |x: usize, y: usize| (px[(y * 8 + x) * 4], px[(y * 8 + x) * 4 + 1], px[(y * 8 + x) * 4 + 2]);
    assert_eq!(at(2, 1), (0, 0, 255), "transparent source keeps the blue");
    // An opaque source wins (the 8-bit blend keeps a trace of the blue).
    let (r, g, b) = at(3, 1);
    assert!(r >= 250 && g == 0 && b <= 5, "{:?}", (r, g, b));
}
