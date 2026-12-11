//! Scanline seed fill (Heckbert's seed fill algorithm from Graphics Gems I) that keeps a list of segments and writes straight into the colour surface.
//! Each push reads the list's last element. On the first push the list is empty, so that read touches its end node, which is undefined behaviour. The first segment overwrites the list size and the buffer-height local, so for seed (0, 0) only the seed's run of its value starting at column 0 of row 0 is filled, deterministically.
//! For other seeds the same undefined behaviour reads past the last row, so the result is undefined: some seeds return normally and others abort. Apart from that, the code fills the 4-connected region of the seed's value. The order in which segments are processed does not change which pixels are filled.

use std::cell::Cell;
use std::collections::VecDeque;

use crate::blt::surf::Surf;
use crate::buffer::BufferInterface;
use framework::cast::*;

/// One entry of the original's `std::list`: the row `y` whose columns
/// `xl..=xr` are filled, and the direction `dy` of the row to explore next.
struct Segment {
    y: i32,
    xl: i32,
    xr: i32,
    dy: i32,
}

/// The color surface as the fill reads and writes it: `bytes` per pixel,
/// rows `stride` bytes apart.
struct Pixels {
    surf: Surf,
    stride: i64,
    bytes: i64,
}

impl Pixels {
    fn offset(&self, x: i32, y: i32) -> i64 {
        i64::from(y) * self.stride + i64::from(x) * self.bytes
    }

    /// The pixel as the fill compares it: 8 and 16 bits as they are, 24 bits
    /// as three little-endian bytes, 32 bits without the top byte.
    fn key(&self, x: i32, y: i32) -> Option<u32> {
        let off = self.offset(x, y);
        let s = &self.surf;
        match self.bytes {
            1 => s.r8(off).ok().map(u32::from),
            2 => s.r16(off).ok().map(u32::from),
            3 => {
                let b = [s.r8(off).ok()?, s.r8(off + 1).ok()?, s.r8(off + 2).ok()?];
                Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
            }
            _ => s.r32(off).ok().map(|v| v & 0xff_ffff),
        }
    }

    /// The low 8, 16, 24 or all 32 bits of `color`.
    fn put(&self, x: i32, y: i32, color: u32) {
        let off = self.offset(x, y);
        let s = &self.surf;
        let _ = match self.bytes {
            1 => s.w8(off, color.trunc::<u8>()),
            2 => s.w16(off, color.trunc::<u16>()),
            3 => s
                .w8(off, color.trunc::<u8>())
                .and(s.w8(off + 1, (color >> 8).trunc::<u8>()))
                .and(s.w8(off + 2, (color >> 16).trunc::<u8>())),
            _ => s.w32(off, color),
        };
    }
}

/// Fills with `color` in place; callers lock the buffer around the call. See the module documentation for seed (0, 0), where only the seed's run in row 0 is filled, and for other seeds, where the whole 4-connected region is filled.
/// `GetBitsPerPixel` picks the pixel size: 8, 16, 24 or 32; anything else returns false. A seed outside the buffer returns true. A pixel's value is compared as its low 8, 16 or 24 bits, and 32-bit pixels are compared without their top byte. The seed's value is compared with all 32 bits of `color`. If they are equal, returns true without drawing. A colour that differs only in bits a pixel does not compare (32-bit alpha) still fills: inside the region the writes keep matching the seed's value, so the fill marks the pixels it has written. Writes are the low 8, 16 or 24 bits, or all 32. Otherwise returns true.
pub fn draw_flood_fill(buffer: &dyn BufferInterface, x: i32, y: i32, color: u32) -> bool {
    let surf = Surf::of(buffer);
    let stride = i64::from(buffer.get_color_surface_stride().cast_unsigned());
    let width = buffer.width().cast_signed();
    let height = buffer.height().cast_signed();
    let bytes = match buffer.get_bits_per_pixel() {
        8 => 1,
        16 => 2,
        24 => 3,
        32 => 4,
        _ => return false,
    };
    if (x | y) < 0 || width <= x || height <= y {
        return true;
    }
    let px = Pixels { surf, stride, bytes };
    let Some(old) = px.key(x, y) else { return true };
    if old == color {
        return true;
    }
    if x == 0 && y == 0 {
        // The shipped code's only segment: the left scan stops at column
        // 0, the right one goes on while the pixels have the seed's value.
        px.put(0, 0, color);
        let mut x = 1;
        while x < width && px.key(x, 0) == Some(old) {
            px.put(x, 0, color);
            x += 1;
        }
        return true;
    }

    // Pixels written so far: with a color whose compared bits equal the
    // seed's value they would match again.
    let (w, h) = (width.wrap::<usize>(), height.wrap::<usize>());
    let filled = vec![Cell::new(0u64); (w * h).div_ceil(64)];
    let index = |x: i32, y: i32| y.wrap::<usize>() * w + x.wrap::<usize>();
    let is_old = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= width || y >= height {
            return false;
        }
        let i = index(x, y);
        filled[i >> 6].get() >> (i & 63) & 1 == 0 && px.key(x, y) == Some(old)
    };
    let fill = |x: i32, y: i32| {
        let i = index(x, y);
        let word = &filled[i >> 6];
        word.set(word.get() | 1 << (i & 63));
        px.put(x, y, color);
    };

    let mut segments = VecDeque::new();
    let push = |segments: &mut VecDeque<Segment>, y: i32, xl: i32, xr: i32, dy: i32| {
        let next = y + dy;
        if next >= 0 && next < height {
            segments.push_back(Segment { y, xl, xr, dy });
        }
    };
    push(&mut segments, y, x, x, 1);
    push(&mut segments, y + 1, x, x, -1);

    while let Some(seg) = segments.pop_front() {
        // Row `y - dy` was filled over x1..=x2; explore row `y`.
        let dy = seg.dy;
        let y = seg.y + dy;
        let (x1, x2) = (seg.xl, seg.xr);
        // The skip of the original: past `x`, to the next pixel of the old
        // value under the parent run.
        let skip = |mut x: i32| {
            x += 1;
            while x <= x2 && !is_old(x, y) {
                x += 1;
            }
            x
        };
        let mut x = x1;
        if x1 >= 0 {
            while is_old(x, y) {
                fill(x, y);
                if x <= 0 {
                    x = -1;
                    break;
                }
                x -= 1;
            }
        }
        // `l` is the first column of the run being filled.
        let mut l;
        if x >= x1 {
            x = skip(x);
            if x > x2 {
                continue;
            }
            l = x;
        } else {
            l = x + 1;
            if l < x1 {
                push(&mut segments, y, l, x1 - 1, -dy);
            }
            x = x1 + 1;
        }
        loop {
            while x < width && is_old(x, y) {
                fill(x, y);
                x += 1;
            }
            push(&mut segments, y, l, x - 1, dy);
            if x > x2 + 1 {
                push(&mut segments, y, x2 + 1, x - 1, -dy);
            }
            x = skip(x);
            if x > x2 {
                break;
            }
            l = x;
        }
    }
    true
}
