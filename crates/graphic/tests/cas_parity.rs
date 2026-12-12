//! This exists only in Avenue: the measurement harness that lets a package own its sharpening. Visual Clarity
//! ships contrast adaptive sharpening as its own post shader (strength in `params[0].x`, set with
//! `SetShaderParam`); before the engine's built-in CAS hint can retire, the package pass must draw what the
//! built-in draws on identical frames, and its cost must be known: one post pass more than the compositor
//! route (the built-in sharpening inside the composite pass), and the GPU time of that pass when the adapter
//! can time it. See docs/WASM-MODDING-PLAN.md (Visual Clarity) and docs/ARCHITECTURE.md, "Where 1:1 applies".

use std::sync::Arc;

use graphic::wgpu_driver::compositor::{Compositor, D3_FORMAT, SharedGpu, UiFrame};
use graphic::wgpu_driver::gl_state::{DrawCall, GlState, gl};
use graphic::wgpu_driver::mac_device::RenderSink;
use graphic::wgpu_driver::render::Renderer;
use graphic::wgpu_driver::vertex::CanonicalVertex;
use graphic::wgpu_driver::{CAS_SHARPEN_POST_WGSL, FrameBlock, ModShaderSpec};

/// The package's shader as Visual Clarity ships it.
const PACKAGE_CAS_WGSL: &str = include_str!("fixtures/visual-clarity-cas.wgsl");

const W: u32 = 32;
const H: u32 = 24;
/// The strength Visual Clarity ships by default.
const STRENGTH: f32 = 0.35;

/// A quad from x = `x0` to `x1` and y = `y0` to `y1` (NDC) at eye z -0.5, one colour.
fn rect(x0: f32, x1: f32, y0: f32, y1: f32, rgba: [u8; 4]) -> Vec<CanonicalVertex> {
    let z = -0.5f32;
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .map(|(x, y)| CanonicalVertex([x.to_bits(), y.to_bits(), z.to_bits(), u32::from_le_bytes(rgba), 0, 0, 0, 0]))
        .to_vec()
}

/// The strip scene of `mod_shaders.rs` (a grey quad on the clear colour) with strips whose edges reach near 0
/// and near 1, so the adaptive weight is exercised from full to none.
// The renderer's draw call takes the state in an `Arc`; the state type is not `Send`.
#[allow(clippy::arc_with_non_send_sync)]
fn scene(r: &mut Renderer, w: u32, h: u32) {
    let st = GlState::new(w.cast_signed(), h.cast_signed());
    RenderSink::clear(r, &st, Some([0.1, 0.2, 0.3, 1.0]), Some(0.5));
    let strips = [
        rect(-0.75, 0.75, -0.75, 0.75, [96, 128, 160, 255]),
        rect(-0.5, -0.2, -0.5, 0.5, [250, 245, 240, 255]),
        rect(0.1, 0.35, -0.6, 0.2, [8, 12, 4, 255]),
        rect(0.5, 0.6, -0.3, 0.6, [200, 30, 90, 255]),
    ];
    for vertices in strips {
        let st = GlState::new(w.cast_signed(), h.cast_signed());
        RenderSink::draw(r, DrawCall { state: Arc::new(st), prim: gl::TRIANGLE_FAN, vertices, indices: None });
    }
}

fn block(strength: f32) -> FrameBlock {
    let mut b = FrameBlock::default();
    b.params[0] = [strength, 0.0, 0.0, 0.0];
    b
}

/// A `w`×`h` renderer with `post` as its one post pass (none: no mod shaders).
fn renderer(w: u32, h: u32, post: Option<&str>) -> Renderer {
    let mut r = Renderer::new_headless(w, h).expect("a wgpu adapter");
    if let Some(src) = post {
        r.install_mod_shaders(&ModShaderSpec { post: vec![src.into()], ..Default::default() }).unwrap();
    }
    r
}

/// One presented frame at `strength` and the post passes it took.
fn presented(r: &mut Renderer, strength: f32, w: u32, h: u32) -> (Vec<u8>, u64) {
    r.set_frame_block(block(strength));
    r.take_draw_stats();
    scene(r, w, h);
    let img = r.read_presented_pixels();
    (img, r.take_draw_stats().post_passes)
}

/// The largest per-channel difference over the colour channels, and how many colour bytes differ.
fn rgb_diff(a: &[u8], b: &[u8]) -> (u8, usize) {
    assert_eq!(a.len(), b.len());
    let pairs = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .flat_map(|(p, q)| (0..3).map(move |c| p[c].abs_diff(q[c])));
    pairs.fold((0, 0), |(max, n), d| (max.max(d), n + usize::from(d != 0)))
}

/// The post chain's GPU time after one more frame at `strength`: polls until the timestamps of a timed frame
/// arrived (waiting for the GPU, never sleeping); None when the adapter has no timestamp queries.
fn post_gpu_ms(r: &mut Renderer, strength: f32, w: u32, h: u32) -> Option<f32> {
    for _ in 0..8 {
        presented(r, strength, w, h);
        let _ = r.last_post_gpu_ms();
        let _ = r.device.poll(wgpu::PollType::wait_indefinitely());
        if let Some(ms) = r.last_post_gpu_ms() {
            return Some(ms);
        }
    }
    None
}

fn report_ms(what: &str, ms: Option<f32>) {
    match ms {
        Some(ms) => println!("{what}: {ms:.4} ms on the GPU"),
        None => println!("{what}: gpu time unavailable"),
    }
}

/// Behaviour: on identical frames the package's CAS post shader and the built-in CAS preset agree within one
/// 8-bit step per channel at Visual Clarity's strength (0.35), which visibly sharpens the frame, and are
/// byte-identical to the unsharpened frame at strength 0; each takes exactly one post pass per frame.
/// Why: port-only; the package must own sharpening without changing what players see before the built-in
/// hint can retire.
#[test]
fn package_cas_matches_builtin_within_one_lsb() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let (base, base_passes) = presented(&mut renderer(W, H, None), 0.0, W, H);
    assert_eq!(base_passes, 0, "no mod shaders: no post pass");
    let mut a = renderer(W, H, Some(CAS_SHARPEN_POST_WGSL));
    let mut b = renderer(W, H, Some(PACKAGE_CAS_WGSL));

    let (a0, a0_passes) = presented(&mut a, 0.0, W, H);
    let (b0, b0_passes) = presented(&mut b, 0.0, W, H);
    assert_eq!((a0_passes, b0_passes), (1, 1), "post passes A, B at strength 0");
    assert_eq!(a0, base, "built-in at strength 0 is the frame");
    assert_eq!(b0, base, "package at strength 0 is the frame");

    let (a1, a1_passes) = presented(&mut a, STRENGTH, W, H);
    let (b1, b1_passes) = presented(&mut b, STRENGTH, W, H);
    assert_eq!((a1_passes, b1_passes), (1, 1), "post passes A, B at {STRENGTH}");
    let (sharpened_max, sharpened_bytes) = rgb_diff(&a1, &base);
    assert!(
        sharpened_max >= 4 && sharpened_bytes >= 32,
        "the built-in sharpens: max {sharpened_max}, {sharpened_bytes} bytes"
    );
    let (max, bytes) = rgb_diff(&a1, &b1);
    println!(
        "strength {STRENGTH}: package vs built-in max channel diff {max}, {bytes} of {} colour bytes differ \
         (sharpening moved {sharpened_bytes} bytes by up to {sharpened_max})",
        W * H * 3
    );
    assert!(max <= 1, "package vs built-in: max channel diff {max} ({bytes} bytes differ)");
    assert!(a1.as_chunks::<4>().0.iter().zip(b1.as_chunks::<4>().0).all(|(p, q)| p[3] == q[3]), "alpha kept");
}

/// Behaviour: the package route costs exactly one post pass more than the compositor route (the built-in
/// sharpening inside the composite pass, which adds none), and draws what the compositor route draws within
/// one 8-bit step; the post chain's GPU time is reported when the adapter has timestamp queries (and only
/// then), and deterministic runs never time it.
/// Why: port-only; retiring the built-in hint trades a free in-composite filter for a pass of the package's,
/// so the cost is measured, never assumed.
#[test]
fn package_route_costs_one_pass_over_the_compositor_route() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    // Compositor route: the renderer runs no post pass; the composite pass sharpens the 3D layer.
    let mut plain = renderer(W, H, None);
    let (base, compositor_passes) = presented(&mut plain, STRENGTH, W, H);
    assert_eq!(compositor_passes, 0);
    let g = SharedGpu::headless().expect("a wgpu adapter");
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let tex = g.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("cas parity 3d"),
        size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: D3_FORMAT,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    g.queue.write_texture(
        tex.as_image_copy(),
        &base,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(W * 4), rows_per_image: None },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    comp.stage_3d(&tex);
    let holes = vec![0u8; (W * H * 4) as usize];
    comp.commit(Some(&UiFrame { width: W, height: H, stride: W * 4, bytes: &holes, dirty: &[[0, 0, W, H]] }), true);
    comp.set_cas_strength(STRENGTH);
    let composited = comp.read_composite(W, H);

    // Package route: one post pass of the package's, the composite pass without sharpening.
    let mut pkg = renderer(W, H, Some(PACKAGE_CAS_WGSL));
    let (packaged, package_passes) = presented(&mut pkg, STRENGTH, W, H);
    assert_eq!(package_passes, compositor_passes + 1, "the package route costs exactly one pass more");
    let (max, bytes) = rgb_diff(&packaged, &composited);
    println!("package route vs compositor route: max channel diff {max}, {bytes} colour bytes differ");
    assert!(max <= 1, "package route vs compositor route: max channel diff {max}");

    // GPU time of the extra pass at a real window size (the compositor route's in-pass cost has no timer).
    let (tw, th) = (1280, 720);
    let mut timed_pkg = renderer(tw, th, Some(PACKAGE_CAS_WGSL));
    let mut timed_builtin = renderer(tw, th, Some(CAS_SHARPEN_POST_WGSL));
    let supported = timed_pkg.gpu_timing_supported();
    let pkg_ms = post_gpu_ms(&mut timed_pkg, STRENGTH, tw, th);
    let builtin_ms = post_gpu_ms(&mut timed_builtin, STRENGTH, tw, th);
    report_ms("package CAS post pass at 1280x720", pkg_ms);
    report_ms("built-in CAS post pass at 1280x720", builtin_ms);
    if supported {
        for (what, ms) in [("package", pkg_ms), ("built-in", builtin_ms)] {
            let ms = ms.unwrap_or_else(|| panic!("{what}: the adapter times passes but no post time arrived"));
            assert!(ms.is_finite() && ms > 0.0, "{what}: {ms} ms");
        }
    } else {
        assert_eq!((pkg_ms, builtin_ms), (None, None), "no timestamp queries: no number");
    }
    assert_eq!(plain.last_post_gpu_ms(), None, "no post chain: nothing timed");

    let det_mode = framework::clock::deterministic_on_this_thread(true);
    let mut det = renderer(W, H, Some(PACKAGE_CAS_WGSL));
    let det_ms = post_gpu_ms(&mut det, STRENGTH, W, H);
    drop(det_mode);
    assert_eq!(det_ms, None, "deterministic runs never time the post chain");
}
