//! Span rasterizers for primitives: primitives become spans in `spans`, clipped to the clip rect, and are handed to the engine's `DrawPreclippedSpanList`.
//! A span is two words, `y << 16 | x_start` and `y << 16 | x_end` (end exclusive).
//! Cubic beziers use forward differencing, fill ellipses are computed in single precision, and the fill quad advances its input by two points per quad.
//! Integer arithmetic wraps at 32 bits (and at 64 bits where noted).
//! HD UI: the clip rect is the engine's, in physical pixels, except for a stroke rasterized on the logical grid; at scale 1 it is the clip rect (see `context`).

use crate::draw::context::DrawContext;
use crate::draw::span_list::SpanList;
use crate::draw::x86::{cvttss2si, floor_to_int};
use framework::cast::*;

/// `(int)floor(v * 256.0 + 0.5)` in double precision: a coordinate in
/// 24.8 fixed point (`RasterizeLine`, `RasterizeCubicBezier`).
#[inline]
fn fixed_8(v: f32) -> i32 {
    floor_to_int(f64::from(v) * 256.0)
}

/// `cvttss2si(ceilf(v + -0.5))`: the first pixel whose center is at or
/// after `v`.
#[inline]
fn first_pixel(v: f32) -> i32 {
    cvttss2si((v + -0.5).ceil())
}

/// |x - 128| of the low byte, the distance of a 24.8 coordinate from its
/// pixel center (`RasterizeLineFixedPt`'s end-point tests).
#[inline]
fn center_distance(v: i32) -> i32 {
    let f = v & 0xFF;
    if f > 0x7F { f - 0x80 } else { 0x80 - f }
}

/// idivl: `None` where the original traps (division by zero, or
/// `i32::MIN` / -1).
#[inline]
fn idiv(a: i32, b: i32) -> Option<i32> {
    a.checked_div(b)
}

impl DrawContext {
    /// Clips a span list built by SpanList to the clip rect and appends
    /// it (the loop shared by `RasterizeFillTri`, `RasterizeFillQuad` and
    /// RasterizeFillPolygon): rows above the clip are skipped, the first row
    /// below it ends the list.
    fn append_clipped_span_list(&self, list: &SpanList) {
        let clip = self.raster_clip();
        let mut spans = self.spans.borrow_mut();
        for s in &list.spans {
            if s.y < clip.top {
                continue;
            }
            if s.y >= clip.bottom {
                break;
            }
            let (x0, x1) = (i32::from(s.x0), i32::from(s.x1));
            let l = if clip.left >= x0 { clip.left } else { x0 };
            let r = if clip.right <= x1 { clip.right } else { x1 };
            if r > l {
                let row = s.y << 16;
                spans.push(l.wrapping_add(row).cast_unsigned());
                spans.push(r.wrapping_add(row).cast_unsigned());
            }
        }
    }

    /// `RasterizeLine`: each segment goes through `RasterizeLineFixedPt` in
    /// 24.8 fixed point. `RasterizeLineFixedPt` hands the whole span list to
    /// the engine after every segment and the list is drawn once more here,
    /// so earlier segments are drawn several times (as in the original).
    pub(super) fn rasterize_line(&self, points: &[f32], count: i32) {
        let n = count >> 1;
        self.spans.borrow_mut().clear();
        if n <= 0 {
            return;
        }
        for i in 0..n.wrap::<usize>() {
            let p = &points[i * 4..i * 4 + 4];
            self.rasterize_line_fixed_pt(fixed_8(p[0]), fixed_8(p[1]), fixed_8(p[2]), fixed_8(p[3]));
        }
        self.draw_spans();
    }

    /// `rasterize_line_fixed_pt(x1, y1, x2, y2)` takes coordinates in 24.8 fixed point and draws a one-pixel-wide Bresenham line along the major axis. The end points are included or not depending on how close they are to a pixel center, and the line is clipped analytically against the clip rect.
    /// It appends one span per pixel and, if the list is not empty, hands the whole list to the engine without clearing it.
    /// Clipping deliberately lets spans leave the clip rect in two cases, so the span lists are bit-identical to the engine's output:
    /// * a clip one pixel high or wide (along the minor axis): its two bounds are equal, so the minor step below comes out as -1 even for a line going the other way, and that walk leaves the clip. For example, clip (0, 10, 64, 11) and the line (0.5, 0.5)-(40.5, 20.5) give rows 0 and 65535 down to 65517.
    /// * end points about 2000 pixels away: the error term of the major clipping (`clip - start` times `dec`) overflows 32 bits. For example, clip (0, 0, 640, 480) and (2013.09, 88.9648)-(-1743.25, -2866.64) give 160 spans on rows 480..639.
    ///   A software engine that writes such spans would overrun its target and corrupt memory; `soft_render` instead drops whatever lies outside the target's surface.
    ///   Cubic bezier rasterization also goes through here.
    fn rasterize_line_fixed_pt(&self, x1: i32, y1: i32, x2: i32, y2: i32) {
        // The low bit set keeps every coordinate off the exact pixel
        // boundaries and centers.
        let (x1, y1, x2, y2) = (x1 | 1, y1 | 1, x2 | 1, y2 | 1);
        let clip = self.raster_clip();
        let right = clip.right.wrapping_sub(1);
        let bottom = clip.bottom.wrapping_sub(1);
        let dy = y2.wrapping_sub(y1);
        // Clip bounds in the direction of travel.
        let (y_clip_start, y_clip_end) = if y2 < y1 { (bottom, clip.top) } else { (clip.top, bottom) };
        let dx = x2.wrapping_sub(x1);
        let (x_clip_start, x_clip_end) = if x2 < x1 { (right, clip.left) } else { (clip.left, right) };
        let adx = if dx > 0 { dx } else { dx.wrapping_neg() };
        let ady = if dy > 0 { dy } else { dy.wrapping_neg() };
        let major = if ady >= adx { ady } else { adx };
        let y_major = ady > adx;
        let (maj1, min1, maj2, min2) = if y_major { (y1, x1, y2, x2) } else { (x1, y1, x2, y2) };
        let (maj_clip_start, min_clip_start) =
            if y_major { (y_clip_start, x_clip_start) } else { (x_clip_start, y_clip_start) };
        let (maj_clip_end, min_clip_end) = if y_major { (y_clip_end, x_clip_end) } else { (x_clip_end, y_clip_end) };
        let minor = if y_major { adx } else { ady };
        // Always walk the major axis upward: swap the ends if it runs down.
        let reversed = maj_clip_start > maj_clip_end;
        let (major_a, major_b) = if reversed { (maj2, maj1) } else { (maj1, maj2) };
        let (minor_a, minor_b) = if reversed { (min2, min1) } else { (min1, min2) };
        let (minor_clip_a, minor_clip_b) =
            if reversed { (min_clip_end, min_clip_start) } else { (min_clip_start, min_clip_end) };
        let minor_step: i32 = if minor_clip_a < minor_clip_b { 1 } else { -1 };
        let mut major_start = major_a >> 8;
        let mut minor_start = minor_a >> 8;
        let major_clip_lo = if maj_clip_start > maj_clip_end { maj_clip_end } else { maj_clip_start };
        let major_clip_hi = if maj_clip_start >= maj_clip_end { maj_clip_start } else { maj_clip_end };

        // Whether the first and last pixels are drawn: by the side of the
        // pixel center the end point falls on, then by its distance to it.
        let a_upper = (major_a.trunc::<u8>().cast_signed()) < 0;
        let b_upper = (major_b.trunc::<u8>().cast_signed()) < 0;
        let dist_a = || center_distance(major_a) + center_distance(minor_a);
        let dist_b = || center_distance(major_b) + center_distance(minor_b);
        let (include_start, include_end) = if reversed {
            (if a_upper { false } else { dist_a() > 0x80 }, if b_upper { true } else { dist_b() < 0x81 })
        } else {
            (if a_upper { dist_a() < 0x81 } else { true }, if b_upper { dist_b() > 0x80 } else { false })
        };

        let major_end_int = major_b >> 8;
        let dec = minor.wrapping_mul(2).wrapping_neg();
        let inc = major.wrapping_mul(2);
        let major_frac = ((major_start << 8) | 0x80).wrapping_sub(major_a);
        let minor_frac = ((minor_start << 8) | 0x80).wrapping_sub(minor_a);
        let mut err =
            (minor_step.wrapping_mul(inc).wrapping_mul(minor_frac).wrapping_add(major_frac.wrapping_mul(dec)) >> 8)
                .wrapping_add(major);
        if !include_start {
            major_start = major_start.wrapping_add(1);
            err = err.wrapping_add(dec);
            if err < 0 {
                err = err.wrapping_add(inc);
                minor_start = minor_start.wrapping_add(minor_step);
            }
        }
        let mut major_end = major_end_int.wrapping_sub(i32::from(!include_end));
        let mask = err >> 31;
        let mut e = (mask & inc).wrapping_add(err);
        let minor_c = (mask & minor_step).wrapping_add(minor_start);
        let (sub, minor_back) = if e < inc { (0, 0) } else { (inc, minor_step.wrapping_neg()) };
        e = e.wrapping_sub(sub);
        let mut minor_pos = minor_back.wrapping_add(minor_c);

        // Clip the start along the major axis.
        if major_clip_lo > major_start {
            e = e.wrapping_add(major_clip_lo.wrapping_sub(major_start).wrapping_mul(dec));
            while e < 0 {
                minor_pos = minor_pos.wrapping_add(minor_step);
                e = e.wrapping_add(inc);
            }
            major_start = major_clip_lo;
        }
        if major_end > major_clip_hi {
            major_end = major_clip_hi;
        }
        if major_start > major_end {
            return;
        }

        // Clip along the minor axis: skip the major steps before the minor
        // coordinate enters the clip, stop where it leaves.
        let minor_end_int = minor_b >> 8;
        let cur_minor;
        if minor_clip_a < minor_clip_b {
            if minor_pos < minor_clip_a {
                if minor_end_int < minor_clip_a {
                    return;
                }
                e = e.wrapping_add(minor_clip_a.wrapping_sub(minor_pos).wrapping_mul(inc));
                if e >= inc {
                    let Some(q) = idiv(e.wrapping_sub(inc), dec.wrapping_neg()) else { return };
                    major_start = q.wrapping_add(1).wrapping_add(major_start);
                    e = e.wrapping_add(q.wrapping_add(1).wrapping_mul(dec));
                }
                cur_minor = minor_clip_a;
            } else {
                cur_minor = minor_pos;
            }
            if minor_end_int > minor_clip_b {
                if minor_clip_b < cur_minor {
                    return;
                }
                let num = e
                    .wrapping_sub(inc)
                    .wrapping_add(minor_clip_b.wrapping_add(1).wrapping_sub(cur_minor).wrapping_mul(inc));
                let Some(q) = idiv(num, dec.wrapping_neg()) else { return };
                let last = q.wrapping_add(major_start);
                if major_end > last {
                    major_end = last;
                }
            }
        } else {
            if minor_pos > minor_clip_a {
                if minor_end_int > minor_clip_a {
                    return;
                }
                e = e.wrapping_add(minor_pos.wrapping_sub(minor_clip_a).wrapping_mul(inc));
                if e >= inc {
                    let Some(q) = idiv(e.wrapping_sub(inc), dec.wrapping_neg()) else { return };
                    major_start = q.wrapping_add(1).wrapping_add(major_start);
                    e = e.wrapping_add(q.wrapping_add(1).wrapping_mul(dec));
                }
                cur_minor = minor_clip_a;
            } else {
                cur_minor = minor_pos;
            }
            if minor_end_int < minor_clip_b {
                if cur_minor < minor_clip_b {
                    return;
                }
                let num = e
                    .wrapping_sub(inc)
                    .wrapping_add(1i32.wrapping_sub(minor_clip_b).wrapping_add(cur_minor).wrapping_mul(inc));
                let Some(q) = idiv(num, dec.wrapping_neg()) else { return };
                let last = q.wrapping_add(major_start);
                if major_end > last {
                    major_end = last;
                }
            }
        }
        if major_end < major_start {
            return;
        }

        {
            let mut spans = self.spans.borrow_mut();
            spans.reserve(
                (major_end.wrapping_sub(major_start).wrap::<usize>()).wrapping_mul(2).wrapping_add(2).min(1 << 20),
            );
            let mut maj = major_start;
            let mut maj_row = major_start << 16;
            let mut min = cur_minor;
            loop {
                let word = if y_major { min.wrapping_add(maj_row) } else { maj.wrapping_add(min << 16) };
                spans.push(word.cast_unsigned());
                spans.push(word.wrapping_add(1).cast_unsigned());
                e = e.wrapping_add(dec);
                let mask = e >> 31;
                e = e.wrapping_add(mask & inc);
                min = (mask & minor_step).wrapping_add(min);
                maj_row = maj_row.wrapping_add(0x1_0000);
                let more = maj < major_end;
                maj = maj.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        self.draw_spans();
    }

    /// `RasterizeCubicBezier`: each curve (four points) is evaluated by
    /// forward differencing in fixed point (24.8 coordinates scaled by
    /// 2^30) with a power-of-two number of steps chosen from the size of
    /// the second derivative, and drawn as segments with
    /// `RasterizeLineFixedPt`. The loop runs one step more than the step
    /// count, so the last segment goes past the end point (as in the
    /// original).
    pub(super) fn rasterize_cubic_bezier(&self, points: &[f32], count: i32) {
        let mut n = count >> 2;
        self.spans.borrow_mut().clear();
        if n <= 0 {
            return;
        }
        let mut off = 0usize;
        loop {
            let p = &points[off..off + 8];
            let (x0, y0) = (fixed_8(p[0]), fixed_8(p[1]));
            let (x1, y1) = (fixed_8(p[2]), fixed_8(p[3]));
            let (x2, y2) = (fixed_8(p[4]), fixed_8(p[5]));
            let (x3, y3) = (fixed_8(p[6]), fixed_8(p[7]));
            // Power basis: P(t) = a t³ + b t² + c t + P0 with a = P3 - P0 -
            // 3 (P2 - P1), b = 3 (P0 + P2) - 6 P1, c = 3 (P1 - P0).
            let ax = x3.wrapping_sub(x0).wrapping_sub(x2.wrapping_sub(x1).wrapping_mul(3));
            let bx = x2.wrapping_add(x0).wrapping_mul(3).wrapping_add(x1.wrapping_mul(-6));
            let ay = y3.wrapping_sub(y0).wrapping_sub(y2.wrapping_sub(y1).wrapping_mul(3));
            let by = y2.wrapping_add(y0).wrapping_mul(3).wrapping_add(y1.wrapping_mul(-6));
            // The largest second derivative over the curve: 2b at t = 0 and
            // 6a + 2b at t = 1, on both axes.
            let bx2 = bx.wrapping_mul(2);
            let ax6 = ax.wrapping_mul(2).wrapping_mul(3);
            let by2 = by.wrapping_mul(2);
            let ay6 = ay.wrapping_mul(2).wrapping_mul(3);
            let abs = |v: i32| if v > 0 { v } else { v.wrapping_neg() };
            let abs_bx2 = if bx >= 0 { bx2 } else { bx2.wrapping_neg() };
            let ex = abs(ax6.wrapping_add(bx.wrapping_mul(2)));
            let mx = if abs_bx2 >= ex { abs_bx2 } else { ex };
            let abs_by2 = if by >= 0 { by2 } else { by2.wrapping_neg() };
            let ey = abs(ay6.wrapping_add(by.wrapping_mul(2)));
            let my = if abs_by2 >= ey { abs_by2 } else { ey };
            let m = if mx >= my { mx } else { my };
            // Halve the step (1024 = the whole curve) until 4^(k+1) >= m.
            let mut steps: i32 = 1;
            let mut step: u32 = 0x400;
            if m >= 5 {
                let mut limit: i32 = 4;
                loop {
                    let prev = step;
                    steps = steps.wrapping_add(steps);
                    step >>= 1;
                    if prev < 4 {
                        break;
                    }
                    limit = limit.wrapping_shl(2);
                    if limit >= m {
                        break;
                    }
                }
            }
            if steps >= 0 {
                let cx = x1.wrapping_sub(x0).wrapping_mul(3);
                let cy = y1.wrapping_sub(y0).wrapping_mul(3);
                // t, t² and t³ of one step, in 2^30 units.
                let s1 = i64::from((step << 20).cast_signed());
                let s2 = (s1 >> 10).wrapping_mul(i64::from(step));
                let s3 = (s2 >> 10).wrapping_mul(i64::from(step));
                let mul = |a: i32, s: i64| i64::from(a).wrapping_mul(s);
                let mut dx = mul(ax, s3).wrapping_add(mul(cx, s1)).wrapping_add(mul(bx, s2));
                let mut dy = mul(ay, s3).wrapping_add(mul(cy, s1)).wrapping_add(mul(by, s2));
                let d3x = mul(ax6, s3);
                let d3y = mul(ay6, s3);
                let mut d2x = mul(bx2, s2).wrapping_add(d3x);
                let mut d2y = mul(by2, s2).wrapping_add(d3y);
                let mut x = i64::from(x0).wrapping_shl(30) | 0x2000_0000;
                let mut y = i64::from(y0).wrapping_shl(30) | 0x2000_0000;
                let (mut px, mut py) = (x0, y0);
                let mut left = steps.wrapping_add(1);
                loop {
                    x = x.wrapping_add(dx);
                    dx = dx.wrapping_add(d2x);
                    d2x = d2x.wrapping_add(d3x);
                    y = y.wrapping_add(dy);
                    dy = dy.wrapping_add(d2y);
                    d2y = d2y.wrapping_add(d3y);
                    let (nx, ny) = ((x >> 30).trunc::<i32>(), (y >> 30).trunc::<i32>());
                    self.rasterize_line_fixed_pt(px, py, nx, ny);
                    px = nx;
                    py = ny;
                    left = left.wrapping_sub(1);
                    if left == 0 {
                        break;
                    }
                }
            }
            off += 8;
            if n <= 1 {
                break;
            }
            n -= 1;
        }
        self.draw_spans();
    }

    /// `RasterizeFillRect`: pixels whose centers are inside each rect,
    /// clipped.
    pub(super) fn rasterize_fill_rect(&self, points: &[f32], count: i32) {
        let n = count >> 1;
        self.spans.borrow_mut().clear();
        if n <= 0 {
            return;
        }
        let clip = self.raster_clip();
        for i in 0..n.wrap::<usize>() {
            let p = &points[i * 4..i * 4 + 4];
            let (l, t, r, b) = (first_pixel(p[0]), first_pixel(p[1]), first_pixel(p[2]), first_pixel(p[3]));
            let l = if clip.left >= l { clip.left } else { l };
            let mut t = if clip.top >= t { clip.top } else { t };
            let r = if clip.right <= r { clip.right } else { r };
            let b = if clip.bottom <= b { clip.bottom } else { b };
            if r <= l || b <= t {
                continue;
            }
            let mut spans = self.spans.borrow_mut();
            let mut start = l.wrapping_add(t << 16);
            let mut end = (t << 16).wrapping_add(r);
            loop {
                spans.push(start.cast_unsigned());
                spans.push(end.cast_unsigned());
                t = t.wrapping_add(1);
                end = end.wrapping_add(0x1_0000);
                start = start.wrapping_add(0x1_0000);
                if t >= b {
                    break;
                }
            }
        }
        self.draw_spans();
    }

    /// `RasterizeFillEllipse`: rows whose centers are inside each ellipse
    /// (the bounding box of two corner points), in single precision,
    /// clipped.
    pub(super) fn rasterize_fill_ellipse(&self, points: &[f32], count: i32) {
        let n = count >> 1;
        self.spans.borrow_mut().clear();
        if n <= 0 {
            return;
        }
        let clip = self.raster_clip();
        for i in 0..n.wrap::<usize>() {
            let p = &points[i * 4..i * 4 + 4];
            let (y_min, y_max) = if p[1] > p[3] { (p[3], p[1]) } else { (p[1], p[3]) };
            let y0 = first_pixel(y_min);
            let y1 = first_pixel(y_max);
            let y0 = if clip.top >= y0 { clip.top } else { y0 };
            let y1 = if clip.bottom <= y1 { clip.bottom } else { y1 };
            if y1 <= y0 {
                continue;
            }
            let (x_min, x_max) = if p[0] > p[2] { (p[2], p[0]) } else { (p[0], p[2]) };
            let ry = (y_max - y_min) * 0.5;
            let ry2 = ry * ry;
            // `0 >= ry²` (a NaN radius goes on, as with ucomiss/jae).
            if 0.0 >= ry2 {
                continue;
            }
            let cy = f32::midpoint(y_min, y_max) + -0.5;
            let cx = f32::midpoint(x_min, x_max) + -0.5;
            let k = (x_max - x_min) * 0.5 / ry;
            let mut spans = self.spans.borrow_mut();
            let mut row = (y0 << 16).wrapping_sub(1);
            let mut y = y0;
            loop {
                let d = y.to_f32_lossy() - cy;
                let q = ry2 - d * d;
                if q > 0.0 {
                    let s = q.sqrt() * k;
                    let x0 = cvttss2si((cx - s).ceil());
                    let x1 = cvttss2si((s + cx).ceil());
                    let x0 = if clip.left >= x0 { clip.left } else { x0 };
                    let x1 = if clip.right <= x1 { clip.right } else { x1 };
                    if x1 > x0 {
                        spans.push(x0.wrapping_add(row).wrapping_add(1).cast_unsigned());
                        spans.push(row.wrapping_add(x1).wrapping_add(1).cast_unsigned());
                    }
                }
                y = y.wrapping_add(1);
                row = row.wrapping_add(0x1_0000);
                if y >= y1 {
                    break;
                }
            }
        }
        self.draw_spans();
    }

    /// `RasterizeFillTri`: one SpanList per triangle (three points).
    pub(super) fn rasterize_fill_tri(&self, points: &[f32], count: i32) {
        self.spans.borrow_mut().clear();
        if count < 3 {
            return;
        }
        let tris = count / 3;
        for i in 0..tris.wrap::<usize>() {
            let mut list = SpanList::new();
            list.set_polygon_simple(&points[i * 6..], 3);
            self.append_clipped_span_list(&list);
        }
        self.draw_spans();
    }

    /// `RasterizeFillQuad`: one SpanList per quad. The original advances
    /// the input by 16 bytes (two points) per quad, so quad `i` is made of
    /// points 2i..2i+3; kept as is.
    pub(super) fn rasterize_fill_quad(&self, points: &[f32], count: i32) {
        self.spans.borrow_mut().clear();
        let quads = count >> 2;
        if quads <= 0 {
            return;
        }
        for i in 0..quads.wrap::<usize>() {
            let mut list = SpanList::new();
            list.set_polygon_simple(&points[i * 4..], 4);
            self.append_clipped_span_list(&list);
        }
        self.draw_spans();
    }

    /// `RasterizeFillPolygon`: the whole point list as one polygon.
    pub(super) fn rasterize_fill_polygon(&self, points: &[f32], count: i32) {
        self.spans.borrow_mut().clear();
        let mut list = SpanList::new();
        list.set_polygon_simple(points, count);
        self.append_clipped_span_list(&list);
        self.draw_spans();
    }
}
