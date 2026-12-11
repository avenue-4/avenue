//! This file exists only in Avenue, for the renderer's live-only submission coalescing
//! (`wgpu_driver::render`), and has no counterpart in the original game. In live play the command
//! buffers of consecutive submissions may wait and reach the queue together; the pixels must be
//! those of one `queue.submit` per command buffer, whatever was written to the queue in between
//! (a queue write runs before the next submission's command buffers, so it must not overtake the
//! waiting ones). Deterministic runs and readback scopes submit every command buffer at once.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use graphic::wgpu_driver::gl_state::{DrawCall, GlState, gl};
use graphic::wgpu_driver::mac_device::RenderSink;
use graphic::wgpu_driver::render::Renderer;
use graphic::wgpu_driver::render::retained::Mat4;
use graphic::wgpu_driver::surface::{TextureSurface, gl as tgl};
use graphic::wgpu_driver::tex_convert::DdPixelFormat;
use graphic::wgpu_driver::vertex::CanonicalVertex;

const W: u32 = 32;
const H: u32 = 32;

/// Texture uids and dead-surface reports are process-wide: these tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn translate(x: f32, y: f32) -> Mat4 {
    let mut m = IDENTITY;
    m[3] = [x, y, 0.0, 1.0];
    m
}

fn flat(m: &Mat4) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4])
}

/// A 4x4 surface of one colour, nearest filtered.
fn solid(rgba: [u8; 4]) -> Rc<RefCell<TextureSurface>> {
    // 32-bit ARGB (little-endian words: B, G, R, A in memory).
    let pf =
        DdPixelFormat { flags: 0x41, bits: 32, r: 0xff_0000, g: 0xff00, b: 0xff, a: 0xff00_0000, ..Default::default() };
    let t = Rc::new(RefCell::new(TextureSurface::new(1, 4, 4, 1, pf)));
    {
        let mut s = t.borrow_mut();
        s.gl.mag_filter = tgl::NEAREST;
        s.gl.min_filter = tgl::NEAREST;
        s.gl.max_level = 0;
    }
    repaint(&t, rgba);
    t
}

/// Paints `t` in `rgba` (a new generation of the same level count: the GPU copy is refreshed in place).
fn repaint(t: &Rc<RefCell<TextureSurface>>, [r, g, b, a]: [u8; 4]) {
    let mut t = t.borrow_mut();
    for px in t.memory_mut().as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[b, g, r, a]);
    }
    t.uploaded_levels = 1;
    t.refresh_levels = 1;
    t.generation += 1;
}

/// A quad over clip space x in `x0..x1`, full height, uv 0..1.
fn quad(x0: f32, x1: f32) -> Vec<CanonicalVertex> {
    [(x0, -1.0f32, 0.0f32, 0.0f32), (x1, -1.0, 1.0, 0.0), (x1, 1.0, 1.0, 1.0), (x0, 1.0, 0.0, 1.0)]
        .map(|(x, y, u, v)| CanonicalVertex([x.to_bits(), y.to_bits(), 0, u32::MAX, u.to_bits(), v.to_bits(), 0, 0]))
        .to_vec()
}

/// Draws `tex` over clip space x in `x0..x1` through `view` (no depth test).
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw(r: &mut Renderer, tex: &Rc<RefCell<TextureSurface>>, view: &Mat4, x0: f32, x1: f32) {
    let mut st = GlState::new(W.cast_signed(), H.cast_signed());
    st.modelview = flat(view);
    st.units[0].enabled = true;
    st.units[0].coord_array = true;
    st.units[0].coord_set = 0;
    st.units[0].texture = Some(tex.clone());
    RenderSink::draw(
        r,
        DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(x0, x1), indices: None },
    );
}

fn clear(r: &mut Renderer) {
    let st = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &st, Some([0.0, 0.0, 0.0, 1.0]), Some(1.0));
}

/// The RGBA bytes of pixel (`x`, `y`) of a frame read back.
fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = ((y * W + x) * 4) as usize;
    [frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// Three submissions with a texture refreshed between the first two: the left third drawn red before the
/// refresh, the middle third green after it, the right third blue. Answers the frame and the queue submissions.
fn refreshed_between_submissions(r: &mut Renderer) -> (Vec<u8>, u64, u64) {
    let tex = solid(RED);
    let other = solid(BLUE);
    clear(r);
    r.submit();
    let _ = r.take_draw_stats();
    draw(r, &tex, &IDENTITY, -1.0, -0.34);
    r.submit();
    repaint(&tex, GREEN);
    draw(r, &tex, &IDENTITY, -0.34, 0.34);
    r.submit();
    draw(r, &other, &IDENTITY, 0.34, 1.0);
    r.submit();
    let frame = r.read_target_pixels();
    let stats = r.take_draw_stats();
    (frame, stats.queue_submits, stats.gpu_submits)
}

/// Behaviour: in live play the submissions' command buffers go to the queue together, fewer `queue.submit`
/// calls than submissions, and the frame is the one each submission going out alone draws: a texture refreshed
/// between two submissions is drawn as it was by the first and as it is by the second.
/// Why: port-only; one `queue.submit` per batch was a visible share of a large city's frame, and a queue write
/// (the texture refresh) runs before every command buffer not yet submitted.
#[test]
fn coalesced_submissions_draw_what_one_submission_each_draws() {
    let _s = serial();
    let mut alone = Renderer::new_headless(W, H).expect("a wgpu adapter");
    alone.set_coalesced_submits(false);
    let (want, submits, alone_calls) = refreshed_between_submissions(&mut alone);
    assert_eq!(submits, 3);
    assert_eq!(alone_calls, 4, "three submissions and the readback's copy, each alone");
    assert_eq!(pixel(&want, 2, 16), RED, "drawn before the refresh");
    assert_eq!(pixel(&want, 16, 16), GREEN, "drawn after the refresh");
    assert_eq!(pixel(&want, 29, 16), BLUE);

    let mut r = Renderer::new_headless(W, H).expect("a wgpu adapter");
    let (got, submits, calls) = refreshed_between_submissions(&mut r);
    assert_eq!(pixel(&got, 2, 16), RED, "drawn before the refresh, coalesced");
    assert!(got == want, "the coalesced frame against one submission each");
    assert_eq!(submits, 3, "the same submissions");
    assert_eq!(calls, 2, "the refresh sends the first; the rest go with the readback's copy");
}

/// Behaviour: deterministic runs and readback scopes send every command buffer to the queue alone, as before.
/// Why: the paths that must match the original keep its order of GPU work exactly.
#[test]
fn deterministic_runs_and_readback_scopes_never_coalesce() {
    let _s = serial();
    let mut r = Renderer::new_headless(W, H).expect("a wgpu adapter");
    let det = framework::clock::deterministic_on_this_thread(true);
    let (_, submits, calls) = refreshed_between_submissions(&mut r);
    drop(det);
    assert_eq!((submits, calls), (3, 4), "deterministic run");
    r.begin_readback_scale1();
    let (_, submits, calls) = refreshed_between_submissions(&mut r);
    r.end_readback_scale1();
    assert_eq!((submits, calls), (3, 4), "readback scope");
}

/// Behaviour: one scene replayed twice in a frame from two cameras draws both, each where its own camera puts it,
/// as with one submission per replay: the second camera block is written only after the first replay went out.
/// Why: port-only; the replay camera block is a queue write, which would otherwise overtake the waiting replay.
#[test]
fn a_scene_replayed_from_two_cameras_in_one_frame_draws_both() {
    let _s = serial();
    let tex = solid(RED);
    let replay_twice = |r: &mut Renderer| {
        clear(r);
        r.begin_static_scene_capture(IDENTITY);
        draw(r, &tex, &IDENTITY, -0.25, 0.25);
        assert!(r.end_static_scene_capture());
        clear(r);
        assert!(r.replay_static_scene(translate(-0.6, 0.0), IDENTITY));
        assert!(r.replay_static_scene(translate(0.6, 0.0), IDENTITY));
        r.read_target_pixels()
    };
    let mut alone = Renderer::new_headless(W, H).expect("a wgpu adapter");
    alone.set_coalesced_submits(false);
    let want = replay_twice(&mut alone);
    assert_eq!(pixel(&want, 6, 16), RED, "the first camera's copy");
    assert_eq!(pixel(&want, 25, 16), RED, "the second camera's copy");
    assert_eq!(pixel(&want, 16, 16), [0, 0, 0, 255], "nothing in the middle");
    let mut r = Renderer::new_headless(W, H).expect("a wgpu adapter");
    let got = replay_twice(&mut r);
    assert!(got == want, "coalesced replays against one submission each");
}
