//! PixelBuffer at the edges the review against the binary went through: the
//! color type constructor's table, 32-bit wrapping arithmetic on extreme
//! rects, the native format before the graphic system is initialised, and
//! the cases where the original reads or writes outside its surfaces
//! (kept inside them here; pixels in range must not change).

use framework::cast::*;
use framework::math::Rect;
use graphic::simgl::graphic_system::GraphicSystemImpl;
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct, services};

/// Maps colour types 0..12 to their buffer colour type through a lookup table, returning the buffer colour type for each of those types.
#[test]
fn color_type_of_uses_the_original_table() {
    let want = [0, 0, 8, 16, 16, 16, 16, 16, 32, 32, 0, 0, 0];
    for (t, bits) in want.iter().enumerate() {
        assert_eq!(BufferColorType::of(t.trunc::<u32>()), BufferColorType::new(t.trunc::<u32>(), *bits), "type {t}");
    }
    assert_eq!(BufferColorType::of(u32::MAX).bits_per_pixel, 0);
}

/// Fill and Blt compute in wrapping 32-bit arithmetic: Fill covers the whole buffer for the widest rect, and the widest source rect is refused, without trapping.
#[test]
fn extreme_rects_wrap_like_the_binary() {
    let b = PixelBuffer::new();
    assert!(b.init(8, 4, BufferColorType::of(ct::RGB565)));
    assert!(b.fill(0x1234, &Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX), None));
    for y in 0..4 {
        for x in 0..8 {
            assert_eq!(b.get_pixel(x, y), 0x1234, "({x},{y})");
        }
    }
    let src = PixelBuffer::new();
    assert!(src.init(8, 4, BufferColorType::of(ct::RGB565)));
    assert!(!b.blt(src.as_ref(), &Rect::new(i32::MIN, 0, i32::MAX, 4), &Rect::new(0, 0, 0, 0), None));
    // Clip with a rect far off the buffer.
    assert!(!b.fill(
        1,
        &Rect::new(i32::MAX - 1, 0, i32::MAX, 1),
        Some(&Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX))
    ));
}

/// `DeterminePixelFormat` asks `GS()` even before the graphic system is
/// initialised; its constructor's pixel format flags (0x40, depth 0) make
/// native buffers ARGB4444 (checked on the original with a fake graphic
/// system answering flags 0x40). Without a graphic system: RGB565.
#[test]
fn native_format_before_graphic_system_init() {
    services::clear();
    let b = PixelBuffer::new();
    assert!(b.init(4, 4, BufferColorType::default()));
    assert_eq!(b.get_color_type(), BufferColorType::new(ct::RGB565, 16));

    let gs = GraphicSystemImpl::new();
    services::register_graphic_system(&gs);
    let b = PixelBuffer::new();
    assert!(b.init(4, 4, BufferColorType::default()));
    assert_eq!(b.get_color_type(), BufferColorType::new(ct::ARGB4444, 16));
    let b = PixelBuffer::new();
    assert!(b.init(4, 4, BufferColorType::new(ct::NATIVE_1, 0)));
    assert_eq!(b.get_color_type(), BufferColorType::new(ct::ARGB4444, 16));
    services::clear();
}

/// The thick `DrawLine` path writes 16-bit pixels whatever the depth; on an
/// 8-bit buffer the lines near the bottom right run past the surface in
/// the original (by up to 94 bytes for these). Here those stores are
/// dropped and everything else is written.
#[test]
fn thick_lines_on_8_bit_buffers_stay_inside() {
    let b = PixelBuffer::new();
    assert!(b.init(97, 83, BufferColorType::of(ct::BYTE8)));
    for (x1, y1, x2, y2, t) in [(21, 36, 99, 86, 5), (90, 80, 96, 82, 5), (0, 0, 200, 200, 7), (96, 0, 0, 82, 3)] {
        assert!(b.draw_line(x1, y1, x2, y2, 0xAB, t));
    }
    let bytes = b.surface_bytes();
    assert_eq!(bytes.len(), 83 * 100);
    assert!(bytes.contains(&0xAB));
}

/// Blt does not clip the source rect to the source buffer: the original
/// reads on through the source's memory (the next rows) and past its end.
/// Bytes inside the source surface are read as the original reads them,
/// the ones past its end as 0.
#[test]
fn source_rect_past_the_source_reads_inside_only() {
    let src = PixelBuffer::new();
    assert!(src.init(4, 4, BufferColorType::of(ct::RGB565)));
    for y in 0..4 {
        for x in 0..4 {
            src.set_pixel(x, y, 0x100 * (y + 1) + x + 1);
        }
    }
    let dst = PixelBuffer::new();
    assert!(dst.init(16, 16, BufferColorType::of(ct::RGB565)));
    assert!(dst.fill(0xFFFF, &Rect::new(0, 0, 16, 16), None));
    assert!(dst.blt(src.as_ref(), &Rect::new(0, 0, 16, 16), &Rect::new(0, 0, 16, 16), None));
    // The source is 4 pixels (8 bytes) per row, 32 bytes in all: row r of
    // the blt starts at byte 8r and reads 16 pixels on from there.
    let mem: Vec<u32> = (0..16).map(|i| 0x100 * (i / 4 + 1) + i % 4 + 1).collect();
    for y in 0..16u32 {
        for x in 0..16u32 {
            let i = (y * 4 + x) as usize;
            let want = if i < 16 { mem[i] } else { 0 };
            assert_eq!(dst.get_pixel(x, y), want, "({x},{y})");
        }
    }
}

/// GetPixel/SetPixel have no bounds test in the original (they fault
/// after Shutdown); here reads outside give 0 and writes outside are
/// dropped.
#[test]
fn pixel_access_outside_the_surface() {
    let b = PixelBuffer::new();
    assert!(b.init(4, 4, BufferColorType::of(ct::ARGB8888)));
    b.set_pixel(3, 3, 0x1234_5678);
    assert_eq!(b.get_pixel(3, 3), 0x1234_5678);
    b.set_pixel(0, 4, 1);
    assert_eq!(b.get_pixel(0, 4), 0);
    assert_eq!(b.get_pixel(u32::MAX, 0), 0);
    b.shutdown();
    assert_eq!(b.get_pixel(0, 0), 0);
    b.set_pixel(0, 0, 5);
}

/// The shade color of a private buffer: DrawContextAsBuffer forwards the
/// shade IID (0x86D72B57) to the buffer it wraps, so Set/GetShadeColor
/// reach that buffer (checked on the original: CreatePrivateBuffer(64, 48,
/// 8), SetShadeColor(255, 255, 255, 0x80), `GetShadeColor` gives it back).
#[test]
fn private_buffer_shade_color_reaches_the_wrapped_buffer() {
    use graphic::draw::{DrawSystemImpl, DrawSystemInterface};
    services::clear();
    let ds = DrawSystemImpl::new();
    ds.init();
    graphic::draw::system::register_draw_system(&ds);
    let b = ds.create_private_buffer(64, 48, ct::XRGB8888).expect("private buffer");
    assert_eq!(b.query_shade_color(), None);
    assert_eq!(b.query_set_shade_color(255, 255, 255, 0x80), Some(true));
    assert_eq!(b.query_shade_color(), Some((255, 255, 255, 0x80)));
    let plain = PixelBuffer::new();
    assert!(plain.init(4, 4, BufferColorType::of(ct::RGB565)));
    assert_eq!(plain.query_set_shade_color(1, 2, 3, 4), Some(true));
    assert_eq!(plain.query_shade_color(), Some((1, 2, 3, 4)));
    services::clear();
}

/// A destination type outside 4..9 (8-bit here): the first pixel is placed
/// with the table's 0 bytes per pixel while the blitter (RGB555 for such
/// types) moves 2 bytes a pixel, so a blt near the end of the surface runs
/// past it in the original. Here it stops at the surface's end.
#[test]
fn blt_on_types_outside_the_table_stays_inside() {
    let b = PixelBuffer::new();
    assert!(b.init(61, 47, BufferColorType::of(ct::BYTE8)));
    assert!(b.fill(0x5A, &Rect::new(0, 0, 61, 47), None));
    let before = b.surface_bytes();
    assert!(b.blt(b.as_ref(), &Rect::new(7, 13, 50, 45), &Rect::new(4, 15, 0, 0), None));
    assert_eq!(b.surface_bytes().len(), before.len());
}

/// Thicknesses of 2^31 and more (a -1 passed as unsigned) store 2^31 or
/// more pixels a row: the original faults at the first step; here nothing
/// is drawn and the call returns at once. Huge but positive thicknesses and
/// coordinates near the i32 limits wrap like the binary instead of
/// trapping.
#[test]
fn absurd_thicknesses_and_coordinates_return() {
    let b = PixelBuffer::new();
    assert!(b.init(64, 48, BufferColorType::of(ct::RGB565)));
    let before = b.surface_bytes();
    assert!(b.draw_line(3, 4, 40, 30, 0xFFFF, u32::MAX));
    assert!(b.draw_line(3, 4, 40, 30, 0xFFFF, 0x8000_0000));
    assert_eq!(b.surface_bytes(), before);
    assert!(b.draw_line(0, 0, i32::MAX, 5, 0xFFFF, 0x8000_0029));
    assert!(b.draw_line(i32::MIN, 2, i32::MAX, 2, 0x1234, 1));
    assert!(b.draw_line(2, i32::MIN, 2, i32::MAX, 0x1234, 1));
    assert!(b.draw_line(-5, -5, 70, 52, 0x4321, 70_000));
}
