//! This file exists only in Avenue, for the built-in depth relief stage (`wgpu_driver::depth_ao`: half-resolution
//! contact AO and one fused post pass) and the driver wiring of the batched retained replay. Neither has an original
//! counterpart: the graphics driver below the driver interface is modern Rust (docs/ARCHITECTURE.md "Where 1:1
//! applies"). The stage only changes what leaves the renderer for the window, never the back buffer the game reads,
//! and never runs in deterministic runs or readback scopes.

use std::sync::Arc;

use graphic::wgpu_driver::depth_ao::{
    DEFAULT_AO_RADIUS_M, DEPTH_AO_HALF_WGSL, DEPTH_RELIEF_COMPOSITE_WGSL, DepthReliefParams, MAX_AO_RADIUS_M,
    half_size, validate_relief_wgsl,
};
use graphic::wgpu_driver::gl_state::{DrawCall, GlState, gl};
use graphic::wgpu_driver::mac_device::RenderSink;
use graphic::wgpu_driver::render::Renderer;
use graphic::wgpu_driver::vertex::CanonicalVertex;
use graphic::wgpu_driver::{FrameBlock, FrontDriver, NullDriver, RenderBackend, StaticSlotReplay, WgpuDriver};

const W: u32 = 160;
const H: u32 = 120;
const SKY: [f32; 4] = [0.4, 0.6, 0.9, 1.0];
const GROUND: [u8; 4] = [128, 128, 128, 255];

/// Column-major 4x4 (`m[column][row]`), as GL and WGSL read it.
type Mat4 = [[f32; 4]; 4];

fn renderer() -> Renderer {
    Renderer::new_headless(W, H).expect("a wgpu adapter")
}

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn transform(m: &Mat4, p: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|r| (0..4).map(|c| m[c][r] * p[c]).sum())
}

/// The inverse of `m` (Gauss-Jordan in f64); panics on a singular matrix.
fn invert(m: &Mat4) -> Mat4 {
    let mut a: [[f64; 8]; 4] = std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            if c < 4 {
                f64::from(m[c][r])
            } else if c - 4 == r {
                1.0
            } else {
                0.0
            }
        })
    });
    for col in 0..4 {
        let pivot = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs())).unwrap();
        a.swap(col, pivot);
        let p = a[col][col];
        assert!(p.abs() > 1e-12, "singular");
        for v in &mut a[col] {
            *v /= p;
        }
        for r in 0..4 {
            if r != col {
                let k = a[r][col];
                let row = a[col];
                for (v, s) in a[r].iter_mut().zip(row) {
                    *v -= k * s;
                }
            }
        }
    }
    #[allow(clippy::cast_possible_truncation)]
    std::array::from_fn(|c| std::array::from_fn(|r| a[r][c + 4] as f32))
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// gluLookAt.
fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> Mat4 {
    let f = normalize(sub(target, eye));
    let s = normalize(cross(f, up));
    let u = cross(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
    ]
}

/// gluPerspective.
fn perspective(fovy_deg: f32, aspect: f32, n: f32, f: f32) -> Mat4 {
    let t = 1.0 / (fovy_deg.to_radians() / 2.0).tan();
    [
        [t / aspect, 0.0, 0.0, 0.0],
        [0.0, t, 0.0, 0.0],
        [0.0, 0.0, (f + n) / (n - f), -1.0],
        [0.0, 0.0, 2.0 * f * n / (n - f), 0.0],
    ]
}

/// glOrtho.
fn ortho(half_w: f32, half_h: f32, n: f32, f: f32) -> Mat4 {
    [
        [1.0 / half_w, 0.0, 0.0, 0.0],
        [0.0, 1.0 / half_h, 0.0, 0.0],
        [0.0, 0.0, -2.0 / (f - n), 0.0],
        [0.0, 0.0, -(f + n) / (f - n), 1.0],
    ]
}

fn flat(m: &Mat4) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4])
}

/// A camera looking down at the scene at about 31 degrees, as the city view does.
struct Camera {
    view: Mat4,
    proj: Mat4,
}

impl Camera {
    fn perspective() -> Self {
        let aspect = W as f32 / H as f32;
        Self {
            view: look_at([0.0, 12.0, 20.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            proj: perspective(45.0, aspect, 1.0, 300.0),
        }
    }

    fn orthographic() -> Self {
        let aspect = W as f32 / H as f32;
        Self {
            view: look_at([0.0, 60.0, 100.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            proj: ortho(14.0, 14.0 / aspect, 1.0, 400.0),
        }
    }

    /// What the host writes into the frame block for this camera.
    fn frame(&self) -> FrameBlock {
        FrameBlock {
            view: self.view,
            inv_view: invert(&self.view),
            proj: self.proj,
            inv_proj: invert(&self.proj),
            ..FrameBlock::default()
        }
    }

    /// The target pixel (column, row from the top) world point `p` lands on.
    fn pixel(&self, p: [f32; 3]) -> (u32, u32) {
        let c = transform(&mul(&self.proj, &self.view), [p[0], p[1], p[2], 1.0]);
        let (x, y) = (c[0] / c[3], c[1] / c[3]);
        let px = ((x + 1.0) * 0.5 * W as f32).floor();
        let py = ((1.0 - y) * 0.5 * H as f32).floor();
        assert!(px >= 0.0 && py >= 0.0 && px < W as f32 && py < H as f32, "{p:?} is off the target");
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        (px as u32, py as u32)
    }
}

/// A quad of world-space corners, one colour.
fn quad(corners: [[f32; 3]; 4], rgba: [u8; 4]) -> Vec<CanonicalVertex> {
    corners
        .map(|[x, y, z]| CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), u32::from_le_bytes(rgba), 0, 0, 0, 0]))
        .to_vec()
}

/// The scene: a ground plane, a wall standing on it (x -6..1, 8 m high, facing the camera at z = -2) and a panel
/// floating 5 m above the ground off to the side (x 3..6, z = 6), over a sky-coloured clear at the far plane.
// `DrawCall::state` is an `Arc` of the GL state, which holds `Rc` textures: single-threaded by design.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_scene(r: &mut Renderer, cam: &Camera) {
    let clear = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &clear, Some(SKY), Some(1.0));
    let quads = [
        quad([[-40.0, 0.0, 40.0], [40.0, 0.0, 40.0], [40.0, 0.0, -40.0], [-40.0, 0.0, -40.0]], GROUND),
        quad([[-6.0, 0.0, -2.0], [1.0, 0.0, -2.0], [1.0, 8.0, -2.0], [-6.0, 8.0, -2.0]], [150, 140, 130, 255]),
        quad([[3.0, 5.0, 6.0], [6.0, 5.0, 6.0], [6.0, 8.0, 6.0], [3.0, 8.0, 6.0]], [90, 110, 130, 255]),
    ];
    for vertices in quads {
        let mut st = GlState::new(W.cast_signed(), H.cast_signed());
        st.projection = flat(&cam.proj);
        st.modelview = flat(&cam.view);
        st.depth_test = true;
        st.depth_mask = true;
        st.depth_func = gl::LEQUAL;
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices, indices: None });
    }
}

/// The scene drawn, then (presented, back buffer) pixels.
fn frame(r: &mut Renderer, cam: &Camera) -> (Vec<u8>, Vec<u8>) {
    draw_scene(r, cam);
    let presented = r.read_presented_pixels();
    (presented, r.read_target_pixels())
}

fn px(img: &[u8], (x, y): (u32, u32)) -> [u8; 4] {
    let at = ((y * W + x) * 4) as usize;
    [img[at], img[at + 1], img[at + 2], img[at + 3]]
}

/// How much darker the red channel of `after` is than `before` at `p` (negative: brighter).
fn darkening(before: &[u8], after: &[u8], p: (u32, u32)) -> i32 {
    i32::from(px(before, p)[0]) - i32::from(px(after, p)[0])
}

#[track_caller]
fn same(a: &[u8], b: &[u8], what: &str) {
    let diff = a.iter().zip(b).filter(|(x, y)| x != y).count();
    assert!(a.len() == b.len() && diff == 0, "{what}: {diff} bytes differ");
}

fn ao_only(radius: f32) -> DepthReliefParams {
    DepthReliefParams { ao_strength: 1.0, ao_radius_m: radius, ..Default::default() }
}

/// Behaviour: both relief modules pass naga's full validation, with the entry points the pipelines use. Why:
/// port-only; a broken built-in shader must fail in the tests, not on a player's GPU.
#[test]
fn relief_wgsl_validates_with_naga() {
    for (name, src, entries) in [
        ("AO", DEPTH_AO_HALF_WGSL, ["fn vs_relief", "fn fs_ao"]),
        ("composite", DEPTH_RELIEF_COMPOSITE_WGSL, ["fn vs_relief", "fn fs_composite"]),
    ] {
        validate_relief_wgsl(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        for e in entries {
            assert!(src.contains(e), "{name} lacks {e}");
        }
    }
    assert!(validate_relief_wgsl("fn broken( {").is_err(), "a parse error is reported");
}

/// Behaviour: the default settings are inactive, and out-of-range or NaN inputs are held in range. Why: port-only;
/// the stage is opt-in, and a settings file or a mod can hand in anything.
#[test]
fn default_is_inactive_and_inputs_are_clamped() {
    let d = DepthReliefParams::default();
    assert!(!d.is_active() && !d.ao_active());
    let p = DepthReliefParams {
        ao_strength: 3.0,
        ao_radius_m: 1.0e9,
        filmic_strength: f32::NAN,
        cas_strength: -1.0,
        aerial_strength: 0.25,
    }
    .sanitized();
    assert_eq!((p.ao_strength, p.ao_radius_m, p.filmic_strength, p.cas_strength), (1.0, MAX_AO_RADIUS_M, 0.0, 0.0));
    assert_eq!(p.aerial_strength, 0.25);
    assert_eq!(ao_only(f32::NAN).effective_ao_radius(), DEFAULT_AO_RADIUS_M);
    assert_eq!(half_size(W, H), (W / 2, H / 2));
}

/// Behaviour: the null driver keeps the relief settings (sanitized) and the replay distance as last set, and
/// answers a batched replay with one false per slot (it has no scene to draw). Why: port-only; the headless kernel
/// takes the same calls as the game's driver.
#[test]
fn null_driver_round_trips_the_new_calls() {
    let d = NullDriver::new_null_ready(64, 48);
    assert_eq!(d.depth_relief_params(), DepthReliefParams::default());
    let p = DepthReliefParams { ao_strength: 0.6, ao_radius_m: 5.0, filmic_strength: 9.0, ..Default::default() };
    d.set_depth_relief_params(p);
    assert_eq!(d.depth_relief_params(), p.sanitized());
    d.set_depth_relief_params(DepthReliefParams::default());
    assert!(!d.depth_relief_params().is_active());

    assert_eq!(d.static_scene_max_distance(), None);
    d.set_static_scene_max_distance(Some(1500.0));
    assert_eq!(d.static_scene_max_distance(), Some(1500.0));
    for bad in [f32::NAN, 0.0, -4.0, f32::INFINITY] {
        d.set_static_scene_max_distance(Some(bad));
        assert_eq!(d.static_scene_max_distance(), None, "{bad}");
    }

    let slots = [1u64, 2, 1].map(|slot| StaticSlotReplay { slot, view: [[0.0; 4]; 4], proj: [[0.0; 4]; 4] });
    assert_eq!(d.replay_static_scene_slots(&slots), vec![false; 3]);
    assert!(d.replay_static_scene_slots(&[]).is_empty());
}

/// The relief settings the front end's renderer holds; `None` when it runs on its own thread
/// (`AVENUE_RENDER_THREAD=1`), where the render thread's own test covers them.
fn inline_relief(d: &FrontDriver) -> Option<DepthReliefParams> {
    d.with_state(|g| match &g.dev.sink {
        RenderBackend::Inline(r) => Some(r.depth_relief_params()),
        RenderBackend::Threaded(_) => None,
    })
}

/// Behaviour: the game's driver and the front end's driver hand the relief settings and the replay distance to
/// their renderer, and a batched replay of slots no scene holds answers false for each, in order. Why: port-only;
/// the batched replay and the relief stage are reached through the driver.
#[test]
fn drivers_forward_relief_distance_and_batched_replay() {
    let p = DepthReliefParams { ao_strength: 0.4, cas_strength: 3.0, ..Default::default() };
    let slots = [7u64, 8].map(|slot| StaticSlotReplay { slot, view: [[0.0; 4]; 4], proj: [[0.0; 4]; 4] });

    let d = WgpuDriver::<graphic::wgpu_driver::render::Renderer>::new_headless_ready(64, 48).expect("a wgpu adapter");
    d.set_depth_relief_params(p);
    assert_eq!(d.depth_relief_params(), p.sanitized());
    assert_eq!(d.with_state(|g| g.dev.sink.depth_relief_params()), p.sanitized());
    d.set_static_scene_max_distance(Some(2000.0));
    assert_eq!(d.static_scene_max_distance(), Some(2000.0));
    assert_eq!(d.replay_static_scene_slots(&slots), vec![false, false]);
    assert!(d.replay_static_scene_slots(&[]).is_empty());
    d.set_depth_relief_params(DepthReliefParams::default());
    assert!(!d.with_state(|g| g.dev.sink.depth_relief_params()).is_active());

    let f = FrontDriver::new_backend_headless_display_ready(vec![(64, 48, 32)], (64, 48)).expect("a wgpu adapter");
    f.set_depth_relief_params(p);
    assert_eq!(f.depth_relief_params(), p.sanitized());
    if let Some(held) = inline_relief(&f) {
        assert_eq!(held, p.sanitized());
    }
    f.set_static_scene_max_distance(Some(-1.0));
    assert_eq!(f.static_scene_max_distance(), None);
    assert_eq!(f.replay_static_scene_slots(&slots), vec![false, false]);
    f.set_depth_relief_params(DepthReliefParams::default());
    assert!(inline_relief(&f).is_none_or(|held| !held.is_active()));
}

/// Behaviour: with the default settings nothing changes: what leaves the renderer is the back buffer byte for
/// byte, and the stage holds no texture; turning it on and off again leaves the same bytes and frees its textures.
/// Why: port-only; the stage must be completely off (zero cost, zero pixels) unless asked for.
#[test]
fn off_by_default_and_off_again_is_pixel_identical() {
    let cam = Camera::perspective();
    let mut r = renderer();
    r.set_frame_block(cam.frame());
    let (presented, back) = frame(&mut r, &cam);
    same(&presented, &back, "default settings");
    assert_eq!((r.depth_relief_half_size(), r.depth_relief_output_size()), (None, None));

    r.set_depth_relief_params(DepthReliefParams { ao_strength: 1.0, filmic_strength: 1.0, ..Default::default() });
    let (graded, _) = frame(&mut r, &cam);
    assert_ne!(graded, back, "the stage ran");
    assert!(r.depth_relief_half_size().is_some() && r.depth_relief_output_size().is_some());

    r.set_depth_relief_params(DepthReliefParams::default());
    assert_eq!((r.depth_relief_half_size(), r.depth_relief_output_size()), (None, None));
    let (again, back_again) = frame(&mut r, &cam);
    same(&again, &back, "after turning it off");
    same(&back_again, &back, "back buffer");
}

/// Behaviour: the stage never runs in deterministic runs or inside a readback scope, and never touches the back
/// buffer the game reads. Why: port-only; `scenarios -- diff` and the game's readbacks (thumbnails, snapshots) must
/// see the base pipeline's pixels.
#[test]
fn never_in_deterministic_runs_readback_scopes_or_the_back_buffer() {
    let cam = Camera::perspective();
    let mut r = renderer();
    r.set_frame_block(cam.frame());
    let (_, base) = frame(&mut r, &cam);
    r.set_depth_relief_params(DepthReliefParams {
        ao_strength: 1.0,
        filmic_strength: 1.0,
        cas_strength: 1.0,
        aerial_strength: 1.0,
        ..Default::default()
    });
    let (graded, back) = frame(&mut r, &cam);
    assert_ne!(graded, base);
    same(&back, &base, "back buffer under the stage");
    {
        let _det = framework::clock::deterministic_on_this_thread(true);
        let (presented, back) = frame(&mut r, &cam);
        same(&presented, &base, "presented in a deterministic run");
        same(&back, &base, "back buffer in a deterministic run");
    }
    r.begin_readback_scale1();
    let (presented, _) = frame(&mut r, &cam);
    r.end_readback_scale1();
    same(&presented, &base, "presented inside a readback scope");
    let (after, _) = frame(&mut r, &cam);
    same(&after, &graded, "back on after the scope");
}

/// Behaviour: the contact AO darkens the ground at the foot of a wall, gives the wall's own face at most a small
/// share, leaves open ground, the wall high above the ground, the sky, and the ground just beside the silhouette of
/// a panel floating far in front of it exactly as they were, in a perspective and an orthographic view. Why:
/// port-only; contact shadows must ground the buildings without darkening their pre-rendered facades twice or
/// drawing halos around silhouettes.
#[test]
fn contact_ao_grounds_walls_without_halos() {
    for (name, cam) in [("perspective", Camera::perspective()), ("orthographic", Camera::orthographic())] {
        let mut r = renderer();
        r.set_frame_block(cam.frame());
        let (base, _) = frame(&mut r, &cam);
        r.set_depth_relief_params(ao_only(3.0));
        let (ao, back) = frame(&mut r, &cam);
        same(&back, &base, "back buffer");

        let near_base = cam.pixel([-2.5, 0.0, -1.6]);
        let open = cam.pixel([-2.5, 0.0, 6.0]);
        let wall_high = cam.pixel([-2.5, 6.5, -2.0]);
        let wall_foot = cam.pixel([-2.5, 0.4, -2.0]);
        assert_eq!(px(&base, near_base), GROUND, "{name}: the probe is on the ground");
        assert_eq!(px(&base, open), GROUND, "{name}: the open probe is on the ground");

        let contact = darkening(&base, &ao, near_base);
        assert!(contact >= 8, "{name}: the foot of the wall is darker ({contact})");
        assert_eq!(darkening(&base, &ao, open), 0, "{name}: open ground is untouched");
        assert_eq!(darkening(&base, &ao, wall_high), 0, "{name}: the wall far above the ground is untouched");
        let facade = darkening(&base, &ao, wall_foot);
        assert!(facade >= 0 && 2 * facade <= contact, "{name}: the facade keeps a small share ({facade} vs {contact})");

        // The ground seen just below the floating panel lies far behind it: no halo.
        let (hx, hy) = cam.pixel([4.5, 5.0, 6.0]);
        let halo = (hx, hy + 3);
        assert_eq!(px(&base, halo), GROUND, "{name}: the halo probe is on the ground");
        assert_eq!(darkening(&base, &ao, halo), 0, "{name}: no halo under the floating panel");

        // Every sky pixel is untouched (only the perspective view reaches past the ground to the horizon).
        let sky = base.as_chunks::<4>().0.iter().zip(ao.as_chunks::<4>().0).filter(|(b, _)| b[2] > 200);
        let mut n = 0;
        for (b, a) in sky {
            assert_eq!(b, a, "{name}: sky pixel");
            n += 1;
        }
        assert!(n > 0 || name == "orthographic", "{name}: some sky is in view");
    }
}

/// Behaviour: without a camera in the frame block (the host never set one), the AO pass does not run and its
/// target is not made; the filmic curve still grades the frame. Why: port-only; depth cannot be turned into metres
/// without the camera, and guessing would draw wrong shadows.
#[test]
fn no_camera_no_ao() {
    let cam = Camera::perspective();
    let mut r = renderer();
    let (base, _) = frame(&mut r, &cam);
    r.set_depth_relief_params(ao_only(3.0));
    let (ao, _) = frame(&mut r, &cam);
    same(&ao, &base, "AO without a camera");
    assert_eq!(r.depth_relief_half_size(), None);
    r.set_depth_relief_params(DepthReliefParams { ao_strength: 1.0, filmic_strength: 1.0, ..Default::default() });
    let (graded, _) = frame(&mut r, &cam);
    assert_ne!(graded, base, "the filmic curve still runs");
}

/// Behaviour: the filmic curve keeps black and white, lifts the upper mid-tones a little and leaves the back buffer
/// alone; the sharpening raises the contrast across an edge. Why: port-only; the grade is subtle and only reaches
/// the window.
#[test]
fn filmic_and_sharpening_reach_the_window_only() {
    let cam = Camera::perspective();
    let mut r = renderer();
    r.set_frame_block(cam.frame());
    let (base, _) = frame(&mut r, &cam);
    r.set_depth_relief_params(DepthReliefParams { filmic_strength: 1.0, ..Default::default() });
    let (graded, back) = frame(&mut r, &cam);
    same(&back, &base, "back buffer");
    let open = cam.pixel([-2.5, 0.0, 6.0]);
    let (g, b) = (px(&graded, open), px(&base, open));
    let want = graphic::wgpu_driver::depth_ao::filmic_curve(f32::from(b[0]) / 255.0) * 255.0;
    assert!((f32::from(g[0]) - want).abs() <= 1.0, "{g:?} vs {want}");

    r.set_depth_relief_params(DepthReliefParams { cas_strength: 1.0, ..Default::default() });
    let (sharp, _) = frame(&mut r, &cam);
    let changed = sharp.iter().zip(&base).filter(|(a, b)| a != b).count();
    assert!(changed > 0, "the sharpening changed the edges");
    assert_eq!(px(&sharp, open), px(&base, open), "flat areas stay");
}

/// Behaviour: the half-resolution AO target is made by the first frame with the AO on, follows a resize at the next
/// frame, and is dropped when the AO turns off while the rest of the stage stays on. Why: port-only; the target
/// costs memory only while it is used.
#[test]
fn half_res_target_follows_resize_and_drops_with_the_ao() {
    let cam = Camera::perspective();
    let mut r = renderer();
    r.set_frame_block(cam.frame());
    r.set_depth_relief_params(ao_only(3.0));
    assert_eq!(r.depth_relief_half_size(), None, "nothing before a frame");
    let _ = frame(&mut r, &cam);
    assert_eq!(r.depth_relief_half_size(), Some(half_size(W, H)));
    assert_eq!(r.depth_relief_output_size(), Some((W, H)));

    RenderSink::resize(&mut r, 101, 61);
    draw_scene(&mut r, &cam);
    let _ = r.read_presented_pixels();
    assert_eq!(r.depth_relief_half_size(), Some((51, 31)));
    assert_eq!(r.depth_relief_output_size(), Some((101, 61)));

    r.set_depth_relief_params(DepthReliefParams { filmic_strength: 0.5, ..Default::default() });
    assert_eq!(r.depth_relief_half_size(), None, "dropped at once");
    let _ = r.read_presented_pixels();
    assert_eq!(r.depth_relief_half_size(), None);
    assert_eq!(r.depth_relief_output_size(), Some((101, 61)));
}

/// Behaviour: with timestamp queries the stage's GPU time is reported once its passes ran; without them nothing is.
/// Why: port-only; the perf gate reads it against the stage's budget.
#[test]
fn stage_gpu_time_is_reported() {
    let cam = Camera::perspective();
    let mut r = renderer();
    r.set_frame_block(cam.frame());
    assert_eq!(r.last_depth_relief_gpu_ms(), None);
    r.set_depth_relief_params(DepthReliefParams { ao_strength: 1.0, filmic_strength: 1.0, ..Default::default() });
    let mut got = None;
    for _ in 0..20 {
        let _ = frame(&mut r, &cam);
        got = r.last_depth_relief_gpu_ms();
        if got.is_some() {
            break;
        }
    }
    if r.gpu_timing_supported() {
        let ms = got.expect("a timed run");
        assert!(ms.is_finite() && ms >= 0.0, "{ms}");
    } else {
        assert_eq!(got, None);
    }
}
