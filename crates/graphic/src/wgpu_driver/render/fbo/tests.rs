//! Expected pixels follow from the `GL_EXT_framebuffer_blit` rules (a
//! nearest-texel copy of colour and depth, origin bottom left per
//! framebuffer, clipped by the scissor box), with the rectangles the
//! original's `SaveBackingStore` / `RestoreBackingStore` / `DoTranslatedViewUpdate`
//! pass (mask 0x4100, filter 0x2600).
use super::*;
use crate::wgpu_driver::gl_pixels::gl;
use crate::wgpu_driver::mac_device::RenderSink;
use crate::wgpu_driver::render::DrawStats;

const W: i32 = 40;
const H: i32 = 30;
const MASK: u32 = 0x4100;
const NEAREST: u32 = 0x2600;

fn renderer() -> Renderer {
    Renderer::new_headless(W as u32, H as u32).expect("a wgpu adapter")
}

/// A colour and a depth image of the whole buffer, GL rows (bottom first).
struct Img {
    color: Vec<u8>,
    depth: Vec<f32>,
}

fn pattern(seed: u32) -> Img {
    let mut color = Vec::new();
    let mut depth = Vec::new();
    for y in 0..H as u32 {
        for x in 0..W as u32 {
            color.extend_from_slice(&[
                (x * 7 + seed).trunc::<u8>(),
                (y * 11 + seed * 3).trunc::<u8>(),
                ((x ^ y) * 3 + seed).trunc::<u8>(),
                255,
            ]);
            depth.push(((x + y * W as u32 + seed) % 997).to_f32_lossy() / 997.0);
        }
    }
    Img { color, depth }
}

fn put(r: &mut Renderer, img: &Img) {
    let st = GlState::new(W, H);
    r.draw_pixels(&st, (0, 0), W, H, gl::RGBA, gl::UNSIGNED_BYTE, &img.color, W as usize * 4);
    r.draw_pixels(&st, (0, 0), W, H, gl::DEPTH_COMPONENT, gl::FLOAT, bytemuck::cast_slice(&img.depth), W as usize * 4);
}

fn get(r: &mut Renderer) -> Img {
    let mut color = vec![0u8; (W * H * 4) as usize];
    let mut d = vec![0u8; (W * H * 4) as usize];
    RenderSink::read_pixels(r, 0, 0, W, H, gl::RGBA, gl::UNSIGNED_BYTE, &mut color, W as usize * 4);
    RenderSink::read_pixels(r, 0, 0, W, H, gl::DEPTH_COMPONENT, gl::FLOAT, &mut d, W as usize * 4);
    Img { color, depth: bytemuck::cast_slice(&d).to_vec() }
}

fn at(img: &Img, x: i32, y: i32) -> ([u8; 4], f32) {
    let i = (y * W + x).wrap::<usize>();
    (img.color[i * 4..i * 4 + 4].try_into().unwrap(), img.depth[i])
}

/// glReadPixels of a depth rectangle smaller than the buffer gives that rectangle's depths
/// (GL reads any rectangle; wgpu copies a depth aspect only whole, so a partial copy must
/// not reach it). The advisor heads read their window's depth this way.
#[test]
fn depth_read_of_a_sub_rectangle() {
    let mut r = renderer();
    let img = pattern(5);
    put(&mut r, &img);
    let (x, y, w, h) = (3, 2, 5, 4);
    let mut d = vec![0u8; (w * h * 4).wrap::<usize>()];
    RenderSink::read_pixels(&mut r, x, y, w, h, gl::DEPTH_COMPONENT, gl::FLOAT, &mut d, w.wrap::<usize>() * 4);
    let got: &[f32] = bytemuck::cast_slice(&d);
    for yy in 0..h {
        for xx in 0..w {
            assert_eq!(got[(yy * w + xx).wrap::<usize>()], at(&img, x + xx, y + yy).1, "({xx}, {yy})");
        }
    }
}

/// `SaveBackingStore` of the whole viewport, the back buffer overwritten,
/// `RestoreBackingStore`: colour and depth come back exactly.
#[test]
fn save_restore_round_trip() {
    let mut r = renderer();
    let st = GlState::new(W, H);
    let (fbo, complete) = r.create_framebuffer(W, H).unwrap();
    assert!(fbo != 0 && complete);
    let a = pattern(0);
    put(&mut r, &a);
    // SaveBackingStore(0, 0, w, h) without shake: src = dst = (0, 0, w, h).
    r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    put(&mut r, &pattern(5));
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    let got = get(&mut r);
    assert!(got.color == a.color, "colour after the round trip");
    assert!(got.depth == a.depth, "depth after the round trip");
}

/// A dirty rectangle: the store saved whole, the rectangle redrawn and
/// saved alone (`SaveBackingStore` with partial copies), then a restore
/// gives the new rectangle over the old scene.
#[test]
fn dirty_rect_redraw() {
    let mut r = renderer();
    let st = GlState::new(W, H);
    let (fbo, _) = r.create_framebuffer(W, H).unwrap();
    let (a, b) = (pattern(0), pattern(9));
    put(&mut r, &a);
    r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    put(&mut r, &b);
    // The view rectangle (x 6..18, top 4..14 in view rows from the top),
    // as SaveBackingStore(6, 4, 12, 10) flips it: (6, h - 14, 18, h - 4).
    let rect = [6, H - 14, 18, H - 4];
    r.blit_framebuffer(&st, 0, fbo, rect, rect, MASK, NEAREST);
    put(&mut r, &pattern(17));
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    let got = get(&mut r);
    for y in 0..H {
        for x in 0..W {
            let inside = x >= rect[0] && x < rect[2] && y >= rect[1] && y < rect[3];
            let want = if inside { at(&b, x, y) } else { at(&a, x, y) };
            assert_eq!(at(&got, x, y), want, "pixel {x},{y} (inside {inside})");
        }
    }
}

/// `DoTranslatedViewUpdate`'s blits: the store shifted left by 5 (a2 = 5:
/// src (5, 0, w, h), dst (0, 0, w - 5, h)) and down the view by 3 (a3 =
/// 3: src (0, 0, w, h - 3), dst (0, 3, w, h)); the uncovered strip
/// keeps what the back buffer had.
#[test]
fn translated_update() {
    let mut r = renderer();
    let st = GlState::new(W, H);
    let (fbo, _) = r.create_framebuffer(W, H).unwrap();
    let (a, b) = (pattern(0), pattern(4));
    put(&mut r, &a);
    r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    put(&mut r, &b);
    r.blit_framebuffer(&st, fbo, 0, [5, 0, W, H], [0, 0, W - 5, H], MASK, NEAREST);
    let got = get(&mut r);
    for y in 0..H {
        for x in 0..W {
            let want = if x < W - 5 { at(&a, x + 5, y) } else { at(&b, x, y) };
            assert_eq!(at(&got, x, y), want, "horizontal: pixel {x},{y}");
        }
    }
    put(&mut r, &b);
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H - 3], [0, 3, W, H], MASK, NEAREST);
    let got = get(&mut r);
    for y in 0..H {
        for x in 0..W {
            let want = if y >= 3 { at(&a, x, y - 3) } else { at(&b, x, y) };
            assert_eq!(at(&got, x, y), want, "vertical: pixel {x},{y}");
        }
    }
}

/// GL clips blits by the scissor box; an incomplete framebuffer keeps
/// its name, and blits with it do nothing.
#[test]
fn scissor_and_incomplete() {
    let mut r = renderer();
    let mut st = GlState::new(W, H);
    let (fbo, _) = r.create_framebuffer(W, H).unwrap();
    let (a, b) = (pattern(0), pattern(2));
    put(&mut r, &a);
    r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    put(&mut r, &b);
    st.scissor_test = true;
    st.scissor = [10, 5, 8, 6];
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    let got = get(&mut r);
    for y in 0..H {
        for x in 0..W {
            let inside = (10..18).contains(&x) && (5..11).contains(&y);
            let want = if inside { at(&a, x, y) } else { at(&b, x, y) };
            assert_eq!(at(&got, x, y), want, "pixel {x},{y}");
        }
    }
    let (bad, complete) = r.create_framebuffer(0, H).unwrap();
    assert!(bad != 0 && bad != fbo && !complete);
    st.scissor_test = false;
    r.blit_framebuffer(&st, bad, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    r.delete_framebuffer(fbo);
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    let got = get(&mut r);
    for y in 0..H {
        for x in 0..W {
            let inside = (10..18).contains(&x) && (5..11).contains(&y);
            let want = if inside { at(&a, x, y) } else { at(&b, x, y) };
            assert_eq!(at(&got, x, y), want, "after no-op blits: pixel {x},{y}");
        }
    }
}

/// The backing store's blits of a run with the copies (`blit_as_copy`) or with every blit drawn
/// by the pass: a whole save and restore (colour and depth), a colour-only blit of a shifted
/// rectangle of the same size, and `DoTranslatedViewUpdate`'s shifted restore (always the pass).
fn backing_store_run(force_pass: bool) -> (Vec<Img>, DrawStats) {
    let mut r = renderer();
    r.fbos.force_pass = force_pass;
    let st = GlState::new(W, H);
    let (fbo, _) = r.create_framebuffer(W, H).unwrap();
    let mut shots = Vec::new();
    put(&mut r, &pattern(0));
    let _ = r.take_draw_stats();
    r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    put(&mut r, &pattern(6));
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    shots.push(get(&mut r));
    put(&mut r, &pattern(13));
    r.blit_framebuffer(&st, fbo, 0, [2, 3, 20, 15], [10, 5, 28, 17], COLOR_BUFFER_BIT, NEAREST);
    shots.push(get(&mut r));
    put(&mut r, &pattern(21));
    r.blit_framebuffer(&st, fbo, 0, [5, 0, W, H], [0, 0, W - 5, H], MASK, NEAREST);
    shots.push(get(&mut r));
    (shots, r.take_draw_stats())
}

/// Port (speed): a blit that moves texels one to one is a texture copy instead of the
/// nearest-texel pass, with the same bytes. `GL_EXT_framebuffer_blit` with equal, unflipped,
/// unclipped rectangles and `GL_NEAREST` copies each pixel to its place; the pass and the copy both
/// do that, colour and depth.
#[test]
fn copies_give_the_pass_pixels() {
    let (copied, with_copies) = backing_store_run(false);
    let (drawn, pass_only) = backing_store_run(true);
    for (i, (c, d)) in copied.iter().zip(&drawn).enumerate() {
        assert!(c.color == d.color, "blit {i}: colour");
        assert!(c.depth == d.depth, "blit {i}: depth");
    }
    // Whole save, whole restore and the colour-only rectangle are copies; the shifted restore of
    // colour and depth cannot be one (a depth copy is whole).
    assert_eq!((with_copies.fbo_copies, with_copies.fbo_draws), (3, 1));
    assert_eq!((pass_only.fbo_copies, pass_only.fbo_draws), (0, 4));
}

/// Port (speed): a blit shares the command buffer of the draws batched before it, so a frame's
/// batch plus its backing-store blit is one `queue.submit`, with the draws first: GL blits what
/// was drawn before the call.
#[test]
fn a_blit_is_submitted_with_the_batch_before_it() {
    let mut r = renderer();
    let st = GlState::new(W, H);
    let (fbo, _) = r.create_framebuffer(W, H).unwrap();
    put(&mut r, &pattern(0));
    let _ = r.take_draw_stats();
    let red = [1.0, 0.0, 0.0, 1.0];
    RenderSink::clear(&mut r, &st, Some(red), Some(0.25));
    r.blit_framebuffer(&st, 0, fbo, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    let s = r.take_draw_stats();
    assert_eq!((s.submits, s.queue_submits, s.fbo_copies), (1, 1, 1));
    // The same for a blit the pass draws.
    RenderSink::clear(&mut r, &st, Some([0.0, 0.0, 1.0, 1.0]), Some(0.5));
    r.blit_framebuffer(&st, fbo, 0, [5, 0, W, H], [0, 0, W - 5, H], MASK, NEAREST);
    let s = r.take_draw_stats();
    assert_eq!((s.submits, s.queue_submits, s.fbo_draws), (1, 1, 1));
    // The store holds the red clear (drawn before the save), not the pattern under it.
    put(&mut r, &pattern(3));
    r.blit_framebuffer(&st, fbo, 0, [0, 0, W, H], [0, 0, W, H], MASK, NEAREST);
    let got = get(&mut r);
    for y in 0..H {
        for x in 0..W {
            assert_eq!(at(&got, x, y), ([255, 0, 0, 255], 0.25), "pixel {x},{y}");
        }
    }
}
