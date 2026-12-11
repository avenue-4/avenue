//! The text side of `Font`: code-page helpers, line-break rules and the
//! layout calculations, on the synthetic font of `font_support`. Expected
//! widths follow from its advances (at 10 px: A 7, B 9, i 3, space 4).

#[path = "font_support/mod.rs"]
mod synth;

use std::cell::Cell;
use std::rc::Rc;

use framework::Object;
use framework::cast::*;
use framework::math::Rect;
use graphic::font::text;
use graphic::font::{Font, FontInterface, FontSurface};

fn new_font(dir: &synth::FontDir, size: u32, aa: u32) -> Rc<Font> {
    let f = Font::new();
    framework::refcount::add_ref(&*f);
    f.set_file_path(dir.font().to_str().unwrap());
    f.set_size(size);
    f.set_antialiasing(aa);
    assert!(f.init());
    f
}

// ------------------------------------------------------------ pure helpers

#[test]
fn shift_jis_lead_bytes_are_the_two_documented_ranges() {
    for b in 0..=255u8 {
        let want = (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b);
        assert_eq!(text::mbcs_is_lead_byte(b, 932), want, "{b:#04x}");
    }
}

#[test]
fn single_byte_code_pages_have_no_lead_bytes() {
    for cp in [0, 1252, 1250, 437] {
        assert!((0..=255u8).all(|b| !text::mbcs_is_lead_byte(b, cp)), "cp {cp}");
    }
}

#[test]
fn char_length_in_utf8_follows_the_lead_byte() {
    let len = |s: &str| text::char_length(s.as_bytes(), s.len().trunc::<u32>(), 8);
    assert_eq!(len("a"), 1);
    assert_eq!(len("é"), 2);
    assert_eq!(len("€"), 3);
    assert_eq!(len("😀"), 4);
    assert_eq!(text::char_length(b"", 0, 8), 0);
}

#[test]
fn char_length_in_a_double_byte_code_page_takes_a_trail_byte() {
    assert_eq!(text::char_length(&[0x82, 0xA0, b'a'], 3, 932), 2);
    assert_eq!(text::char_length(b"abc", 3, 932), 1);
}

#[test]
fn thai_characters_are_the_thai_block() {
    assert!(text::utf16_is_thai_char(0x0E01));
    assert!(text::utf16_is_thai_char(0x0E5B));
    assert!(!text::utf16_is_thai_char(0x0041));
    assert!(!text::utf16_is_thai_char(0x0F00));
}

#[test]
fn thai_tone_marks_and_vowels_above_are_decorations() {
    // MAI EK (tone mark) and SARA I (upper vowel) attach to the previous consonant.
    assert!(text::utf16_is_thai_decoration_char(0x0E48));
    assert!(text::utf16_is_thai_decoration_char(0x0E34));
    assert!(!text::utf16_is_thai_decoration_char(0x0E01), "KO KAI is a base consonant");
    assert!(!text::utf16_is_thai_decoration_char(0x0041));
}

#[test]
fn closing_punctuation_may_not_begin_a_line_and_opening_may_not_end_one() {
    assert!(!text::utf16_is_allowed_to_begin_line(0x3001), "ideographic comma");
    assert!(!text::utf16_is_allowed_to_begin_line(0xFF09), "fullwidth right parenthesis");
    assert!(text::utf16_is_allowed_to_begin_line(0x3042), "hiragana A");
    assert!(!text::utf16_is_allowed_to_end_line(0xFF08), "fullwidth left parenthesis");
    assert!(!text::utf16_is_allowed_to_end_line(u32::from('(')));
    assert!(text::utf16_is_allowed_to_end_line(0x3042));
}

#[test]
fn spaces_break_words_and_letters_do_not() {
    assert!(text::is_char_word_breaking(u16::from(b' ')));
    assert!(!text::is_char_word_breaking(u16::from(b'a')));
}

#[test]
fn a_word_runs_through_its_trailing_spaces() {
    let s: Vec<u16> = "ab  cd".encode_utf16().collect();
    let word = |o: usize| text::utf16_get_word(|i| s.get(o + i).copied().unwrap_or(0), (s.len() - o).trunc::<u32>());
    assert_eq!((word(0), word(4)), (4, 2));
}

#[test]
fn utf8_converts_to_utf16_units() {
    let mut d = [0u16; 8];
    let mut n = 8;
    let used = text::convert_to_utf16("aé€".as_bytes(), 6, 8, &mut d, &mut n);
    assert_eq!(used, 6);
    assert_eq!((n, &d[..3]), (3, &[0x61, 0xE9, 0x20AC][..]));
}

// ------------------------------------------------------------------- layout

const TEXT: &[u8] = b"AB AB iA";
// Cumulative advances of TEXT: 7 16 20 27 36 40 43 50.

#[test]
fn chars_that_fit_stop_before_the_first_one_that_overflows() {
    let dir = synth::FontDir::new("txt-chars");
    let f = new_font(&dir, 10, 3);
    for (width, want_chars, want_w) in
        [(6, 0, 0), (7, 1, 7), (15, 1, 7), (16, 2, 16), (39, 5, 36), (40, 6, 40), (100, 8, 50)]
    {
        let mut w = 0;
        assert_eq!(f.calculate_chars_to_fit_in_width(TEXT, 8, width, Some(&mut w)), want_chars, "width {width}");
        assert_eq!(w, want_w, "width {width}");
    }
}

#[test]
fn lines_grow_as_the_width_shrinks() {
    let dir = synth::FontDir::new("txt-lines");
    let f = new_font(&dir, 10, 3);
    assert_eq!(f.calculate_number_of_lines(TEXT, 8, 100), 1);
    assert_eq!(f.calculate_number_of_lines(TEXT, 8, 40), 2);
    assert_eq!(f.calculate_number_of_lines(TEXT, 8, 20), 3);
    let counts: Vec<u32> = [100, 60, 40, 30, 20, 16].iter().map(|&w| f.calculate_number_of_lines(TEXT, 8, w)).collect();
    assert!(counts.windows(2).all(|p| p[0] <= p[1]), "{counts:?}");
}

#[test]
fn whole_words_that_fit_wrap_at_word_boundaries() {
    let dir = synth::FontDir::new("txt-words");
    let f = new_font(&dir, 10, 3);
    let mut w = 0;
    assert_eq!(f.calculate_words_to_fit_in_width(TEXT, 8, 100, Some(&mut w), 0), 8);
    assert_eq!(f.calculate_words_to_fit_in_width(TEXT, 8, 20, None, 0), 3, "'AB ' fits, the next word does not");
    assert_eq!(f.calculate_words_to_fit_in_width(TEXT, 8, 40, None, 0), 6);
}

#[test]
fn single_line_text_area_is_the_string_width_by_the_line_height() {
    let dir = synth::FontDir::new("txt-area");
    let f = new_font(&dir, 10, 3);
    let line = f.get_line_height();
    let mut r = Rect::new(0, 0, 0, 0);
    f.calculate_text_area(TEXT, 8, &mut r, false, false);
    assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 50, line));
}

#[test]
fn multi_line_text_area_keeps_the_width_and_grows_in_height() {
    let dir = synth::FontDir::new("txt-area-ml");
    let f = new_font(&dir, 10, 3);
    let line = f.get_line_height();
    let mut r = Rect::new(0, 0, 30, 0);
    f.calculate_text_area(TEXT, 8, &mut r, true, true);
    assert_eq!((r.right, r.bottom), (30, 2 * line));
}

#[test]
fn ellipsis_shortens_text_to_fit_the_rectangle() {
    let dir = synth::FontDir::new("txt-ellipsis");
    let f = new_font(&dir, 10, 3);
    let mut t = b"ABABABABAB".to_vec();
    f.format_for_ellipsis(&mut t, b"i", &Rect::new(0, 0, 40, 12), false);
    assert!(t.len() < 10);
    assert!(t.ends_with(b"i"));
    assert!(t[..t.len() - 1].iter().all(|c| matches!(c, b'A' | b'B')));
    assert!(f.get_string_width(&t, t.len().trunc::<u32>()) <= 40);
    let mut short = b"AB".to_vec();
    f.format_for_ellipsis(&mut short, b"i", &Rect::new(0, 0, 40, 12), false);
    assert_eq!(short, b"AB", "text that fits is left alone");
}

// ----------------------------------------------------------- renderer + palette

/// A renderer that counts Init / Shutdown. Its references are its `Rc`s: a
/// clone is the `AddRef`, a drop the Release, read by `font_refs`.
struct CountingRenderer {
    inits: Cell<u32>,
    shutdowns: Cell<u32>,
}

/// The references the font holds on the renderer: its `Rc`s less the test's own.
fn font_refs(r: &Rc<CountingRenderer>) -> usize {
    Rc::strong_count(r) - 1
}

impl Object for CountingRenderer {}

impl graphic::font::FontRenderer for CountingRenderer {
    fn init(&self, _font: &dyn FontInterface) -> bool {
        self.inits.set(self.inits.get() + 1);
        true
    }
    fn shutdown(&self, _font: &dyn FontInterface) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
    fn draw_begin(&self, _font: &dyn FontInterface, _s: FontSurface<'_>, _mode: u32) -> bool {
        true
    }
    fn draw_end(&self, _font: &dyn FontInterface, _s: FontSurface<'_>, _mode: u32) -> bool {
        true
    }
    fn draw_chars(
        &self,
        _f: &dyn FontInterface,
        _s: FontSurface<'_>,
        _g: &[graphic::font::GlyphInfo<'_>],
        _m: u32,
        _c: &[u32],
        _clip: Option<&Rect>,
    ) -> bool {
        true
    }
}

/// A font dropped while still counted shuts its renderer down once; one whose
/// last release already shut it down does not do it again.
#[test]
fn dropping_a_font_shuts_its_renderer_down_once() {
    let dir = synth::FontDir::new("txt-renderer");
    let make = || {
        let r = Rc::new(CountingRenderer { inits: Cell::new(0), shutdowns: Cell::new(0) });
        let f = new_font(&dir, 12, 3);
        f.set_renderer(Some(r.clone()));
        (f, r)
    };
    let (f, r) = make();
    assert_eq!((r.inits.get(), r.shutdowns.get(), font_refs(&r)), (1, 0, 1));
    framework::refcount::add_ref(&*f);
    drop(f);
    assert_eq!((r.shutdowns.get(), font_refs(&r)), (1, 0));
    let (f, r) = make();
    assert_eq!(framework::refcount::release(&*f), 0);
    assert_eq!(r.shutdowns.get(), 1);
    drop(f);
    assert_eq!((r.shutdowns.get(), font_refs(&r)), (1, 0));
}

/// Shutting the font down drops the current palette and empties the palette
/// list, so a font that is set up again builds its palette anew.
#[test]
fn shutdown_drops_the_palettes() {
    let dir = synth::FontDir::new("txt-palette");
    let f = new_font(&dir, 12, 2);
    f.set_current_palette(0xFF3C78B4, 0);
    assert!(f.current_palette().is_some());
    assert!(f.cached_palette_count() > 0);
    assert!(f.shutdown());
    assert!(f.current_palette().is_none());
    assert_eq!(f.cached_palette_count(), 0);
}

// ---------------------------------------------------------------- paragraphs

/// Draws `text` as a paragraph in `rect` of a 64 x 48 buffer and returns the
/// inclusive (first, last) lit columns of every row that has ink.
fn paragraph_rows(f: &Font, rect: &Rect, text: &[u8], align: i32) -> Vec<(usize, usize, usize)> {
    use graphic::{BufferColorType, BufferInterface, PixelBuffer};
    let buf = PixelBuffer::new();
    assert!(buf.init(64, 48, BufferColorType::of(9)));
    assert!(f.draw_text_paragraph(
        Some(FontSurface::Buffer(&*buf)),
        rect,
        text,
        text.len().trunc::<u32>(),
        align,
        0xFFFF_0000,
        graphic::font::DEFAULT_COLOR,
        None,
        None
    ));
    let stride = buf.get_color_surface_stride().wrap::<usize>();
    let bytes = buf.surface_bytes();
    (0..48)
        .filter_map(|y| {
            let xs: Vec<usize> = (0..64).filter(|&x| bytes[y * stride + 4 * x + 2] != 0).collect();
            Some((y, *xs.first()?, *xs.last()?))
        })
        .collect()
}

#[test]
fn paragraph_that_fits_draws_one_line_at_the_top_of_the_rectangle() {
    let dir = synth::FontDir::new("para-one");
    let f = new_font(&dir, 10, 3);
    let rows = paragraph_rows(&f, &Rect::new(2, 3, 62, 40), TEXT, 0);
    assert!(!rows.is_empty());
    let (first, last) = (rows[0].0, rows[rows.len() - 1].0);
    assert!(first >= 3 && last - first < f.get_line_height().wrap::<usize>(), "{rows:?}");
}

#[test]
fn paragraph_wraps_into_one_row_band_per_line() {
    let dir = synth::FontDir::new("para-wrap");
    let f = new_font(&dir, 10, 3);
    let lh = f.get_line_height().wrap::<usize>();
    let rows = paragraph_rows(&f, &Rect::new(0, 0, 21, 48), TEXT, 0);
    // Three lines ("AB ", "AB ", "iA"): the ink spans just over two line heights.
    let (first, last) = (rows[0].0, rows[rows.len() - 1].0);
    assert!(last - first >= 2 * lh && last - first < 3 * lh, "{rows:?}");
    assert!(rows.iter().all(|&(_, l, r)| l >= 1 && r < 21), "text stays inside the rectangle width: {rows:?}");
}

#[test]
fn paragraph_alignment_moves_the_line_horizontally() {
    let dir = synth::FontDir::new("para-align");
    let f = new_font(&dir, 10, 3);
    let rect = Rect::new(0, 0, 60, 20);
    let left = paragraph_rows(&f, &rect, b"A", 0)[0].1;
    let centre = paragraph_rows(&f, &rect, b"A", 1)[0].1;
    let right = paragraph_rows(&f, &rect, b"A", 2)[0].1;
    // The 7 px advance starts at 0, 60 / 2 - 7 / 2 and 60 - 7; the ink begins 1 px later.
    assert_eq!((left, centre, right), (1, 28, 54));
}

#[test]
fn text_below_the_rectangle_bottom_is_not_drawn() {
    let dir = synth::FontDir::new("para-clip");
    let f = new_font(&dir, 10, 3);
    let rows = paragraph_rows(&f, &Rect::new(0, 0, 21, 8), TEXT, 0);
    assert!(rows.iter().all(|&(y, _, _)| y < 16), "only the lines that start above the bottom: {rows:?}");
}
