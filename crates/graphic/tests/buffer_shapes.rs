//! The plain-buffer shape helpers (`graphic::blt::buffer_extra`): ellipse,
//! triangle, raised rectangle and rectangle outline on a small 32-bit
//! canvas. Checks pixel sets (bounds, symmetry, filled vs outline) rather
//! than recorded output.

use std::collections::BTreeSet;
use std::rc::Rc;

use framework::cast::*;
use framework::math::Rect;
use graphic::blt::buffer_extra::*;
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

const W: i32 = 24;
const H: i32 = 24;
const INK: u32 = 0x00FF_FFFF;

fn canvas() -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    assert!(b.init(W as u32, H as u32, BufferColorType::of(8)));
    b
}

fn at(b: &PixelBuffer, x: i32, y: i32) -> u32 {
    let o = y.wrap::<usize>() * b.get_color_surface_stride().wrap::<usize>() + 4 * x.wrap::<usize>();
    let s = b.surface_bytes();
    u32::from_le_bytes([s[o], s[o + 1], s[o + 2], 0])
}

fn lit(b: &PixelBuffer) -> BTreeSet<(i32, i32)> {
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).filter(|&(x, y)| at(b, x, y) != 0).collect()
}

fn bounds(s: &BTreeSet<(i32, i32)>) -> (i32, i32, i32, i32) {
    let xs = s.iter().map(|p| p.0);
    let ys = s.iter().map(|p| p.1);
    (xs.clone().min().unwrap(), ys.clone().min().unwrap(), xs.max().unwrap(), ys.max().unwrap())
}

#[test]
fn filled_ellipse_stays_in_its_box_and_is_symmetric() {
    let b = canvas();
    fill_ellipse(&*b, 4, 3, 17, 14, INK);
    let s = lit(&b);
    let (x0, y0, x1, y1) = bounds(&s);
    assert!(x0 >= 4 && x1 <= 17 && y0 >= 3 && y1 <= 14, "{:?}", bounds(&s));
    // Touches all four sides of the box and is mirrored left-right and top-bottom.
    assert_eq!((x0, y0, x1, y1), (4, 3, 17, 14));
    for &(x, y) in &s {
        assert!(s.contains(&(4 + 17 - x, y)), "no mirror of ({x},{y}) horizontally");
        assert!(s.contains(&(x, 3 + 14 - y)), "no mirror of ({x},{y}) vertically");
    }
}

#[test]
fn filled_ellipse_has_no_holes_and_leaves_the_corners_empty() {
    let b = canvas();
    fill_ellipse(&*b, 2, 2, 19, 19, INK);
    let s = lit(&b);
    for y in 2..=19 {
        let row: Vec<i32> = s.iter().filter(|p| p.1 == y).map(|p| p.0).collect();
        let (lo, hi) = (*row.first().unwrap(), *row.last().unwrap());
        assert_eq!(row.len().trunc::<i32>(), hi - lo + 1, "row {y} has a gap");
    }
    for corner in [(2, 2), (19, 2), (2, 19), (19, 19)] {
        assert!(!s.contains(&corner), "{corner:?}");
    }
    assert!(s.contains(&(10, 10)) && s.contains(&(11, 11)));
}

#[test]
fn ellipse_partly_off_the_canvas_is_clipped_not_wrapped() {
    let b = canvas();
    fill_ellipse(&*b, -6, -6, 8, 8, INK);
    let s = lit(&b);
    assert!(!s.is_empty());
    let (_, _, x1, y1) = bounds(&s);
    assert!(x1 <= 8 && y1 <= 8);
    assert!(s.contains(&(0, 0)) || s.contains(&(1, 1)));
    assert!(!s.contains(&(W - 1, 0)) && !s.contains(&(0, H - 1)));
}

/// The triangle helper walks the vertices from the top one down the left
/// side, so these tests list them top, bottom-left, bottom-right.
#[test]
fn triangle_covers_its_interior_and_stays_within_its_vertex_box() {
    let b = canvas();
    draw_triangle(&*b, 10.0, 2.0, 2.0, 18.0, 18.0, 14.0, INK);
    let s = lit(&b);
    assert!(!s.is_empty());
    let (x0, y0, x1, y1) = bounds(&s);
    assert!(x0 >= 2 && y0 >= 2 && x1 <= 18 && y1 <= 18, "{:?}", bounds(&s));
    assert!(s.contains(&(10, 10)) && s.contains(&(8, 14)));
    // Outside the left and right edges.
    assert!(!s.contains(&(3, 5)) && !s.contains(&(17, 6)) && !s.contains(&(17, 17)));
    // Rows widen from the top vertex down to the middle.
    let width = |y: i32| s.iter().filter(|p| p.1 == y).count();
    assert!(width(5) < width(9) && width(9) < width(13));
}

#[test]
fn triangle_start_vertex_does_not_change_the_shape() {
    let (a, b) = (canvas(), canvas());
    draw_triangle(&*a, 10.0, 2.0, 2.0, 18.0, 18.0, 14.0, INK);
    draw_triangle(&*b, 2.0, 18.0, 18.0, 14.0, 10.0, 2.0, INK);
    assert!(!lit(&a).is_empty());
    assert_eq!(lit(&a), lit(&b));
}

#[test]
fn triangle_beyond_the_canvas_is_clipped() {
    let b = canvas();
    draw_triangle(&*b, 15.0, -10.0, -10.0, 40.0, 40.0, 40.0, INK);
    let s = lit(&b);
    assert!(s.contains(&(14, 5)) && s.contains(&(12, 22)));
    let (x0, y0, x1, y1) = bounds(&s);
    assert!(x0 >= 0 && y0 >= 0 && x1 < W && y1 < H);
}

#[test]
fn rectangle_outline_is_hollow_with_the_requested_thickness() {
    let b = canvas();
    assert!(draw_rectangle_outline(&*b, &Rect::new(2, 3, 14, 12), INK, 2));
    let s = lit(&b);
    let want: BTreeSet<(i32, i32)> = (3..12)
        .flat_map(|y| (2..14).map(move |x| (x, y)))
        .filter(|&(x, y)| !(4..12).contains(&x) || !(5..10).contains(&y))
        .collect();
    assert_eq!(s, want);
}

#[test]
fn raised_rect_fills_and_bevels_light_top_left_dark_bottom_right() {
    let b = canvas();
    let r = Rect::new(2, 2, 12, 10);
    assert!(draw_raised_rect(&*b, &r, 100, 100, 100, true, true));
    let fill = b.convert_rgb_value_to_native(100, 100, 100);
    let light = b.convert_rgb_value_to_native(100 + 0x38, 100 + 0x38, 100 + 0x38);
    let dark = b.convert_rgb_value_to_native(100 - 0x38, 100 - 0x38, 100 - 0x38);
    assert_eq!(at(&b, 5, 5), fill & 0xFF_FFFF);
    assert_eq!(at(&b, 5, 2), light & 0xFF_FFFF, "top edge");
    assert_eq!(at(&b, 2, 5), light & 0xFF_FFFF, "left edge");
    assert_eq!(at(&b, 11, 5), dark & 0xFF_FFFF, "right edge");
    assert_eq!(at(&b, 5, 9), dark & 0xFF_FFFF, "bottom edge");
    // Nothing outside the rectangle.
    assert!(lit(&b).iter().all(|&(x, y)| (2..12).contains(&x) && (2..10).contains(&y)));
}

#[test]
fn sunken_rect_swaps_the_bevel_and_no_fill_leaves_the_inside_alone() {
    let b = canvas();
    let r = Rect::new(2, 2, 12, 10);
    assert!(draw_raised_rect(&*b, &r, 100, 100, 100, false, false));
    let light = b.convert_rgb_value_to_native(156, 156, 156) & 0xFF_FFFF;
    let dark = b.convert_rgb_value_to_native(44, 44, 44) & 0xFF_FFFF;
    assert_eq!(at(&b, 5, 2), dark);
    assert_eq!(at(&b, 11, 5), light);
    assert_eq!(at(&b, 5, 5), 0, "inside untouched without fill");
}

#[test]
fn raised_rect_channels_clamp_at_the_ends_of_the_range() {
    let b = canvas();
    assert!(draw_raised_rect(&*b, &Rect::new(1, 1, 8, 8), 250, 5, 128, true, false));
    let light = b.convert_rgb_value_to_native(255, 5 + 0x38, 128 + 0x38) & 0xFF_FFFF;
    let dark = b.convert_rgb_value_to_native(250 - 0x38, 0, 128 - 0x38) & 0xFF_FFFF;
    assert_eq!(at(&b, 3, 1), light);
    assert_eq!(at(&b, 3, 7), dark);
}
