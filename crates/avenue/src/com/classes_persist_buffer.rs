//! Loaders for BMP (plain and RLE8) and TGA (plain and RLE) images into a buffer-style buffer,
//! plus the factory's own serial format (versions 1 and 2, and the pixel array).
//! Differences from the original, besides the bounds of [`super::classes_buffer`]
//! (every surface and source access is bounds-checked; uninitialised buffers are zeros):
//! The constructor's first lookup of CLSID 0xc470d326 always fails because no class is registered
//! under it, so only the buffer-class path (0xc470d325) is used. The related pointer slot, and its
//! uses in the interface lookup and the destructor, are omitted with it.
//! Creating the buffer through the graphics system is `PixelBuffer::new()`.
//! In `LoadFromSerialRecord`, a header field that cannot be read (versions 1 and 2) is taken as 0
//! rather than dereferenced.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::{EngineString, PersistDBSerialRecord};
use framework::DynObj;
use framework::Object;
use framework::cast::*;
use framework::rgb_color_converter::{Format, RGBColorConverter};
use graphic::buffer::BufferInterface;
use graphic::color_type::BufferColorType;
use persist::iface::{PersistResourceInterface, PersistResourceKey};

use super::classes_buffer::{
    BitmapInfo, BufferLoadError, Surface, buffer_qi, byte, decoderef, encoderef, new_gz_buffer, zero_key,
};
use super::classes_misc::{PersistFactory, ResourceFactoryChild};

/// The resource type id, also the factory's pixel-array version.
pub const PERSIST_BUFFER_RESOURCE_TYPE: u32 = 0x856d_dbac;
/// The `PersistBufferResourceInterface` interface id.
pub const IID_IGZ_PERSIST_BUFFER_RESOURCE: u32 = 0x06f1_568e;
/// The `PersistBufferResourceFactoryInterface` interface id.
pub const IID_IGZ_PERSIST_BUFFER_RESOURCE_FACTORY: u32 = 0x656d_dc26;
/// Class id of the buffer resource factory.
pub const CLSID_GZ_PERSIST_BUFFER_RESOURCE_FACTORY: u32 = 0x656d_dc30;
const BMP_MAGIC: u16 = 0x4d42;
const LOCK_READ: u32 = 0x8080;
const LOCK_RW: u32 = 0x8040;
/// The blit lock used by `SerialRead`.
const LOCK_BLT: u32 = 0x8010;

/// Builds a colour type from the low 16 bits of the value, for the valid types 2..9.
fn color_type_of16(v: u32) -> BufferColorType {
    BufferColorType::of(v & 0xffff)
}

// ---------------------------------------------------------------------------------------------
// PersistBufferResource
// ---------------------------------------------------------------------------------------------

/// `PersistBufferResourceInterface`: the slots of its embedded subobject.
pub trait PersistBufferResourceInterface: Object {
    /// The held buffer viewed through interface `iid`, or `None` without a buffer or when it
    /// does not answer that interface.
    fn buffer_as(&self, iid: u32) -> Option<DynObj>;
    fn get_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
    fn set_buffer(&self, b: Option<&Rc<dyn BufferInterface>>);
}
framework::interface_id!(dyn PersistBufferResourceInterface = IID_IGZ_PERSIST_BUFFER_RESOURCE);

/// `PersistBufferResource` (0x58 bytes): the persist resource base, the buffer, the
/// color type and the dither error rows (a list of unsigned ints).
pub struct PersistBufferResource {
    key: Cell<PersistResourceKey>,
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    color_type: Cell<BufferColorType>,
    dither: RefCell<Vec<u32>>,
}

framework::concrete_slot!(PersistBufferResource);

/// The 14-byte BITMAPFILEHEADER fields the loaders use.
struct FileHeader {
    magic: u16,
    size: u32,
    off_bits: u32,
}

impl FileHeader {
    fn parse(b: &[u8; 14]) -> Self {
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        FileHeader { magic: u16::from_le_bytes([b[0], b[1]]), size: u32_at(2), off_bits: u32_at(10) }
    }
}

/// Bytes the 40-byte header's biSizeImage holds.
fn size_image(h: &[u8; 40]) -> u32 {
    u32::from_le_bytes([h[20], h[21], h[22], h[23]])
}

impl PersistBufferResource {
    /// Constructs the base with no buffer and the given colour type. The lookup of CLSID 0xc470d326 always fails (see the module notes), so the buffer is created from CLSID 0xc470d325 instead.
    pub fn new(ct: BufferColorType) -> Rc<Self> {
        Self::with_buffer(ct, Some(new_gz_buffer()))
    }

    pub fn with_buffer(ct: BufferColorType, buffer: Option<Rc<dyn BufferInterface>>) -> Rc<Self> {
        {
            let rc = Rc::new(PersistBufferResource {
                key: Cell::new(zero_key()),
                buffer: RefCell::new(buffer),
                color_type: Cell::new(ct),
                dither: RefCell::new(Vec::new()),
            });
            PersistBufferResource::publish_concrete(&rc);
            rc
        }
    }

    /// The color type.
    pub fn color_type(&self) -> BufferColorType {
        self.color_type.get()
    }

    fn buf(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().clone()
    }

    /// Tries the BMP loader. On failure it seeks back to the start of the record (a failed seek counts as 0) and tries the TGA loader.
    pub fn load_from_record(&self, rec: &dyn PersistDBSerialRecord, _a2: bool) -> bool {
        if self.load_bmp_from_record(rec, false) {
            return true;
        }
        if !rec.seek_absolute(0) {
            return false;
        }
        self.load_tga_from_record(rec, false)
    }

    /// Loads a BMP file from a path; an empty path returns 0.
    /// Reads the 14-byte file header (must start with 'BM', else 0) and up to 1064 bytes of BITMAPINFO (header plus 256 palette entries, whatever the read yields).
    /// Compression must be 0 or 1 and the bit depth 4, 8 or 24, else 0. The row size is (width + (width & 1)) / 2 bytes for 4-bit images, otherwise width * (bits / 8), padded to 4.
    /// RLE8 reads 2 * size bytes from the pixel offset and decodes them (see [`rle8_decode_file`]). Plain images read size bytes from the pixel offset, all of them or 0.
    /// Then initialises the buffer to width, height and the colour type, locks it with flag 0x8040, translates the pixels with `bmp_translate`, and unlocks.
    pub fn load_from_file(&self, path: &EngineString, _a2: bool, ct: BufferColorType, _a4: bool) -> bool {
        use std::io::{Read, Seek, SeekFrom};
        if path.as_str().is_empty() {
            return false;
        }
        let Ok(mut f) = std::fs::File::open(path.as_str()) else { return false };
        let mut fh = [0u8; 14];
        if f.read_exact(&mut fh).is_err() {
            return false;
        }
        let fh = FileHeader::parse(&fh);
        if fh.magic != BMP_MAGIC {
            return false;
        }
        let mut infob = vec![0u8; 1064];
        let mut got = 0;
        while got < infob.len() {
            match f.read(&mut infob[got..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => got += k,
            }
        }
        let hdr: [u8; 40] = infob[..40].try_into().unwrap();
        let mut info = BitmapInfo::from_header(&hdr);
        info.set_palette(&infob[40..]);
        let bits = u32::from(info.bit_count);
        if info.compression > 1 || bits > 24 || (0x0100_0110u32 >> bits) & 1 == 0 {
            return false;
        }
        let w = info.width;
        let row_raw = if bits == 4 { ((w & 1) + w) / 2 } else { w.wrapping_mul(((bits & 0xfff8) >> 3).cast_signed()) };
        let row = ((row_raw.cast_unsigned()).wrapping_sub(1) | 3).wrapping_add(1);
        let size = (info.height.cast_unsigned()).wrapping_mul(row);
        let mut px = vec![0u8; size as usize];
        if info.compression == 1 {
            let n = size.wrapping_mul(2);
            if f.seek(SeekFrom::Start(u64::from(fh.off_bits))).is_err() {
                return false;
            }
            let mut rle = vec![0u8; n as usize];
            let mut read = 0;
            while read < rle.len() {
                match f.read(&mut rle[read..]) {
                    Ok(0) | Err(_) => break,
                    Ok(k) => read += k,
                }
            }
            if read != 0 && size != 0 {
                rle8_decode_file(&rle, &mut px, row);
            }
        } else if f.seek(SeekFrom::Start(u64::from(fh.off_bits))).is_err() || f.read_exact(&mut px).is_err() {
            return false;
        }
        let Some(buf) = self.buf() else { return false };
        if !buf.init(info.width.cast_unsigned(), info.height.cast_unsigned(), ct) || !buf.lock(LOCK_RW) {
            return false;
        }
        let r = self.bmp_translate(&*buf, &info, &px);
        buf.unlock(LOCK_RW);
        r
    }

    /// Loads a BMP from a record.
    /// Reads the 14-byte file header (must start with 'BM', else 0) and the 40-byte info header (compression 0 or 1, depth 4, 8 or 24, else 0).
    /// The row size is width * (bits / 8) padded to 4, or 0 for 4-bit images, into a zeroed vector of height * row bytes.
    /// A palette is read when the used-colour count is non-zero and the image is RLE or 8-bit (count * 4 bytes, or 1024). If the pixel offset + 14 is below 54, returns 0.
    /// RLE8 reads biSizeImage bytes (or bfSize - bfOffBits when that is below bfSize, else 0), decoded by [`rle8_decode_record`]. Plain images read the `size` bytes (a failed read gives 0).
    /// Then initialises the buffer to width, height and the colour type, locks it with flag 0x8040, translates the pixels, and unlocks.
    pub fn load_bmp_from_record(&self, rec: &dyn PersistDBSerialRecord, _a2: bool) -> bool {
        let mut fhb = [0u8; 14];
        if !rec.get_field_void(&mut fhb, 14) {
            return false;
        }
        let fh = FileHeader::parse(&fhb);
        if fh.magic != BMP_MAGIC {
            return false;
        }
        let mut hdr = [0u8; 40];
        if !rec.get_field_void(&mut hdr, 40) {
            return false;
        }
        let mut info = BitmapInfo::from_header(&hdr);
        let bits = u32::from(info.bit_count);
        if info.compression > 1 || bits > 24 || (0x0100_0110u32 >> bits) & 1 == 0 {
            return false;
        }
        let row = ((info.width.cast_unsigned()).wrapping_mul(bits >> 3).wrapping_sub(1) | 3).wrapping_add(1);
        let size = (info.height.cast_unsigned()).wrapping_mul(row);
        let mut px = vec![0u8; size as usize];
        if info.clr_used != 0 || info.compression == 1 || bits == 8 {
            let n = if info.clr_used != 0 { info.clr_used.wrapping_mul(4) } else { 1024 };
            let mut p = vec![0u8; n as usize];
            rec.get_field_void(&mut p, n);
            info.set_palette(&p);
        }
        if u64::from(fh.off_bits) + 14 < 54 {
            return false;
        }
        if info.compression == 1 {
            let si = size_image(&hdr);
            let n = if si != 0 { si } else { fh.size.wrapping_sub(fh.off_bits) };
            if n >= fh.size {
                return false;
            }
            let mut rle = vec![0u8; n as usize];
            rec.get_field_void(&mut rle, n);
            rle8_decode_record(&rle, &mut px, row, info.height.cast_unsigned());
        } else if !rec.get_field_void(&mut px, size) {
            return false;
        }
        let Some(buf) = self.buf() else { return false };
        if !buf.init(info.width.cast_unsigned(), info.height.cast_unsigned(), self.color_type.get())
            || !buf.lock(LOCK_RW)
        {
            return false;
        }
        let r = self.bmp_translate(&*buf, &info, &px);
        buf.unlock(LOCK_RW);
        r
    }

    /// Loads a TGA from a record, starting at its beginning. Reads the 18-byte header field by field (u8 id length, colour map type, image type; u16 map start, map length; u8 map entry bits; u16 x, y, width, height; u8 depth, descriptor), then skips the id and colour map.
    /// Only image type 2 is accepted, with or without RLE (bit 8). The width * height * bytes pixels are read raw, or decoded from the rest of the record (RLE, [`tga_rle_decode`]).
    /// Initialises the buffer, locks it with flag 0x8080, and writes rows top-down (descriptor bit 0x20) or bottom-up.
    /// 16-bit pixels are converted from X1R5G5B5, with alpha 0x8000 when the descriptor has alpha bits. 32-bit pixels go through the ARGB4 dither (colour type 1 into a type-7 buffer) or a conversion from X8R8G8B8 with no alpha mask. 24-bit pixels are converted from R8G8B8. Other depths leave the buffer as initialised.
    /// Unlocks and returns 1.
    pub fn load_tga_from_record(&self, rec: &dyn PersistDBSerialRecord, _a2: bool) -> bool {
        if !rec.seek_absolute(0) {
            return false;
        }
        let (mut id_len, mut map_type, mut image_type, mut map_bits, mut depth, mut desc) =
            (0u8, 0u8, 0u8, 0u8, 0u8, 0u8);
        let (mut map_start, mut map_len, mut x0, mut y0, mut w, mut h) = (0u16, 0u16, 0u16, 0u16, 0u16, 0u16);
        let ok = rec.get_field_uint8_ref(&mut id_len)
            && rec.get_field_uint8_ref(&mut map_type)
            && rec.get_field_uint8_ref(&mut image_type)
            && rec.get_field_uint16(&mut map_start)
            && rec.get_field_uint16(&mut map_len)
            && rec.get_field_uint8_ref(&mut map_bits)
            && rec.get_field_uint16(&mut x0)
            && rec.get_field_uint16(&mut y0)
            && rec.get_field_uint16(&mut w)
            && rec.get_field_uint16(&mut h)
            && rec.get_field_uint8_ref(&mut depth)
            && rec.get_field_uint8_ref(&mut desc);
        if !ok {
            return false;
        }
        let map_bytes = (u32::from(map_bits) + 7) >> 3;
        if !rec.seek_relative(u32::from(id_len).wrapping_add(u32::from(map_len).wrapping_mul(map_bytes)).cast_signed())
        {
            return false;
        }
        if image_type & 0xf7 != 2 {
            return false;
        }
        let bytes = (u32::from(depth) + 7) >> 3;
        let total = u32::from(w) * u32::from(h) * bytes;
        let mut px = vec![0u8; total as usize];
        if image_type & 8 == 0 {
            if !rec.get_field_void(&mut px, total) {
                return false;
            }
        } else {
            let n = rec.get_size().wrapping_sub(rec.get_position());
            let mut raw = vec![0u8; n as usize];
            if !rec.get_field_void(&mut raw, n) {
                return false;
            }
            tga_rle_decode(&raw, &mut px, bytes, i64::from(total));
        }
        let Some(buf) = self.buf() else { return false };
        if !buf.init(u32::from(w), u32::from(h), self.color_type.get()) || !buf.lock(LOCK_READ) {
            return false;
        }
        let row = w as usize * bytes as usize;
        let (start, stride) = if desc & 0x20 == 0 {
            ((h as usize).saturating_sub(1) * row, -(row.cast_signed()))
        } else {
            (0, row.cast_signed())
        };
        let dst_fmt = Format::from_color_type(buf.get_color_type().color_type);
        let src_fmt = match depth {
            16 => Some(Format {
                bits: 16,
                alpha: if desc & 0xf != 0 { 0x8000 } else { 0 },
                red: 0x7c00,
                green: 0x3e0,
                blue: 31,
            }),
            32 if self.color_type.get().color_type == 1 && buf.get_color_type().color_type == 7 => {
                self.translate_argb8_to_argb4_dither(&*buf, i32::from(w), i32::from(h), &px, start, stride);
                None
            }
            32 => Some(Format { bits: 32, alpha: 0, red: 0xff_0000, green: 0xff00, blue: 0xff }),
            24 => Some(Format { bits: 24, alpha: 0, red: 0xff_0000, green: 0xff00, blue: 0xff }),
            _ => None,
        };
        if let Some(src_fmt) = src_fmt {
            let conv = RGBColorConverter::new(&dst_fmt, &src_fmt);
            convert_rows(&conv, &*buf, &px, start, stride, u32::from(w), u32::from(h));
        }
        buf.unlock(LOCK_READ);
        true
    }

    /// Translates BMP pixels into the buffer by the bitmap's bit depth and the buffer's bits per pixel: 4 -> 16; 24 -> 16 (the ARGB4 dither when the colour type is 1 and the buffer type 7); 32 or 24 (a copy that swaps R and B); 8 -> 8, 32 or 16; otherwise 0.
    fn bmp_translate(&self, buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) -> bool {
        let bpp = buf.get_bits_per_pixel();
        match (info.bit_count, bpp) {
            (4, 16) => translate_4_to_16(buf, info, px),
            (24, 16) => {
                if self.color_type.get().color_type == 1 && buf.get_color_type().color_type == 7 {
                    self.translate_24_to_argb4_dither(buf, info, px);
                } else {
                    translate_24_to_16(buf, info, px);
                }
            }
            (24, 32) => translate_24_to_32(buf, info, px),
            (24, 24) => memcpy_24_to_24(buf, info, px),
            (8, 8) => translate_8_to_8(buf, info, px),
            (8, 32) => translate_8_to_32(buf, info, px),
            (8, 16) => translate_8_to_16(buf, info, px),
            _ => return false,
        }
        true
    }

    /// Serpentine error diffusion shared by both ARGB4 dithers. The error buffer is resized to 2 * width + 4 and zeroed.
    /// `e` (from index 1) and `n` (width + 2 further) hold the error rows of this and the next line, swapped after each line. A line runs from `start` in direction `dir` (1, then -1, alternating) up to `end`. Afterwards start = end - dir, end = the old start - old dir, and dir is reversed.
    /// At each line start, e[start], n[start - dir] and n[start] are cleared.
    /// Each pixel adds the 4-bit fields of e[x] at bit offsets 4, 12, 20 and 28 to its channels, clamps them to 255, and writes the top nibbles as A4R4G4B4. The low nibbles (packed at bits 0, 8, 16, 24) are spread as 7/16 to e[x + dir], 1 (assigned, not added) to n[x + dir], 5 to n[x] and 3 to n[x - dir].
    /// `chan(x, y)` gives the pixel's four channels. `alpha` is false for 24-bit sources, in which case 0xf000 is written.
    fn dither(
        &self,
        buf: &dyn BufferInterface,
        width: i32,
        height: i32,
        alpha: bool,
        chan: impl Fn(i32, i32) -> [u32; 4],
    ) {
        let n_words = (width.cast_unsigned()).wrapping_mul(2).wrapping_add(4) as usize;
        let mut v = self.dither.borrow_mut();
        v.clear();
        v.resize(n_words, 0);
        let mut s = Surface::of(buf);
        let row_step = (s.stride & !1) as usize;
        let mut e_base: isize = 1;
        let mut n_base: isize = 1 + width as isize + 2;
        let at = |base: isize, i: isize| (base + i).cast_unsigned();
        let (mut start, mut dir, mut end) = (0i32, 1i32, width);
        let mut dst_row = 0usize;
        for y in 0..height {
            let get = |v: &Vec<u32>, i: usize| v.get(i).copied().unwrap_or(0);
            let set = |v: &mut Vec<u32>, i: usize, x: u32| {
                if let Some(p) = v.get_mut(i) {
                    *p = x;
                }
            };
            set(&mut v, at(e_base, start as isize), 0);
            set(&mut v, at(n_base, (start - dir) as isize), 0);
            set(&mut v, at(n_base, start as isize), 0);
            let mut x = start;
            while x != end {
                let w = get(&v, at(e_base, x as isize));
                let c = chan(x, y);
                let mut c0 = c[0] + ((w >> 4) & 0xf);
                let mut c1 = c[1] + ((w >> 12) & 0xf);
                let mut c2 = c[2] + ((w >> 20) & 0xf);
                let mut c3 = c[3] + (w >> 28);
                c0 = c0.min(255);
                c1 = c1.min(255);
                c2 = c2.min(255);
                c3 = c3.min(255);
                let top = if alpha { (c3 << 8) & 0xf000 } else { 0xf000 };
                let out = (c1 & 0xf0) | (c0 >> 4) | ((c2 << 4) & 0xf00) | top;
                s.put16(dst_row + x.wrap::<usize>() * 2, out.trunc::<u16>());
                let mut err = ((c1 & 0xf) << 8) | (c0 & 0xf) | ((c2 & 0xf) << 16);
                if alpha {
                    err |= (c3 & 0xf) << 24;
                }
                let i = at(e_base, (x + dir) as isize);
                let cur = get(&v, i);
                set(&mut v, i, cur.wrapping_add(err.wrapping_mul(7)));
                set(&mut v, at(n_base, (x + dir) as isize), err);
                let i = at(n_base, x as isize);
                let cur = get(&v, i);
                set(&mut v, i, cur.wrapping_add(err.wrapping_mul(5)));
                let i = at(n_base, (x - dir) as isize);
                let cur = get(&v, i);
                set(&mut v, i, cur.wrapping_add(err.wrapping_mul(3)));
                x += dir;
            }
            let new_start = end - dir;
            end = start - dir;
            start = new_start;
            dir = -dir;
            dst_row += row_step;
            std::mem::swap(&mut e_base, &mut n_base);
        }
    }

    /// Converts 24-bit BMP rows (read bottom-up, each padded to 4 bytes) as B, G, R through the dither, with alpha 0xf.
    fn translate_24_to_argb4_dither(&self, buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
        let w = info.width;
        let row = ((w * 3 + 3).cast_unsigned() & !3) as usize;
        let h = info.height;
        self.dither(buf, w, h, false, |x, y| {
            let o = (h - 1 - y).wrap::<usize>() * row + x.wrap::<usize>() * 3;
            [u32::from(byte(px, o)), u32::from(byte(px, o + 1)), u32::from(byte(px, o + 2)), 0]
        });
    }

    /// Dithers `width` x `height` pixels of 4 bytes (B, G, R, A) read from `start` with the signed row `stride`, through the shared dither.
    fn translate_argb8_to_argb4_dither(
        &self,
        buf: &dyn BufferInterface,
        w: i32,
        h: i32,
        px: &[u8],
        start: usize,
        stride: isize,
    ) {
        self.dither(buf, w, h, true, |x, y| {
            let o = (start.cast_signed() + y as isize * stride).cast_unsigned() + x.wrap::<usize>() * 4;
            [u32::from(byte(px, o)), u32::from(byte(px, o + 1)), u32::from(byte(px, o + 2)), u32::from(byte(px, o + 3))]
        });
    }
}

/// Converts TGA rows into the surface (rows from `start` at the signed `stride`) using the RGB colour converter, bounds-checked per row.
fn convert_rows(
    conv: &RGBColorConverter,
    buf: &dyn BufferInterface,
    px: &[u8],
    start: usize,
    stride: isize,
    w: u32,
    h: u32,
) {
    let mut s = Surface::of(buf);
    let db = (conv.dst_bytes as usize).max(1);
    let sb = (conv.src_bytes as usize).max(1);
    for y in 0..h as usize {
        let so = start.cast_signed() + y.cast_signed() * stride;
        if so < 0 {
            break;
        }
        let src: Vec<u8> = (0..w as usize * sb).map(|i| byte(px, so.cast_unsigned() + i)).collect();
        let mut out = vec![0u8; w as usize * db];
        conv.convert(&mut out, w as usize * db, &src, w as usize * sb, w, 1);
        s.copy_in(y * s.stride as usize, &out);
    }
}

/// RLE8 decoder for files. Pairs (count, value) repeat `value`. (0, 0) ends a line (advance to the next line, column 0). (0, 1) ends the bitmap. (0, 2, dx, dy) moves by dx columns and dy lines, recomputing the position; the input pointer then advances by 2 only. (0, n) copies n absolute bytes (padded to even).
/// Runs while pos < size.
fn rle8_decode_file(rle: &[u8], out: &mut [u8], row: u32) {
    let size = out.len().trunc::<u32>();
    let (mut i, mut pos, mut line, mut col) = (0usize, 0u32, 0u32, 0u32);
    loop {
        let v = byte(rle, i + 1);
        let c = byte(rle, i);
        if c == 0 {
            match v {
                0 => {
                    line += 1;
                    pos = line * row;
                    col = 0;
                }
                1 => return,
                2 => {
                    line += u32::from(byte(rle, i + 3));
                    col += u32::from(byte(rle, i + 2));
                    pos = line * row + col;
                }
                n => {
                    for k in 0..n as usize {
                        if let Some(o) = out.get_mut(pos as usize + k) {
                            *o = byte(rle, i + 2 + k);
                        }
                    }
                    pos += u32::from(n);
                    i = i + n as usize + (n & 1) as usize;
                }
            }
        } else {
            for k in 0..c as usize {
                if let Some(o) = out.get_mut(pos as usize + k) {
                    *o = v;
                }
            }
            pos += u32::from(c);
            col += u32::from(c);
        }
        i += 2;
        if pos >= size {
            return;
        }
    }
}

/// As [`rle8_decode_file`], but an end of line also stops decoding once the line count passes `height`, and the pos >= size test happens before the input pointer moves on.
fn rle8_decode_record(rle: &[u8], out: &mut [u8], row: u32, height: u32) {
    let size = out.len().trunc::<u32>();
    if size == 0 {
        return;
    }
    let (mut i, mut pos, mut line, mut col, mut stop) = (0usize, 0u32, 0u32, 0u32, false);
    loop {
        let v = byte(rle, i + 1);
        let c = byte(rle, i);
        if c == 0 {
            match v {
                0 => {
                    line += 1;
                    if line > height {
                        stop = true;
                    }
                    pos = line * row;
                    col = 0;
                }
                1 => return,
                2 => {
                    line += u32::from(byte(rle, i + 3));
                    col += u32::from(byte(rle, i + 2));
                    pos = line * row + col;
                }
                n => {
                    for k in 0..n as usize {
                        if let Some(o) = out.get_mut(pos as usize + k) {
                            *o = byte(rle, i + 2 + k);
                        }
                    }
                    pos += u32::from(n);
                    i = i + n as usize + (n & 1) as usize;
                }
            }
        } else {
            for k in 0..c as usize {
                if let Some(o) = out.get_mut(pos as usize + k) {
                    *o = v;
                }
            }
            pos += u32::from(c);
            col += u32::from(c);
        }
        if pos >= size {
            return;
        }
        i += 2;
        if stop {
            return;
        }
    }
}

/// TGA RLE decoder. While input remains, it reads a packet header and one pixel (copied out). For a run (high bit set) the next header follows that pixel; for a raw packet it follows `count` pixels further, where `count` is the header byte as unsigned (below 128).
/// Then (header & 0x7f) * bytes more bytes are copied, from the pixel just written (a run, an overlapping copy) or from after the first pixel (raw).
fn tga_rle_decode(raw: &[u8], out: &mut [u8], bytes: u32, mut left: i64) {
    let bpp = bytes as usize;
    let (mut i, mut o) = (0usize, 0usize);
    let put = |out: &mut [u8], at: usize, v: u8| {
        if let Some(p) = out.get_mut(at) {
            *p = v;
        }
    };
    while left > 0 {
        let hdr = byte(raw, i);
        let first = i + 1;
        for k in 0..bpp {
            put(out, o + k, byte(raw, first + k));
        }
        o += bpp;
        let after = first + bpp;
        i = if hdr & 0x80 != 0 { after } else { after + bpp * hdr as usize };
        let count = (hdr & 0x7f) as usize;
        let more = bpp * count;
        left = left - bpp.wrap::<i64>() - more.wrap::<i64>();
        if more != 0 {
            if hdr & 0x80 != 0 {
                for k in 0..more {
                    let v = out.get(o + k - bpp).copied().unwrap_or(0);
                    put(out, o + k, v);
                }
            } else {
                for k in 0..more {
                    put(out, o + k, byte(raw, after + k));
                }
            }
            o += more;
        }
    }
}

/// Translates 4-bit pixels through the 16 palette entries. Rows are read bottom-up, two pixels per byte (the second one past the row for odd widths), each row (width + (width & 1)) / 2 bytes padded to 4.
fn translate_4_to_16(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let pal: Vec<u16> = (0..16)
        .map(|i| {
            buf.convert_rgb_value_to_native(info.colors[i][2], info.colors[i][1], info.colors[i][0]).trunc::<u16>()
        })
        .collect();
    let (w, h) = (info.width, info.height);
    let mut s = Surface::of(buf);
    let half = i64::from(s.stride >> 1);
    let half_row = ((w & 1) + w) / 2;
    let pad = 1u32.wrapping_sub(half_row.cast_unsigned()).wrapping_add((half_row.cast_unsigned()).wrapping_sub(1) | 3)
        as usize;
    let used = (((w - 1).cast_unsigned()) >> 1) as usize + 1;
    let mut row = (i64::from(h) - 1) * half;
    let mut src = 0usize;
    for _ in 0..h.max(0) {
        if w > 0 {
            let mut x = 0;
            let mut p = src;
            while x < w {
                let b = byte(px, p);
                p += 1;
                if row >= 0 {
                    s.put16((row.wrap::<usize>() + x.wrap::<usize>()) * 2, pal[(b >> 4) as usize]);
                    s.put16((row.wrap::<usize>() + x.wrap::<usize>() + 1) * 2, pal[(b & 0xf) as usize]);
                }
                x += 2;
            }
            src += used;
        }
        src += pad;
        row -= half;
    }
}

/// Translates 8-bit pixels to 32-bit. The palette is converted on first use and cached (256 ints, initialised to -1). An entry whose cached value is negative is converted again each time. Rows are bottom-up, padded to 4.
fn translate_8_to_32(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let mut cache = [-1i32; 256];
    let (w, h) = (info.width, info.height);
    let mut s = Surface::of(buf);
    let quarter = i64::from(s.stride >> 2);
    let pad = (((w - 1).cast_unsigned() | 3).wrapping_add(1u32.wrapping_sub(w.cast_unsigned()))) as usize;
    let mut row = (i64::from(h) - 1) * quarter;
    let mut src = 0usize;
    for _ in 0..h.max(0) {
        if w > 0 {
            for x in 0..w.wrap::<usize>() {
                let idx = byte(px, src + x) as usize;
                let mut v = cache[idx];
                if v < 0 {
                    let c = info.colors[idx];
                    v = buf.convert_rgb_value_to_native(c[2], c[1], c[0]).cast_signed();
                    cache[idx] = v;
                }
                if row >= 0 {
                    s.put32((row.wrap::<usize>() + x) * 4, v.cast_unsigned());
                }
            }
            src += w.wrap::<usize>();
        }
        src += pad;
        row -= quarter;
    }
}

/// As the 8-to-32 translation, but producing 16-bit pixels.
fn translate_8_to_16(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let mut cache = [-1i32; 256];
    let (w, h) = (info.width, info.height);
    let mut s = Surface::of(buf);
    let half = i64::from(s.stride >> 1);
    let pad = (((w - 1).cast_unsigned() | 3).wrapping_add(1u32.wrapping_sub(w.cast_unsigned()))) as usize;
    let mut row = (i64::from(h) - 1) * half;
    let mut src = 0usize;
    for _ in 0..h.max(0) {
        if w > 0 {
            for x in 0..w.wrap::<usize>() {
                let idx = byte(px, src + x) as usize;
                let mut v = cache[idx].trunc::<u16>();
                if cache[idx] < 0 {
                    let c = info.colors[idx];
                    let n = buf.convert_rgb_value_to_native(c[2], c[1], c[0]);
                    v = n.trunc::<u16>();
                    cache[idx] = n.cast_signed();
                }
                if row >= 0 {
                    s.put16((row.wrap::<usize>() + x) * 2, v);
                }
            }
            src += w.wrap::<usize>();
        }
        src += pad;
        row -= half;
    }
}

/// Copies 8-bit palette indices unchanged; rows bottom-up, padded to 4.
fn translate_8_to_8(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let (w, h) = (info.width, info.height);
    let mut s = Surface::of(buf);
    let stride = i64::from(s.stride);
    let pad = (((w - 1).cast_unsigned() | 3).wrapping_add(1u32.wrapping_sub(w.cast_unsigned()))) as usize;
    let mut row = (i64::from(h) - 1) * stride;
    let mut src = 0usize;
    for _ in 0..h.max(0) {
        if w > 0 {
            for x in 0..w.wrap::<usize>() {
                if row >= 0 {
                    s.put8(row.wrap::<usize>() + x, byte(px, src + x));
                }
            }
            src += w.wrap::<usize>();
        }
        src += pad;
        row -= stride;
    }
}

/// Converts each 24-bit pixel to native 16-bit using bytes 2, 1 and 0 of the pixel. Rows are bottom-up, each of 3 * width bytes plus width & 3.
fn translate_24_to_16(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let (w, h) = (info.width, info.height);
    let mut s = Surface::of(buf);
    let half = i64::from(s.stride >> 1);
    let pad = (w & 3).wrap::<usize>();
    let mut row = (i64::from(h) - 1) * half;
    let mut src = 0usize;
    for _ in 0..h.max(0) {
        if w > 0 {
            for x in 0..w.wrap::<usize>() {
                let o = src + 3 * x;
                let v = buf.convert_rgb_value_to_native(byte(px, o + 2), byte(px, o + 1), byte(px, o));
                if row >= 0 {
                    s.put16((row.wrap::<usize>() + x) * 2, v.trunc::<u16>());
                }
            }
            src += 3 * w.wrap::<usize>();
        }
        src += pad;
        row -= half;
    }
}

/// Copies 24-bit pixels with each pixel's bytes reversed (R and B swapped). Rows are bottom-up; source rows are 3 * width bytes plus width % 4.
fn memcpy_24_to_24(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let (w, h) = (info.width, info.height);
    let mut s = Surface::of(buf);
    let stride = i64::from(s.stride);
    let pad = (w % 4).wrap::<usize>();
    let mut row = (i64::from(h) - 1) * stride + 2;
    let mut src = 0usize;
    for _ in 0..h.max(0) {
        if w > 0 {
            let mut d = row;
            for x in 0..w.wrap::<usize>() {
                let o = src + 3 * x;
                if d >= 2 {
                    s.put8(d.wrap::<usize>() - 2, byte(px, o + 2));
                    s.put8(d.wrap::<usize>() - 1, byte(px, o + 1));
                    s.put8(d.wrap::<usize>(), byte(px, o));
                }
                d += 3;
            }
            src += 3 * w.wrap::<usize>();
        }
        src += pad;
        row -= stride;
    }
}

/// Converts 24-bit source rows (bottom-up, each (3 * width + 3) & ~3 bytes) into top-down 32-bit surface rows as B | G << 8 | R << 16 | 0xff000000.
fn translate_24_to_32(buf: &dyn BufferInterface, info: &BitmapInfo, px: &[u8]) {
    let (w, h) = (info.width.cast_unsigned(), info.height.cast_unsigned());
    if h == 0 {
        return;
    }
    let mut s = Surface::of(buf);
    let row = ((w * 3 + 3) & !3) as usize;
    let stride = s.stride as usize;
    for y in 0..h as usize {
        let src = (h as usize - 1 - y) * row;
        for x in 0..w as usize {
            let o = src + 3 * x;
            let v = u32::from(byte(px, o))
                | u32::from(byte(px, o + 1)) << 8
                | u32::from(byte(px, o + 2)) << 16
                | 0xff00_0000;
            s.put32(y * stride + x * 4, v);
        }
    }
}

/// Internal interface id for the concrete resource face; not a published interface id.
pub const IID_PORT_GZ_PERSIST_BUFFER_RESOURCE: u32 = 0xffff_0d16;
impl framework::object::InterfaceId for PersistBufferResource {
    const IID: u32 = IID_PORT_GZ_PERSIST_BUFFER_RESOURCE;
}
framework::role_slot!(PersistBufferResource);

impl Object for PersistBufferResource {
    // Answers 0x06f1568e with the resource's own face (adding a reference), 0x456b8f1d with the base
    // resource face (value 1), and anything else by delegating to the buffer's query.
    // The concrete face is the last own face. Unlike the original game, the factory's `SerialRead`
    // casts the resource, which has no interface id for it.
    framework::interfaces! { PersistBufferResource {
        dyn PersistBufferResourceInterface,
        dyn PersistResourceInterface,
        dyn Object,
        struct PersistBufferResource,
        _ id => |o, iid| o.buf().and_then(|b| buffer_qi(&b, iid)),
    } }
}

persist::persist_resource_base!(PersistBufferResource);

// Dropping releases the buffer. The debug tags (class, instance and type) are not ported, as the base resource interface has no such slots.

impl PersistBufferResourceInterface for PersistBufferResource {
    /// The held buffer viewed through interface `iid`; `None` without a buffer or when the
    /// buffer does not answer `iid`.
    fn buffer_as(&self, iid: u32) -> Option<DynObj> {
        self.buf().and_then(|b| buffer_qi(&b, iid))
    }
    /// Returns the buffer with an added reference (a cloned Rc).
    fn get_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buf()
    }
    fn set_buffer(&self, b: Option<&Rc<dyn BufferInterface>>) {
        *self.buffer.borrow_mut() = b.cloned();
    }
}

// ---------------------------------------------------------------------------------------------
// PersistBufferResourceFactory
// ---------------------------------------------------------------------------------------------

/// `PersistBufferResourceFactoryInterface`: the slots of its embedded subobject.
pub trait PersistBufferResourceFactoryInterface {
    /// Loads the image file at `path` into a new buffer of color type `ct`; `None` when the
    /// file cannot be loaded.
    fn load_from_file(
        &self,
        path: &EngineString,
        use_cache: bool,
        ct: BufferColorType,
        strict: bool,
    ) -> Option<Rc<dyn BufferInterface>>;
    fn save_to_file(&self, path: &EngineString, buf: &mut Option<Rc<dyn BufferInterface>>) -> bool;
    /// Loads a buffer from an executable resource id; `None` when unsupported.
    fn load_from_resource_id(
        &self,
        id: i32,
        use_cache: bool,
        ct: BufferColorType,
        strict: bool,
    ) -> Option<Rc<dyn BufferInterface>>;
    /// Loads a buffer from a serial record. `Err` when the record cannot be decoded; `Ok(None)`
    /// for a record of an unknown version, which is accepted without producing a buffer.
    fn load_from_serial_record(
        &self,
        rec: Option<&dyn PersistDBSerialRecord>,
        strict: bool,
    ) -> Result<Option<Rc<dyn BufferInterface>>, BufferLoadError>;
    fn save_to_serial_record(
        &self,
        buf: Option<&Rc<dyn BufferInterface>>,
        rec: Option<&dyn PersistDBSerialRecord>,
        compress: bool,
    ) -> bool;
    fn set_color_type(&self, ct: u32);
}

/// The factory: the base resource factory and the colour type, which the constructor sets to 1.
pub struct PersistBufferResourceFactory {
    color_type: Cell<u32>,
}

impl PersistBufferResourceFactory {
    /// Constructs the factory, setting the colour type to 1.
    pub fn new() -> Self {
        PersistBufferResourceFactory { color_type: Cell::new(1) }
    }
    pub fn color_type(&self) -> u32 {
        self.color_type.get()
    }

    /// Only handles type 0x856ddbac. Creates a new resource in the colour type taken from the low 16 bits of `a3`, then queries it for `iid`. The resource is not released when that query fails, which leaks it.
    pub fn create_instance5(&self, type_id: u32, iid: u32, color_type_bits: u32) -> Option<DynObj> {
        if type_id != PERSIST_BUFFER_RESOURCE_TYPE {
            return None;
        }
        let r = PersistBufferResource::new(color_type_of16(color_type_bits));
        r.by_id(iid)
    }
}

impl Default for PersistBufferResourceFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl PersistBufferResourceFactoryInterface for PersistBufferResourceFactory {
    /// Loads a buffer from the file at `path` as a type 1 persist buffer resource, using `ct` as the color type. The path is wrapped in an `EngineString`. The resource is never released, so this leaks it.
    /// On success, returns the loaded buffer as an `BufferInterface`.
    fn load_from_file(
        &self,
        path: &EngineString,
        _a2: bool,
        ct: BufferColorType,
        _a4: bool,
    ) -> Option<Rc<dyn BufferInterface>> {
        let r = PersistBufferResource::new(BufferColorType::from_packed(1));
        if !r.load_from_file(path, false, ct, false) {
            return None;
        }
        framework::object::role::<dyn BufferInterface, _>(&r)
    }
    /// Not supported: always returns `false`.
    fn save_to_file(&self, _path: &EngineString, _buf: &mut Option<Rc<dyn BufferInterface>>) -> bool {
        false
    }
    /// Not supported: always returns `None`.
    fn load_from_resource_id(
        &self,
        _id: i32,
        _a2: bool,
        _ct: BufferColorType,
        _a4: bool,
    ) -> Option<Rc<dyn BufferInterface>> {
        None
    }
    /// Loads a buffer from a serial record and returns it, or an error. Takes the output slot and the record. The version is a u32 that is not read here, so it is passed as 0.
    /// Versions 1 and 2 read a u32 size, width, height and a Sint32 color type. Bytes per pixel: 2 for types 3 to 7, 4 for types 8 and 9, 1 for type 2, otherwise 0. A buffer is created from the graphics service, initialised at that size and type, and locked with `0x8040`.
    /// Version 2 reads `size` bytes and decodes them into the surface (rows with stride `width * bytes`), or into a temporary buffer copied row by row. The decoded size `height * width * bytes` must be nonzero.
    /// Version 1 reads `size` bytes straight into the surface, or into a temporary buffer copied row by row. The source advances by the stride and the destination by the packed row. This skew is kept as-is.
    /// Versions 1 and 2 then unlock the buffer and convert it to the requested type. If the conversion fails, the buffer is left locked.
    /// Version `0x856ddbac` reads a u32 width and height, then `width * height` u32 values. It creates a 16-bit (type 3) buffer at that size, locks it with `0x8080`, sets each pixel row by row, and unlocks it.
    /// Any other version returns `Ok(None)`: the record is accepted without producing a buffer.
    /// On success the buffer is returned. On failure it is released and `Err` is returned.
    fn load_from_serial_record(
        &self,
        rec: Option<&dyn PersistDBSerialRecord>,
        _a2: bool,
    ) -> Result<Option<Rc<dyn BufferInterface>>, BufferLoadError> {
        let Some(rec) = rec else { return Err(BufferLoadError) };
        let mut version = 0u32;
        if !rec.get_field_uint32(&mut version) {
            return Err(BufferLoadError);
        }
        let mut buffer: Option<Rc<dyn BufferInterface>> = None;
        let ok = if version.wrapping_sub(1) <= 1 {
            let (mut size, mut w, mut h, mut ct) = (0u32, 0u32, 0u32, 0i32);
            if !rec.get_field_uint32(&mut size) || !rec.get_field_uint32(&mut w) || !rec.get_field_uint32(&mut h) {
                return Err(BufferLoadError);
            }
            let ct_read = rec.get_field_sint32(&mut ct);
            let ct = ct.cast_unsigned();
            let bytes = match ct {
                3..=7 => 2u32,
                8 | 9 => 4,
                2 => 1,
                _ => 0,
            };
            let mut ok = false;
            if ct_read {
                buffer = Some(new_gz_buffer());
                ok = buffer.as_ref().is_some_and(|b| b.init(w, h, BufferColorType::of(ct)));
            }
            let Some(b) = buffer.clone() else { return Err(BufferLoadError) };
            if !b.lock(LOCK_RW) {
                ok = false;
            }
            if !ok {
                return Err(BufferLoadError);
            }
            let ok = {
                let mut s = Surface::of(&*b);
                let row = w.wrapping_mul(bytes);
                if version == 2 {
                    let total = h.wrapping_mul(row);
                    let mut data = vec![0u8; size as usize];
                    if rec.get_field_void(&mut data, size) {
                        let mut tmp = vec![0u8; total as usize];
                        let n = decoderef(data.get(4..).unwrap_or(&[]), &mut tmp);
                        let ok = n == total && n != 0;
                        if s.stride == row {
                            s.copy_in(0, &tmp);
                        } else if ok {
                            for y in 0..h as usize {
                                s.copy_in(y * s.stride as usize, &tmp[y * row as usize..(y + 1) * row as usize]);
                            }
                        }
                        ok
                    } else {
                        false
                    }
                } else {
                    let mut tmp = vec![0u8; size as usize];
                    let read = rec.get_field_void(&mut tmp, size);
                    if s.stride == row {
                        if read {
                            s.copy_in(0, &tmp);
                        }
                    } else if read {
                        for y in 0..h as usize {
                            let at = y * s.stride as usize;
                            let src: Vec<u8> = (0..row as usize).map(|i| byte(&tmp, at + i)).collect();
                            s.copy_in(y * row as usize, &src);
                        }
                    }
                    read
                }
            };
            if ok {
                b.unlock(LOCK_RW);
                graphic::buffer_extra::convert_buffer_from_format_to_format(&*b, ct)
            } else {
                false
            }
        } else if version == PERSIST_BUFFER_RESOURCE_TYPE {
            let (mut w, mut h) = (0u32, 0u32);
            if !rec.get_field_uint32(&mut w) || !rec.get_field_uint32(&mut h) {
                return Err(BufferLoadError);
            }
            buffer = Some(new_gz_buffer());
            let Some(b) = buffer.clone() else { return Err(BufferLoadError) };
            let n = w.wrapping_mul(h);
            let mut v = vec![0u32; n as usize];
            if !rec.get_field_uint32_array(&mut v, n) || !b.init(w, h, BufferColorType::from_packed(0x10_0000_0003)) {
                false
            } else {
                if b.lock(LOCK_READ) {
                    for y in 0..h {
                        for x in 0..w {
                            b.set_pixel(x, y, v[(w * y + x) as usize]);
                        }
                    }
                    b.unlock(LOCK_READ);
                }
                true
            }
        } else {
            true
        };
        if !ok {
            return Err(BufferLoadError);
        }
        Ok(buffer)
    }
    /// Saves a buffer into a serial record. Locks the buffer with `0x8040`, returning 0 if the lock fails.
    /// Packs the pixels, copying row by row when the stride is wider than a row.
    /// With `compress`, the pixels are encoded with the quick encoder, prefixed by a u32 holding the encoded size plus 4. The record is version 2.
    /// Otherwise the raw `width * height * bytes` pixels are written, and the record is version 1.
    /// Writes the version, size, width, height, the color type (Sint32) and the pixel bytes, then unlocks the buffer.
    fn save_to_serial_record(
        &self,
        buf: Option<&Rc<dyn BufferInterface>>,
        rec: Option<&dyn PersistDBSerialRecord>,
        compress: bool,
    ) -> bool {
        let (Some(b), Some(rec)) = (buf, rec) else { return false };
        if !b.lock(LOCK_RW) {
            return false;
        }
        let (w, h, bpp) = (b.width(), b.height(), b.get_bytes_per_pixel());
        let stride = b.get_color_surface_stride().cast_unsigned();
        let total = w.wrapping_mul(h).wrapping_mul(bpp) as usize;
        let ct = b.get_color_type().color_type;
        let row = (w * bpp) as usize;
        let pixels = {
            let s = Surface::of(&**b);
            if stride as usize == row {
                s.slice(0, total).to_vec()
            } else {
                let mut v = vec![0u8; total];
                for y in 0..h as usize {
                    let src = s.slice(y * stride as usize, row);
                    v[y * row..y * row + src.len()].copy_from_slice(src);
                }
                v
            }
        };
        let (version, data) = if compress {
            let packed = encoderef(&pixels, true);
            let n = packed.len().trunc::<u32>() + 4;
            let mut out = Vec::with_capacity(n as usize);
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&packed);
            (2u32, out)
        } else {
            (1u32, pixels)
        };
        let r = rec.set_field_uint32(version)
            && rec.set_field_uint32(data.len().trunc::<u32>())
            && rec.set_field_uint32(w)
            && rec.set_field_uint32(h)
            && rec.set_field_sint32(ct.cast_signed())
            && rec.set_field_void(&data);
        b.unlock(LOCK_RW);
        r
    }
    /// Sets the color type (`ct`) for this factory.
    fn set_color_type(&self, ct: u32) {
        self.color_type.set(ct);
    }
}

impl PersistBufferResourceFactoryInterface for PersistFactory<PersistBufferResourceFactory> {
    framework::delegate! { to self.child;
        fn load_from_file(&self, path: &EngineString, use_cache: bool, ct: BufferColorType, strict: bool) -> Option<Rc<dyn BufferInterface>>;
        fn save_to_file(&self, path: &EngineString, buf: &mut Option<Rc<dyn BufferInterface>>) -> bool;
        fn load_from_resource_id(&self, id: i32, use_cache: bool, ct: BufferColorType, strict: bool) -> Option<Rc<dyn BufferInterface>>;
        fn load_from_serial_record(&self, rec: Option<&dyn PersistDBSerialRecord>, use_cache: bool) -> Result<Option<Rc<dyn BufferInterface>>, BufferLoadError>;
        fn save_to_serial_record(&self, buf: Option<&Rc<dyn BufferInterface>>, rec: Option<&dyn PersistDBSerialRecord>, compress: bool) -> bool;
        fn set_color_type(&self, ct: u32);
    }
}

impl ResourceFactoryChild for PersistBufferResourceFactory {
    /// Creates an instance for `type_id`. Only type `0x856ddbac` is handled. It is created through the five-argument create call, passing the factory's stored color type.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<DynObj> {
        if type_id != PERSIST_BUFFER_RESOURCE_TYPE {
            return None;
        }
        self.create_instance5(type_id, iid, self.color_type.get())
    }
    /// Reads a record into a resource. Only type `0x856ddbac` is handled, and the resource must be a persist buffer resource; any other resource returns `false`.
    /// The resource's buffer is taken; if there is none, returns `false`. A temporary persist buffer resource, using the resource's own type, loads the record. If it loads with a buffer, the resource's buffer is initialised at that buffer's size and type, locked with `0x8010`, and blitted from the loaded buffer.
    /// Returns `true` whether or not the initialisation succeeded.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        if res.get_type() != PERSIST_BUFFER_RESOURCE_TYPE {
            return false;
        }
        let Some(pr) = PersistBufferResource::concrete(res) else { return false };
        let Some(dst) = pr.get_buffer() else { return false };
        let tmp = PersistBufferResource::new(pr.color_type());
        if !tmp.load_from_record(&**rec, false) {
            return false;
        }
        let Some(src) = tmp.buf() else { return false };
        if dst.init(src.width(), src.height(), src.get_color_type()) && dst.lock(LOCK_BLT) {
            dst.blt(&*src, &src.get_buffer_area(), &dst.get_buffer_area(), None);
            dst.unlock(LOCK_BLT);
        }
        true
    }
    /// Not supported: always returns `false`.
    fn serial_write(&self, _res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        false
    }
    const FACE: bool = true;
    const OWN_IID: u32 = IID_IGZ_PERSIST_BUFFER_RESOURCE_FACTORY;
}

/// Allocates a new persist buffer resource factory and returns it as a boxed unknown interface.
pub fn create_gz_persist_buffer_resource_factory() -> Box<dyn Object> {
    Box::new(super::ComRc(PersistFactory::new(PersistBufferResourceFactory::new())))
}

#[cfg(test)]
mod tests;
