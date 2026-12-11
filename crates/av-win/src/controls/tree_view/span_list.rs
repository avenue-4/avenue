//! A span list and `DrawTriangle`, which build the two triangle images for the tree view's image list. Not part of `Window`; kept next to its only user.

use framework::math::Rect;

use crate::controls::value_support as vs;
use crate::draw::BufferInterface;

/// One span: `pair<int y, pair<short left, short right>>` (8 bytes), the
/// pixels `left..right` of row `y`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub y: i32,
    pub left: i16,
    pub right: i16,
}

/// sPolygonPoint (12 bytes): the vertex moved by -0.5 and its row,
/// `ceilf(y)`.
#[derive(Clone, Copy)]
struct PolygonPoint {
    x: f32,
    y: f32,
    iy: i32,
}

/// SpanList: a vector of spans.
#[derive(Clone, Debug, Default)]
pub struct SpanList {
    pub spans: Vec<Span>,
}

use framework::cast::*;
use framework::x86::cvttsd2si64;

/// `floor((v) * 65536.0 + 0.5)` in 64 bits (roundsd $9, cvttsd2si).
fn fixed(v: f64) -> i64 {
    cvttsd2si64((v * 65536.0 + 0.5).floor())
}

impl SpanList {
    /// Creates an empty span list.
    pub fn new() -> SpanList {
        SpanList { spans: Vec::new() }
    }

    /// Clears the spans; for three or more points, starts at the topmost vertex (the first with the smallest y), shifts every vertex by -0.5 and rasterises the polygon.
    pub fn set_polygon_simple(&mut self, xy: &[f32], n: i32) {
        self.spans.clear();
        if n < 3 {
            return;
        }
        let count = n.wrap::<usize>();
        let mut top = 0usize;
        for i in 1..count {
            // ucomiss + ja: strictly greater (an unordered compare keeps it).
            if xy[top * 2 + 1] > xy[i * 2 + 1] {
                top = i;
            }
        }
        let mut pts = Vec::with_capacity(count);
        let mut k = top;
        for _ in 0..count {
            let x = xy[k * 2] + -0.5;
            let y = xy[k * 2 + 1] + -0.5;
            pts.push(PolygonPoint { x, y, iy: vs::cvttss2si(y.ceil()) });
            k += 1;
            if k >= count {
                k = 0;
            }
        }
        self.rasterize_simple_polygon(&pts, n);
    }

    /// Walks one edge chain forwards and one backwards from the top vertex in 16.16 fixed point (`floor(x * 65536 + 0.5) + 0xFFFF`, so the integer part is the ceiling), one span per row, until a chain runs out (or the backward one turns upwards).
    fn rasterize_simple_polygon(&mut self, pts: &[PolygonPoint], n: i32) {
        let x = |i: i32| pts[i.wrap::<usize>()].x;
        let y = |i: i32| pts[i.wrap::<usize>()].y;
        let iy = |i: i32| pts[i.wrap::<usize>()].iy;
        let mut left_next: i32 = 1;
        let mut left_cur: i32 = 0;
        let mut left_end: i32 = iy(0);
        let mut right_end: i32 = iy(0);
        let mut row: i32 = iy(0);
        let mut right_next: i32 = n - 1;
        let mut right_cur: i32 = 0;
        let (mut lx, mut ldx, mut rx, mut rdx) = (0i64, 0i64, 0i64, 0i64);
        loop {
            if left_end == row {
                if left_next >= n {
                    return;
                }
                // Advance the forward chain to the first vertex below the row.
                let mut c = left_next;
                let end_iy;
                loop {
                    let v = iy(c);
                    if v > left_end {
                        end_iy = v;
                        break;
                    }
                    left_cur = c;
                    c += 1;
                    if c >= n {
                        return;
                    }
                }
                let slope = (x(c) - x(left_cur)) / (y(c) - y(left_cur));
                lx = fixed((f64::from(left_end) - f64::from(y(left_cur))) * f64::from(slope) + f64::from(x(left_cur)))
                    .wrapping_add(0xFFFF);
                ldx = fixed(f64::from(slope));
                left_next = c + 1;
                left_end = end_iy;
                left_cur = c;
            }
            if right_end == row {
                let mut c = right_next;
                let mut v = iy(c);
                if v <= right_end {
                    loop {
                        if v < right_end {
                            return;
                        }
                        c -= 1;
                        if c < 0 {
                            // pts[-1] in the original (a degenerate polygon).
                            return;
                        }
                        v = iy(c);
                        if v > right_end {
                            break;
                        }
                    }
                    right_cur = c + 1;
                }
                let slope = (x(c) - x(right_cur)) / (y(c) - y(right_cur));
                rx = fixed(
                    (f64::from(right_end) - f64::from(y(right_cur))) * f64::from(slope) + f64::from(x(right_cur)),
                )
                .wrapping_add(0xFFFF);
                rdx = fixed(f64::from(slope));
                right_cur = c;
                right_next = c - 1;
                right_end = v;
            }
            self.spans.push(Span {
                y: row,
                left: (((lx.trunc::<u32>()) >> 16) as u16).cast_signed(),
                right: (((rx.trunc::<u32>()) >> 16) as u16).cast_signed(),
            });
            lx = lx.wrapping_add(ldx);
            rx = rx.wrapping_add(rdx);
            row = row.wrapping_add(1);
        }
    }

    /// Draws the spans from the first one at or below the buffer's top, while above its bottom, clipped to its left/right, each as a one-row Fill(color, l, y, r, y + 1, null), all inside Lock(0x8001).
    pub fn draw(&self, buf: &dyn BufferInterface, color: u32) {
        let area = buf.get_buffer_area();
        let mut i = 0;
        while i < self.spans.len() && self.spans[i].y < area.top {
            i += 1;
        }
        if !buf.lock(0x8001) {
            return;
        }
        while i < self.spans.len() && self.spans[i].y < area.bottom {
            let s = self.spans[i];
            let l = if area.left >= i32::from(s.left) { area.left } else { i32::from(s.left) };
            let r = if area.right <= i32::from(s.right) { area.right } else { i32::from(s.right) };
            if r > l {
                buf.fill(color, &Rect::new(l, s.y, r, s.y.wrapping_add(1)), None);
            }
            i += 1;
        }
        buf.unlock(0x8001);
    }
}

/// DrawTriangle(BufferInterface*, x1, y1, x2, y2, x3, y3, color): a span list
/// of the triangle, drawn.
#[allow(clippy::too_many_arguments)]
pub fn draw_triangle(buf: &dyn BufferInterface, x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, color: u32) {
    let mut list = SpanList::new();
    list.set_polygon_simple(&[x1, y1, x2, y2, x3, y3], 3);
    list.draw(buf, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tree view's 11 x 11 triangle: rows 0..10, each `ceil(-0.25 +
    /// y/2) .. ceil(10.25 - y/2)`.
    #[test]
    fn triangle_spans() {
        let mut l = SpanList::new();
        l.set_polygon_simple(&[0.0, 0.0, 5.5, 11.0, 11.0, 0.0], 3);
        let got: Vec<(i32, i16, i16)> = l.spans.iter().map(|s| (s.y, s.left, s.right)).collect();
        let want: Vec<(i32, i16, i16)> = (0..11)
            .map(|y| {
                let yf = f64::from(y);
                ((y), (-0.25 + yf * 0.5).ceil().trunc_sat::<i16>(), (10.25 - yf * 0.5).ceil().trunc_sat::<i16>())
            })
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn fewer_than_three_points_clear() {
        let mut l = SpanList::new();
        l.spans.push(Span { y: 1, left: 0, right: 1 });
        l.set_polygon_simple(&[0.0, 0.0, 1.0, 1.0], 2);
        assert!(l.spans.is_empty());
    }
}
