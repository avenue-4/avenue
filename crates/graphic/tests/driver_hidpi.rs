//! `HiDPI` (`WgpuDriver::set_render_scale`, always on in the front end at the window's scale
//! factor, `avenue::platform::frame)`: the 3D is rasterized at twice the back buffer's resolution while the game
//! keeps its back buffer. What the game sees (the back buffer's size, its viewport, scissor
//! and framebuffer-blit coordinates, glReadPixels) must stay the scale-1 driver's: the
//! design keeps the game's notion of the screen and scales the plumbing only.

use graphic::simgl::driver::{GDriverInterface, gd};
use graphic::wgpu_driver::WgpuDriver;

const W: u32 = 64;
const H: u32 = 48;

fn driver(scale: u32) -> std::rc::Rc<WgpuDriver> {
    let d = WgpuDriver::new_headless_ready(W, H).expect("a wgpu adapter");
    d.set_render_scale(scale);
    d
}

/// Vertex format 10: xyz, colour (bytes R, G, B, A), uv.
fn quad(x0: f32, y0: f32, x1: f32, y1: f32, rgba: [u8; 4]) -> Vec<u8> {
    let mut b = Vec::new();
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        for f in [x, y, 0.25] {
            b.extend_from_slice(&f32::to_le_bytes(f));
        }
        b.extend_from_slice(&rgba);
        for f in [0.0f32, 0.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
    }
    b
}

/// The untextured render state set up when drawing resumes.
fn ui_state(d: &WgpuDriver) {
    d.disable(4);
    d.disable(0);
    d.disable(5);
    d.disable(1);
    d.blend_func(gd::blend::SRC_ALPHA, gd::blend::INV_SRC_ALPHA);
    d.matrix_mode(0);
    d.load_identity();
}

/// A viewport-boxed clear, a quad through the default ortho projection and a backing-store
/// round trip shifted by 4 pixels (`SaveBackingStore` / `DoTranslatedViewUpdate`'s blits).
fn scene(d: &WgpuDriver) {
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(d);
    d.set_viewport(16, 8, 32, 24);
    d.clear_color(0.0, 1.0, 0.0, 1.0);
    d.clear(0x4000);
    d.set_viewport_full();
    let b = quad(4.0, 4.0, 20.0, 12.0, [200, 100, 50, 255]);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, 4);
    d.flush();
    let (fbo, complete) = d.gl_create_framebuffer(W.cast_signed(), H.cast_signed()).expect("framebuffer objects");
    assert!(complete);
    d.gl_blit_framebuffer(
        0,
        fbo,
        [0, 0, W.cast_signed(), H.cast_signed()],
        [0, 0, W.cast_signed(), H.cast_signed()],
        0x4100,
        0x2600,
    );
    d.clear_color(0.0, 0.0, 1.0, 1.0);
    d.clear(0x4000);
    d.gl_blit_framebuffer(
        fbo,
        0,
        [0, 0, W.cast_signed() - 4, H.cast_signed()],
        [4, 0, W.cast_signed(), H.cast_signed()],
        0x4100,
        0x2600,
    );
}

#[test]
fn the_game_sees_the_same_back_buffer_at_scale_2() {
    let one = driver(1);
    let two = driver(2);
    assert_eq!(two.render_scale(), 2);
    assert_eq!(two.size(), (W, H));
    scene(&one);
    scene(&two);
    // Every edge of the scene is on a whole back-buffer pixel, so each 2x2 block is uniform
    // and its mean is the scale-1 pixel.
    assert_eq!(one.read_pixels(), two.read_pixels());
    let (tw, th, hi) = two.read_target_pixels();
    assert_eq!((tw, th), (2 * W, 2 * H));
    let lo = one.read_pixels();
    for y in 0..th {
        for x in 0..tw {
            let (i, j) = (((y * tw + x) * 4) as usize, (((y / 2) * W + x / 2) * 4) as usize);
            assert_eq!(hi[i..i + 4], lo[j..j + 4], "target ({x}, {y})");
        }
    }
}

#[test]
fn scale_2_draws_finer_edges() {
    // A quad whose edge is half-way through a back-buffer pixel: at scale 1 the pixel centre
    // rule puts the whole column on one side; at scale 2 the column is split.
    let two = driver(2);
    two.clear_color(0.0, 0.0, 0.0, 1.0);
    two.clear(0x4000);
    ui_state(&two);
    let b = quad(4.5, 4.0, 20.0, 12.0, [255, 255, 255, 255]);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { two.interleaved_arrays(10, 24, b.as_ptr()) };
    two.draw_arrays(gd::prim::QUADS, 0, 4);
    two.flush();
    let (tw, _, hi) = two.read_target_pixels();
    let at = |x: u32, y: u32| hi[((y * tw + x) * 4) as usize];
    // Back-buffer column 4 is target columns 8 (outside: centre 8.5 / 2 = 4.25 < 4.5) and 9 (inside).
    assert_eq!((at(8, 16), at(9, 16)), (0, 255));
}

/// The scene of the snapshot tests: a clear and a quad whose edges are at half a back-buffer
/// pixel, so at scale 2 the blocks along them are half covered (their 2x2 mean is no scale-1
/// pixel).
fn half_pixel_scene(d: &WgpuDriver) {
    d.clear_color(0.1, 0.2, 0.3, 1.0);
    d.clear(0x4000);
    ui_state(d);
    let b = quad(4.5, 4.5, 20.5, 12.5, [200, 100, 50, 255]);
    // SAFETY: `b` holds the four vertices of format 10 and outlives the draw.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, 4);
}

/// `CopyColorBuffer` of the whole back buffer into a new A8R8G8B8 buffer, as its pixels.
fn snapshot(d: &WgpuDriver) -> Vec<u32> {
    use graphic::buffer::{BufferInterface, PixelBuffer};
    let snap = d.query_snapshot_extension().expect("snapshot extension");
    let b: std::rc::Rc<dyn BufferInterface> = PixelBuffer::new();
    let got = snap.copy_color_buffer(0, 0, W.cast_signed(), H.cast_signed(), Some(b)).expect("a buffer");
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).map(|(x, y)| got.get_pixel(x, y)).collect()
}

/// Behaviour: at render scale 2 the game's snapshot bytes (`CopyColorBuffer`, what `TakeSnapshot`
/// reads for a save's region thumbnail, an album photo or `TakeSnapshotToFile`) equal the
/// scale-1 snapshot of the same scene: drawn inside a readback scope (the thumbnail's draws), or
/// drawn again at scale 1 for a read of the last frame (the front end's redraw). The player's
/// frame at scale 2 is the same after, and the scope's targets are kept for the next one.
/// Why: owner decision 2026-11-20, the game's readbacks are the original's (its window is never
/// high-DPI); without the scope the read answers each 2x2 block's mean.
#[test]
fn snapshots_at_scale_2_are_the_scale_1_bytes() {
    let one = driver(1);
    half_pixel_scene(&one);
    let original = snapshot(&one);
    let two = driver(2);
    half_pixel_scene(&two);
    let frame = two.read_target_pixels();
    assert_ne!(snapshot(&two), original, "the 2x2 mean is not the original's (the case being fixed)");
    for _ in 0..2 {
        let got = two.at_readback_scale(|| {
            half_pixel_scene(&two);
            snapshot(&two)
        });
        assert_eq!(got, original, "a scene drawn in the scope reads as at scale 1");
        assert_eq!(two.render_scale(), 2);
        assert_eq!(two.read_target_pixels(), frame, "the player's frame is untouched");
    }
    // A read of the last frame (no scope): the front end's redraw draws it again at scale 1.
    let weak = std::rc::Rc::downgrade(&two);
    two.set_readback_redraw(Some(std::rc::Rc::new(move || {
        if let Some(d) = weak.upgrade() {
            half_pixel_scene(&d);
        }
    })));
    assert_eq!(snapshot(&two), original, "a read of the last frame redrawn at scale 1");
    assert_eq!(two.read_target_pixels(), frame);
    two.set_readback_redraw(None);
}
