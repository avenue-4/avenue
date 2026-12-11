//! Flood fill (`graphic::blt::flood_fill`) against a plain breadth-first
//! search on small pseudo-random images of few colours.

use std::collections::VecDeque;
use std::rc::Rc;

use framework::cast::*;
use graphic::blt::flood_fill::draw_flood_fill;
use graphic::{BufferColorType, BufferInterface, PixelBuffer};

/// A small deterministic generator for the test images.
struct Lcg(u32);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0
    }
    /// A value in `0..n`, taken from the high bits.
    fn rnd(&mut self, n: i32) -> i32 {
        ((u64::from(self.next()) * u64::from(n.cast_unsigned())) >> 32) as i32
    }
}

fn new_buffer(w: i32, h: i32, t: u32, bpp: u32) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    assert!(b.init(w.cast_unsigned(), h.cast_unsigned(), BufferColorType::new(t, bpp)));
    b
}

fn surface_len(b: &PixelBuffer) -> usize {
    b.get_color_surface_stride().wrap::<usize>() * b.height() as usize
}

fn bytes_of(bpp: u32) -> usize {
    if bpp == 12 { 1 } else { bpp as usize / 8 }
}

/// `key_at` of `drv_rzdraw.c`: the value `DrawFloodFill` compares.
fn key_at(s: &[u8], stride: usize, bpp: u32, x: i32, y: i32) -> u32 {
    let o = y.wrap::<usize>() * stride + x.wrap::<usize>() * bytes_of(bpp);
    match bpp {
        8 => u32::from(s[o]),
        16 => u32::from(s[o]) | u32::from(s[o + 1]) << 8,
        24 | 32 => u32::from(s[o]) | u32::from(s[o + 1]) << 8 | u32::from(s[o + 2]) << 16,
        _ => 0,
    }
}

fn set_key(s: &mut [u8], stride: usize, bpp: u32, x: i32, y: i32, v: u32) {
    let o = y.wrap::<usize>() * stride + x.wrap::<usize>() * bytes_of(bpp);
    for k in 0..bytes_of(bpp).min(3) {
        s[o + k] = (v >> (8 * k)).trunc::<u8>();
    }
}

/// The fill rewrites the 4-connected region of the seed's value. Seed
/// (0, 0) only repaints its run along row 0. Some 32-bit colours differ
/// from the seed's value only in the top byte, which is not compared: the
/// fill must still end, with the region rewritten.
#[test]
fn flood_fill_fills_the_seed_region() {
    let mut g = Lcg(4242);
    for &(t, bpp) in &[(2u32, 8u32), (5, 16), (8, 24), (9, 32)] {
        let bytes = bpp as usize / 8;
        let put = |s: &mut [u8], stride: usize, x: i32, y: i32, v: u32| {
            let o = y.wrap::<usize>() * stride + x.wrap::<usize>() * bytes;
            s[o..o + bytes].copy_from_slice(&v.to_le_bytes()[..bytes]);
        };
        for _ in 0..300 {
            let w = 1 + g.rnd(50);
            let hh = 1 + g.rnd(50);
            let b = new_buffer(w, hh, t, bpp);
            let stride = b.get_color_surface_stride().wrap::<usize>();
            let mut s = vec![0u8; surface_len(&b)];
            let levels = 2 + g.rnd(2).cast_unsigned();
            for y in 0..hh {
                for x in 0..w {
                    set_key(&mut s, stride, bpp, x, y, g.rnd(levels.cast_signed()).cast_unsigned() * 0x010101);
                }
            }
            b.write_surface_bytes(&s);
            let (sx, sy) = if g.rnd(8) == 0 { (0, 0) } else { (g.rnd(w), g.rnd(hh)) };
            let old = key_at(&s, stride, bpp, sx, sy);
            let color = if bpp == 32 && g.rnd(3) == 0 {
                old | 0x5a00_0000
            } else {
                0x00ab_cdef
                    & if bpp == 8 {
                        0xff
                    } else if bpp == 16 {
                        0xffff
                    } else {
                        0xff_ffff
                    }
            };
            let mut want = s.clone();
            if (sx, sy) == (0, 0) {
                let mut x = 0;
                while x < w && key_at(&s, stride, bpp, x, 0) == old {
                    put(&mut want, stride, x, 0, color);
                    x += 1;
                }
            } else {
                let mut seen = vec![false; (w * hh).wrap::<usize>()];
                let mut queue = VecDeque::from([(sx, sy)]);
                seen[(sy * w + sx).wrap::<usize>()] = true;
                while let Some((x, y)) = queue.pop_front() {
                    put(&mut want, stride, x, y, color);
                    for (nx, ny) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                        if nx >= 0
                            && ny >= 0
                            && nx < w
                            && ny < hh
                            && !seen[(ny * w + nx).wrap::<usize>()]
                            && key_at(&s, stride, bpp, nx, ny) == old
                        {
                            seen[(ny * w + nx).wrap::<usize>()] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }
            assert!(draw_flood_fill(b.as_ref(), sx, sy, color));
            assert_eq!(b.surface_bytes(), want, "{t}/{bpp} {w}x{hh} seed ({sx}, {sy}) color {color:08x}");
        }
    }
}
