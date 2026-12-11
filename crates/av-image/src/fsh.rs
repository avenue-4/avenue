//! FSH ("SHPI" shape files).
//! - [`ShapeFile`]: the container parser shared by the texture loader and the image tooling.
//! - [`TextureLayout`]: turns an FSH resource into a GPU texture description (format code, clamped size, mip levels, and where each level's raw bytes start).
//! - [`read_info`]/[`read_pixels`]: decode one frame to 8bpp paletted or 32bpp BGRA through the DXT decompressor.
//!   All multi-byte fields are little-endian.

use crate::dxt;
use crate::info::{ABOUT_SIZE_FSH_INFO, GimexInfo};
use framework::cast::*;

/// FSH resource type ID in DBPF files. [`TYPE_FSH_ALT`] is also accepted by [`TextureLayout::read`].
pub const TYPE_FSH: u32 = 0x7AB5_0E44;
pub const TYPE_FSH_ALT: u32 = 0x7AB5_0E45;

pub const CODE_DXT1: u8 = 0x60;
pub const CODE_DXT3: u8 = 0x61;
pub const CODE_DXT5: u8 = 0x62;
pub const CODE_ARGB4444: u8 = 0x6D;
pub const CODE_RGB565: u8 = 0x78;
pub const CODE_PAL4: u8 = 0x7A;
pub const CODE_PAL8: u8 = 0x7B;
pub const CODE_ARGB8888: u8 = 0x7D;
pub const CODE_ARGB1555: u8 = 0x7E;
pub const CODE_RGB888: u8 = 0x7F;

/// Attachment codes `SetCurrentFrameByIndex` accepts as a palette
/// (`0x261000000000 >> code & 1`): 0x24, 0x29, 0x2A, 0x2D.
const PALETTE_CODES: u64 = 0x2610_0000_0000;

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    /// f0: record code (0x60 DXT1, 0x61 DXT3, 0x7B 8-bit paletted, ...).
    pub code: u8,
    /// f4/f8: width and height, read as signed 16-bit.
    pub width: i32,
    pub height: i32,
    /// fc: the 4-byte directory name, as a little-endian u32.
    pub name: u32,
    /// f20: low 12 bits of the dword at +12, sign-extended, stored as a 16-bit word.
    pub x_field: u16,
    /// f24: dword at +12 >> 28 (mip count).
    pub mip_count: u32,
    /// f18: offset of the pixel data (entry + 16) inside the file.
    pub data_offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaletteInfo {
    /// f0: attachment code (byte).
    pub code: u8,
    /// f4: entry count (u16 at +4).
    pub count: u32,
    /// f8: u16 at +6.
    pub height: u32,
    /// fc: u16 at +10, used by the image layer as the first palette index.
    pub start: u32,
    /// f10: offset of the palette bytes (attachment + 16).
    pub data_offset: usize,
}

/// `ShapeFile` (sizeof 0x28). The original's f0/f8/f10 (buffer, header, directory)
/// are all views of `data`; f18 is `current` and f20 is `palette`.
#[derive(Clone, Debug)]
pub struct ShapeFile {
    data: Vec<u8>,
    /// f18, `None` for the constructor's -1.
    current: Option<u32>,
    /// f20, offset of the current frame's palette attachment.
    palette: Option<usize>,
}

impl Default for ShapeFile {
    fn default() -> Self {
        Self::new()
    }
}

impl ShapeFile {
    /// Creates an empty file: the zero fields are cleared and the field at offset 0x18 is set to -1.
    pub fn new() -> ShapeFile {
        ShapeFile { data: Vec::new(), current: None, palette: None }
    }

    /// Frees the buffer if there is one and resets the fields; always returns true.
    pub fn close(&mut self) -> bool {
        if !self.data.is_empty() {
            self.data = Vec::new();
            self.current = None;
            self.palette = None;
        }
        true
    }

    /// Same as `close` without the return value. In Rust the buffer is freed by `Drop` of the `Vec`, so this is only the explicit form.
    pub fn destroy(&mut self) {
        self.close();
    }

    /// Walks each frame's attachment chain but writes nothing, so it has no observable effect.
    pub fn swap_directory_and_frames(&mut self) {
        #[cfg(test)]
        SWAPS.with(|c| c.set(c.get() + 1));
    }

    /// Empty; the name argument is ignored.
    pub fn dump_shape_file(&self, _name: &str) {}

    /// Opens from a byte buffer. The buffer must start with "SHPI" and its size field must equal the buffer length. Frame 0 must exist.
    pub fn open(bytes: &[u8]) -> Option<ShapeFile> {
        if bytes.is_empty() || !bytes.starts_with(b"SHPI") || u32_at(bytes, 4)? as usize != bytes.len() {
            return None;
        }
        Self::finish_open(bytes.to_vec())
    }

    /// Opens from a record: reads the 16-byte header, checks "SHPI", then reads `size - 16` more bytes. Trailing record bytes are ignored; a record shorter than the declared size fails.
    pub fn open_record(bytes: &[u8]) -> Option<ShapeFile> {
        if bytes.len() < 16 || !bytes.starts_with(b"SHPI") {
            return None;
        }
        let size = u32_at(bytes, 4)? as usize;
        if size < 16 || bytes.len() < size {
            return None;
        }
        Self::finish_open(bytes[..size].to_vec())
    }

    fn finish_open(file_bytes: Vec<u8>) -> Option<ShapeFile> {
        let mut file = ShapeFile { data: file_bytes, current: None, palette: None };
        // SwapDirectoryAndFrames() before SetCurrentFrameByIndex(0) in both Open overloads.
        file.swap_directory_and_frames();
        file.set_current_frame(0).then_some(file)
    }

    /// The whole file as opened.
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// Returns the frame count, read from the directory entry count at offset 8.
    pub fn num_frames(&self) -> u32 {
        u32_at(&self.data, 8).unwrap_or(0)
    }

    /// Offset of directory entry `index`'s frame. Reads past the end of the
    /// file give 0 here and in the accessors below (the original reads
    /// whatever follows its copy of the file).
    fn entry_offset(&self, index: u32) -> usize {
        self.dword(16 + index as usize * 8 + 4) as usize
    }

    fn dword(&self, at: usize) -> u32 {
        u32_at(&self.data, at).unwrap_or(0)
    }

    fn word(&self, at: usize) -> u16 {
        u16_at(&self.data, at).unwrap_or(0)
    }

    /// Sets the current frame by index. For 4/8-bit paletted frames (code & 0xFE == 0x7A) it walks the attachment chain and remembers the first palette attachment.
    pub fn set_current_frame(&mut self, index: u32) -> bool {
        if self.current == Some(index) {
            return true;
        }
        if self.num_frames() <= index {
            return false;
        }
        self.current = Some(index);
        self.palette = None;
        let entry = self.entry_offset(index);
        let header = self.dword(entry);
        if header & 0xFE != 0x7A {
            return true;
        }
        let mut pos = entry;
        let mut next = header >> 8;
        while next != 0 {
            pos += next as usize;
            if pos >= self.data.len() {
                // past the file every header reads as 0: no palette
                return true;
            }
            let h = self.dword(pos);
            let code = h.trunc::<u8>();
            if code <= 45 && (PALETTE_CODES >> code) & 1 != 0 {
                self.palette = Some(pos);
                return true;
            }
            next = h >> 8;
        }
        true
    }

    /// Returns the info for the current frame.
    pub fn frame_info(&self) -> Option<FrameInfo> {
        let index = self.current?;
        if self.num_frames() <= index {
            return None;
        }
        let entry = self.entry_offset(index);
        let dword12 = self.dword(entry + 12);
        Some(FrameInfo {
            code: self.data.get(entry).copied().unwrap_or(0),
            width: i32::from(self.word(entry + 4).cast_signed()),
            height: i32::from(self.word(entry + 6).cast_signed()),
            name: self.dword(16 + index as usize * 8),
            x_field: (((dword12 << 20).cast_signed()) >> 20).trunc::<u16>(),
            mip_count: dword12 >> 28,
            data_offset: entry + 16,
        })
    }

    /// Returns the palette info for the current frame.
    pub fn palette_info(&self) -> Option<PaletteInfo> {
        let index = self.current?;
        if self.num_frames() <= index {
            return None;
        }
        let pos = self.palette?;
        Some(PaletteInfo {
            code: self.data.get(pos).copied().unwrap_or(0),
            count: u32::from(self.word(pos + 4)),
            height: u32::from(self.word(pos + 6)),
            start: u32::from(self.word(pos + 10)),
            data_offset: pos + 16,
        })
    }

    /// Bytes from `offset` to the end of the file (frame data has no stored length).
    pub fn data_from(&self, offset: usize) -> &[u8] {
        self.data.get(offset..).unwrap_or(&[])
    }
}

/// Largest frame accepted, in pixels (4096 x 4096); game and mod textures are far smaller.
const MAX_FRAME_PIXELS: u64 = 4096 * 4096;
/// Largest side of a frame.
const MAX_FRAME_SIDE: i32 = 8192;
/// A frame needing less pixel data than this is accepted however short the file is.
const SHORT_PAYLOAD_SLACK: u64 = 64 * 1024;
/// How many times larger than the bytes left in the file a bigger frame's pixel data may be.
const SHORT_PAYLOAD_RATIO: u64 = 16;

/// Whether a declared frame size is believable for a record of `code` with `available` bytes after its header. Frames that are merely truncated pass; a tiny file declaring a huge image does not.
fn plausible_frame(code: u8, width: i32, height: i32, available: usize) -> bool {
    if width > MAX_FRAME_SIDE || height > MAX_FRAME_SIDE {
        return false;
    }
    let pixels = u64::from(width.max(0).cast_unsigned()) * u64::from(height.max(0).cast_unsigned());
    let need = pixels * u64::from(pixel_width_mul2(u32::from(code))) / 2;
    pixels <= MAX_FRAME_PIXELS && (need <= SHORT_PAYLOAD_SLACK || need / SHORT_PAYLOAD_RATIO <= available as u64)
}

/// Returns twice the bytes per pixel for a record code.
pub fn pixel_width_mul2(code: u32) -> u32 {
    match code {
        101 | 109 | 120 | 126 => 4,
        97 | 98 | 100 | 123 => 2,
        96 | 122 => 1,
        125 => 8,
        127 => 6,
        _ => 0,
    }
}

/// What the FSH texture reader stores for a texture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureLayout {
    /// f5c: 7 DXT1 (x field 0), 8 DXT1 (x field != 0), 9 DXT3, 10 DXT5, 2 RGB565/RGB888,
    /// 3 ARGB4444/ARGB8888/ARGB1555, 4 code 0x64, 5 8-bit paletted, 6 code 0x65.
    pub format: u32,
    /// f60: 0 (compressed/paletted), 1 (8-bit channels), 8 (4444), 9 (1555), 11 (565).
    pub data_type: u32,
    /// f50/f54: frame-0 size, clamped to at least 4 for DXT and 1 otherwise.
    pub width: i32,
    pub height: i32,
    /// f4c: mip count + 1.
    pub levels: u32,
    /// f48: frame count.
    pub frames: u32,
    /// f68: offset into the FSH bytes of level `l` of frame `f` at `[f * levels + l]`.
    pub level_offsets: Vec<usize>,
    /// Record code shared by all frames.
    pub code: u8,
}

impl TextureLayout {
    /// Full read of the texture layout, not the info-only path. `resource_type` must be [`TYPE_FSH`] or [`TYPE_FSH_ALT`].
    pub fn read(resource_type: u32, file: &mut ShapeFile) -> Option<TextureLayout> {
        if resource_type != TYPE_FSH && resource_type != TYPE_FSH_ALT {
            return None;
        }
        let frames = file.num_frames();
        if frames == 0 {
            return None;
        }
        file.set_current_frame(0);
        let first = file.frame_info()?;
        let palette = file.palette_info();
        let (format, data_type) = match first.code {
            96 => (if first.x_field < 1 { 7 } else { 8 }, 0),
            120 => (2, 11),
            97 => (9, 0),
            98 => (10, 0),
            100 => (4, 0),
            101 => (6, 0),
            109 => (3, 8),
            123 => {
                let p = palette?;
                if p.count != 256 || p.height != 1 {
                    return None;
                }
                (5, 0)
            }
            125 => (3, 1),
            126 => (3, 9),
            127 => (2, 1),
            _ => return None,
        };
        let is_dxt = u32::from(first.code).wrapping_sub(96) < 3;
        if first.height.wrapping_neg() & first.height != first.height {
            return None;
        }
        let min = if is_dxt { 4 } else { 1 };
        let width = first.width.max(min);
        let height = first.height.max(min);
        if !plausible_frame(first.code, width, height, file.data_from(first.data_offset).len()) {
            return None;
        }
        let levels = first.mip_count + 1;
        for k in 1..frames {
            file.set_current_frame(k);
            let f = file.frame_info()?;
            if f.height != first.height || f.code != first.code || f.mip_count != first.mip_count {
                return None;
            }
        }
        let size0 = pixel_width_mul2(u32::from(first.code))
            .wrapping_mul((width.cast_unsigned()).wrapping_mul(height.cast_unsigned()))
            >> 1;
        let mut level_offsets = Vec::with_capacity((levels * frames) as usize);
        for k in 0..frames {
            file.set_current_frame(k);
            let base = file.frame_info()?.data_offset;
            let (mut w, mut h, mut size, mut off) = (width, height, size0.cast_signed(), 0u32);
            for _ in 0..levels {
                level_offsets.push(base + off as usize);
                off = ((off | 0xF).wrapping_add(size.cast_unsigned())) & !0xF;
                let sw = u32::from(w > min);
                w >>= sw;
                size >>= sw;
                let sh = u32::from(h > min);
                h >>= sh;
                size >>= sh;
            }
        }
        Some(TextureLayout { format, data_type, width, height, levels, frames, level_offsets, code: first.code })
    }

    /// Bytes of mip level `level` (same sizes `SerialRead` steps through).
    pub fn level_size(&self, level: u32) -> usize {
        let min = if u32::from(self.code).wrapping_sub(96) < 3 { 4 } else { 1 };
        let (mut w, mut h) = (self.width, self.height);
        let mut size = (pixel_width_mul2(u32::from(self.code))
            .wrapping_mul((w.cast_unsigned()).wrapping_mul(h.cast_unsigned()))
            >> 1)
            .cast_signed();
        for _ in 0..level {
            let sw = u32::from(w > min);
            w >>= sw;
            size >>= sw;
            let sh = u32::from(h > min);
            h >>= sh;
            size >>= sh;
        }
        size.max(0).wrap::<usize>()
    }
}

/// Image codec `FSH_is`: needs 32 readable bytes; magic "`ShpF`" scores 100 and "`FntF`" 98.
/// Real the game files start with "SHPI" and score 0, so probing never picks FSH; the
/// reader is only reached through the ".fsh"/".newfsh" extension or an explicit
/// module index.
pub fn is(header_bytes: &[u8]) -> i32 {
    if header_bytes.len() < 32 {
        return 0;
    }
    match u32::from_be_bytes([header_bytes[0], header_bytes[1], header_bytes[2], header_bytes[3]]) {
        0x5368_7046 => 100,
        0x466E_7446 => 98,
        _ => 0,
    }
}

/// Opens FSH data. Returns the frame count, or 0 when [`ShapeFile::open`] rejects the data.
pub fn open(fsh_bytes: &[u8]) -> Option<ShapeFile> {
    ShapeFile::open(fsh_bytes)
}

/// Image codec `FSH_info`.
///
/// The palette of an 8-bit frame is copied to `first index + i` for every entry
/// the attachment declares; entries that fall past the 256th overwrite the
/// GINFO fields behind the palette, as in the original (the raw GINFO layout is
/// used for that).
pub fn read_info(file: &mut ShapeFile, frame: i32) -> Option<GimexInfo> {
    if frame < 0 || file.num_frames() <= frame.cast_unsigned() {
        return None;
    }
    file.set_current_frame(frame.cast_unsigned());
    let fi = file.frame_info()?;
    // Callers size their pixel buffer from this info.
    if !plausible_frame(fi.code, fi.width, fi.height, file.data_from(fi.data_offset).len()) {
        return None;
    }
    let pal = file.palette_info();
    // FSH_info's GINFO is 12 bytes longer than the other readers'.
    let mut g = vec![0u8; ABOUT_SIZE_FSH_INFO as usize];
    let put = |g: &mut [u8], at: usize, v: i32| g[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut g, 0x4, ABOUT_SIZE_FSH_INFO.cast_signed());
    put(&mut g, 0xc, frame);
    put(&mut g, 0x10, fi.width);
    put(&mut g, 0x14, fi.height);
    put(&mut g, 0x430, 100);
    put(&mut g, 0x438, i32::from(fi.x_field));
    put(&mut g, 0x18, 32);
    // strncpy of the directory name
    let name = file.data.get(16 + frame.wrap::<usize>() * 8..16 + frame.wrap::<usize>() * 8 + 4).unwrap_or(&[]);
    for (i, &b) in name.iter().enumerate() {
        if b == 0 {
            break;
        }
        g[0x45c + i] = b;
    }
    match fi.code {
        CODE_PAL8 => {
            let Some(p) = pal.filter(|p| p.code == 0x24) else { return Some(GimexInfo::from_raw(&g)) };
            put(&mut g, 0x450, 8);
            put(&mut g, 0x18, 8);
            put(&mut g, 0x1c, 8);
            put(&mut g, 0x438, 0);
            put(&mut g, 0x43c, 8);
            put(&mut g, 0x440, 8);
            put(&mut g, 0x444, 8);
            put(&mut g, 0x20, p.start.cast_signed());
            for i in 0..p.count as usize {
                let at = p.data_offset + i * 3;
                let rgb = |c: usize| file.data.get(at + c).copied().unwrap_or(0);
                // the 256th entry is transparent when the frame has alpha
                // bits by then (the count was just set to 0, but an entry
                // written past the palette may have landed on it)
                let alpha_bits = i32::from_le_bytes([g[0x438], g[0x439], g[0x43a], g[0x43b]]);
                let alpha = u8::from(i == 255 && alpha_bits != 0).wrapping_sub(1);
                let entry = 0x28 + (p.start as usize + i) * 4;
                for (k, v) in [rgb(2), rgb(1), rgb(0), alpha].into_iter().enumerate() {
                    // the alpha byte is written first in the original; the
                    // order does not matter, the four never overlap
                    if let Some(slot) = g.get_mut(entry + k) {
                        *slot = v;
                    }
                }
            }
        }
        CODE_RGB888 => {
            put(&mut g, 0x1c, 24);
            put(&mut g, 0x438, 0);
            put(&mut g, 0x43c, 8);
            put(&mut g, 0x440, 8);
            put(&mut g, 0x444, 8);
        }
        CODE_DXT1 => {
            put(&mut g, 0x1c, 16);
            put(&mut g, 0x438, 1);
            put(&mut g, 0x43c, 5);
            put(&mut g, 0x440, 6);
            put(&mut g, 0x444, 5);
            put(&mut g, 0x42c, 3);
        }
        _ => {}
    }
    Some(GimexInfo::from_raw(&g))
}

/// Decodes the current frame into `dst` with a row pitch of `stride` bytes, as called from the frame pixel reader (stride = width * bpp / 8).
///
/// Quirks:
/// - 8-bit frames advance the destination by `width + stride` per row, so with the factory's stride the rows land at `2 * width` spacing. Rows past the end of `dst` are dropped rather than written out of bounds.
/// - DXT frames are copied whole (`width * height * 4` from the frame header), ignoring `stride`.
/// - Codes other than 0x60/0x61/0x62/0x7B/0x7F fail.
pub fn read_pixels(file: &mut ShapeFile, info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    if info.frame < 0 || file.num_frames() <= info.frame.cast_unsigned() {
        return false;
    }
    file.set_current_frame(info.frame.cast_unsigned());
    let Some(fi) = file.frame_info() else { return false };
    let src = file.data_from(fi.data_offset);
    match fi.code {
        CODE_PAL8 => {
            if file.palette_info().map(|p| p.code) != Some(0x24) {
                return false;
            }
            let width = info.width.max(0).wrap::<usize>();
            let mut s = 0usize;
            let mut d: isize = 0;
            for _ in 0..info.height.max(0) {
                for x in 0..width {
                    let v = src.get(s + x).copied().unwrap_or(0);
                    if let Some(slot) = usize::try_from(d + x.cast_signed()).ok().and_then(|i| dst.get_mut(i)) {
                        *slot = v;
                    }
                }
                s += width;
                d += width.cast_signed() + stride as isize;
            }
            true
        }
        CODE_DXT1 | CODE_DXT3 | CODE_DXT5 => {
            // A negative or implausibly large size makes the original run off
            // its buffer; the read fails here.
            if fi.width < 0 || fi.height < 0 || !plausible_frame(fi.code, fi.width, fi.height, src.len()) {
                return false;
            }
            let (w, h) = (fi.width.cast_unsigned(), fi.height.cast_unsigned());
            let out = match fi.code {
                CODE_DXT1 => dxt::decompress_dxt1(src, w, h, 0),
                CODE_DXT3 => dxt::decompress_dxt3(src, w, h, 0),
                _ => dxt::decompress_dxt5(src, w, h, 0),
            };
            let n = out.len().min(dst.len());
            dst[..n].copy_from_slice(&out[..n]);
            true
        }
        CODE_RGB888 => {
            let width = info.width.max(0).wrap::<usize>();
            let mut s = 0usize;
            let mut d = 0i64;
            for _ in 0..info.height.max(0) {
                for x in 0..width {
                    let b = |i: usize| src.get(s + x * 3 + i).copied().unwrap_or(0);
                    let at = d + x.wrap::<i64>() * 4;
                    if let Some(px) = usize::try_from(at).ok().and_then(|at| dst.get_mut(at..at + 4)) {
                        px.copy_from_slice(&[b(0), b(1), b(2), 0xFF]);
                    }
                }
                s += width * 3;
                d += i64::from(stride) & !3;
            }
            true
        }
        _ => false,
    }
}

/// FSH writer for the frames the game can produce.
///
/// The only way in is saving to a path ending in `.fsh` or `.newfsh` (the snapshot console command takes the file name from the player). Saving always builds the same kind of frame: one 32bpp frame, 8 bits per channel, no palette. For that frame the writer stores the pixels unchanged (shape code 0x7D) in a "`ShpF`" layout that the game's own FSH reader does not accept (it wants "SHPI"):
///
/// ```text
/// "ShpF", file size (LE), shape count (BE), end of the directory (BE)
/// per shape: offset (BE), size (BE), name (empty) + NUL
/// "Buy ERTS", then zeros up to the next multiple of 16
/// per shape: 7D 01 00 00, 0, 32, data size, 0, 0, width, height (all LE),
///            the rows, zeros up to a multiple of 16
/// ```
///
/// The first shape starts at the directory's end rounded up to 16, before the tag is taken into account, so a shape can overwrite the tag's tail (with one shape it covers the final "S").
///
/// Other paths (palettes, 16-bit and DXT targets, attachments, other platforms) are never reached by saving in the game; frames that would need them are refused here.
pub struct FshWriter {
    capacity: i32,
    count: i32,
    shapes: Vec<Vec<u8>>,
}

impl FshWriter {
    /// `FSH_wopen` for `frames` shapes (the factory asks for 1).
    pub fn open(frames: i32) -> FshWriter {
        FshWriter { capacity: frames, count: 0, shapes: Vec::new() }
    }

    /// `FSH_write`: one more shape; false once `frames` were written.
    pub fn write(&mut self, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
        if self.count >= self.capacity {
            return false;
        }
        self.count += 1;
        let as_saved = info.bpp == 32
            && info.source_bpp == 32
            && info.palette_count == 0
            && info.variant == 0
            && info.compression == 0
            && info.channel_bits == [8, 8, 8]
            && info.origin == [0, 0]
            && info.struct_size < ABOUT_SIZE_FSH_INFO;
        // Negative sizes abort the original.
        if !as_saved || info.width < 0 || info.height < 0 {
            return false;
        }
        let (w, h) = (info.width.wrap::<usize>(), info.height.wrap::<usize>());
        let Some(size) = w.checked_mul(h).and_then(|n| n.checked_mul(4)).filter(|&n| i32::try_from(n).is_ok()) else {
            return false;
        };
        let mut shape = Vec::with_capacity(32 + size + 15);
        shape.extend_from_slice(&[CODE_ARGB8888, 1, 0, 0]);
        for v in [0, 32, size.trunc::<u32>(), 0, 0, w.trunc::<u32>(), h.trunc::<u32>()] {
            shape.extend_from_slice(&v.to_le_bytes());
        }
        for y in 0..h.wrap::<i64>() {
            let row = y * i64::from(stride);
            for x in 0..w.wrap::<i64>() * 4 {
                shape.push(usize::try_from(row + x).ok().and_then(|i| pixels.get(i)).copied().unwrap_or(0));
            }
        }
        shape.resize(32 + ((size + 15) & !15), 0);
        self.shapes.push(shape);
        true
    }

    /// `FSH_wclose`: writes the file.
    pub fn close(self, out: &mut Vec<u8>) -> bool {
        let n = self.shapes.len();
        if n == 0 {
            return false;
        }
        let directory_end = 16 + 9 * n;
        let first = (directory_end + 15) & !15;
        let total = first + self.shapes.iter().map(Vec::len).sum::<usize>();
        let base = out.len();
        out.resize(base + total, 0);
        let file = &mut out[base..];
        file[0..4].copy_from_slice(b"ShpF");
        file[4..8].copy_from_slice(&(total.trunc::<u32>()).to_le_bytes());
        file[8..12].copy_from_slice(&(n.trunc::<u32>()).to_be_bytes());
        file[12..16].copy_from_slice(&((directory_end + 8).trunc::<u32>()).to_be_bytes());
        let mut offset = first;
        for (k, shape) in self.shapes.iter().enumerate() {
            let entry = 16 + 9 * k;
            file[entry..entry + 4].copy_from_slice(&(offset.trunc::<u32>()).to_be_bytes());
            file[entry + 4..entry + 8].copy_from_slice(&(shape.len().trunc::<u32>()).to_be_bytes());
            offset += shape.len();
        }
        for (i, &b) in b"Buy ERTS".iter().enumerate() {
            if let Some(slot) = file.get_mut(directory_end + i) {
                *slot = b;
            }
        }
        let mut offset = first;
        for shape in &self.shapes {
            file[offset..offset + shape.len()].copy_from_slice(shape);
            offset += shape.len();
        }
        true
    }
}

#[cfg(test)]
thread_local! {
    /// Test-only count of SwapDirectoryAndFrames calls.
    static SWAPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod swap_tests {
    use super::*;

    /// "SHPI", size, 1 entry, code, one directory entry -> a frame at 24 with a plain header.
    fn minimal() -> Vec<u8> {
        let mut d = b"SHPI".to_vec();
        d.extend_from_slice(&32u32.to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        d.extend_from_slice(b"GIMX");
        d.extend_from_slice(b"0000");
        d.extend_from_slice(&24u32.to_le_bytes());
        d.resize(32, 0);
        d
    }

    /// Both `open` variants call [`ShapeFile::swap_directory_and_frames`] once, on success.
    #[test]
    fn both_opens_call_swap_directory_and_frames() {
        SWAPS.with(|c| c.set(0));
        assert!(ShapeFile::open(&minimal()).is_some());
        assert_eq!(SWAPS.with(std::cell::Cell::get), 1);
        assert!(ShapeFile::open_record(&minimal()).is_some());
        assert_eq!(SWAPS.with(std::cell::Cell::get), 2);
        // Header rejections return before the call.
        assert!(ShapeFile::open(b"XXXX").is_none());
        assert_eq!(SWAPS.with(std::cell::Cell::get), 2);
    }
}

#[cfg(test)]
mod bomb_tests {
    use super::*;

    /// A one-frame file with `payload` bytes after the frame header.
    fn shape(code: u8, width: u16, height: u16, payload: usize) -> ShapeFile {
        let mut d = b"SHPI".to_vec();
        d.extend_from_slice(&u32::try_from(40 + payload).unwrap().to_le_bytes());
        d.extend_from_slice(&1u32.to_le_bytes());
        d.extend_from_slice(b"G264");
        d.extend_from_slice(b"0000");
        d.extend_from_slice(&24u32.to_le_bytes());
        d.extend_from_slice(&[code, 0, 0, 0]);
        d.extend_from_slice(&width.to_le_bytes());
        d.extend_from_slice(&height.to_le_bytes());
        d.resize(40 + payload, 0);
        ShapeFile::open(&d).expect("a shape file")
    }

    #[test]
    fn huge_frame_in_a_tiny_file_is_rejected() {
        for (code, w, h) in [(CODE_DXT1, 32767, 16384), (125, 4096, 4096), (CODE_DXT5, 8192, 8192)] {
            let mut file = shape(code, w, h, 20);
            assert_eq!(TextureLayout::read(TYPE_FSH, &mut file), None, "{code:#x} {w}x{h}");
            assert!(read_info(&mut file, 0).is_none(), "{code:#x} {w}x{h}");
        }
    }

    #[test]
    fn small_and_truncated_frames_are_still_read() {
        let mut empty = shape(CODE_DXT1, 128, 128, 0);
        assert!(TextureLayout::read(TYPE_FSH, &mut empty).is_some());
        let mut truncated = shape(125, 512, 512, 512 * 512);
        assert!(TextureLayout::read(TYPE_FSH, &mut truncated).is_some());
        assert!(read_info(&mut truncated, 0).is_some());
    }
}
