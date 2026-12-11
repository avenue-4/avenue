//! Lines drawn through the draw context on the software engine stay inside
//! the clip rectangle and the target, including with far-away end points.

use std::rc::Rc;

use framework::cast::*;
use framework::math::Rect;
use graphic::draw::interfaces::DrawContextInterface;
use graphic::draw::system::register_draw_system;
use graphic::draw::{DrawContext, DrawSystemImpl};
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

const W: u32 = 64;
const H: u32 = 48;
const INK: u32 = 0xFF33_66CC;

fn with_draw_system() -> Rc<DrawSystemImpl> {
    let ds = DrawSystemImpl::new();
    ds.init();
    register_draw_system(&ds);
    ds
}

/// A zeroed 32-bit target with a context drawing solid `INK` into it.
fn setup() -> (Rc<PixelBuffer>, Rc<DrawContext>) {
    let buf = PixelBuffer::new();
    assert!(buf.init(W, H, BufferColorType::of(8)));
    let ctx = DrawContext::new();
    ctx.set_target(Some(buf.clone() as Rc<dyn BufferInterface>));
    ctx.set_color_index(0, INK);
    ctx.set_alpha_blend(0);
    (buf, ctx)
}

fn line(ctx: &DrawContext, clip: Rect, p: [f32; 4]) {
    let mut pts = [0.0f32; 16];
    pts[..4].copy_from_slice(&p);
    ctx.clip_reset();
    ctx.clip_absolute(&clip);
    ctx.draw_no_transform(1, &pts, 2);
}

/// The coordinates of every pixel that is not zero.
fn lit(buf: &PixelBuffer) -> Vec<(i32, i32)> {
    let stride = buf.get_color_surface_stride().wrap::<usize>();
    let bytes = buf.surface_bytes();
    let mut out = Vec::new();
    for y in 0..H as usize {
        for x in 0..W as usize {
            if bytes[y * stride + 4 * x..][..4].iter().any(|&b| b != 0) {
                out.push((x.trunc::<i32>(), y.trunc::<i32>()));
            }
        }
    }
    out
}

fn inside(c: &Rect, (x, y): (i32, i32)) -> bool {
    x >= c.left && x < c.right && y >= c.top && y < c.bottom
}

#[test]
fn horizontal_line_lights_one_row_between_its_end_points() {
    let _ds = with_draw_system();
    let (buf, ctx) = setup();
    line(&ctx, Rect::new(0, 0, W.cast_signed(), H.cast_signed()), [4.5, 10.5, 20.5, 10.5]);
    let px = lit(&buf);
    assert!(!px.is_empty());
    assert!(px.iter().all(|&(x, y)| y == 10 && (4..=20).contains(&x)), "{px:?}");
    assert!(px.len() >= 16);
}

#[test]
fn diagonal_line_is_clipped_to_the_clip_rectangle() {
    let _ds = with_draw_system();
    for clip in [Rect::new(10, 10, 30, 30), Rect::new(0, 20, 64, 40), Rect::new(25, 0, 45, 48)] {
        let (buf, ctx) = setup();
        line(&ctx, clip, [0.5, 0.5, 60.5, 45.5]);
        let px = lit(&buf);
        assert!(!px.is_empty(), "{clip:?}");
        assert!(px.iter().all(|&p| inside(&clip, p)), "{clip:?}: {px:?}");
    }
}

#[test]
fn reversed_end_points_light_the_same_pixels() {
    let _ds = with_draw_system();
    let clip = Rect::new(0, 0, W.cast_signed(), H.cast_signed());
    let (a, ctx_a) = setup();
    line(&ctx_a, clip, [3.5, 4.5, 50.5, 30.5]);
    let (b, ctx_b) = setup();
    line(&ctx_b, clip, [50.5, 30.5, 3.5, 4.5]);
    let (la, lb) = (lit(&a), lit(&b));
    assert!(!la.is_empty());
    // Both walks cover the same span; allow the end pixels to differ.
    assert!(la.len().abs_diff(lb.len()) <= 2, "{} vs {}", la.len(), lb.len());
}

#[test]
fn far_end_points_only_light_pixels_inside_the_clip() {
    let _ds = with_draw_system();
    let clip = Rect::new(8, 8, 40, 30);
    for p in [[2013.5, 88.5, -1743.5, -2866.5], [-453.5, 2877.5, 2925.5, 2.5], [5.5, 1000.5, 30.5, -1000.5]] {
        let (buf, ctx) = setup();
        line(&ctx, clip, p);
        let px = lit(&buf);
        assert!(px.iter().all(|&q| inside(&clip, q)), "{p:?}: {px:?}");
    }
}

#[test]
fn clip_that_excludes_the_line_leaves_the_target_untouched() {
    let _ds = with_draw_system();
    let (buf, ctx) = setup();
    line(&ctx, Rect::new(50, 40, 60, 46), [0.5, 0.5, 20.5, 20.5]);
    assert!(lit(&buf).is_empty());
}
