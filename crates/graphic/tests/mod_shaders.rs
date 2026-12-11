//! This exists only in Avenue: the graphics driver below `GDriverInterface` is modern Rust and has no
//! counterpart in the original game. It covers mod shader slots, the frame block and the post chain
//! (`wgpu_driver::shaders`). See docs/ARCHITECTURE.md, "Where 1:1 applies".
//! The original's pixels are the contract: with no mod shaders the renderer must draw exactly what
//! `shader.wgsl` draws. A readback scope (region thumbnails, snapshots, and the snapshot-to-file
//! path) must never see a mod shader or a post pass.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use graphic::wgpu_driver::gl_state::{DrawCall, GlState, gl};
use graphic::wgpu_driver::mac_device::RenderSink;
use graphic::wgpu_driver::render::Renderer;
use graphic::wgpu_driver::render::{live_anisotropy, set_live_anisotropy};
use graphic::wgpu_driver::surface::{TextureSurface, gl as tgl};
use graphic::wgpu_driver::tex_convert::DdPixelFormat;
use graphic::wgpu_driver::vertex::CanonicalVertex;
use graphic::wgpu_driver::{
    CAS_SHARPEN_POST_WGSL, DrawClass, FrameBlock, ModShaderSpec, NullDriver, SHADOW_MAP_SIZE, ShaderSet, ShaderSlot,
};

const W: u32 = 32;
const H: u32 = 24;

fn renderer() -> Renderer {
    Renderer::new_headless(W, H).expect("a wgpu adapter")
}

/// A quad over the middle of the target at eye depth `z`, one colour.
fn quad(z: f32, rgba: [u8; 4]) -> Vec<CanonicalVertex> {
    [(-0.75f32, -0.75f32), (0.75, -0.75), (0.75, 0.75), (-0.75, 0.75)]
        .map(|(x, y)| CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), u32::from_le_bytes(rgba), 0, 0, 0, 0]))
        .to_vec()
}

/// Clear (depth 0.5), then a grey quad at eye distance 0.5 with GL linear fog 0..1 towards red
/// when `fog` (fog factor 0.5).
// The renderer's draw call takes the state in an `Arc`; the state type is not `Send`.
#[allow(clippy::arc_with_non_send_sync)]
fn scene(r: &mut Renderer, fog: bool) {
    let mut st = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &st, Some([0.1, 0.2, 0.3, 1.0]), Some(0.5));
    st.fog = fog;
    st.fog_mode = gl::LINEAR;
    st.fog_start = 0.0;
    st.fog_end = 1.0;
    st.fog_color = [1.0, 0.0, 0.0, 1.0];
    RenderSink::draw(
        r,
        DrawCall {
            state: Arc::new(st),
            prim: gl::TRIANGLE_FAN,
            vertices: quad(-0.5, [96, 128, 160, 255]),
            indices: None,
        },
    );
}

fn frame(r: &mut Renderer, fog: bool) -> Vec<u8> {
    scene(r, fog);
    r.read_presented_pixels()
}

fn centre(img: &[u8]) -> [u8; 4] {
    let at = (((H / 2) * W + W / 2) * 4) as usize;
    [img[at], img[at + 1], img[at + 2], img[at + 3]]
}

const LIGHTING: &str = "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(base.rgb * frame.params[1].xyz, base.a);
}";

const BLUE_FOG: &str = "fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(mix(vec3<f32>(0.0, 0.0, 1.0), c.rgb, s.fog_factor), c.a);
}";

/// Warm atmospheric tint growing with depth, strength `params[0].x` (0: the input unchanged).
const WARM_POST: &str = "fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32> {
    let k = clamp(f.params[0].x * depth, 0.0, 1.0);
    return vec4<f32>(mix(color.rgb, vec3<f32>(1.0, 0.6, 0.2), k), color.a);
}";

/// A frame block with post strength `strength` (`params[0].x`) and lighting multiplier `light`
/// (`params[1]`).
fn block(strength: f32, light: [f32; 4]) -> FrameBlock {
    let mut b = FrameBlock::default();
    b.params[0] = [strength, 0.0, 0.0, 0.0];
    b.params[1] = light;
    b
}

/// Byte-exact comparison that reports only how many bytes differ.
#[track_caller]
fn same(a: &[u8], b: &[u8], what: &str) {
    let diff = a.iter().zip(b).filter(|(x, y)| x != y).count();
    assert!(a.len() == b.len() && diff == 0, "{what}: {diff} bytes differ (len {} vs {})", a.len(), b.len());
}

/// Test 1: the base set is `shader.wgsl` byte for byte with no post pass, and a renderer that
/// installed and cleared mod shaders draws the same bytes as one that never had any.
#[test]
fn base_set_is_shader_wgsl_and_pixel_identical() {
    let base = ShaderSet::base();
    assert!(base.is_base());
    assert_eq!(base.effective_scene_source(), include_str!("../src/wgpu_driver/shader.wgsl"));
    for fog in [false, true] {
        let mut pristine = renderer();
        assert!(pristine.shader_set().is_base());
        let want = frame(&mut pristine, fog);
        same(&want, &pristine.read_pixels_rgba(), "no post chain: presented = back buffer");
        let mut r = renderer();
        r.install_mod_shaders(&ModShaderSpec {
            lighting: Some(LIGHTING.into()),
            fog: Some(BLUE_FOG.into()),
            post: vec![WARM_POST.into()],
            ..Default::default()
        })
        .unwrap();
        r.clear_mod_shaders();
        assert!(r.shader_set().is_base());
        same(&frame(&mut r, fog), &want, "installed then cleared");
    }
}

/// Test 2: fog and lighting slots compile, swap live, change the pixels, and
/// `clear_mod_shaders` restores the exact base pixels.
#[test]
fn scene_slots_swap_live_and_clear_restores_base() {
    let mut r = renderer();
    let base_fog = frame(&mut r, true);
    let base_plain = frame(&mut r, false);
    // GL linear fog at factor 0.5 towards red, then the blue fog slot.
    assert!(centre(&base_fog)[0] > centre(&base_plain)[0]);
    r.install_mod_shaders(&ModShaderSpec { fog: Some(BLUE_FOG.into()), ..Default::default() }).unwrap();
    let blue = frame(&mut r, true);
    assert!(centre(&blue)[2] > centre(&base_plain)[2], "{:?} vs {:?}", centre(&blue), centre(&base_plain));
    assert!(centre(&blue)[0] < centre(&base_fog)[0]);
    // A fog slot leaves draws without fog alone (the default `avenue_shade` is the identity).
    same(&frame(&mut r, false), &base_plain, "fog slot on a draw without fog");

    r.install_mod_shaders(&ModShaderSpec { lighting: Some(LIGHTING.into()), ..Default::default() }).unwrap();
    r.set_frame_block(block(0.0, [0.5, 1.0, 1.0, 0.0]));
    let lit = frame(&mut r, false);
    let (l, b) = (centre(&lit), centre(&base_plain));
    assert!(l[0].abs_diff(b[0] / 2) <= 1 && l[1] == b[1] && l[2] == b[2], "{l:?} vs {b:?}");
    // Lighting-only: fog keeps GL's linear formula on the shaded colour.
    let lit_fog = frame(&mut r, true);
    assert_ne!(centre(&lit_fog), centre(&base_fog));

    r.clear_mod_shaders();
    same(&frame(&mut r, true), &base_fog, "cleared, fog");
    same(&frame(&mut r, false), &base_plain, "cleared, no fog");
}

/// Test 3: a post pass reading colour, depth and `params[0]` changes what is presented, leaves
/// the back buffer the game reads alone, and is bypassed (with the scene slots) inside a
/// readback scope (F5).
#[test]
fn post_pass_runs_and_is_bypassed_in_readback_scopes() {
    let mut r = renderer();
    let base = frame(&mut r, false);
    r.install_mod_shaders(&ModShaderSpec {
        lighting: Some(LIGHTING.into()),
        post: vec![WARM_POST.into()],
        ..Default::default()
    })
    .unwrap();
    r.set_frame_block(block(0.0, [1.0, 1.0, 1.0, 1.0]));
    // Strength 0 with an identity lighting: the chain copies the frame unchanged.
    same(&frame(&mut r, false), &base, "identity post chain");
    r.set_frame_block(block(1.6, [1.0, 1.0, 1.0, 1.0]));
    let warm = frame(&mut r, false);
    let (w, b) = (centre(&warm), centre(&base));
    // Depth cleared to 0.5: k = 0.8 towards (1, 0.6, 0.2).
    assert!(w[0] > b[0] && w[2] < b[2], "{w:?} vs {b:?}");
    // The back buffer the game reads is the scene pass's, without the tint.
    same(&r.read_pixels_rgba(), &base, "back buffer under a post chain");

    // Inside a readback scope: no lighting slot, no post pass, the base pixels exactly.
    r.begin_readback_scale1();
    let inside = frame(&mut r, false);
    let inside_back = r.read_pixels_rgba();
    r.end_readback_scale1();
    same(&inside, &base, "presented inside a readback scope");
    same(&inside_back, &base, "back buffer inside a readback scope");
    // And the mods are back once it closes.
    same(&frame(&mut r, false), &warm, "after the scope");
    // A lighting slot outside the scope does reach the back buffer.
    r.set_frame_block(block(0.0, [0.5, 1.0, 1.0, 1.0]));
    let lit = frame(&mut r, false);
    assert!(centre(&lit)[0] < centre(&base)[0]);
    r.begin_readback_scale1();
    let inside = frame(&mut r, false);
    r.end_readback_scale1();
    same(&inside, &base, "lighting slot inside a readback scope");
}

/// Test 4: a typo is reported at its exact line and column in the mod's own source, nothing
/// panics, and the previous set keeps rendering the same pixels.
#[test]
fn broken_shader_is_rejected_and_previous_set_stays() {
    let mut r = renderer();
    r.install_mod_shaders(&ModShaderSpec { fog: Some(BLUE_FOG.into()), ..Default::default() }).unwrap();
    let before = frame(&mut r, true);
    let active = r.shader_set();
    let typo = "fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {\n    let k = s.fog_factr;\n    return c * k;\n}";
    let e = r.install_mod_shaders(&ModShaderSpec { fog: Some(typo.into()), ..Default::default() }).unwrap_err();
    assert_eq!(e.slot, Some(ShaderSlot::Fog), "{e}");
    assert_eq!((e.line, e.column), (2, 15), "{e}");
    let syntax =
        "fn avenue_post(uv: vec2<f32>, color: vec4<f32>, depth: f32, f: Frame) -> vec4<f32> {\n    return color\n}";
    let e = r.install_mod_shaders(&ModShaderSpec { post: vec![syntax.into()], ..Default::default() }).unwrap_err();
    assert_eq!(e.slot, Some(ShaderSlot::Post(0)), "{e}");
    assert_eq!((e.line, e.column), (3, 1), "{e}");
    let bind = "@group(2) @binding(1) var<uniform> extra: vec4<f32>;\nfn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {\n    return base * extra;\n}";
    let e = r.install_mod_shaders(&ModShaderSpec { lighting: Some(bind.into()), ..Default::default() }).unwrap_err();
    assert_eq!((e.slot, e.line), (Some(ShaderSlot::Lighting), 1), "{e}");
    assert!(Arc::ptr_eq(&active, &r.shader_set()), "a rejected install replaced the active set");
    same(&frame(&mut r, true), &before, "previous set after rejected installs");
}

/// A quad drawn with a full-chain 8×8 RGBA texture filtered `mag` / `min` on unit 0.
// The renderer's draw call takes the state in an `Arc`; the state type is not `Send`.
#[allow(clippy::arc_with_non_send_sync)]
fn textured(r: &mut Renderer, mag: u32, min: u32) -> Vec<u8> {
    let pf = DdPixelFormat { flags: 0x41, bits: 32, ..Default::default() };
    let mut t = TextureSurface::new(1, 8, 8, 4, pf);
    for (i, b) in t.memory_mut().iter_mut().enumerate() {
        *b = if (i / 4) % 2 == 0 { 0xff } else { 0x20 };
    }
    t.uploaded_levels = 4;
    t.generation = 1;
    t.gl.mag_filter = mag;
    t.gl.min_filter = min;
    t.gl.max_level = 3;
    t.gl.wrap_s = tgl::REPEAT;
    t.gl.wrap_t = tgl::REPEAT;
    let mut st = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &st, Some([0.1, 0.2, 0.3, 1.0]), Some(1.0));
    st.units[0].enabled = true;
    st.units[0].texture = Some(Rc::new(RefCell::new(t)));
    RenderSink::draw(
        r,
        DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices: quad(-0.5, [255; 4]), indices: None },
    );
    r.read_presented_pixels()
}

/// Test 5 (port-only visual quality): live play draws fully trilinear textures at the level the `visual_clarity`
/// mod asks for (1 by default, as the original; 8 and 16 when set; wgpu validates it: an invalid sampler panics the
/// device), other filters keep 1, and deterministic runs and readback scopes keep 1 with the exact base pixels.
#[test]
fn anisotropic_sampler_live_only() {
    assert_eq!(live_anisotropy(), 1, "faithful by default");
    set_live_anisotropy(0);
    assert_eq!(live_anisotropy(), 1);
    set_live_anisotropy(5);
    assert_eq!(live_anisotropy(), 4, "snapped down");
    set_live_anisotropy(8);
    {
        let mut r = renderer();
        textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_LINEAR);
        assert_eq!(r.sampler_anisotropies(), vec![1, 8]);
        set_live_anisotropy(16);
        textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_LINEAR);
        assert_eq!(r.sampler_anisotropies(), vec![1, 8, 16], "a level change builds a new sampler on the next draw");
    }
    set_live_anisotropy(1);
    {
        let mut r = renderer();
        textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_LINEAR);
        assert_eq!(r.sampler_anisotropies(), vec![1], "level 1 never raises a sampler");
    }
    set_live_anisotropy(8);
    let mut r = renderer();
    let live = textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_LINEAR);
    // Unit 1 (off) keeps its default sampler at 1.
    assert_eq!(r.sampler_anisotropies(), vec![1, 8]);
    let mut r = renderer();
    textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_NEAREST);
    textured(&mut r, tgl::NEAREST, tgl::LINEAR_MIPMAP_LINEAR);
    assert_eq!(r.sampler_anisotropies(), vec![1], "not linear on all three filters");

    let mut r = renderer();
    r.begin_readback_scale1();
    let inside = textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_LINEAR);
    r.end_readback_scale1();
    assert_eq!(r.sampler_anisotropies(), vec![1], "readback scope");

    let det_mode = framework::clock::deterministic_on_this_thread(true);
    let mut r = renderer();
    let det = textured(&mut r, tgl::LINEAR, tgl::LINEAR_MIPMAP_LINEAR);
    let det_aniso = r.sampler_anisotropies();
    drop(det_mode);
    assert_eq!(det_aniso, vec![1], "deterministic mode");
    same(&inside, &det, "readback scope = deterministic pixels");
    // A screen-aligned quad has an isotropic footprint: 8× changes nothing there.
    same(&live, &det, "isotropic footprint");
    set_live_anisotropy(1);
}

/// Test 6 (port-only visual quality): the built-in CAS preset validates and compiles, is the
/// identity at strength 0, raises the contrast of the quad's edges at 0.6 without touching its
/// flat interior, and is bypassed inside a readback scope (F5).
#[test]
fn cas_sharpen_preset() {
    ShaderSet::compose(&ModShaderSpec { post: vec![CAS_SHARPEN_POST_WGSL.into()], ..Default::default() })
        .expect("naga validates the CAS preset");
    let mut r = renderer();
    let base = frame(&mut r, false);
    r.install_mod_shaders(&ModShaderSpec { post: vec![CAS_SHARPEN_POST_WGSL.into()], ..Default::default() }).unwrap();
    r.set_frame_block(block(0.0, [0.0; 4]));
    same(&frame(&mut r, false), &base, "strength 0");
    r.set_frame_block(block(0.6, [0.0; 4]));
    let sharp = frame(&mut r, false);
    same(&r.read_pixels_rgba(), &base, "back buffer under CAS");
    let px = |img: &[u8], x: u32, y: u32| {
        let at = ((y * W + x) * 4) as usize;
        [img[at], img[at + 1], img[at + 2]]
    };
    // Total variation along the middle row: sharpening only adds contrast at the edges.
    let tv = |img: &[u8]| -> u32 {
        (1..W)
            .map(|x| (0..3).map(|c| u32::from(px(img, x, H / 2)[c].abs_diff(px(img, x - 1, H / 2)[c]))).sum::<u32>())
            .sum()
    };
    assert!(tv(&sharp) > tv(&base) + 20, "edge contrast {} vs {}", tv(&sharp), tv(&base));
    assert_eq!(centre(&sharp), centre(&base), "flat interior");
    r.begin_readback_scale1();
    let inside = frame(&mut r, false);
    r.end_readback_scale1();
    same(&inside, &base, "CAS inside a readback scope");
}

/// A quad from x = `x0` to `x1` (NDC, y -0.75..0.75) at eye z `z`, one colour.
fn strip(x0: f32, x1: f32, z: f32, rgba: [u8; 4]) -> Vec<CanonicalVertex> {
    [(x0, -0.75f32), (x1, -0.75), (x1, 0.75), (x0, 0.75)]
        .map(|(x, y)| CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), u32::from_le_bytes(rgba), 0, 0, 0, 0]))
        .to_vec()
}

// The renderer's draw call takes the state in an `Arc`; the state type is not `Send`.
#[allow(clippy::arc_with_non_send_sync)]
fn draw_tagged(r: &mut Renderer, class: DrawClass, vertices: Vec<CanonicalVertex>) {
    let mut st = GlState::new(W.cast_signed(), H.cast_signed());
    st.depth_test = true;
    st.draw_class = class;
    RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices, indices: None });
}

/// A grey terrain receiver over the whole quad at eye z -0.7 and, over its left half, an
/// occluder of class `occluder` at eye z -0.3: nearer the light ([`LIGHT_VP`]: depth -z), but
/// hidden from the camera (identity projection: its depth 0.35 is behind the receiver's 0.15).
fn shadow_frame(r: &mut Renderer, occluder: DrawClass) -> Vec<u8> {
    let st = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &st, Some([0.1, 0.2, 0.3, 1.0]), Some(1.0));
    draw_tagged(r, DrawClass::Terrain, strip(-0.75, 0.75, -0.7, [200, 180, 160, 255]));
    draw_tagged(r, occluder, strip(-0.75, 0.0, -0.3, [40, 40, 40, 255]));
    r.read_presented_pixels()
}

/// The light looks down -z with an orthographic projection: (x, y) as is, depth -z.
const LIGHT_VP: [[f32; 4]; 4] =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A lighting slot darkening by the shadow lookup at the fragment's world position.
const SHADOWED: &str = "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(base.rgb * avenue_sample_shadow(avenue_world_pos()), base.a);
}";

fn px(img: &[u8], x: u32) -> [u8; 4] {
    let at = (((H / 2) * W + x) * 4) as usize;
    [img[at], img[at + 1], img[at + 2], img[at + 3]]
}

/// Test 7 (port-only, Phase 3): `WgpuDriver::set_draw_class` reaches the GL state the draws
/// carry, the class rides in each draw's state block and `avenue_draw_class()` reads it, and
/// the base shader ignores it (vanilla pixels identical for every class).
#[test]
fn draw_class_propagates_to_mod_shaders() {
    let d = NullDriver::new_null_ready(64, 48);
    assert_eq!(d.draw_class(), DrawClass::Unknown);
    d.set_draw_class(DrawClass::Building);
    assert_eq!(d.draw_class(), DrawClass::Building);
    d.set_draw_class(DrawClass::Cloud);
    assert_eq!(d.draw_class(), DrawClass::Cloud);

    let mut r = renderer();
    let base = shadow_frame(&mut r, DrawClass::Unknown);
    same(&shadow_frame(&mut r, DrawClass::Ui), &base, "vanilla ignores the draw class");
    r.install_mod_shaders(&ModShaderSpec {
        lighting: Some(
            "fn avenue_shade(base: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return vec4<f32>(f32(avenue_draw_class()) / 6.0, 0.0, 0.0, 1.0);
}"
            .into(),
        ),
        ..Default::default()
    })
    .unwrap();
    for (class, red) in [(DrawClass::Terrain, 42u8), (DrawClass::Cloud, 212), (DrawClass::Ui, 255)] {
        let st = GlState::new(W.cast_signed(), H.cast_signed());
        RenderSink::clear(&mut r, &st, Some([0.0; 4]), Some(1.0));
        draw_tagged(&mut r, class, strip(-0.75, 0.75, -0.5, [255; 4]));
        let c = centre(&r.read_presented_pixels());
        assert!(c[0].abs_diff(red) <= 1 && c[1] == 0, "{class:?}: {c:?}");
    }
}

/// Test 8 (port-only, Phase 3): the scene prelude's `avenue_draw_class`, `avenue_world_pos` and
/// `avenue_sample_shadow` pass naga in Lighting and Shadow slots; only those two slots ask for
/// a shadow map, and Water/Sky stay reserved.
#[test]
fn shadow_and_draw_class_wgsl_validates_with_naga() {
    let lit = ShaderSet::compose(&ModShaderSpec { lighting: Some(SHADOWED.into()), ..Default::default() })
        .expect("lighting slot with avenue_sample_shadow");
    assert!(lit.wants_shadow_map());
    let src = lit.scene_source().unwrap();
    for f in ["fn avenue_draw_class() -> u32", "fn avenue_sample_shadow(world_pos: vec3<f32>) -> f32"] {
        assert!(src.contains(f), "{f}");
    }
    let shadow = "fn avenue_shadow(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    if (avenue_draw_class() == 5u) {
        return c;
    }
    return vec4<f32>(c.rgb * mix(0.4, 1.0, avenue_sample_shadow(avenue_world_pos())), c.a);
}";
    let set =
        ShaderSet::compose(&ModShaderSpec { shadow: Some(shadow.into()), ..Default::default() }).expect("shadow slot");
    assert!(set.wants_shadow_map());
    let fog = ShaderSet::compose(&ModShaderSpec {
        fog: Some("fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {\n    return c;\n}".into()),
        ..Default::default()
    })
    .unwrap();
    assert!(!fog.wants_shadow_map());
    let e =
        ShaderSet::compose(&ModShaderSpec { shadow: Some("fn other() {}".into()), ..Default::default() }).unwrap_err();
    assert_eq!(e.slot, Some(ShaderSlot::Shadow), "{e}");
    let e = ShaderSet::compose(&ModShaderSpec { water: Some("fn x() {}".into()), ..Default::default() }).unwrap_err();
    assert_eq!(e.slot, Some(ShaderSlot::Water), "{e}");
}

/// Test 9 (port-only, Phase 3): the shadow map exists only with a mod Lighting/Shadow slot,
/// draws nothing and darkens nothing until a light matrix is given, then the building
/// occluder's shadow (3x3 PCF) falls on the left half of the terrain while the right half keeps
/// the exact lit pixels; cloud and UI draws cast nothing, and clearing restores vanilla.
#[test]
fn shadow_pass_renders_headless() {
    let mut r = renderer();
    let base = shadow_frame(&mut r, DrawClass::Building);
    assert_eq!(r.shadow_map_size(), None, "vanilla: no shadow map");
    r.set_shadow_light_vp(Some(LIGHT_VP));
    assert_eq!(r.shadow_map_size(), None, "a light alone makes no map");
    r.install_mod_shaders(&ModShaderSpec { fog: Some(BLUE_FOG.into()), ..Default::default() }).unwrap();
    assert_eq!(r.shadow_map_size(), None, "fog-only mod: no map");
    r.set_shadow_light_vp(None);

    r.install_mod_shaders(&ModShaderSpec { lighting: Some(SHADOWED.into()), ..Default::default() }).unwrap();
    assert_eq!(r.shadow_map_size(), Some(SHADOW_MAP_SIZE));
    r.take_draw_stats();
    same(&shadow_frame(&mut r, DrawClass::Building), &base, "no light matrix: lit everywhere");
    assert_eq!(r.take_draw_stats().shadow_passes, 0, "no light matrix: no shadow pass");

    r.set_shadow_light_vp(Some(LIGHT_VP));
    let shadowed = shadow_frame(&mut r, DrawClass::Building);
    let stats = r.take_draw_stats();
    assert_eq!(stats.shadow_casters, 2, "terrain and building cast");
    assert!(stats.shadow_passes >= 1);
    let (left, right) = (px(&shadowed, W / 4), px(&shadowed, 3 * W / 4));
    assert_eq!(right, px(&base, 3 * W / 4), "lit half keeps the exact pixels");
    assert!(left[0] < 20 && left[1] < 20 && left[2] < 20, "shadowed half: {left:?} (lit {right:?})");

    for occluder in [DrawClass::Cloud, DrawClass::Ui] {
        // A new matrix clears the map, so only this frame's casters count.
        r.set_shadow_light_vp(Some([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0], [0.0; 4]]));
        r.set_shadow_light_vp(Some(LIGHT_VP));
        r.take_draw_stats();
        same(&shadow_frame(&mut r, occluder), &base, &format!("{occluder:?} casts no shadow"));
        assert_eq!(r.take_draw_stats().shadow_casters, 1, "{occluder:?}: only the terrain");
    }

    r.set_shadow_light_vp(None);
    same(&shadow_frame(&mut r, DrawClass::Building), &base, "light cleared");
    r.clear_mod_shaders();
    assert_eq!(r.shadow_map_size(), None, "cleared mods free the map");
}

/// The [`shadow_frame`] scene with an alpha-tested occluder (`GREATER 0.5`) whose vertices carry
/// alpha `alpha`.
// The renderer's draw call takes the state in an `Arc`; the state type is not `Send`.
#[allow(clippy::arc_with_non_send_sync)]
fn alpha_tested_shadow_frame(r: &mut Renderer, alpha: u8) -> Vec<u8> {
    let st = GlState::new(W.cast_signed(), H.cast_signed());
    RenderSink::clear(r, &st, Some([0.1, 0.2, 0.3, 1.0]), Some(1.0));
    draw_tagged(r, DrawClass::Terrain, strip(-0.75, 0.75, -0.7, [200, 180, 160, 255]));
    let mut st = GlState::new(W.cast_signed(), H.cast_signed());
    st.depth_test = true;
    st.draw_class = DrawClass::Prop;
    st.alpha_test = true;
    st.alpha_func = gl::GREATER;
    st.alpha_ref = 0.5;
    RenderSink::draw(
        r,
        DrawCall {
            state: Arc::new(st),
            prim: gl::TRIANGLE_FAN,
            vertices: strip(-0.75, 0.0, -0.3, [40, 40, 40, alpha]),
            indices: None,
        },
    );
    r.read_presented_pixels()
}

/// Exists only in Avenue (mod shaders): a caster's fragments go through its alpha test in the shadow pass,
/// so a cut-out texture (a tree's leaves, a fence) casts its kept shape, not its whole quad.
#[test]
fn alpha_tested_casters_cast_only_what_they_keep() {
    let mut r = renderer();
    let base = shadow_frame(&mut r, DrawClass::Building);
    r.install_mod_shaders(&ModShaderSpec { lighting: Some(SHADOWED.into()), ..Default::default() }).unwrap();
    r.set_shadow_light_vp(Some(LIGHT_VP));
    let cut = alpha_tested_shadow_frame(&mut r, 0);
    assert_eq!(px(&cut, W / 4), px(&base, 3 * W / 4), "a discarded occluder casts nothing");
    let kept = alpha_tested_shadow_frame(&mut r, 255);
    let left = px(&kept, W / 4);
    assert!(left[0] < 20 && left[1] < 20 && left[2] < 20, "a kept occluder casts: {left:?}");
}

/// Test 10 (port-only, Phase 3, F5): inside a readback scope neither the mod shaders nor the
/// shadow pass run: the region thumbnail / snapshot pixels are vanilla's, and no caster is drawn.
#[test]
fn shadow_pass_bypassed_in_readback_scope() {
    let mut r = renderer();
    let base = shadow_frame(&mut r, DrawClass::Building);
    let base_back = r.read_pixels_rgba();
    r.install_mod_shaders(&ModShaderSpec { lighting: Some(SHADOWED.into()), ..Default::default() }).unwrap();
    r.set_shadow_light_vp(Some(LIGHT_VP));
    let live = shadow_frame(&mut r, DrawClass::Building);
    assert_ne!(px(&live, W / 4), px(&base, W / 4), "the shadow is live outside the scope");
    r.take_draw_stats();
    r.begin_readback_scale1();
    let inside = shadow_frame(&mut r, DrawClass::Building);
    let inside_back = r.read_pixels_rgba();
    r.end_readback_scale1();
    let stats = r.take_draw_stats();
    same(&inside, &base, "presented inside a readback scope");
    same(&inside_back, &base_back, "back buffer inside a readback scope");
    assert_eq!((stats.shadow_passes, stats.shadow_casters), (0, 0), "no shadow pass inside the scope");
    same(&shadow_frame(&mut r, DrawClass::Building), &live, "shadows back after the scope");
}

trait ReadBack {
    fn read_pixels_rgba(&mut self) -> Vec<u8>;
}

impl ReadBack for Renderer {
    /// The back buffer at the target's resolution (scale 1 here), as the game would read it.
    fn read_pixels_rgba(&mut self) -> Vec<u8> {
        self.read_target_pixels()
    }
}

// ---- The frame block layout (Mod API 1.0) ----

/// Behaviour: the frame block keeps its published size and every member keeps its byte offset, the last six vectors
/// are a reserved slot that is zero by default, and a mod shader can still name that slot (`reserved0`) in WGSL.
/// Why: port-only; `FrameBlock` is the `Frame` uniform every third-party mod shader reads, so removing or moving a
/// member would shift what an existing shader reads after it.
#[test]
fn frame_block_layout_is_stable() {
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<FrameBlock>(), 704);
    assert_eq!(size_of::<FrameBlock>() % 16, 0, "every WGSL member is 16-byte aligned");
    let offsets = [
        ("view", offset_of!(FrameBlock, view), 0),
        ("inv_view", offset_of!(FrameBlock, inv_view), 64),
        ("proj", offset_of!(FrameBlock, proj), 128),
        ("inv_proj", offset_of!(FrameBlock, inv_proj), 192),
        ("sun_dir_view", offset_of!(FrameBlock, sun_dir_view), 256),
        ("sun_color", offset_of!(FrameBlock, sun_color), 272),
        ("ambient", offset_of!(FrameBlock, ambient), 288),
        ("time", offset_of!(FrameBlock, time), 304),
        ("fog", offset_of!(FrameBlock, fog), 320),
        ("resolution", offset_of!(FrameBlock, resolution), 336),
        ("params", offset_of!(FrameBlock, params), 352),
        ("reserved", offset_of!(FrameBlock, _reserved_horizon), 608),
    ];
    for (name, got, want) in offsets {
        assert_eq!(got, want, "offset of {name}");
    }
    assert_eq!(FrameBlock::default()._reserved_horizon, [[0.0; 4]; 6]);
    let reads_the_slot = ModShaderSpec {
        fog: Some(
            "fn avenue_fog(c: vec4<f32>, s: ShadeIn) -> vec4<f32> {
    return c + frame.reserved0[5] * 0.0 + frame.params[15] * 0.0;
}"
            .into(),
        ),
        ..Default::default()
    };
    if let Err(e) = ShaderSet::compose(&reads_the_slot) {
        panic!("a shader reading the reserved slot does not compose: {e}");
    }
}
