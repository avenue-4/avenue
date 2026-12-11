//! A polygon or ellipse stored as a list of horizontal spans, `std::vector<std::pair<int, std::pair<short, short>>>` (row, first column, end column).

use crate::buffer::BufferInterface;
use crate::draw::x86::{cvttsd2si, cvttsd2si64, cvttss2si};
use framework::cast::*;

/// One element of the list: row `y`, columns `x0..x1` (end exclusive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub y: i32,
    pub x0: i16,
    pub x1: i16,
}

/// SpanList.
#[derive(Clone, Debug, Default)]
pub struct SpanList {
    pub spans: Vec<Span>,
}

/// sPolygonPoint: a vertex moved to pixel centers (-0.5) and the first row
/// whose center is at or below it (`ceilf(y)`).
#[derive(Clone, Copy, Debug, Default)]
struct PolygonPoint {
    x: f32,
    y: f32,
    row: i32,
}

/// Fixed-point (16.16) x of an edge at row `row`, rounded up to the next
/// pixel center: `floor(x * 65536 + 0.5) + 0xFFFF`. The conversion is the
/// 64-bit `cvttsd2si` of the original; only the low 32 bits are used.
fn edge_x(row: i32, from: PolygonPoint, slope: f32) -> i64 {
    let x = ((f64::from(row) - f64::from(from.y)) * f64::from(slope) + f64::from(from.x)) * 65536.0 + 0.5;
    cvttsd2si64(x.floor()).wrapping_add(0xFFFF)
}

/// The per-row step of an edge in 16.16 fixed point.
fn edge_step(slope: f32) -> i64 {
    cvttsd2si64((f64::from(slope) * 65536.0 + 0.5).floor())
}

impl SpanList {
    pub fn new() -> Self {
        Self::default()
    }

    /// SetPolygonSimple(const float*, int count): a polygon that every
    /// horizontal line crosses at most twice. The vertices are rotated so
    /// the topmost one (the first of equal ones) comes first, then
    /// `RasterizeSimplePolygon` walks both sides down from it.
    pub fn set_polygon_simple(&mut self, points: &[f32], count: i32) {
        self.spans.clear();
        if count < 3 {
            return;
        }
        let n = count.wrap::<usize>();
        let mut top = 0usize;
        for i in 1..n {
            if points[top * 2 + 1] > points[i * 2 + 1] {
                top = i;
            }
        }
        let mut pts = vec![PolygonPoint::default(); n];
        let mut j = top;
        for p in &mut pts {
            p.x = points[j * 2] + -0.5;
            p.y = points[j * 2 + 1] + -0.5;
            p.row = cvttss2si(p.y.ceil());
            j += 1;
            if j >= n {
                j = 0;
            }
        }
        self.rasterize_simple_polygon(&pts, count);
    }

    /// RasterizeSimplePolygon(sPolygonPoint*, int): the left edge walks the
    /// vertices forward, the right edge backward, one span per row from
    /// the top vertex's row until either side runs out of vertices. Spans
    /// are pushed even when they are empty or reversed; callers clip them.
    fn rasterize_simple_polygon(&mut self, pts: &[PolygonPoint], count: i32) {
        let mut y = pts[0].row;
        let mut left_end = pts[0].row;
        let mut right_end = pts[0].row;
        let mut left_next: i32 = 1;
        let mut left: i32 = 0;
        let mut right: i32 = count - 1;
        let mut right_from: i32 = 0;
        let (mut lx, mut lstep, mut rx, mut rstep) = (0i64, 0i64, 0i64, 0i64);
        loop {
            if left_end == y {
                if left_next >= count {
                    return;
                }
                // The last vertex not below the current end starts the edge,
                // the first one below it ends it.
                let mut cand = left_next;
                loop {
                    if pts[cand.wrap::<usize>()].row > left_end {
                        break;
                    }
                    left = cand;
                    cand += 1;
                    if cand >= count {
                        return;
                    }
                }
                let (from, to) = (pts[left.wrap::<usize>()], pts[cand.wrap::<usize>()]);
                let slope = (to.x - from.x) / (to.y - from.y);
                lx = edge_x(left_end, from, slope);
                lstep = edge_step(slope);
                left_next = cand + 1;
                left_end = to.row;
                left = cand;
            }
            if right_end == y {
                let mut cand = right;
                if pts[cand.wrap::<usize>()].row <= right_end {
                    // Walk back over vertices on the current row; one above
                    // it means the polygon is done (or not simple).
                    loop {
                        if pts[cand.wrap::<usize>()].row < right_end {
                            return;
                        }
                        cand -= 1;
                        // The original reads before the array here; that
                        // cannot happen for vertices the left walk accepted.
                        if cand < 0 {
                            return;
                        }
                        if pts[cand.wrap::<usize>()].row > right_end {
                            break;
                        }
                    }
                    right_from = cand + 1;
                    right = cand;
                }
                let (from, to) = (pts[right_from.wrap::<usize>()], pts[cand.wrap::<usize>()]);
                let slope = (to.x - from.x) / (to.y - from.y);
                rx = edge_x(right_end, from, slope);
                rstep = edge_step(slope);
                right_from = right;
                right -= 1;
                right_end = to.row;
            }
            self.spans.push(Span {
                y,
                x0: (((lx.trunc::<u32>()) >> 16) as u16).cast_signed(),
                x1: (((rx.trunc::<u32>()) >> 16) as u16).cast_signed(),
            });
            lx = lx.wrapping_add(lstep);
            rx = rx.wrapping_add(rstep);
            y = y.wrapping_add(1);
        }
    }

    /// SetEllipse(float left, float top, float right, float bottom): rows
    /// whose centers are inside the ellipse, computed in double precision;
    /// empty rows are left out.
    pub fn set_ellipse(&mut self, left: f32, top: f32, right: f32, bottom: f32) {
        let y0 = cvttss2si((top + -0.5).ceil());
        let y1 = cvttss2si((-0.5 + bottom).ceil());
        self.spans.clear();
        if y0 > y1 {
            return;
        }
        let cx = f64::from(left + right) * 0.5 + -0.5;
        let cy = f64::from(top + bottom) * 0.5 + -0.5;
        let h = bottom - top;
        let r2 = f64::from(h) * f64::from(h) * 0.25;
        let k = f64::from((right - left) / h);
        let mut y = y0;
        loop {
            let dy = f64::from(y) - cy;
            let d = r2 - dy * dy;
            if d > 0.0 {
                let s = d.sqrt() * k;
                let x0 = cvttsd2si((cx - s).ceil());
                let x1 = cvttsd2si((s + cx).ceil());
                if x1 > x0 {
                    self.spans.push(Span { y, x0: x0.trunc::<i16>(), x1: x1.trunc::<i16>() });
                }
            }
            let more = y < y1;
            y = y.wrapping_add(1);
            if !more {
                break;
            }
        }
    }

    /// Draw(BufferInterface*, unsigned int color): fills the spans with
    /// `Fill(color, l, t, r, b, NULL)`, clipped to the buffer area, between
    /// Lock(0x8001) and Unlock(0x8001). Spans above the area are skipped
    /// before locking; the first span below it ends the drawing.
    pub fn draw(&self, buffer: &dyn BufferInterface, color: u32) {
        let area = buffer.get_buffer_area();
        let n = self.spans.len();
        let mut i = 0;
        while i < n && self.spans[i].y < area.top {
            i += 1;
        }
        if !buffer.lock(0x8001) {
            return;
        }
        while i < n {
            let s = self.spans[i];
            if s.y >= area.bottom {
                break;
            }
            let (x0, x1) = (i32::from(s.x0), i32::from(s.x1));
            let l = if area.left >= x0 { area.left } else { x0 };
            let r = if area.right <= x1 { area.right } else { x1 };
            if r > l {
                buffer.fill_ltrb(color, l, s.y, r, s.y.wrapping_add(1), None);
            }
            i += 1;
        }
        buffer.unlock(0x8001);
    }
}
