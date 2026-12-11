//! Shade, shadow, bright and stretched-shade blits (`graphic::blt::alpha`) on
//! small hand-made RGB565 buffers, plus clipped and out-of-bounds variants.
//! Expected pixels come from the documented intent (level 15 = unchanged,
//! 0 = quarter, 31 = four times, saturated), with a one-level tolerance for
//! the 5-bit table rounding.

use std::rc::Rc;
use std::sync::MutexGuard;

use framework::cast::*;
use framework::math::Rect;
use graphic::blt::alpha::*;
use graphic::blt::tables::{init_alpha_system, reset_alpha_system};
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

const RGB565: u32 = 5;
const BYTE8: u32 = 2;
/// Red channel 8 of 31, nothing else.
const DIM_RED: u16 = 8 << 11;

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

fn red(v: u16) -> u16 {
    v >> 11
}

/// Pixels that no longer hold `DIM_RED`.
fn changed(b: &PixelBuffer, w: u32, h: u32) -> Vec<(u32, u32)> {
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| px(b, x, y) != DIM_RED).collect()
}

#[test]
fn shade_level_15_leaves_pixels_alone() {
    let _t = Tables::new();
    let (dst, m) = (solid16(4, 4, DIM_RED), mask(4, 4, 15));
    assert!(shade_blt_no_clip(&*dst, &*m, &Rect::new(0, 0, 4, 4), (0, 0)));
    assert!(changed(&dst, 4, 4).is_empty());
}

#[test]
fn shade_level_0_darkens_and_level_31_brightens_to_saturation() {
    let _t = Tables::new();
    let (dst, m) = (solid16(2, 1, DIM_RED), mask(2, 1, 0));
    assert!(shade_blt_no_clip(&*dst, &*m, &Rect::new(0, 0, 2, 1), (0, 0)));
    // About a quarter of 8.
    assert!((1..=3).contains(&red(px(&dst, 0, 0))), "{:04x}", px(&dst, 0, 0));
    assert_eq!(px(&dst, 0, 0) & 0x07FF, 0, "other channels stay black");

    let (dst, m) = (solid16(2, 1, DIM_RED), mask(2, 1, 31));
    assert!(shade_blt_no_clip(&*dst, &*m, &Rect::new(0, 0, 2, 1), (0, 0)));
    // Four times 8 saturates at the channel maximum.
    assert!(red(px(&dst, 1, 0)) >= 30, "{:04x}", px(&dst, 1, 0));
}

#[test]
fn shade_only_touches_the_destination_rectangle_and_reads_the_mask_at_the_source_rect() {
    let _t = Tables::new();
    let (dst, m) = (solid16(8, 8, DIM_RED), mask(8, 8, 15));
    // One shaded mask byte at (3, 2): blitting rect (3,2)-(4,3) to (6,5) must darken only (6,5).
    let stride = m.get_color_surface_stride().wrap::<usize>();
    let mut bytes = m.surface_bytes();
    bytes[2 * stride + 3] = 0;
    m.write_surface_bytes(&bytes);
    assert!(shade_blt_no_clip(&*dst, &*m, &Rect::new(3, 2, 4, 3), (6, 5)));
    assert_eq!(changed(&dst, 8, 8), vec![(6, 5)]);
}

#[test]
fn shade_clip_limits_the_shaded_area() {
    let _t = Tables::new();
    let (dst, m) = (solid16(8, 8, DIM_RED), mask(8, 8, 0));
    let clip = Rect::new(2, 2, 5, 4);
    assert!(shade_blt(&*dst, &*m, &Rect::new(0, 0, 8, 8), (0, 0), Some(&clip)));
    let want: Vec<(u32, u32)> = (2..4).flat_map(|y| (2..5).map(move |x| (x, y))).collect();
    assert_eq!(changed(&dst, 8, 8), want);
}

#[test]
fn shade_outside_the_clip_or_the_target_reports_failure_and_writes_nothing() {
    let _t = Tables::new();
    let (dst, m) = (solid16(4, 4, DIM_RED), mask(8, 8, 0));
    let clip = Rect::new(10, 10, 12, 12);
    assert!(!shade_blt(&*dst, &*m, &Rect::new(0, 0, 4, 4), (0, 0), Some(&clip)));
    assert!(!shade_blt(&*dst, &*m, &Rect::new(0, 0, 4, 4), (9, 9), None));
    assert!(!shade_blt(&*dst, &*m, &Rect::new(0, 0, 4, 4), (-9, -9), None));
    assert!(changed(&dst, 4, 4).is_empty());
}

#[test]
fn shade_partly_off_the_target_keeps_source_and_destination_aligned() {
    let _t = Tables::new();
    let (dst, m) = (solid16(4, 4, DIM_RED), mask(4, 4, 15));
    // Only mask column 3 shades; drawn at x = -2 it lands on destination column 1.
    let stride = m.get_color_surface_stride().wrap::<usize>();
    let mut bytes = m.surface_bytes();
    for y in 0..4 {
        bytes[y * stride + 3] = 0;
    }
    m.write_surface_bytes(&bytes);
    assert!(shade_blt(&*dst, &*m, &Rect::new(0, 0, 4, 4), (-2, 0), None));
    let want: Vec<(u32, u32)> = (0..4).map(|y| (1, y)).collect();
    assert_eq!(changed(&dst, 4, 4), want);
}

#[test]
fn additional_alpha_zero_cancels_the_shade_and_one_keeps_it() {
    let _t = Tables::new();
    let (dst, m) = (solid16(2, 1, DIM_RED), mask(2, 1, 0));
    assert!(shade_blt_with_additional_alpha_no_clip(&*dst, &*m, 0.0, &Rect::new(0, 0, 2, 1), (0, 0)));
    assert!(changed(&dst, 2, 1).is_empty(), "alpha 0 pulls every level to 15");
    assert!(shade_blt_with_additional_alpha_no_clip(&*dst, &*m, 1.0, &Rect::new(0, 0, 2, 1), (0, 0)));
    assert!((1..=3).contains(&red(px(&dst, 0, 0))), "{:04x}", px(&dst, 0, 0));
}

#[test]
fn custom_table_replaces_masked_pixels_only() {
    let _t = Tables::new();
    let dst = solid16(4, 1, DIM_RED);
    let m = mask(4, 1, 0);
    let mut bytes = m.surface_bytes();
    bytes[1] = 1;
    bytes[3] = 200;
    m.write_surface_bytes(&bytes);
    let mut table = vec![0u16; 65536];
    table[DIM_RED as usize] = 0x07E0;
    let ok = shade_blt_const_alpha_no_clip(&*dst, &*m, &Rect::new(0, 0, 4, 1), (0, 0), ShadeTable::Custom(&table));
    assert!(ok);
    assert_eq!(changed(&dst, 4, 1), vec![(1, 0), (3, 0)]);
    assert_eq!(px(&dst, 1, 0), 0x07E0);
    assert_eq!(px(&dst, 3, 0), 0x07E0);
}

#[test]
fn shadow_halves_and_bright_doubles_where_the_mask_is_set() {
    let _t = Tables::new();
    let (dst, m) = (solid16(3, 1, DIM_RED), mask(3, 1, 0));
    let mut bytes = m.surface_bytes();
    bytes[1] = 255;
    m.write_surface_bytes(&bytes);
    assert!(shadow_blit_const_alpha_no_clip(&*dst, &*m, &Rect::new(0, 0, 3, 1), (0, 0)));
    assert_eq!(changed(&dst, 3, 1), vec![(1, 0)]);
    assert!((3..=5).contains(&red(px(&dst, 1, 0))), "{:04x}", px(&dst, 1, 0));

    let (dst, m) = (solid16(3, 1, DIM_RED), mask(3, 1, 0));
    let mut bytes = m.surface_bytes();
    bytes[1] = 255;
    m.write_surface_bytes(&bytes);
    assert!(bright_blit_const_alpha_no_clip(&*dst, &*m, &Rect::new(0, 0, 3, 1), (0, 0)));
    assert_eq!(changed(&dst, 3, 1), vec![(1, 0)]);
    assert!((15..=17).contains(&red(px(&dst, 1, 0))), "{:04x}", px(&dst, 1, 0));
}

#[test]
fn shadow_and_bright_clip_to_the_target() {
    let _t = Tables::new();
    let (dst, m) = (solid16(4, 4, DIM_RED), mask(4, 4, 255));
    assert!(shadow_blit_const_alpha(&*dst, &*m, &Rect::new(0, 0, 4, 4), (2, 2), None));
    let want: Vec<(u32, u32)> = (2..4).flat_map(|y| (2..4).map(move |x| (x, y))).collect();
    assert_eq!(changed(&dst, 4, 4), want);
    assert!(!bright_blit_const_alpha(&*dst, &*m, &Rect::new(0, 0, 4, 4), (4, 0), None));
}

#[test]
fn stretch_shade_darkens_the_two_by_two_block_of_the_first_mask_byte() {
    let _t = Tables::new();
    let (dst, m) = (solid16(4, 4, DIM_RED), mask(2, 2, 15));
    let mut bytes = m.surface_bytes();
    bytes[0] = 0;
    m.write_surface_bytes(&bytes);
    assert!(shade_blt_stretch_no_clip(&*dst, &*m, &Rect::new(0, 0, 2, 2), &Rect::new(0, 0, 4, 4)));
    let hit = changed(&dst, 4, 4);
    for p in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(hit.contains(&p), "{p:?} not shaded: {hit:?}");
    }
    assert!((1..=3).contains(&red(px(&dst, 0, 0))));
}

#[test]
fn stretch_shade_needs_a_destination_exactly_twice_the_mask_width() {
    let _t = Tables::new();
    let (dst, m0) = (solid16(4, 4, DIM_RED), mask(2, 2, 0));
    assert!(shade_blt_stretch_no_clip(&*dst, &*m0, &Rect::new(0, 0, 2, 2), &Rect::new(0, 0, 3, 3)));
    assert!(changed(&dst, 4, 4).is_empty());
}

#[test]
fn stretch_shade_entirely_outside_the_clip_fails() {
    let _t = Tables::new();
    let (dst, m) = (solid16(4, 4, DIM_RED), mask(2, 2, 0));
    let clip = Rect::new(10, 10, 12, 12);
    assert!(!shade_blt_stretch(&*dst, &*m, &Rect::new(0, 0, 2, 2), &Rect::new(0, 0, 4, 4), Some(&clip)));
    assert!(changed(&dst, 4, 4).is_empty());
}
