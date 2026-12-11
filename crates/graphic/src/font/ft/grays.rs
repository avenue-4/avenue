//! The anti-aliasing rasterizer of `FreeType` 2.0.4 (src/smooth/ftgrays.c,
//! the `smooth` renderer), as compiled into the game.
//!
//! Build parameters read from the binary: `PIXEL_BITS` 8 (`sarl $0x8` in
//! _`render_line`), 16-byte cells, a render pool of `FT_RENDER_POOL_SIZE`
//! (32768) bytes, so 2048 cells and bands of `32768 >> 7` = 256 rows
//! (_`grays_raster_reset`), and 32-bit `long`: `TPos`, `p`, `dx` ... are
//! 32-bit (`TRaster.band_size` sits at 0x50c and _`render_line` divides with
//! `idivl`). The functions keep the C names; quirks of this version stay,
//! e.g. `render_cubic`'s `dy` mixes control1.x with control2.y, and the
//! "band shoot" counter can never move because its test is reversed.

use super::outline::{BBox, Outline, OutlineSink, Vector, decompose, err, flags};
use framework::cast::*;

const PIXEL_BITS: i32 = 8;
const ONE_PIXEL: i32 = 1 << PIXEL_BITS;
/// `FT_RENDER_POOL_SIZE` of the 2.0.4 configuration.
pub const RENDER_POOL_SIZE: usize = 32768;
const CELL_SIZE: usize = 16;
const MAX_GRAY_SPANS: usize = 32;

const fn trunc(x: i32) -> i32 {
    x >> PIXEL_BITS
}
const fn subpixels(x: i32) -> i32 {
    x << PIXEL_BITS
}
const fn upscale(x: i32) -> i32 {
    x << (PIXEL_BITS - 6)
}
const fn downscale(x: i32) -> i32 {
    x >> (PIXEL_BITS - 6)
}

#[derive(Clone, Copy, Default)]
struct Cell {
    x: i32,
    y: i32,
    cover: i32,
    area: i32,
}

/// `FT_Span`.
#[derive(Clone, Copy, Default)]
struct Span {
    x: i16,
    len: u16,
    coverage: u8,
}

/// The target of `grays_render_span`: an 8-bit coverage bitmap whose first
/// row is the top one (`FT_Bitmap` with a positive pitch).
pub struct GrayTarget<'a> {
    pub rows: i32,
    pub width: i32,
    pub pitch: i32,
    pub buffer: &'a mut [u8],
}

struct Raster<'a> {
    cells: Vec<Cell>,
    max_cells: usize,
    min_ex: i32,
    max_ex: i32,
    min_ey: i32,
    max_ey: i32,
    area: i32,
    cover: i32,
    invalid: bool,
    ex: i32,
    ey: i32,
    x: i32,
    y: i32,
    last_ey: i32,
    bez_stack: [Vector; 32 * 3 + 1],
    lev_stack: [i32; 32],
    outline_flags: u32,
    target: GrayTarget<'a>,
    clip_box: BBox,
    gray_spans: [Span; MAX_GRAY_SPANS],
    num_gray_spans: usize,
    span_y: i32,
    band_size: i32,
    band_shoot: i32,
    conic_level: i32,
    cubic_level: i32,
}

impl Raster<'_> {
    fn compute_cbox(&mut self, outline: &Outline) {
        let Some(first) = outline.points.first() else {
            self.min_ex = 0;
            self.max_ex = 0;
            self.min_ey = 0;
            self.max_ey = 0;
            return;
        };
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
        for v in &outline.points[1..] {
            if v.x < min_x {
                min_x = v.x;
            }
            if v.x > max_x {
                max_x = v.x;
            }
            if v.y < min_y {
                min_y = v.y;
            }
            if v.y > max_y {
                max_y = v.y;
            }
        }
        self.min_ex = min_x >> 6;
        self.min_ey = min_y >> 6;
        self.max_ex = max_x.wrapping_add(63) >> 6;
        self.max_ey = max_y.wrapping_add(63) >> 6;
    }

    /// `record_cell`: 1 when the cell pool is full.
    fn record_cell(&mut self) -> i32 {
        if !self.invalid && (self.area | self.cover) != 0 {
            if self.cells.len() >= self.max_cells {
                return 1;
            }
            self.cells.push(Cell {
                x: self.ex - self.min_ex,
                y: self.ey - self.min_ey,
                area: self.area,
                cover: self.cover,
            });
        }
        0
    }

    fn set_cell(&mut self, mut ex: i32, ey: i32) -> i32 {
        let mut record = false;
        let mut clean = true;
        let invalid = ey < self.min_ey || ey >= self.max_ey || ex >= self.max_ex;
        if !invalid {
            if ex < self.min_ex {
                ex = self.min_ex - 1;
            }
            if ex != self.ex || ey != self.ey {
                record = true;
            } else {
                clean = self.invalid;
            }
        }
        if (self.invalid != invalid || record) && self.record_cell() != 0 {
            return 1;
        }
        if clean {
            self.area = 0;
            self.cover = 0;
        }
        self.invalid = invalid;
        self.ex = ex;
        self.ey = ey;
        0
    }

    fn start_cell(&mut self, mut ex: i32, ey: i32) {
        if ex < self.min_ex {
            ex = self.min_ex - 1;
        }
        self.area = 0;
        self.cover = 0;
        self.ex = ex;
        self.ey = ey;
        self.last_ey = subpixels(ey);
        self.invalid = false;
        let _ = self.set_cell(ex, ey);
    }

    fn render_scanline(&mut self, ey: i32, x1: i32, mut y1: i32, x2: i32, y2: i32) -> i32 {
        let mut dx = x2.wrapping_sub(x1);
        let mut ex1 = trunc(x1);
        let ex2 = trunc(x2);
        let fx1 = x1 - subpixels(ex1);
        let fx2 = x2 - subpixels(ex2);
        if y1 == y2 {
            return self.set_cell(ex2, ey);
        }
        if ex1 == ex2 {
            let delta = y2 - y1;
            self.area = self.area.wrapping_add((fx1 + fx2).wrapping_mul(delta));
            self.cover = self.cover.wrapping_add(delta);
            return 0;
        }
        let mut p = (ONE_PIXEL - fx1).wrapping_mul(y2 - y1);
        let mut first = ONE_PIXEL;
        let mut incr = 1;
        if dx < 0 {
            p = fx1.wrapping_mul(y2 - y1);
            first = 0;
            incr = -1;
            dx = dx.wrapping_neg();
        }
        let mut delta = p / dx;
        let mut modulo = p % dx;
        if modulo < 0 {
            delta -= 1;
            modulo += dx;
        }
        self.area = self.area.wrapping_add((fx1 + first).wrapping_mul(delta));
        self.cover = self.cover.wrapping_add(delta);
        ex1 += incr;
        if self.set_cell(ex1, ey) != 0 {
            return 1;
        }
        y1 += delta;
        if ex1 != ex2 {
            let p = ONE_PIXEL.wrapping_mul(y2 - y1);
            let mut lift = p / dx;
            let mut rem = p % dx;
            if rem < 0 {
                lift -= 1;
                rem += dx;
            }
            modulo -= dx;
            while ex1 != ex2 {
                delta = lift;
                modulo += rem;
                if modulo >= 0 {
                    modulo -= dx;
                    delta += 1;
                }
                self.area = self.area.wrapping_add(ONE_PIXEL.wrapping_mul(delta));
                self.cover = self.cover.wrapping_add(delta);
                y1 += delta;
                ex1 += incr;
                if self.set_cell(ex1, ey) != 0 {
                    return 1;
                }
            }
        }
        let delta = y2 - y1;
        self.area = self.area.wrapping_add((fx2 + ONE_PIXEL - first).wrapping_mul(delta));
        self.cover = self.cover.wrapping_add(delta);
        0
    }

    fn render_line(&mut self, to_x: i32, to_y: i32) -> i32 {
        let mut ey1 = trunc(self.last_ey);
        let ey2 = trunc(to_y);
        let fy1 = self.y - self.last_ey;
        let fy2 = to_y - subpixels(ey2);
        let dx = to_x.wrapping_sub(self.x);
        let mut dy = to_y.wrapping_sub(self.y);
        let (min, max) = if ey1 > ey2 { (ey2, ey1) } else { (ey1, ey2) };
        if !(min >= self.max_ey || max < self.min_ey) {
            if ey1 == ey2 {
                if self.render_scanline(ey1, self.x, fy1, to_x, fy2) != 0 {
                    return 1;
                }
            } else {
                let mut p = (ONE_PIXEL - fy1).wrapping_mul(dx);
                let mut first = ONE_PIXEL;
                let mut incr = 1;
                if dy < 0 {
                    p = fy1.wrapping_mul(dx);
                    first = 0;
                    incr = -1;
                    dy = dy.wrapping_neg();
                }
                let mut delta = p / dy;
                let mut modulo = p % dy;
                if modulo < 0 {
                    delta -= 1;
                    modulo += dy;
                }
                let mut x = self.x.wrapping_add(delta);
                if self.render_scanline(ey1, self.x, fy1, x, first) != 0 {
                    return 1;
                }
                ey1 += incr;
                if self.set_cell(trunc(x), ey1) != 0 {
                    return 1;
                }
                if ey1 != ey2 {
                    let p = ONE_PIXEL.wrapping_mul(dx);
                    let mut lift = p / dy;
                    let mut rem = p % dy;
                    if rem < 0 {
                        lift -= 1;
                        rem += dy;
                    }
                    modulo -= dy;
                    while ey1 != ey2 {
                        delta = lift;
                        modulo += rem;
                        if modulo >= 0 {
                            modulo -= dy;
                            delta += 1;
                        }
                        let x2 = x.wrapping_add(delta);
                        if self.render_scanline(ey1, x, ONE_PIXEL - first, x2, first) != 0 {
                            return 1;
                        }
                        x = x2;
                        ey1 += incr;
                        if self.set_cell(trunc(x), ey1) != 0 {
                            return 1;
                        }
                    }
                }
                if self.render_scanline(ey1, x, ONE_PIXEL - first, to_x, fy2) != 0 {
                    return 1;
                }
            }
        }
        self.x = to_x;
        self.y = to_y;
        self.last_ey = subpixels(ey2);
        0
    }

    fn split_conic(base: &mut [Vector]) {
        base[4].x = base[2].x;
        let b = base[1].x;
        let a = i32::midpoint(base[2].x, b);
        base[3].x = a;
        let b = i32::midpoint(base[0].x, b);
        base[1].x = b;
        base[2].x = i32::midpoint(a, b);
        base[4].y = base[2].y;
        let b = base[1].y;
        let a = i32::midpoint(base[2].y, b);
        base[3].y = a;
        let b = i32::midpoint(base[0].y, b);
        base[1].y = b;
        base[2].y = i32::midpoint(a, b);
    }

    fn render_conic(&mut self, control: Vector, to: Vector) -> i32 {
        let mut dx = (downscale(self.x) + to.x - (control.x << 1)).wrapping_abs();
        let dy = (downscale(self.y) + to.y - (control.y << 1)).wrapping_abs();
        if dx < dy {
            dx = dy;
        }
        let mut level = 1;
        dx /= self.conic_level;
        while dx > 0 {
            dx >>= 2;
            level += 1;
        }
        if level <= 1 {
            let to_x = upscale(to.x);
            let to_y = upscale(to.y);
            let mid_x = (self.x + to_x + 2 * upscale(control.x)) / 4;
            let mid_y = (self.y + to_y + 2 * upscale(control.y)) / 4;
            return i32::from(self.render_line(mid_x, mid_y) != 0 || self.render_line(to_x, to_y) != 0);
        }
        let mut arc = 0usize;
        let mut top: isize = 0;
        self.lev_stack[0] = level;
        self.bez_stack[0] = Vector::new(upscale(to.x), upscale(to.y));
        self.bez_stack[1] = Vector::new(upscale(control.x), upscale(control.y));
        self.bez_stack[2] = Vector::new(self.x, self.y);
        while top >= 0 {
            let level = self.lev_stack[top.cast_unsigned()];
            let mut draw = level <= 1;
            if !draw {
                let a = &self.bez_stack[arc..arc + 3];
                let mut min = a[0].y;
                let mut max = a[0].y;
                for p in &a[1..] {
                    if p.y < min {
                        min = p.y;
                    }
                    if p.y > max {
                        max = p.y;
                    }
                }
                if trunc(min) >= self.max_ey || trunc(max) < 0 {
                    draw = true;
                } else {
                    Self::split_conic(&mut self.bez_stack[arc..arc + 5]);
                    arc += 2;
                    top += 1;
                    self.lev_stack[top.cast_unsigned()] = level - 1;
                    self.lev_stack[top.cast_unsigned() - 1] = level - 1;
                    continue;
                }
            }
            if draw {
                let to_x = self.bez_stack[arc].x;
                let to_y = self.bez_stack[arc].y;
                let mid_x = (self.x + to_x + 2 * self.bez_stack[arc + 1].x) / 4;
                let mid_y = (self.y + to_y + 2 * self.bez_stack[arc + 1].y) / 4;
                if self.render_line(mid_x, mid_y) != 0 || self.render_line(to_x, to_y) != 0 {
                    return 1;
                }
                top -= 1;
                arc = arc.wrapping_sub(2);
            }
        }
        0
    }

    fn split_cubic(base: &mut [Vector]) {
        base[6].x = base[3].x;
        let c = base[1].x;
        let d = base[2].x;
        let a = i32::midpoint(base[0].x, c);
        base[1].x = a;
        let b = i32::midpoint(base[3].x, d);
        base[5].x = b;
        let c = i32::midpoint(c, d);
        let a = i32::midpoint(a, c);
        base[2].x = a;
        let b = i32::midpoint(b, c);
        base[4].x = b;
        base[3].x = i32::midpoint(a, b);
        base[6].y = base[3].y;
        let c = base[1].y;
        let d = base[2].y;
        let a = i32::midpoint(base[0].y, c);
        base[1].y = a;
        let b = i32::midpoint(base[3].y, d);
        base[5].y = b;
        let c = i32::midpoint(c, d);
        let a = i32::midpoint(a, c);
        base[2].y = a;
        let b = i32::midpoint(b, c);
        base[4].y = b;
        base[3].y = i32::midpoint(a, b);
    }

    fn render_cubic(&mut self, control1: Vector, control2: Vector, to: Vector) -> i32 {
        let mut dx = (downscale(self.x) + to.x - (control1.x << 1)).wrapping_abs();
        let dy = (downscale(self.y) + to.y - (control1.y << 1)).wrapping_abs();
        if dx < dy {
            dx = dy;
        }
        let mut da = dx;
        let mut dx = (downscale(self.x) + to.x - 3 * (control1.x + control2.x)).wrapping_abs();
        // 2.0.4 typo kept: control1.x instead of control1.y.
        let dy = (downscale(self.y) + to.y - 3 * (control1.x + control2.y)).wrapping_abs();
        if dx < dy {
            dx = dy;
        }
        let mut db = dx;
        let mut level = 1;
        da /= self.cubic_level;
        db /= self.conic_level;
        while da > 0 || db > 0 {
            da >>= 2;
            db >>= 3;
            level += 1;
        }
        if level <= 1 {
            let to_x = upscale(to.x);
            let to_y = upscale(to.y);
            let mid_x = (self.x + to_x + 3 * upscale(control1.x + control2.x)) / 8;
            let mid_y = (self.y + to_y + 3 * upscale(control1.y + control2.y)) / 8;
            return i32::from(self.render_line(mid_x, mid_y) != 0 || self.render_line(to_x, to_y) != 0);
        }
        let mut arc = 0usize;
        self.bez_stack[0] = Vector::new(upscale(to.x), upscale(to.y));
        self.bez_stack[1] = Vector::new(upscale(control2.x), upscale(control2.y));
        self.bez_stack[2] = Vector::new(upscale(control1.x), upscale(control1.y));
        self.bez_stack[3] = Vector::new(self.x, self.y);
        let mut top: isize = 0;
        self.lev_stack[0] = level;
        while top >= 0 {
            let level = self.lev_stack[top.cast_unsigned()];
            let mut draw = level <= 1;
            if !draw {
                let a = &self.bez_stack[arc..arc + 4];
                let mut min = a[0].y;
                let mut max = a[0].y;
                for p in &a[1..] {
                    if p.y < min {
                        min = p.y;
                    }
                    if p.y > max {
                        max = p.y;
                    }
                }
                if trunc(min) >= self.max_ey || trunc(max) < 0 {
                    draw = true;
                } else {
                    Self::split_cubic(&mut self.bez_stack[arc..arc + 7]);
                    arc += 3;
                    top += 1;
                    self.lev_stack[top.cast_unsigned()] = level - 1;
                    self.lev_stack[top.cast_unsigned() - 1] = level - 1;
                    continue;
                }
            }
            if draw {
                let to_x = self.bez_stack[arc].x;
                let to_y = self.bez_stack[arc].y;
                let mid_x = (self.x + to_x + 3 * (self.bez_stack[arc + 1].x + self.bez_stack[arc + 2].x)) / 8;
                let mid_y = (self.y + to_y + 3 * (self.bez_stack[arc + 1].y + self.bez_stack[arc + 2].y)) / 8;
                if self.render_line(mid_x, mid_y) != 0 || self.render_line(to_x, to_y) != 0 {
                    return 1;
                }
                top -= 1;
                arc = arc.wrapping_sub(3);
            }
        }
        0
    }

    /// `grays_render_span`: one memset per span, rows counted from the
    /// bottom of the bitmap (y up).
    fn render_spans(&mut self) {
        let y = self.span_y;
        let t = &mut self.target;
        let mut row = -i64::from(y) * i64::from(t.pitch);
        if t.pitch >= 0 {
            row += i64::from(t.rows - 1) * i64::from(t.pitch);
        }
        for s in &self.gray_spans[..self.num_gray_spans] {
            if s.coverage != 0 {
                let start = row + i64::from(s.x);
                for i in 0..i64::from(s.len) {
                    let at = (start + i).wrap::<usize>();
                    t.buffer[at] = s.coverage;
                }
            }
        }
    }

    fn hline(&mut self, x: i32, y: i32, area: i32, acount: i32) {
        let mut coverage = area >> (PIXEL_BITS * 2 + 1 - 8);
        if self.outline_flags & flags::EVEN_ODD_FILL != 0 {
            if coverage < 0 {
                coverage = -coverage;
            }
            while coverage >= 512 {
                coverage -= 512;
            }
            if coverage > 256 {
                coverage = 512 - coverage;
            } else if coverage == 256 {
                coverage = 255;
            }
        } else {
            if coverage < 0 {
                coverage = -coverage;
            }
            if coverage >= 256 {
                coverage = 255;
            }
        }
        let y = y + self.min_ey;
        let x = x + self.min_ex;
        if coverage != 0 {
            let count = self.num_gray_spans;
            if count > 0 && self.span_y == y {
                let span = &mut self.gray_spans[count - 1];
                if i32::from(span.x) + i32::from(span.len) == x && i32::from(span.coverage) == coverage {
                    span.len = span.len.wrapping_add(acount.trunc::<u16>());
                    return;
                }
            }
            if self.span_y != y || count >= MAX_GRAY_SPANS {
                if count > 0 {
                    self.render_spans();
                }
                self.num_gray_spans = 0;
                self.span_y = y;
            }
            let span = &mut self.gray_spans[self.num_gray_spans];
            span.x = x.trunc::<i16>();
            span.len = acount.trunc::<u16>();
            span.coverage = coverage.trunc::<u8>();
            self.num_gray_spans += 1;
        }
    }

    fn sweep(&mut self) {
        if self.cells.is_empty() {
            return;
        }
        let mut cover: i32 = 0;
        self.span_y = -1;
        self.num_gray_spans = 0;
        let mut cur = 0usize;
        let limit = self.cells.len();
        loop {
            let start = self.cells[cur];
            let y = start.y;
            let mut x = start.x;
            let mut area = start.area;
            cover = cover.wrapping_add(start.cover);
            loop {
                cur += 1;
                if cur >= limit || self.cells[cur].y != start.y || self.cells[cur].x != start.x {
                    break;
                }
                area = area.wrapping_add(self.cells[cur].area);
                cover = cover.wrapping_add(self.cells[cur].cover);
            }
            if area != 0 && x >= 0 {
                self.hline(x, y, cover.wrapping_mul(ONE_PIXEL * 2).wrapping_sub(area), 1);
                x += 1;
            }
            if x < 0 {
                x = 0;
            }
            if cur < limit && start.y == self.cells[cur].y {
                if self.cells[cur].x > x {
                    let n = self.cells[cur].x - x;
                    self.hline(x, y, cover.wrapping_mul(ONE_PIXEL * 2), n);
                }
            } else {
                if cover != 0 && x < self.max_ex - self.min_ex {
                    self.hline(x, y, cover.wrapping_mul(ONE_PIXEL * 2), self.max_ex - x - self.min_ex);
                }
                cover = 0;
            }
            if cur >= limit {
                break;
            }
        }
        if self.num_gray_spans > 0 {
            self.render_spans();
        }
    }

    /// The cell order of `quick_sort`'s `LESS_THAN`: PACK(a) = (y << 16) + x
    /// in a 32-bit long. Cells with equal keys are summed by the sweep,
    /// so their relative order does not matter.
    fn sort_cells(&mut self) {
        self.cells.sort_unstable_by_key(|c| c.y.wrapping_shl(16).wrapping_add(c.x));
    }

    fn convert_glyph(&mut self, outline: &Outline) -> i32 {
        self.compute_cbox(outline);
        let clip = self.clip_box;
        if self.max_ex <= clip.x_min
            || self.min_ex >= clip.x_max
            || self.max_ey <= clip.y_min
            || self.min_ey >= clip.y_max
        {
            return 0;
        }
        if self.min_ex < clip.x_min {
            self.min_ex = clip.x_min;
        }
        if self.min_ey < clip.y_min {
            self.min_ey = clip.y_min;
        }
        if self.max_ex > clip.x_max {
            self.max_ex = clip.x_max;
        }
        if self.max_ey > clip.y_max {
            self.max_ey = clip.y_max;
        }
        self.conic_level = 32;
        self.cubic_level = 16;
        let mut level = 0;
        if self.max_ex > 24 || self.max_ey > 24 {
            level += 1;
        }
        if self.max_ex > 120 || self.max_ey > 120 {
            level += 1;
        }
        self.conic_level <<= level;
        self.cubic_level <<= level;

        let mut num_bands = (self.max_ey - self.min_ey) / self.band_size;
        if num_bands == 0 {
            num_bands = 1;
        }
        if num_bands >= 39 {
            num_bands = 39;
        }
        self.band_shoot = 0;
        let mut min = self.min_ey;
        let max_y = self.max_ey;
        let mut bands = [(0i32, 0i32); 40];
        for n in 0..num_bands {
            let mut max = min + self.band_size;
            if n == num_bands - 1 || max > max_y {
                max = max_y;
            }
            bands[0] = (min, max);
            let mut band: isize = 0;
            while band >= 0 {
                self.cells.clear();
                self.invalid = true;
                self.min_ey = bands[band.cast_unsigned()].0;
                self.max_ey = bands[band.cast_unsigned()].1;
                let mut sink = Sink { raster: self };
                let error = decompose(outline, &mut sink) != 0 || self.record_cell() != 0;
                if !error {
                    self.sort_cells();
                    self.sweep();
                    band -= 1;
                    continue;
                }
                let (bottom, top) = bands[band.cast_unsigned()];
                let middle = bottom + ((top - bottom) >> 1);
                if middle == bottom {
                    return 1;
                }
                if bottom - top >= self.band_size {
                    self.band_shoot += 1;
                }
                bands[band.cast_unsigned() + 1] = (bottom, middle);
                bands[band.cast_unsigned()] = (middle, top);
                band += 1;
            }
            min = max;
        }
        if self.band_shoot > 8 && self.band_size > 16 {
            self.band_size /= 2;
        }
        0
    }
}

/// The `FT_Outline_Funcs` of `grays_convert_glyph` (`Move_To` ... `Cubic_To`).
struct Sink<'r, 'a> {
    raster: &'r mut Raster<'a>,
}

impl OutlineSink for Sink<'_, '_> {
    fn move_to(&mut self, to: Vector) -> i32 {
        let r = &mut *self.raster;
        let _ = r.record_cell();
        let x = upscale(to.x);
        let y = upscale(to.y);
        r.start_cell(trunc(x), trunc(y));
        r.x = x;
        r.y = y;
        0
    }
    fn line_to(&mut self, to: Vector) -> i32 {
        self.raster.render_line(upscale(to.x), upscale(to.y))
    }
    fn conic_to(&mut self, control: Vector, to: Vector) -> i32 {
        self.raster.render_conic(control, to)
    }
    fn cubic_to(&mut self, control1: Vector, control2: Vector, to: Vector) -> i32 {
        self.raster.render_cubic(control1, control2, to)
    }
}

/// `grays_raster_render` with `ft_raster_flag_aa` into `target` (the only
/// way the smooth renderer calls it): 0 on success, -1 for a missing
/// target buffer, `FT_Err_Invalid_Outline` or 1 ("rotten glyph").
pub fn render(outline: &Outline, target: GrayTarget<'_>) -> i32 {
    if outline.points.is_empty() || outline.contours.is_empty() {
        return 0;
    }
    let last = i32::from(*outline.contours.last().unwrap());
    if outline.points.len().trunc::<i32>() != last + 1 {
        return err::INVALID_OUTLINE;
    }
    if target.buffer.is_empty() {
        return -1;
    }
    let clip_box = BBox { x_min: 0, y_min: 0, x_max: target.width, y_max: target.rows };
    let max_cells = RENDER_POOL_SIZE / CELL_SIZE;
    let mut ras = Raster {
        cells: Vec::with_capacity(max_cells),
        max_cells,
        min_ex: 0,
        max_ex: 0,
        min_ey: 0,
        max_ey: 0,
        area: 0,
        cover: 0,
        invalid: true,
        ex: 0,
        ey: 0,
        x: 0,
        y: 0,
        last_ey: 0,
        bez_stack: [Vector::default(); 32 * 3 + 1],
        lev_stack: [0; 32],
        outline_flags: outline.flags,
        target,
        clip_box,
        gray_spans: [Span::default(); MAX_GRAY_SPANS],
        num_gray_spans: 0,
        span_y: 0,
        band_size: (RENDER_POOL_SIZE >> 7).trunc::<i32>(),
        band_shoot: 0,
        conic_level: 0,
        cubic_level: 0,
    };
    ras.convert_glyph(outline)
}
