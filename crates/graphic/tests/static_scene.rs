//! This file exists only in Avenue, as plumbing for the retained static scene
//! (`wgpu_driver::render::retained`), and has no counterpart in the original game. The graphics
//! driver below the driver interface is modern Rust with no original counterpart (see
//! docs/ARCHITECTURE.md "Where 1:1 applies"). A replay from the capture camera must draw the
//! captured pixels exactly. A replay from any other camera must draw what the game would draw from
//! that camera. The paths that must match the original (deterministic runs and readback scopes) are
//! never replayed.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use framework::cast::*;
use graphic::wgpu_driver::gl_state::{DrawCall, GlState, gl};
use graphic::wgpu_driver::mac_device::RenderSink;
use graphic::wgpu_driver::render::Renderer;
use graphic::wgpu_driver::render::retained::{MAX_RETAINED_BYTES, Mat4, SceneResidency, StaticCaptureOptions};
use graphic::wgpu_driver::surface::{TextureSurface, gl as tgl};
use graphic::wgpu_driver::tex_convert::DdPixelFormat;
use graphic::wgpu_driver::vertex::CanonicalVertex;
use graphic::wgpu_driver::{DrawClass, ModShaderSpec, NullDriver};

const W: u32 = 64;
const H: u32 = 64;

/// Dead texture uids are process-wide: these tests run one at a time. The deterministic switch is
/// set for the test's own thread (`deterministic_on_this_thread`), never for the whole process.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn renderer() -> Renderer {
    Renderer::new_headless(W, H).expect("a wgpu adapter")
}

const IDENTITY: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn translate(x: f32, y: f32, z: f32) -> Mat4 {
    let mut m = IDENTITY;
    m[3] = [x, y, z, 1.0];
    m
}

fn rotate_y(deg: f32) -> Mat4 {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// glFrustum(-k, k, -k, k, 1, 100).
fn frustum(k: f32) -> Mat4 {
    let (n, f) = (1.0f32, 100.0f32);
    [
        [n / k, 0.0, 0.0, 0.0],
        [0.0, n / k, 0.0, 0.0],
        [0.0, 0.0, -(f + n) / (f - n), -1.0],
        [0.0, 0.0, -2.0 * f * n / (f - n), 0.0],
    ]
}

fn flat(m: &Mat4) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4])
}

/// An 8x8 checker texture, nearest filtered.
fn checker(a: [u8; 4], b: [u8; 4]) -> Rc<RefCell<TextureSurface>> {
    // 32-bit ARGB (little-endian words: B, G, R, A in memory).
    let pf =
        DdPixelFormat { flags: 0x41, bits: 32, r: 0xff_0000, g: 0xff00, b: 0xff, a: 0xff00_0000, ..Default::default() };
    let mut t = TextureSurface::new(1, 8, 8, 1, pf);
    for (i, px) in t.memory_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let [r, g, b, al] = if (i % 8 + i / 8) % 2 == 0 { a } else { b };
        px.copy_from_slice(&[b, g, r, al]);
    }
    t.uploaded_levels = 1;
    t.refresh_levels = 1;
    t.generation = 1;
    t.gl.mag_filter = tgl::NEAREST;
    t.gl.min_filter = tgl::NEAREST;
    t.gl.max_level = 0;
    t.gl.wrap_s = tgl::REPEAT;
    t.gl.wrap_t = tgl::REPEAT;
    Rc::new(RefCell::new(t))
}

/// A unit quad in the model's xy plane, white, uv 0..1.
fn quad() -> Vec<CanonicalVertex> {
    [(-1.0f32, -1.0f32, 0.0f32, 0.0f32), (1.0, -1.0, 1.0, 0.0), (1.0, 1.0, 1.0, 1.0), (-1.0, 1.0, 0.0, 1.0)]
        .map(|(x, y, u, v)| CanonicalVertex([x.to_bits(), y.to_bits(), 0, u32::MAX, u.to_bits(), v.to_bits(), 0, 0]))
        .to_vec()
}

fn clear(r: &mut Renderer) {
    let st = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &st, Some([0.1, 0.2, 0.3, 1.0]), Some(1.0));
}

/// The scene the game would draw from `view` / `proj`: two textured, depth-tested quads at
/// different places (one behind the other), each its own draw with its own modelview.
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_scene(r: &mut Renderer, tex: &[Rc<RefCell<TextureSurface>>; 2], view: &Mat4, proj: &Mat4) {
    let models = [translate(-0.6, 0.0, 0.0), mul(&translate(0.9, 0.3, -2.0), &rotate_y(25.0))];
    for (model, t) in models.iter().zip(tex) {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(proj);
        st.modelview = flat(&mul(view, model));
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = DrawClass::Building;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].texture = Some(t.clone());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(), indices: None });
    }
}

fn textures() -> [Rc<RefCell<TextureSurface>>; 2] {
    [checker([255, 40, 40, 255], [40, 40, 255, 255]), checker([30, 220, 30, 255], [250, 250, 250, 255])]
}

/// Clear, capture the scene from `view` / `proj` while drawing it; the captured frame.
fn capture(r: &mut Renderer, tex: &[Rc<RefCell<TextureSurface>>; 2], view: &Mat4, proj: &Mat4) -> Vec<u8> {
    clear(r);
    r.begin_static_scene_capture(*view);
    draw_scene(r, tex, view, proj);
    assert!(r.end_static_scene_capture(), "a non-empty scene is retained");
    assert!(r.has_retained_static_scene());
    r.read_target_pixels()
}

#[track_caller]
fn same(a: &[u8], b: &[u8], what: &str) {
    let diff = a.iter().zip(b).filter(|(x, y)| x != y).count();
    assert!(a.len() == b.len() && diff == 0, "{what}: {diff} bytes differ");
}

/// Pixels whose colour differs by more than 8 in any channel.
fn differing_pixels(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(p, q)| p.iter().zip(*q).any(|(x, y)| x.abs_diff(*y) > 8))
        .count()
}

fn view0() -> Mat4 {
    translate(0.0, 0.0, -5.0)
}

/// From the capture camera the replay draws the captured frame byte for byte, without
/// recording a draw or allocating a buffer: everything comes from VRAM.
#[test]
fn replay_from_capture_camera_is_pixel_identical() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let captured = capture(&mut r, &tex, &view, &proj);
    // Something was drawn: not just the clear colour.
    assert!(captured.as_chunks::<4>().0.iter().any(|p| p[0] > 200), "the red checker is visible");
    for _ in 0..3 {
        clear(&mut r);
        r.submit();
        let _ = r.take_draw_stats();
        assert!(r.replay_static_scene(view, proj));
        let stats = r.take_draw_stats();
        assert_eq!(stats.recorded_draws, 0, "no draw re-recorded");
        assert_eq!(stats.buffer_allocs, 0, "no buffer re-uploaded");
        assert!(stats.gpu_draws >= 1);
        same(&r.read_target_pixels(), &captured, "replay from the capture camera");
    }
}

/// From a rotated, moved and zoomed camera the replay draws what the game draws from that camera
/// (up to float rounding on a few edge pixels), not the captured frame.
#[test]
fn replay_from_new_camera_matches_a_redraw() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let captured = capture(&mut r, &tex, &view, &proj);
    for (new_view, new_proj) in [
        (mul(&translate(0.4, -0.2, -6.0), &rotate_y(-20.0)), frustum(0.5)),
        (mul(&translate(-0.3, 0.1, -4.0), &rotate_y(15.0)), frustum(0.35)),
    ] {
        let mut reference = renderer();
        clear(&mut reference);
        draw_scene(&mut reference, &tex, &new_view, &new_proj);
        let want = reference.read_target_pixels();
        clear(&mut r);
        assert!(r.replay_static_scene(new_view, new_proj));
        let got = r.read_target_pixels();
        let off = differing_pixels(&got, &want);
        assert!(off <= (W * H / 100) as usize, "{off} pixels differ from a redraw from the new camera");
        assert!(differing_pixels(&got, &captured) > (W * H / 20) as usize, "the view moved");
    }
}

/// Dropping a texture the scene samples drops the scene: replay answers false (the caller draws)
/// instead of binding a dead texture.
#[test]
fn deleted_texture_invalidates_the_scene() {
    let _s = serial();
    let mut r = renderer();
    let [a, b] = textures();
    let (view, proj) = (view0(), frustum(0.5));
    capture(&mut r, &[a.clone(), b.clone()], &view, &proj);
    RenderSink::present(&mut r);
    assert!(r.has_retained_static_scene(), "the scene still holds its textures");
    // The game drops the second surface; its GPU copy goes at the next present.
    drop(b);
    RenderSink::present(&mut r);
    assert!(!r.has_retained_static_scene(), "a dead texture drops the scene");
    assert!(!r.replay_static_scene(view, proj));
}

/// Readback scopes (F5, thumbnails) and deterministic runs never replay: they draw the game's own
/// draws, the original's pixels. The scene survives a readback scope.
#[test]
fn readback_scope_and_deterministic_runs_bypass_replay() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    capture(&mut r, &tex, &view, &proj);
    r.begin_readback_scale1();
    assert!(!r.replay_static_scene(view, proj), "inside a readback scope");
    r.end_readback_scale1();
    assert!(r.replay_static_scene(view, proj), "after the scope");

    let det_mode = framework::clock::deterministic_on_this_thread(true);
    let replayed = r.replay_static_scene(view, proj);
    r.begin_static_scene_capture(view);
    draw_scene(&mut r, &tex, &view, &proj);
    let retained = r.end_static_scene_capture();
    drop(det_mode);
    assert!(!replayed, "deterministic run");
    assert!(!retained, "deterministic runs retain nothing");
    assert!(!r.has_retained_static_scene());
}

/// A clear between the scene's draws cannot be replayed: the capture declines. New contexts and
/// render scales drop the scene.
#[test]
fn unreplayable_captures_decline_and_new_targets_invalidate() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    r.begin_static_scene_capture(view);
    draw_scene(&mut r, &tex, &view, &proj);
    clear(&mut r);
    draw_scene(&mut r, &tex, &view, &proj);
    assert!(!r.end_static_scene_capture(), "clear between draws");
    r.begin_static_scene_capture(view);
    assert!(!r.end_static_scene_capture(), "empty capture");
    assert!(!r.end_static_scene_capture(), "no capture open");

    capture(&mut r, &tex, &view, &proj);
    assert!(r.retained_static_scene_bytes() > 0);
    r.set_render_scale(2);
    assert!(!r.has_retained_static_scene(), "new render scale");
    r.set_render_scale(1);
    capture(&mut r, &tex, &view, &proj);
    RenderSink::resize(&mut r, W, H);
    assert!(!r.has_retained_static_scene(), "new context (SetVideoMode)");
    capture(&mut r, &tex, &view, &proj);
    r.invalidate_static_scene();
    assert!(!r.has_retained_static_scene());
    assert!(!r.replay_static_scene(view, proj));
}

const LIGHTING: &str = "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(base.rgb * 0.5, base.a);
}";

const SHADOW: &str = "fn avenue_shadow(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(c.rgb * (0.5 + 0.5 * avenue_sample_shadow(avenue_world_pos())), c.a);
}";

/// Mod shaders (composed from shader.wgsl, naga-validated with the camera override binding) replay
/// too, shadow pass included; installing other shaders drops the scene.
#[test]
fn replay_with_mod_shaders() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let base = capture(&mut r, &tex, &view, &proj);
    r.install_mod_shaders(&ModShaderSpec { lighting: Some(LIGHTING.into()), ..Default::default() }).unwrap();
    assert!(!r.has_retained_static_scene(), "other shaders drop the scene");
    let lit = capture(&mut r, &tex, &view, &proj);
    assert_ne!(lit, base);
    clear(&mut r);
    assert!(r.replay_static_scene(view, proj));
    same(&r.read_target_pixels(), &lit, "modded replay from the capture camera");

    r.install_mod_shaders(&ModShaderSpec { shadow: Some(SHADOW.into()), ..Default::default() }).unwrap();
    let light: Mat4 = [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, -0.01, 0.0], [0.0, 0.0, 0.5, 1.0]];
    r.set_shadow_light_vp(Some(light));
    let shadowed = capture(&mut r, &tex, &view, &proj);
    clear(&mut r);
    let _ = r.take_draw_stats();
    assert!(r.replay_static_scene(view, proj));
    let stats = r.take_draw_stats();
    assert!(stats.shadow_casters > 0, "the replay runs the shadow pass");
    same(&r.read_target_pixels(), &shadowed, "shadowed replay from the capture camera");
    r.clear_mod_shaders();
    assert!(!r.has_retained_static_scene());
}

/// The driver forwards the API; a driver without a GPU retains nothing, so its caller always
/// draws.
#[test]
fn null_driver_never_replays() {
    let _s = serial();
    let d = NullDriver::new_null_ready(16, 16);
    d.begin_static_scene_capture(view0());
    assert!(!d.end_static_scene_capture());
    assert!(!d.has_retained_static_scene());
    assert!(!d.replay_static_scene(view0(), frustum(0.5)));
    d.invalidate_static_scene();
    d.begin_static_scene_capture_slot(5, view0());
    assert!(!d.end_static_scene_capture_slot());
    assert!(!d.has_retained_static_scene_slot(5));
    assert!(!d.replay_static_scene_slot(5, view0(), frustum(0.5)));
    d.invalidate_static_scene_slot(5);
}

/// Clear, capture the scene into `slot` from `view` / `proj` while drawing it; the captured frame.
fn capture_slot(
    r: &mut Renderer,
    slot: u64,
    tex: &[Rc<RefCell<TextureSurface>>; 2],
    view: &Mat4,
    proj: &Mat4,
) -> Vec<u8> {
    clear(r);
    r.begin_static_scene_capture_slot(slot, *view);
    draw_scene(r, tex, view, proj);
    assert!(r.end_static_scene_capture_slot(), "a non-empty scene is retained");
    assert!(r.has_retained_static_scene_slot(slot));
    r.read_target_pixels()
}

/// Several scenes (one per zoom level) stay resident at once: each slot replays its own capture
/// byte for byte, capturing one slot leaves the others, and dropping one slot drops only it.
#[test]
fn slots_coexist_and_replay_their_own_scene() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let near = (view0(), frustum(0.5));
    let far = (translate(0.0, 0.0, -9.0), frustum(0.5));
    let a = capture_slot(&mut r, 0x0000_0300, &tex, &near.0, &near.1);
    let b = capture_slot(&mut r, 0x0000_0100, &tex, &far.0, &far.1);
    assert_ne!(a, b, "two different views");
    assert_eq!(r.retained_static_scene_slots(), 2);
    for (slot, (view, proj), want) in [(0x0000_0300, near, &a), (0x0000_0100, far, &b), (0x0000_0300, near, &a)] {
        clear(&mut r);
        assert!(r.replay_static_scene_slot(slot, view, proj));
        same(&r.read_target_pixels(), want, "replay of its own slot");
    }
    assert!(!r.replay_static_scene_slot(0x0000_0200, near.0, near.1), "an empty slot never replays");
    assert!(!r.has_retained_static_scene(), "slot 0 (the unkeyed API) is its own slot");
    r.invalidate_static_scene_slot(0x0000_0100);
    assert!(!r.has_retained_static_scene_slot(0x0000_0100));
    assert!(r.has_retained_static_scene_slot(0x0000_0300), "the other slot stays");
    r.invalidate_static_scene();
    assert_eq!(r.retained_static_scene_slots(), 0, "the unkeyed invalidation drops every slot");
}

/// Past the slot count the least recently used slot (captured or replayed longest ago) is evicted.
#[test]
fn lru_evicts_the_least_recently_used_slot_at_the_slot_cap() {
    use graphic::wgpu_driver::render::retained::MAX_RETAINED_SLOTS;
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let slots = MAX_RETAINED_SLOTS as u64;
    for slot in 1..=slots {
        capture_slot(&mut r, slot, &tex, &view, &proj);
    }
    assert_eq!(r.retained_static_scene_slots(), MAX_RETAINED_SLOTS);
    // Slot 1 is used again: slot 2 becomes the oldest.
    assert!(r.replay_static_scene_slot(1, view, proj));
    capture_slot(&mut r, slots + 1, &tex, &view, &proj);
    assert_eq!(r.retained_static_scene_slots(), MAX_RETAINED_SLOTS, "never more than the cap");
    assert!(r.has_retained_static_scene_slot(1), "recently replayed: kept");
    assert!(!r.has_retained_static_scene_slot(2), "least recently used: evicted");
    assert!(r.has_retained_static_scene_slot(slots + 1));
    // Capturing an already resident slot again replaces it without evicting another.
    capture_slot(&mut r, 3, &tex, &view, &proj);
    assert_eq!(r.retained_static_scene_slots(), MAX_RETAINED_SLOTS);
    assert!(r.has_retained_static_scene_slot(1));
}

/// A dropped texture drops only the slots sampling it; a slot drawn with other textures stays
/// and still replays.
#[test]
fn deleted_texture_drops_only_the_slots_sampling_it() {
    let _s = serial();
    let mut r = renderer();
    let [a, b] = textures();
    let [c, d] = textures();
    let (view, proj) = (view0(), frustum(0.5));
    capture_slot(&mut r, 10, &[a.clone(), b.clone()], &view, &proj);
    let kept = capture_slot(&mut r, 20, &[c.clone(), d.clone()], &view, &proj);
    RenderSink::present(&mut r);
    drop(b);
    RenderSink::present(&mut r);
    assert!(!r.has_retained_static_scene_slot(10), "it sampled the dead texture");
    assert!(r.has_retained_static_scene_slot(20), "it did not");
    clear(&mut r);
    assert!(r.replay_static_scene_slot(20, view, proj));
    same(&r.read_target_pixels(), &kept, "the unaffected slot replays");
    drop((a, c, d));
}

/// Behaviour: presents with no texture dropped publish the residency mirror no more; a dropped texture a slot samples
/// publishes it again, without that slot. Why: every present rewrote the mirror (a mutex and a fresh list) though
/// nothing changed, contending with the game thread asking for residency each frame.
#[test]
fn idle_presents_do_not_publish_the_residency_again() {
    let _s = serial();
    let mut r = renderer();
    let mirror = Arc::new(SceneResidency::default());
    r.set_scene_residency(Arc::clone(&mirror));
    let [a, b] = textures();
    let (view, proj) = (view0(), frustum(0.5));
    capture_slot(&mut r, 10, &[a.clone(), b.clone()], &view, &proj);
    RenderSink::present(&mut r);
    assert!(mirror.contains(10));
    let published = mirror.publish_count();
    for _ in 0..10 {
        clear(&mut r);
        assert!(r.replay_static_scene_slot(10, view, proj));
        RenderSink::present(&mut r);
    }
    assert_eq!(mirror.publish_count(), published, "nothing changed");
    drop(b);
    RenderSink::present(&mut r);
    assert!(mirror.publish_count() > published && !mirror.contains(10), "the slot sampling it is gone");
    drop(a);
}

/// Slots never replay inside a readback scope or a deterministic run, and none is captured in a
/// deterministic run.
#[test]
fn slots_bypass_readback_and_deterministic_runs() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    capture_slot(&mut r, 7, &tex, &view, &proj);
    r.begin_readback_scale1();
    assert!(!r.replay_static_scene_slot(7, view, proj), "inside a readback scope");
    r.end_readback_scale1();
    let det_mode = framework::clock::deterministic_on_this_thread(true);
    let replayed = r.replay_static_scene_slot(7, view, proj);
    r.begin_static_scene_capture_slot(8, view);
    draw_scene(&mut r, &tex, &view, &proj);
    let retained = r.end_static_scene_capture_slot();
    drop(det_mode);
    assert!(!replayed && !retained);
    assert!(r.has_retained_static_scene_slot(7) && !r.has_retained_static_scene_slot(8));
}

/// The two quads of [`draw_scene`], lit as the game lights its static view: GL lighting on with
/// colour material, the light model ambient being `ColorMultiplier(factor * global light)` (the
/// first quad a terrain-like factor 1, the second a model-like 0.6 shade).
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_lit_scene(r: &mut Renderer, tex: &[Rc<RefCell<TextureSurface>>; 2], view: &Mat4, proj: &Mat4, light: [f32; 3]) {
    let models = [translate(-0.6, 0.0, 0.0), mul(&translate(0.9, 0.3, -2.0), &rotate_y(25.0))];
    for ((model, t), factor) in models.iter().zip(tex).zip([1.0f32, 0.6]) {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(proj);
        st.modelview = flat(&mul(view, model));
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = DrawClass::Building;
        st.lighting = true;
        st.color_material = true;
        st.color_material_mode = gl::AMBIENT_AND_DIFFUSE;
        // `cGDriver::ColorMultiplier` quantises the colour to bytes (`rs::AMBIENT`).
        let q = |v: f32| (v * factor * 255.0).round().clamp(0.0, 255.0) / 255.0;
        st.light_model_ambient = [q(light[0]), q(light[1]), q(light[2]), 1.0];
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].texture = Some(t.clone());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(), indices: None });
    }
}

/// A day/night step changes only the global light that every lit static draw multiplies by.
/// A scene captured under one light and replayed under another (`set_static_scene_light`) draws the frame a live render would produce under the new light. Under the capture light, or an unknown one, it reproduces the captured frame byte for byte.
#[test]
fn replay_relights_to_the_current_global_light() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let (day, dusk) = ([0.95f32, 0.92, 0.85], [0.55f32, 0.42, 0.50]);
    clear(&mut r);
    r.set_static_scene_light(Some(day));
    r.begin_static_scene_capture(view);
    draw_lit_scene(&mut r, &tex, &view, &proj, day);
    assert!(r.end_static_scene_capture());
    let captured = r.read_target_pixels();

    clear(&mut r);
    assert!(r.replay_static_scene(view, proj));
    same(&r.read_target_pixels(), &captured, "replay under the capture light");

    clear(&mut r);
    draw_lit_scene(&mut r, &tex, &view, &proj, dusk);
    let redrawn = r.read_target_pixels();
    assert!(differing_pixels(&redrawn, &captured) > 100, "the dusk light changes the frame");

    r.set_static_scene_light(Some(dusk));
    clear(&mut r);
    assert!(r.replay_static_scene(view, proj));
    let relit = r.read_target_pixels();
    assert_eq!(differing_pixels(&relit, &redrawn), 0, "a relit replay draws the dusk frame");

    r.set_static_scene_light(None);
    clear(&mut r);
    assert!(r.replay_static_scene(view, proj));
    same(&r.read_target_pixels(), &captured, "an unknown light replays the captured lighting");
}

/// `proj` with the game's depth offset: every vertex `k` nearer in clip depth (what
/// `DrawContext::set_depth_offset` loads for terrain shadows and decals).
fn depth_offset(proj: &Mat4, k: f32) -> Mat4 {
    let mut p = *proj;
    for (col, base) in p.iter_mut().zip(proj) {
        col[2] = base[2] - k * base[3];
    }
    p
}

/// A ground quad, and (with `decal`) a smaller quad lying exactly on it, depth-tested `LESS`
/// without writing depth and drawn through `decal_proj`: it shows only where its projection
/// lifts it off the ground.
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_ground_and_decal(
    r: &mut Renderer,
    tex: &[Rc<RefCell<TextureSurface>>; 2],
    view: &Mat4,
    proj: &Mat4,
    decal: Option<&Mat4>,
) {
    let layers =
        [(Some(proj), translate(0.0, 0.0, 0.0), gl::LEQUAL, true), (decal, translate(0.2, 0.1, 0.0), gl::LESS, false)];
    for ((p, model, func, mask), t) in layers.into_iter().zip(tex) {
        let Some(p) = p else { continue };
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(p);
        st.modelview = flat(&mul(view, &model));
        st.depth_test = true;
        st.depth_mask = mask;
        st.depth_func = func;
        st.draw_class = DrawClass::Building;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].texture = Some(t.clone());
        let mut vertices = quad();
        if !mask {
            for v in &mut vertices {
                for w in &mut v.0[..2] {
                    *w = (f32::from_bits(*w) * 0.5).to_bits();
                }
            }
        }
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices, indices: None });
    }
}

/// Behaviour: a captured draw whose projection carries a depth offset replays with that offset,
/// from the capture camera and from a panned one.
/// Why: the game draws terrain shadows and lot decals coplanar with the ground, depth-tested
/// `LESS`, and lifts them with a depth offset baked into the projection it loads for those draws.
/// A replay that gave every draw the camera's plain projection dropped the offset, so the shadows
/// failed the depth test and a city first shown from a prebuilt scene had no shadows on the ground.
#[test]
fn replay_keeps_each_draws_depth_offset() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    for (view, proj, pan) in [
        (view0(), frustum(0.5), translate(0.3, -0.2, 0.0)),
        (view0(), ortho(-2.0, 2.0, -2.0, 2.0, 1.0, 10.0), translate(-0.4, 0.3, 0.0)),
    ] {
        let lifted = depth_offset(&proj, 0.01);
        clear(&mut r);
        draw_ground_and_decal(&mut r, &tex, &view, &proj, None);
        let bare = r.read_target_pixels();
        clear(&mut r);
        draw_ground_and_decal(&mut r, &tex, &view, &proj, Some(&proj));
        same(&r.read_target_pixels(), &bare, "a coplanar decal without an offset is hidden");

        clear(&mut r);
        r.set_static_scene_projection(Some(proj));
        r.begin_static_scene_capture(view);
        draw_ground_and_decal(&mut r, &tex, &view, &proj, Some(&lifted));
        assert!(r.end_static_scene_capture());
        let captured = r.read_target_pixels();
        assert!(differing_pixels(&captured, &bare) > 100, "the lifted decal shows on the ground");

        clear(&mut r);
        assert!(r.replay_static_scene(view, proj));
        same(&r.read_target_pixels(), &captured, "replay from the capture camera");

        let moved = mul(&pan, &view);
        clear(&mut r);
        draw_ground_and_decal(&mut r, &tex, &moved, &proj, Some(&lifted));
        let redrawn = r.read_target_pixels();
        clear(&mut r);
        assert!(r.replay_static_scene(moved, proj));
        assert!(differing_pixels(&r.read_target_pixels(), &redrawn) <= 8, "replay from a panned camera");
        r.set_static_scene_projection(None);
    }
}

/// Column-major orthographic projection matching GL `glOrtho(l, r, b, t, n, f)` (same convention
/// as `Camera::set_ortho` for Classic zooms).
fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Mat4 {
    [
        [2.0 / (r - l), 0.0, 0.0, 0.0],
        [0.0, 2.0 / (t - b), 0.0, 0.0],
        [0.0, 0.0, -2.0 / (f - n), 0.0],
        [-(r + l) / (r - l), -(t + b) / (t - b), -(f + n) / (f - n), 1.0],
    ]
}

/// Column-major `lookAt(eye, center, up)` matching Classic camera view matrices.
fn look_at(eye: [f32; 3], center: [f32; 3], up: [f32; 3]) -> Mat4 {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross =
        |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let norm = |v: [f32; 3]| {
        let len = dot(v, v).sqrt();
        [v[0] / len, v[1] / len, v[2] / len]
    };
    let f = norm(sub(center, eye));
    let s = norm(cross(f, up));
    let u = cross(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
    ]
}

/// Classic camera `(view, proj)` at `pitch_deg` (30/35/40/45°), yaw 45°, half-extent `half_m`,
/// looking at world origin with Classic-like near/far planes.
fn classic_ortho_camera(pitch_deg: f32, half_m: f32) -> (Mat4, Mat4) {
    let dist = 1000.0f32;
    let pitch = pitch_deg.to_radians();
    let yaw = 45.0f32.to_radians();
    let horiz = dist * pitch.cos();
    let eye = [horiz * yaw.cos(), dist * pitch.sin(), horiz * yaw.sin()];
    let view = look_at(eye, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let proj = ortho(-half_m, half_m, -half_m, half_m, 200.0, 2000.0);
    (view, proj)
}

/// Draws a 3D ground plane + a raised 3D building box (roof + 2 visible walls) in world space,
/// matching Classic 3D geometry captured at one zoom and replayed at another zoom's pitch/scale.
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_3d_city_block(r: &mut Renderer, tex: &[Rc<RefCell<TextureSurface>>; 2], view: &Mat4, proj: &Mat4) {
    let mk_vert = |(x, y, z, u, v): (f32, f32, f32, f32, f32)| {
        CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), u32::MAX, u.to_bits(), v.to_bits(), 0, 0])
    };
    // Ground quad at y = 0, spanning [-40, 40] x [-40, 40].
    let ground = vec![
        mk_vert((-40.0, 0.0, -40.0, 0.0, 0.0)),
        mk_vert((40.0, 0.0, -40.0, 1.0, 0.0)),
        mk_vert((40.0, 0.0, 40.0, 1.0, 1.0)),
        mk_vert((-40.0, 0.0, 40.0, 0.0, 1.0)),
    ];
    // 3D building box [-10, 10] x [0, 24] x [-10, 10]: roof + +X and +Z faces facing yaw 45°.
    let roof = vec![
        mk_vert((-10.0, 24.0, -10.0, 0.0, 0.0)),
        mk_vert((10.0, 24.0, -10.0, 1.0, 0.0)),
        mk_vert((10.0, 24.0, 10.0, 1.0, 1.0)),
        mk_vert((-10.0, 24.0, 10.0, 0.0, 1.0)),
    ];
    let wall_x = vec![
        mk_vert((10.0, 0.0, -10.0, 0.0, 0.0)),
        mk_vert((10.0, 0.0, 10.0, 1.0, 0.0)),
        mk_vert((10.0, 24.0, 10.0, 1.0, 1.0)),
        mk_vert((10.0, 24.0, -10.0, 0.0, 1.0)),
    ];
    let wall_z = vec![
        mk_vert((-10.0, 0.0, 10.0, 0.0, 0.0)),
        mk_vert((10.0, 0.0, 10.0, 1.0, 0.0)),
        mk_vert((10.0, 24.0, 10.0, 1.0, 1.0)),
        mk_vert((-10.0, 24.0, 10.0, 0.0, 1.0)),
    ];
    for (verts, t) in [(ground, &tex[1]), (roof, &tex[0]), (wall_x, &tex[0]), (wall_z, &tex[0])] {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(proj);
        st.modelview = flat(view);
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = DrawClass::Building;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].texture = Some(t.clone());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: verts, indices: None });
    }
}

/// Visual correctness check for instant cross-zoom proxy replay: a Classic orthographic slot
/// captured at zoom 2 (40° pitch) replayed under zoom 3 (45° pitch, zoomed in) and zoom 1 (35°
/// pitch, zoomed out) renders cleanly without clipping, flipped depth or Z-fighting, matching a
/// fresh redraw at the target Classic camera.
#[test]
fn classic_ortho_cross_zoom_proxy_replay_matches_target_redraw() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (orbit_v, p2) = classic_ortho_camera(40.0, 48.0);
    let slot_z2 = 0x0000_0200;
    clear(&mut r);
    r.begin_static_scene_capture_slot(slot_z2, orbit_v);
    draw_3d_city_block(&mut r, &tex, &orbit_v, &p2);
    assert!(r.end_static_scene_capture_slot(), "zoom 2 slot retained");
    let cap_z2 = r.read_target_pixels();

    for (name, pitch, half_m) in [("zoom_in_z3", 45.0, 24.0), ("zoom_out_z1", 35.0, 72.0)] {
        let (v_new, p_new) = classic_ortho_camera(pitch, half_m);
        let mut reference = renderer();
        clear(&mut reference);
        draw_3d_city_block(&mut reference, &tex, &v_new, &p_new);
        let want = reference.read_target_pixels();

        clear(&mut r);
        assert!(r.replay_static_scene_slot(slot_z2, v_new, p_new), "{name}: proxy replay succeeded");
        let got = r.read_target_pixels();
        // Building (red/blue checker) and ground (green/white) both visible, depth-ordered cleanly.
        assert!(got.as_chunks::<4>().0.iter().any(|p| p[0] > 200 && p[1] < 80), "{name}: building visible");
        assert!(got.as_chunks::<4>().0.iter().any(|p| p[1] > 200 && p[0] < 80), "{name}: ground visible");
        let off = differing_pixels(&got, &want);
        assert!(off <= (W * H / 50) as usize, "{name}: {off} pixels differ from native redraw");
        assert!(differing_pixels(&got, &cap_z2) > (W * H / 20) as usize, "{name}: camera actually zoomed");
    }

    // Deterministic mode must never replay the proxy slot.
    let det_mode = framework::clock::deterministic_on_this_thread(true);
    let (det_v, p3) = classic_ortho_camera(45.0, 24.0);
    let replayed_det = r.replay_static_scene_slot(slot_z2, det_v, p3);
    drop(det_mode);
    assert!(!replayed_det, "deterministic mode bypasses proxy replay");
}

/// A capture taken while the city loads draws nothing into the target (the loading screen stays
/// as it is), yet its slot replays the very pixels an on-screen capture of the same scene draws.
#[test]
fn offscreen_capture_leaves_the_target_and_replays_like_an_onscreen_one() {
    let _s = serial();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let mut onscreen = renderer();
    let want = capture_slot(&mut onscreen, 3, &tex, &view, &proj);

    let mut r = renderer();
    clear(&mut r);
    r.submit();
    let blank = r.read_target_pixels();
    let opts = StaticCaptureOptions { offscreen: true, max_bytes: MAX_RETAINED_BYTES };
    r.begin_static_scene_capture_slot_with(3, view, opts);
    draw_scene(&mut r, &tex, &view, &proj);
    assert!(r.end_static_scene_capture_slot(), "the offscreen scene is retained");
    same(&r.read_target_pixels(), &blank, "an offscreen capture draws nothing");
    clear(&mut r);
    assert!(r.replay_static_scene_slot(3, view, proj));
    same(&r.read_target_pixels(), &want, "offscreen slot replay");
}

/// A capture over its own byte cap is declined (the caller then tries a smaller region), and the
/// draws after it are on screen again.
#[test]
fn capture_over_its_own_byte_cap_is_declined() {
    let _s = serial();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let mut r = renderer();
    clear(&mut r);
    r.begin_static_scene_capture_slot_with(4, view, StaticCaptureOptions { offscreen: true, max_bytes: 64 });
    draw_scene(&mut r, &tex, &view, &proj);
    assert!(!r.end_static_scene_capture_slot(), "over its cap");
    assert!(!r.has_retained_static_scene_slot(4));
    draw_scene(&mut r, &tex, &view, &proj);
    r.submit();
    assert!(r.read_target_pixels().as_chunks::<4>().0.iter().any(|p| p[0] > 200), "drawn after the capture");
}

/// A scene whose second texture coordinates are all zero (every scene the game captured, measured
/// live) is kept with 24-byte vertices instead of 32 and still replays byte for byte; one with
/// a second set in use keeps the full vertex.
#[test]
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn scenes_without_second_uvs_keep_compact_vertices_and_replay_exactly() {
    let _s = serial();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let mut r = renderer();
    let captured = capture_slot(&mut r, 1, &tex, &view, &proj);
    let compact = r.retained_static_scene_bytes();
    clear(&mut r);
    assert!(r.replay_static_scene_slot(1, view, proj));
    same(&r.read_target_pixels(), &captured, "compact replay from the capture camera");
    // The same scene with a second uv set: 8 more bytes per vertex.
    let mut full = renderer();
    clear(&mut full);
    full.begin_static_scene_capture_slot(1, view);
    let models = [translate(-0.6, 0.0, 0.0), mul(&translate(0.9, 0.3, -2.0), &rotate_y(25.0))];
    for (model, t) in models.iter().zip(&tex) {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(&proj);
        st.modelview = flat(&mul(&view, model));
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].texture = Some(t.clone());
        let mut verts = quad();
        for v in &mut verts {
            v.0[6] = 0.5f32.to_bits();
        }
        RenderSink::draw(
            &mut full,
            DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: verts, indices: None },
        );
    }
    assert!(full.end_static_scene_capture_slot());
    assert_eq!(full.retained_static_scene_bytes() - compact, 8 * 8, "8 bytes less per vertex (8 vertices)");
}

/// One indexed quad of `tex` under `model`, its vertex list followed by `spare` vertices no index
/// names (the game hands a model's whole vertex list to each of its groups).
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_indexed_quad(
    r: &mut Renderer,
    tex: &Rc<RefCell<TextureSurface>>,
    view: &Mat4,
    proj: &Mat4,
    model: &Mat4,
    spare: usize,
) {
    let mut st = GlState::new(W.cast_signed(), H.cast_signed());
    st.projection = flat(proj);
    st.modelview = flat(&mul(view, model));
    st.depth_test = true;
    st.depth_mask = true;
    st.depth_func = gl::LEQUAL;
    st.units[0].enabled = true;
    st.units[0].coord_array = true;
    st.units[0].texture = Some(tex.clone());
    let mut vertices = quad();
    vertices.extend(std::iter::repeat_n(CanonicalVertex([7; 8]), spare));
    let indices = Some(vec![0, 1, 2, 0, 2, 3]);
    RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLES, vertices, indices });
}

/// A retained scene keeps only what its replay reads: the vertices an index names (not the rest
/// of each draw's vertex list), 16-bit indices, and one state block per distinct state however
/// the draws using it are ordered. Its replay is still the capture's pixels.
#[test]
fn retained_scene_keeps_only_referenced_vertices_short_indices_and_distinct_states() {
    let _s = serial();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let models = [translate(-0.6, 0.0, 0.0), mul(&translate(0.9, 0.3, -2.0), &rotate_y(25.0))];
    let mut r = renderer();
    clear(&mut r);
    r.begin_static_scene_capture_slot(2, view);
    for m in [0, 1, 0] {
        draw_indexed_quad(&mut r, &tex[0], &view, &proj, &models[m], 60);
    }
    assert!(r.end_static_scene_capture_slot());
    let captured = r.read_target_pixels();
    // 12 vertices of 24 bytes with a 4-byte state index each, 18 indices of 2 bytes, and one
    // state: the three draws differ only in where their model stands, which their vertices carry.
    assert_eq!(r.retained_static_scene_bytes(), 12 * 28 + 18 * 2 + 608);
    clear(&mut r);
    assert!(r.replay_static_scene_slot(2, view, proj));
    same(&r.read_target_pixels(), &captured, "replay of the trimmed scene");
}

/// A scene with more vertices than a 16-bit index reaches is cut into draws that each start at
/// their own base vertex, and replays the capture's pixels.
#[test]
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn retained_scene_past_the_short_index_range_replays_exactly() {
    let _s = serial();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    let mut r = renderer();
    clear(&mut r);
    r.begin_static_scene_capture_slot(2, view);
    // 600 draws of 30 quads each: 72000 vertices in one mergeable run.
    for d in 0..600u32 {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(&proj);
        st.modelview = flat(&view);
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].texture = Some(tex[0].clone());
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        for q in 0..30u32 {
            let n = d * 30 + q;
            let (dx, dy) = ((n % 150).to_f32_lossy() * 0.02 - 1.5, (n / 150).to_f32_lossy() * 0.02 - 1.2);
            for mut v in quad() {
                v.0[0] = (f32::from_bits(v.0[0]) * 0.02 + dx).to_bits();
                v.0[1] = (f32::from_bits(v.0[1]) * 0.02 + dy).to_bits();
                vertices.push(v);
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| q * 4 + i));
        }
        RenderSink::draw(
            &mut r,
            DrawCall { state: Arc::new(st), prim: gl::TRIANGLES, vertices, indices: Some(indices) },
        );
    }
    assert!(r.end_static_scene_capture_slot());
    let captured = r.read_target_pixels();
    assert!(captured.as_chunks::<4>().0.iter().filter(|p| p[0] > 200).count() > 100, "the quads are on screen");
    assert_eq!(r.retained_static_scene_bytes(), 72_000 * 28 + 108_000 * 2 + 608);
    clear(&mut r);
    assert!(r.replay_static_scene_slot(2, view, proj));
    same(&r.read_target_pixels(), &captured, "replay past 65535 vertices");
}

/// Where the row's quads stand along x: far enough apart that each is tested on its own.
const ROW_XS: [f32; 5] = [-200.0, -100.0, 0.0, 100.0, 200.0];

/// A row of 20 x 20 quads along x at depth 0, all with one texture and one state apart from
/// where each stands. `unbounded` names the quads whose texture coordinates come from the vertex
/// position: their state keeps its own modelview, so a replay cannot bound them.
fn draw_row(r: &mut Renderer, tex: &Rc<RefCell<TextureSurface>>, view: &Mat4, proj: &Mat4, unbounded: &[usize]) {
    draw_row_kinds(r, tex, view, proj, unbounded, &[]);
}

/// [`draw_row`]; the quads of `unbounded` go through a modelview that is not affine (every element
/// doubled: the same picture, but nothing the CPU places), those of `from_position` take their
/// texture coordinates from the vertex position (as terrain shadows and decals do).
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_row_kinds(
    r: &mut Renderer,
    tex: &Rc<RefCell<TextureSurface>>,
    view: &Mat4,
    proj: &Mat4,
    unbounded: &[usize],
    from_position: &[usize],
) {
    let mut scale = IDENTITY;
    scale[0][0] = 10.0;
    scale[1][1] = 10.0;
    for (i, x) in ROW_XS.iter().enumerate() {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(proj);
        st.modelview = flat(&mul(view, &mul(&translate(*x, 0.0, 0.0), &scale)));
        if unbounded.contains(&i) {
            st.modelview = st.modelview.map(|v| v * 2.0);
        }
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = DrawClass::Building;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].coord_from_position = from_position.contains(&i);
        st.units[0].texture = Some(tex.clone());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(), indices: None });
    }
}

/// An orthographic camera looking down -z at (`cx`, `cy`), seeing `half` to each side.
fn row_camera(cx: f32, cy: f32, half: f32) -> (Mat4, Mat4) {
    (translate(-cx, -cy, -10.0), ortho(-half, half, -half, half, 1.0, 100.0))
}

/// The row captured offscreen from a camera that sees all of it.
fn capture_row(r: &mut Renderer, tex: &Rc<RefCell<TextureSurface>>, unbounded: &[usize]) {
    let (view, proj) = row_camera(0.0, 0.0, 260.0);
    r.begin_static_scene_capture_slot_with(0, view, StaticCaptureOptions { offscreen: true, ..Default::default() });
    draw_row(r, tex, &view, &proj, unbounded);
    assert!(r.end_static_scene_capture(), "the row is retained");
}

/// The row replayed from `cam` with and without culling: the two frames must be the same bytes
/// (a skipped chunk never had a pixel on the target). Answers the culled frame and its stats.
#[track_caller]
fn replay_row_both_ways(
    r: &mut Renderer,
    cam: &(Mat4, Mat4),
) -> (Vec<u8>, graphic::wgpu_driver::render::retained::StaticReplayStats) {
    r.set_static_scene_culling(false);
    clear(r);
    assert!(r.replay_static_scene(cam.0, cam.1));
    let whole = r.read_target_pixels();
    let all = r.static_scene_replay_stats();
    assert_eq!(all.culled, 0, "culling off draws every chunk");
    r.set_static_scene_culling(true);
    clear(r);
    assert!(r.replay_static_scene(cam.0, cam.1));
    let culled = r.read_target_pixels();
    same(&culled, &whole, "culled replay against the whole-scene replay");
    (culled, r.static_scene_replay_stats())
}

/// A replay skips the chunks that are wholly off the target from its camera: a close camera on
/// the middle quad of a row captured whole submits that quad alone, and draws the same pixels as
/// the whole scene replayed and as the game drawing the row from that camera.
#[test]
fn replay_culls_chunks_off_the_target() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    capture_row(&mut r, &tex[0], &[]);
    // From the capture camera everything is on the target: nothing is skipped.
    let (_, wide) = replay_row_both_ways(&mut r, &row_camera(0.0, 0.0, 260.0));
    assert_eq!((wide.chunks, wide.unbounded, wide.culled), (5, 0, 0), "{wide:?}");
    let cam = row_camera(0.0, 0.0, 60.0);
    let (got, stats) = replay_row_both_ways(&mut r, &cam);
    assert_eq!((stats.chunks, stats.culled, stats.gpu_draws), (5, 4, 1), "{stats:?}");
    let mut reference = renderer();
    clear(&mut reference);
    draw_row(&mut reference, &tex[0], &cam.0, &cam.1, &[]);
    let want = reference.read_target_pixels();
    assert!(want.as_chunks::<4>().0.iter().any(|p| p[0] > 200), "the middle quad is on the target");
    assert_eq!(differing_pixels(&got, &want), 0, "culled replay against a redraw");
    // A camera that sees none of the row skips all of it and leaves the clear colour.
    let (empty, none) = replay_row_both_ways(&mut r, &row_camera(0.0, 500.0, 60.0));
    assert_eq!((none.culled, none.gpu_draws), (5, 0), "{none:?}");
    assert!(empty.as_chunks::<4>().0.iter().all(|p| p == &empty[..4]), "only the clear colour");
}

/// A chunk that straddles an edge of the target, or one just past it inside the safety margin,
/// is never skipped, and neither is one whose vertices the CPU cannot place (its modelview is not
/// affine), wherever it is.
#[test]
fn replay_never_culls_straddling_or_unbounded_chunks() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    capture_row(&mut r, &tex[0], &[]);
    // Sees x in -15..105: the quads at 0 and 100 are cut by the left and right edges. They are
    // neighbours in one captured draw, so the two kept chunks go out as a single GPU draw.
    let cam = row_camera(45.0, 0.0, 60.0);
    let (got, stats) = replay_row_both_ways(&mut r, &cam);
    assert_eq!((stats.culled, stats.gpu_draws), (3, 1), "{stats:?}");
    let mut reference = renderer();
    clear(&mut reference);
    draw_row(&mut reference, &tex[0], &cam.0, &cam.1, &[]);
    assert_eq!(differing_pixels(&got, &reference.read_target_pixels()), 0, "straddling quads against a redraw");
    // Sees x in -31..89: the quad at 100 starts one unit past the right edge, inside the safety
    // margin, and is kept; the three further out are skipped.
    let (_, near) = replay_row_both_ways(&mut r, &row_camera(29.0, 0.0, 60.0));
    assert_eq!(near.culled, 3, "the quad one unit past the right edge is kept: {near:?}");

    // The quads at -200 and 0 cannot be bounded: on or off the target, they are always drawn.
    capture_row(&mut r, &tex[0], &[0, 2]);
    for cam in [row_camera(0.0, 0.0, 60.0), row_camera(45.0, 0.0, 60.0), row_camera(0.0, 500.0, 60.0)] {
        let (_, stats) = replay_row_both_ways(&mut r, &cam);
        assert_eq!(stats.unbounded, 2, "{stats:?}");
        assert!(stats.culled <= 3 && stats.gpu_draws >= 2, "unbounded chunks are drawn: {stats:?}");
    }
    let (got, _) = replay_row_both_ways(&mut r, &row_camera(0.0, 0.0, 60.0));
    assert!(got.as_chunks::<4>().0.iter().any(|p| p != &got[..4]), "the unbounded middle quad is drawn");
}

/// Behaviour: draws that take their texture coordinates from the vertex position are culled like
/// any other when off the target, and replay the same pixels as a redraw.
/// Why: terrain shadows and lot decals are drawn that way, one state each. Their vertices keep the
/// draw's own modelview (the texture matrix reads the raw position), so they used to count as
/// unbounded and every one of them (tens of thousands in a city captured whole at the closest
/// zoom) was submitted on every replay, wherever the camera looked.
#[test]
fn replay_culls_draws_textured_from_their_position() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let all = [0, 1, 2, 3, 4];
    let (view, proj) = row_camera(0.0, 0.0, 260.0);
    r.begin_static_scene_capture_slot_with(0, view, StaticCaptureOptions { offscreen: true, ..Default::default() });
    draw_row_kinds(&mut r, &tex[0], &view, &proj, &[], &all);
    assert!(r.end_static_scene_capture(), "the row is retained");
    let cam = row_camera(0.0, 0.0, 60.0);
    let (got, stats) = replay_row_both_ways(&mut r, &cam);
    assert_eq!((stats.unbounded, stats.culled), (0, 4), "{stats:?}");
    let mut reference = renderer();
    clear(&mut reference);
    draw_row_kinds(&mut reference, &tex[0], &cam.0, &cam.1, &[], &all);
    let want = reference.read_target_pixels();
    assert!(want.as_chunks::<4>().0.iter().any(|p| p != &want[..4]), "the middle quad is on the target");
    assert_eq!(differing_pixels(&got, &want), 0, "culled replay against a redraw");
    let (_, none) = replay_row_both_ways(&mut r, &row_camera(0.0, 500.0, 60.0));
    assert_eq!((none.culled, none.gpu_draws), (5, 0), "{none:?}");
}

/// Panning, zooming and turning the replay camera over a scene captured whole draws what the
/// game draws from each camera, and exactly what the whole scene replayed draws, whatever is
/// skipped along the way (orthographic and perspective).
#[test]
fn culled_replay_matches_a_redraw_across_pans_and_zooms() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    capture_row(&mut r, &tex[0], &[]);
    let mut cams: Vec<(Mat4, Mat4)> = Vec::new();
    for cx in [-230.0f32, -150.0, -95.0, -10.0, 60.0, 111.0, 190.0] {
        for half in [15.0f32, 40.0, 120.0] {
            cams.push(row_camera(cx, 3.0, half));
        }
    }
    // Perspective, turned: the row runs off into the distance on one side and behind the eye on
    // the other.
    for (deg, x) in [(0.0f32, 0.0f32), (35.0, 50.0), (-70.0, -120.0), (85.0, 0.0)] {
        let view = mul(&mul(&translate(0.0, 0.0, -30.0), &rotate_y(deg)), &translate(-x, 0.0, 0.0));
        let (n, f, k) = (1.0f32, 1000.0f32, 0.5f32);
        let proj = [
            [n / k, 0.0, 0.0, 0.0],
            [0.0, n / k, 0.0, 0.0],
            [0.0, 0.0, -(f + n) / (f - n), -1.0],
            [0.0, 0.0, -2.0 * f * n / (f - n), 0.0],
        ];
        cams.push((view, proj));
    }
    let mut skipped = 0;
    for cam in &cams {
        let (got, stats) = replay_row_both_ways(&mut r, cam);
        skipped += stats.culled;
        let mut reference = renderer();
        clear(&mut reference);
        draw_row(&mut reference, &tex[0], &cam.0, &cam.1, &[]);
        let off = differing_pixels(&got, &reference.read_target_pixels());
        assert!(off <= (W * H / 100) as usize, "{off} pixels differ from a redraw ({stats:?})");
    }
    assert!(skipped > 0, "some camera skipped part of the row");
}

/// One square quad of a test scene: centre `at`, half side `half`, facing the camera (the xy plane) or lying on
/// the ground (`ground`: the xz plane), drawn as a `class` draw through `proj` (None: the camera's own).
#[derive(Clone, Copy)]
struct Quad {
    at: [f32; 3],
    half: f32,
    ground: bool,
    class: DrawClass,
    proj: Option<Mat4>,
}

impl Quad {
    fn facing(x: f32, y: f32, z: f32, half: f32) -> Self {
        Self { at: [x, y, z], half, ground: false, class: DrawClass::Building, proj: None }
    }

    fn ground(x: f32, z: f32, half: f32) -> Self {
        Self { at: [x, 0.0, z], half, ground: true, class: DrawClass::Building, proj: None }
    }
}

/// Draws `quads` with `tex`, each its own draw, depth-tested.
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_quads(r: &mut Renderer, tex: &Rc<RefCell<TextureSurface>>, view: &Mat4, proj: &Mat4, quads: &[Quad]) {
    for q in quads {
        let mut model = translate(q.at[0], q.at[1], q.at[2]);
        let mut scale = IDENTITY;
        scale[0][0] = q.half;
        scale[1][1] = q.half;
        scale[2][2] = q.half;
        model = mul(&model, &scale);
        if q.ground {
            // The xy plane turned onto the ground: (x, y, 0) to (x, 0, -y).
            model = mul(&model, &[[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 1.0, 0.0, 0.0], IDENTITY[3]]);
        }
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(q.proj.as_ref().unwrap_or(proj));
        st.modelview = flat(&mul(view, &model));
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = q.class;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].texture = Some(tex.clone());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(), indices: None });
    }
}

/// `quads` captured offscreen into `slot` from `cam`, the camera's projection known (depth offsets kept).
fn capture_quads(r: &mut Renderer, slot: u64, tex: &Rc<RefCell<TextureSurface>>, cam: &(Mat4, Mat4), quads: &[Quad]) {
    r.set_static_scene_projection(Some(cam.1));
    r.begin_static_scene_capture_slot_with(slot, cam.0, StaticCaptureOptions { offscreen: true, ..Default::default() });
    draw_quads(r, tex, &cam.0, &cam.1, quads);
    assert!(r.end_static_scene_capture_slot(), "the quads are retained");
    r.set_static_scene_projection(None);
}

/// Slot `slot` replayed from `cam` with and without culling: the two frames must be the same bytes. Answers the
/// culled frame and its stats.
#[track_caller]
fn replay_slot_both_ways(
    r: &mut Renderer,
    slot: u64,
    cam: &(Mat4, Mat4),
) -> (Vec<u8>, graphic::wgpu_driver::render::retained::StaticReplayStats) {
    r.set_static_scene_culling(false);
    clear(r);
    assert!(r.replay_static_scene_slot(slot, cam.0, cam.1));
    let whole = r.read_target_pixels();
    assert_eq!(r.static_scene_replay_stats().culled, 0, "culling off draws every chunk");
    r.set_static_scene_culling(true);
    clear(r);
    assert!(r.replay_static_scene_slot(slot, cam.0, cam.1));
    let culled = r.read_target_pixels();
    same(&culled, &whole, "culled replay against the whole-scene replay");
    (culled, r.static_scene_replay_stats())
}

/// `glFrustum(-k, k, -k, k, n, f)`.
fn perspective(k: f32, n: f32, f: f32) -> Mat4 {
    [
        [n / k, 0.0, 0.0, 0.0],
        [0.0, n / k, 0.0, 0.0],
        [0.0, 0.0, -(f + n) / (f - n), -1.0],
        [0.0, 0.0, -2.0 * f * n / (f - n), 0.0],
    ]
}

/// The RGBA bytes of pixel (`x`, `y`) of a frame read back.
fn pixel(frame: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y * W as usize + x) * 4;
    [frame[at], frame[at + 1], frame[at + 2], frame[at + 3]]
}

/// Behaviour: a perspective replay skips the chunks wholly past the far plane or wholly before the near plane,
/// and still draws exactly what the whole scene replayed draws. A chunk drawn with a depth offset is never
/// skipped for its depth: the offset can bring it back inside the depth range.
/// Why: port-only; with the 3D camera the far plane follows the horizon and most of a large city lies past it,
/// yet the four side planes alone kept every chunk out to the edge of the map.
#[test]
fn replay_culls_chunks_past_the_far_plane_and_before_the_near_plane() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let cam = (IDENTITY, perspective(0.5, 1.0, 120.0));
    // A lifted draw: every vertex 0.02 nearer in normalised depth, which brings it inside at 400 metres.
    let lifted = depth_offset(&cam.1, 0.02);
    let quads = [
        Quad::facing(0.0, 0.0, -20.0, 2.0),
        Quad::facing(-30.0, 0.0, -100.0, 5.0),
        Quad::facing(0.0, 0.0, -400.0, 20.0),
        Quad::facing(0.0, 0.0, -900.0, 20.0),
        Quad::facing(0.0, 0.0, -0.4, 0.05),
        Quad { proj: Some(lifted), ..Quad::facing(60.0, 0.0, -400.0, 20.0) },
    ];
    capture_quads(&mut r, 0, &tex[0], &cam, &quads);
    let (got, stats) = replay_slot_both_ways(&mut r, 0, &cam);
    assert_eq!((stats.chunks, stats.unbounded, stats.culled), (6, 0, 3), "{stats:?}");
    let clear_px = pixel(&got, 0, 0);
    assert_ne!(pixel(&got, 42, 32), clear_px, "the lifted quad past the far plane is drawn");
    let mut reference = renderer();
    clear(&mut reference);
    draw_quads(&mut reference, &tex[0], &cam.0, &cam.1, &quads);
    assert_eq!(differing_pixels(&got, &reference.read_target_pixels()), 0, "culled replay against a redraw");
}

/// A light matrix whose rays slant along x, so the front quad of [`draw_scene`] shades the part of the back quad
/// the camera sees.
const SLANTED_LIGHT: Mat4 = [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.05, 0.0, -0.01, 0.0], [0.0, 0.0, 0.5, 1.0]];

/// Behaviour: a replay whose casters the shadow map already holds (same scene, light matrix, camera, and no
/// clear since) skips its shadow pass and draws the same pixels. A new camera, a new light matrix, a new capture,
/// or a clear of the map in between (a light change and back, even when another draw did the clearing) draws the
/// casters again.
/// Why: port-only; every replay redrew all its casters into the map, up to ten full shadow passes a frame with the
/// endless horizon on, though the map already held them.
#[test]
fn replay_skips_the_shadow_pass_while_the_map_holds_its_casters() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = (view0(), frustum(0.5));
    r.install_mod_shaders(&ModShaderSpec { shadow: Some(SHADOW.into()), ..Default::default() }).unwrap();
    r.set_shadow_light_vp(Some(SLANTED_LIGHT));
    capture(&mut r, &tex, &view, &proj);
    let replay = |r: &mut Renderer, view: Mat4| {
        clear(r);
        r.submit();
        let _ = r.take_draw_stats();
        assert!(r.replay_static_scene(view, proj));
        let stats = r.take_draw_stats();
        (r.read_target_pixels(), stats.shadow_passes, stats.shadow_casters)
    };
    let (lit, passes, casters) = replay(&mut r, view);
    assert_eq!(passes, 1, "the first replay draws its casters");
    assert!(casters > 0);
    let (again, passes, casters) = replay(&mut r, view);
    assert_eq!((passes, casters), (0, 0), "the map holds them: no shadow pass");
    same(&again, &lit, "a replay without its shadow pass");

    // The shadow is on screen: without the map's casters the frame differs.
    r.set_shadow_light_vp(None);
    let (unshadowed, passes, _) = replay(&mut r, view);
    assert_eq!(passes, 0, "no light matrix: no shadow pass");
    assert!(differing_pixels(&unshadowed, &lit) > 0, "the slanted light shades the back quad");

    // A light change and back, the map cleared by plain draws in between: the casters are drawn again.
    r.set_shadow_light_vp(Some(SLANTED_LIGHT));
    let _ = replay(&mut r, view);
    r.set_shadow_light_vp(Some(LIGHT_ELSEWHERE));
    clear(&mut r);
    r.submit();
    r.set_shadow_light_vp(Some(SLANTED_LIGHT));
    clear(&mut r);
    r.submit();
    let (back, passes, _) = replay(&mut r, view);
    assert_eq!(passes, 1, "the map was cleared since: the casters are drawn again");
    same(&back, &lit, "the shadow is back");

    // Another camera draws them again (where they fall depends on it), then it skips again.
    let moved = mul(&translate(0.3, 0.0, 0.0), &view);
    assert_eq!(replay(&mut r, moved).1, 1, "another camera");
    assert_eq!(replay(&mut r, moved).1, 0, "the same camera again");
    // A new capture of the slot holds no casters in the map yet.
    capture(&mut r, &tex, &view, &proj);
    assert_eq!(replay(&mut r, view).1, 1, "a new capture");
    r.clear_mod_shaders();
}

/// A light matrix other than [`SLANTED_LIGHT`].
const LIGHT_ELSEWHERE: Mat4 =
    [[0.2, 0.0, 0.0, 0.0], [0.0, 0.2, 0.0, 0.0], [0.0, 0.0, -0.01, 0.0], [0.0, 0.0, 0.5, 1.0]];

/// An orthographic camera looking straight down at (`cx`, `cz`) on the ground, seeing `half` metres to each side.
fn top_down(cx: f32, cz: f32, half: f32) -> (Mat4, Mat4) {
    (look_at([cx, 500.0, cz], [cx, 0.0, cz], [0.0, 0.0, -1.0]), ortho(-half, half, -half, half, 1.0, 1000.0))
}

/// A 4 x 4 grid of 40 m ground quads, 128 m apart: four to each 256 m tile of the ground, drawn row by row so a
/// tile's chunks are not neighbours in the scene.
fn ground_grid() -> Vec<Quad> {
    let at = [32.0f32, 160.0, 288.0, 416.0];
    at.iter().flat_map(|&z| at.iter().map(move |&x| Quad::ground(x, z, 20.0))).collect()
}

/// Behaviour: a replay tests the 256 m tiles of its scene before their chunks: a tile wholly off the target skips
/// all its chunks at once, a tile wholly on it draws all of them untested, and only a tile cut by an edge tests
/// its chunks one by one. What is drawn is exactly what the chunk-by-chunk test draws.
/// Why: port-only; a replay tested every chunk of a city captured whole (hundreds of thousands at the closest
/// zoom) on every frame, wherever the camera looked.
#[test]
fn replay_tests_tiles_before_their_chunks() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let grid = ground_grid();
    capture_quads(&mut r, 0, &tex[0], &top_down(224.0, 224.0, 260.0), &grid);
    // Sees -4..196 on both axes: tile (0, 0) whole, the other three not at all.
    let cam = top_down(96.0, 96.0, 100.0);
    let (got, stats) = replay_slot_both_ways(&mut r, 0, &cam);
    assert_eq!((stats.tiles, stats.tiles_culled, stats.tiles_inside), (4, 3, 1), "{stats:?}");
    assert_eq!((stats.chunks, stats.culled, stats.gpu_draws), (16, 12, 2), "{stats:?}");
    let mut reference = renderer();
    clear(&mut reference);
    draw_quads(&mut reference, &tex[0], &cam.0, &cam.1, &grid);
    assert_eq!(differing_pixels(&got, &reference.read_target_pixels()), 0, "tile-culled replay against a redraw");
    // Sees 100..300: every tile is cut by an edge, and only the four quads at 160 and 288 are drawn.
    let cam = top_down(200.0, 200.0, 100.0);
    let (got, stats) = replay_slot_both_ways(&mut r, 0, &cam);
    assert_eq!((stats.tiles, stats.tiles_culled, stats.tiles_inside, stats.culled), (4, 0, 0, 12), "{stats:?}");
    let mut reference = renderer();
    clear(&mut reference);
    draw_quads(&mut reference, &tex[0], &cam.0, &cam.1, &grid);
    assert_eq!(differing_pixels(&got, &reference.read_target_pixels()), 0, "partly culled tiles against a redraw");
}

/// Behaviour: a scene answers which 256 m ground tiles it covers and whether it stands over a ground rectangle,
/// and dropping the scenes over a rectangle drops only those; a scene with a part the CPU cannot place stands
/// everywhere.
/// Why: port-only; the foundation for recapturing only what a change touches, so a building growing at speed 3
/// does not drop every zoom's and every region tile's scene.
#[test]
fn scene_tiles_answer_lookups_and_overlap_invalidation() {
    use graphic::wgpu_driver::render::retained::SceneTile;
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    capture_quads(&mut r, 1, &tex[0], &top_down(224.0, 224.0, 260.0), &ground_grid());
    let far = [Quad::ground(5000.0, 5000.0, 20.0)];
    capture_quads(&mut r, 2, &tex[0], &top_down(5000.0, 5000.0, 100.0), &far);
    let tile = |x, z| SceneTile { x, z };
    assert_eq!(r.static_scene_tiles(1), vec![tile(0, 0), tile(0, 1), tile(1, 0), tile(1, 1)]);
    assert_eq!(r.static_scene_tiles(2), vec![tile(19, 19)]);
    assert_eq!(SceneTile::of(-0.5, 256.0), tile(-1, 1));
    assert!(r.static_scene_tiles(3).is_empty(), "no scene in the slot");
    assert!(r.static_scene_slot_overlaps(1, [20.0, 20.0], [30.0, 30.0]));
    assert!(!r.static_scene_slot_overlaps(1, [1000.0, 1000.0], [1100.0, 1100.0]));
    assert!(!r.static_scene_slot_overlaps(1, [60.0, 60.0], [100.0, 100.0]), "between the quads of a tile");
    assert!(r.static_scene_slot_overlaps(2, [4990.0, 4990.0], [5010.0, 5010.0]));
    assert_eq!(r.invalidate_static_scene_overlapping([400.0, 400.0], [420.0, 420.0]), 1);
    assert!(!r.has_retained_static_scene_slot(1), "the grid stands there");
    assert!(r.has_retained_static_scene_slot(2), "the far quad does not");
    // A part the CPU cannot place may stand anywhere.
    let (view, proj) = row_camera(0.0, 0.0, 260.0);
    r.begin_static_scene_capture_slot_with(4, view, StaticCaptureOptions { offscreen: true, ..Default::default() });
    draw_row(&mut r, &tex[0], &view, &proj, &[2]);
    assert!(r.end_static_scene_capture_slot());
    assert!(r.static_scene_slot_overlaps(4, [9000.0, 9000.0], [9001.0, 9001.0]));
}

/// Behaviour: a replay's shadow pass skips the casters wholly outside the light's view, and the frame is the same
/// as with every caster drawn.
/// Why: port-only; the light's box covers the part of the city around the view, yet every caster of a scene
/// captured whole went through the shadow pass.
#[test]
fn replay_culls_shadow_casters_outside_the_light_view() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    r.install_mod_shaders(&ModShaderSpec { shadow: Some(SHADOW.into()), ..Default::default() }).unwrap();
    // Sees x in -20..20: the middle quad of the row only.
    let light: Mat4 = [[0.05, 0.0, 0.0, 0.0], [0.0, 0.05, 0.0, 0.0], [0.0, 0.0, -0.001, 0.0], [0.0, 0.0, 0.5, 1.0]];
    r.set_shadow_light_vp(Some(light));
    capture_row(&mut r, &tex[0], &[]);
    let cam = row_camera(0.0, 0.0, 260.0);
    let frame = |r: &mut Renderer, cull: bool| {
        r.set_static_scene_culling(cull);
        // A light change and back: the map is cleared, so the replay draws its casters.
        r.set_shadow_light_vp(None);
        r.set_shadow_light_vp(Some(light));
        clear(r);
        assert!(r.replay_static_scene(cam.0, cam.1));
        (r.read_target_pixels(), r.static_scene_replay_stats())
    };
    let (whole, all) = frame(&mut r, false);
    assert_eq!((all.casters_culled, all.shadow_skipped), (0, 0), "{all:?}");
    let (culled, stats) = frame(&mut r, true);
    assert_eq!(stats.casters_culled, 4, "{stats:?}");
    same(&culled, &whole, "casters outside the light's view cast nothing");
    r.clear_mod_shaders();
}

/// Behaviour: with a maximum distance set, a perspective replay skips the chunks wholly farther than it from the
/// eye; an orthographic replay, or none set, skips nothing for distance.
/// Why: port-only; past the distance where the horizon fog is total a chunk only adds the fog's colour, which the
/// host draws behind the scene anyway.
#[test]
fn max_distance_culls_only_perspective_chunks_beyond_it() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let cam = (IDENTITY, perspective(0.5, 1.0, 2000.0));
    let near = [Quad::facing(0.0, 0.0, -20.0, 2.0), Quad::facing(-30.0, 0.0, -100.0, 5.0)];
    let quads = [near[0], near[1], Quad::facing(0.0, 0.0, -400.0, 20.0), Quad::facing(100.0, 0.0, -900.0, 20.0)];
    capture_quads(&mut r, 0, &tex[0], &cam, &quads);
    let (_, none) = replay_slot_both_ways(&mut r, 0, &cam);
    assert_eq!(none.culled, 0, "{none:?}");
    r.set_static_scene_max_distance(Some(150.0));
    clear(&mut r);
    assert!(r.replay_static_scene(cam.0, cam.1));
    assert_eq!(r.static_scene_replay_stats().culled, 2, "the two quads past 150 m");
    let mut reference = renderer();
    clear(&mut reference);
    draw_quads(&mut reference, &tex[0], &cam.0, &cam.1, &near);
    assert_eq!(differing_pixels(&r.read_target_pixels(), &reference.read_target_pixels()), 0, "only the near quads");
    // Orthographic: no eye to measure from.
    let ortho_cam = (IDENTITY, ortho(-600.0, 600.0, -600.0, 600.0, 1.0, 2000.0));
    clear(&mut r);
    assert!(r.replay_static_scene(ortho_cam.0, ortho_cam.1));
    assert_eq!(r.static_scene_replay_stats().culled, 0);
    r.set_static_scene_max_distance(None);
}

/// Three single-quad scenes for [`batched_replay_draws_what_sequential_replays_draw`], each in its own slot.
fn capture_three_slots(r: &mut Renderer, tex: &[Rc<RefCell<TextureSurface>>; 2]) -> (Mat4, Mat4) {
    let cam = (view0(), frustum(0.5));
    let scenes = [
        (1, Quad::facing(-0.8, 0.0, 0.0, 1.0)),
        (2, Quad::facing(0.6, 0.3, -1.0, 1.0)),
        (3, Quad::facing(0.0, -0.5, 0.5, 0.6)),
    ];
    for (slot, q) in scenes {
        capture_quads(r, slot, &tex[usize::from(slot == 2)], &cam, &[q]);
    }
    cam
}

/// Behaviour: replaying several slots in one call draws exactly what replaying them one after another draws, with
/// one command submission however many slots; a slot without a scene answers false and the others still draw; a
/// slot named twice is drawn twice, each time from its own camera.
/// Why: port-only; the city and the seamless region's neighbour tiles are many replays a frame, each with its own
/// encoder, render passes and submission.
#[test]
fn batched_replay_draws_what_sequential_replays_draw() {
    use graphic::wgpu_driver::render::retained::StaticSlotReplay;
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let (view, proj) = capture_three_slots(&mut r, &tex);
    let moved = mul(&translate(0.4, 0.0, 0.0), &view);
    let at = |slot, view| StaticSlotReplay { slot, view, proj };
    let sequential = |r: &mut Renderer, replays: &[StaticSlotReplay]| {
        clear(r);
        for p in replays {
            let _ = r.replay_static_scene_slot(p.slot, p.view, p.proj);
        }
        r.read_target_pixels()
    };
    let batched = |r: &mut Renderer, replays: &[StaticSlotReplay]| {
        clear(r);
        r.submit();
        let _ = r.take_draw_stats();
        let drawn = r.replay_static_scene_slots(replays);
        (drawn, r.take_draw_stats().queue_submits, r.read_target_pixels())
    };
    let all = [at(1, view), at(2, view), at(3, view)];
    let want = sequential(&mut r, &all);
    let (drawn, submits, got) = batched(&mut r, &all);
    assert_eq!((drawn, submits), (vec![true; 3], 1), "one submission for three slots");
    same(&got, &want, "batched replay against one replay per slot");
    assert_eq!(r.static_scene_replay_stats().slots, 3);

    let gap = [at(1, view), at(99, view), at(3, moved)];
    let want = sequential(&mut r, &gap);
    let (drawn, _, got) = batched(&mut r, &gap);
    assert_eq!(drawn, vec![true, false, true], "an empty slot is skipped");
    same(&got, &want, "batched replay with an empty slot");

    let twice = [at(1, view), at(2, view), at(1, moved)];
    let want = sequential(&mut r, &twice);
    let (drawn, _, got) = batched(&mut r, &twice);
    assert_eq!(drawn, vec![true; 3]);
    same(&got, &want, "a slot replayed twice from two cameras");

    let det_mode = framework::clock::deterministic_on_this_thread(true);
    let drawn = r.replay_static_scene_slots(&all);
    drop(det_mode);
    assert_eq!(drawn, vec![false; 3], "deterministic runs never replay");
}

/// Behaviour: a batched replay draws every slot's casters in one shadow pass, and once the map holds them a batch
/// from the same camera skips the pass for every slot, drawing the same frame.
/// Why: port-only; the city and its neighbour tiles each ran a full shadow pass every frame.
#[test]
fn batched_replay_shares_one_shadow_pass_and_skips_it_when_the_map_holds_every_slot() {
    use graphic::wgpu_driver::render::retained::StaticSlotReplay;
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    r.install_mod_shaders(&ModShaderSpec { shadow: Some(SHADOW.into()), ..Default::default() }).unwrap();
    r.set_shadow_light_vp(Some(SLANTED_LIGHT));
    let (view, proj) = capture_three_slots(&mut r, &tex);
    let all = [1, 2, 3].map(|slot| StaticSlotReplay { slot, view, proj });
    let batch = |r: &mut Renderer| {
        clear(r);
        r.submit();
        let _ = r.take_draw_stats();
        assert_eq!(r.replay_static_scene_slots(&all), vec![true; 3]);
        (r.read_target_pixels(), r.take_draw_stats().shadow_passes, r.static_scene_replay_stats().shadow_skipped)
    };
    let (first, passes, skipped) = batch(&mut r);
    assert_eq!((passes, skipped), (1, 0), "one shadow pass for the three slots");
    let (second, passes, skipped) = batch(&mut r);
    assert_eq!((passes, skipped), (0, 3), "the map holds every slot's casters");
    same(&second, &first, "the batch without its shadow pass");
    r.clear_mod_shaders();
}

/// Behaviour: a neighbouring city drawn in its own local frame and captured into a region-tile slot from
/// `view * T(offset)` replays, in one batch next to the active city's slot, exactly where a redraw of its scene
/// moved by `offset` lands, from the capture camera and from a moved camera; the city slot is left untouched.
/// Why: port-only; the seamless region draws every neighbour with the same engine in its own metres and places it
/// with a world origin premultiplied into the view, so its retained scene must replay at that place.
#[test]
fn region_tile_slot_replays_at_its_world_offset_beside_the_city_slot() {
    use graphic::wgpu_driver::render::retained::{StaticSlotReplay, is_region_tile_slot, region_tile_slot_key};
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let proj = frustum(0.5);
    let offset = translate(1.4, 0.0, -1.5);
    let city_key = 0x0000_0300;
    let tile_key = region_tile_slot_key(7, 3, 0, false);
    assert!(is_region_tile_slot(tile_key) && !is_region_tile_slot(city_key));
    capture_slot(&mut r, city_key, &tex, &view0(), &proj);
    capture_slot(&mut r, tile_key, &tex, &mul(&view0(), &offset), &proj);
    assert_eq!(r.retained_static_scene_slots(), 2, "the tile has its own slot beside the city's");
    for view in [view0(), mul(&translate(-0.5, 0.2, -1.0), &rotate_y(-12.0))] {
        let mut reference = renderer();
        clear(&mut reference);
        draw_scene(&mut reference, &tex, &mul(&view, &offset), &proj);
        draw_scene(&mut reference, &tex, &view, &proj);
        let want = reference.read_target_pixels();
        clear(&mut r);
        let replays = [
            StaticSlotReplay { slot: tile_key, view: mul(&view, &offset), proj },
            StaticSlotReplay { slot: city_key, view, proj },
        ];
        assert_eq!(r.replay_static_scene_slots(&replays), vec![true, true]);
        let off = differing_pixels(&r.read_target_pixels(), &want);
        assert!(off <= (W * H / 100) as usize, "{off} pixels differ from the moved redraw");
    }
    r.invalidate_static_scene_slot(tile_key);
    assert!(r.has_retained_static_scene_slot(city_key), "dropping the tile keeps the city's scene");
}

/// An 8x8 checker like [`checker`] whose surface holds `mips` levels (only the first uploaded).
fn checker_with_levels(a: [u8; 4], b: [u8; 4], mips: u32) -> Rc<RefCell<TextureSurface>> {
    let pf =
        DdPixelFormat { flags: 0x41, bits: 32, r: 0xff_0000, g: 0xff00, b: 0xff, a: 0xff00_0000, ..Default::default() };
    let t = Rc::new(RefCell::new(TextureSurface::new(1, 8, 8, mips, pf)));
    {
        let mut s = t.borrow_mut();
        s.gl.mag_filter = tgl::NEAREST;
        s.gl.min_filter = tgl::NEAREST;
        s.gl.max_level = 0;
        s.gl.wrap_s = tgl::REPEAT;
        s.gl.wrap_t = tgl::REPEAT;
    }
    repaint(&t, a, b, 1);
    t
}

/// Paints `t` as a checker of `a` and `b` and marks `levels` of it uploaded (a new generation): the
/// renderer refreshes its GPU copy, and makes a new one when the level count changed.
fn repaint(t: &Rc<RefCell<TextureSurface>>, a: [u8; 4], b: [u8; 4], levels: u32) {
    let mut t = t.borrow_mut();
    for (i, px) in t.memory_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let [r, g, bl, al] = if (i % 8 + i / 8) % 2 == 0 { a } else { b };
        px.copy_from_slice(&[bl, g, r, al]);
    }
    t.uploaded_levels = levels;
    t.refresh_levels = levels;
    t.generation += 1;
}

/// [`draw_scene`]'s two quads and a third, smaller copy of the first, each drawn under its own scissor box
/// (the left half of the target, the whole target, the bottom half): the scene changes scissor between draws.
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_scissored_scene(r: &mut Renderer, tex: &[Rc<RefCell<TextureSurface>>; 2], view: &Mat4, proj: &Mat4) {
    let (w, h) = (W.cast_signed(), H.cast_signed());
    let small = {
        let mut s = translate(0.3, -0.4, 0.5);
        s[0][0] = 0.5;
        s[1][1] = 0.5;
        s
    };
    let draws = [
        (translate(-0.6, 0.0, 0.0), &tex[0], [0, 0, w / 2, h]),
        (mul(&translate(0.9, 0.3, -2.0), &rotate_y(25.0)), &tex[1], [0, 0, w, h]),
        (small, &tex[0], [0, 0, w, h / 2]),
    ];
    for (model, t, scissor) in draws {
        let mut st = GlState::new(w, h);
        st.projection = flat(proj);
        st.modelview = flat(&mul(view, &model));
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = DrawClass::Building;
        st.scissor_test = true;
        st.scissor = scissor;
        st.units[0].enabled = true;
        st.units[0].coord_array = true;
        st.units[0].coord_set = 0;
        st.units[0].texture = Some(t.clone());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(), indices: None });
    }
}

/// Clear, capture [`draw_scissored_scene`] into `slot` from `cam` while drawing it; the captured frame.
fn capture_scissored(
    r: &mut Renderer,
    slot: u64,
    tex: &[Rc<RefCell<TextureSurface>>; 2],
    cam: &(Mat4, Mat4),
) -> Vec<u8> {
    clear(r);
    r.begin_static_scene_capture_slot(slot, cam.0);
    draw_scissored_scene(r, tex, &cam.0, &cam.1);
    assert!(r.end_static_scene_capture_slot(), "the scissored scene is retained");
    r.read_target_pixels()
}

/// One replay of `slot` from `cam` after a clear: its frame and stats.
#[track_caller]
fn replay_once(
    r: &mut Renderer,
    slot: u64,
    cam: &(Mat4, Mat4),
) -> (Vec<u8>, graphic::wgpu_driver::render::retained::StaticReplayStats) {
    clear(r);
    assert!(r.replay_static_scene_slot(slot, cam.0, cam.1));
    (r.read_target_pixels(), r.static_scene_replay_stats())
}

/// Slot `slot` replayed from `cam` with its draws encoded one by one (bundles off), then twice from recorded draw
/// bundles: the bundled frames must be the direct frame's bytes. Answers the direct frame and the stats of the two
/// bundled replays.
#[track_caller]
fn replay_direct_then_bundled(
    r: &mut Renderer,
    slot: u64,
    cam: &(Mat4, Mat4),
) -> (
    Vec<u8>,
    graphic::wgpu_driver::render::retained::StaticReplayStats,
    graphic::wgpu_driver::render::retained::StaticReplayStats,
) {
    r.set_static_scene_bundles(false);
    let (direct, stats) = replay_once(r, slot, cam);
    assert_eq!(stats.bundled, 0, "bundles off: every draw encoded directly");
    r.set_static_scene_bundles(true);
    let (first, first_stats) = replay_once(r, slot, cam);
    same(&first, &direct, "the first replay with bundles on against the direct replay");
    let (second, second_stats) = replay_once(r, slot, cam);
    same(&second, &direct, "the bundled replay against the direct replay");
    assert_eq!(second_stats.bundled, 1, "the same draws twice in a row are drawn from bundles: {second_stats:?}");
    (direct, first_stats, second_stats)
}

/// Behaviour: a replay from the camera of the scene's last replay (same camera, projection, culling and distance
/// limit) reuses that replay's culled draws without testing a tile, and leaves the replay camera block the GPU
/// holds alone; another camera tests and writes again. The frames are the same bytes either way.
/// Why: port-only; a still camera re-tested every tile and re-uploaded the same camera block for every resident
/// scene each frame.
#[test]
fn replay_reuses_its_culling_and_camera_block_while_the_camera_stands_still() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let cam = (view0(), frustum(0.5));
    let captured = capture(&mut r, &tex, &cam.0, &cam.1);
    let (first, stats) = replay_once(&mut r, 0, &cam);
    same(&first, &captured, "the first replay");
    assert_eq!((stats.cull_reused, stats.camera_writes), (0, 1), "the first replay culls and writes: {stats:?}");
    for _ in 0..2 {
        let (again, again_stats) = replay_once(&mut r, 0, &cam);
        same(&again, &captured, "a replay reusing its culling and camera block");
        assert_eq!((again_stats.cull_reused, again_stats.camera_writes), (1, 0), "{again_stats:?}");
        assert_eq!(
            (again_stats.chunks, again_stats.culled, again_stats.gpu_draws, again_stats.tiles),
            (stats.chunks, stats.culled, stats.gpu_draws, stats.tiles),
            "reused culling reports what the culling found"
        );
    }
    let moved = (mul(&translate(0.3, 0.0, 0.0), &cam.0), cam.1);
    let (_, stats) = replay_once(&mut r, 0, &moved);
    assert_eq!((stats.cull_reused, stats.camera_writes), (0, 1), "another camera: {stats:?}");
    r.set_static_scene_culling(false);
    let (_, stats) = replay_once(&mut r, 0, &moved);
    assert_eq!(stats.cull_reused, 0, "culling switched off is a new test");
    r.set_static_scene_culling(true);
    r.set_static_scene_max_distance(Some(50.0));
    let (_, stats) = replay_once(&mut r, 0, &moved);
    assert_eq!(stats.cull_reused, 0, "a new distance limit is a new test");
    r.set_static_scene_max_distance(None);
}

/// Behaviour: once a scene replays the same draws twice in a row, its draws are recorded into one draw bundle per
/// run of draws under one scissor box and the bundles are replayed instead of encoding every draw; the frame is the
/// direct replay's bytes, from the capture camera, from a camera moved while every draw stays (the bundles are kept)
/// and from a camera that culls part of the scene (the bundles are recorded again).
/// Why: port-only; a still city re-encoded and re-validated tens of thousands of draws every frame.
#[test]
fn bundled_replay_draws_the_direct_replays_bytes_across_scissors_and_cameras() {
    let _s = serial();
    let mut r = renderer();
    let tex = textures();
    let cam = (view0(), frustum(0.5));
    let captured = capture_scissored(&mut r, 0, &tex, &cam);
    let (direct, _, stats) = replay_direct_then_bundled(&mut r, 0, &cam);
    same(&direct, &captured, "the direct replay from the capture camera");
    assert!(stats.gpu_draws >= 3, "three scissor boxes, three draws at least: {stats:?}");
    assert_eq!(stats.bundle_records, 0, "the bundles were recorded by the replay before: {stats:?}");

    // A small pan keeps every draw: the bundles stay, the camera block moves the scene.
    let panned = (mul(&translate(0.05, 0.02, 0.0), &cam.0), cam.1);
    r.set_static_scene_bundles(false);
    let (want, _) = replay_once(&mut r, 0, &panned);
    r.set_static_scene_bundles(true);
    let (got, stats) = replay_once(&mut r, 0, &panned);
    assert_eq!((stats.cull_reused, stats.bundled, stats.bundle_records), (1, 1, 0), "{stats:?}");
    let (got2, stats) = replay_once(&mut r, 0, &(mul(&translate(-0.04, 0.0, 0.0), &cam.0), cam.1));
    assert_eq!(
        (stats.cull_reused, stats.bundled, stats.bundle_records),
        (0, 1, 0),
        "same draws, new camera: {stats:?}"
    );
    same(&got, &want, "a bundled replay from a panned camera");
    assert!(differing_pixels(&got2, &got) > 0, "the camera moved the bundled scene");

    // A camera that culls part of the scene draws other draws: recorded again once they repeat.
    let culling = (mul(&translate(-4.0, 0.0, 0.0), &cam.0), cam.1);
    let (_, stats) = replay_once(&mut r, 0, &culling);
    assert!(stats.culled > 0, "the camera culls part of the scene: {stats:?}");
    assert_eq!(stats.bundled, 0, "new draws are encoded directly first: {stats:?}");
    let (_, _, stats) = replay_direct_then_bundled(&mut r, 0, &culling);
    assert!(stats.culled > 0);
}

/// Behaviour: a bundled replay keeps drawing the direct replay's bytes with mod shaders (the frame group of the
/// modded pipelines, the shadow pass), next to other scenes encoded directly in the same batch, and after a texture
/// the scene samples gets a new GPU copy (its bundles are recorded again with the new copy, not the old one).
/// Why: port-only; draw bundles hold the bind groups they were recorded with, so a stale bundle would draw a texture
/// the scene no longer samples.
#[test]
fn bundled_replay_follows_mod_shaders_batches_and_new_texture_copies() {
    use graphic::wgpu_driver::render::retained::StaticSlotReplay;
    let _s = serial();
    let mut r = renderer();
    let tex = [checker_with_levels([255, 40, 40, 255], [40, 40, 255, 255], 2), textures()[1].clone()];
    let cam = (view0(), frustum(0.5));

    // Mod shaders: modded pipelines bind the frame group; the shadow pass runs before the bundles.
    r.install_mod_shaders(&ModShaderSpec { lighting: Some(LIGHTING.into()), ..Default::default() }).unwrap();
    let lit = capture_scissored(&mut r, 0, &tex, &cam);
    let (direct, _, _) = replay_direct_then_bundled(&mut r, 0, &cam);
    same(&direct, &lit, "a modded bundled replay");
    r.install_mod_shaders(&ModShaderSpec { shadow: Some(SHADOW.into()), ..Default::default() }).unwrap();
    r.set_shadow_light_vp(Some(SLANTED_LIGHT));
    let shadowed = capture_scissored(&mut r, 0, &tex, &cam);
    let (direct, _, _) = replay_direct_then_bundled(&mut r, 0, &cam);
    same(&direct, &shadowed, "a shadowed bundled replay");
    r.clear_mod_shaders();

    // A batch: slot 0 bundled, then slot 5 encoded directly after it (bundles reset the pass's bindings).
    capture_scissored(&mut r, 0, &tex, &cam);
    let other = (mul(&translate(0.2, 0.1, -1.0), &cam.0), cam.1);
    capture_slot(&mut r, 5, &tex, &other.0, &other.1);
    let _ = replay_direct_then_bundled(&mut r, 0, &cam);
    let batch = [
        StaticSlotReplay { slot: 0, view: cam.0, proj: cam.1 },
        StaticSlotReplay { slot: 5, view: cam.0, proj: cam.1 },
    ];
    let replay_batch = |r: &mut Renderer| {
        clear(r);
        assert_eq!(r.replay_static_scene_slots(&batch), vec![true, true]);
        (r.read_target_pixels(), r.static_scene_replay_stats())
    };
    r.set_static_scene_bundles(false);
    let (want, _) = replay_batch(&mut r);
    r.set_static_scene_bundles(true);
    r.invalidate_static_scene_slot(5);
    capture_slot(&mut r, 5, &tex, &other.0, &other.1);
    let (got, stats) = replay_batch(&mut r);
    assert_eq!(stats.bundled, 1, "slot 0 bundled, slot 5 new: {stats:?}");
    same(&got, &want, "a bundled scene then a direct one in one batch");

    // A new GPU copy of a sampled texture (another level count): the bundles are recorded again with it.
    let before = replay_once(&mut r, 0, &cam).0;
    repaint(&tex[0], [250, 200, 20, 255], [20, 120, 20, 255], 2);
    // A plain draw sampling the surface brings its GPU copy up to date: a new copy, for the new level count.
    clear(&mut r);
    draw_scene(&mut r, &tex, &cam.0, &cam.1);
    RenderSink::present(&mut r);
    assert!(r.has_retained_static_scene_slot(0), "the surface lives on: the scene stays");
    r.set_static_scene_bundles(false);
    let (want, _) = replay_once(&mut r, 0, &cam);
    r.set_static_scene_bundles(true);
    let (got, stats) = replay_once(&mut r, 0, &cam);
    assert_eq!((stats.bundled, stats.bundle_records), (1, 1), "the bundles are recorded again: {stats:?}");
    same(&got, &want, "a bundled replay after a new texture copy");
    assert!(differing_pixels(&got, &before) > 0, "the new texture shows");
}

/// `count` textured quads, each sampling its own pair of `tex` (unit 0: `tex[i / n]`, unit 1: `tex[i % n]` for the
/// `i`-th pair from `first`), so every quad has a texture bind group of its own.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_texture_pairs(
    r: &mut Renderer,
    tex: &[Rc<RefCell<TextureSurface>>],
    first: usize,
    count: usize,
    cam: &(Mat4, Mat4),
) {
    let n = tex.len();
    for i in first..first + count {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(&cam.1);
        let x = (i % 64).to_f32_lossy() / 32.0 - 1.0;
        st.modelview = flat(&mul(&cam.0, &translate(x, 0.0, -(i / 64).to_f32_lossy() * 0.01)));
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        st.draw_class = DrawClass::Building;
        for (u, t) in [&tex[i / n % n], &tex[i % n]].into_iter().enumerate() {
            st.units[u].enabled = true;
            st.units[u].coord_array = true;
            st.units[u].coord_set = 0;
            st.units[u].texture = Some(t.clone());
        }
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(), indices: None });
    }
}

/// Behaviour: a resident scene drawing 4000 distinct texture bind groups, replayed every frame next to a live batch
/// of 200 more, keeps its draw bundles: past the first frames no replay records them again, the live groups stay
/// cached, and groups no scene or recent frame uses are still dropped once the cache grows past its cap.
/// Why: the bind group cache was cleared whole past 4096 entries, which dropped every replay's bindings: on a dense
/// city each frame's live submit cleared it, and each replay rebuilt thousands of bind groups and re-recorded every
/// bundle.
#[test]
fn a_dense_scene_keeps_its_bundles_next_to_live_draws_past_the_bind_group_cap() {
    let _s = serial();
    let mut r = renderer();
    // 96 textures: 9216 distinct pairs, more than every draw below asks for, so no key repeats.
    let tex: Vec<_> = (0..96u8).map(|i| checker([i.wrapping_mul(3), 40, 200, 255], [30, i, 30, 255])).collect();
    let cam = (view0(), frustum(0.5));
    clear(&mut r);
    r.begin_static_scene_capture_slot(0, cam.0);
    draw_texture_pairs(&mut r, &tex, 0, 4000, &cam);
    assert!(r.end_static_scene_capture_slot(), "the dense scene is retained");
    let (_, _, stats) = replay_direct_then_bundled(&mut r, 0, &cam);
    assert_eq!(stats.bundle_records, 0, "{stats:?}");
    for frame in 0..4 {
        clear(&mut r);
        draw_texture_pairs(&mut r, &tex, 4000, 200, &cam);
        assert!(r.replay_static_scene_slot(0, cam.0, cam.1));
        let stats = r.static_scene_replay_stats();
        RenderSink::present(&mut r);
        if frame > 0 {
            assert_eq!((stats.bundled, stats.bundle_records), (1, 0), "frame {frame}: bundles kept: {stats:?}");
        }
    }
    assert!(r.texture_group_count() >= 4200, "the scene's and the live groups stay cached");
    // Live groups of other textures, frame after frame: the ones no scene and no recent frame uses are dropped.
    for frame in 0..12 {
        clear(&mut r);
        draw_texture_pairs(&mut r, &tex, 4200 + frame * 400, 400, &cam);
        RenderSink::present(&mut r);
    }
    assert!(r.texture_group_count() < 4000 + 12 * 400, "stale live groups dropped: {}", r.texture_group_count());
    let (_, stats) = replay_once(&mut r, 0, &cam);
    assert_eq!(stats.bundle_records, 0, "the scene's groups were never dropped: {stats:?}");
}
