//! HD UI: draw-system private buffers at a scale (an extension beyond scale 1; see `graphic::draw::context`). There is no reference output for this: only scale 1 is defined, so the checks compare against scale 1, which the other draw tests pin down:
//! - a logical fill covers exactly its physical blocks; through the buffer interface the buffer is logical (size, `GetPixel`, `SetPixel`);
//! - areas (filled ellipses, polygons) and antialiased (tessellated) strokes at scale 2 are the scale-1 drawing of the doubled geometry on a doubled buffer, pixel for pixel; strokes the software engine rasterizes are the scale-1 stroke's pixels as 2×2 blocks;
//! - blts from scale-1 bitmaps are upscaled (plain, keyed and tiled, with the tile grid's phase), blts between buffers of the same scale copy physical pixels; `SetBlt` + `SetBltTiling` straight on the context between scales tile as at scale 1;
//! - text at scale 2 is the font at twice the size drawn glyph by glyph at the doubled pen positions of the logical layout (needs the game's fonts; skipped without them).

use std::path::PathBuf;
use std::rc::Rc;

use framework::cast::*;
use framework::math::Rect;
use graphic::draw::system::register_draw_system;
use graphic::draw::{DrawContext, DrawContextAsBuffer, DrawContextInterface, DrawFontRenderer, DrawSystemImpl, op};
use graphic::font::{DEFAULT_COLOR, FontInterface, FontRenderer, FontSurface, FontSysImpl};
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct};

const W: u32 = 40;
const H: u32 = 28;
const BG: u32 = 0xff20_3040;

fn draw_system() -> Rc<DrawSystemImpl> {
    let ds = DrawSystemImpl::new();
    ds.init();
    register_draw_system(&ds);
    ds
}

fn context(b: &DrawContextAsBuffer) -> Rc<dyn DrawContextInterface> {
    b.get_context().expect("its draw context")
}

/// The physical buffer behind a scaled private buffer.
fn physical(b: &DrawContextAsBuffer) -> Rc<dyn BufferInterface> {
    b.buffer().expect("the wrapped buffer")
}

/// Every pixel of a plain buffer (raw native values).
fn pixels(b: &dyn BufferInterface) -> Vec<u32> {
    (0..b.height()).flat_map(|y| (0..b.width()).map(move |x| (x, y))).map(|(x, y)| b.get_pixel(x, y)).collect()
}

/// Every logical pixel as an `s` × `s` block.
fn upscale(v: &[u32], w: u32, h: u32, s: u32) -> Vec<u32> {
    let (pw, ph) = (w * s, h * s);
    (0..ph).flat_map(|y| (0..pw).map(move |x| (x, y))).map(|(x, y)| v[((y / s) * w + x / s) as usize]).collect()
}

fn assert_same(what: &str, got: &[u32], want: &[u32], w: u32) {
    assert_eq!(got.len(), want.len(), "{what}: sizes");
    let diff: Vec<(u32, u32)> =
        (0..want.len()).filter(|&i| got[i] != want[i]).map(|i| (i.trunc::<u32>() % w, i.trunc::<u32>() / w)).collect();
    assert!(diff.is_empty(), "{what}: {} pixels differ, first {:?}", diff.len(), &diff[..diff.len().min(8)]);
}

fn private(ds: &DrawSystemImpl, w: u32, h: u32, scale: u32) -> Rc<DrawContextAsBuffer> {
    let b =
        ds.create_private_draw_buffer(w.cast_signed(), h.cast_signed(), ct::XRGB8888, scale).expect("private buffer");
    // GetContext attaches the context (as Window's draw does first).
    context(&b);
    b.fill_all(BG, None);
    b
}

/// The same drawing on a W×H buffer at scale 2 and at scale 1: the
/// physical pixels of the first and the pixels of the second.
fn at_scales(draw: impl Fn(&dyn DrawContextInterface)) -> (Vec<u32>, Vec<u32>) {
    let ds = draw_system();
    let hd = private(&ds, W, H, 2);
    draw(context(&hd).as_ref());
    let lo = private(&ds, W, H, 1);
    draw(context(&lo).as_ref());
    (pixels(physical(&hd).as_ref()), pixels(physical(&lo).as_ref()))
}

/// The drawing at scale 2 on W×H and the doubled one at scale 1 on 2W×2H.
fn scaled_and_doubled(
    hd: impl Fn(&dyn DrawContextInterface),
    doubled: impl Fn(&dyn DrawContextInterface),
) -> (Vec<u32>, Vec<u32>) {
    let ds = draw_system();
    let a = private(&ds, W, H, 2);
    hd(context(&a).as_ref());
    let b = private(&ds, 2 * W, 2 * H, 1);
    doubled(context(&b).as_ref());
    (pixels(physical(&a).as_ref()), pixels(physical(&b).as_ref()))
}

/// A scale-1 bitmap with a different colour in every pixel.
fn bitmap(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    let b = PixelBuffer::new();
    assert!(b.init(w, h, BufferColorType::of(ct::XRGB8888)));
    for y in 0..h {
        for x in 0..w {
            b.set_pixel(x, y, 0xff00_0000 | (x * 37 + 11) << 16 | (y * 53 + 7) << 8 | (x * 5 + y * 3));
        }
    }
    b
}

#[test]
fn a_logical_fill_covers_its_physical_blocks() {
    let ds = draw_system();
    let pb = private(&ds, 16, 12, 2);
    assert_eq!((pb.width(), pb.height()), (16, 12));
    assert_eq!(pb.get_buffer_area(), Rect::new(0, 0, 16, 12));
    let p = physical(&pb);
    assert_eq!((p.width(), p.height()), (32, 24));
    let green = pb.convert_rgb_value_to_native(0, 255, 0);
    assert!(pb.fill(green, &Rect::new(3, 2, 9, 7), None));
    for y in 0..24 {
        for x in 0..32 {
            let inside = (6..18).contains(&x) && (4..14).contains(&y);
            assert_eq!(p.get_pixel(x, y) & 0xff_ffff, if inside { 0x00ff00 } else { BG & 0xff_ffff }, "({x},{y})");
        }
    }
    // The context's state is logical.
    let ctx = context(&pb);
    assert_eq!(ctx.get_canvas_area(), Rect::new(0, 0, 16, 12));
    assert_eq!(ctx.get_clip_rect(), Rect::new(0, 0, 16, 12));
    ctx.push_transform();
    ctx.offset(1, 1);
    ctx.clip(&Rect::new(0, 0, 4, 3));
    assert_eq!(ctx.get_clip_rect(), Rect::new(1, 1, 5, 4));
    assert_eq!(ctx.get_origin(), (1, 1));
    ctx.set_color(0xffff_0000);
    ctx.fill(&Rect::new(-1, -1, 10, 10));
    ctx.pop_transform();
    assert_eq!(p.get_pixel(2, 2) & 0xff_ffff, 0xff0000);
    assert_eq!(p.get_pixel(9, 7) & 0xff_ffff, 0xff0000);
    assert_eq!(p.get_pixel(10, 7) & 0xff_ffff, 0x00ff00);
    assert_eq!(p.get_pixel(9, 8) & 0xff_ffff, 0x00ff00);
    // SetPixel is a block, GetPixel reads the block.
    let blue = pb.convert_rgb_value_to_native(0, 0, 255);
    pb.set_pixel(12, 9, blue);
    assert_eq!(pb.get_pixel(12, 9) & 0xff_ffff, 0xff);
    for (x, y) in [(24, 18), (25, 18), (24, 19), (25, 19)] {
        assert_eq!(p.get_pixel(x, y) & 0xff_ffff, 0xff, "({x},{y})");
    }
    assert_ne!(p.get_pixel(26, 18) & 0xff_ffff, 0xff);
    assert_ne!(p.get_pixel(24, 20) & 0xff_ffff, 0xff);

    // Fills, clears, points and clipped, offset fills: scale 1 upscaled.
    let (hd, lo) = at_scales(|c| {
        c.set_color(0xff80_4020);
        c.fill(&Rect::new(-3, 5, 13, 30));
        c.push_transform();
        c.offset(7, 2);
        c.clip(&Rect::new(1, 1, 20, 9));
        c.set_color(0xff10_e0a0);
        c.clear();
        c.set_color(0xffff_ffff);
        c.point(3, 4);
        c.point(0, 0);
        c.pop_transform();
        c.clip_absolute(&Rect::new(30, 0, 40, 28));
        c.set_color(0xff00_00ff);
        c.fill(&Rect::new(0, 20, 40, 25));
    });
    assert_same("fills", &hd, &upscale(&lo, W, H, 2), 2 * W);
}

#[test]
fn areas_and_tessellated_strokes_are_the_doubled_geometry() {
    // Filled ellipses (Ellipse is a filled one too, as in the original).
    let (a, b) = scaled_and_doubled(
        |c| {
            c.set_color(0xffff_8000);
            c.fill_ellipse(3, 2, 20, 15);
            c.ellipse(22, 4, 37, 27);
        },
        |c| {
            c.set_color(0xffff_8000);
            c.fill_ellipse(6, 4, 40, 30);
            c.ellipse(44, 8, 74, 54);
        },
    );
    assert_same("ellipses", &a, &b, 2 * W);
    // A polygon, offset; with antialiasing.
    let poly = [1.5f32, 2.0, 30.25, 5.5, 22.0, 26.75, 4.0, 18.0];
    let doubled: Vec<f32> = poly.iter().map(|v| v * 2.0).collect();
    for aa in [false, true] {
        let (a, b) = scaled_and_doubled(
            |c| {
                c.set_antialiasing(aa);
                c.set_color(0xff40_c0ff);
                c.offset(2, 1);
                c.draw(op::FILL_POLYGON, &poly, 4);
            },
            |c| {
                c.set_antialiasing(aa);
                c.set_color(0xff40_c0ff);
                c.offset(4, 2);
                c.draw(op::FILL_POLYGON, &doubled, 4);
            },
        );
        assert_same(&format!("polygon aa={aa}"), &a, &b, 2 * W);
    }
    // Antialiased lines and an ellipse outline are tessellated: the
    // doubled quads at twice the thickness (Line joins pixel centers,
    // (x + 0.5) * 2 at scale 2).
    let (a, b) = scaled_and_doubled(
        |c| {
            c.set_antialiasing(true);
            c.set_line_thickness(1.5);
            c.set_color(0xffe0_e020);
            c.line(2, 3, 35, 17);
            c.line(30, 2, 4, 25);
            c.draw(op::DRAW_ELLIPSE, &[6.0, 6.0, 33.0, 22.0], 2);
        },
        |c| {
            c.set_antialiasing(true);
            c.set_line_thickness(3.0);
            c.set_color(0xffe0_e020);
            c.draw(op::LINE, &[5.0, 7.0, 71.0, 35.0], 2);
            c.draw(op::LINE, &[61.0, 5.0, 9.0, 51.0], 2);
            c.draw(op::DRAW_ELLIPSE, &[12.0, 12.0, 66.0, 44.0], 2);
        },
    );
    assert_same("antialiased strokes", &a, &b, 2 * W);
    // A gradient: per logical pixel, from a logical origin.
    let m = [[0.1f32, 0.9, 0.3, 1.0], [0.02, -0.01, 0.005, 0.0], [-0.004, 0.03, 0.01, 0.0]];
    let mut m2 = m;
    for c in 0..4 {
        m2[1][c] = m[1][c] / 2.0;
        m2[2][c] = m[2][c] / 2.0;
    }
    let (a, b) = scaled_and_doubled(
        |c| {
            c.set_gradient_transform(Some(&m), 3.0, 4.0);
            c.fill(&Rect::new(1, 1, 39, 27));
        },
        |c| {
            c.set_gradient_transform(Some(&m2), 6.0, 8.0);
            c.fill(&Rect::new(2, 2, 78, 54));
        },
    );
    assert_same("gradient", &a, &b, 2 * W);
}

#[test]
fn software_strokes_are_the_scale_1_pixels_as_blocks() {
    let (hd, lo) = at_scales(|c| {
        c.set_color(0xffff_ffff);
        c.line(1, 1, 38, 1);
        c.line(1, 1, 1, 26);
        c.line(2, 3, 37, 21);
        c.line(35, 2, 3, 26);
        c.push_transform();
        c.offset(4, 3);
        c.clip(&Rect::new(0, 0, 20, 12));
        c.set_color(0xff00_ff80);
        c.line(-5, 10, 30, -2);
        c.set_line_thickness(3.0);
        c.draw(op::CUBIC_BEZIER, &[0.0, 0.0, 30.0, 2.0, -4.0, 20.0, 18.0, 9.0], 4);
        c.pop_transform();
        // An ellipse outline: Bézier curves, strokes too.
        c.draw(op::DRAW_ELLIPSE, &[5.0, 4.0, 36.5, 25.0], 2);
    });
    assert_same("lines and curves", &hd, &upscale(&lo, W, H, 2), 2 * W);
    // `DrawLine` (thin and thick) on the private buffers.
    let ds = draw_system();
    let (a, b) = (private(&ds, W, H, 2), private(&ds, W, H, 1));
    for pb in [&a, &b] {
        let white = pb.convert_rgb_value_to_native(255, 255, 255);
        assert!(pb.draw_line(0, 5, 39, 9, white, 1));
        assert!(pb.draw_line(20, 0, 12, 27, white, 3));
    }
    assert_same("DrawLine", &pixels(physical(&a).as_ref()), &upscale(&pixels(physical(&b).as_ref()), W, H, 2), 2 * W);
}

#[test]
fn blts_from_scale_1_bitmaps_upscale_and_same_scale_blts_copy() {
    let src = bitmap(9, 7);
    let keyed = bitmap(9, 7);
    keyed.set_transparency(keyed.get_pixel(2, 2));
    let (hd, lo) = at_scales(|c| {
        c.blt(&src, &Rect::new(1, 1, 7, 6), &Rect::new(3, 2, 9, 7));
        c.push_transform();
        c.offset(10, 4);
        c.clip(&Rect::new(0, 0, 8, 30));
        c.blt(&keyed, &Rect::new(0, 0, 9, 7), &Rect::new(1, 3, 10, 10));
        c.pop_transform();
        // Tiled, with a phase, clipped.
        c.blt_tiled(&src, &Rect::new(2, 1, 6, 4), &Rect::new(1, 12, 33, 26), 3, 2);
        c.push_transform();
        c.clip(&Rect::new(24, 0, 40, 10));
        c.blt_tiled(&keyed, &Rect::new(0, 1, 5, 6), &Rect::new(20, 1, 40, 11), -1, 0);
        c.pop_transform();
    });
    assert_same("scale-1 sources", &hd, &upscale(&lo, W, H, 2), 2 * W);

    // A source at the target's scale is copied: physical detail too.
    let ds = draw_system();
    let a = private(&ds, 10, 8, 2);
    let pa = physical(&a);
    for y in 0..16 {
        for x in 0..20 {
            pa.set_pixel(x, y, 0xff00_0000 | x << 16 | y << 8 | (x ^ y));
        }
    }
    let b = private(&ds, W, H, 2);
    let cb = context(&b);
    cb.offset(1, 2);
    cb.blt(&a.as_buffer(), &Rect::new(1, 0, 6, 4), &Rect::new(2, 3, 7, 7));
    // Logical (2, 3)-(7, 7) + offset (1, 2) is physical (6, 10)-(16, 18),
    // and reads the source's physical (2, 0)-(12, 8).
    let pb = physical(&b);
    for y in 0..2 * H {
        for x in 0..2 * W {
            let inside = (6..16).contains(&x) && (10..18).contains(&y);
            let want = if inside { pa.get_pixel(x - 4, y - 10) } else { BG };
            assert_eq!(pb.get_pixel(x, y) & 0xff_ffff, want & 0xff_ffff, "({x},{y})");
        }
    }
    // A same-scale tiled blt tiles physical pixels; with block content
    // it is the scale-1 tiling upscaled.
    let blocks = private(&ds, 9, 7, 2).as_buffer();
    let small = private(&ds, 9, 7, 1).as_buffer();
    for y in 0..7 {
        for x in 0..9 {
            let v = src.get_pixel(x, y);
            blocks.set_pixel(x, y, v);
            small.set_pixel(x, y, v);
        }
    }
    let (hd, lo) = (private(&ds, W, H, 2), private(&ds, W, H, 1));
    context(&hd).blt_tiled(&blocks, &Rect::new(2, 1, 6, 4), &Rect::new(1, 2, 37, 25), 3, 2);
    context(&lo).blt_tiled(&small, &Rect::new(2, 1, 6, 4), &Rect::new(1, 2, 37, 25), 3, 2);
    assert_same(
        "same-scale tiles",
        &pixels(physical(&hd).as_ref()),
        &upscale(&pixels(physical(&lo).as_ref()), W, H, 2),
        2 * W,
    );
    // `Blt` of the private buffer, going through its context.
    let (hd, lo) = (private(&ds, W, H, 2), private(&ds, W, H, 1));
    for pb in [&hd, &lo] {
        assert!(pb.blt(src.as_ref(), &Rect::new(0, 0, 9, 7), &Rect::new(5, 6, 14, 13), Some(&Rect::new(0, 0, 12, 28))));
    }
    assert_same("Blt", &pixels(physical(&hd).as_ref()), &upscale(&pixels(physical(&lo).as_ref()), W, H, 2), 2 * W);
}

#[test]
fn a_context_aimed_at_a_scaled_buffer_draws_at_its_scale() {
    let ds = draw_system();
    let pb = private(&ds, 12, 10, 2);
    let c = DrawContext::new();
    c.set_target(Some(pb.clone()));
    assert_eq!(c.scale(), 2);
    assert_eq!(c.get_canvas_area(), Rect::new(0, 0, 12, 10));
    c.set_color(0xffff_0000);
    c.fill(&Rect::new(2, 3, 5, 4));
    let p = physical(&pb);
    assert_eq!(p.get_pixel(4, 6) & 0xff_ffff, 0xff0000);
    assert_eq!(p.get_pixel(9, 7) & 0xff_ffff, 0xff0000);
    assert_eq!(p.get_pixel(10, 7) & 0xff_ffff, BG & 0xff_ffff);
    assert!(!pb.is_pixel_transparent(2, 3));
    // Back on a plain buffer it draws at scale 1 again.
    c.set_target(Some(bitmap(4, 4)));
    assert_eq!(c.scale(), 1);
}

mod common;

fn fonts_dir() -> Option<PathBuf> {
    let p = common::fonts_dir();
    if p.is_none() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "SKIPPED: game fonts not found (set AVENUE_FONTS_DIR or AVENUE_GAMEDATA)");
    }
    p
}

/// Text at scale 2 through DrawFontRenderer (the renderer the game gives
/// every font) is the font at twice the size drawn one character at a time
/// at the doubled pen positions and line top of the 12-point layout, on a
/// doubled scale-1 buffer, with the doubled origin and clip; the logical
/// metrics stay those of the 12-point font. Blended (antialiasing 3, the
/// game's) and monochrome (1).
#[test]
fn text_at_scale_2_is_the_double_size_font_at_doubled_positions() {
    let Some(dir) = fonts_dir() else { return };
    let ds = draw_system();
    let sys = FontSysImpl::new();
    framework::refcount::add_ref(&*sys);
    sys.init();
    sys.set_default_font_antialiasing(3);
    let renderer: Rc<dyn FontRenderer> = DrawFontRenderer::new();
    sys.set_default_font_renderer(Some(renderer));
    sys.add_all_fonts_from_directory(&format!("{}/", dir.to_string_lossy()));
    let font = sys.font_acquire_by_name("Arta", 0, 12, 2, true).expect("Arta 12");
    let big = sys.font_acquire_by_name("Arta", 0, 24, 2, true).expect("Arta 24");
    let text: &[u8] = b"Population: 1.024 Sims, $ -7%";
    let (w, h) = (200u32, 40u32);
    let clip = Rect::new(0, 0, 150, 30);
    let clip2 = Rect::new(0, 0, 300, 60);
    for aa in [3u32, 1] {
        font.set_antialiasing(aa);
        big.set_antialiasing(aa);
        let width = font.get_string_width(text, text.len().trunc::<u32>());
        let hd = private(&ds, w, h, 2);
        let ch = context(&hd);
        ch.offset(3, 2);
        let fg = hd.convert_rgb_value_to_native(250, 240, 10);
        let mut end = (4, 6);
        assert!(font.draw_text_line(
            Some(FontSurface::Buffer(hd.as_ref())),
            4,
            6,
            text,
            text.len().trunc::<u32>(),
            fg,
            DEFAULT_COLOR,
            Some(&clip),
            None
        ));
        // The logical layout: pen positions of the 12-point font.
        let mut pens = Vec::new();
        let mut pos = (4, 6);
        for i in 0..text.len() {
            pens.push(pos);
            font.draw_text_line(None, 0, 0, &text[i..=i], 1, fg, DEFAULT_COLOR, None, Some(&mut pos));
        }
        font.draw_text_line(None, 4, 6, text, text.len().trunc::<u32>(), fg, DEFAULT_COLOR, None, Some(&mut end));
        assert_eq!(end.0, pos.0);
        assert_eq!(font.get_string_width(text, text.len().trunc::<u32>()), width, "metrics unchanged");
        let lo = private(&ds, 2 * w, 2 * h, 1);
        context(&lo).offset(6, 4);
        for (i, &(x, y)) in pens.iter().enumerate() {
            big.draw_text_line(
                Some(FontSurface::Buffer(lo.as_ref())),
                2 * x,
                2 * y,
                &text[i..=i],
                1,
                fg,
                DEFAULT_COLOR,
                Some(&clip2),
                None,
            );
        }
        let (a, b) = (pixels(physical(&hd).as_ref()), pixels(physical(&lo).as_ref()));
        assert!(b.iter().filter(|&&p| p != b[0]).count() > 400, "aa {aa}: no text drawn");
        assert_same(&format!("text aa {aa}"), &a, &b, 2 * w);
    }
    sys.font_release(&font);
    sys.font_release(&big);
}

/// `SetBlt` + `SetBltTiling` + a fill straight on the context (not `BltTiled`)
/// between a source and a target of different scales: the tiling of the
/// scale-1 drawing, every pixel a block, over several fills; after `ClearBltTiling` the same blt source draws untiled
/// again. A scale-2 source of blocks on a scale-1 target tiles as its
/// scale-1 twin.
#[test]
fn direct_tiling_between_scales_is_the_scale_1_tiling() {
    let src = bitmap(9, 7);
    let keyed = bitmap(9, 7);
    keyed.set_transparency(keyed.get_pixel(3, 2));
    let draw = |c: &dyn DrawContextInterface, src: &Rc<dyn BufferInterface>, keyed: &Rc<dyn BufferInterface>| {
        c.set_blt(Some(src), 3.0, 2.0, 1.0, 1.0);
        c.set_blt_tiling(&Rect::new(2, 1, 6, 4));
        c.fill(&Rect::new(1, 1, 33, 15));
        c.fill(&Rect::new(5, 16, 17, 27));
        c.clear_blt_tiling();
        // Untiled again: the source at (3, 2), over the tiles.
        c.fill(&Rect::new(4, 3, 11, 8));
        c.clear_blt();
        c.push_transform();
        c.offset(1, 2);
        c.clip(&Rect::new(20, 0, 38, 26));
        c.set_blt(Some(keyed), -1.0, 0.0, 1.0, 1.0);
        c.set_blt_tiling(&Rect::new(0, 1, 5, 6));
        c.fill(&Rect::new(18, 14, 40, 26));
        c.clear_blt_tiling();
        c.clear_blt();
        c.pop_transform();
    };
    let (hd, lo) = at_scales(|c| draw(c, &src, &keyed));
    assert_same("scale-1 source on scale 2", &hd, &upscale(&lo, W, H, 2), 2 * W);

    // A scale-2 source holding blocks, tiled on a scale-1 target.
    let ds = draw_system();
    let (blocks, blocks_keyed) = (private(&ds, 9, 7, 2), private(&ds, 9, 7, 2));
    for y in 0..7 {
        for x in 0..9 {
            blocks.set_pixel(x, y, src.get_pixel(x, y));
            blocks_keyed.set_pixel(x, y, keyed.get_pixel(x, y));
        }
    }
    physical(&blocks_keyed).set_transparency(keyed.get_pixel(3, 2));
    let (a, b) = (private(&ds, W, H, 1), private(&ds, W, H, 1));
    draw(context(&a).as_ref(), &blocks.as_buffer(), &blocks_keyed.as_buffer());
    draw(context(&b).as_ref(), &src, &keyed);
    assert_same("scale-2 source on scale 1", &pixels(physical(&a).as_ref()), &pixels(physical(&b).as_ref()), W);
}
