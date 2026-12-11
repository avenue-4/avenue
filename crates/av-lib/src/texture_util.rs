//! nsTexUtil: port of the original game module (sheet R1-O0-11).

use av_iface::prelude::ctx;
use framework::cast::*;
use std::rc::Rc;

use av_iface::{BufferInterface, GDriverInterface, IntRect, PersistResourceKey};

/// Returns the first power of two >= `n`, or 1 for `n <= 1`. For `n > 2^30` it never terminates: the shift overflows to `i32::MIN`, then to 0.
pub fn get_nearest_power_of_two(n: i32) -> i32 {
    let mut v = 1i32;
    while v < n {
        v = v.wrapping_shl(1);
    }
    v
}

/// With a driver, deletes the single texture `id` by calling the driver's `DeleteTextures(1, &id)`.
pub fn release_texture(driver: Option<&Rc<dyn GDriverInterface>>, id: u32) {
    let Some(driver) = driver else { return };
    driver.delete_textures(&[id]);
}

type CreateBufferSeam = Rc<dyn Fn() -> Option<Rc<dyn BufferInterface>>>;

thread_local! {
    static RZ_GS_CREATE_BUFFER: std::cell::RefCell<Option<CreateBufferSeam>> = const { std::cell::RefCell::new(None) };
}

/// Installs the seam that creates buffers for `SetupTexture` in place of `GS()->CreateBuffer`. av_win's graphic system hands out its own buffer type, so buffers must come from it.
pub fn set_rz_gs_create_buffer(f: Option<CreateBufferSeam>) {
    RZ_GS_CREATE_BUFFER.with(|c| *c.borrow_mut() = f);
}

/// Buffers come from `GS()`'s `CreateBuffer`. If `GS()` yields no buffer, nothing is created. Without an installed seam, `GS()` is the graphic system service the app installs, and its `CreateBuffer` returns a new buffer.
fn gs_create_buffer() -> Option<Rc<dyn BufferInterface>> {
    let f = RZ_GS_CREATE_BUFFER.with(|c| c.borrow().clone());
    match f {
        Some(f) => f(),
        None => ctx().try_gs()?.create_buffer(),
    }
}

/// Lock flags for the source buffer (0x8040) and for the power-of-two copy (0x8010).
const LOCK_SOURCE: u32 = 0x8040;
const LOCK_COPY: u32 = 0x8010;

/// If the buffer cannot be locked, returns true and does nothing.
/// A 32-bit square power-of-two area (the rect, or the whole buffer) goes straight to the driver: `width`/`height` are its side, `CreateTexture(mipmaps * 3 + 1, side, side, 1, 2)` creates `texture`, then `LoadTextureLevel(texture, 0, 0, 0, w, h, 3, 1, buffer width, bits at the rect)` loads it.
/// Otherwise the whole buffer is copied into a new type 9 / 32-bit buffer of the next power-of-two square (Fill 0, Blt), and that buffer goes through `SetupTexture`. The rect is ignored. Returns false when the copy cannot be created.
/// The buffer is unlocked at the end.
pub fn setup_texture(
    buffer: &Rc<dyn BufferInterface>,
    driver: &dyn GDriverInterface,
    texture: &mut u32,
    mipmaps: bool,
    rect: Option<&IntRect>,
    width: Option<&mut u32>,
    height: Option<&mut u32>,
) -> bool {
    if !buffer.lock(LOCK_SOURCE) {
        return true;
    }
    let mut bits = buffer.get_color_surface_bits();
    let buf_w = buffer.width().cast_signed();
    let mut h = buffer.height().cast_signed();
    let bpp = buffer.get_bits_per_pixel();
    let w = match rect {
        None => buf_w,
        Some(r) => {
            h = r.bottom - r.top;
            r.right - r.left
        }
    };
    let side = get_nearest_power_of_two(w).max(get_nearest_power_of_two(h));
    if bpp == 32 && w == side && h == side {
        if let Some(x) = width {
            *x = h.cast_unsigned();
        }
        if let Some(x) = height {
            *x = h.cast_unsigned();
        }
        *texture = driver.create_texture(u32::from(mipmaps) * 3 + 1, h.cast_unsigned(), h.cast_unsigned(), 1, 2);
        if let Some(r) = rect {
            let stride = i64::from(buffer.get_color_surface_stride());
            let off = (stride.cast_unsigned())
                .wrapping_mul(i64::from(r.top).cast_unsigned())
                .wrapping_add((i64::from(r.left).cast_unsigned()).wrapping_mul(4));
            bits = bits.wrapping_add(off.wrap::<usize>());
        }
        // The driver reads `h` rows of `buf_w` pixels from `bits`: the slice is that span.
        let len = if w > 0 && h > 0 {
            (((h - 1).wrap::<usize>()) * buf_w.wrap::<usize>() + w.wrap::<usize>()) * 4
        } else {
            0
        };
        let data: &[u8] = if bits.is_null() || len == 0 {
            &[]
        } else {
            // SAFETY: the locked buffer's surface holds at least `h` rows of `buf_w` pixels at
            // `bits` (the same span the original hands the driver).
            unsafe { std::slice::from_raw_parts(bits, len) }
        };
        driver.load_texture_level(
            *texture,
            0,
            0,
            0,
            w.cast_unsigned(),
            h.cast_unsigned(),
            3,
            1,
            buf_w.cast_unsigned(),
            data,
        );
        buffer.unlock(LOCK_SOURCE);
        return true;
    }
    let ok = match gs_create_buffer() {
        None => false,
        Some(copy) => {
            let r = if copy.init(
                side.cast_unsigned(),
                side.cast_unsigned(),
                graphic::color_type::BufferColorType::new(9, 32),
            ) {
                if copy.lock(LOCK_COPY) {
                    copy.fill_all(0, None);
                    let src = buffer.get_buffer_area();
                    let dst = buffer.get_buffer_area();
                    copy.blt(&**buffer, &src, &dst, None);
                    copy.unlock(LOCK_COPY);
                }
                setup_texture(&copy, driver, texture, mipmaps, None, width, height)
            } else {
                false
            };
            drop(copy);
            r
        }
    };
    buffer.unlock(LOCK_SOURCE);
    ok
}

/// Fetches the texture resource for `key` and reads its buffer info; if the fetch fails, returns `None`.
/// For formats 7..=9: creates a buffer through the COM factory (if creation fails, the resource is not released) and initialises it with `w`, `h` and `{8, 32}`. When locking (0x8010) succeeds, decodes the first level from DXT1 (formats 7, 8) or DXT3 (format 9) into the buffer's surface bits using its stride, passing `w >> 2` (twice) and `h >> 2`. Then it unlocks and returns the buffer. A failed lock returns `None`.
/// For formats 2 or 3: creates and initialises a buffer (`{8, 32}` for format 2, `{9, 32}` for format 3), then writes each pixel with `SetPixel` using native RGB conversion, without locking. Format 3 ORs alpha in as `p[3] << 24` and uses 4 bytes per pixel; format 2 uses 3. Returns the buffer.
/// Other formats give `None`. The resource is released before returning.
pub fn texture_resource_to_gz_buffer(key: &PersistResourceKey) -> Option<Rc<dyn BufferInterface>> {
    use av_iface::ResTexture;
    let mut out: Option<Rc<dyn BufferInterface>> = None;
    // GetResource(key, 0x1ab50c3f): IID_IS3_D_RES_TEXTURE is ResTexture's.
    let res = av_iface::sl::get_resource::<dyn ResTexture>(key)?;
    // SAFETY: GetBufInfo hands out the TextureBufferInfo embedded in the resource, alive while
    // `res` is.
    let info = unsafe { &*res.get_buf_info() };
    let (w, h, format) = (info.width, info.height, info.format);
    if format.wrapping_sub(7) < 3 {
        let buf = crate::sl_buffer::gzcom_create_buffer()?;
        buf.init(w, h, graphic::color_type::BufferColorType::new(8, 32));
        if buf.lock(LOCK_COPY) {
            let bits = buf.get_color_surface_bits();
            let stride = buf.get_color_surface_stride().cast_unsigned();
            let src = info.level_data[0];
            // SAFETY: the locked surface holds `stride * h` bytes from GetColorSurfaceBits.
            let dst = unsafe { std::slice::from_raw_parts_mut(bits, stride as usize * h as usize) };
            if format.wrapping_sub(7) <= 1 {
                av_scene3d::texture_utilities::convert_dxt1_to_argb8(
                    dst,
                    src,
                    stride.cast_signed(),
                    0,
                    w.cast_signed(),
                    h.cast_signed(),
                );
            } else {
                av_scene3d::texture_utilities::convert_dxt3_to_argb8(
                    dst,
                    src,
                    stride.cast_signed(),
                    0,
                    w.cast_signed(),
                    h.cast_signed(),
                );
            }
            buf.unlock(LOCK_COPY);
            out = Some(buf);
        }
    } else if format.wrapping_sub(2) <= 1 {
        let buf = crate::sl_buffer::gzcom_create_buffer()?;
        let color_type = if format == 3 { 9 } else { 8 };
        buf.init(w, h, graphic::color_type::BufferColorType::new(color_type, 32));
        let src = info.level_data[0];
        let mut p = 0usize;
        for y in 0..h {
            for x in 0..w {
                let mut c = buf.convert_rgb_value_to_native(src[p + 2], src[p + 1], src[p]);
                if format == 3 {
                    c |= u32::from(src[p + 3]) << 24;
                    p += 4;
                } else {
                    p += 3;
                }
                buf.set_pixel(x, y, c);
            }
        }
        out = Some(buf);
    }
    framework::refcount::release(&*res);
    out
}
