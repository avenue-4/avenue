//! `Font` and `FontSysImpl` on the synthetic font of `font_support`.

#[path = "font_support/mod.rs"]
#[allow(clippy::duplicate_mod, reason = "each test binary compiles its own copy of the shared support module")]
mod synth;

use std::rc::Rc;

use framework::cast::*;
use graphic::font::{Font, FontInterface, FontSysImpl};

fn new_font(dir: &synth::FontDir, size: u32, aa: u32, style: u32) -> Rc<Font> {
    let f = Font::new();
    framework::refcount::add_ref(&*f);
    f.set_file_path(dir.font().to_str().unwrap());
    f.set_size(size);
    if style != 0 {
        f.set_style(style, true);
    }
    f.set_antialiasing(aa);
    assert!(f.init(), "Init");
    f
}

/// Advance of each test character at 10 px (design units / 100).
fn adv(c: char) -> i32 {
    match c {
        'A' => 7,
        'B' => 9,
        'i' => 3,
        ' ' => 4,
        _ => unreachable!(),
    }
}

fn width(f: &Font, t: &str) -> i32 {
    f.get_string_width(t.as_bytes(), t.len().trunc::<u32>()).cast_signed()
}

#[test]
fn string_width_is_the_sum_of_the_glyph_advances() {
    let dir = synth::FontDir::new("font-width");
    let f = new_font(&dir, 10, 3, 0);
    for t in ["A", "B", "i", " ", "AB", "A i", "BiBA"] {
        assert_eq!(width(&f, t), t.chars().map(adv).sum::<i32>(), "{t:?}");
    }
    assert_eq!(width(&f, ""), 0);
}

#[test]
fn widths_scale_with_the_size() {
    let dir = synth::FontDir::new("font-scale");
    let f10 = new_font(&dir, 10, 3, 0);
    let f20 = new_font(&dir, 20, 3, 0);
    assert_eq!(width(&f20, "ABi"), 2 * width(&f10, "ABi"));
}

#[test]
fn spacing_adjustment_adds_to_every_advance() {
    let dir = synth::FontDir::new("font-spacing");
    let f = new_font(&dir, 10, 3, 0);
    f.set_spacing_adjustment(2, 0);
    assert_eq!(width(&f, "AB"), 16 + 2 * 2);
    f.set_spacing_adjustment(0, 0);
    assert_eq!(width(&f, "AB"), 16);
}

#[test]
fn advance_scaling_multiplies_the_advances() {
    let dir = synth::FontDir::new("font-advscale");
    let f = new_font(&dir, 10, 3, 0);
    f.set_advance_scaling(2.0, 1.0);
    assert_eq!(width(&f, "AB"), 32);
    assert_eq!(f.get_advance_width(b"AB", 2), 14);
}

#[test]
fn char_width_is_the_ink_of_the_first_glyph_and_visible_width_counts_glyphs() {
    let dir = synth::FontDir::new("font-ink");
    let f = new_font(&dir, 10, 3, 0);
    assert_eq!(f.char_width(b"A", 1), 5);
    assert_eq!(f.char_width(b"B", 1), 8 + 1);
    assert_eq!(f.char_width(b"i", 1), 1);
    assert_eq!(f.char_width(b" ", 1), 0, "a space has no ink");
    assert_eq!(f.get_string_visible_width(b"A i", 3), (14, 3));
    assert_eq!(f.get_x_offset(b"A", 1), 1, "the box starts 1 px after the pen");
}

#[test]
fn glyph_cache_holds_a_solid_bitmap_of_the_designed_box() {
    let dir = synth::FontDir::new("font-cache");
    let f = new_font(&dir, 10, 3, 0);
    let g = f.get_char_data('A' as u32).unwrap();
    assert_eq!((g.right - g.left, g.bottom - g.top), (5, 7));
    assert_eq!((g.x_offset, g.advance), (1, 7));
    let cache = f.cache();
    let first = cache.row(g.top.cast_unsigned())[g.left.wrap::<usize>()];
    assert!(first >= 250, "interior coverage is full: {first}");
    for y in g.top..g.bottom {
        assert!(
            cache.row(y.cast_unsigned())[g.left.wrap::<usize>()..g.right.wrap::<usize>()].iter().all(|&v| v == first)
        );
    }
}

#[test]
fn glyphs_share_the_cache_side_by_side_without_overlap() {
    let dir = synth::FontDir::new("font-cache2");
    let f = new_font(&dir, 10, 3, 0);
    let a = f.get_char_data('A' as u32).unwrap();
    let b = f.get_char_data('B' as u32).unwrap();
    let i = f.get_char_data('i' as u32).unwrap();
    assert_eq!((b.right - b.left, i.right - i.left), (9, 1));
    let mut spans = [(a.left, a.right), (b.left, b.right), (i.left, i.right)];
    spans.sort_unstable();
    assert!(spans.windows(2).all(|w| w[0].1 <= w[1].0), "{spans:?}");
}

#[test]
fn only_mapped_characters_are_available() {
    let dir = synth::FontDir::new("font-avail");
    let f = new_font(&dir, 10, 3, 0);
    assert!(f.is_char_available(b"A", 1));
    assert!(f.is_char_available(b"A iB", 4));
    assert!(!f.is_char_available(b"Z", 1));
    assert!(!f.is_char_available(b"AZ", 2));
}

#[test]
fn underline_and_strikeout_add_ink_when_drawing() {
    use graphic::font::FontSurface;
    use graphic::{BufferColorType, BufferInterface, PixelBuffer};
    let dir = synth::FontDir::new("font-style");
    let ink = |style: u32| -> usize {
        let f = new_font(&dir, 10, 3, style);
        let buf = PixelBuffer::new();
        assert!(buf.init(24, 16, BufferColorType::of(9)));
        assert!(f.draw_text_line(Some(FontSurface::Buffer(&*buf)), 2, 2, b"g", 1, 0xFFFF_0000, 0, None, None));
        buf.surface_bytes().chunks(4).filter(|p| p[2] != 0).count()
    };
    let plain = ink(0);
    assert_eq!(plain, 3 * 7);
    assert!(ink(graphic::font::style::UNDERLINE) > plain);
    assert!(ink(graphic::font::style::STRIKEOUT) > plain);
}

#[test]
fn drawing_a_glyph_paints_its_box_at_the_pen_position() {
    use graphic::font::FontSurface;
    use graphic::{BufferColorType, BufferInterface, PixelBuffer};
    let dir = synth::FontDir::new("font-draw");
    let f = new_font(&dir, 10, 3, 0);
    let buf = PixelBuffer::new();
    assert!(buf.init(20, 12, BufferColorType::of(9)));
    assert!(f.draw_text_line(Some(FontSurface::Buffer(&*buf)), 3, 2, b"A", 1, 0xFFFF_0000, 0, None, None));
    let stride = buf.get_color_surface_stride().wrap::<usize>();
    let bytes = buf.surface_bytes();
    let red = |x: usize, y: usize| bytes[y * stride + 4 * x + 2];
    let lit: Vec<(usize, usize)> =
        (0..12).flat_map(|y| (0..20).map(move |x| (x, y))).filter(|&(x, y)| red(x, y) != 0).collect();
    // Pen at x = 3 plus the 1 px offset; rows 2..9 from the pen's top.
    let want: Vec<(usize, usize)> = (2..9).flat_map(|y| (4..9).map(move |x| (x, y))).collect();
    assert_eq!(lit, want);
    assert!(red(4, 2) >= 250);
}

#[test]
fn clip_rectangle_limits_the_drawn_text() {
    use framework::math::Rect;
    use graphic::font::FontSurface;
    use graphic::{BufferColorType, BufferInterface, PixelBuffer};
    let dir = synth::FontDir::new("font-clip");
    let f = new_font(&dir, 10, 3, 0);
    let buf = PixelBuffer::new();
    assert!(buf.init(20, 12, BufferColorType::of(9)));
    let clip = Rect::new(0, 0, 6, 5);
    assert!(f.draw_text_line(Some(FontSurface::Buffer(&*buf)), 3, 2, b"A", 1, 0xFFFF_0000, 0, Some(&clip), None));
    let stride = buf.get_color_surface_stride().wrap::<usize>();
    let bytes = buf.surface_bytes();
    for y in 0..12 {
        for x in 0..20 {
            if bytes[y * stride + 4 * x + 2] != 0 {
                assert!(x < 6 && y < 5, "({x}, {y}) lies outside the clip");
            }
        }
    }
    assert!(bytes[2 * stride + 4 * 4 + 2] != 0, "the part inside the clip is drawn");
}

#[test]
fn font_reports_the_family_name_of_its_file() {
    let dir = synth::FontDir::new("font-name");
    let f = new_font(&dir, 10, 3, 0);
    assert_eq!(f.get_name(), "Synth");
    assert_eq!(f.get_size(), 10);
}

// ---------------------------------------------------------------- font system

fn dir_arg(dir: &synth::FontDir) -> String {
    format!("{}/", dir.0.display())
}

#[test]
fn font_system_adds_every_font_of_a_directory() {
    let dir = synth::FontDir::new("sys-add");
    synth::write_font(&dir.0, "Other.ttf", "Other");
    std::fs::write(dir.0.join("notes.txt"), b"not a font").unwrap();
    let sys = FontSysImpl::new();
    assert!(sys.init());
    assert_eq!(sys.add_all_fonts_from_directory(&dir_arg(&dir)), 2);
    let mut names: Vec<String> = sys.enumerate_font_info().into_iter().map(|i| i.name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names, ["Other", "Synth"]);
    assert!(sys.is_font_available("Synth", 12, 0));
    assert!(!sys.is_font_available("Missing", 12, 0));
}

#[test]
fn acquiring_a_shared_font_twice_gives_the_same_object() {
    let dir = synth::FontDir::new("sys-share");
    let sys = FontSysImpl::new();
    assert!(sys.init());
    assert!(sys.add_font(dir.font().to_str().unwrap()));
    let a = sys.font_acquire_by_name("Synth", 0, 12, 0, true).expect("known family");
    let b = sys.font_acquire_by_name("Synth", 0, 12, 0, true).expect("known family");
    assert!(Rc::ptr_eq(&a, &b));
    let c = sys.font_acquire_by_name("Synth", 0, 12, 0, false).expect("known family");
    assert!(!Rc::ptr_eq(&a, &c), "an unshared request makes its own font");
    assert_eq!(a.get_size(), 12);
}

#[test]
fn acquiring_by_path_loads_the_file_at_the_asked_size() {
    let dir = synth::FontDir::new("sys-path");
    let sys = FontSysImpl::new();
    assert!(sys.init());
    let f = sys.font_acquire_by_path(dir.font().to_str().unwrap(), 14, 3, true).expect("loads");
    assert_eq!((f.get_size(), f.get_name().as_str()), (14, "Synth"));
    assert!(sys.font_acquire_by_path(dir.0.join("none.ttf").to_str().unwrap(), 14, 3, true).is_none());
}
