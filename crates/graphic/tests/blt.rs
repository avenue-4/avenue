//! Software alpha blits (`graphic::blt`) on small hand-made RGB565 buffers.
//! Pixel values are chosen so every blend result is a pure copy or a no-op,
//! which keeps the expectations independent of table rounding.

use std::rc::Rc;
use std::sync::MutexGuard;

use framework::cast::*;
use framework::math::Rect;
use graphic::blt::alpha_blt::{AlphaBlt, AlphaBltInterface};
use graphic::blt::tables::{init_alpha_system, reset_alpha_system};
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

const RGB565: u32 = 5;
const BYTE8: u32 = 2;
const SRC: u16 = 0xF800; // pure red
const DST: u16 = 0x001F; // pure blue

struct Tables(
    #[allow(dead_code, reason = "held only to keep the table lock until the test ends")] MutexGuard<'static, ()>,
);

impl Tables {
    fn new() -> Tables {
        // The alpha tables are process-wide: every test file that sets them takes the binary's one turn.
        let guard = crate::alpha_turn();
        reset_alpha_system();
        init_alpha_system(&BufferColorType::new(RGB565, 16));
        Tables(guard)
    }
}

impl Drop for Tables {
    fn drop(&mut self) {
        reset_alpha_system();
    }
}

/// A buffer of `w` x `h` pixels filled with one 16-bit value.
fn solid16(w: u32, h: u32, v: u16) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    assert!(b.init(w, h, BufferColorType::new(RGB565, 16)));
    let stride = b.get_color_surface_stride().wrap::<usize>();
    let mut data = vec![0u8; stride * h as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            data[y * stride + 2 * x..][..2].copy_from_slice(&v.to_le_bytes());
        }
    }
    b.write_surface_bytes(&data);
    b
}

/// An 8-bit mask buffer filled with one level.
fn mask(w: u32, h: u32, level: u8) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    assert!(b.init(w, h, BufferColorType::new(BYTE8, 8)));
    let stride = b.get_color_surface_stride().wrap::<usize>();
    b.write_surface_bytes(&vec![level; stride * h as usize]);
    b
}

fn px(b: &PixelBuffer, x: u32, y: u32) -> u16 {
    let o = y as usize * b.get_color_surface_stride().wrap::<usize>() + 2 * x as usize;
    let s = b.surface_bytes();
    u16::from_le_bytes([s[o], s[o + 1]])
}

fn set_px(b: &PixelBuffer, x: u32, y: u32, v: u16) {
    let stride = b.get_color_surface_stride().wrap::<usize>();
    let mut s = b.surface_bytes();
    s[y as usize * stride + 2 * x as usize..][..2].copy_from_slice(&v.to_le_bytes());
    b.write_surface_bytes(&s);
}

/// Whether a pixel is the source red up to the one-level rounding of the
/// 32-level blend tables.
fn is_red(v: u16) -> bool {
    v >> 11 >= 30 && (v & 31) <= 1 && (v >> 5) & 63 <= 1
}

/// The set of destination pixels that no longer hold `DST`.
fn changed(b: &PixelBuffer, w: u32, h: u32) -> Vec<(u32, u32)> {
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| px(b, x, y) != DST).collect()
}

#[test]
fn mask_level_zero_leaves_the_destination_untouched() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(4, 4, SRC), solid16(4, 4, DST), mask(4, 4, 0));
    let ab = AlphaBlt::new();
    assert!(ab.alpha_blt_no_clip(&*src, &*dst, &*m, &Rect::new(0, 0, 4, 4), (0, 0)));
    assert!(changed(&dst, 4, 4).is_empty());
}

#[test]
fn full_mask_level_copies_the_source() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(4, 4, SRC), solid16(4, 4, DST), mask(4, 4, 31));
    let ab = AlphaBlt::new();
    assert!(ab.alpha_blt_no_clip(&*src, &*dst, &*m, &Rect::new(0, 0, 4, 4), (0, 0)));
    assert_eq!(changed(&dst, 4, 4).len(), 16);
    assert!((0..16).all(|i| is_red(px(&dst, i % 4, i / 4))));
}

#[test]
fn blit_covers_exactly_the_rectangle_at_the_destination_point() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(8, 8, SRC), solid16(8, 8, DST), mask(8, 8, 31));
    let ab = AlphaBlt::new();
    assert!(ab.alpha_blt_no_clip(&*src, &*dst, &*m, &Rect::new(1, 1, 4, 3), (3, 5)));
    let want: Vec<(u32, u32)> = (5..7).flat_map(|y| (3..6).map(move |x| (x, y))).collect();
    assert_eq!(changed(&dst, 8, 8), want);
}

#[test]
fn source_pixels_equal_to_the_transparent_colour_are_skipped() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(4, 1, SRC), solid16(4, 1, DST), mask(4, 1, 31));
    set_px(&src, 2, 0, 0x07E0);
    src.set_transparency(0x07E0);
    let ab = AlphaBlt::new();
    assert!(ab.alpha_blt_no_clip(&*src, &*dst, &*m, &Rect::new(0, 0, 4, 1), (0, 0)));
    assert_eq!(changed(&dst, 4, 1), vec![(0, 0), (1, 0), (3, 0)]);
}

#[test]
fn clip_rectangle_limits_what_is_written() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(8, 8, SRC), solid16(8, 8, DST), mask(8, 8, 31));
    let ab = AlphaBlt::new();
    let clip = Rect::new(2, 2, 5, 4);
    assert!(ab.alpha_blt(&*src, &*dst, &*m, &Rect::new(0, 0, 8, 8), (0, 0), Some(&clip)));
    let want: Vec<(u32, u32)> = (2..4).flat_map(|y| (2..5).map(move |x| (x, y))).collect();
    assert_eq!(changed(&dst, 8, 8), want);
}

#[test]
fn blit_entirely_outside_the_clip_does_nothing_and_reports_failure() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(4, 4, SRC), solid16(8, 8, DST), mask(4, 4, 31));
    let ab = AlphaBlt::new();
    let clip = Rect::new(6, 6, 8, 8);
    assert!(!ab.alpha_blt(&*src, &*dst, &*m, &Rect::new(0, 0, 4, 4), (0, 0), Some(&clip)));
    assert!(changed(&dst, 8, 8).is_empty());
}

#[test]
fn clipping_at_the_destination_edge_keeps_source_and_destination_aligned() {
    let _t = Tables::new();
    let (src, dst, m) = (solid16(4, 4, SRC), solid16(8, 8, DST), mask(4, 4, 31));
    // Mark one source pixel so a misaligned clip would show.
    set_px(&src, 3, 0, 0xFFFF);
    let ab = AlphaBlt::new();
    // Drawn at (6, 0): only the two left columns of the source fit.
    assert!(ab.alpha_blt(&*src, &*dst, &*m, &Rect::new(0, 0, 4, 4), (6, 0), None));
    assert!(is_red(px(&dst, 6, 0)));
    assert!(is_red(px(&dst, 7, 3)));
    assert_eq!(changed(&dst, 8, 8).len(), 2 * 4);
}

#[test]
fn constant_alpha_zero_changes_nothing_and_top_level_copies() {
    let _t = Tables::new();
    let ab = AlphaBlt::new();
    let (src, dst) = (solid16(3, 3, SRC), solid16(3, 3, DST));
    assert!(ab.alpha_blt_const_alpha_no_clip(&*src, &*dst, 0.0, &Rect::new(0, 0, 3, 3), (0, 0)));
    assert!(changed(&dst, 3, 3).is_empty());
    assert!(ab.alpha_blt_const_alpha_no_clip(&*src, &*dst, 0.96875, &Rect::new(0, 0, 3, 3), (0, 0)));
    assert!((0..9).all(|i| is_red(px(&dst, i % 3, i / 3))), "{:04x}", px(&dst, 0, 0));
}

#[test]
fn constant_alpha_half_lands_between_source_and_destination() {
    let _t = Tables::new();
    let ab = AlphaBlt::new();
    let (src, dst) = (solid16(1, 1, SRC), solid16(1, 1, DST));
    assert!(ab.alpha_blt_const_alpha_no_clip(&*src, &*dst, 0.5, &Rect::new(0, 0, 1, 1), (0, 0)));
    let v = px(&dst, 0, 0);
    let (red, blue) = (v >> 11, v & 31);
    assert!((14..=17).contains(&red) && (14..=17).contains(&blue), "{v:04x}");
    assert_eq!((v >> 5) & 63, 0, "no green appears");
}

#[test]
fn constant_source_colour_fills_where_the_mask_is_full() {
    let _t = Tables::new();
    let ab = AlphaBlt::new();
    let (dst, m) = (solid16(4, 1, DST), mask(4, 1, 0));
    let data = {
        let mut s = m.surface_bytes();
        s[1] = 31;
        s[2] = 31;
        s
    };
    m.write_surface_bytes(&data);
    assert!(ab.alpha_blt_const_source_no_clip(u32::from(SRC), &*dst, &*m, &Rect::new(0, 0, 4, 1), (0, 0)));
    assert_eq!(changed(&dst, 4, 1), vec![(1, 0), (2, 0)]);
    assert!(is_red(px(&dst, 1, 0)), "{:04x}", px(&dst, 1, 0));
}

#[test]
fn generic_clip_trims_source_and_destination_rectangles_together() {
    let _t = Tables::new();
    let ab = AlphaBlt::new();
    let target = solid16(10, 10, 0);
    let mut s = Rect::new(0, 0, 6, 6);
    let mut d = Rect::new(-2, 7, 4, 13);
    assert!(ab.generic_buffer_clip(&*target, &mut s, &mut d, None));
    assert_eq!((d.left, d.top, d.right, d.bottom), (0, 7, 4, 10));
    assert_eq!((s.left, s.top, s.right, s.bottom), (2, 0, 6, 3));
}
