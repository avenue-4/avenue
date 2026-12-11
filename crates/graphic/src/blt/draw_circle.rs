//! Falls back to [`fill_ellipse`] when the ring would have no hole.
//! Writes 16-bit values straight into the color surface, with a row length of the stride divided by two values, whatever the buffer's format: on 32-bit buffers this fills the first half of each row's bytes, on 8-bit buffers it spills into following rows. Writes outside the surface are dropped.
//! The circle is inscribed in the square (left, top) to (right, top + right - left); `bottom` is not read. Center `cx = (left + right) / 2` (truncating toward zero), radius `r = (right - left) / 2`, `cy = top + r`.
//! A thickness of one is a midpoint circle; a thicker ring is drawn as spans between the midpoint circles of radius `r` and `r - thickness` (see [`draw_draw_circle`]).

use crate::blt::buffer_extra::fill_ellipse;
use crate::blt::surf::Surf;
use crate::buffer::BufferInterface;
use framework::cast::*;

/// Entries of the table of outer-circle columns (a local array of 8192
/// {x, x * pitch} pairs in the original, indexed by row offset).
const TABLE_SIZE: usize = 8192;

/// Where `DrawDrawCircle` writes: the 16-bit grid it lays over the color
/// surface, the clipping bounds (Width and Height) and the value.
struct Grid {
    surf: Surf,
    /// `GetColorSurfaceStride()` >> 1, in 16-bit values.
    pitch: i64,
    width: i32,
    height: i32,
    color: u16,
}

impl Grid {
    fn in_x(&self, x: i32) -> bool {
        x >= 0 && x < self.width
    }

    fn in_y(&self, y: i32) -> bool {
        y >= 0 && y < self.height
    }

    /// One value at `2 * (pitch * y + x)` bytes into the surface. Column
    /// `width` is written by some spans: that is the row padding, or the
    /// first value of the next row.
    fn put(&self, x: i32, y: i32) {
        let off = 2 * (self.pitch * i64::from(y) + i64::from(x));
        let _ = self.surf.w16(off, self.color);
    }

    fn row(&self, y: i32, x0: i32, x1: i32) {
        for x in x0..=x1 {
            self.put(x, y);
        }
    }

    fn column(&self, x: i32, y0: i32, y1: i32) {
        for y in y0..=y1 {
            self.put(x, y);
        }
    }

    /// The clipped horizontal span (row `y`, columns `l..=r`) of most call
    /// sites. Both ends inside: the span (if `l <= r`). Only `l` inside:
    /// `l` up to and including column `width` (one past the row). Only `r`
    /// inside: 0 to `r`. Neither end inside: nothing, even when the span
    /// covers the whole row.
    fn h_span(&self, y: i32, l: i32, r: i32) {
        if !self.in_y(y) {
            return;
        }
        match (self.in_x(l), self.in_x(r)) {
            (true, true) => {
                if l <= r {
                    self.row(y, l, r);
                }
            }
            (true, false) => self.row(y, l, self.width),
            (false, true) => self.row(y, 0, r),
            (false, false) => {}
        }
    }

    /// The clipped vertical span (column `x`, rows `t..=b`): as
    /// [`Grid::h_span`], but a bottom end outside stops at the last row
    /// (height - 1), and the column must be inside.
    fn v_span(&self, x: i32, t: i32, b: i32) {
        if !self.in_x(x) {
            return;
        }
        match (self.in_y(t), self.in_y(b)) {
            (true, true) => {
                if t <= b {
                    self.column(x, t, b);
                }
            }
            (true, false) => self.column(x, t, self.height - 1),
            (false, true) => self.column(x, 0, b),
            (false, false) => {}
        }
    }

    /// The span below the center between the two circles, right part, of
    /// the phase with table lookups: drawn from `right` down to `left`.
    /// Only `left` inside: the original loops from column 0 down to `left`
    /// instead of from `width`, so it writes column 0 when `left` is 0 and
    /// nothing otherwise. The other cases are those of [`Grid::h_span`].
    fn h_span_from_zero(&self, y: i32, right: i32, left: i32) {
        if !self.in_y(y) {
            return;
        }
        if self.in_x(right) {
            if self.in_x(left) {
                if left <= right {
                    self.row(y, left, right);
                }
            } else {
                self.row(y, 0, right);
            }
        } else if self.in_x(left) && left <= 0 {
            self.put(0, y);
        }
    }

    /// The two spans below the center of the last phase, drawn from
    /// `first` down to `second`: both bounds of the clipped cases are
    /// swapped in the original. Only `first` inside: from `first` down to
    /// column `width`, so nothing. Only `second` inside: from 0 down to
    /// `second`, so column 0 when `second` is 0. Both inside: the span.
    fn h_span_swapped_bounds(&self, y: i32, first: i32, second: i32) {
        if !self.in_y(y) {
            return;
        }
        if self.in_x(first) {
            if self.in_x(second) && second <= first {
                self.row(y, second, first);
            }
        } else if self.in_x(second) && second <= 0 {
            self.put(0, y);
        }
    }
}

/// The midpoint (Bresenham) circle state the loops step: decision value,
/// its east and south-east increments, and the current row offset.
struct Midpoint {
    d: i32,
    de: i32,
    dse: i32,
    y: i32,
}

impl Midpoint {
    fn new(radius: i32) -> Midpoint {
        Midpoint { d: 1 - radius, de: 3, dse: 5 - 2 * radius, y: radius }
    }

    /// One step to the next column: true when the row offset went down
    /// (a south-east step). `y` is the new row offset.
    fn step(&mut self) -> bool {
        if self.d < 0 {
            self.d += self.de;
            self.de += 2;
            self.dse += 2;
            false
        } else {
            self.d += self.dse;
            self.de += 2;
            self.dse += 4;
            self.y -= 1;
            true
        }
    }
}

/// DrawDrawCircle(BufferInterface*, int left, int top, int right, int bottom,
/// unsigned int color, unsigned int thickness): a circle of the low 16
/// bits of `color` (see the module documentation for the geometry and the
/// writes).
///
/// When half the width (`(right - left) >> 1` as unsigned) is at most
/// `thickness`, the disk is [`fill_ellipse`] of (left, top, right,
/// top + right - left), and true; this comes before any other check.
/// Otherwise false when `right < left`, when `left`, `right`, `top` or
/// `top + right - left` is outside -4096..=4096, or when `thickness` is 0.
/// Then true.
///
/// The four points at the ends of the axes are always drawn. A thickness
/// of 1 adds the other points of the midpoint circle, each clipped to the
/// buffer. A thicker ring of outer radius `r` and inner radius
/// `ri = r - thickness` is filled with spans in four phases, every span
/// reflected into the eight octants:
///
/// * while the outer circle's row offset is above `ri`, at each step down
///   whole rows and columns at that offset, as wide as the current column;
/// * if the outer circle meets the diagonal first and `ri` is at most the
///   last column, the square rings of half-size column - 1 down to `ri`;
/// * otherwise the outer circle's remaining steps go into a table (first
///   column of every row offset), and while the inner circle is above the
///   outer circle's diagonal its steps down fill from the inner circle to
///   the table's column;
/// * the rest of the inner circle fills from the inner circle to the
///   diagonal.
///
/// Spans are clipped by their ends, as the original's pointer loops do:
/// with both ends inside the buffer the span is drawn; with only the first
/// end inside, a row goes on to column `width` (one past the row: the
/// padding, or column 0 of the next row) and a column stops at the last
/// row; with only the last end inside, it starts at column or row 0; with
/// neither end inside nothing is drawn, even across the whole buffer. Three
/// spans below the center have wrong bounds in the original: in the table
/// phase the right part, with only its left end inside, writes column 0
/// when that end is 0 and nothing otherwise; in the last phase both parts
/// do the same, and with only their right end inside they draw nothing.
/// So the ring can come out with stray values at the left edge of the
/// following rows and gaps where it is cut by the left side.
pub fn draw_draw_circle(
    buffer: &dyn BufferInterface,
    left: i32,
    top: i32,
    right: i32,
    _bottom: i32,
    color: u32,
    thickness: u32,
) -> bool {
    let size = right.wrapping_sub(left);
    let bottom = top.wrapping_sub(left).wrapping_add(right);
    let width = buffer.width().cast_signed();
    let height = buffer.height().cast_signed();
    if (size.cast_unsigned() >> 1) <= thickness {
        fill_ellipse(buffer, left, top, right, bottom, color);
        return true;
    }
    let out_of_range = |v: i32| v.wrapping_add(0x1000).cast_unsigned() > 0x2000;
    if right < left
        || out_of_range(bottom)
        || out_of_range(right)
        || out_of_range(top)
        || out_of_range(left)
        || thickness == 0
    {
        return false;
    }
    let cx = i32::midpoint(left, right);
    let r = size / 2;
    let cy = r + top;
    let g = Grid {
        pitch: i64::from(buffer.get_color_surface_stride().cast_unsigned() >> 1),
        surf: Surf::of(buffer),
        width,
        height,
        color: color.trunc::<u16>(),
    };

    if g.in_x(cx + r) && g.in_y(cy) {
        g.put(cx + r, cy);
    }
    if g.in_x(cx - r) && g.in_y(cy) {
        g.put(cx - r, cy);
    }
    if g.in_x(cx) && g.in_y(top) {
        g.put(cx, top);
    }
    if g.in_x(cx) && g.in_y(cy + r) {
        g.put(cx, cy + r);
    }

    let mut outer = Midpoint::new(r);
    if thickness == 1 {
        if size < 2 {
            return true;
        }
        let mut x = 1;
        loop {
            outer.step();
            let y = outer.y;
            for (px, py) in [
                (cx - x, cy - y),
                (cx + x, cy - y),
                (cx + y, cy - x),
                (cx + y, cy + x),
                (cx + x, cy + y),
                (cx - x, cy + y),
                (cx - y, cy + x),
                (cx - y, cy - x),
            ] {
                if g.in_x(px) && g.in_y(py) {
                    g.put(px, py);
                }
            }
            if x >= y {
                return true;
            }
            x += 1;
        }
    }

    let ri = r - thickness.cast_signed();
    let mut inner = Midpoint::new(ri);
    let mut xi = 0;

    // Whole rows and columns while the outer circle is above the inner
    // radius (r > ri, so at least one step).
    let mut x = 1;
    loop {
        if x >= outer.y {
            // The outer circle reached its diagonal first.
            if ri < x {
                let mut k = x - 1;
                loop {
                    g.h_span(cy - k, cx - k, cx + k);
                    g.v_span(cx + k, cy - k, cy + k);
                    g.h_span(cy + k, cx - k, cx + k);
                    g.v_span(cx - k, cy - k, cy + k);
                    if k <= ri {
                        break;
                    }
                    k -= 1;
                }
            }
            to_diagonal(&g, cx, cy, &mut inner, xi);
            return true;
        }
        if outer.step() {
            let y = outer.y;
            g.h_span(cy - y, cx - x, cx + x);
            g.v_span(cx + y, cy - x, cy + x);
            g.h_span(cy + y, cx - x, cx + x);
            g.v_span(cx - y, cy - x, cy + x);
        }
        if outer.y <= ri {
            break;
        }
        x += 1;
    }

    // The rest of the outer octant: first column of each row offset.
    let mut table = vec![0i32; TABLE_SIZE];
    let mut xo = x + 1;
    while outer.y > xo {
        if outer.step() {
            table[outer.y.wrap::<usize>()] = xo;
        }
        xo += 1;
    }

    // Inner circle above the outer diagonal: from the inner circle to the
    // outer one.
    if ri > xo {
        loop {
            let x1 = xi + 1;
            if inner.step() {
                let y = inner.y;
                let xt = table[y.wrap::<usize>()];
                g.h_span(cy - y, cx - xt, cx - x1);
                g.h_span(cy - y, cx + x1, cx + xt);
                g.v_span(cx + y, cy - xt, cy - x1);
                g.v_span(cx + y, cy + x1, cy + xt);
                g.h_span_from_zero(cy + y, cx + xt, cx + x1);
                g.h_span(cy + y, cx - xt, cx - x1);
                g.v_span(cx - y, cy + x1, cy + xt);
                g.v_span(cx - y, cy - xt, cy - x1);
            }
            xi = x1;
            if inner.y <= xo {
                break;
            }
        }
    }
    to_diagonal(&g, cx, cy, &mut inner, xi);
    true
}

/// The last phase of the thick ring: the inner circle from column `xi` on,
/// each step down filling from the inner circle to the diagonal, until the
/// column passes the row offset.
fn to_diagonal(g: &Grid, cx: i32, cy: i32, inner: &mut Midpoint, mut xi: i32) {
    if inner.y < xi {
        return;
    }
    loop {
        let x1 = xi + 1;
        if inner.step() {
            let y = inner.y;
            g.h_span(cy - y, cx - y, cx - x1);
            g.h_span(cy - y, cx + x1, cx + y);
            g.v_span(cx + y, cy - y, cy - x1);
            g.v_span(cx + y, cy + x1, cy + y);
            g.h_span_swapped_bounds(cy + y, cx + y, cx + x1);
            g.h_span_swapped_bounds(cy + y, cx - x1, cx - y);
            g.v_span(cx - y, cy + x1, cy + y);
            g.v_span(cx - y, cy - y, cy - x1);
        }
        if xi >= inner.y {
            return;
        }
        xi = x1;
    }
}
