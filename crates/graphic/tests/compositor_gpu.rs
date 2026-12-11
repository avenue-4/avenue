//! The front end's GPU frame (`graphic::wgpu_driver::compositor`, port-only plumbing): the
//! software GUI drawn as the UI layer (premultiplied alpha, holes where the 3D shows) and
//! composited over the driver's 3D on the GPU must give what the old CPU path gave, where the
//! old path wrote the 3D into the software screen and drew the GUI over it:
//!
//! - bit for bit where the GUI is opaque and where there is no GUI;
//! - within one step of 8 bits where the GUI blends over the 3D (the old integer blend against
//!   the "over" rule of premultiplied alpha);
//! - the normal frame path makes no GPU-to-CPU copy; the game's readbacks on the shared device
//!   are the same bytes as on a device of its own.

use std::rc::Rc;

use framework::cast::*;
use framework::math::Rect;
use graphic::draw::system::register_draw_system;
use graphic::draw::{DrawContextInterface, DrawSystemImpl};
use graphic::simgl::driver::{GDriverInterface, gd};
use graphic::wgpu_driver::WgpuDriver;
use graphic::wgpu_driver::compositor::{Compositor, D3_FORMAT, SharedGpu, UiFrame, composite_cpu, read_texture};
use graphic::wgpu_driver::render::readback_count_on_this_thread;
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct};

const W: u32 = 40;
const H: u32 = 28;

fn gpu() -> SharedGpu {
    SharedGpu::headless().expect("a wgpu adapter")
}

fn draw_system() -> Rc<DrawSystemImpl> {
    let ds = DrawSystemImpl::new();
    ds.init();
    register_draw_system(&ds);
    ds
}

/// A W×H X8R8G8B8 screen as av_win makes it (a draw-system private buffer) and its context.
fn screen(ds: &DrawSystemImpl) -> (Rc<dyn BufferInterface>, Rc<dyn DrawContextInterface>) {
    let b = ds.create_private_draw_buffer(W.cast_signed(), H.cast_signed(), ct::XRGB8888, 1).expect("private buffer");
    let ctx = b.get_context().unwrap();
    (b.as_buffer(), ctx)
}

/// The 3D frame: a pattern every pixel of which differs from its neighbours (RGBA8).
fn frame_3d(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            [
                (i.wrapping_mul(7)).trunc::<u8>(),
                (i.wrapping_mul(13) + 40).trunc::<u8>(),
                (255u32.wrapping_sub(i * 3)).trunc::<u8>(),
                255,
            ]
        })
        .collect()
}

/// The screen's raw pixels (B G R A bytes, as the layer is uploaded).
fn raw(b: &dyn BufferInterface) -> Vec<u8> {
    b.lock(0x800);
    let (bits, stride) = (b.get_color_surface_bits(), b.get_color_surface_stride().wrap::<usize>());
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "pointer offset and slice per row")]
    // SAFETY: `bits` is the locked buffer's surface, `H` rows of `stride` bytes, each at least `W * 4` bytes long,
    // and stays locked until `unlock` below.
    let out = (0..H as usize)
        .flat_map(|y| unsafe { std::slice::from_raw_parts(bits.add(y * stride), W as usize * 4) }.to_vec())
        .collect();
    b.unlock(0x800);
    out
}

fn write_raw(b: &dyn BufferInterface, px: impl Fn(u32, u32) -> u32) {
    b.lock(0x800);
    let (bits, stride) = (b.get_color_surface_bits(), b.get_color_surface_stride().wrap::<usize>());
    for y in 0..H {
        for x in 0..W {
            #[allow(clippy::multiple_unsafe_ops_per_block, reason = "pointer offset and the unaligned store")]
            // SAFETY: `bits` is the locked buffer's surface; the pixel at (x, y) lies inside its `H` rows of `stride`
            // bytes.
            unsafe {
                (bits.add(y as usize * stride + x as usize * 4).cast::<u32>()).write_unaligned(px(x, y));
            };
        }
    }
    b.unlock(0x800);
}

/// What the GUI draws in the tests: an opaque fill, a translucent fill, a translucent blt of a
/// bitmap with per-pixel alpha (modulated), and an opaque blt of an ARGB bitmap whose alpha
/// is 0 in places (a copy: the old screen showed its colour).
fn draw_gui(ctx: &dyn DrawContextInterface) {
    ctx.set_alpha_blend(0);
    ctx.set_color(0xff80_4020);
    ctx.fill(&Rect::new(2, 2, 14, 10));
    ctx.set_alpha_blend(1);
    ctx.set_color(0x8010_e0a0);
    ctx.fill(&Rect::new(8, 6, 26, 18));
    let bmp = PixelBuffer::new();
    bmp.init(8, 6, BufferColorType::new(ct::ARGB8888, 32));
    for y in 0..6 {
        for x in 0..8 {
            bmp.set_pixel(x, y, (x * 32) << 24 | 0x00c0_3060 | (y * 9));
        }
    }
    let bmp: Rc<dyn BufferInterface> = bmp;
    ctx.set_color(0xffff_ffff);
    ctx.set_blt_modulate(true);
    ctx.blt(&bmp, &Rect::new(0, 0, 8, 6), &Rect::new(20, 12, 28, 18));
    ctx.set_blt_modulate(false);
    ctx.set_alpha_blend(0);
    ctx.blt(&bmp, &Rect::new(0, 0, 8, 6), &Rect::new(30, 20, 38, 26));
    ctx.flush();
}

/// A texture holding `rgba` that the compositor stages as the driver's target.
fn texture(g: &SharedGpu, w: u32, h: u32, rgba: &[u8]) -> wgpu::Texture {
    let t = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: D3_FORMAT,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    g.queue.write_texture(
        t.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    t
}

/// BGRA (the screen) to RGBA, opaque.
fn rgba_of(bgra: &[u8]) -> Vec<u8> {
    bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect()
}

/// The old path (3D written into the screen opaque, the GUI over it) and the new one (layer:
/// holes, the GUI, GPU composite) for the same inputs: `(old, layer, composite)`.
fn both_paths(g: &SharedGpu, comp: &Compositor) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let ds = draw_system();
    let d3 = frame_3d(W, H);
    let (old, octx) = screen(&ds);
    write_raw(&*old, |x, y| {
        let i = ((y * W + x) * 4) as usize;
        0xff00_0000 | u32::from(d3[i]) << 16 | u32::from(d3[i + 1]) << 8 | u32::from(d3[i + 2])
    });
    draw_gui(&*octx);
    let (new, nctx) = screen(&ds);
    assert!(new.set_alpha_layer(true));
    write_raw(&*new, |_, _| 0);
    draw_gui(&*nctx);
    let layer = raw(&*new);
    comp.stage_3d(&texture(g, W, H, &d3));
    comp.commit(Some(&UiFrame { width: W, height: H, stride: W * 4, bytes: &layer, dirty: &[] }), true);
    (rgba_of(&raw(&*old)), layer, comp.read_composite(W, H))
}

#[test]
fn the_gpu_composite_equals_the_old_cpu_composite() {
    let g = gpu();
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let (old, layer, got) = both_paths(&g, &comp);
    let (mut exact, mut blended) = (0, 0);
    for i in 0..(W * H) as usize {
        let a = layer[i * 4 + 3];
        let (o, n) = (&old[i * 4..i * 4 + 3], &got[i * 4..i * 4 + 3]);
        if a == 0 || a == 255 {
            assert_eq!(
                o,
                n,
                "pixel ({}, {}), layer alpha {a}: bit for bit",
                i.trunc::<u32>() % W,
                i.trunc::<u32>() / W
            );
            exact += 1;
        } else {
            assert!(
                o.iter().zip(n).all(|(x, y)| x.abs_diff(*y) <= 1),
                "pixel ({}, {}) alpha {a}: {o:?} vs {n:?}",
                i.trunc::<u32>() % W,
                i.trunc::<u32>() / W
            );
            blended += 1;
        }
    }
    // The inputs reach every case.
    assert!(exact > 0 && blended > 0, "{exact} exact, {blended} blended");
    assert!(layer.as_chunks::<4>().0.iter().any(|p| p[3] == 0) && layer.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
}

/// The CPU composite (screenshots of GPU-composed frames) is the shader's, byte for byte.
#[test]
fn the_cpu_composite_is_the_shaders() {
    let g = gpu();
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let (_, layer, got) = both_paths(&g, &comp);
    let d3 = frame_3d(W, H);
    assert_eq!(got, composite_cpu(&layer, W, H, Some((&d3, W, H)), W, H));
}

/// Behaviour: a GUI pixel blended over the 3D gives `ui + round(d3 * (255 - a) / 255)` (clamped to
/// 255) per channel on the GPU, on every backend, and the CPU composite gives the same bytes.
/// Why: with a float blend, UI red 8 at alpha 128 over 3D red 254 is 134.502, and DX12/Vulkan
/// stored 134 where the CPU composite (screenshots of GPU frames) gave 135. The first pixel is
/// that case; the rest sweep alpha, UI and 3D values.
#[test]
fn blends_round_the_same_on_every_backend() {
    let g = gpu();
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let (w, h) = (64u32, 64u32);
    let (mut ui, mut d3, mut want) = (Vec::new(), Vec::new(), Vec::new());
    let blend = |c: u32, a: u32, d: u32| (c + (d * (255 - a) + 127) / 255).min(255).trunc::<u8>();
    for i in 0..w * h {
        let a = if i == 0 { 128 } else { i % 256 };
        let c = if i == 0 { 8 } else { (i * 7) % (a + 1) };
        let d = if i == 0 { 254 } else { (i * 31 + i / 256 * 17) % 256 };
        let (cg, db) = (c / 2, d / 3);
        ui.extend([c.trunc::<u8>(), cg.trunc::<u8>(), c.trunc::<u8>(), a.trunc::<u8>()]);
        d3.extend([d.trunc::<u8>(), (255 - d).trunc::<u8>(), db.trunc::<u8>(), 255]);
        want.extend([blend(c, a, d), blend(cg, a, 255 - d), blend(c, a, db), 255]);
    }
    comp.stage_3d(&texture(&g, w, h, &d3));
    comp.commit(Some(&UiFrame { width: w, height: h, stride: w * 4, bytes: &ui, dirty: &[] }), true);
    let got = comp.read_composite(w, h);
    assert_eq!(&got[..4], &[135, 4, 50, 255], "UI 8 at alpha 128 over 3D 254");
    assert_eq!(composite_cpu(&ui, w, h, Some((&d3, w, h)), w, h), want, "the CPU composite");
    let diff = got.iter().zip(&want).position(|(a, b)| a != b);
    assert_eq!(diff, None, "first differing byte of the GPU composite");
}

/// Where the GUI drew nothing on the layer and nothing blends, the layer is the old screen's
/// colour: without 3D (no hole was made) the old screen and the composite are the same bytes.
#[test]
fn without_3d_the_composite_is_the_screen() {
    let g = gpu();
    let ds = draw_system();
    let (old, octx) = screen(&ds);
    write_raw(&*old, |_, _| 0xff00_0000);
    draw_gui(&*octx);
    let (new, nctx) = screen(&ds);
    new.set_alpha_layer(true);
    write_raw(&*new, |_, _| 0xff00_0000);
    draw_gui(&*nctx);
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let layer = raw(&*new);
    comp.commit(Some(&UiFrame { width: W, height: H, stride: W * 4, bytes: &layer, dirty: &[] }), false);
    assert_eq!(comp.read_composite(W, H), rgba_of(&raw(&*old)));
    assert!(layer.as_chunks::<4>().0.iter().all(|p| p[3] == 255), "every layer pixel opaque");
}

/// At a render scale of 2 the 3D layer has twice the resolution: a hole shows each of its
/// texels, the GUI's pixel covers its 2x2 block (the window at the physical size).
#[test]
fn at_scale_2_holes_show_the_high_resolution_3d() {
    let g = gpu();
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let (w, h) = (4u32, 2u32);
    let ui: Vec<u8> = (0..w * h).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 0] } else { [30, 20, 10, 255] }).collect();
    let d3 = frame_3d(w * 2, h * 2);
    comp.stage_3d(&texture(&g, w * 2, h * 2, &d3));
    comp.commit(Some(&UiFrame { width: w, height: h, stride: w * 4, bytes: &ui, dirty: &[] }), true);
    let got = comp.read_composite(w * 2, h * 2);
    for y in 0..h * 2 {
        for x in 0..w * 2 {
            let o = ((y * w * 2 + x) * 4) as usize;
            let want: [u8; 3] =
                if ((y / 2) * w + x / 2) % 2 == 0 { [d3[o], d3[o + 1], d3[o + 2]] } else { [10, 20, 30] };
            assert_eq!(&got[o..o + 3], &want, "({x}, {y})");
        }
    }
    assert_eq!(got, composite_cpu(&ui, w, h, Some((&d3, w * 2, h * 2)), w * 2, h * 2));
}

/// Only the dirty rectangles are uploaded: a pixel changed outside them stays as it was.
#[test]
fn commit_uploads_the_dirty_rectangles_only() {
    let g = gpu();
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let mut ui = vec![255u8; (W * H * 4) as usize];
    comp.commit(Some(&UiFrame { width: W, height: H, stride: W * 4, bytes: &ui, dirty: &[] }), false);
    for p in ui.as_chunks_mut::<4>().0 {
        p[0] = 0;
    }
    comp.commit(Some(&UiFrame { width: W, height: H, stride: W * 4, bytes: &ui, dirty: &[[4, 3, 5, 2]] }), false);
    let got = comp.read_composite(W, H);
    for y in 0..H {
        for x in 0..W {
            let inside = (4..9).contains(&x) && (3..5).contains(&y);
            let b = got[((y * W + x) * 4 + 2) as usize];
            assert_eq!(b, if inside { 0 } else { 255 }, "({x}, {y})");
        }
    }
    let s = comp.take_stats();
    assert_eq!(s.ui_bytes, u64::from(W * H * 4 + 5 * 2 * 4));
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

/// A clear and an untextured quad (the state set up when render-to-sim drawing resumes).
fn draw_scene(d: &WgpuDriver) {
    d.clear_color(0.1, 0.2, 0.3, 1.0);
    d.clear(0x4000);
    d.disable(4);
    d.disable(0);
    d.disable(5);
    d.disable(1);
    d.blend_func(gd::blend::SRC_ALPHA, gd::blend::INV_SRC_ALPHA);
    d.matrix_mode(0);
    d.load_identity();
    let b = quad(5.0, 4.0, 40.0, 30.0, [200, 60, 20, 255]);
    // SAFETY: the vertex bytes are a live local buffer of whole vertices at the stride passed, alive until the draw
    // calls that read it return.
    unsafe { d.interleaved_arrays(10, 24, b.as_ptr()) };
    d.draw_arrays(gd::prim::QUADS, 0, 4);
    d.flush();
}

/// The normal frame path (driver target -> staged 3D -> commit -> render) copies nothing to the
/// CPU; the game's own glReadPixels on the shared device reads what a driver on a device of
/// its own reads, byte for byte. The copies are counted on this thread (the drivers here render on
/// it, which the count after the game's readback shows), so tests beside it do not move the count.
#[test]
fn the_frame_path_makes_no_readback_and_game_readbacks_are_unchanged() {
    let g = gpu();
    let shared = WgpuDriver::new_shared_display_ready(&g, vec![(64, 48, 32)], (64, 48));
    draw_scene(&shared);
    let comp = Compositor::new(g.device.clone(), g.queue.clone());
    let before = readback_count_on_this_thread();
    let (target, device, queue) = shared.submitted_target().expect("a context");
    comp.set_device(&device, &queue);
    comp.stage_3d(&target);
    comp.commit(None, true);
    let out = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 64, height: 48, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    comp.render(&out.create_view(&wgpu::TextureViewDescriptor::default()), wgpu::TextureFormat::Bgra8Unorm, 64, 48);
    assert_eq!(readback_count_on_this_thread(), before, "no GPU-to-CPU copy in the frame path");
    // The window got the 3D (the composite's own readback, outside the frame path).
    let shown = read_texture(&g.device, &g.queue, &out, 64, 48);
    let own = WgpuDriver::new_headless_ready(64, 48).expect("a wgpu adapter");
    draw_scene(&own);
    let want = own.read_pixels();
    let got = shared.read_pixels();
    assert_eq!(got, want, "glReadPixels on the shared device");
    assert!(readback_count_on_this_thread() > before);
    let bgra: Vec<u8> = want.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
    assert_eq!(shown, bgra, "the window shows the driver's frame");
}
