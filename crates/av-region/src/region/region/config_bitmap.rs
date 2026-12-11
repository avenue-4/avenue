//! Reads the city locations a region's `config.bmp` describes: one pixel per region unit.
//!
//! The original game reads a pixel with exactly one channel at 255 as the top-left corner of a square city (red
//! 1×1, green 2×2, blue 4×4 units) and skips every other colour. That is all this scan does while the city size
//! limit is the original's ([`region_units_limit`]: 4 region units a side).
//!
//! This exists only in Avenue: past that limit (the `max_region_units` rule), two
//! more encodings place a giant city, each up to the limit a side. Both use pixels that never
//! have exactly one channel at 255, so the original game, and the region with no such rule, skip them:
//!
//! * the classic 8×8 block: all 64 pixels white (all three channels at 255);
//! * a block of any other size, up to [`ENGINE_MAX_REGION_UNITS`] a side:
//!   - the top-left pixel is the anchor, magenta `(255, f, 255)`, where `f` holds [`ANCHOR_ENDS_ROW`] when the
//!     block is one unit wide and [`ANCHOR_ENDS_COLUMN`] when it is one unit tall;
//!   - the last pixel of the top row is [`ROW_END`], the last pixel of the left column is [`COLUMN_END`], and
//!     every other pixel is [`BODY`].
//!
//!   The scan finds the anchor, walks right to the row end for the width and down to the column end for the
//!   height. The walk never leaves the block, so two giant cities side by side never run into each other.

use framework::cast::*;
use framework::city_limits::{ENGINE_MAX_REGION_UNITS, ORIGINAL_MAX_REGION_UNITS, active_max_region_units};

/// An RGB colour.
pub type Rgb = (u8, u8, u8);

/// Every pixel of the classic 8×8 giant city.
pub const WHITE: Rgb = (255, 255, 255);
/// The top-left pixel of a giant city of any other size, before its flags.
pub const ANCHOR: Rgb = (255, 0, 255);
/// Anchor flag (green channel): the block is one unit wide, so the anchor also ends the top row.
pub const ANCHOR_ENDS_ROW: u8 = 0x40;
/// Anchor flag (green channel): the block is one unit tall, so the anchor also ends the left column.
pub const ANCHOR_ENDS_COLUMN: u8 = 0x80;
/// The last pixel of a giant city's top row.
pub const ROW_END: Rgb = (0, 255, 255);
/// The last pixel of a giant city's left column.
pub const COLUMN_END: Rgb = (128, 255, 255);
/// Every other pixel of a giant city.
pub const BODY: Rgb = (255, 255, 0);

/// Region units a side of the classic giant city, the white block.
const CLASSIC_UNITS: i32 = 8;

/// The decoder hint the game reads `config.bmp` with: the file extension first, then the content.
const DECODER_HINT_EXTENSION_THEN_PROBE: u32 = 50;

/// Where one city sits in a `config.bmp`, in region units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CityLocation {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl CityLocation {
    /// Whether the original game has a city of this size: a square of 1, 2 or 4 units.
    #[must_use]
    pub const fn is_vanilla(&self) -> bool {
        self.width == self.height && matches!(self.width, 1 | 2 | 4)
    }

    /// The size class the region's location list stores: `log2` of the side for the squares of 1, 2, 4 and 8
    /// units, and for any other block the class of the largest such square that fits inside it at its corner.
    /// A reader that only knows size classes therefore never reaches past the block.
    #[must_use]
    pub const fn size_class(&self) -> i32 {
        let side = if self.width < self.height { self.width } else { self.height };
        if side < 1 { 0 } else { side.ilog2().cast_signed() }
    }
}

/// Whether `c` is a giant city's anchor: magenta, with only the two end flags allowed in the green channel.
fn is_anchor(c: Rgb) -> bool {
    c.0 == ANCHOR.0 && c.2 == ANCHOR.2 && c.1 & !(ANCHOR_ENDS_ROW | ANCHOR_ENDS_COLUMN) == 0
}

/// The size of the giant block whose top-left pixel is `(x, y)` with colour `c` in a `w` × `h` bitmap, or `None`
/// when the pixel does not start a giant block. A walk that meets any colour other than [`BODY`] before its end
/// pixel, leaves the bitmap, or hits a pixel that cannot be read starts no block.
fn giant_block_at(
    c: Rgb,
    (x, y): (i32, i32),
    (w, h): (i32, i32),
    pixel: &dyn Fn(u32, u32) -> Option<Rgb>,
) -> Option<(i32, i32)> {
    if c == WHITE {
        return Some((CLASSIC_UNITS, CLASSIC_UNITS));
    }
    if !is_anchor(c) {
        return None;
    }
    let walk = |ends_here: bool, (sx, sy): (i32, i32), end: Rgb| -> Option<i32> {
        if ends_here {
            return Some(1);
        }
        let (mut px, mut py, mut n) = (x + sx, y + sy, 2);
        while px < w && py < h {
            match pixel(px.cast_unsigned(), py.cast_unsigned())? {
                p if p == end => return Some(n),
                BODY => (px, py, n) = (px + sx, py + sy, n + 1),
                _ => return None,
            }
        }
        None
    };
    let width = walk(c.1 & ANCHOR_ENDS_ROW != 0, (1, 0), ROW_END)?;
    let height = walk(c.1 & ANCHOR_ENDS_COLUMN != 0, (0, 1), COLUMN_END)?;
    Some((width, height))
}

/// The most region units a side a city of the region reads with: the `max_region_units` rule in force; the
/// original's 4 with none.
#[must_use]
pub fn region_units_limit() -> u32 {
    active_max_region_units()
}

/// Scans a `w` × `h` bitmap row by row with a used-pixel map, the way the region reads its `config.bmp`.
///
/// An unused pixel whose RGB has exactly one channel at 255 (red 1, green 2, blue 4) and whose square fits in the
/// bitmap claims that square. With `giant` on, a white pixel claims the classic 8×8 block and an anchor claims the
/// rectangle its row and column ends close (see the module documentation), each only when it fits in the bitmap.
///
/// `pixel` gives the colour of a pixel, or `None` when it cannot be converted: the previous pixel's colour is then
/// reused, as in the original (whose first pixel would read uninitialised bytes; black here).
pub fn scan_city_locations(w: i64, h: i64, giant: bool, pixel: &dyn Fn(u32, u32) -> Option<Rgb>) -> Vec<CityLocation> {
    let max_units = if giant { ENGINE_MAX_REGION_UNITS } else { ORIGINAL_MAX_REGION_UNITS };
    scan_city_locations_up_to(w, h, max_units, pixel)
}

/// [`scan_city_locations`] with the city size limit given in region units a side: past the original's 4 the giant
/// encodings are read, each block only up to `max_units` a side.
pub fn scan_city_locations_up_to(
    w: i64,
    h: i64,
    max_units: u32,
    pixel: &dyn Fn(u32, u32) -> Option<Rgb>,
) -> Vec<CityLocation> {
    let giant = max_units > ORIGINAL_MAX_REGION_UNITS;
    let limit = max_units.min(ENGINE_MAX_REGION_UNITS).cast_signed();
    let (wi, hi) = (w.trunc::<i32>(), h.trunc::<i32>());
    let mut used = vec![false; wi.wrapping_mul(hi).wrap::<usize>()];
    let mut out = Vec::new();
    let mut rgb: Rgb = (0, 0, 0);
    for y in 0..hi {
        let row = y.wrapping_mul(wi);
        for x in 0..wi {
            let cell = row.wrapping_add(x);
            if used[cell.wrap::<usize>()] {
                continue;
            }
            if let Some(v) = pixel(x.cast_unsigned(), y.cast_unsigned()) {
                rgb = v;
            }
            let block = if giant {
                giant_block_at(rgb, (x, y), (wi, hi), pixel).filter(|&(bw, bh)| bw <= limit && bh <= limit)
            } else {
                None
            };
            let (bw, bh) = match block {
                Some(size) => size,
                None => {
                    let (r, g, b) = rgb;
                    let s = (i32::from(r == 255) + i32::from(g == 255) * 2) | i32::from(b == 255) << 2;
                    if s == 0 || (s.wrapping_add(7) & s) != 0 {
                        continue;
                    }
                    (s, s)
                }
            };
            if i64::from(x) + i64::from(bw) > i64::from(wi) || i64::from(y) + i64::from(bh) > i64::from(hi) {
                continue;
            }
            for dy in 0..bh {
                let base = cell.wrapping_add(dy.wrapping_mul(wi));
                for dx in 0..bw {
                    used[base.wrapping_add(dx).wrap::<usize>()] = true;
                }
            }
            out.push(CityLocation { x, y, width: bw, height: bh });
        }
    }
    out
}

/// Decodes a `config.bmp` with the game's image decoder and scans it ([`scan_city_locations`]). `None` when the
/// bytes are not an image the decoder reads.
#[must_use]
pub fn read_city_locations(bmp: &[u8], giant: bool) -> Option<Vec<CityLocation>> {
    let img = av_image::decode(bmp, DECODER_HINT_EXTENSION_THEN_PROBE, Some("config.bmp"), 0)?;
    let (w, h) = (img.info.width, img.info.height);
    if w <= 0 || h <= 0 {
        return Some(Vec::new());
    }
    let bytes_per_pixel = match img.info.bpp {
        8 => 1,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let (wu, pixels, palette) = (w.cast_unsigned() as usize, &img.pixels, &img.info.palette);
    // Rows are top-down: 8 bits a pixel index the palette (0x00RRGGBB), 24 and 32 bits are B, G, R(, A).
    let pixel = |x: u32, y: u32| -> Option<Rgb> {
        let at = (y as usize * wu + x as usize) * bytes_per_pixel;
        if bytes_per_pixel == 1 {
            let c = *palette.get(usize::from(*pixels.get(at)?))?;
            return Some(((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>()));
        }
        let p = pixels.get(at..at + 3)?;
        Some((p[2], p[1], p[0]))
    };
    Some(scan_city_locations(i64::from(w), i64::from(h), giant, &pixel))
}
