//! The buffer resources of the COM director: `BufferResource` and its factory, the classes
//! registered for the buffer resource CLSID 0x22b9da43.
//! Nothing in the game asks for this factory. It is only registered, and no resource type maps to
//! it (type 0x856ddbac belongs to the image factory), so the classes are reached only through the
//! factory's own CLSID.
//! Unlike the original game, the following differences apply in this port:
//! Every surface and source access is bounds-checked: an access past the end is skipped (a write)
//! or reads 0 (a read). Several translate_* routines step past a row or the surface; this is noted
//! at each one. In range, the bytes are those of the format.
//! Buffers that would be uninitialised are zeroed: a palette shorter than the table it is read
//! into, or a pixel `ConvertNativeValueToRGB` refuses, leaves zeros.
//! The buffer is created with `graphic::buffer::PixelBuffer::new()`, the class registered for CLSID
//! 0xc470d325 (as in `graphic::buffer_extra` and `av_lib::sl_buffer`).

use framework::object::RoleLookup;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use av_iface::{EngineString, PersistDBRecord, PersistDBSerialRecord};
use framework::DynObj;
use framework::Object;
use framework::cast::*;
use graphic::buffer::BufferInterface;
use graphic::color_type::BufferColorType;
use graphic::ids::IID_IGZBUFFER;
use persist::iface::{IID_IGZ_PERSIST_RESOURCE, PersistResourceInterface, PersistResourceKey};

use super::classes_misc::{PersistFactory, ResourceFactoryChild};
use crate::db_sdf_record::{DBSDFRecord, PersistDBSDFRecord, SDF_READ, SDF_WRITE};

/// The resource type of `BufferResource`, also the magic value of the version-0 header.
pub const BUFFER_RESOURCE_TYPE: u32 = 0x62b9_da24;
/// The interface ID of `BufferResourceInterface`.
pub const IID_IGZ_BUFFER_RESOURCE: u32 = 0x22b9_da52;
/// The interface ID of `BufferResourceFactoryInterface`.
pub const IID_IGZ_BUFFER_RESOURCE_FACTORY: u32 = 0xa2c7_2982;
/// CLSID of `BufferResourceFactory`.
pub const CLSID_GZ_BUFFER_RESOURCE_FACTORY: u32 = 0x22b9_da43;
/// The write version that `save_to_serial_record` writes as a 24-bit BMP.
pub const BUFFER_WRITE_BITMAP_24: u32 = 0x55d4_fb53;
/// The compressed write version (`save_v2`). The factory's default version list starts with it.
pub const BUFFER_WRITE_V2: u32 = 2;
/// "BM" read as a little-endian u16.
const BMP_MAGIC: u16 = 0x4d42;
/// Lock flags (`eLockFlags`) used by the BMP and version-0 loaders (0x8080), and by the version 1/2 loaders and the savers (0x8040).
const LOCK_READ: u32 = 0x8080;
const LOCK_RW: u32 = 0x8040;

pub(super) fn zero_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

/// A new PixelBuffer: COM()->CreateInstance(0xc470d325, BufferInterface 0x20732180).
// Callers in sibling modules handle the creation failure the class factory can report.
pub(super) fn new_gz_buffer() -> Rc<dyn BufferInterface> {
    graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>
}

/// The locked surface of a buffer as bytes: `GetColorSurfaceBits` over `stride * height`.
pub(super) struct Surface<'a> {
    bytes: &'a mut [u8],
    pub stride: u32,
}

impl<'a> Surface<'a> {
    /// The surface of `buf` (locked by the caller); empty without bits.
    pub fn of(buf: &'a dyn BufferInterface) -> Self {
        let p = buf.get_color_surface_bits();
        let stride = buf.get_color_surface_stride().max(0).cast_unsigned();
        let len = stride as usize * buf.height() as usize;
        let bytes: &mut [u8] = if p.is_null() || len == 0 {
            &mut []
        } else {
            // SAFETY: GetColorSurfaceBits is valid for `stride * height` bytes while the buffer
            // is locked and its surfaces are not re-created (the caller holds the lock).
            unsafe { std::slice::from_raw_parts_mut(p, len) }
        };
        Surface { bytes, stride }
    }
    pub fn put8(&mut self, at: usize, v: u8) {
        if let Some(b) = self.bytes.get_mut(at) {
            *b = v;
        }
    }
    pub fn put16(&mut self, at: usize, v: u16) {
        if let Some(b) = self.bytes.get_mut(at..at + 2) {
            b.copy_from_slice(&v.to_le_bytes());
        }
    }
    pub fn put32(&mut self, at: usize, v: u32) {
        if let Some(b) = self.bytes.get_mut(at..at + 4) {
            b.copy_from_slice(&v.to_le_bytes());
        }
    }
    pub fn get16(&self, at: usize) -> u16 {
        self.bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
    }
    /// memcpy(bits + at, src, n), bounded.
    pub fn copy_in(&mut self, at: usize, src: &[u8]) {
        let end = (at + src.len()).min(self.bytes.len());
        if at < end {
            self.bytes[at..end].copy_from_slice(&src[..end - at]);
        }
    }
    pub fn slice(&self, at: usize, n: usize) -> &[u8] {
        let end = (at + n).min(self.bytes.len());
        if at < end { &self.bytes[at..end] } else { &[] }
    }
}

/// A byte of `src` at `i`, 0 past its end.
pub(super) fn byte(src: &[u8], i: usize) -> u8 {
    src.get(i).copied().unwrap_or(0)
}

/// The bitmap info header fields and the color palette after it.
#[derive(Clone, Default)]
pub(super) struct BitmapInfo {
    pub width: i32,
    pub height: i32,
    pub bit_count: u16,
    pub compression: u32,
    pub clr_used: u32,
    /// bmiColors: (blue, green, red, reserved) per entry; 256 entries, zeros where nothing was
    /// read.
    pub colors: Vec<[u8; 4]>,
}

impl BitmapInfo {
    /// The 40 bytes of a BITMAPINFOHEADER.
    pub fn from_header(h: &[u8; 40]) -> Self {
        let u32_at = |o: usize| u32::from_le_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]);
        BitmapInfo {
            width: u32_at(4).cast_signed(),
            height: u32_at(8).cast_signed(),
            bit_count: u16::from_le_bytes([h[14], h[15]]),
            compression: u32_at(16),
            clr_used: u32_at(32),
            colors: vec![[0; 4]; 256],
        }
    }
    /// The palette bytes read after the header (as many as were read, at most 256 entries).
    pub fn set_palette(&mut self, bytes: &[u8]) {
        for (i, c) in bytes.as_chunks::<4>().0.iter().take(256).enumerate() {
            self.colors[i] = [c[0], c[1], c[2], c[3]];
        }
    }
    /// ConvertRGBValueToNative(red, green, blue) of palette entry `i`.
    fn native16(&self, buf: &dyn BufferInterface, i: usize) -> u16 {
        let c = self.colors[i];
        buf.convert_rgb_value_to_native(c[2], c[1], c[0]).trunc::<u16>()
    }
}

/// Decodes the `RefPack` stream at `src` into `dst`. Returns the size the stream's header declares, whatever the data does. The stream is the one `framework::refpack` decodes. A header it cannot parse gives 0.
pub(super) fn decoderef(src: &[u8], dst: &mut [u8]) -> u32 {
    let Some(n) = framework::refpack::decompressed_size(src) else { return 0 };
    if let Ok(v) = framework::refpack::decompress(src) {
        let k = v.len().min(dst.len());
        dst[..k].copy_from_slice(&v[..k]);
    }
    n.trunc::<u32>()
}

/// Encodes `src` as a `RefPack` stream: the header 0x10 0xfb, the 3-byte big-endian length, then the refpack commands. When `quick` is set, only the first position of each match is hashed. Returns the encoded bytes, header included.
/// The coder matches `framework::refpack::compress`: same hash, window and command choice.
pub(super) fn encoderef(src: &[u8], quick: bool) -> Vec<u8> {
    framework::refpack::compress(src, quick)
}

// ---------------------------------------------------------------------------------------------
// BufferResource
// ---------------------------------------------------------------------------------------------

/// The slots of the `BufferResourceInterface` subobject.
pub trait BufferResourceInterface: Object {
    /// Slot 3: `set_buffer`.
    fn set_buffer(&self, b: Option<&Rc<dyn BufferInterface>>) -> bool;
    /// The held buffer as an `BufferInterface`, or `None` when the resource has no buffer.
    fn buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    /// The held buffer viewed through interface `iid`, or `None` when there is no buffer or it
    /// does not answer that interface.
    fn buffer_as(&self, iid: u32) -> Option<DynObj>;
    /// Slot 6: `load_from_serial_record`.
    fn load_from_serial_record(&self, rec: Option<&dyn PersistDBSerialRecord>, ct: &BufferColorType) -> bool;
    /// Slot 7: `save_to_serial_record`.
    fn save_to_serial_record(&self, rec: Option<&dyn PersistDBSerialRecord>, version: u32) -> bool;
}
framework::interface_id!(dyn BufferResourceInterface = IID_IGZ_BUFFER_RESOURCE);

/// The buffer's the interface lookup as a face (its own `face`).
pub(super) fn buffer_qi(b: &Rc<dyn BufferInterface>, iid: u32) -> Option<DynObj> {
    Rc::clone(b).by_id(iid)
}

/// The buffer resource: the persist resource base (count, key) and the buffer.
pub struct BufferResource {
    key: Cell<PersistResourceKey>,
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
}

framework::concrete_slot!(BufferResource);

/// The v1/v2 header (tBuffResHdr): version, data size, width, height, color type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuffResHdr {
    pub version: u32,
    pub size: u32,
    pub width: u32,
    pub height: u32,
    pub color_type: i32,
}

impl BufferResource {
    /// Builds the base, then creates the buffer through COM from CLSID 0xc470d325 with interface 0x20732180 (`BufferInterface`).
    pub fn new() -> Rc<Self> {
        Self::with_buffer(Some(new_gz_buffer()))
    }

    /// The resource with the buffer the ctor's `CreateInstance` gave.
    pub fn with_buffer(buffer: Option<Rc<dyn BufferInterface>>) -> Rc<Self> {
        {
            let rc = Rc::new(BufferResource { key: Cell::new(zero_key()), buffer: RefCell::new(buffer) });
            BufferResource::publish_concrete(&rc);
            rc
        }
    }

    fn buf(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().clone()
    }

    /// Asks the wrapped buffer whether it provides `iid`. This is the first check made when querying the resource's interfaces.
    fn buffer_face(&self, iid: u32) -> Option<DynObj> {
        self.buf().and_then(|b| buffer_qi(&b, iid))
    }

    /// Writes the pixels through `encoderef` in quick mode, with rows packed when the stride is wider than `width * bytes`. The packed data is preceded by a u32 of its size + 4.
    /// Then writes the fields 2, that size, width, height, the color type (Sint32), and the u32 length plus the packed bytes (as void fields), stopping at the first failure.
    fn save_v2(&self, buf: &dyn BufferInterface, rec: &dyn PersistDBSerialRecord) -> bool {
        let (w, h, bpp) = (buf.width(), buf.height(), buf.get_bytes_per_pixel());
        let stride = buf.get_color_surface_stride().cast_unsigned();
        let s = Surface::of(buf);
        let total = w.wrapping_mul(h).wrapping_mul(bpp) as usize;
        let ct = buf.get_color_type().color_type;
        let row = (w * bpp) as usize;
        let pixels: Vec<u8> = if stride as usize == row {
            s.slice(0, total).to_vec()
        } else {
            let mut v = vec![0u8; total];
            for y in 0..h as usize {
                let src = s.slice(y * stride as usize, row);
                v[y * row..y * row + src.len()].copy_from_slice(src);
            }
            v
        };
        let packed = encoderef(&pixels, true);
        let n = packed.len().trunc::<u32>() + 4;
        let mut out = Vec::with_capacity(n as usize);
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&packed);
        rec.set_field_uint32(2)
            && rec.set_field_uint32(n)
            && rec.set_field_uint32(w)
            && rec.set_field_uint32(h)
            && rec.set_field_sint32(ct.cast_signed())
            && rec.set_field_void(&out)
    }

    /// Only for 16-bit buffers. Writes a BITMAPFILEHEADER ('BM', size + 54, offset 54), a 40-byte BITMAPINFOHEADER (1 plane, 24 bits, the image size, the rest 0), then the rows bottom-up as B, G, R (converted with `ConvertNativeValueToRGB`), each padded to 4 bytes.
    /// The source advances by `(stride >> 1) * 2` per row. The field write results are ignored: returns true.
    fn save_bitmap_24(&self, buf: &dyn BufferInterface, rec: &dyn PersistDBSerialRecord) -> bool {
        if buf.get_bits_per_pixel() != 16 {
            return false;
        }
        let (w, h) = (buf.width(), buf.height());
        let stride = buf.get_color_surface_stride().cast_unsigned();
        let row = ((w * 3).wrapping_sub(1) | 3).wrapping_add(1);
        let size = row.wrapping_mul(h);
        let mut file = [0u8; 14];
        file[0..2].copy_from_slice(&BMP_MAGIC.to_le_bytes());
        file[2..6].copy_from_slice(&size.wrapping_add(54).to_le_bytes());
        file[10..14].copy_from_slice(&54u32.to_le_bytes());
        let mut info = [0u8; 40];
        info[0..4].copy_from_slice(&40u32.to_le_bytes());
        info[4..8].copy_from_slice(&w.to_le_bytes());
        info[8..12].copy_from_slice(&h.to_le_bytes());
        info[12..20].copy_from_slice(&0x0018_0001u64.to_le_bytes());
        info[20..24].copy_from_slice(&size.to_le_bytes());
        let mut px = vec![0u8; size as usize];
        let s = Surface::of(buf);
        let src_step = ((stride >> 1) * 2) as usize;
        for y in 0..h as usize {
            let dst = (h as usize - 1 - y) * row as usize;
            for x in 0..w as usize {
                let v = u32::from(s.get16(y * src_step + x * 2));
                if let Some((r, g, b)) = buf.convert_native_value_to_rgb(v) {
                    px[dst + 3 * x] = b;
                    px[dst + 3 * x + 1] = g;
                    px[dst + 3 * x + 2] = r;
                }
            }
        }
        rec.set_field_void(&file);
        rec.set_field_void(&info);
        rec.set_field_void(&px);
        true
    }

    /// Reads the file header and the 40-byte BITMAPINFOHEADER. Only uncompressed bitmaps of 4, 8 or 24 bits are accepted; other depths return 0.
    /// The buffer is shut down and re-initialised at the header's size in `ct`, then locked (0x8080). The palette is read (4 bits: 64 bytes or clrUsed * 4; 8 bits: 1024 or clrUsed * 4), then the rows (each padded to 4 bytes). `translate_bmp` puts them in the buffer, and the buffer is unlocked.
    fn load_bitmap(&self, buf: &dyn BufferInterface, rec: &dyn PersistDBSerialRecord, ct: BufferColorType) -> bool {
        let mut hdr = [0u8; 40];
        if !rec.get_field_void(&mut hdr, 40) {
            return false;
        }
        let mut info = BitmapInfo::from_header(&hdr);
        if info.compression != 0 || info.bit_count > 24 || (0x0100_0110u32 >> info.bit_count) & 1 == 0 {
            return false;
        }
        buf.shutdown();
        if !buf.init(info.width.cast_unsigned(), info.height.cast_unsigned(), ct) {
            return false;
        }
        if !buf.lock(LOCK_READ) {
            return false;
        }
        let bits = u32::from(info.bit_count);
        let row = (((bits.wrapping_mul(info.width.cast_unsigned()).wrapping_sub(1) | 7).wrapping_add(1) >> 3)
            .wrapping_sub(1)
            | 3)
        .wrapping_add(1);
        let size = (info.height.cast_unsigned()).wrapping_mul(row);
        let pal = match bits {
            4 => Some(if info.clr_used == 0 { 64 } else { info.clr_used.wrapping_mul(4) }),
            8 => Some(if info.clr_used == 0 { 1024 } else { info.clr_used.wrapping_mul(4) }),
            _ => None,
        };
        let ok = 'load: {
            if let Some(n) = pal {
                let mut p = vec![0u8; n as usize];
                if !rec.get_field_void(&mut p, n) {
                    break 'load false;
                }
                info.set_palette(&p);
            }
            let mut px = vec![0u8; size as usize];
            if !rec.get_field_void(&mut px, size) {
                break 'load false;
            }
            translate_bmp(buf, &info, &px)
        };
        buf.unlock(LOCK_READ);
        ok
    }

    /// Shuts the buffer down, initialises it at width, height and `ct`, and locks it (0x8080). Reads `width * height` u32 values as one array and, when that read succeeds, sets the pixels row by row. Unlocks, and returns the array read's result.
    fn load_v0(
        &self,
        buf: &dyn BufferInterface,
        rec: &dyn PersistDBSerialRecord,
        w: u32,
        h: u32,
        ct: BufferColorType,
    ) -> bool {
        buf.shutdown();
        if !buf.init(w, h, ct) {
            return false;
        }
        if !buf.lock(LOCK_READ) {
            return false;
        }
        let n = w.wrapping_mul(h);
        let mut v = vec![0u32; n as usize];
        let ok = rec.get_field_uint32_array(&mut v, n);
        if ok {
            for y in 0..h {
                for x in 0..w {
                    buf.set_pixel(x, y, v[(w * y + x) as usize]);
                }
            }
        }
        buf.unlock(LOCK_READ);
        ok
    }

    /// Shuts the buffer down and initialises it at width and height with the header's type (its bits looked up from the type), then locks it (0x8040).
    /// The header's `size` bytes are read straight into the surface when its stride is `width * bytes`. Otherwise they are read into a temporary and copied row by row: the source advances by the stride and the destination by the packed row, so the copy is skewed (kept as is).
    /// Unlocks. If the read succeeded, the buffer is converted to the header's own type. This is a no-op, since it is already that type; `ct` is not used.
    fn load_v1(&self, buf: &dyn BufferInterface, rec: &dyn PersistDBSerialRecord, hdr: &BuffResHdr) -> bool {
        let ct = BufferColorType::of(hdr.color_type.cast_unsigned());
        buf.shutdown();
        if !buf.init(hdr.width, hdr.height, ct) {
            return false;
        }
        let bytes = ct.bits_per_pixel >> 3;
        if !buf.lock(LOCK_RW) {
            return false;
        }
        let ok = {
            let mut s = Surface::of(buf);
            let row = hdr.width.wrapping_mul(bytes);
            let mut tmp = vec![0u8; hdr.size as usize];
            let read = rec.get_field_void(&mut tmp, hdr.size);
            if s.stride == row {
                if read {
                    s.copy_in(0, &tmp);
                }
                read
            } else if read {
                if hdr.height != 0 {
                    for y in 0..hdr.height as usize {
                        let src_at = y * s.stride as usize;
                        let src: Vec<u8> = (0..row as usize).map(|i| byte(&tmp, src_at + i)).collect();
                        s.copy_in(y * row as usize, &src);
                    }
                }
                true
            } else {
                false
            }
        };
        buf.unlock(LOCK_RW);
        if !ok {
            return false;
        }
        graphic::buffer_extra::convert_buffer_from_format_to_format(buf, hdr.color_type.cast_unsigned())
    }

    /// As `load_v1` up to the lock. The header's `size` bytes are read (a u32 and the `RefPack` stream) and decoded with `decoderef` from byte 4 into the surface (stride `width * bytes`) or a temporary copied row by row.
    /// The decoded size must be `height * width * bytes` and not 0. Unlocks, then converts the buffer to the header's type.
    fn load_v2(&self, buf: &dyn BufferInterface, rec: &dyn PersistDBSerialRecord, hdr: &BuffResHdr) -> bool {
        let ct = BufferColorType::of(hdr.color_type.cast_unsigned());
        buf.shutdown();
        if !buf.init(hdr.width, hdr.height, ct) {
            return false;
        }
        let bytes = ct.bits_per_pixel >> 3;
        if !buf.lock(LOCK_RW) {
            return false;
        }
        let ok = {
            let mut s = Surface::of(buf);
            let row = hdr.width.wrapping_mul(bytes);
            let total = hdr.height.wrapping_mul(row);
            let mut data = vec![0u8; hdr.size as usize];
            if rec.get_field_void(&mut data, hdr.size) {
                let mut out = vec![0u8; total as usize];
                let n = decoderef(data.get(4..).unwrap_or(&[]), &mut out);
                let ok = n == total && n != 0;
                if s.stride == row {
                    s.copy_in(0, &out);
                } else if ok {
                    for y in 0..hdr.height as usize {
                        s.copy_in(y * s.stride as usize, &out[y * row as usize..(y + 1) * row as usize]);
                    }
                }
                ok
            } else {
                false
            }
        };
        buf.unlock(LOCK_RW);
        if !ok {
            return false;
        }
        graphic::buffer_extra::convert_buffer_from_format_to_format(buf, hdr.color_type.cast_unsigned())
    }
}

/// Chooses the translation by the bitmap's bit depth and the buffer's bits per pixel: 4 -> 16; 24 -> 16, 32 or 24; 8 -> 8 or 16; anything else returns 0.
fn translate_bmp(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) -> bool {
    let bpp = buf.get_bits_per_pixel();
    match (info.bit_count, bpp) {
        (4, 16) => translate_4_to_16(buf, info, px),
        (24, 16) => translate_24_to_16(buf, info, px),
        (24, 32) => translate_24_to_32(buf, info, px),
        (24, 24) => translate_24_to_24(buf, info),
        (8, 8) => translate_8_to_8(buf, info, px),
        (8, 16) => translate_8_to_16(buf, info, px),
        _ => return false,
    }
    true
}

/// Converts the 16 palette entries with `ConvertRGBValueToNative`. Rows are written bottom-up, two pixels per source byte (high nibble first), each source row padded to 4 bytes.
/// With an odd width, the second pixel of the last byte lands one past the row: the first pixel of the row above, or past the surface for the last row.
fn translate_4_to_16(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let pal: Vec<u16> = (0..16).map(|i| info.native16(buf, i)).collect();
    let w = info.width;
    let mut s = Surface::of(buf);
    let half = (s.stride >> 1) as usize;
    let h = info.height;
    let mut src = 0usize;
    let mut dst = ((h - 1).cast_unsigned() as usize).wrapping_mul(half) * 2;
    for _ in 0..h {
        let unpadded = ((w * 4 - 1).cast_unsigned() | 7).wrapping_add(1) >> 3;
        let pad = 1u32.wrapping_sub(unpadded).wrapping_add(unpadded.wrapping_sub(1) | 3) as usize;
        let used = (((w - 1).cast_unsigned()) >> 1) as usize + 1;
        if w > 0 {
            let mut x = 0;
            let mut p = src;
            while x < w {
                let b = byte(px, p);
                s.put16(dst + x.wrap::<usize>() * 2, pal[(b >> 4) as usize]);
                s.put16(dst + 2 + x.wrap::<usize>() * 2, pal[(b & 0xf) as usize]);
                p += 1;
                x += 2;
            }
            src += used;
        }
        src += pad;
        dst = dst.wrapping_sub(half * 2);
    }
}

/// Rows are written bottom-up, with the indices copied as they are. Each source row is padded to 4 bytes.
fn translate_8_to_8(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let w = info.width;
    let mut s = Surface::of(buf);
    let stride = s.stride as usize;
    let mut dst = ((info.height - 1).cast_unsigned() as usize).wrapping_mul(stride);
    let mut src = 0usize;
    for _ in 0..info.height {
        let pad = (((w - 1).cast_unsigned() | 3).wrapping_add(1u32.wrapping_sub(w.cast_unsigned()))) as usize;
        if w > 0 {
            for x in 0..w.wrap::<usize>() {
                s.put8(dst + x, byte(px, src + x));
            }
            src += w.wrap::<usize>();
        }
        src += pad;
        dst = dst.wrapping_sub(stride);
    }
}

/// Converts the 256 palette entries with `ConvertRGBValueToNative`. Rows are written bottom-up, and each source row is padded to 4 bytes.
fn translate_8_to_16(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let pal: Vec<u16> = (0..256).map(|i| info.native16(buf, i)).collect();
    let w = info.width;
    let mut s = Surface::of(buf);
    let half = (s.stride >> 1) as usize;
    let mut dst = ((info.height - 1).cast_unsigned() as usize).wrapping_mul(half) * 2;
    let mut src = 0usize;
    for _ in 0..info.height {
        let pad = (((w - 1).cast_unsigned() | 3).wrapping_add(1u32.wrapping_sub(w.cast_unsigned()))) as usize;
        if w > 0 {
            for x in 0..w.wrap::<usize>() {
                s.put16(dst + x * 2, pal[byte(px, src + x) as usize]);
            }
            src += w.wrap::<usize>();
        }
        src += pad;
        dst = dst.wrapping_sub(half * 2);
    }
}

/// Rows are written bottom-up. Each pixel is converted with `ConvertRGBValueToNative` from source bytes 2, 1, 0. Each source row is padded to 4 bytes.
fn translate_24_to_16(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let w = info.width;
    let mut s = Surface::of(buf);
    let half = (s.stride >> 1) as usize;
    let mut dst = ((info.height - 1).cast_unsigned() as usize).wrapping_mul(half) * 2;
    let mut src = 0usize;
    let mut rows = info.height.cast_unsigned();
    while rows != 0 {
        let pad = ((w * 3 - 1).cast_unsigned() | 3).wrapping_add(1).wrapping_sub((w * 3).cast_unsigned()) as usize;
        let mut end = src;
        for x in 0..w.max(0).wrap::<usize>() {
            let v = buf.convert_rgb_value_to_native(
                byte(px, src + 3 * x + 2),
                byte(px, src + 3 * x + 1),
                byte(px, src + 3 * x),
            );
            end = src + (x + 1) * 3;
            s.put16(dst + x * 2, v.trunc::<u16>());
        }
        src = end + pad;
        dst = dst.wrapping_sub(half * 2);
        rows -= 1;
    }
}

/// The source is not read: every pixel of every row (bottom-up from `(height - 1) * stride`) is set to 255, 255, 255.
fn translate_24_to_24(buf: &dyn BufferInterface, info: &BitmapInfo) {
    let mut s = Surface::of(buf);
    let stride = s.stride as usize;
    let mut at = ((info.height - 1).cast_unsigned() as usize).wrapping_mul(stride) + 2;
    for _ in 0..info.height.max(0) {
        let mut p = at;
        for _ in 0..info.width.max(0) {
            s.put8(p - 2, 255);
            s.put8(p - 1, 255);
            s.put8(p, 255);
            p += 3;
        }
        at = at.wrapping_sub(stride);
    }
}

/// For `y` from height down to 1, the u32 at byte offset `y * (stride >> 2)` of the source and of the surface is copied `width` times with alpha 0xff. The offset is counted in bytes, not pixels, and is kept that way.
fn translate_24_to_32(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let mut s = Surface::of(buf);
    let quarter = (s.stride >> 2) as usize;
    let mut y = info.height.cast_unsigned() as usize;
    while y != 0 {
        let at = y * quarter;
        for x in 0..info.width.max(0).wrap::<usize>() {
            let o = at + 4 * x;
            let v = u32::from_le_bytes([byte(px, o), byte(px, o + 1), byte(px, o + 2), byte(px, o + 3)]);
            s.put32(o, v | 0xff00_0000);
        }
        y -= 1;
    }
}

impl Object for BufferResource {
    framework::interfaces! { roles BufferResource { dyn BufferResourceInterface, dyn PersistResourceInterface, dyn Object } }
    // Asks the buffer first, and a hit answers. Then the resource answers its own IDs
    // (`BufferResourceInterface`, the persist resource's, 1) with itself.
    fn by_id(self: Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.buffer_face(iid).or_else(|| {
            matches!(iid, IID_IGZ_BUFFER_RESOURCE | IID_IGZ_PERSIST_RESOURCE | 1).then(|| self as framework::DynObj)
        })
    }
    fn interface_ids() -> &'static [u32] {
        &[IID_IGZ_BUFFER_RESOURCE, IID_IGZ_PERSIST_RESOURCE, 1]
    }
}

persist::persist_resource_base!(BufferResource);

// Dropping the resource releases the buffer (the `RefCell` drop).
// The debug tag slots (instance, class and type) are not slots of this crate's persist-resource trait.

impl BufferResourceInterface for BufferResource {
    /// Takes a reference to the new buffer, releases the old one, and returns true.
    fn set_buffer(&self, b: Option<&Rc<dyn BufferInterface>>) -> bool {
        *self.buffer.borrow_mut() = b.cloned();
        true
    }
    /// The held buffer as an `BufferInterface`; `None` without a buffer.
    fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buf().and_then(|b| buffer_qi(&b, IID_IGZBUFFER)).and_then(|x| x.role::<dyn BufferInterface>())
    }
    /// The held buffer viewed through interface `iid`; `None` without a buffer or when the
    /// buffer does not answer `iid`.
    fn buffer_as(&self, iid: u32) -> Option<DynObj> {
        self.buf().and_then(|b| buffer_qi(&b, iid))
    }
    /// Needs a record and a buffer, and reads 8 bytes. If the first two bytes are 'BM', reads the 6 remaining bytes of the file header and loads a bitmap with `load_bitmap`.
    /// Otherwise the first u32 selects the version. 0x62b9da24 is version 0: the second u32 is the width, then a u32 height, loaded by `load_v0`. Versions 1 and 2 have the data size as the second u32, followed by the width and height u32s and the color type (Sint32), loaded by `load_v1` and `load_v2`. Anything else returns 0.
    fn load_from_serial_record(&self, rec: Option<&dyn PersistDBSerialRecord>, ct: &BufferColorType) -> bool {
        let (Some(rec), Some(buf)) = (rec, self.buf()) else { return false };
        let mut head = [0u8; 8];
        if !rec.get_field_void(&mut head, 8) {
            return false;
        }
        if u16::from_le_bytes([head[0], head[1]]) == BMP_MAGIC {
            let mut rest = [0u8; 6];
            rec.get_field_void(&mut rest, 6);
            return self.load_bitmap(&*buf, rec, *ct);
        }
        let v = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let second = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        match v {
            BUFFER_RESOURCE_TYPE => {
                let mut h = 0u32;
                if !rec.get_field_uint32(&mut h) {
                    return false;
                }
                self.load_v0(&*buf, rec, second, h, *ct)
            }
            1 | 2 => {
                let mut hdr = BuffResHdr { version: v, size: second, ..Default::default() };
                if !rec.get_field_uint32(&mut hdr.width)
                    || !rec.get_field_uint32(&mut hdr.height)
                    || !rec.get_field_sint32(&mut hdr.color_type)
                {
                    return false;
                }
                if v == 1 { self.load_v1(&*buf, rec, &hdr) } else { self.load_v2(&*buf, rec, &hdr) }
            }
            _ => false,
        }
    }
    /// Needs a record and a buffer. Locks the buffer (0x8040), returning 0 if that fails.
    /// Version 2 uses `save_v2`, and 0x55d4fb53 uses `save_bitmap_24`; any other version returns 0. Then unlocks.
    fn save_to_serial_record(&self, rec: Option<&dyn PersistDBSerialRecord>, version: u32) -> bool {
        let (Some(rec), Some(buf)) = (rec, self.buf()) else { return false };
        if !buf.lock(LOCK_RW) {
            return false;
        }
        let r = match version {
            BUFFER_WRITE_V2 => self.save_v2(&*buf, rec),
            BUFFER_WRITE_BITMAP_24 => self.save_bitmap_24(&*buf, rec),
            _ => false,
        };
        buf.unlock(LOCK_RW);
        r
    }
}

// ---------------------------------------------------------------------------------------------
// BufferResourceFactory
// ---------------------------------------------------------------------------------------------

/// A buffer record that could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferLoadError;

/// The slots of the `BufferResourceFactoryInterface` subobject.
pub trait BufferResourceFactoryInterface {
    /// Loads the buffer stored in the file at `path`, decoded to `ct`; `None` when the file
    /// cannot be opened or decoded.
    fn load_from_file(
        &self,
        path: &EngineString,
        flip_rows: bool,
        ct: &BufferColorType,
        keep_alpha: bool,
    ) -> Option<Rc<dyn BufferInterface>>;
    /// slot 4 SaveToFile(StringInterface const&, BufferInterface*)
    fn save_to_file(&self, path: &EngineString, buf: Option<&Rc<dyn BufferInterface>>) -> bool;
    /// Loads a buffer from an executable resource id; `None` when unsupported.
    fn load_from_resource_id(
        &self,
        id: i32,
        flip_rows: bool,
        ct: &BufferColorType,
        keep_alpha: bool,
    ) -> Option<Rc<dyn BufferInterface>>;
    /// Loads a buffer from a resource id of `module`; `None` when unsupported.
    fn load_from_resource_id_2(&self, module: *mut std::ffi::c_void, id: u32) -> Option<Rc<dyn BufferInterface>>;
    /// Loads a buffer from a serial record. `Err` when the record cannot be decoded; `Ok(None)`
    /// when it decoded without producing a buffer.
    fn load_from_serial_record(
        &self,
        rec: Option<&dyn PersistDBSerialRecord>,
        strict: bool,
    ) -> Result<Option<Rc<dyn BufferInterface>>, BufferLoadError>;
    /// slot 8 SaveToSerialRecord(BufferInterface*, PersistDBSerialRecord*)
    fn save_to_serial_record(
        &self,
        buf: Option<&Rc<dyn BufferInterface>>,
        rec: Option<&dyn PersistDBSerialRecord>,
    ) -> bool;
    /// slot 9 SetColorType(BufferColorType const&)
    fn set_color_type(&self, ct: &BufferColorType);
    /// slot 10 PushWriteVersion(unsigned int)
    fn push_write_version(&self, v: u32) -> bool;
    /// slot 11 `PopWriteVersion()`
    fn pop_write_version(&self) -> bool;
    /// slot 12 `GetWriteVersion()` const
    fn get_write_version(&self) -> u32;
}

/// The buffer resource factory: the persist resource factory base, the color type
/// and the deque of write versions.
pub struct BufferResourceFactory {
    color_type: Cell<BufferColorType>,
    versions: RefCell<VecDeque<u32>>,
}

impl BufferResourceFactory {
    /// The factory starts with the color type `0x10_00000003` (type 3, 16 bits) and the write version list [2].
    pub fn new() -> Self {
        BufferResourceFactory {
            color_type: Cell::new(BufferColorType::from_packed(0x10_0000_0003)),
            versions: RefCell::new(VecDeque::from([BUFFER_WRITE_V2])),
        }
    }
    /// The color type.
    pub fn color_type(&self) -> BufferColorType {
        self.color_type.get()
    }
}

impl Default for BufferResourceFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferResourceFactoryInterface for BufferResourceFactory {
    /// Opens a DBSDF record with no segment, initialised on the path in mode 1; failing returns no buffer.
    /// A `BufferResource` loads from the record in `ct`. If it yields a buffer, that buffer is handed out as an `BufferInterface`. The record is closed, then both are dropped.
    fn load_from_file(
        &self,
        path: &EngineString,
        _a2: bool,
        ct: &BufferColorType,
        _a4: bool,
    ) -> Option<Rc<dyn BufferInterface>> {
        let rec = DBSDFRecord::new(None);
        if !rec.init(&zero_key(), path, SDF_READ) {
            return None;
        }
        let res = BufferResource::new();
        let loaded =
            BufferResourceInterface::load_from_serial_record(&*res, Some(&*rec as &dyn PersistDBSerialRecord), ct)
                .then(|| res.buffer())
                .flatten();
        PersistDBRecord::close(&*rec);
        loaded
    }
    /// No buffer returns 0. Opens a DBSDF record initialised in mode 3; failing returns 0.
    /// A `BufferResource` holding the buffer saves to the record in the factory's write version. The record is closed, then both are dropped.
    fn save_to_file(&self, path: &EngineString, buf: Option<&Rc<dyn BufferInterface>>) -> bool {
        let Some(buf) = buf else { return false };
        let rec = DBSDFRecord::new(None);
        if !rec.init(&zero_key(), path, SDF_WRITE) {
            return false;
        }
        let res = BufferResource::new();
        res.set_buffer(Some(buf));
        let ok = BufferResourceInterface::save_to_serial_record(
            &*res,
            Some(&*rec as &dyn PersistDBSerialRecord),
            self.get_write_version(),
        );
        PersistDBRecord::close(&*rec);
        ok
    }
    /// Always returns no buffer.
    fn load_from_resource_id(
        &self,
        _id: i32,
        _a2: bool,
        _ct: &BufferColorType,
        _a4: bool,
    ) -> Option<Rc<dyn BufferInterface>> {
        None
    }
    /// Builds a bitmap-resource record on the stack and drops it. Returns no buffer.
    fn load_from_resource_id_2(&self, _module: *mut std::ffi::c_void, _id: u32) -> Option<Rc<dyn BufferInterface>> {
        None
    }
    /// Loads a buffer resource from the record using the stored color type. If the load produces a buffer, that buffer is handed out. The returned value reflects the load, not the interface query.
    fn load_from_serial_record(
        &self,
        rec: Option<&dyn PersistDBSerialRecord>,
        _a2: bool,
    ) -> Result<Option<Rc<dyn BufferInterface>>, BufferLoadError> {
        let res = BufferResource::new();
        if !BufferResourceInterface::load_from_serial_record(&*res, rec, &self.color_type.get()) {
            return Err(BufferLoadError);
        }
        Ok(res.buffer())
    }
    /// Returns 0 unless both a buffer and a record are supplied. Otherwise the buffer is saved into the record using the current write version.
    fn save_to_serial_record(
        &self,
        buf: Option<&Rc<dyn BufferInterface>>,
        rec: Option<&dyn PersistDBSerialRecord>,
    ) -> bool {
        let (Some(buf), Some(rec)) = (buf, rec) else { return false };
        let res = BufferResource::new();
        res.set_buffer(Some(buf));
        BufferResourceInterface::save_to_serial_record(&*res, Some(rec), self.get_write_version())
    }
    /// Sets the color type this factory uses when loading and saving buffers.
    fn set_color_type(&self, ct: &BufferColorType) {
        self.color_type.set(*ct);
    }
    /// Pushes a version onto the write-version stack and returns true.
    fn push_write_version(&self, v: u32) -> bool {
        self.versions.borrow_mut().push_back(v);
        true
    }
    /// Pops the most recent write version, but never removes the last remaining one. Returns false if fewer than two versions are stored, otherwise true.
    fn pop_write_version(&self) -> bool {
        let mut v = self.versions.borrow_mut();
        if v.len() < 2 {
            return false;
        }
        v.pop_back();
        true
    }
    /// Returns the most recent write version, or 2 when none are stored.
    fn get_write_version(&self) -> u32 {
        self.versions.borrow().back().copied().unwrap_or(BUFFER_WRITE_V2)
    }
}

impl BufferResourceFactoryInterface for PersistFactory<BufferResourceFactory> {
    framework::delegate! { to self.child;
        fn load_from_file(&self, path: &EngineString, flip_rows: bool, ct: &BufferColorType, keep_alpha: bool) -> Option<Rc<dyn BufferInterface>>;
        fn save_to_file(&self, path: &EngineString, buf: Option<&Rc<dyn BufferInterface>>) -> bool;
        fn load_from_resource_id(&self, id: i32, flip_rows: bool, ct: &BufferColorType, keep_alpha: bool) -> Option<Rc<dyn BufferInterface>>;
        fn load_from_resource_id_2(&self, module: *mut std::ffi::c_void, id: u32) -> Option<Rc<dyn BufferInterface>>;
        fn load_from_serial_record(&self, rec: Option<&dyn PersistDBSerialRecord>, strict: bool) -> Result<Option<Rc<dyn BufferInterface>>, BufferLoadError>;
        fn save_to_serial_record(&self, buf: Option<&Rc<dyn BufferInterface>>, rec: Option<&dyn PersistDBSerialRecord>) -> bool;
        fn set_color_type(&self, ct: &BufferColorType);
        fn push_write_version(&self, v: u32) -> bool;
        fn pop_write_version(&self) -> bool;
        fn get_write_version(&self) -> u32;
    }
}

impl ResourceFactoryChild for BufferResourceFactory {
    /// Only handles the buffer resource type `0x62b9da24`. Creates a new buffer resource, takes a reference, queries it for the requested interface, then releases its own reference.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<DynObj> {
        if type_id != BUFFER_RESOURCE_TYPE {
            return None;
        }
        BufferResource::new().by_id(iid)
    }
    /// Requires the resource to be of type `0x62b9da24` and to support interface `0x22b9da52`. Then loads it from the record using the stored color type.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        if res.get_type() != BUFFER_RESOURCE_TYPE {
            return false;
        }
        let Some(face) = BufferResource::concrete(res) else {
            return false;
        };
        face.load_from_serial_record(Some(&**rec), &self.color_type.get())
    }
    /// Applies the same checks as `serial_read`, then saves the resource to the record using the current write version.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        if res.get_type() != BUFFER_RESOURCE_TYPE {
            return false;
        }
        let Some(face) = BufferResource::concrete(res) else {
            return false;
        };
        face.save_to_serial_record(Some(&**rec), self.get_write_version())
    }
    const FACE: bool = true;
    const OWN_IID: u32 = IID_IGZ_BUFFER_RESOURCE_FACTORY;
}

/// Creates a new buffer resource factory.
pub fn create_gz_buffer_resource_factory() -> Box<dyn Object> {
    Box::new(super::ComRc(PersistFactory::new(BufferResourceFactory::new())))
}

#[cfg(test)]
mod tests;
