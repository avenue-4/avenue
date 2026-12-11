//! Render3D's own `CreateBackingStore` / `SaveBackingStore` / `RestoreBackingStore` (ported,
//! with their GL-row flips) on the headless wgpu driver: the pixels and depth the original's
//! GL blits (mask 0x4100, `GL_NEAREST`) would leave.
use super::*;
use crate::render_3d::{Render3D, StAccess, with_driver_statics};
use graphic::wgpu_driver::WgpuDriver;
use graphic::wgpu_driver::gl_pixels::gl;
use graphic::wgpu_driver::gl_state::GlState;
use graphic::wgpu_driver::mac_device::RenderSink;

const W: i32 = 64;
const H: i32 = 48;

/// RGBA rows top to bottom (the view's rows), and depth in the same order.
fn pattern(seed: u32) -> (Vec<u8>, Vec<f32>) {
    let mut c = Vec::new();
    let mut d = Vec::new();
    for y in 0..H as u32 {
        for x in 0..W as u32 {
            c.extend_from_slice(&[
                (x * 5 + seed).trunc::<u8>(),
                (y * 9 + seed).trunc::<u8>(),
                (x + y + seed * 7).trunc::<u8>(),
                255,
            ]);
            d.push(((x * 3 + y * 31 + seed) % 509).to_f32_lossy() / 509.0);
        }
    }
    (c, d)
}

/// glDrawPixels takes the bottom row first.
fn flip<T: Clone>(v: &[T], per_px: usize) -> Vec<T> {
    v.chunks((W as usize) * per_px).rev().flatten().cloned().collect()
}

fn put(d: &WgpuDriver, img: &(Vec<u8>, Vec<f32>)) {
    let st = GlState::new(W, H);
    let c = flip(&img.0, 4);
    let z = flip(&img.1, 1);
    d.with_state(|g| {
        g.dev.sink.draw_pixels(&st, (0, 0), W, H, gl::RGBA, gl::UNSIGNED_BYTE, &c, W as usize * 4);
        g.dev.sink.draw_pixels(&st, (0, 0), W, H, gl::DEPTH_COMPONENT, gl::FLOAT, bytemuck_f32(&z), W as usize * 4);
    });
}

fn bytemuck_f32(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding; u8 has alignment 1.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * 4) }
}

fn get(d: &WgpuDriver) -> (Vec<u8>, Vec<f32>) {
    let c = d.read_pixels();
    let mut z = vec![0u8; (W * H * 4) as usize];
    d.with_state(|g| {
        RenderSink::read_pixels(&mut g.dev.sink, 0, 0, W, H, gl::DEPTH_COMPONENT, gl::FLOAT, &mut z, W as usize * 4);
    });
    let z: Vec<f32> = z.chunks(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    (c, flip(&z, 1))
}

fn px(img: &(Vec<u8>, Vec<f32>), x: i32, y: i32) -> ([u8; 4], f32) {
    let i = (y * W + x).wrap::<usize>();
    (img.0[i * 4..i * 4 + 4].try_into().unwrap(), img.1[i])
}

fn setup() -> (Rc<WgpuDriver>, Rc<Render3D>) {
    let d = WgpuDriver::new_headless_ready(W as u32, H as u32).expect("a wgpu adapter");
    install_backing_store(d.clone());
    with_driver_statics(|s| s.g_driver = Some(d.clone() as Rc<dyn GDriverInterface>));
    let r = Render3D::new_zeroed();
    r.st.wr(|s| {
        s.viewport_width = W;
        s.viewport_height = H;
    });
    (d, r)
}

fn teardown() {
    with_driver_statics(|s| {
        s.g_driver = None;
        s.framebuffer_ops = None;
        s.backing_store_fbo = 0;
    });
}

/// `CreateBackingStore` succeeds on the wgpu driver; `SaveBackingStore` of the whole view then `RestoreBackingStore()` (without shake) brings the scene back.
#[test]
fn create_save_restore() {
    let (d, r) = setup();
    assert!(Render3D::create_backing_store(), "CreateBackingStore");
    assert!(Render3D::has_backing_store());
    let a = pattern(1);
    put(&d, &a);
    assert!(r.save_backing_store(0, 0, W, H));
    put(&d, &pattern(40));
    assert!(r.restore_backing_store_shaken());
    assert!(get(&d) == a, "scene after save + restore");
    teardown();
}

/// A dirty rectangle in view coordinates (x 10..30, y 5..17 from the top): the partial
/// `partial_backing_store_allowed` is set, so the partial `SaveBackingStore` stores just those view
/// rows, so the restore shows the new rectangle over the old scene, at the same place on screen.
#[test]
fn partial_save_is_the_view_rectangle() {
    let (d, r) = setup();
    assert!(Render3D::create_backing_store());
    r.partial_backing_store_allowed.set(true);
    let (a, b) = (pattern(1), pattern(77));
    put(&d, &a);
    assert!(r.save_backing_store(0, 0, W, H));
    put(&d, &b);
    assert!(r.save_backing_store(10, 5, 20, 12));
    put(&d, &pattern(3));
    r.restore_backing_store_shaken();
    let got = get(&d);
    for y in 0..H {
        for x in 0..W {
            let inside = (10..30).contains(&x) && (5..17).contains(&y);
            assert_eq!(px(&got, x, y), px(if inside { &b } else { &a }, x, y), "view pixel {x},{y}");
        }
    }
    // Without `partial_backing_store_allowed` a partial save is refused (returns false) and stores
    // nothing.
    r.partial_backing_store_allowed.set(false);
    assert!(!r.save_backing_store(10, 5, 20, 12));
    teardown();
}

/// `RestoreBackingStore(x, y, w, h, dx, dy)`: the store's view rectangle at (x, y) lands at view (dx, dy).
#[test]
fn restore_moves_view_rectangle() {
    let (d, r) = setup();
    assert!(Render3D::create_backing_store());
    let (a, b) = (pattern(1), pattern(9));
    put(&d, &a);
    r.save_backing_store(0, 0, W, H);
    put(&d, &b);
    r.restore_backing_store(4, 0, W - 4, H - 3, 0, 3);
    let got = get(&d);
    for y in 0..H {
        for x in 0..W {
            let want = if x < W - 4 && y >= 3 { px(&a, x + 4, y - 3) } else { px(&b, x, y) };
            assert_eq!(px(&got, x, y), want, "view pixel {x},{y}");
        }
    }
    teardown();
}
