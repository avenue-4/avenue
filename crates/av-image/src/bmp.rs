//! The reader keeps the quirks of this decoder, because its results on anything but the plainest file are relied on.
//! <= 8bpp stays indexed with a palette-alpha rule.
//! 15/16/32bpp go through masks with rounded `(v * 255 + n / 2) / (n - 1)` scaling.
//! 32bpp alpha is forced to 255 except for V4 headers with an alpha mask.
//! RLE rows are padded to 4 bytes, a convention of this reader, so standard RLE files decode wrong.
//! A run may spill over the end of its row.
//! Memory that is read but never written (a header or palette cut short, the row buffer before the first row) reads as zero.
//! Writes outside the pixel buffer are dropped.
//! A `BI_BITFIELDS` mask of no bits would divide by zero, so the read fails.

use crate::info::{GINFO_BYTES, GINFO_SIZE, GimexImage, GimexInfo};
use crate::stream::{GStream, StreamKind};
use framework::cast::*;

fn le16(d: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([d[at], d[at + 1]]))
}

fn le32(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

/// `BMP_is`: "BM" scores 100.
pub fn is(bytes: &[u8]) -> i32 {
    let mut s = GStream::new(bytes, StreamKind::File);
    let mut head = [0u8; 2];
    if s.read(&mut head, 2) == 0 || head[0] != b'B' {
        return 0;
    }
    if head[1] == b'M' { 100 } else { 0 }
}

/// Length of the run of set bits that starts at the lowest set bit of `mask`.
fn run_bits(mask: u32) -> i32 {
    if mask == 0 { 0 } else { (mask >> mask.trailing_zeros()).trailing_ones().cast_signed() }
}

/// `BMP_info`.
pub fn read_info(s: &mut GStream) -> Option<GimexInfo> {
    s.seek(0);
    // The 122-byte header block on the original's stack, zeroed.
    let mut hdr = [0u8; 122 + 12];
    if s.read(&mut hdr[..122], 18) == 0 {
        return None;
    }
    let dib = le32(&hdr, 14).cast_signed();
    // Headers longer than 108 bytes run past the block in the original; the
    // extra bytes are consumed and dropped here.
    let mut last = s.read(&mut hdr[18..122], dib.wrapping_sub(4));
    let (width, height, bpp, colors, kind, compression, xppm, masks);
    if dib == 12 {
        width = le16(&hdr, 18).cast_signed();
        height = le16(&hdr, 20).cast_signed();
        bpp = le16(&hdr, 24);
        colors = 1i32.wrapping_shl(bpp);
        kind = 1;
        compression = 0u32;
        xppm = 0i32;
        masks = [0u32; 4];
    } else {
        width = le32(&hdr, 18).cast_signed();
        let h = le32(&hdr, 22).cast_signed();
        bpp = le16(&hdr, 28);
        colors = le32(&hdr, 46).cast_signed();
        compression = le32(&hdr, 30);
        xppm = le32(&hdr, 38).cast_signed();
        let bitfields = if dib == 40 && compression == 3 {
            last = s.read(&mut hdr[54..66], 12);
            3
        } else {
            0
        };
        kind = if dib == 108 { 2 } else { bitfields };
        masks = [le32(&hdr, 54), le32(&hdr, 58), le32(&hdr, 62), le32(&hdr, 66)];
        height = if h > 0 { h } else { h.wrapping_neg() };
    }
    if last == 0 {
        return None;
    }
    let mut g = vec![0u8; GINFO_BYTES];
    let put = |g: &mut [u8], at: usize, v: i32| g[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut g, 0x4, GINFO_SIZE.cast_signed());
    put(&mut g, 0x10, width);
    put(&mut g, 0x14, height);
    put(&mut g, 0x428, kind);
    put(&mut g, 0x42c, i32::from(compression.wrapping_sub(1) < 2));
    put(&mut g, 0x430, 100);
    put(&mut g, 0x438, 0);
    put(&mut g, 0x43c, 8);
    put(&mut g, 0x440, 8);
    put(&mut g, 0x444, 8);
    put(&mut g, 0x2a5c, (xppm.to_f32_lossy() / 39.370_08_f32).to_bits().cast_signed());
    if bpp >= 9 {
        put(&mut g, 0x18, 32);
        put(&mut g, 0x1c, bpp.cast_signed());
        put(&mut g, 0x24, 0);
        if kind <= 1 {
            if bpp == 16 {
                put(&mut g, 0x1c, 15);
                put(&mut g, 0x444, 5);
                put(&mut g, 0x43c, 5);
                put(&mut g, 0x440, 5);
            }
            return Some(GimexInfo::from_raw(&g));
        }
        let alpha = if masks[3] != 0 && kind == 2 && bpp == 32 { run_bits(masks[3]) } else { 0 };
        put(&mut g, 0x438, alpha);
        put(&mut g, 0x43c, run_bits(masks[0]));
        put(&mut g, 0x440, run_bits(masks[1]));
        put(&mut g, 0x444, run_bits(masks[2]));
    } else {
        let bits = if bpp != 0 { bpp } else { 8 };
        let all = 1i32.wrapping_shl(bits & 0xFFFF);
        let wanted = if colors != 0 { colors } else { all };
        let count = if wanted < 257 { wanted } else { 256 };
        // The palette block on the original's stack (never initialised there).
        let mut pal = [0u8; 1024];
        if kind == 1 {
            last = s.read(&mut pal, count.wrapping_mul(3));
            for i in 0..count.max(0).wrap::<usize>() {
                g[0x28 + i * 4 + 3] = 255;
                g[0x28 + i * 4 + 2] = pal[i * 3 + 2];
                g[0x28 + i * 4 + 1] = pal[i * 3 + 1];
                g[0x28 + i * 4] = pal[i * 3];
            }
        } else {
            last = s.read(&mut pal, count.wrapping_mul(4));
            let mut alpha_bits = 0;
            if wanted > 0 {
                let (mut all_zero, mut all_opaque) = (true, true);
                for i in 0..count.wrap::<usize>() {
                    let a = pal[i * 4 + 3];
                    g[0x28 + i * 4..0x28 + i * 4 + 4].copy_from_slice(&pal[i * 4..i * 4 + 4]);
                    all_zero &= a == 0;
                    all_opaque &= a == 255;
                }
                if all_zero {
                    for i in 0..count.wrap::<usize>() {
                        g[0x28 + i * 4 + 3] = 255;
                    }
                } else if !all_opaque {
                    alpha_bits = 8;
                }
            }
            put(&mut g, 0x438, alpha_bits);
        }
        put(&mut g, 0x18, 8);
        put(&mut g, 0x1c, bits.cast_signed());
        put(&mut g, 0x24, count);
    }
    (last != 0).then(|| GimexInfo::from_raw(&g))
}

/// The destination of a read: writes outside it are dropped.
struct Pixels<'a> {
    bits: &'a mut [u8],
}

impl Pixels<'_> {
    fn put(&mut self, at: i64, v: u8) {
        if let Some(slot) = usize::try_from(at).ok().and_then(|i| self.bits.get_mut(i)) {
            *slot = v;
        }
    }
}

/// The row buffer `BMP_read` allocates once: `len` bytes in the original,
/// with room here for what RLE runs read past it. Its contents carry over
/// from row to row, which a short read lets show through.
struct RowBuffer {
    bytes: Vec<u8>,
}

impl RowBuffer {
    fn at(&self, i: usize) -> u8 {
        self.bytes.get(i).copied().unwrap_or(0)
    }

    fn dword(&self, i: usize) -> u32 {
        u32::from_le_bytes([self.at(i), self.at(i + 1), self.at(i + 2), self.at(i + 3)])
    }
}

/// `BMPreadline`: one row into `dst` at `at`. Returns the count of the last
/// `gread`, or None where the original divides by zero or never returns.
#[allow(clippy::too_many_arguments)]
fn read_line(
    s: &mut GStream,
    dst: &mut Pixels,
    mut at: i64,
    row: &mut RowBuffer,
    bpp: i32,
    info: &GimexInfo,
    masks: [u32; 4],
) -> Option<i32> {
    let w = info.width;
    let [rmask, gmask, bmask, amask] = masks;
    let mut last;
    let consumed: i32;
    // Where the original's cursor into the row buffer ends up (the padding
    // read lands there).
    let mut cursor = 0usize;
    if info.compression == 0 {
        consumed = (if bpp == 15 { 16 } else { bpp }.wrapping_mul(w).wrapping_add(31) >> 3) & !3;
        last = s.read(&mut row.bytes, consumed);
        if bpp > 14 {
            if bpp == 15 || bpp == 16 || bpp == 32 {
                let abits = info.alpha_bits;
                let n = |bits: i32| 1i32.wrapping_shl(bits.cast_unsigned());
                let (an, rn, gn, bn) =
                    (n(abits), n(info.channel_bits[0]), n(info.channel_bits[1]), n(info.channel_bits[2]));
                let shift = |m: u32| if m == 0 { 0 } else { m.trailing_zeros() };
                let scale = |p: u32, mask: u32, n: i32| -> Option<u8> {
                    let v = ((p & mask) >> shift(mask)).wrapping_mul(255).wrapping_add((n >> 1).cast_unsigned());
                    v.checked_div(n.wrapping_sub(1).cast_unsigned()).map(framework::cast::IntCast::trunc::<u8>)
                };
                let step = if bpp > 16 { 4 } else { 2 };
                for x in 0..w.max(0).wrap::<usize>() {
                    let p = row.dword(x * step);
                    let a = if amask == 0 {
                        255
                    } else if abits != 0 {
                        scale(p, amask, an)?
                    } else {
                        ((p & amask) >> shift(amask)).wrapping_mul(255).trunc::<u8>()
                    };
                    let (r, g, b) = (scale(p, rmask, rn)?, scale(p, gmask, gn)?, scale(p, bmask, bn)?);
                    for (i, v) in [b, g, r, a].into_iter().enumerate() {
                        dst.put(at + (x * 4 + i).wrap::<i64>(), v);
                    }
                }
            } else if bpp == 24 {
                for x in 0..w.max(0).wrap::<usize>() {
                    for (i, v) in [row.at(x * 3), row.at(x * 3 + 1), row.at(x * 3 + 2), 255].into_iter().enumerate() {
                        dst.put(at + (x * 4 + i).wrap::<i64>(), v);
                    }
                }
            }
        } else {
            match bpp {
                8 => {
                    for x in 0..w.max(0).wrap::<usize>() {
                        dst.put(at + x.wrap::<i64>(), row.at(x));
                    }
                }
                1 => {
                    for x in 0..w.max(0).wrap::<usize>() {
                        dst.put(at + x.wrap::<i64>(), (row.at(x >> 3) >> (7 - (x & 7))) & 1);
                    }
                }
                4 => {
                    for x in 0..w.max(0).wrap::<usize>() {
                        let b = row.at(x >> 1);
                        dst.put(at + x.wrap::<i64>(), if x & 1 == 0 { b >> 4 } else { b & 15 });
                    }
                }
                _ => {}
            }
        }
    } else {
        let mut used = 0i32;
        let mut decoded = 0i32;
        let ubpp = bpp.max(0).wrap::<usize>();
        loop {
            // The count byte is read where the cursor stands; at the end of
            // the stream what was there is used.
            let mut b = [row.at(cursor)];
            s.read(&mut b, 1);
            if let Some(slot) = row.bytes.get_mut(cursor) {
                *slot = b[0];
            }
            let count = b[0] as usize;
            if count == 0 {
                last = s.read(&mut row.bytes, 1);
                let total = used.wrapping_add(2);
                let n = row.at(0) as usize;
                cursor = 0;
                if n <= 2 {
                    // end of line, end of bitmap and delta all end the row,
                    // unless nothing was decoded yet
                    used = total;
                    if decoded != 0 {
                        break;
                    }
                    if s.at_end() {
                        // Nothing can change any more: the original spins
                        // here forever. The read fails instead.
                        return None;
                    }
                } else {
                    decoded = decoded.wrapping_add(n.trunc::<i32>());
                    let bytes = (((n * ubpp + 15) >> 3) & !1).trunc::<i32>();
                    last = s.read(&mut row.bytes, bytes);
                    used = total.wrapping_add(bytes);
                    match bpp {
                        24 => {
                            for k in 0..n {
                                for (i, v) in
                                    [row.at(k * 3), row.at(k * 3 + 1), row.at(k * 3 + 2), 255].into_iter().enumerate()
                                {
                                    dst.put(at + (k * 4 + i).wrap::<i64>(), v);
                                }
                            }
                            at += 4 * n.wrap::<i64>();
                            cursor = 3 * n;
                        }
                        1 => {
                            for k in 0..n {
                                dst.put(at + k.wrap::<i64>(), (row.at(k >> 3) >> (7 - (k & 7))) & 1);
                            }
                            at += n.wrap::<i64>();
                            cursor = n >> 3;
                        }
                        8 => {
                            for k in 0..n {
                                dst.put(at + k.wrap::<i64>(), row.at(k));
                            }
                            at += n.wrap::<i64>();
                            cursor = n;
                        }
                        4 => {
                            for k in 0..n {
                                let b = row.at(k >> 1);
                                dst.put(at + k.wrap::<i64>(), if k & 1 == 0 { b >> 4 } else { b & 15 });
                            }
                            at += n.wrap::<i64>();
                            cursor = n >> 1;
                        }
                        _ => {}
                    }
                }
            } else {
                decoded = decoded.wrapping_add(count.trunc::<i32>());
                last = s.read(&mut row.bytes, 1);
                let mut total = used.wrapping_add(2);
                let v = row.at(0);
                cursor = 0;
                match bpp {
                    8 => {
                        for k in 0..count {
                            dst.put(at + k.wrap::<i64>(), v);
                        }
                        at += count.wrap::<i64>();
                    }
                    4 => {
                        for k in 0..count {
                            dst.put(at + k.wrap::<i64>(), if k & 1 == 0 { v >> 4 } else { v & 15 });
                        }
                        at += count.wrap::<i64>();
                    }
                    24 => {
                        last = s.read(&mut row.bytes[1..], 2);
                        total = used.wrapping_add(4);
                        let px = [row.at(0), row.at(1), row.at(2), 255];
                        for k in 0..count {
                            for (i, &v) in px.iter().enumerate() {
                                dst.put(at + (k * 4 + i).wrap::<i64>(), v);
                            }
                        }
                        at += 4 * count.wrap::<i64>();
                    }
                    1 => {
                        for k in 0..count {
                            dst.put(at + k.wrap::<i64>(), (v >> (!k & 7)) & 1);
                        }
                        at += count.wrap::<i64>();
                    }
                    _ => {}
                }
                used = total;
            }
            if decoded >= w {
                break;
            }
        }
        consumed = used;
    }
    if consumed & 3 != 0 {
        let pad = consumed.wrapping_neg() & 3;
        let end = (cursor + pad.wrap::<usize>()).min(row.bytes.len());
        let start = cursor.min(end);
        s.read(&mut row.bytes[start..end], pad);
    }
    Some(last)
}

/// `BMP_read`.
pub fn read_pixels(s: &mut GStream, info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    let (count, kind, width, height) = (info.palette_count, info.variant, info.width, info.height);
    s.seek(0);
    // The header copy on the original's stack (never initialised there).
    let mut hdr = [0u8; 70];
    if s.read(&mut hdr, if kind > 1 { 70 } else { 26 }) == 0 {
        return false;
    }
    let bpp = info.source_bpp;
    let masks = if kind >= 2 {
        [le32(&hdr, 54), le32(&hdr, 58), le32(&hdr, 62), if kind == 2 && bpp == 32 { le32(&hdr, 66) } else { 0 }]
    } else if bpp == 32 {
        [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0]
    } else if bpp == 15 {
        [0x7C00, 0x03E0, 0x001F, 0]
    } else {
        [0; 4]
    };
    let mut off_bits = le32(&hdr, 10).cast_signed();
    if off_bits == 0 {
        off_bits = match kind {
            1 => {
                if bpp <= 8 {
                    count.wrapping_mul(3).wrapping_add(26)
                } else {
                    26
                }
            }
            3 => 66,
            2 => 122,
            _ => {
                if bpp <= 8 {
                    count.wrapping_mul(4).wrapping_add(54)
                } else {
                    54
                }
            }
        };
    }
    let mut result = i32::from(s.seek(off_bits.cast_unsigned()));
    let len = (if bpp == 15 { 16 } else { bpp }.wrapping_mul(width).wrapping_add(31) >> 3) & !3;
    // 1024 more than the original allocates: the longest absolute RLE run.
    let mut row = RowBuffer { bytes: vec![0u8; len.clamp(0, 1 << 28).wrap::<usize>() + 1024 + 8] };
    let mut out = Pixels { bits: dst };
    let stride = i64::from(stride);
    let top_down = (le32(&hdr, 22).cast_signed()) < 0;
    let mut at = if top_down { 0 } else { (i64::from(height) - 1) * stride };
    for _ in 0..height.max(0) {
        if result != 0 {
            let Some(r) = read_line(s, &mut out, at, &mut row, bpp, info, masks) else {
                return false;
            };
            result = r;
        }
        at += if top_down { stride } else { -stride };
    }
    result != 0
}

pub fn decode(bmp_bytes: &[u8]) -> Option<GimexImage> {
    let mut s = GStream::new(bmp_bytes, StreamKind::File);
    let info = read_info(&mut s)?;
    let mut pixels = vec![0u8; info.frame_bytes()?];
    let stride = info.row_bytes().trunc::<i32>();
    read_pixels(&mut s, &info, &mut pixels, stride).then_some(GimexImage { info, pixels })
}

/// `BMPwriteline`: one row of `width` pixels at `depth` bits. RLE8 when `rle`.
/// 16/32-bit pixels pack alpha, red, green, blue from the top of a 32-bit word
/// with `bits` = [alpha, red, green, blue], each channel scaled by
/// `(v * max + 128) / 255`; 16-bit keeps the top half. Rows are padded to 4
/// bytes (RLE rows end with 00 00 instead).
fn write_line(src: &[u8], out: &mut Vec<u8>, width: i32, depth: i32, rle: bool, bits: [i32; 4]) {
    let at = |i: usize| src.get(i).copied().unwrap_or(0);
    let start = out.len();
    if rle {
        let mut p = 0usize;
        let mut left = width;
        // Run of bytes equal to src[from], at most `max` (>= 1).
        let run = |from: usize, max: i32| -> i32 {
            let first = at(from);
            let mut n = 0i32;
            loop {
                if n + 1 >= max {
                    return n + 1;
                }
                if at(from + 1 + n.wrap::<usize>()) != first {
                    return n + 1;
                }
                n += 1;
            }
        };
        while left > 0 {
            let n = run(p, left.min(255));
            let next =
                if left > n { run(p + n.wrap::<usize>(), if left - n >= 256 { 255 } else { left - n }) } else { 0 };
            if left >= 3 && next + n < 4 {
                let mut k: i32 = 4;
                if left >= 5 {
                    loop {
                        let r1 = if left > k {
                            run(p + k.wrap::<usize>(), if left - k >= 256 { 255 } else { left - k })
                        } else {
                            0
                        };
                        let rest = left - k - r1;
                        // The original measures the second run at offset r1 of
                        // the packet, not after the first run.
                        let r2 = if rest > 0 {
                            run(p + r1.wrap::<usize>(), if rest >= 256 { 255 } else { rest })
                        } else {
                            0
                        };
                        if r1 > 4 || (r1 > 2 && r2 > 1) {
                            break;
                        }
                        let prev = k;
                        k += 2;
                        if i64::from(k) >= i64::from(left) || prev >= 0xFC {
                            break;
                        }
                    }
                }
                let total = if k >= left - 2 { left } else { k };
                let count = if total < 255 { total } else { 254 };
                if count >= 3 {
                    out.push(0);
                    out.push(count.trunc::<u8>());
                    left -= count;
                    for _ in 0..count {
                        out.push(at(p));
                        p += 1;
                    }
                    if count & 1 != 0 {
                        out.push(0);
                    }
                }
            } else {
                let n = if left <= 2 { if left == 2 && at(p) == at(p + 1) { 2 } else { 1 } } else { n };
                out.push(n.trunc::<u8>());
                out.push(at(p));
                p += n.wrap::<usize>();
                left -= n;
            }
        }
        out.extend_from_slice(&[0, 0]);
        return;
    }
    let depth = if depth == 15 { 16 } else { depth };
    let [ab, rb, gb, bb] = bits;
    let max = |b: i32| 1i32.wrapping_shl(b.cast_unsigned()).wrapping_sub(1);
    let scale = |v: u8, b: i32| i32::from(v).wrapping_mul(max(b)).wrapping_add(128) / 255;
    let sa = 32 - ab;
    let sr = sa - rb;
    let sg = sr - gb;
    let sb = sg - bb;
    for i in 0..width.max(0).wrap::<usize>() {
        match depth {
            8 => out.push(at(i)),
            1 => {
                let bit = i & 7;
                if bit == 0 {
                    out.push(0);
                }
                let c = out.len() - 1;
                out[c] |= (at(i) & 1) << (bit ^ 7);
            }
            4 => {
                if i & 1 == 0 {
                    out.push(at(i) << 4);
                } else {
                    let c = out.len() - 1;
                    out[c] |= at(i) & 0xF;
                }
            }
            16 | 32 => {
                let px = [at(i * 4), at(i * 4 + 1), at(i * 4 + 2), at(i * 4 + 3)];
                let v = (scale(px[3], ab).cast_unsigned()).wrapping_shl(sa.cast_unsigned())
                    | (scale(px[2], rb).cast_unsigned()).wrapping_shl(sr.cast_unsigned())
                    | (scale(px[1], gb).cast_unsigned()).wrapping_shl(sg.cast_unsigned())
                    | (scale(px[0], bb).cast_unsigned()).wrapping_shl(sb.cast_unsigned());
                if depth == 32 {
                    out.extend_from_slice(&v.to_le_bytes());
                } else {
                    out.extend_from_slice(&((v >> 16) as u16).to_le_bytes());
                }
            }
            24 => out.extend_from_slice(&[at(i * 4), at(i * 4 + 1), at(i * 4 + 2)]),
            _ => {}
        }
    }
    while (out.len() - start) & 3 != 0 {
        out.push(0);
    }
}

/// Appends one BMP file for the frame.
/// Depth: 8bpp frames use `source_bpp` (8 and up give 8), 32bpp frames the sum of the channel and alpha bits; 1 below 2, 4 below 5, 8 below 9, 16 below 17, 24 up to 24, else 32.
/// Header chosen by `variant`:
/// - 3: BITMAPINFOHEADER + `BI_BITFIELDS` masks from the channel bits (each capped at 8; 16-bit grows to 32 when the bits do not fit; the alpha mask is computed but falls outside the bytes written);
/// - 2: BITMAPV4HEADER (cstype 1): with alpha bits and depth > 8 it is 32-bit with an alpha mask; without alpha, 16-bit 5-6-5 or 5-5-5 bitfields (the 5-5-5 one still writes the alpha bit) and 24-bit RGB masks;
/// - other: BITMAPINFOHEADER, `BI_RGB` (32-bit writes the alpha byte, 16-bit is 5-5-5 with the alpha bit, or 5-6-5 for variant 4), RLE8 for 8-bit with compression != 0.
///   Palette (8 bits and below): `palette_count` entries, alpha 255 unless the frame has alpha bits. Pixels per meter `(int)(dpi * 39.37008 + 0.5)`. Rows bottom-up; RLE rows end with 00 00 and no end-of-bitmap code is written.
pub fn write(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
    let (w, h) = (info.width, info.height);
    let classify = |c: i32| match c {
        _ if c < 2 => 1,
        _ if c < 5 => 4,
        _ if c < 9 => 8,
        _ if c < 17 => 16,
        _ => {
            if c > 24 {
                32
            } else {
                24
            }
        }
    };
    let mut depth: i32 = if info.bpp <= 8 {
        if info.source_bpp >= 8 { 8 } else { classify(info.source_bpp) }
    } else {
        classify(info.channel_bits[0] + info.channel_bits[1] + info.channel_bits[2] + info.alpha_bits)
    };
    let count = if depth.cast_unsigned() > 8 { 0 } else { info.palette_count };
    let (mut a, [mut r, mut g, mut b]) = (info.alpha_bits, info.channel_bits);
    let mut masks = [0u32; 4];
    let mut compression = 0u32;
    let mut header_size = 40u32;
    let mut extra = 0u32;
    let mut rle = false;
    let mut is_v4 = false;
    match info.variant {
        3 => {
            if depth == 16 {
                depth = if r + a + g + b <= 16 { 16 } else { 32 };
            }
            a = a.min(8);
            r = r.min(8);
            g = g.min(8);
            b = b.min(8);
            let m = |n: i32| 1u32.wrapping_shl(n.cast_unsigned()).wrapping_sub(1);
            masks = [
                m(r).wrapping_shl((b + g).cast_unsigned()),
                m(g).wrapping_shl(b.cast_unsigned()),
                m(b),
                m(a).wrapping_shl((g + r + b).cast_unsigned()),
            ];
            compression = 3;
            extra = 12;
        }
        2 => {
            is_v4 = true;
            if a != 0 {
                if depth >= 9 {
                    masks = [0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000];
                    depth = 32;
                    (a, r, g, b) = (8, 8, 8, 8);
                }
            } else if g <= 6 && depth == 16 && r <= 5 && b <= 5 {
                compression = 3;
                if g == 6 {
                    masks = [0xF800, 0x7E0, 0x1F, 0];
                    (a, r, g, b) = (0, 5, 6, 5);
                } else {
                    masks = [0x7C00, 0x3E0, 0x1F, 0];
                    (a, r, g, b) = (1, 5, 5, 5);
                }
            } else {
                a = 0;
                if depth == 24 {
                    masks = [0xFF_0000, 0xFF00, 0xFF, 0];
                    (r, g, b) = (8, 8, 8);
                }
            }
            header_size = 108;
        }
        variant => match depth & 0x3F {
            16 => {
                (a, r, g, b) = (i32::from(variant != 4), 5, 5 + i32::from(variant == 4), 5);
                depth = 16;
            }
            8 => {
                rle = info.compression != 0;
                compression = u32::from(rle);
            }
            32 => (a, r, g, b) = (8, 8, 8, 8),
            _ => {}
        },
    }
    let bits = [a, r, g, b];
    // The rows, bottom-up, each as one gwrite of the original.
    let mut rows: Vec<Vec<u8>> = Vec::new();
    let mut image_size = 0u32;
    for y in 0..h.max(0) {
        let at = (h - 1 - y) as isize * stride as isize;
        let row = if at >= 0 { pixels.get(at.cast_unsigned()..).unwrap_or(&[]) } else { &[] };
        let mut line = Vec::new();
        write_line(row, &mut line, w, depth, rle, bits);
        image_size = image_size.wrapping_add(line.len().trunc::<u32>());
        rows.push(line);
    }
    let pal_bytes = (count.cast_unsigned()).wrapping_mul(4);
    let offset = 14 + header_size + extra + pal_bytes;
    let mut hdr = vec![0u8; (14 + header_size + extra) as usize];
    let put = |hdr: &mut Vec<u8>, at: usize, v: u32| hdr[at..at + 4].copy_from_slice(&v.to_le_bytes());
    hdr[0] = b'B';
    hdr[1] = b'M';
    put(&mut hdr, 2, image_size.wrapping_add(offset));
    put(&mut hdr, 10, offset);
    put(&mut hdr, 14, header_size);
    put(&mut hdr, 18, w.cast_unsigned());
    put(&mut hdr, 22, h.cast_unsigned());
    hdr[26] = 1;
    hdr[28..30].copy_from_slice(&(depth.trunc::<u16>()).to_le_bytes());
    put(&mut hdr, 30, compression);
    put(&mut hdr, 34, image_size);
    let ppm = ((info.dpi * 39.370_08f32 + 0.5).trunc_sat::<i32>()).cast_unsigned();
    put(&mut hdr, 38, ppm);
    put(&mut hdr, 42, ppm);
    put(&mut hdr, 46, count.cast_unsigned());
    if extra != 0 || is_v4 {
        // BI_BITFIELDS headers end after the blue mask: the alpha mask the
        // original computes is not written.
        for (k, m) in masks.iter().enumerate() {
            if 58 + k * 4 <= hdr.len() {
                put(&mut hdr, 54 + k * 4, *m);
            }
        }
    }
    if is_v4 {
        put(&mut hdr, 70, 1);
    }
    out.extend_from_slice(&hdr);
    // What the last gwrite returned (the byte count, 0 for a negative one):
    // the result of the write, and what stops it early.
    let mut written = hdr.len().trunc::<i32>();
    if count != 0 && depth <= 8 {
        // Entries past the 256th are read from the GINFO fields that follow
        // the palette, as in the original.
        let raw = info.to_raw();
        for i in 0..count.max(0).wrap::<usize>() {
            let e = |k: usize| raw.get(0x28 + i * 4 + k).copied().unwrap_or(0);
            out.extend_from_slice(&[e(0), e(1), e(2), if info.alpha_bits != 0 { e(3) } else { 0xFF }]);
        }
        written = (count.cast_unsigned()).wrapping_mul(4).cast_signed();
        if written < 0 {
            written = 0;
        }
    }
    if written != 0 {
        for line in &rows {
            out.extend_from_slice(line);
            written = line.len().trunc::<i32>();
            if written == 0 {
                // an empty row (zero width): the original stops and fails
                break;
            }
        }
    }
    written != 0
}
