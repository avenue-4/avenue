/// Returns the smallest power of two `>= v` (1 for `v <= 1`), found by doubling an `int`.
/// For `v > 2^30` the doubling overflows to 0 and would never end, so the loop stops and returns 0.
pub fn ceil_pow2(v: u32) -> u32 {
    let v = v.cast_signed();
    let mut p: i32 = 1;
    while p < v {
        p = p.wrapping_shl(1);
        if p == 0 {
            return 0;
        }
    }
    p.cast_unsigned()
}

use graphic::wgpu_driver::tex_convert::{PixelDest, TexOp, run as run_tex_op};

/// Decodes `DXTn` data in 4x4 blocks by calling the decoder installed through `tex_convert::set_dxt_decoder`, which takes pixel sizes. Block counts are passed as `blocks * 4`, so a size that is not a multiple of 4 loses its last partial block.
fn convert_dxt_to_argb8(dxt: u32, dst: &mut [u8], src: &[u8], dst_pitch: i32, width: i32, height: i32) {
    let bw = ((width >> 2).cast_unsigned() as usize) << 2;
    let bh = ((height >> 2).cast_unsigned() as usize) << 2;
    run_tex_op(
        TexOp::DecodeDxt { dxt, to: PixelDest::Argb8 },
        dst,
        src,
        (dst_pitch as isize).cast_unsigned(),
        0,
        bw,
        bh,
    );
}

/// Converts DXT1 to ARGB8 from `(dst, src, dst_pitch, src_pitch, width, height)`. The source pitch is not used.
pub fn convert_dxt1_to_argb8(dst: &mut [u8], src: &[u8], dst_pitch: i32, _src_pitch: i32, width: i32, height: i32) {
    convert_dxt_to_argb8(1, dst, src, dst_pitch, width, height);
}

/// Converts DXT3 to ARGB8. Otherwise the same as DXT1, using the DXT3 decoder.
pub fn convert_dxt3_to_argb8(dst: &mut [u8], src: &[u8], dst_pitch: i32, _src_pitch: i32, width: i32, height: i32) {
    convert_dxt_to_argb8(3, dst, src, dst_pitch, width, height);
}

// ---- R1-O2-01: 3D box mesh helpers, texture-from-buffer/text, BlockTag, sqrt ----

use std::rc::Rc;

use av_iface::{BoundingBox, IntPoint, Rect2D, Vector3};
use framework::math::Rect;
use graphic::buffer::BufferInterface;
use graphic::color_type::BufferColorType;
use graphic::font::{FontInterface, FontSurface};

use crate::mesh_builder::MeshBuilder;
use crate::texture_binding::{TextureBindingFactory, TextureBindingRef, TextureBufferInfo};
use framework::cast::*;

/// Builds the eight corners of a bounding box, with x varying fastest, then y, then z. Corner `i` takes max.x when bit 0 is set, max.y for bit 1, and max.z for bit 2.
/// Coordinates are copied as raw integers, so the bits pass through unchanged.
pub fn make_box_corners(bbox: &BoundingBox, out: &mut [Vector3; 8]) {
    let (lo, hi) = (bbox.min, bbox.max);
    for (i, c) in out.iter_mut().enumerate() {
        *c = Vector3 {
            x: if i & 1 != 0 { hi.x } else { lo.x },
            y: if i & 2 != 0 { hi.y } else { lo.y },
            z: if i & 4 != 0 { hi.z } else { lo.z },
        };
    }
}

/// Adds one primitive of type 6 made of the six faces of the box, given by its corners in [`make_box_corners`] order, with four `P` per face.
/// Each face normal is stored directly in the builder's normal field, keeping signed zeros.
/// Finally, the last primitive's count is set to the vertex count minus its first index.
pub fn add_box_mesh(mb: &mut MeshBuilder, c: &[Vector3; 8]) {
    const FACES: [([f32; 3], [usize; 4]); 6] = [
        ([-0.0, -0.0, -1.0], [2, 3, 1, 0]),
        ([0.0, 0.0, 1.0], [4, 5, 7, 6]),
        ([-0.0, -1.0, -0.0], [0, 1, 5, 4]),
        ([1.0, 0.0, 0.0], [1, 3, 7, 5]),
        ([0.0, 1.0, 0.0], [3, 2, 6, 7]),
        ([-1.0, -0.0, -0.0], [2, 0, 4, 6]),
    ];
    mb.begin(6);
    for (normal, idx) in FACES {
        mb.normal = normal;
        for i in idx {
            mb.p(&[c[i].x, c[i].y, c[i].z]);
        }
    }
    let count = u32::from(mb.mesh.vertices.as_ref().expect("Begin creates the vertex array").count);
    let pa = std::sync::Arc::make_mut(mb.mesh.prims.as_mut().expect("Begin creates the primitive array"));
    if let Some(last) = pa.prims.last_mut() {
        last.count = count.wrapping_sub(last.first);
    }
}

/// The only factory call these helpers make is `GetBinding`. It always writes its result to the out pointer, which is null on failure.
pub trait TextureBindingSource {
    fn get_binding_info(&self, info: &TextureBufferInfo<'_>) -> Option<TextureBindingRef>;
}

impl TextureBindingSource for TextureBindingFactory {
    fn get_binding_info(&self, info: &TextureBufferInfo<'_>) -> Option<TextureBindingRef> {
        TextureBindingFactory::get_binding_info(self, info)
    }
}

/// The services the caller must supply.
///
/// Unlike the original game, which fetches these services by itself, the Rust graphic objects are
/// `Rc` values outside the framework's `Arc` service locator, so the caller hands them in.
pub trait TextureUtilityServices {
    /// `SysServPtr<TextureBindingFactoryInterface, 0xFAC0E219, 0x1AC0E11A>` (`GetFramework`
    /// + `GetSystemService`, `CreateTextureFromBuffer`).
    fn texture_binding_factory(&self) -> Option<&dyn TextureBindingSource>;
    /// Returns the texture binding factory service, used to create compressed text textures via `CreateCompressedTextureFromTextBuffer`.
    fn sl_texture_binding_factory(&self) -> &dyn TextureBindingSource;
    /// `WCM()->SystemFont(id)` (slot 0x28).
    fn system_font(&self, id: i32) -> Option<Rc<dyn FontInterface>>;
    /// `GS()` and its `CreateBuffer(BufferInterface**)` (slot 0x20): `None` when there is no
    /// graphic system or `CreateBuffer` fails (the original treats both the same way).
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
}

/// eGDType for each buffer color type (0..=9). Color type 1 is excluded by the mask `0x3FD` and gets no format.
const COLOR_TYPE_DATA_TYPE: [u32; 10] = [14, 14, 14, 14, 10, 14, 10, 13, 1, 1];

/// The whole color surface of a locked buffer, `stride * height` bytes from `bits`
/// (its `GetColorSurfaceBits`; empty when null).
fn surface_bytes(_buf: &dyn BufferInterface, bits: *mut u8, stride: i32, height: u32) -> &[u8] {
    if bits.is_null() || stride <= 0 {
        return &[];
    }
    // SAFETY: BufferInterface::get_color_surface_bits points at `stride * height` bytes that
    // stay valid while the buffer is locked and its surfaces are not re-created; the
    // slice does not outlive the borrow of `buf`.
    unsafe { std::slice::from_raw_parts(bits, stride.wrap::<usize>() * height as usize) }
}

/// Creates a one-frame, one-level texture binding from a buffer, or from `rect` within it. Locks the buffer with flags `0x8040`, asks the factory for a binding in format 3 with the eGDType of the color type, unlocks, and returns the factory's answer.
/// Returns false without a buffer or out pointer, or when the lock fails (in which case there is no unlock).
/// With a rect, the size is `right - left` by `bottom - top`, and the data starts at `stride * top + bpp * left` (integer arithmetic). The row length in pixels (`stride / bpp`) has no field in [`TextureBufferInfo`], so the factory never reads it.
/// For color type 1 or above 9, format and type are passed as 0, 0 instead of undefined values. A missing factory service panics.
pub fn create_texture_from_buffer(
    buffer: Option<&dyn BufferInterface>,
    out: Option<&mut Option<TextureBindingRef>>,
    rect: Option<&Rect>,
    factory: Option<&dyn TextureBindingSource>,
) -> bool {
    let (Some(buf), Some(out)) = (buffer, out) else { return false };
    if !buf.lock(0x8040) {
        return false;
    }
    let bits = buf.get_color_surface_bits();
    let mut width = buf.width().cast_signed();
    let buf_height = buf.height();
    let mut height = buf_height.cast_signed();
    let stride = buf.get_color_surface_stride();
    let bpp = buf.get_bytes_per_pixel().cast_signed();
    // The info's stride divided by bytes per pixel (integer division; a zero bytes per pixel
    // faults, as in the original).
    let _ = stride / bpp;
    let mut offset: isize = 0;
    if let Some(r) = rect {
        width = r.right.wrapping_sub(r.left);
        height = r.bottom.wrapping_sub(r.top);
        offset = stride.wrapping_mul(r.top).wrapping_add(bpp.wrapping_mul(r.left)) as isize;
    }
    let ct = buf.get_color_type().color_type;
    let (format, data_type) = match ct {
        0..=9 if (0x3fd >> ct) & 1 != 0 => (3, COLOR_TYPE_DATA_TYPE[ct as usize]),
        _ => (0, 0),
    };
    let surface = surface_bytes(buf, bits, stride, buf_height);
    let data = if offset >= 0 && (offset.cast_unsigned()) <= surface.len() {
        &surface[offset.cast_unsigned()..]
    } else {
        &[][..]
    };
    let info = TextureBufferInfo {
        frames: 1,
        levels: 1,
        width: width.cast_unsigned(),
        height: height.cast_unsigned(),
        format,
        data_type,
        level_data: vec![data],
    };
    let factory = factory.expect("cIS3DTextureBindingFactory service");
    *out = factory.get_binding_info(&info);
    let ok = out.is_some();
    buf.unlock(0x8040);
    ok
}

/// Creates a DXT3 texture of white texels, with alpha taken from a 32-bit text buffer (color type 9) whose sides are multiples of 4. Output is format 9, type 0.
/// Per 4x4 block, the top nibble of each pixel's alpha (the `u16` at offset 2 of the pixel, masked with `0xF000`) is shifted in from the top. Colors are 0x0000/0xFFFF and every index is 1, using the accumulator `x >> 2 | 0x40000000`.
/// Block rows step `(stride & ~3) * 4` bytes. Pixel rows step `((stride >> 2) - 4) * 4 + 16`, computed as u32 and then u64.
/// The getters called after the loop, whose results are ignored, are still called.
pub fn create_compressed_texture_from_text_buffer(
    buf: &dyn BufferInterface,
    out: &mut Option<TextureBindingRef>,
    factory: &dyn TextureBindingSource,
) -> bool {
    if buf.get_color_type().color_type != 9 {
        return false;
    }
    if buf.width() & 3 != 0 || buf.height() & 3 != 0 {
        return false;
    }
    if !buf.lock(0x8040) {
        return false;
    }
    let bw = buf.width() >> 2;
    let buf_height = buf.height();
    let bh = buf_height >> 2;
    let mut dxt = vec![0u8; (bw.wrapping_mul(bh) << 4) as usize];
    let bits = buf.get_color_surface_bits();
    let stride = buf.get_color_surface_stride();
    let src = surface_bytes(buf, bits, stride, buf_height);
    let block_row_step = (stride.cast_unsigned()) & !3;
    let pixel_row_step = u64::from(((stride.cast_unsigned()) >> 2).wrapping_sub(4)) * 4 + 16;
    let mut row_units: u32 = 0;
    let mut o = 0usize;
    for _ in 0..bh {
        let row = u64::from(row_units) * 4;
        let mut col: i32 = 0;
        for _ in 0..bw {
            let blk = &mut dxt[o..o + 16];
            blk[8..12].copy_from_slice(&0xffff_0000u32.to_le_bytes());
            let mut p = row.wrapping_add((i64::from(col) * 4).cast_unsigned());
            let mut idx: u32 = 0;
            let mut last: u32 = 0;
            for r in 0..4 {
                let mut alpha: u32 = 0;
                for k in 0..4u64 {
                    let at = p.wrapping_add(k * 4 + 2).wrap::<usize>();
                    let hi = u32::from(u16::from_le_bytes([src[at], src[at + 1]]));
                    alpha = ((alpha >> 4) & 0xfff) | (hi & 0xf000);
                    last = idx >> 2;
                    idx = last.wrapping_add(0x4000_0000);
                }
                blk[r * 2..r * 2 + 2].copy_from_slice(&(alpha.trunc::<u16>()).to_le_bytes());
                p = p.wrapping_add(pixel_row_step);
            }
            blk[12..14].copy_from_slice(&(last.trunc::<u16>()).to_le_bytes());
            blk[14..16].copy_from_slice(&((idx >> 16) as u16).to_le_bytes());
            o += 16;
            col += 4;
        }
        row_units = row_units.wrapping_add(block_row_step);
    }
    buf.width();
    buf.height();
    buf.get_color_surface_stride();
    buf.get_bytes_per_pixel();
    let width = buf.width();
    let height = buf.height();
    let info =
        TextureBufferInfo { frames: 1, levels: 1, width, height, format: 9, data_type: 0, level_data: vec![&dxt[..]] };
    *out = factory.get_binding_info(&info);
    let ok = out.is_some();
    drop(info);
    drop(dxt);
    buf.unlock(0x8040);
    ok
}

/// `WCM()->SystemFont(0x68963C4C)`, the font when none is given.
const TEXT_TEXTURE_SYSTEM_FONT: i32 = 0x6896_3c4c;

/// Draws `text` (up to its first NUL) with antialiasing 3 into a new 32-bit buffer. The buffer sides are the powers of two that hold the text plus 2 ([`ceil_pow2`]).
/// The text is placed at `((W - w) / 2 + 1, (H - h) / 2 - 1)` in color 0xFFFFFFFF on 0x08000000, and framed with four lines of color 0. The buffer is then turned into a texture, using [`create_compressed_texture_from_text_buffer`] when `compressed` is set.
/// The font's antialiasing is restored. `size` receives (W, H), and `rect` receives the text box as floats (right, bottom, left, top at offsets 0, 4, 8, 12), even when the buffer fails.
/// Reference counting of the font and buffer is handled by `Rc` clones. The out pointer cannot be null; the only caller passes a local.
pub fn create_texture_from_text(
    text: &[u8],
    out: &mut Option<TextureBindingRef>,
    font: Option<&Rc<dyn FontInterface>>,
    size: Option<&mut IntPoint>,
    rect: Option<&mut Rect2D>,
    compressed: bool,
    services: &dyn TextureUtilityServices,
) -> bool {
    let len = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    let text = &text[..len];
    let font: Rc<dyn FontInterface> = match font {
        Some(f) => f.clone(),
        None => match services.system_font(TEXT_TEXTURE_SYSTEM_FONT) {
            Some(f) => f,
            None => return false,
        },
    };
    let len = len.trunc::<u32>();
    let old_aa = font.get_antialiasing();
    font.set_antialiasing(3);
    let text_w = font.get_string_width(text, len).cast_signed();
    let text_h = font.char_height(text, len);
    let w = ceil_pow2(text_w.wrapping_add(2).cast_unsigned()).cast_signed();
    let h = ceil_pow2(text_h.wrapping_add(2).cast_unsigned()).cast_signed();
    let x0 = w.wrapping_sub(text_w) / 2 + 1;
    let y0 = h.wrapping_sub(text_h) / 2 - 1;
    let mut ok = false;
    let buffer = services.create_buffer();
    if let Some(buf) = &buffer
        && buf.init(w.cast_unsigned(), h.cast_unsigned(), BufferColorType::new(9, 32))
    {
        let buf: &dyn BufferInterface = &**buf;
        if buf.lock(0x8001) {
            buf.fill_all(0, None);
            buf.unlock(0x8001);
        }
        font.draw_text_line(Some(FontSurface::Buffer(buf)), x0, y0, text, len, 0xffff_ffff, 0x0800_0000, None, None);
        if buf.lock(0x8004) {
            let (r, b) = (w - 1, h - 1);
            buf.draw_line(0, 0, r, 0, 0, 1);
            buf.draw_line(r, 0, r, b, 0, 1);
            buf.draw_line(0, b, r, b, 0, 1);
            buf.draw_line(0, 0, 0, b, 0, 1);
            buf.unlock(0x8004);
        }
        ok = if compressed {
            create_compressed_texture_from_text_buffer(buf, out, services.sl_texture_binding_factory())
        } else {
            create_texture_from_buffer(Some(buf), Some(out), None, services.texture_binding_factory())
        };
    }
    font.set_antialiasing(old_aa);
    if let Some(s) = size {
        s.x = w;
        s.y = h;
    }
    if let Some(r) = rect {
        r.left = x0.to_f32_lossy();
        r.top = y0.to_f32_lossy();
        r.right = text_w.wrapping_add(x0).to_f32_lossy();
        r.bottom = text_h.wrapping_add(y0).to_f32_lossy();
    }
    drop(buffer);
    drop(font);
    ok
}

/// A float wrapper type.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(transparent)]
pub struct BlockTag(pub f32);

impl BlockTag {
    /// Wraps a float.
    pub fn new(v: f32) -> Self {
        BlockTag(v)
    }

    /// Returns the wrapped float.
    pub fn to_f32(self) -> f32 {
        self.0
    }
}

/// Square root with x86 NaN semantics. A negative argument gives the x86 default NaN, 0xFFC00000 (sign bit set), not the 0x7FC00000 that a plain arm64 `fsqrt` produces.
/// A NaN argument is returned quieted on both.
pub fn sqrt(x: f32) -> f32 {
    let r = x.sqrt();
    if r.is_nan() && !x.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}
