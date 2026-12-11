//! Colormapped and gray images stay 8bpp indexed (palette placed at `first..first+len`, indices not offset). 15/16-bit pixels expand with `v * 255 / 31` (floor), and 32-bit alpha is kept.
//! The RLE decoder restarts the pixel count on every row but writes each packet whole, so a packet that crosses the end of a row lands on the start of the next row in memory (the previous row of a bottom-up image), and the rest of the file is read out of step.
//! Where it reads memory that was never written (a header or colormap cut short, the row buffer before the first row) the bytes are zero. Where it writes outside the pixel buffer the write is dropped.
//! A colormap that runs past entry 255 overwrites the GINFO fields behind the palette (the raw GINFO layout is used for that).

use crate::info::{GINFO_BYTES, GINFO_SIZE, GimexImage, GimexInfo};
use crate::stream::{GStream, StreamKind};
use framework::cast::*;

fn le16(d: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([d[at], d[at + 1]]))
}

/// `TGA_is`: 0 for impossible headers, 60 for implausible ones, else 100.
pub fn is(bytes: &[u8]) -> i32 {
    let mut s = GStream::new(bytes, StreamKind::File);
    let mut h = [0u8; 18];
    if s.read(&mut h, 18) == 0 {
        return 0;
    }
    let (cmap_type, image_type, bpp) = (h[1], u32::from(h[2]), u64::from(h[16]));
    if cmap_type > 1
        || image_type > 11
        || (0xE0Eu32 >> image_type) & 1 == 0
        || bpp > 32
        || (0x1_0101_8100u64 >> bpp) & 1 == 0
    {
        return 0;
    }
    let implausible = le16(&h, 8) + 2048 >= 6145
        || le16(&h, 14).wrapping_sub(1) >= 2048
        || le16(&h, 12).wrapping_sub(1) >= 4096
        || le16(&h, 3) >= 256
        || le16(&h, 5) >= 257
        || h[7] >= 33
        || le16(&h, 10) + 1024 >= 3073;
    if implausible { 60 } else { 100 }
}

/// One byte of the raw GINFO; writes past it are dropped.
fn poke(g: &mut [u8], at: usize, v: u8) {
    if let Some(slot) = g.get_mut(at) {
        *slot = v;
    }
}

/// `TGA_info`.
pub fn read_info(s: &mut GStream) -> Option<GimexInfo> {
    s.seek(0);
    let file_length = s.len().cast_signed();
    let mut h = [0u8; 18];
    if s.read(&mut h, 18) == 0 {
        return None;
    }
    let (width, height, bpp) = (le16(&h, 12).cast_signed(), le16(&h, 14).cast_signed(), i32::from(h[16]));
    let (image_type, cmap_type, desc) = (i32::from(h[2]), h[1], i32::from(h[17]));
    let (cmap_first, cmap_len, cmap_bits) = (le16(&h, 3) as usize, le16(&h, 5) as usize, i32::from(h[7]));
    let (x, y) =
        (i32::from((le16(&h, 8).trunc::<u16>()).cast_signed()), i32::from((le16(&h, 10).trunc::<u16>()).cast_signed()));
    let origin_y = if desc & 0x20 != 0 { y } else { -y };
    let origin_x = if desc & 0x10 == 0 { x } else { -x };
    let alpha = if bpp == 15 || bpp == 16 || (bpp == 8 && (cmap_bits == 15 || cmap_bits == 16) && cmap_type != 0) {
        i32::from(desc & 0xF == 1)
    } else {
        bpp - 24
    }
    .clamp(0, 8);
    let mut last = i32::from(s.seek(u32::from(h[0]) + 18));
    let colors = match image_type & 7 {
        1 => cmap_len.trunc::<i32>(),
        3 => 256,
        _ => 0,
    };
    let mut g = vec![0u8; GINFO_BYTES];
    let put = |g: &mut [u8], at: usize, v: i32| g[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut g, 0x4, GINFO_SIZE.cast_signed());
    put(&mut g, 0x10, width);
    put(&mut g, 0x14, height);
    put(&mut g, 0x434, file_length);
    put(&mut g, 0x42c, (image_type >> 3) & 1);
    put(&mut g, 0x430, 100);
    put(&mut g, 0x438, alpha);
    put(&mut g, 0x43c, 8);
    put(&mut g, 0x440, 8);
    put(&mut g, 0x444, 8);
    put(&mut g, 0x450, origin_x);
    put(&mut g, 0x454, origin_y);
    if bpp >= 15 {
        let source = if bpp == 16 { 15 } else { bpp };
        put(&mut g, 0x18, 32);
        put(&mut g, 0x1c, source);
        put(&mut g, 0x24, 0);
        if source <= 16 {
            put(&mut g, 0x444, 5);
            put(&mut g, 0x43c, 5);
            put(&mut g, 0x440, 5);
            put(&mut g, 0x438, 0);
        } else if source <= 31 {
            put(&mut g, 0x438, 0);
        }
    } else {
        let bits = if bpp == 0 { 8 } else { bpp };
        let all = 1i32.wrapping_shl(bits.cast_unsigned());
        let wanted = if colors != 0 { colors } else { all };
        let count = if wanted < 257 { wanted } else { 256 };
        put(&mut g, 0x18, 8);
        put(&mut g, 0x1c, bits);
        put(&mut g, 0x24, count);
        put(&mut g, 0x20, cmap_first.trunc::<i32>());
        if cmap_type == 0 {
            put(&mut g, 0x438, 0);
            for i in 0..256usize {
                g[0x28 + i * 4..0x28 + i * 4 + 4].copy_from_slice(&[
                    i.trunc::<u8>(),
                    i.trunc::<u8>(),
                    i.trunc::<u8>(),
                    255,
                ]);
            }
        } else {
            // The 1024-byte colormap block on the original's stack. The loops
            // below run over the file's colormap length, not over what was
            // read; past the block they read 0 here.
            let mut map = [0u8; 1024];
            let at = |map: &[u8; 1024], i: usize| map.get(i).copied().unwrap_or(0);
            let entry = 0x28 + cmap_first * 4;
            if cmap_bits == 15 || cmap_bits == 16 {
                put(&mut g, 0x438, 0);
                put(&mut g, 0x43c, 5);
                put(&mut g, 0x440, 5);
                put(&mut g, 0x444, 5);
                last = s.read(&mut map, count << 1);
                for i in 0..cmap_len {
                    let v = u32::from(at(&map, i * 2)) | u32::from(at(&map, i * 2 + 1)) << 8;
                    let a = if v >> 15 != 0 || alpha < 1 { 255 } else { 0 };
                    let c5 = |shift: u32| (((v >> shift) & 31) * 255 / 31).trunc::<u8>();
                    for (k, b) in [c5(0), c5(5), c5(10), a].into_iter().enumerate() {
                        poke(&mut g, entry + i * 4 + k, b);
                    }
                }
            } else if cmap_bits == 24 {
                put(&mut g, 0x438, 0);
                last = s.read(&mut map, count * 3);
                for i in 0..cmap_len {
                    for (k, b) in
                        [at(&map, i * 3), at(&map, i * 3 + 1), at(&map, i * 3 + 2), 255].into_iter().enumerate()
                    {
                        poke(&mut g, entry + i * 4 + k, b);
                    }
                }
            } else if cmap_bits == 32 {
                put(&mut g, 0x438, 8);
                last = s.read(&mut map, count << 2);
                for i in 0..cmap_len {
                    for k in 0..4 {
                        poke(&mut g, entry + i * 4 + k, at(&map, i * 4 + k));
                    }
                }
            }
        }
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

    fn get(&self, at: i64) -> u8 {
        usize::try_from(at).ok().and_then(|i| self.bits.get(i)).copied().unwrap_or(0)
    }

    fn put4(&mut self, at: i64, px: [u8; 4]) {
        for (i, v) in px.into_iter().enumerate() {
            self.put(at + i.wrap::<i64>(), v);
        }
    }
}

/// A 15/16-bit pixel (`lo`, `hi`) as B, G, R, A.
fn px16(lo: u8, hi: u8, alpha_bits: i32) -> [u8; 4] {
    let (lo, hi) = (u32::from(lo), u32::from(hi));
    let c = |v: u32| (v * 255 / 31).trunc::<u8>();
    let a = if alpha_bits == 0 || hi & 0x80 != 0 { 255 } else { 0 };
    [c(lo & 31), c(((hi << 3) & 0x18) | (lo >> 5)), c((hi >> 2) & 31), a]
}

/// `TGA_read`.
pub fn read_pixels(s: &mut GStream, info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    s.seek(0);
    let mut h = [0u8; 18];
    if s.read(&mut h, 18) == 0 {
        return false;
    }
    let (w, height, bpp, alpha_bits) = (info.width, info.height, info.source_bpp, info.alpha_bits);
    let desc = h[17];
    let mut data_at = u32::from(h[0]) + 18;
    if h[1] != 0 {
        data_at += ((u32::from(h[7]) + 7) >> 3) * le16(&h, 5);
    }
    let mut result = i32::from(s.seek(data_at));
    let mut out = Pixels { bits: dst };
    let mut stride = i64::from(stride);
    let mut row_at = 0i64;
    if desc & 0x20 == 0 {
        row_at = (i64::from(height) - 1) * stride;
        stride = -stride;
    }
    let pixel_bits = (bpp.wrapping_add(7)) & !7;
    let row_len = pixel_bits.wrapping_mul(w) >> 3;
    // The row buffer the original allocates once (`row_len` bytes there; the
    // extra room is what an RLE packet can read past it). Its contents carry
    // over from row to row.
    let mut row = vec![0u8; row_len.clamp(0, 1 << 28).wrap::<usize>() + 520];
    let at = |row: &[u8], i: usize| row.get(i).copied().unwrap_or(0);
    if result == 0 {
        return false;
    }
    let wu = w.max(0).wrap::<usize>();
    for _ in 0..height.max(0) {
        if info.compression == 0 {
            result = s.read(&mut row, row_len);
            match bpp {
                15 | 16 => {
                    for x in 0..wu {
                        out.put4(row_at + x.wrap::<i64>() * 4, px16(at(&row, x * 2), at(&row, x * 2 + 1), alpha_bits));
                    }
                }
                32 => {
                    for x in 0..wu {
                        out.put4(
                            row_at + x.wrap::<i64>() * 4,
                            [at(&row, x * 4), at(&row, x * 4 + 1), at(&row, x * 4 + 2), at(&row, x * 4 + 3)],
                        );
                    }
                }
                8 => {
                    for x in 0..wu {
                        out.put(row_at + x.wrap::<i64>(), at(&row, x));
                    }
                }
                24 => {
                    for x in 0..wu {
                        out.put4(
                            row_at + x.wrap::<i64>() * 4,
                            [at(&row, x * 3), at(&row, x * 3 + 1), at(&row, x * 3 + 2), 255],
                        );
                    }
                }
                _ => {}
            }
        } else {
            // Where the next packet header is read in the row buffer, and
            // where the next pixel goes.
            let mut cursor = 0usize;
            let mut px_at = row_at;
            let mut decoded = 0i32;
            loop {
                let mut head = [at(&row, cursor)];
                result = s.read(&mut head, 1);
                if let Some(slot) = row.get_mut(cursor) {
                    *slot = head[0];
                }
                let n = (head[0] & 0x7F) as usize + 1;
                decoded += n.trunc::<i32>();
                if head[0] & 0x80 != 0 {
                    cursor = 0;
                    match bpp {
                        15 | 16 => {
                            result = s.read(&mut row, 2);
                            let px = px16(row[0], row[1], alpha_bits);
                            for k in 0..n {
                                out.put4(px_at + k.wrap::<i64>() * 4, px);
                            }
                            px_at += 4 * n.wrap::<i64>();
                        }
                        8 => {
                            result = s.read(&mut row, 1);
                            for k in 0..n {
                                out.put(px_at + k.wrap::<i64>(), row[0]);
                            }
                            px_at += n.wrap::<i64>();
                        }
                        24 => {
                            result = s.read(&mut row, 3);
                            let px = [row[0], row[1], row[2], 255];
                            for k in 0..n {
                                out.put4(px_at + k.wrap::<i64>() * 4, px);
                            }
                            px_at += 4 * n.wrap::<i64>();
                        }
                        32 => {
                            result = s.read(&mut row, 4);
                            let px = [row[0], row[1], row[2], row[3]];
                            for k in 0..n {
                                out.put4(px_at + k.wrap::<i64>() * 4, px);
                            }
                            px_at += 4 * n.wrap::<i64>();
                        }
                        _ => {}
                    }
                } else {
                    result = s.read(&mut row, pixel_bits.wrapping_mul(n.trunc::<i32>()) >> 3);
                    cursor = 0;
                    match bpp {
                        15 | 16 => {
                            for k in 0..n {
                                out.put4(
                                    px_at + k.wrap::<i64>() * 4,
                                    px16(at(&row, k * 2), at(&row, k * 2 + 1), alpha_bits),
                                );
                            }
                            px_at += 4 * n.wrap::<i64>();
                            cursor = 2 * n;
                        }
                        32 => {
                            for k in 0..n {
                                out.put4(
                                    px_at + k.wrap::<i64>() * 4,
                                    [at(&row, k * 4), at(&row, k * 4 + 1), at(&row, k * 4 + 2), at(&row, k * 4 + 3)],
                                );
                            }
                            px_at += 4 * n.wrap::<i64>();
                            cursor = 4 * n;
                        }
                        8 => {
                            for k in 0..n {
                                out.put(px_at + k.wrap::<i64>(), at(&row, k));
                            }
                            px_at += n.wrap::<i64>();
                            cursor = n;
                        }
                        24 => {
                            for k in 0..n {
                                out.put4(
                                    px_at + k.wrap::<i64>() * 4,
                                    [at(&row, k * 3), at(&row, k * 3 + 1), at(&row, k * 3 + 2), 255],
                                );
                            }
                            px_at += 4 * n.wrap::<i64>();
                            cursor = 3 * n;
                        }
                        _ => {}
                    }
                }
                if decoded >= w {
                    break;
                }
            }
        }
        if desc & 0x10 != 0 {
            // right-to-left: mirror the row in place
            let size = if info.bpp == 32 { 4 } else { 1 };
            for x in 0..i64::from((w >> 1).max(0)) {
                let (a, b) = (row_at + x * size, row_at + (i64::from(w) - 1 - x) * size);
                for k in 0..size {
                    let (va, vb) = (out.get(a + k), out.get(b + k));
                    out.put(a + k, vb);
                    out.put(b + k, va);
                }
            }
        }
        if result == 0 {
            break;
        }
        row_at += stride;
    }
    result != 0
}

pub fn decode(bytes: &[u8]) -> Option<GimexImage> {
    let mut s = GStream::new(bytes, StreamKind::File);
    let info = read_info(&mut s)?;
    let mut pixels = vec![0u8; info.frame_bytes()?];
    let stride = info.row_bytes().trunc::<i32>();
    read_pixels(&mut s, &info, &mut pixels, stride).then_some(GimexImage { info, pixels })
}

/// One pixel as `TGA_write` stores it at `depth` bits: 8 maps the index through
/// `map`, 16 is 1-5-5-5 with the alpha bit from `a >> 7` (always set when the
/// frame has no alpha bits), 24 is B, G, R, 32 is B, G, R, A.
fn put_pixel(out: &mut Vec<u8>, depth: i32, px: &[u8], alpha_bits: i32, map: &[u8; 256]) {
    match depth {
        8 => out.push(map[px[0] as usize]),
        16 => {
            let a: u32 = if alpha_bits == 0 { 0xFF } else { u32::from(px[3]) >> 7 };
            let v =
                (u32::from(px[0]) >> 3) | ((a << 15 | u32::from(px[2]) << 7 & 0x7C00) + (u32::from(px[1]) & 0xF8) * 4);
            out.extend_from_slice(&(v.trunc::<u16>()).to_le_bytes());
        }
        24 => out.extend_from_slice(&px[..3]),
        32 => out.extend_from_slice(&px[..4]),
        _ => {}
    }
}

/// Appends one TGA file for the frame.
/// - 8bpp sources (`source_bpp < 9`): a palette whose entries are all opaque gray (checked on `palette[0..count]`) gives a gray image (type 3/11) whose pixels are the gray levels; otherwise a colormapped image (type 1/9) with the indices as they are. Indices at or past `count` go through entries of a stack table that is never set; they are written as 0, which is what happens in practice.
/// - 32bpp sources: 16-bit when alpha bits <= 1 and every channel has <= 5 bits, else 32 with alpha bits, 24 without.
/// - The colormap (`palette[start..start + count]`) is written when the frame has palette entries: 16-bit when the channels are 5-5-5 with alpha bits <= 1 (alpha bit taken from the red byte's top bit), 32-bit with 8 alpha bits, else 24-bit. Gray images keep `start`, `count` and entry size 32 in the header but write no colormap.
/// - Header: origin (`origin[0]`, `-origin[1]`), descriptor byte = alpha bits; rows bottom-up. RLE (compression != 0) packets never cross rows, compare whole 32-bit source pixels (alpha included even at 24 bits) and keep 2-pixel runs as raw unless deeper than 8 bits or followed by another run.
pub fn write(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
    let start = info.palette_start;
    let count = info.palette_count;
    let w = info.width;
    let h = info.height;
    let alpha = info.alpha_bits;
    let [rb, gb, bb] = info.channel_bits;
    // Palette entries are read where the original reads them: entry `i` of the
    // GINFO's palette array, which for indices outside 0..256 (a start index
    // plus a count that runs past the end) is whatever GINFO field lies there.
    let raw = info.to_raw();
    let pal = |i: i32| -> [u8; 4] {
        let at = 0x28i64 + i64::from(i) * 4;
        [0, 1, 2, 3].map(|k| usize::try_from(at + k).ok().and_then(|at| raw.get(at)).copied().unwrap_or(0))
    };
    // l1336: only entries below `count` are set; the rest is uninitialised stack
    // in the original, which reads back as 0 in practice.
    let mut map = [0u8; 256];
    let rle = info.compression != 0;
    let mut gray = false;
    let mut cmap_type = 0u8;
    let mut cmap_size: i32 = 32;
    let mut cmap: Vec<u8> = Vec::new();
    let image_type: u8;
    let depth: i32;
    let mut kind = 0u8;
    if info.source_bpp < 9 {
        depth = 8;
        if count > 0 {
            gray = true;
            for i in 0..count {
                let [b, g, r, a] = pal(i);
                map[(i & 0xFF).wrap::<usize>()] = if a != 255 || r != g {
                    gray = false;
                    g
                } else {
                    if r != b {
                        gray = false;
                    }
                    r
                };
            }
            if !gray {
                for i in 0..count {
                    map[(i & 0xFF).wrap::<usize>()] = i.trunc::<u8>();
                }
                kind = 1;
            }
        } else {
            gray = true;
        }
        if gray {
            image_type = if rle { 11 } else { 3 };
        } else {
            image_type = if rle { 9 } else { 1 };
        }
    } else {
        depth = if alpha > 1 || rb > 5 || gb > 5 || bb >= 6 { if alpha != 0 { 32 } else { 24 } } else { 16 };
        kind = 2;
        image_type = if rle { 10 } else { 2 };
    }
    if kind != 0 && count != 0 {
        cmap_type = 1;
        if rb == 5 && gb == 5 && alpha <= 1 && bb == 5 {
            cmap_size = 16;
            for i in 0..count.max(0) {
                let [b, g, r, _] = pal(start + i);
                let a: u32 = if alpha == 0 { 0xFF } else { u32::from(r) >> 7 };
                let v = (u32::from(b) >> 3) | ((a << 15 | u32::from(r) << 7 & 0x7C00) + (u32::from(g) & 0xF8) * 4);
                cmap.extend_from_slice(&(v.trunc::<u16>()).to_le_bytes());
            }
        } else if alpha == 8 {
            for i in 0..count.max(0) {
                cmap.extend_from_slice(&pal(start + i));
            }
        } else {
            cmap_size = 24;
            for i in 0..count.max(0) {
                cmap.extend_from_slice(&pal(start + i)[..3]);
            }
        }
    }
    let mut header = [0u8; 18];
    header[1] = cmap_type;
    header[2] = image_type;
    header[3..5].copy_from_slice(&(start.trunc::<u16>()).to_le_bytes());
    header[5..7].copy_from_slice(&(count.trunc::<u16>()).to_le_bytes());
    header[7] = cmap_size.trunc::<u8>();
    header[8..10].copy_from_slice(&(info.origin[0].trunc::<u16>()).to_le_bytes());
    header[10..12].copy_from_slice(&(info.origin[1].wrapping_neg().trunc::<u16>()).to_le_bytes());
    header[12..14].copy_from_slice(&(w.trunc::<u16>()).to_le_bytes());
    header[14..16].copy_from_slice(&(h.trunc::<u16>()).to_le_bytes());
    header[16] = depth.trunc::<u8>();
    header[17] = alpha.trunc::<u8>();
    out.extend_from_slice(&header);
    // What the last gwrite returned: the byte count, 0 for a negative one.
    let mut written: i32 = 18;
    let table_bits = cmap_size.wrapping_mul(count);
    if !gray && (table_bits.cast_unsigned() | 7) >= 15 {
        let n = table_bits / 8;
        if n < 0 {
            written = 0;
        } else {
            cmap.resize(n.wrap::<usize>(), 0);
            out.extend_from_slice(&cmap[..n.wrap::<usize>()]);
            written = n;
        }
    }
    if written == 0 {
        return false;
    }
    let step = if depth == 8 { 1 } else { 4usize };
    let px_at = |row: &[u8], i: usize| -> [u8; 4] {
        let mut p = [0u8; 4];
        for (k, b) in p.iter_mut().enumerate().take(step) {
            *b = row.get(i * step + k).copied().unwrap_or(0);
        }
        p
    };
    let w = w.max(0).wrap::<usize>();
    for y in 0..h.max(0) {
        let at = (h - 1 - y) as isize * stride as isize;
        let row: &[u8] = if at >= 0 { pixels.get(at.cast_unsigned()..).unwrap_or(&[]) } else { &[] };
        let px = |i: usize| px_at(row, i);
        let row_start = out.len();
        if !rle {
            for x in 0..w {
                put_pixel(out, depth, &px(x), alpha, &map);
            }
            written = (out.len() - row_start).trunc::<i32>();
            if written == 0 {
                break;
            }
            continue;
        }
        // Length of the run of pixels equal to pixel `from`, at most `max`.
        let run = |from: usize, max: usize| -> usize {
            let first = px(from);
            let mut n = 0;
            loop {
                if px(from + n) != first {
                    break;
                }
                n += 1;
                if n >= max {
                    break;
                }
            }
            n
        };
        let mut pos = 0usize;
        let mut left = w;
        while left > 0 {
            let n = run(pos, left.min(128));
            let next = if left > n { run(pos + n, (left - n).min(128)) } else { 0 };
            if n > 2 || (n == 2 && (depth > 8 || next > 1)) {
                out.push((n.trunc::<u8>()).wrapping_add(127) | 0x80);
                put_pixel(out, depth, &px(pos), alpha, &map);
                pos += n;
                left -= n;
            } else {
                let mut lit = 1usize;
                loop {
                    if lit >= left {
                        break;
                    }
                    let r = run(pos + lit, (left - lit).min(128));
                    if r > 2 || (r == 2 && depth > 8) {
                        break;
                    }
                    let prev = lit;
                    lit += 1;
                    if prev > 126 {
                        break;
                    }
                }
                let take = if lit.cast_signed() >= left.cast_signed() - 3 { left } else { lit };
                let take = take.min(128);
                out.push((take.trunc::<u8>()).wrapping_sub(1));
                for k in 0..take {
                    put_pixel(out, depth, &px(pos + k), alpha, &map);
                }
                pos += take;
                left -= take;
            }
        }
        written = (out.len() - row_start).trunc::<i32>();
        if written == 0 {
            break;
        }
    }
    // The result is the last gwrite's: an empty row (zero width) ends the
    // file there and reports failure.
    written > 0
}
