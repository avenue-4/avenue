//! The tessellators of [`DrawContext`] and the two rasterize functions that only turn one primitive into another (points into rects, ellipses into Bézier curves).
//! Output is built in a member vector and handed to the draw routine, which swaps it with a second vector so a nested tessellation cannot overwrite the points being drawn; local vectors give the same isolation.
//! Arithmetic keeps the reference precision and operation order: single-precision packed operations where those are used, double where values are converted.

use crate::draw::context::DrawContext;
use crate::draw::interfaces::{DrawContextInterface, op};
use crate::draw::x86::cvttss2si;

/// 6.28318 (a double constant, not 2π) in `TesselateEllipse` and
/// `TesselateFillEllipse`.
const TWO_PI_ISH: f64 = 6.28318;

// sin/cos for the ellipse tessellators come from the x86_64 system math library's single-precision sincos routine, which is not correctly rounded.
// Evaluating in double and rounding to float was 1 ulp off for 51 of 131584 fill angles and 126 of 263424 outline angles, all for ellipses wider than about 576 px.
use framework::cast::*;
use framework::x86_libm::sincosf;

/// The vector sizes the original computes as `int` and widens with movslq;
/// a negative size would throw in the original, here it is just empty.
fn float_count(n: i32) -> usize {
    if n > 0 { n.wrap::<usize>() } else { 0 }
}

impl DrawContext {
    /// Fills the tessellation vector currently at 0xd0 and hands it to
    /// `DrawNoTransform` (`(fd8 - fd0) / 8` points). A vector still being
    /// drawn by an outer call is never refilled with the original's chains
    /// (the deepest is two levels); should it be, a fresh one is used.
    fn tess_draw(&self, op: u32, fill: impl FnOnce(&mut Vec<f32>)) {
        let i = self.tess_cur.get();
        let mut spare = Vec::new();
        match self.tess[i].try_borrow_mut() {
            Ok(mut v) => fill(&mut v),
            Err(_) => fill(&mut spare),
        }
        match self.tess[i].try_borrow() {
            Ok(v) if spare.is_empty() => self.draw_no_transform(op, &v, (v.len() / 2).trunc::<i32>()),
            _ => self.draw_no_transform(op, &spare, (spare.len() / 2).trunc::<i32>()),
        }
    }

    /// `TesselateDrawPoint`: one quad (a 1×1 square around the point) per
    /// point. The original writes each quad's 8 floats 12 floats apart in a
    /// vector sized for 8 per point: for more than one point the gaps keep
    /// whatever the vector held before, and the writes past its end (a
    /// heap overrun in the original) are dropped here.
    pub(super) fn tesselate_draw_point(&self, points: &[f32], count: i32) {
        let n = float_count(count);
        self.tess_draw(op::FILL_QUAD, |out| {
            out.resize(n * 8, 0.0);
            for i in 0..n {
                let (x, y) = (points[i * 2], points[i * 2 + 1]);
                // xmm3 = [y, x, y, x] + [-0.5, 0.5, 0.5, -0.5]
                let (y0, x1, y2, x3) = (y + -0.5, x + 0.5, y + 0.5, x + -0.5);
                for (k, v) in [x3, y0, x1, y0, x1, y2, x3, y2].into_iter().enumerate() {
                    if let Some(slot) = out.get_mut(i * 12 + k) {
                        *slot = v;
                    }
                }
            }
        });
    }

    /// `RasterizeDrawPoint`: one 1×1 rect per point.
    pub(super) fn rasterize_draw_point(&self, points: &[f32], count: i32) {
        let n = float_count(count);
        let mut out = vec![0.0f32; n * 4];
        for i in 0..n {
            let (x, y) = (points[i * 2], points[i * 2 + 1]);
            out[i * 4..i * 4 + 4].copy_from_slice(&[x + -0.5, y + -0.5, x + 0.5, y + 0.5]);
        }
        self.draw_no_transform(op::FILL_RECT, &out, count.wrapping_mul(2));
    }

    /// `TesselateLine`: one quad per segment.
    pub(super) fn tesselate_line(&self, points: &[f32], count: i32) {
        let n = count >> 1;
        self.tess_draw(op::FILL_QUAD, |out| {
            out.clear();
            for i in 0..float_count(n) {
                self.tesselate_line_add(out, &points[i * 4..i * 4 + 4]);
            }
        });
    }

    /// `TesselateLineAdd`: appends the quad of one segment. Antialiased lines
    /// get the exact thickness across the segment; others are widened by
    /// the integer thickness along the minor axis and lengthened by half a
    /// pixel at both ends. A too short antialiased segment leaves the 8
    /// zeros the vector was grown with.
    fn tesselate_line_add(&self, out: &mut Vec<f32>, seg: &[f32]) {
        let at = out.len();
        out.resize(at + 8, 0.0);
        let (x1, y1, x2, y2) = (seg[0], seg[1], seg[2], seg[3]);
        let (dx, dy) = (x2 - x1, y2 - y1);
        let q: [f32; 8];
        if self.antialiasing.get() {
            let len2 = dy * dy + dx * dx;
            if !(len2 > 1e-8f32) {
                return;
            }
            let s = self.line_thickness.get() * 0.5 / len2.sqrt();
            let (sx, sy) = (dx * s, dy * s);
            q = [x1 + sy, y1 - sx, x1 - sy, y1 + sx, x2 - sy, y2 + sx, sy + x2, y2 - sx];
        } else {
            let mut h = self.line_thickness_int.get().to_f32_lossy() * 0.5;
            if dx.abs() >= dy.abs() {
                let pos = dx > 0.0;
                if !pos {
                    h = -h;
                }
                let e = if pos { 0.5f32 } else { -0.5 };
                q = [x1 - e, y1 - h, x1 - e, y1 + h, x2 + e, y2 + h, e + x2, y2 - h];
            } else {
                let pos = dy > 0.0;
                if !pos {
                    h = -h;
                }
                let e = if pos { 0.5f32 } else { -0.5 };
                q = [x1 + h, y1 - e, x1 - h, y1 - e, x2 - h, y2 + e, h + x2, e + y2];
            }
        }
        out[at..at + 8].copy_from_slice(&q);
    }

    /// `TesselateCubicBezier`: 16 segments per curve, evaluated with the
    /// power basis in packed floats.
    pub(super) fn tesselate_cubic_bezier(&self, points: &[f32], count: i32) {
        self.tess_draw(op::FILL_QUAD, |out| self.bezier_segments(out, points, count));
    }

    fn bezier_segments(&self, out: &mut Vec<f32>, points: &[f32], count: i32) {
        out.clear();
        for c in 0..float_count(count >> 2) {
            let p = &points[c * 8..c * 8 + 8];
            let lane = |f: &dyn Fn(usize) -> f32| [f(0), f(1)];
            let (p0, p1, p2, p3) = ([p[0], p[1]], [p[2], p[3]], [p[4], p[5]], [p[6], p[7]]);
            let a = lane(&|k| (p3[k] - p0[k]) - (p2[k] - p1[k]) * 3.0);
            let b = lane(&|k| (p0[k] + p2[k]) * 3.0 - p1[k] * 6.0);
            let cc = lane(&|k| (p1[k] - p0[k]) * 3.0);
            let mut prev = p0;
            for i in 1..17 {
                let t = (f64::from(i) * 0.0625).to_f32_lossy();
                let pt = lane(&|k| ((a[k] * t + b[k]) * t + cc[k]) * t + p0[k]);
                self.tesselate_line_add(out, &[prev[0], prev[1], pt[0], pt[1]]);
                prev = pt;
            }
        }
    }

    /// `TesselateEllipse`: the outline as quads between points on the
    /// ellipse and the same points pushed one pixel out. The push
    /// direction turns a quarter at 45°, 135°, 225° and 315°, where an
    /// extra quad joins the two directions. With antialiasing the ellipse
    /// goes to `RasterizeEllipse` (Bézier curves) instead.
    ///
    /// The state machine below is the one of the machine code (stack slots
    /// -0x5c, -0x58, -0x60, -0x64, -0x90, -0xc0 of the original frame).
    pub(super) fn tesselate_ellipse(&self, points: &[f32], count: i32) {
        if self.antialiasing.get() {
            return self.rasterize_ellipse(points, count);
        }
        self.tess_draw(op::FILL_QUAD, |out| self.ellipse_outline(out, points, count));
    }

    fn ellipse_outline(&self, out: &mut Vec<f32>, points: &[f32], count: i32) {
        out.clear();
        for el in 0..float_count(count >> 1) {
            let p = &points[el * 4..el * 4 + 4];
            let rx = (p[0] - p[2]).abs() * 0.5;
            let ry = (p[1] - p[3]).abs() * 0.5;
            // maxss
            let m = if rx > ry { rx } else { ry };
            let mut segs: i32 = 1;
            if m > 1.0 {
                segs = cvttss2si(m.sqrt().ceil());
            }
            segs = segs.wrapping_add(1);
            let half = segs >> 1;
            if half < 0 {
                continue;
            }
            let cx = f32::midpoint(p[0], p[2]);
            let cy = f32::midpoint(p[1], p[3]);
            let per_quarter = segs & !1;
            let total = half.wrapping_mul(8);
            let step = (TWO_PI_ISH / f64::from(total)).to_f32_lossy();
            let (cxd, cyd, rxd, ryd) = (f64::from(cx), f64::from(cy), f64::from(rx), f64::from(ry));

            // Push direction (x in `ox`, y in `oy`) and the slots it rotates
            // through.
            let (mut a, mut b, mut ox, mut oy, mut e, mut f) = (1.0f32, 1.0f32, 1.0f32, 0.0f32, 0.0f32, 1.0f32);
            let mut counter = half - 1;
            let mut index = 0i32;
            let mut angle = 0.0f32;
            // f18, f1c, f10, f14 of the previous step (outer x, outer y,
            // inner x, inner y), as the first half of the next quad.
            let mut prev = [0.0f32; 4];
            loop {
                let (s, c) = sincosf(angle);
                let (cd, sd) = (f64::from(c), f64::from(s));
                let ix = rxd * cd + cxd;
                let iy = sd * ryd + cyd;
                let mut quad = [
                    prev[0],
                    prev[1],
                    prev[2],
                    prev[3],
                    ix.to_f32_lossy(),
                    iy.to_f32_lossy(),
                    (f64::from(ox) + ix).to_f32_lossy(),
                    (f64::from(oy) + iy).to_f32_lossy(),
                ];
                if angle != 0.0 {
                    out.extend_from_slice(&quad);
                }
                counter += 1;
                let mut turned = None;
                if counter >= per_quarter {
                    let e2 = -e;
                    let corner = [
                        quad[6],
                        quad[7],
                        quad[4],
                        quad[5],
                        (cd * rxd + cxd).to_f32_lossy(),
                        (sd * ryd + cyd).to_f32_lossy(),
                        (f64::from(e2) + (cd * rxd + cxd)).to_f32_lossy(),
                        (f64::from(f) + (sd * ryd + cyd)).to_f32_lossy(),
                    ];
                    out.extend_from_slice(&corner);
                    quad = corner;
                    counter = 0;
                    f = e2;
                    ox = e2;
                    turned = Some(e2);
                }
                if index >= total {
                    break;
                }
                index += 1;
                angle += step;
                prev = [quad[6], quad[7], quad[4], quad[5]];
                if let Some(e2) = turned {
                    oy = a;
                    e = b;
                    a = e2;
                    b = e2;
                }
            }
        }
    }

    /// `RasterizeEllipse`: four Bézier curves per ellipse (kappa 0.5522848),
    /// starting at the right end and going clockwise in screen space.
    pub(super) fn rasterize_ellipse(&self, points: &[f32], count: i32) {
        let n = float_count(count >> 1);
        let mut out = vec![0.0f32; n * 32];
        const K: f32 = 0.552_284_8;
        for i in 0..n {
            let p = &points[i * 4..i * 4 + 4];
            let cx = f32::midpoint(p[0], p[2]);
            let cy = f32::midpoint(p[1], p[3]);
            let rx = (p[0] - p[2]).abs() * 0.5;
            let ry = (p[1] - p[3]).abs() * 0.5;
            let (bottom, top) = (cy + ry, cy - ry);
            let kry = ry * K;
            let (right, left) = (cx + rx, cx - rx);
            let krx = rx * K;
            let (cy_p, cx_p, cx_m, cy_m) = (cy + kry, cx + krx, cx - krx, cy - kry);
            out[i * 32..i * 32 + 32].copy_from_slice(&[
                right, cy, right, cy_p, cx_p, bottom, cx, bottom, //
                cx, bottom, cx_m, bottom, left, cy_p, left, cy, //
                left, cy, left, cy_m, cx_m, top, cx, top, //
                cx, top, cx_p, top, right, cy_m, right, cy,
            ]);
        }
        self.draw_no_transform(op::CUBIC_BEZIER, &out, (n * 16).trunc::<i32>());
    }

    /// `TesselateFillRect`: one quad per rect (left, top), (right, top),
    /// (right, bottom), (left, bottom).
    pub(super) fn tesselate_fill_rect(&self, points: &[f32], count: i32) {
        let n = float_count(count >> 1);
        self.tess_draw(op::FILL_QUAD, |out| {
            out.resize(n * 8, 0.0);
            for i in 0..n {
                let r = &points[i * 4..i * 4 + 4];
                out[i * 8..i * 8 + 8].copy_from_slice(&[r[0], r[1], r[2], r[1], r[2], r[3], r[0], r[3]]);
            }
        });
    }

    /// `TesselateFillEllipse`: each ellipse becomes its own polygon of
    /// 4 × ceil(sqrt(max radius)) points (4 for radii up to 1), starting
    /// one step before angle 0 and going backwards. The original never
    /// advances its input pointer: every iteration draws the first
    /// ellipse again.
    pub(super) fn tesselate_fill_ellipse(&self, points: &[f32], count: i32) {
        for _ in 0..float_count(count >> 1) {
            let p = &points[0..4];
            let rx = (p[0] - p[2]).abs() * 0.5;
            let ry = (p[1] - p[3]).abs() * 0.5;
            let m = if rx > ry { rx } else { ry };
            let mut k: i32 = 1;
            if m > 1.0 {
                k = cvttss2si(m.sqrt().ceil());
            }
            self.tess_draw(op::FILL_POLYGON, |out| {
                out.resize(float_count(k.wrapping_mul(8)), 0.0);
                if k > 0 {
                    let cx = f32::midpoint(p[0], p[2]);
                    let cy = f32::midpoint(p[3], p[1]);
                    let nseg = k.wrapping_mul(4);
                    let step = (TWO_PI_ISH / f64::from(nseg)).to_f32_lossy();
                    let mut angle = -0.0f32;
                    for i in 0..nseg.wrap::<usize>() {
                        angle -= step;
                        let (s, c) = sincosf(angle);
                        out[i * 2] = c * rx + cx;
                        out[i * 2 + 1] = s * ry + cy;
                    }
                }
            });
        }
    }

    /// `TesselateFillQuad`: two triangles per quad, (0, 1, 2) and (0, 2, 3).
    pub(super) fn tesselate_fill_quad(&self, points: &[f32], count: i32) {
        let n = float_count(count >> 2);
        self.tess_draw(op::FILL_TRI, |out| {
            out.resize(float_count((count & !3).wrapping_mul(3)), 0.0);
            for i in 0..n {
                let q = &points[i * 8..i * 8 + 8];
                out[i * 12..i * 12 + 12]
                    .copy_from_slice(&[q[0], q[1], q[2], q[3], q[4], q[5], q[0], q[1], q[4], q[5], q[6], q[7]]);
            }
        });
    }

    /// `TesselateFillPolygon`: a triangle fan from the first point, handed
    /// straight to the engine's Draw (not `DrawNoTransform`: whatever the
    /// engine answers, nothing else is tried).
    pub(super) fn tesselate_fill_polygon(&self, points: &[f32], count: i32) {
        let i = self.tess_cur.get();
        let mut spare = Vec::new();
        let fill = |out: &mut Vec<f32>| {
            out.resize(float_count(count.wrapping_mul(6).wrapping_sub(12)), 0.0);
            if count >= 3 {
                for k in 0..(count - 2).wrap::<usize>() {
                    out[k * 6..k * 6 + 6].copy_from_slice(&[
                        points[0],
                        points[1],
                        points[k * 2 + 2],
                        points[k * 2 + 3],
                        points[k * 2 + 4],
                        points[k * 2 + 5],
                    ]);
                }
            }
        };
        let own = if let Ok(mut v) = self.tess[i].try_borrow_mut() {
            fill(&mut v);
            true
        } else {
            fill(&mut spare);
            false
        };
        let Some(e) = self.eng() else { return };
        // HD UI: the fan is logical; the engine gets it scaled.
        if own {
            let v = self.tess[i].borrow();
            e.draw(op::FILL_TRI, &self.engine_points(&v), (v.len() / 2).trunc::<i32>());
        } else {
            e.draw(op::FILL_TRI, &self.engine_points(&spare), (spare.len() / 2).trunc::<i32>());
        }
    }
}
