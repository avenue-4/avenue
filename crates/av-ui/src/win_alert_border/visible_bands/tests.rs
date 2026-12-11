use std::rc::Rc;

use av_iface::BufferInterface;
use av_win::draw::GraphicSystemInterface as _;
use framework::math::Rect;
use graphic::{BufferColorType, PixelBuffer, ct};

use super::super::{WinAlertBorder, blt_edge};

const CELL: i32 = 40;

/// A 3×3 grid of 40-pixel cells like the border art: a thin line along the outer side of each edge
/// cell (solid and half-transparent pixels), the rest empty, in both the keyed colour and white.
fn border_image() -> Rc<dyn BufferInterface> {
    let b = PixelBuffer::new();
    assert!(b.init(120, 120, BufferColorType::new(ct::ARGB8888, 32)));
    for y in 0..120u32 {
        for x in 0..120u32 {
            let line = |v: u32| (2..5).contains(&v) || (115..118).contains(&v);
            let px = if line(x) || line(y) {
                if (x + y) % 7 == 0 { 0x4dff_ffff } else { 0xff19_a220 }
            } else if x % 2 == 0 {
                0x00ff_00ff
            } else {
                0x00ff_ffff
            };
            b.set_pixel(x, y, px);
        }
    }
    b.set_transparency(b.convert_rgb_value_to_native(255, 0, 255));
    b
}

/// Draws a border over a patterned screen and returns the screen's pixels.
fn painted(
    scale: u32,
    size: (i32, i32),
    blend: bool,
    draw: impl Fn(&Rc<dyn av_win::draw::BufferInterface>),
) -> Vec<u8> {
    let (_wm, gs) = av_win::graphic_bind::setup_scaled(260, 200, scale).expect("graphic setup");
    let screen = gs.active_draw_buffer().expect("screen");
    assert!(screen.lock(av_win::draw::lock_flags::WRITE_BLT));
    let context = screen.draw_context().expect("screen context");
    context.reset_to_default_state();
    for y in 0..200 {
        context.set_color(0xff00_0000 | (y * 12_345));
        context.fill(&Rect { left: 0, top: y.cast_signed(), right: 260, bottom: y.cast_signed() + 1 });
    }
    context.set_alpha_blend(i32::from(blend));
    context.set_blt_modulate(blend);
    assert!(size.0 <= 260 && size.1 <= 200);
    draw(&screen);
    context.flush();
    screen.unlock(av_win::draw::lock_flags::WRITE_BLT);
    gs.screen_rgba()
}

fn window(blend: bool) -> Rc<WinAlertBorder> {
    let w = WinAlertBorder::new();
    let flags = w.base.flags() & !av_win::flags::ALPHA_BLEND;
    w.base.set_flags_raw(if blend { flags | av_win::flags::ALPHA_BLEND } else { flags });
    w
}

fn cell() -> Rect {
    Rect { left: 0, top: 0, right: CELL, bottom: CELL }
}

#[test]
fn visible_band_draw_matches_the_full_draw_pixel_for_pixel() {
    let image = border_image();
    for scale in [1, 2] {
        for blend in [true, false] {
            for size in [(260, 200), (213, 131), (80, 80), (60, 50)] {
                let area = Rect { left: 0, top: 0, right: size.0, bottom: size.1 };
                let full = painted(scale, size, blend, |s| blt_edge(s, &image, &cell(), &area, false));
                let w = window(blend);
                let banded = painted(scale, size, blend, |s| {
                    w.blt_edge_visible(s, &image, &cell(), &area, false);
                });
                let untouched = painted(scale, size, blend, |_| {});
                assert!(full != untouched, "the border must be visible");
                assert!(full == banded, "scale {scale} blend {blend} size {size:?}");
            }
        }
    }
}

#[test]
fn only_the_thin_lines_are_drawn_when_blending() {
    let image = border_image();
    let w = window(true);
    let area = Rect { left: 0, top: 0, right: 260, bottom: 200 };
    painted(1, (260, 200), true, |s| w.blt_edge_visible(s, &image, &cell(), &area, false));
    let cached = w.visible_bands.borrow();
    let bands = cached.as_ref().expect("cached");
    let pixels: i32 = bands.draws(&area).map(|(_, to, _)| (to.right - to.left) * (to.bottom - to.top)).sum();
    let full = 2 * (260 * CELL) + 2 * ((200 - 2 * CELL) * CELL);
    assert!(pixels * 3 < full, "{pixels} of {full}");
}

#[test]
fn the_scan_is_reused_resizing_included_and_dropped_on_image_or_blend_changes() {
    let image = border_image();
    let w = window(true);
    let draw = |area: Rect, image: &Rc<dyn BufferInterface>| {
        painted(1, (260, 200), true, |s| w.blt_edge_visible(s, image, &cell(), &area, false))
    };
    // A marker in the cached bands survives only while the cache is reused.
    let mark = || w.visible_bands.borrow_mut().as_mut().expect("cached").bands = [None; 8];
    let marked = || w.visible_bands.borrow().as_ref().expect("cached").bands == [None; 8];

    let large = Rect { left: 0, top: 0, right: 260, bottom: 200 };
    draw(large, &image);
    mark();
    draw(large, &image);
    assert!(marked(), "same image: reused");
    draw(Rect { left: 0, top: 0, right: 100, bottom: 100 }, &image);
    assert!(marked(), "the bands do not depend on the window size");

    w.set_image(Some(&image));
    assert!(w.visible_bands.borrow().is_none(), "a new alert state drops the cache");

    draw(large, &image);
    mark();
    draw(large, &border_image());
    assert!(!marked(), "another image is scanned again");

    mark();
    w.base.set_flags_raw(w.base.flags() & !av_win::flags::ALPHA_BLEND);
    draw(large, &image);
    assert!(!marked(), "another blend state is scanned again");
}

#[test]
fn a_resize_moves_the_border_with_the_window() {
    let image = border_image();
    let w = window(true);
    for size in [(260, 200), (150, 120)] {
        let area = Rect { left: 0, top: 0, right: size.0, bottom: size.1 };
        let full = painted(1, size, true, |s| blt_edge(s, &image, &cell(), &area, false));
        let banded = painted(1, size, true, |s| w.blt_edge_visible(s, &image, &cell(), &area, false));
        assert!(full == banded, "size {size:?}");
    }
}
