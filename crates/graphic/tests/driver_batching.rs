//! Plumbing that exists only in Avenue: the graphics driver below the game's driver interface is
//! written in modern Rust (see docs/ARCHITECTURE.md "Where 1:1 applies").
//! The wgpu renderer merges consecutive draws that the GPU would run with the same pipeline,
//! textures and scissor into one `draw_indexed` call. Each draw's state block, model matrix
//! included, is named per vertex, so it may differ.
//! When a batch fits, its index list is uploaded as `u16`. The renderer also keeps its buffers,
//! including the compositor's UI staging buffers, between frames.
//! Merging must not change a pixel. Every test here draws the same frame with merging on and off
//! and compares the back buffers byte for byte.

use framework::cast::*;
use graphic::simgl::driver::{GDriverInterface, gd};
use graphic::wgpu_driver::WgpuDriver;
use graphic::wgpu_driver::compositor::{Compositor, SharedGpu, UiFrame};
use graphic::wgpu_driver::render::DrawStats;

const W: u32 = 64;
const H: u32 = 48;

fn driver(merge: bool) -> std::rc::Rc<WgpuDriver> {
    let d = WgpuDriver::new_headless_ready(W, H).expect("a wgpu adapter");
    d.with_state(|g| g.dev.sink.set_draw_merging(merge));
    d
}

fn stats(d: &WgpuDriver) -> DrawStats {
    d.with_state(|g| g.dev.sink.take_draw_stats())
}

/// Vertex format 10 (xyz, colour bytes R G B A, uv) of an axis-aligned quad.
fn quad(x0: f32, y0: f32, x1: f32, y1: f32, rgba: [u8; 4]) -> Vec<u8> {
    let mut b = Vec::new();
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] {
        for f in [x, y, 0.25] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&rgba);
        for f in [0.0f32, 0.0] {
            b.extend_from_slice(&f.to_le_bytes());
        }
    }
    b
}

/// The render state set up on resume, with blending enabled.
fn ui_state(d: &WgpuDriver) {
    d.disable(4);
    d.disable(0);
    d.disable(5);
    d.enable(1);
    d.blend_func(gd::blend::SRC_ALPHA, gd::blend::INV_SRC_ALPHA);
    d.matrix_mode(0);
    d.load_identity();
}

/// One quad per `draw_arrays` call (the primitive manager hands each to the device as a draw of
/// its own; nothing is submitted until the frame is read).
fn draw_quad(d: &WgpuDriver, x: f32, y: f32, s: f32, rgba: [u8; 4]) {
    let b = quad(x, y, x + s, y + s, rgba);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed,
    // alive until the draw calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, 4);
}

/// Overlapping translucent quads: their order shows in the blended pixels.
fn overlapping_quads(d: &WgpuDriver, n: u32) {
    for i in 0..n {
        let c = [(i * 37 % 256).trunc::<u8>(), (255 - i * 11 % 256).trunc::<u8>(), (i * 73 % 256).trunc::<u8>(), 160];
        draw_quad(d, (i * 3 % 40).to_f32_lossy(), (i * 2 % 30).to_f32_lossy(), 20.0, c);
    }
}

fn frame(merge: bool, scene: impl Fn(&WgpuDriver)) -> (Vec<u8>, DrawStats) {
    let d = driver(merge);
    d.clear_color(0.1, 0.2, 0.3, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    stats(&d);
    scene(&d);
    let img = d.read_pixels();
    (img, stats(&d))
}

/// Twenty translucent quads in one state reach the device as several draws (cGDriver's
/// primitive manager hands its ring buffer over in pieces): one GPU draw for all of them, same
/// pixels (the later quads blend over the earlier ones in the same order).
#[test]
fn consecutive_compatible_draws_merge_into_one_gpu_draw() {
    let (on, s_on) = frame(true, |d| overlapping_quads(d, 20));
    let (off, s_off) = frame(false, |d| overlapping_quads(d, 20));
    assert_eq!(on, off, "merging changed pixels");
    assert_eq!(s_off.recorded_draws, s_on.recorded_draws);
    assert!(s_on.recorded_draws > 1, "{s_on:?}");
    assert_eq!(s_off.gpu_draws, s_off.recorded_draws, "{s_off:?}");
    assert_eq!(s_on.gpu_draws, 1, "{s_on:?}");
    assert_eq!(s_on.merged_draws, s_on.recorded_draws - 1);
}

/// A state change between draws (blending off, then on again) starts a new GPU draw: three runs
/// of quads, three GPU draws, same pixels as one draw per quad.
#[test]
fn a_state_change_splits_the_merged_draw() {
    let scene = |d: &WgpuDriver| {
        overlapping_quads(d, 5);
        d.disable(1);
        overlapping_quads(d, 5);
        d.enable(1);
        overlapping_quads(d, 5);
    };
    let (on, s_on) = frame(true, scene);
    let (off, s_off) = frame(false, scene);
    assert_eq!(on, off, "merging changed pixels");
    assert_eq!(s_on.gpu_draws, 3, "{s_on:?}");
    assert_eq!(s_off.gpu_draws, s_off.recorded_draws);
}

/// A clear between draws is ordered between them: it is never folded across.
#[test]
fn a_clear_between_draws_keeps_them_apart() {
    let scene = |d: &WgpuDriver| {
        overlapping_quads(d, 4);
        d.clear_color(0.5, 0.0, 0.0, 1.0);
        d.clear(0x4000);
        overlapping_quads(d, 4);
    };
    let (on, s_on) = frame(true, scene);
    let (off, _) = frame(false, scene);
    assert_eq!(on, off, "merging changed pixels");
    assert_eq!(s_on.gpu_draws, 2, "{s_on:?}");
}

/// A batch of a few quads uploads its indices as u16.
#[test]
fn small_batches_upload_u16_indices() {
    let (_, s) = frame(true, |d| overlapping_quads(d, 3));
    assert!(s.submits >= 1 && s.u16_submits == s.submits, "{s:?}");
}

/// The same frame drawn again and again allocates no vertex, index or uniform buffer after the
/// first ones.
#[test]
fn steady_frames_allocate_no_buffers() {
    let d = driver(true);
    ui_state(&d);
    let draw = || {
        d.clear_color(0.1, 0.2, 0.3, 1.0);
        d.clear(0x4000);
        overlapping_quads(&d, 30);
        let _ = d.read_pixels();
    };
    draw();
    draw();
    stats(&d);
    for _ in 0..5 {
        draw();
    }
    let s = stats(&d);
    assert!(s.submits >= 5, "{s:?}");
    assert_eq!(s.buffer_allocs, 0, "{s:?}");
}

/// The compositor's UI staging buffers are recycled: once the first ones are back from the GPU,
/// further commits make none, and the uploaded texels are the frame's. In live play a commit's
/// upload waits for a later submission (up to the compositor's `MAX_DEFERRED`, 4, plus one), so the
/// pool fills over a whole deferral cycle before it is steady: the warm-up runs two such cycles.
#[test]
fn compositor_staging_is_reused_on_steady_frames() {
    let g = SharedGpu::headless().expect("a wgpu adapter");
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let (w, h) = (40u32, 28u32);
    let mut ui = vec![0u8; (w * h * 4) as usize];
    let commit = |ui: &[u8], dirty: &[[u32; 4]]| {
        comp.commit(Some(&UiFrame { width: w, height: h, stride: w * 4, bytes: ui, dirty }), false);
        let _ = g.device.poll(wgpu::PollType::wait_indefinitely());
    };
    commit(&ui, &[]);
    for _ in 0..11 {
        commit(&ui, &[[0, 0, w, h]]);
    }
    let warm = comp.take_stats();
    assert!(warm.submits >= 2, "{warm:?}");
    assert!(warm.staging_allocs >= 1, "{warm:?}");
    for i in 0..10u8 {
        for p in ui.as_chunks_mut::<4>().0 {
            *p = [i, 2 * i, 3 * i, 255];
        }
        commit(&ui, &[[1, 2, 10, 5], [20, 10, 8, 8]]);
    }
    let s = comp.take_stats();
    assert_eq!(s.commits, 10);
    assert_eq!(s.staging_allocs, 0, "{s:?}");
    let got = comp.read_composite(w, h);
    // Inside the last dirty rect: the last frame's texels (B G R stored, read back as R G B).
    let o = ((12 * w + 22) * 4) as usize;
    assert_eq!(&got[o..o + 3], &[27, 18, 9]);
}

/// Objects in the zoomed-out city benchmark (buildings, trees, props of one view).
const CITY_OBJECTS: u32 = 5000;

/// A zoomed-out pan frame: `CITY_OBJECTS` textured, alpha-tested, depth-tested quads, each under
/// its own model matrix and vertex colour (every building, tree and prop of the city view has a
/// transform of its own), sharing one pipeline, texture and sampler. Returns the back buffer, the
/// renderer's counters and the game-side recording time (device calls into the renderer).
fn city_frame(d: &WgpuDriver, tex: u32) -> (Vec<u8>, DrawStats, std::time::Duration) {
    d.clear_color(0.1, 0.2, 0.3, 1.0);
    d.clear(0x4000 | 0x100);
    d.enable(4);
    d.enable(0);
    d.alpha_func(gd::test::GREATER, 0.5);
    d.disable(1);
    d.set_texture(tex, 0);
    d.enable(5);
    d.matrix_mode(0);
    stats(d);
    let mut recolored = quad(0.0, 0.0, 6.0, 6.0, [255, 255, 255, 255]);
    let t0 = std::time::Instant::now();
    for i in 0..CITY_OBJECTS {
        let mut m = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        m[12] = (i * 7 % (CITY_W - 6)).to_f32_lossy() + (i % 3).to_f32_lossy() * 0.25;
        m[13] = (i * 13 % (CITY_H - 6)).to_f32_lossy();
        m[14] = (i % 97).to_f32_lossy() / 200.0;
        d.load_matrix(&m);
        let rgba =
            [(i * 37 % 256).trunc::<u8>(), (255 - i * 11 % 256).trunc::<u8>(), (i * 73 % 256).trunc::<u8>(), 255];
        for v in 0..4 {
            recolored[v * 24 + 12..v * 24 + 16].copy_from_slice(&rgba);
        }
        // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed,
        // alive until the draw call that reads it returns.
        unsafe { d.interleaved_arrays(10, 24, recolored.as_ptr()) };
        d.draw_arrays(gd::prim::QUADS, 0, 4);
    }
    let recording = t0.elapsed();
    let img = d.read_pixels();
    (img, stats(d), recording)
}

const CITY_W: u32 = 320;
const CITY_H: u32 = 240;

/// Benchmark that exists only in Avenue, with no counterpart in the original game (the Mac's GL
/// draws immediately): the zoomed-out pan frame is drawn with merging off and on, and the pixels
/// must match both ways.
/// The CPU recording and submit time, GPU draws and bind-group changes per frame are printed
/// (`--nocapture`).
#[test]
fn city_pan_frame_benchmark() {
    let run = |merge: bool| {
        let d = WgpuDriver::new_headless_ready(CITY_W, CITY_H).expect("a wgpu adapter");
        d.with_state(|g| g.dev.sink.set_draw_merging(merge));
        let texels: Vec<u8> =
            [0xff10_2030u32, 0x80ff_0000, 0xff00_ff00, 0x0000_00ff].iter().flat_map(|v| v.to_le_bytes()).collect();
        let tex = d.create_texture(4, 2, 2, 1, 0);
        assert!(d.load_texture_level(tex, 0, 0, 0, 2, 2, 3, 1, 0, &texels));
        // Two warm-up frames (pipelines, buffers, texture upload), then the measured ones.
        let _ = city_frame(&d, tex);
        let _ = city_frame(&d, tex);
        let frames = 5u32;
        let (mut rec, mut sub) = (std::time::Duration::ZERO, 0u64);
        let mut last = (Vec::new(), DrawStats::default());
        for _ in 0..frames {
            let (img, s, r) = city_frame(&d, tex);
            rec += r;
            sub += s.submit_ns;
            last = (img, s);
        }
        let (img, s) = last;
        eprintln!(
            "city pan frame, merge {merge}: {} recorded draws, {} GPU draws, {} uniform binds, {} texture \
             binds, {} submits; CPU per frame: recording {:.3} ms + submit {:.3} ms",
            s.recorded_draws,
            s.gpu_draws,
            s.uniform_binds,
            s.tex_binds,
            s.submits,
            rec.as_secs_f64() * 1000.0 / f64::from(frames),
            sub.to_f64_lossy() / 1e6 / f64::from(frames),
        );
        (img, s)
    };
    let (off, s_off) = run(false);
    let (on, s_on) = run(true);
    assert_eq!(on, off, "merging changed pixels");
    assert_eq!(s_on.recorded_draws, u64::from(CITY_OBJECTS), "{s_on:?}");
    assert_eq!(s_off.gpu_draws, s_off.recorded_draws, "{s_off:?}");
    // Different model matrices and colours still share one GPU draw and one state-block bind group
    // per submitted batch.
    assert_eq!(s_on.gpu_draws, s_on.submits, "{s_on:?}");
    assert_eq!(s_on.uniform_binds, s_on.submits, "{s_on:?}");
    assert!(on.chunks(4).any(|p| p != [26, 51, 77, 255]), "the objects drew nothing");
}
