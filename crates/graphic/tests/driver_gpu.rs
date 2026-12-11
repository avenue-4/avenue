//! The wgpu driver end to end: driver calls in, pixels out, checked against
//! what the Mac OpenGL path computes for the same state (values derived in
//! each test from the GL/D3D7 formulas, not from the renderer).

use std::rc::Rc;

use framework::cast::*;
use graphic::buffer::{BufferInterface, PixelBuffer};
use graphic::color_type::BufferColorType;
use graphic::simgl::driver::{GDIndices, GDriverInterface, buffer_region, gd};
use graphic::wgpu_driver::WgpuDriver;
use graphic::wgpu_driver::gdriver::color_byte;

const W: u32 = 64;
const H: u32 = 48;

fn driver() -> std::rc::Rc<WgpuDriver> {
    WgpuDriver::new_headless_ready(W, H).expect("a wgpu adapter")
}

fn px(img: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2], img[i + 3]]
}

fn close(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

/// Vertex format 10: xyz, colour (bytes R, G, B, A), uv.
#[derive(Clone, Copy)]
struct Vertex {
    x: f32,
    y: f32,
    z: f32,
    rgba: [u8; 4],
    u: f32,
    v: f32,
}

fn bytes(vs: &[Vertex]) -> Vec<u8> {
    let mut b = Vec::new();
    for v in vs {
        for f in [v.x, v.y, v.z] {
            b.extend_from_slice(&f.to_le_bytes());
        }
        b.extend_from_slice(&v.rgba);
        for f in [v.u, v.v] {
            b.extend_from_slice(&f.to_le_bytes());
        }
    }
    b
}

fn quad(x0: f32, y0: f32, x1: f32, y1: f32, rgba: [u8; 4]) -> Vec<Vertex> {
    vec![
        Vertex { x: x0, y: y0, z: 0.25, rgba, u: 0.0, v: 0.0 },
        Vertex { x: x1, y: y0, z: 0.25, rgba, u: 1.0, v: 0.0 },
        Vertex { x: x1, y: y1, z: 0.25, rgba, u: 1.0, v: 1.0 },
        Vertex { x: x0, y: y1, z: 0.25, rgba, u: 0.0, v: 1.0 },
    ]
}

/// Sets up the UI render state on the driver for this test.
fn ui_state(d: &WgpuDriver) {
    d.disable(4);
    d.enable(0);
    d.alpha_func(gd::test::GREATER, 0.5);
    d.disable(5);
    d.disable(1);
    d.blend_func(gd::blend::SRC_ALPHA, gd::blend::INV_SRC_ALPHA);
    d.matrix_mode(0);
    d.load_identity();
}

fn draw_quads(d: &WgpuDriver, vs: &[Vertex]) {
    let b = bytes(vs);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, vs.len().trunc::<i32>());
    d.flush();
}

#[test]
fn clear_uses_the_byte_trick_and_the_whole_target() {
    let d = driver();
    d.clear_color(0.25, 0.5, 0.75, 1.0);
    d.clear(0x4000);
    let img = d.read_pixels();
    let want = [color_byte(0.25).trunc::<u8>(), color_byte(0.5).trunc::<u8>(), color_byte(0.75).trunc::<u8>(), 255];
    assert_eq!(want, [64, 128, 192, 255]);
    for (x, y) in [(0, 0), (W - 1, H - 1), (W / 2, H / 3)] {
        assert_eq!(px(&img, x, y), want, "({x}, {y})");
    }
}

#[test]
fn untextured_quad_takes_the_vertex_colour() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    draw_quads(&d, &quad(8.0, 8.0, 40.0, 24.0, [200, 100, 50, 255]));
    let img = d.read_pixels();
    // Pixel coordinates through the default ortho projection
    // (cGDriver::Initialize3DEnvironment: 2/w, -2/h).
    assert_eq!(px(&img, 20, 16), [200, 100, 50, 255]);
    assert_eq!(px(&img, 4, 4), [0, 0, 0, 255]);
    assert_eq!(px(&img, 41, 16), [0, 0, 0, 255]);
}

/// A w×h texture of internal format `internal` loaded from u32 texels in
/// eGDTextureFormat 3 / eGDType 1 (0xAARRGGBB).
fn argb_texture(d: &WgpuDriver, internal: u32, w: u32, h: u32, texels: &[u32]) -> u32 {
    let t = d.create_texture(internal, w, h, 1, 0);
    let data: Vec<u8> = texels.iter().flat_map(|v| v.to_le_bytes()).collect();
    assert!(d.load_texture_level(t, 0, 0, 0, w, h, 3, 1, 0, &data));
    t
}

fn mul(a: u8, b: u8) -> u8 {
    ((u32::from(a) * u32::from(b) + 127) / 255).trunc::<u8>()
}

const CHECKER: [u32; 4] = [0xff10_2030, 0x80ff_0000, 0x8100_ff00, 0x0000_00ff];

/// Draws a 2×2 texture over a 32×32 quad at (8, 8) with nearest filtering.
fn textured_quad(d: &WgpuDriver, t: u32, env_mode: u32, rgba: [u8; 4]) {
    d.set_texture(t, 0);
    d.enable(5);
    d.tex_env_mode(0, 0, env_mode);
    draw_quads(d, &quad(8.0, 8.0, 40.0, 40.0, rgba));
}

/// (pixel inside each texel's quarter, texel value).
fn texel_probes() -> [((u32, u32), u32); 4] {
    [((12, 12), CHECKER[0]), ((36, 12), CHECKER[1]), ((12, 36), CHECKER[2]), ((36, 36), CHECKER[3])]
}

fn argb(v: u32) -> [u8; 4] {
    [(v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>(), (v >> 24) as u8]
}

#[test]
fn texture_replace_shows_the_texels() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 0.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    let t = argb_texture(&d, 4, 2, 2, &CHECKER);
    textured_quad(&d, t, 0, [255, 255, 255, 255]);
    let img = d.read_pixels();
    for ((x, y), v) in texel_probes() {
        assert_eq!(px(&img, x, y), argb(v), "({x}, {y})");
    }
}

#[test]
fn texture_modulate_multiplies_by_the_vertex_colour() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 0.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    let t = argb_texture(&d, 4, 2, 2, &CHECKER);
    let c = [128, 255, 64, 200];
    textured_quad(&d, t, 1, c);
    let img = d.read_pixels();
    for ((x, y), v) in texel_probes() {
        let tx = argb(v);
        let want = [mul(tx[0], c[0]), mul(tx[1], c[1]), mul(tx[2], c[2]), mul(tx[3], c[3])];
        assert!(close(px(&img, x, y), want, 1), "({x}, {y}): {:?} vs {want:?}", px(&img, x, y));
    }
}

#[test]
fn alpha_test_greater_half_drops_alpha_128() {
    let d = driver();
    d.clear_color(0.0, 0.0, 1.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    let t = argb_texture(&d, 4, 2, 2, &CHECKER);
    textured_quad(&d, t, 0, [255, 255, 255, 255]);
    let img = d.read_pixels();
    // AlphaFunc(GREATER, 0.5) → ALPHAREF 128 → GL ref 128/255: alpha 0x80
    // fails, 0x81 passes.
    assert_eq!(color_byte(0.5), 128);
    let blue = [0, 0, 255, 255];
    assert_eq!(px(&img, 12, 12), argb(CHECKER[0]));
    assert_eq!(px(&img, 36, 12), blue);
    assert_eq!(px(&img, 12, 36), argb(CHECKER[2]));
    assert_eq!(px(&img, 36, 36), blue);
}

#[test]
fn blending_src_alpha_inv_src_alpha() {
    let d = driver();
    d.clear_color(0.0, 0.0, 1.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    d.enable(4);
    let t = argb_texture(&d, 4, 2, 2, &CHECKER);
    textured_quad(&d, t, 0, [255, 255, 255, 255]);
    let img = d.read_pixels();
    for ((x, y), v) in texel_probes() {
        let s = argb(v);
        let a = f32::from(s[3]) / 255.0;
        let dst = [0.0, 0.0, 255.0, 255.0];
        let want: Vec<u8> =
            (0..4).map(|k| (f32::from(s[k]) * a + dst[k] * (1.0 - a)).round().trunc_sat::<u8>()).collect();
        let want = [want[0], want[1], want[2], want[3]];
        assert!(close(px(&img, x, y), want, 1), "({x}, {y}): {:?} vs {want:?}", px(&img, x, y));
    }
}

#[test]
fn colour_multiplier_lights_with_the_ambient_term() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    // GL lighting, no lights: ambient material (the vertex colour, tracked)
    // × light model ambient (the multiplier through the byte trick).
    d.color_multiplier(0.5, 0.25, 1.0);
    let c = [200, 100, 50, 255];
    draw_quads(&d, &quad(8.0, 8.0, 40.0, 40.0, c));
    let img = d.read_pixels();
    let amb = [color_byte(0.5).trunc::<u8>(), color_byte(0.25).trunc::<u8>(), color_byte(1.0).trunc::<u8>()];
    let want = [mul(c[0], amb[0]), mul(c[1], amb[1]), mul(c[2], amb[2]), 255];
    assert!(close(px(&img, 20, 20), want, 1), "{:?} vs {want:?}", px(&img, 20, 20));
}

#[test]
fn alpha_multiplier_replaces_the_vertex_alpha() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    d.enable(4);
    d.color_multiplier(1.0, 1.0, 1.0);
    d.alpha_multiplier(0.25);
    // Below 1 the diffuse colour (and with it the lit alpha) comes from the
    // material: alpha 0.25 whatever the vertex says.
    let c = [200, 100, 40, 255];
    draw_quads(&d, &quad(8.0, 8.0, 40.0, 40.0, c));
    let img = d.read_pixels();
    // glBlendFunc applies the same factors to alpha: 0.25·0.25 + 1·0.75.
    let want = [
        (200.0f32 * 0.25).round().trunc_sat::<u8>(),
        25,
        10,
        (255.0f32 * (0.25 * 0.25 + 0.75)).round().trunc_sat::<u8>(),
    ];
    assert!(close(px(&img, 20, 20), want, 1), "{:?} vs {want:?}", px(&img, 20, 20));
}

#[test]
fn viewport_maps_the_projection_and_scissors_draws_and_clears() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    // GL window coordinates: (16, 8) from the bottom left, 32×24.
    d.set_viewport(16, 8, 32, 24);
    d.clear_color(0.0, 1.0, 0.0, 1.0);
    d.clear(0x4000);
    let img = d.read_pixels();
    // Rows from the top: the box spans y = H-8-24 .. H-8.
    let top = H - 8 - 24;
    assert_eq!(px(&img, 16, top), [0, 255, 0, 255]);
    assert_eq!(px(&img, 47, top + 23), [0, 255, 0, 255]);
    assert_eq!(px(&img, 15, top + 5), [0, 0, 0, 255]);
    assert_eq!(px(&img, 48, top + 5), [0, 0, 0, 255]);
    assert_eq!(px(&img, 20, top - 1), [0, 0, 0, 255]);
    // The ortho projection still spans the full screen size, now squeezed
    // into the viewport: a quad covering the screen covers the viewport.
    draw_quads(&d, &quad(0.0, 0.0, W.to_f32_lossy(), H.to_f32_lossy(), [255, 0, 0, 255]));
    let img = d.read_pixels();
    assert_eq!(px(&img, 16, top), [255, 0, 0, 255]);
    assert_eq!(px(&img, 15, top), [0, 0, 0, 255]);
    d.set_viewport_full();
    assert_eq!(d.get_viewport(), framework::math::Rect::new(0, 0, W.cast_signed(), H.cast_signed()));
}

#[test]
fn sixteen_bit_internal_formats_quantize_like_the_mac() {
    let d = driver();
    ui_state(&d);
    d.disable(0);
    let texel = 0xc3_5a_a5_3c_u32;
    for (internal, want) in [
        // ARGB4444: top nibbles, expanded ×17.
        (2u32, [0x55, 0xaa, 0x33, 0xcc]),
        // ARGB1555: top 5 bits, expanded by bit replication; alpha 1 bit.
        (3, [(0x5a >> 3 << 3) | (0x5a >> 5), (0xa5 >> 3 << 3) | (0xa5 >> 5), (0x3c >> 3 << 3) | (0x3c >> 5), 255]),
        // RGB888 on the Mac is XRGB8888 (GL_RGB8): alpha reads 1.
        (1, [0x5a, 0xa5, 0x3c, 255]),
        // RGB565 also lands in XRGB8888 on a 32-bit screen.
        (0, [0x5a, 0xa5, 0x3c, 255]),
    ] {
        d.clear_color(0.0, 0.0, 0.0, 0.0);
        d.clear(0x4000);
        let t = argb_texture(&d, internal, 1, 1, &[texel]);
        textured_quad(&d, t, 0, [255, 255, 255, 255]);
        let img = d.read_pixels();
        assert_eq!(px(&img, 20, 20), want, "internal format {internal}");
    }
}

#[test]
fn quads_and_triangle_strips_through_draw_elements() {
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    let vs = quad(8.0, 8.0, 40.0, 40.0, [10, 20, 30, 255]);
    let b = bytes(&vs);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_elements(gd::prim::QUADS, 4, GDIndices::U16(&[0, 1, 2, 3]));
    let img = d.read_pixels();
    assert_eq!(px(&img, 20, 20), [10, 20, 30, 255]);
    // A strip 0,1,3,2 covers the same square.
    d.clear(0x4000);
    let vs2 = quad(8.0, 8.0, 40.0, 40.0, [40, 50, 60, 255]);
    let b2 = bytes(&vs2);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b2.as_ptr()) };
    d.draw_elements(gd::prim::TRIANGLE_STRIP, 4, GDIndices::U8(&[0, 1, 3, 2]));
    let img = d.read_pixels();
    assert_eq!(px(&img, 12, 36), [40, 50, 60, 255]);
    assert_eq!(px(&img, 36, 12), [40, 50, 60, 255]);
}

#[test]
fn a_texture_never_loaded_samples_its_zeroed_memory() {
    // CDirect3DDevice7::SetTexture creates the GL texture and marks it
    // dirty, so the first draw uploads the surface as it is: transparent
    // black. Alpha-tested quads of such a texture draw nothing.
    let d = driver();
    d.clear_color(0.0, 0.0, 1.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    let empty = d.create_texture(4, 8, 8, 1, 0);
    textured_quad(&d, empty, 1, [255, 255, 255, 255]);
    let img = d.read_pixels();
    assert_eq!(px(&img, 20, 20), [0, 0, 255, 255]);
    d.disable(0);
    textured_quad(&d, empty, 0, [255, 255, 255, 255]);
    let img = d.read_pixels();
    assert_eq!(px(&img, 20, 20), [0, 0, 0, 0]);
}

#[test]
fn queued_draws_keep_their_texture_when_later_draws_bind_others() {
    // A textured quad, then (same frame) a new texture bound and drawn:
    // the first quad must still show its own texels.
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    let t = argb_texture(&d, 4, 2, 2, &CHECKER);
    d.set_texture(t, 0);
    d.enable(5);
    d.tex_env_mode(0, 0, 0);
    let a = bytes(&quad(8.0, 8.0, 40.0, 40.0, [255, 255, 255, 255]));
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, a.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, 4);
    let other = d.create_texture(4, 4, 4, 1, 0);
    d.set_texture(other, 0);
    d.enable(0);
    d.tex_parameter(0, 1, 1);
    let b = bytes(&quad(44.0, 8.0, 60.0, 40.0, [255, 255, 255, 255]));
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 0, b.as_ptr()) };
    d.draw_elements(gd::prim::TRIANGLES, 6, GDIndices::U16(&[0, 1, 2, 0, 2, 3]));
    d.disable(0);
    d.flush();
    let img = d.read_pixels();
    for ((x, y), v) in texel_probes() {
        assert_eq!(px(&img, x, y), argb(v), "({x}, {y})");
    }
    assert_eq!(px(&img, 50, 20), [0, 0, 0, 255]);
}

#[test]
fn culling_keeps_the_faces_gl_calls_front() {
    // Enable(CULL_FACE) is D3DCULL_CW, which the Mac shim turns into
    // glFrontFace(GL_CCW) + GL_CULL_FACE (back faces culled): a triangle
    // counter-clockwise in GL window coordinates (y up) stays. Through the
    // default y-down projection that is (8,8), (8,24), (24,8).
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    d.enable(3);
    let c = [255, 255, 255, 255];
    let v = |x: f32, y: f32| Vertex { x, y, z: 0.25, rgba: c, u: 0.0, v: 0.0 };
    let tris = [v(8.0, 8.0), v(8.0, 24.0), v(24.0, 8.0), v(38.0, 8.0), v(54.0, 8.0), v(38.0, 24.0)];
    let b = bytes(&tris);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::TRIANGLES, 0, 6);
    d.flush();
    let img = d.read_pixels();
    assert_eq!(px(&img, 11, 11), [255, 255, 255, 255], "front face drawn");
    assert_eq!(px(&img, 41, 11), [0, 0, 0, 255], "back face culled");
    d.disable(3);
    d.draw_arrays(gd::prim::TRIANGLES, 0, 6);
    d.flush();
    let img = d.read_pixels();
    assert_eq!(px(&img, 41, 11), [255, 255, 255, 255], "no culling");
}

// ---------------------------------------------------------------- regions

fn quad_z(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, rgba: [u8; 4]) -> Vec<Vertex> {
    let mut q = quad(x0, y0, x1, y1, rgba);
    for v in &mut q {
        v.z = z;
    }
    q
}

/// Four opaque colour blocks, so moved rectangles show.
fn blocks(d: &WgpuDriver) {
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(d);
    d.disable(0);
    d.set_viewport_full();
    let (w, h) = (W.to_f32_lossy(), H.to_f32_lossy());
    let mut vs = quad(0.0, 0.0, w / 2.0, h / 2.0, [200, 20, 30, 255]);
    vs.extend(quad(w / 2.0, 0.0, w, h / 2.0, [20, 200, 30, 255]));
    vs.extend(quad(0.0, h / 2.0, w / 2.0, h, [30, 20, 200, 255]));
    vs.extend(quad(w / 2.0, h / 2.0, w, h, [220, 210, 40, 128]));
    draw_quads(d, &vs);
}

#[test]
fn colour_regions_save_and_restore_the_back_buffer() {
    let d = driver();
    blocks(&d);
    let before = d.read_pixels();
    let ext = d.query_buffer_region_extension().expect("buffer region extension");
    assert!(ext.buffer_region_enabled() && ext.can_do_partial_region_writes() && ext.can_do_offset_reads());
    let r = ext.new_buffer_region(buffer_region::COLOR);
    assert_eq!(r, 1);
    assert!(ext.is_buffer_region(r));
    assert!(ext.read_buffer_region(r, 0, 0, W.cast_signed(), H.cast_signed(), 0, 0));
    d.clear_color(0.0, 0.0, 1.0, 1.0);
    d.clear(0x4000);
    assert_ne!(d.read_pixels(), before);
    assert!(ext.draw_buffer_region(r, 0, 0, W.cast_signed(), H.cast_signed(), 0, 0));
    // Alpha included: the back buffer keeps what blending wrote.
    assert_eq!(d.read_pixels(), before);
    assert!(ext.delete_buffer_region(r));
    assert!(!ext.is_buffer_region(r));
}

#[test]
fn region_rectangles_are_top_left_based_and_move_pixels() {
    let d = driver();
    blocks(&d);
    let before = d.read_pixels();
    let ext = d.query_buffer_region_extension().unwrap();
    let r = ext.new_buffer_region(buffer_region::COLOR);
    // The 12×8 block at (26, 20) of the screen, kept at (3, 5) of the
    // region, then put at (40, 2).
    assert!(ext.read_buffer_region(r, 3, 5, 12, 8, 26, 20));
    assert!(ext.draw_buffer_region(r, 3, 5, 12, 8, 40, 2));
    let img = d.read_pixels();
    for (x, y) in [(0u32, 0u32), (11, 0), (0, 7), (11, 7), (5, 3)] {
        assert_eq!(px(&img, 40 + x, 2 + y), px(&before, 26 + x, 20 + y), "moved pixel ({x}, {y})");
    }
    assert_eq!(px(&img, 39, 2), px(&before, 39, 2));
    assert_eq!(px(&img, 40, 10), px(&before, 40, 10));
    // The screen check: no rectangle past it.
    assert!(!ext.read_buffer_region(r, 60, 0, 10, 10, 0, 0));
    assert!(!ext.draw_buffer_region(r, 0, 45, 10, 10, 0, 0));
}

#[test]
fn depth_regions_save_and_restore_the_z_buffer() {
    let d = driver();
    let depth_scene = |d: &WgpuDriver| {
        ui_state(d);
        d.disable(0);
        d.set_viewport_full();
        d.enable(1);
        d.depth_func(gd::test::LESS);
        d.depth_mask(true);
    };
    // The control: the far quad loses to the near one where they overlap.
    depth_scene(&d);
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear_depth(1.0);
    d.clear(0x5000);
    let near = quad_z(0.0, 0.0, W.to_f32_lossy() / 2.0, H.to_f32_lossy(), 0.25, [255, 0, 0, 255]);
    let far = quad_z(0.0, 0.0, W.to_f32_lossy(), H.to_f32_lossy(), 0.1, [0, 255, 0, 255]);
    draw_quads(&d, &near);
    draw_quads(&d, &far);
    let img = d.read_pixels();
    assert_eq!(px(&img, 10, 10), [255, 0, 0, 255]);
    assert_eq!(px(&img, 50, 10), [0, 255, 0, 255]);
    // The near quad's depth saved, the depth buffer cleared, the depth put
    // back: the far quad loses there again.
    d.clear(0x5000);
    draw_quads(&d, &near);
    let ext = d.query_buffer_region_extension().unwrap();
    let r = ext.new_buffer_region(buffer_region::DEPTH);
    assert_ne!(r, 0);
    assert!(ext.read_buffer_region(r, 0, 0, W.cast_signed(), H.cast_signed(), 0, 0));
    d.clear(0x5000);
    assert!(ext.draw_buffer_region(r, 0, 0, W.cast_signed(), H.cast_signed(), 0, 0));
    draw_quads(&d, &far);
    let img = d.read_pixels();
    assert_eq!(px(&img, 10, 10), [0, 0, 0, 255], "the restored depth rejects the far quad");
    assert_eq!(px(&img, 50, 10), [0, 255, 0, 255]);
    // No stencil surface on this device: those regions are never made.
    assert_eq!(ext.new_buffer_region(buffer_region::STENCIL), 0);
}

#[test]
fn copy_color_buffer_fills_an_argb8888_buffer() {
    let d = driver();
    d.clear_color(0.25, 0.5, 0.75, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    draw_quads(&d, &quad(8.0, 8.0, 24.0, 16.0, [200, 100, 50, 255]));
    let snap = d.query_snapshot_extension().expect("snapshot extension");
    let b: Rc<dyn BufferInterface> = PixelBuffer::new();
    let got = snap.copy_color_buffer(0, 0, W.cast_signed(), H.cast_signed(), Some(b.clone())).expect("a buffer");
    assert!(Rc::ptr_eq(&got, &b));
    assert_eq!((got.width(), got.height()), (W, H));
    assert_eq!(got.get_color_type(), BufferColorType::new(9, 32));
    assert_eq!(got.get_pixel(10, 10), 0xffc8_6432);
    assert_eq!(got.get_pixel(0, 0), 0xff40_80c0);
    assert_eq!(got.get_pixel(W - 1, H - 1), 0xff40_80c0);
    // A rectangle lands at the buffer's top left; the rest is black.
    let part: Rc<dyn BufferInterface> = PixelBuffer::new();
    assert!(part.init(20, 12, BufferColorType::new(9, 32)));
    let got = snap.copy_color_buffer(6, 6, 8, 4, Some(part)).unwrap();
    assert_eq!((got.width(), got.height()), (20, 12));
    assert_eq!(got.get_pixel(0, 0), 0xff40_80c0);
    assert_eq!(got.get_pixel(2, 2), 0xffc8_6432);
    assert_eq!(got.get_pixel(10, 2), 0xff00_0000);
    // Without GS() there is nothing to make a buffer with.
    assert!(snap.copy_color_buffer(0, 0, 4, 4, None).is_none());
}

// ----------------------------------------------------------- device loss

/// The framework's message server, registered where `cGDriver::Flush` looks
/// it up, with a subscriber keeping every type sent.
fn message_server() -> (graphic::wgpu_driver::gdriver::MessageServer, Rc<std::cell::RefCell<Vec<u32>>>) {
    use framework::message2::{MessageRef, MessageServer2, MessageTarget2Interface, TargetRef};
    struct Keep(Rc<std::cell::RefCell<Vec<u32>>>);
    impl MessageTarget2Interface for Keep {
        fn do_message(&self, msg: &MessageRef) -> bool {
            self.0.borrow_mut().push(msg.get_type());
            true
        }
    }
    let server: graphic::wgpu_driver::gdriver::MessageServer = MessageServer2::new();
    let kept = Rc::new(std::cell::RefCell::new(Vec::new()));
    let target: TargetRef = Rc::new(Keep(kept.clone()));
    server.add_notification(&target, 0);
    graphic::services::register(framework::accessor::SVC_MESSAGE_SERVER2.service_id, server.clone());
    (server, kept)
}

/// `Initialize3DEnvironment`'s projection (pixel coordinates, y down).
fn pixel_projection(d: &WgpuDriver) {
    d.matrix_mode(1);
    let ortho = [
        2.0 / W.to_f32_lossy(),
        0.0,
        0.0,
        0.0,
        0.0,
        -2.0 / H.to_f32_lossy(),
        0.0,
        0.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        -1.0,
        1.0,
        0.0,
        1.0,
    ];
    d.load_matrix(&ortho);
    d.matrix_mode(0);
}

#[test]
fn a_lost_wgpu_device_runs_the_drivers_loss_and_restore() {
    use graphic::wgpu_driver::gdriver::{
        MSG_FLUSH_BUFFER_CACHES, MSG_GDRIVER_DEVICE_LOST, MSG_GDRIVER_DEVICE_RESTORED,
    };
    let (server, kept) = message_server();
    let d = driver();
    d.clear_color(0.0, 0.0, 0.0, 0.0);
    d.clear(0x4000);
    ui_state(&d);
    d.disable(0);
    let t = argb_texture(&d, 4, 2, 2, &CHECKER);
    textured_quad(&d, t, 0, [255, 255, 255, 255]);
    let before = d.read_pixels();
    assert_eq!(px(&before, 12, 12), argb(CHECKER[0]));
    let ext = d.query_buffer_region_extension().unwrap();
    let r = ext.new_buffer_region(buffer_region::COLOR);
    assert!(ext.read_buffer_region(r, 0, 0, W.cast_signed(), H.cast_signed(), 0, 0));

    // The GPU device goes away.
    d.with_state(|g| {
        use graphic::wgpu_driver::d3d::DirectDraw;
        g.dev.sink.device.destroy();
        let _ = g.dev.sink.device.poll(wgpu::PollType::wait_indefinitely());
        // TestCooperativeLevel fails until the driver has shut the device
        // down (asked again, as AllocateVertexBuffer does, it still fails).
        assert!(g.dev.test_cooperative_level() < 0);
        assert!(g.dev.test_cooperative_level() < 0);
    });
    assert!(d.is_device_ready());
    d.flush();
    server.on_tick(0);
    assert_eq!(*kept.borrow(), [MSG_GDRIVER_DEVICE_LOST]);
    assert!(!d.is_device_ready());
    d.with_state(|g| {
        use graphic::wgpu_driver::d3d::DirectDraw;
        assert_eq!(g.dev.test_cooperative_level(), 0, "restorable once shut down");
        assert!(g.device_lost && g.device_stub);
        assert!(g.render_target.is_none() && g.z_buffer.is_none() && g.primary.is_none());
        assert!(!g.prims.is_started());
        assert!(g.tex.handles.iter().all(|h| h.surface.is_none()));
    });
    // Lost (until the next Flush): draws, regions and snapshots do
    // nothing, reads are blank.
    let b = bytes(&quad(0.0, 0.0, 8.0, 8.0, [255, 0, 0, 255]));
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, 4);
    d.clear(0x4000);
    assert_eq!(ext.new_buffer_region(buffer_region::COLOR), 0);
    assert!(d.query_snapshot_extension().unwrap().copy_color_buffer(0, 0, 4, 4, None).is_none());
    assert!(d.read_pixels().iter().all(|&b| b == 0));

    // The next Flush restores: a new device, the textures remade blank,
    // the buffer caches told to reload.
    kept.borrow_mut().clear();
    d.flush();
    server.on_tick(0);
    assert_eq!(*kept.borrow(), [MSG_FLUSH_BUFFER_CACHES, MSG_GDRIVER_DEVICE_RESTORED]);
    assert!(d.is_device_ready());
    d.with_state(|g| {
        assert!(!g.device_lost && !g.device_stub);
        assert!(g.render_target.is_some() && g.z_buffer.is_some());
        assert!(g.tex.handles[t as usize].surface.is_some());
    });
    d.flush();
    // The device draws again. It is a new one: its matrices are the
    // identity until loaded (the restore sets the default render states
    // only; the graphic system's UI mode loads a projection every frame),
    // and the texture is reloaded as a buffer cache would.
    pixel_projection(&d);
    d.clear(0x4000);
    let data: Vec<u8> = CHECKER.iter().flat_map(|v| v.to_le_bytes()).collect();
    assert!(d.load_texture_level(t, 0, 0, 0, 2, 2, 3, 1, 0, &data));
    ui_state(&d);
    d.disable(0);
    textured_quad(&d, t, 0, [255, 255, 255, 255]);
    let after = d.read_pixels();
    for ((x, y), v) in texel_probes() {
        assert_eq!(px(&after, x, y), argb(v), "texel at ({x}, {y})");
    }
    // The region made before the loss keeps its saved pixels and draws
    // them on the new device.
    d.clear(0x4000);
    assert!(ext.draw_buffer_region(r, 0, 0, W.cast_signed(), H.cast_signed(), 0, 0));
    assert_eq!(d.read_pixels(), before);
}

/// A mode set between the loss and the restore: the old context is shut
/// down on the lost device, the new one is made on a new device (the `GDriver`
/// keeps f2ed, as the original's `SetVideoMode` does), and the next Flush
/// still runs the restore.
#[test]
fn a_mode_set_while_lost_makes_its_context_on_a_new_device() {
    use graphic::wgpu_driver::d3d::DirectDraw;
    use graphic::wgpu_driver::gdriver::{
        MSG_FLUSH_BUFFER_CACHES, MSG_GDRIVER_DEVICE_LOST, MSG_GDRIVER_DEVICE_RESTORED,
    };
    let (server, kept) = message_server();
    let d = driver();
    d.with_state(|g| {
        g.dev.sink.device.destroy();
        let _ = g.dev.sink.device.poll(wgpu::PollType::wait_indefinitely());
    });
    d.flush();
    assert!(!d.is_device_ready());
    d.with_state(|g| assert!(g.dev.sink.lost() && g.dev.test_cooperative_level() == 0));
    let n = d.count_video_modes();
    assert!(d.set_video_mode(n.cast_signed() - 1, std::ptr::null_mut(), true, false));
    d.with_state(|g| {
        assert!(!g.dev.sink.lost(), "the new context has a new device");
        assert_eq!(g.dev.test_cooperative_level(), 0);
        assert!(g.device_lost && !g.device_stub);
    });
    assert!(!d.is_device_ready());
    d.flush();
    server.on_tick(0);
    assert_eq!(*kept.borrow(), [MSG_GDRIVER_DEVICE_LOST, MSG_FLUSH_BUFFER_CACHES, MSG_GDRIVER_DEVICE_RESTORED]);
    assert!(d.is_device_ready());
    d.flush();
    pixel_projection(&d);
    d.clear_color(0.0, 0.0, 0.0, 1.0);
    d.clear(0x4000);
    ui_state(&d);
    draw_quads(&d, &quad(8.0, 8.0, 40.0, 24.0, [200, 100, 50, 255]));
    let img = d.read_pixels();
    assert_eq!(px(&img, 20, 16), [200, 100, 50, 255]);
    assert_eq!(px(&img, 4, 4), [0, 0, 0, 255]);
}
