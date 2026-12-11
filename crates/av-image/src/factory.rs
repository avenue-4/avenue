//! How a decoded image frame becomes the pixels of a graphics buffer, and how a buffer becomes the frame an image writer receives when saving.
//! Buffer color types: 4 RGB555 (top bit set), 5 RGB565, 6 ARGB1555, 7 ARGB4444, 8 and 9 32-bit. `load` initialises the buffer with 8 bits per pixel for type 2, 16 for 3..7 and 32 for 8..9.
//! Quirks kept for output compatibility:
//! - 32bpp -> RGB565 shifts green by 6 instead of 5 (top green bit always 0).
//! - 32bpp -> ARGB4444 always goes through the error-diffusion dither, which writes the channels reversed (byte 0 to the top nibble, alpha to the low one).
//! - 8bpp -> 32bpp drops the palette alpha: type 9 is 0x00RRGGBB, others 0xRRGGBB00.
//! - 8bpp -> 16bpp never sets the alpha bit for 1555 and forces 0xF for 4444.

use crate::gopenlib::{Reader, find, select_module};
use crate::info::{GINFO_SIZE, GimexImage, GimexInfo};
use crate::stream::StreamKind;
use crate::writer::Writer;
use framework::cast::*;

pub const COLOR_TYPE_RGB555: u32 = 4;
pub const COLOR_TYPE_RGB565: u32 = 5;
pub const COLOR_TYPE_ARGB1555: u32 = 6;
pub const COLOR_TYPE_ARGB4444: u32 = 7;
pub const COLOR_TYPE_ARGB8888: u32 = 8;
pub const COLOR_TYPE_ARGB8888_ALT: u32 = 9;

/// Bits per pixel that `load` passes when initialising the buffer.
pub fn buffer_bpp(color_type: u32) -> u32 {
    match color_type {
        2 => 8,
        3..=7 => 16,
        8 | 9 => 32,
        _ => 0,
    }
}

/// PixelBuffer row pitch: `(bpp / 8 * width + 3) & ~3`.
pub fn buffer_stride(width: u32, bpp: u32) -> usize {
    ((bpp / 8 * width + 3) & !3) as usize
}

fn put16(dst: &mut [u8], at: usize, v: u16) {
    if let Some(d) = dst.get_mut(at..at + 2) {
        d.copy_from_slice(&v.to_le_bytes());
    }
}

fn put32(dst: &mut [u8], at: usize, v: u32) {
    if let Some(d) = dst.get_mut(at..at + 4) {
        d.copy_from_slice(&v.to_le_bytes());
    }
}

/// `TranslateImageToBuffer`: writes `pixels` (described by `info`) into a buffer
/// of `color_type` with `buffer_bpp` bits per pixel and `stride` bytes per row.
/// Returns false for combinations the original rejects.
pub fn translate_to_buffer(
    info: &GimexInfo,
    pixels: &[u8],
    color_type: u32,
    buffer_bpp: u32,
    dst: &mut [u8],
    stride: usize,
) -> bool {
    match info.bpp {
        8 => match buffer_bpp {
            8 => gimex8_to_8(info, pixels, dst, stride),
            16 => gimex8_to_16(info, pixels, color_type, dst, stride),
            32 => gimex8_to_32(info, pixels, color_type, dst, stride),
            _ => return false,
        },
        32 => {
            if color_type == COLOR_TYPE_ARGB4444 {
                dither_argb4444(info, pixels, dst, stride);
                return true;
            }
            if !(4..=9).contains(&color_type) {
                return false;
            }
            let (w, h) = (info.width.max(0).wrap::<usize>(), info.height.max(0).wrap::<usize>());
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 4;
                    let Some(p) = pixels.get(s..s + 4) else { continue };
                    let p = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                    let row = y * stride;
                    match color_type {
                        4 => put16(
                            dst,
                            row + x * 2,
                            ((p >> 9 & 0x7C00 | p >> 6 & 0x3E0) + (p >> 3 & 0x1F) + 0x8000).trunc::<u16>(),
                        ),
                        5 => put16(dst, row + x * 2, (p >> 8 & 0xF800 | p >> 6 & 0x3E0 | p >> 3 & 0x1F).trunc::<u16>()),
                        6 => put16(
                            dst,
                            row + x * 2,
                            (p >> 16 & 0x8000 | p >> 9 & 0x7C00 | p >> 6 & 0x3E0 | p >> 3 & 0x1F).trunc::<u16>(),
                        ),
                        _ => put32(dst, row + x * 4, p),
                    }
                }
            }
        }
        _ => return false,
    }
    true
}

/// `TranslateImage8ToBuffer8`.
fn gimex8_to_8(info: &GimexInfo, pixels: &[u8], dst: &mut [u8], stride: usize) {
    let w = info.width.max(0).wrap::<usize>();
    for y in 0..info.height.max(0).wrap::<usize>() {
        let src = pixels.get(y * w..(y + 1) * w).unwrap_or(&[]);
        if let Some(d) = dst.get_mut(y * stride..y * stride + src.len()) {
            d.copy_from_slice(src);
        }
    }
}

/// `TranslateImage8ToBuffer16`.
fn gimex8_to_16(info: &GimexInfo, pixels: &[u8], color_type: u32, dst: &mut [u8], stride: usize) {
    let w = info.width.max(0).wrap::<usize>();
    let pitch = stride & !1;
    let mut cache = [-1i32; 256];
    for y in 0..info.height.max(0).wrap::<usize>() {
        for x in 0..w {
            let idx = pixels.get(y * w + x).copied().unwrap_or(0) as usize;
            if cache[idx] < 0 {
                let [b, g, r, _] = info.palette[idx].to_le_bytes().map(u32::from);
                let v: u16 = match color_type {
                    4 | 6 => ((((r << 7) & 0x7C00) + (g & 0xF8) * 4) | (b >> 3)).trunc::<u16>(),
                    5 => ((((r & 0xFFFF_FFF8) << 8) + (g & 0xFC) * 8) | (b >> 3)).trunc::<u16>(),
                    7 => ((b >> 4) + ((g & 0xF0) | (r << 4 & 0xF00)) + 0xF000).trunc::<u16>(),
                    _ => 0xFFFF,
                };
                if matches!(color_type, 4..=7) {
                    cache[idx] = i32::from(v);
                }
                put16(dst, y * pitch + x * 2, v);
            } else {
                put16(dst, y * pitch + x * 2, cache[idx].trunc::<u16>());
            }
        }
    }
}

/// `TranslateImage8ToBuffer32`.
fn gimex8_to_32(info: &GimexInfo, pixels: &[u8], color_type: u32, dst: &mut [u8], stride: usize) {
    let w = info.width.max(0).wrap::<usize>();
    let pitch = stride & !3;
    for y in 0..info.height.max(0).wrap::<usize>() {
        for x in 0..w {
            let idx = pixels.get(y * w + x).copied().unwrap_or(0) as usize;
            let [b, g, r, _] = info.palette[idx].to_le_bytes().map(u32::from);
            let v = if color_type == 9 { r << 16 | g << 8 | b } else { r << 24 | g << 16 | b << 8 };
            put32(dst, y * pitch + x * 4, v);
        }
    }
}

/// `TranslateImage24ToBufferARGB4444Dither`:
/// serpentine Floyd–Steinberg with the four channel errors packed in one u32,
/// error rows that are never cleared, a per-row seed from the low nibble of the
/// first pixel's byte 0, and the 0x48484848 start value.
fn dither_argb4444(info: &GimexInfo, pixels: &[u8], dst: &mut [u8], stride: usize) {
    let w = info.width;
    let h = info.height;
    if w < 0 {
        // The original sizes its error rows with the width as unsigned and
        // dies filling them.
        return;
    }
    let row_bytes = (info.bpp / 8).wrapping_mul(w) as isize;
    let n = (2 * w.max(0) + 4).wrap::<usize>();
    let mut err = vec![0u32; n];
    let (mut cur, mut next) = (1isize, w.max(0) as isize + 3);
    for i in 0..w.max(0) as isize {
        err[(cur + i).cast_unsigned()] = 0x4848_4848;
    }
    let at = |base: isize, i: i32| (base + i as isize).cast_unsigned();
    let byte = |i: isize| i32::from(if i >= 0 { pixels.get(i.cast_unsigned()).copied().unwrap_or(0) } else { 0 });
    let pitch = stride & !1;
    let (mut x0, mut end, mut d) = (0i32, w, 1i32);
    let mut carry = err[at(cur, 0)];
    for y in 0..h.max(0) {
        let src = y as isize * row_bytes;
        let seed = (byte(src + x0 as isize * 4) & 0xF).cast_unsigned();
        err[at(cur, x0)] = seed.wrapping_mul(7).wrapping_add(carry);
        err[at(next, x0)] = err[at(next, x0)].wrapping_add(seed);
        let mut q = seed;
        if x0 != end {
            let mut x = x0;
            loop {
                let e = err[at(cur, x)];
                let p = src + x as isize * 4;
                let clamp = |v: i32| {
                    if (v.cast_unsigned()) < 256 {
                        v.cast_unsigned()
                    } else if v < 0 {
                        0
                    } else {
                        255
                    }
                };
                let b = clamp(byte(p) + ((e >> 4) & 0xF).cast_signed() - 8);
                let g = clamp(byte(p + 1) + ((e >> 12) & 0xF).cast_signed() - 8);
                let r = clamp(byte(p + 2) + ((e >> 20) & 0xF).cast_signed() - 8);
                let a = clamp(byte(p + 3) + (e >> 28).cast_signed() - 8);
                let out = (b << 8 & 0xF000) | (g << 4 & 0xF00) | (r & 0xF0) | (a >> 4);
                if x >= 0 {
                    put16(dst, y.wrap::<usize>() * pitch + x.wrap::<usize>() * 2, out.trunc::<u16>());
                }
                q = (g & 0xF) << 8 | (b & 0xF) | (r & 0xF) << 16 | (a & 0xF) << 24;
                err[at(cur, x + d)] = err[at(cur, x + d)].wrapping_add(q.wrapping_mul(7));
                err[at(next, x + d)] = q;
                err[at(next, x)] = err[at(next, x)].wrapping_add(q.wrapping_mul(5));
                err[at(next, x - d)] = err[at(next, x - d)].wrapping_add(q.wrapping_mul(3));
                x += d;
                if x == end {
                    break;
                }
            }
        }
        let v = err[at(next, end - d)].wrapping_add(q.wrapping_mul(3));
        err[at(next, end - d)] = v;
        carry = v;
        let new_x0 = end - d;
        end = x0 - d;
        x0 = new_x0;
        d = -d;
        std::mem::swap(&mut cur, &mut next);
    }
}

/// `SaveWithWriter`'s frame setup plus `TranslateBufferToImage`: the `rect`
/// (left, top, right, bottom) of a buffer of `color_type` (`buffer_bpp` bits per
/// pixel, `stride` bytes per row) becomes the 32bpp image frame the writers get.
///
/// The GINFO is the one `SaveWithWriter` fills: alpha bits 8 for types 6, 7 and 9
/// (not 8), 8 bits per channel, `quality` in f430. Unknown types leave the zeroed
/// pixels (the original ignores the translation's failure). Conversions:
/// 5/6-bit channels scale with `v * 255 / 31` (or 63); 1555 alpha is 0 or 255;
/// 4444 keeps only `(p & 0xF0) | (p >> 4 & 0xF00)` (alpha 0), as the original.
pub fn translate_from_buffer(
    bits: &[u8],
    stride: usize,
    color_type: u32,
    buffer_bpp: u32,
    rect: [i32; 4],
    quality: i32,
) -> GimexImage {
    let (w, h) = (rect[2].wrapping_sub(rect[0]), rect[3].wrapping_sub(rect[1]));
    let mut info = GimexInfo::new(GINFO_SIZE);
    info.width = w;
    info.height = h;
    info.bpp = 32;
    info.source_bpp = 32;
    info.alpha_bits = if matches!(color_type, 6 | 7 | 9) { 8 } else { 0 };
    info.channel_bits = [8, 8, 8];
    info.file_length = w.wrapping_mul(h).wrapping_mul(4);
    info.quality = quality;
    let (wu, hu) = (w.max(0).wrap::<usize>(), h.max(0).wrap::<usize>());
    let mut pixels = vec![0u8; wu * hu * 4];
    if (4..=9).contains(&color_type) {
        let base = rect[0] as isize * (buffer_bpp >> 3).wrap::<isize>() + stride.cast_signed() * rect[1] as isize;
        let px16 = |at: isize| -> u32 {
            usize::try_from(at)
                .ok()
                .and_then(|i| bits.get(i..i + 2))
                .map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])))
        };
        let px32 = |at: isize| -> u32 {
            usize::try_from(at)
                .ok()
                .and_then(|i| bits.get(i..i + 4))
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        for y in 0..hu {
            let row = base + (y * stride).cast_signed();
            for x in 0..wu {
                let v = match color_type {
                    4 => {
                        let p = px16(row + x.cast_signed() * 2);
                        ((p & 0x1F) * 255 / 31)
                            | (((p >> 5) & 0x1F) * 255 / 31) << 8
                            | (((p >> 10) & 0x1F) * 255 / 31) << 16
                            | 0xFF00_0000
                    }
                    5 => {
                        let p = px16(row + x.cast_signed() * 2);
                        ((p & 0x1F) * 255 / 31)
                            | (((p >> 5) & 0x3F) * 255 / 63) << 8
                            | ((p >> 11) * 255 / 31) << 16
                            | 0xFF00_0000
                    }
                    6 => {
                        let p = px16(row + x.cast_signed() * 2);
                        ((p & 0x1F) * 255 / 31)
                            | (((p >> 5) & 0x1F) * 255 / 31) << 8
                            | (((p >> 10) & 0x1F) * 255 / 31) << 16
                            | (p >> 15).wrapping_neg() << 24
                    }
                    7 => {
                        let p = px16(row + x.cast_signed() * 2);
                        (p & 0xF0) | ((p >> 4) & 0xF00)
                    }
                    _ => px32(row + x.cast_signed() * 4),
                };
                pixels[(y * wu + x) * 4..(y * wu + x) * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
    GimexImage { info, pixels }
}

/// A PixelBuffer's pixels as the factory leaves them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferImage {
    pub color_type: u32,
    pub bpp: u32,
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bits: Vec<u8>,
}

/// The state the factory carries from one call to the next: the pixel vector that both `load` and `save` decode into.
/// The vector is only resized between loads, never cleared, so a reader that reports success without writing every pixel (a BMP whose RLE data skips pixels, a truncated TGA) leaves in those bytes whatever the previous load or save put there. The game uses a single factory instance.
#[derive(Clone, Debug, Default)]
pub struct GimexFactory {
    scratch: Vec<u8>,
}

impl GimexFactory {
    pub fn new() -> GimexFactory {
        GimexFactory::default()
    }

    /// `vector::resize` of the pixel vector: what is kept stays, what is added
    /// is zero. Growth goes through a fresh zeroed allocation, so that the
    /// gigabyte a damaged header can ask for is never written to.
    fn resize_scratch(&mut self, size: usize) {
        if size <= self.scratch.len() {
            self.scratch.truncate(size);
        } else {
            let mut grown = vec![0u8; size];
            grown[..self.scratch.len()].copy_from_slice(&self.scratch);
            self.scratch = grown;
        }
    }

    /// Loads from in-memory data. The file, resource and serial-record loads all funnel into this.
    /// Picks the codec from `hint` (48 probe, 49 extension, 50 extension then probe, else a module index), reads frame 0 and translates it into a buffer of `color_type`. `path` is the file's path for file loads (hint 50, a file stream) and None for records.
    /// Return values:
    /// - no module for the hint: failure (None);
    /// - the module opens the input with no frames (the open call returns 0: a PNG that is not one, a GIF without trailer, a NULL module) or gives no frame info: **success** with the buffer untouched, returned here as an empty [`BufferImage`];
    /// - the pixel read fails: failure;
    /// - buffer initialisation fails (zero width or height): failure;
    /// - else whatever the translation returns.
    ///   `color_type` is the buffer's resolved type: the "screen format" types 1 and 3 are replaced by the pixel-format resolution in the graphic crate before anything is translated, which is the buffer's business.
    pub fn load(&mut self, input: &[u8], hint: u32, path: Option<&str>, color_type: u32) -> Option<BufferImage> {
        let module = select_module(hint, path, input)?;
        let kind = if path.is_some() { StreamKind::File } else { StreamKind::Record };
        let mut reader = Reader::open_stream(module, input, kind);
        let bpp = buffer_bpp(color_type);
        let untouched = BufferImage { color_type, bpp, width: 0, height: 0, stride: 0, bits: Vec::new() };
        if reader.frame_count() == 0 {
            return Some(untouched);
        }
        let Some(info) = reader.info(0) else { return Some(untouched) };
        // vector::resize(height * width * (bpp / 8)), 32-bit arithmetic; a
        // negative size ends the original in std::length_error.
        let size = info.height.wrapping_mul(info.width).wrapping_mul(info.bpp / 8);
        if size < 0 {
            return None;
        }
        self.resize_scratch(size.wrap::<usize>());
        let pitch = (info.bpp / 8).wrapping_mul(info.width);
        if !reader.read(&info, &mut self.scratch, pitch) {
            return None;
        }
        // Buffer initialisation refuses empty sizes, and negative sizes too since they cannot be allocated.
        if info.width <= 0 || info.height <= 0 {
            return None;
        }
        let (width, height) = (info.width.cast_unsigned(), info.height.cast_unsigned());
        let stride = buffer_stride(width, bpp);
        let mut bits = vec![0u8; stride.checked_mul(height as usize)?];
        translate_to_buffer(&info, &self.scratch, color_type, bpp, &mut bits, stride).then_some(BufferImage {
            color_type,
            bpp,
            width,
            height,
            stride,
            bits,
        })
    }

    /// Saves a frame: opens a writer for `hint` (see [`select_write_module`]; the path-based save passes 49), builds the frame of `rect` with [`translate_from_buffer`] (`quality` goes to the GINFO, which only the JPEG writer reads, and only when compression is set, so saved JPEGs are quality 100) and writes it with a row pitch of `width * 4`.
    /// Returns the writer's success flag and the bytes written (partial output is also left in place on failure), or None when no writer opens.
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &mut self,
        bits: &[u8],
        stride: usize,
        color_type: u32,
        buffer_bpp: u32,
        rect: [i32; 4],
        hint: u32,
        path: Option<&str>,
        quality: i32,
    ) -> Option<(bool, Vec<u8>)> {
        let module = select_write_module(hint, path)?;
        let mut writer = Writer::open(module)?;
        let frame = translate_from_buffer(bits, stride, color_type, buffer_bpp, rect, quality);
        let pitch = frame.info.width.wrapping_mul(frame.info.bpp) / 8;
        let ok = writer.write(&frame.info, &frame.pixels, pitch);
        // The frame was built in the factory's pixel vector.
        self.scratch = frame.pixels;
        Some((ok, writer.close()))
    }
}

/// [`GimexFactory::load`] on a factory that has not loaded anything yet.
pub fn load(input: &[u8], hint: u32, path: Option<&str>, color_type: u32) -> Option<BufferImage> {
    GimexFactory::new().load(input, hint, path, color_type)
}

/// Writer module selection for `hint`: 48 fails, 49 and 50 take the module from `path`'s extension (failing without a match), anything else is that module index.
pub fn select_write_module(hint: u32, path: Option<&str>) -> Option<u32> {
    match hint {
        48 => None,
        49 | 50 => {
            let p = path.filter(|p| !p.is_empty())?;
            let path = framework::path::Path::from_path(p);
            match find(path.extension()).0 {
                0 => None,
                m => Some(m),
            }
        }
        m => Some(m),
    }
}

/// [`GimexFactory::save`] on a fresh factory.
#[allow(clippy::too_many_arguments)]
pub fn save(
    bits: &[u8],
    stride: usize,
    color_type: u32,
    buffer_bpp: u32,
    rect: [i32; 4],
    hint: u32,
    path: Option<&str>,
    quality: i32,
) -> Option<(bool, Vec<u8>)> {
    GimexFactory::new().save(bits, stride, color_type, buffer_bpp, rect, hint, path, quality)
}

/// The two save-to-file entry points of the trait: one taking a rectangle of the buffer, and one taking the whole buffer.
/// av_image does not know the buffer type (it belongs to the graphic crate), so the buffer type is the implementer's; the factory object handed out to the game implements it with `graphic::buffer::BufferInterface`.
pub trait GimexFactorySaveToFile {
    /// The BufferInterface the factory saves.
    type Buffer: ?Sized;
    /// Returns the area of `buffer`, read-only.
    fn buffer_area(&self, buffer: &Self::Buffer) -> framework::math::Rect;
    /// Saves the rectangle to the file and returns the u32 result unchanged.
    fn save_to_file_rect(
        &self,
        path: &framework::EngineString,
        buffer: &Self::Buffer,
        rect: &framework::math::Rect,
        quality: u32,
    ) -> u32;
    /// Saves the whole buffer: asks it for its area, copies that rectangle, then saves that rectangle with the given quality and returns the result unchanged.
    fn save_to_file(&self, path: &framework::EngineString, buffer: &Self::Buffer, quality: u32) -> u32 {
        let rect = self.buffer_area(buffer);
        self.save_to_file_rect(path, buffer, &rect, quality)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// Asks the buffer for its area (`buffer_area`), then saves that rectangle with the quality as given and returns the result unchanged.
    #[test]
    fn save_to_file_saves_the_whole_buffer_area() {
        use framework::math::Rect;
        use std::cell::{Cell, RefCell};
        struct Buf;
        struct Gf {
            area: Cell<Rect>,
            ret: Cell<u32>,
            log: RefCell<String>,
            path: *const framework::EngineString,
        }
        impl GimexFactorySaveToFile for Gf {
            type Buffer = Buf;
            fn buffer_area(&self, _b: &Buf) -> Rect {
                self.log.borrow_mut().push_str("  buf.GetBufferArea this=buf\n");
                self.area.get()
            }
            fn save_to_file_rect(&self, p: &framework::EngineString, _b: &Buf, r: &Rect, q: u32) -> u32 {
                let path = if std::ptr::eq(p, self.path) { "path" } else { "?" };
                // The rect is a copy: a later change to the area does not reach it.
                let copy = u8::from(!std::ptr::eq(r, self.area.as_ptr()));
                let _ = writeln!(
                    self.log.borrow_mut(),
                    "  gf.SaveToFile this=gf path={path} buf=buf rect={},{},{},{} q={q} copy={copy}",
                    r.left,
                    r.top,
                    r.right,
                    r.bottom
                );
                self.area.set(Rect { left: 12345, ..self.area.get() });
                self.ret.get()
            }
        }
        let cases: [([i32; 4], u32, u32); 4] = [
            ([0, 0, 640, 480], 100, 1),
            ([0, 0, 0, 0], 0, 0),
            ([-5, -7, 3, 2], 75, 0x1234_5601),
            ([0x7fff_ffff, i32::MIN, -1, 1], 0xffff_ffff, 0xffff_ffff),
        ];
        let path = framework::EngineString::from_str("x.png");
        let gf = Gf {
            area: Cell::new(Rect::default()),
            ret: Cell::new(0),
            log: RefCell::new(String::new()),
            path: &raw const path,
        };
        for (c, (r, q, ret)) in cases.iter().enumerate() {
            gf.area.set(Rect { left: r[0], top: r[1], right: r[2], bottom: r[3] });
            gf.ret.set(*ret);
            let _ = writeln!(gf.log.borrow_mut(), "case {c}");
            let v = gf.save_to_file(&path, &Buf, *q);
            let _ = writeln!(gf.log.borrow_mut(), "  ret {v}");
        }
        let mut expected = String::new();
        for (c, (r, q, ret)) in cases.iter().enumerate() {
            let _ = write!(
                expected,
                "case {c}\n  buf.GetBufferArea this=buf\n  gf.SaveToFile this=gf path=path buf=buf \
                 rect={},{},{},{} q={q} copy=1\n  ret {ret}\n",
                r[0], r[1], r[2], r[3]
            );
        }
        assert_eq!(*gf.log.borrow(), expected);
    }

    /// A 4x2 8-bit BMP with a 2-entry palette; `rle` chooses `BI_RLE8` data.
    fn bmp(rle: bool, pixels: &[u8]) -> Vec<u8> {
        let mut f = vec![0u8; 54 + 8];
        f[0] = b'B';
        f[1] = b'M';
        f[10] = 62;
        f[14] = 40;
        f[18] = 4;
        f[22] = 2;
        f[26] = 1;
        f[28] = 8;
        f[30] = u8::from(rle);
        f[46] = 2;
        f[54..62].copy_from_slice(&[10, 20, 30, 0, 200, 210, 220, 0]);
        f.extend_from_slice(pixels);
        f
    }

    #[test]
    fn load_reports_success_for_a_file_that_opens_without_frames() {
        let untouched = |img: Option<BufferImage>| img.is_some_and(|i| i.width == 0 && i.bits.is_empty());
        // the extension picks PNG, which finds no PNG in there
        assert!(untouched(load(b"this is not a png file", 50, Some("shot.png"), 8)));
        // a NULL module opens nothing either
        assert!(untouched(load(b"whatever", 7, None, 8)));
        assert!(untouched(load(b"whatever", 60, None, 8)));
        // nothing recognises the data, or there is no extension to go by
        assert_eq!(load(b"whatever", 48, None, 8), None);
        assert_eq!(load(b"whatever", 49, None, 8), None);
        assert_eq!(load(b"whatever", 49, Some("noext"), 8), None);
    }

    #[test]
    fn the_pixel_vector_survives_from_one_load_to_the_next() {
        let solid = bmp(false, &[1, 1, 1, 1, 1, 1, 1, 1]);
        // RLE data that draws one pixel per row and ends each row there: 6
        // pixels are never written
        let sparse = bmp(true, &[1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0]);
        let mut factory = GimexFactory::new();
        let first = factory.load(&sparse, 48, None, 2).unwrap();
        assert_eq!(first.bits, [0, 0, 0, 0, 0, 0, 0, 0], "a new factory's vector is zeroed");
        factory.load(&solid, 48, None, 2).unwrap();
        let second = factory.load(&sparse, 48, None, 2).unwrap();
        assert_eq!(second.bits, [0, 1, 1, 1, 0, 1, 1, 1], "pixels the reader skipped keep the previous image");
    }
}
