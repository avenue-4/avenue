//! Port of the original game geometry helpers.
//! Arithmetic is done in `f32`, in a fixed order and grouping.
//! Outputs cannot alias the inputs because they take an exclusive `&mut`, so callers that work in place must copy the input first.

// Returns `(sin, cos)` of the argument, as the x86_64 libm `__sincosf_stret` routine does.
use framework::cast::*;
use framework::x86_libm::sincosf;

/// `sqrtss`: on x86, the square root of a negative number gives the default NaN 0xFFC00000
/// (sign bit set); on arm64 Rust gives 0x7FC00000. Fixes the bits so they match the original.
#[inline]
fn sqrtss(x: f32) -> f32 {
    let r = x.sqrt();
    if r.is_nan() && !x.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

pub struct GeometryUtilities;

impl GeometryUtilities {
    /// Without an output, only checks whether the directions differ by more than 0.01 on both axes.
    pub fn rays_intersect_2d(
        o1: &[f32; 2],
        d1: &[f32; 2],
        o2: &[f32; 2],
        d2: &[f32; 2],
        out: Option<&mut [f32; 2]>,
    ) -> bool {
        match out {
            None => {
                if (d2[0] - d1[0]).abs() > 0.01 && (d2[1] - d1[1]).abs() > 0.01 {
                    return true;
                }
            }
            Some(out) => {
                let d2x = d2[0];
                let neg_d2y = -d2[1];
                let dir1 = *d1;
                let denom = neg_d2y * dir1[0] + d2x * dir1[1];
                if !(denom.abs() < 0.01) {
                    let ox = o1[0];
                    let dy = o2[1] - o1[1];
                    let num_part = (o2[0] - ox) * neg_d2y;
                    let t = (d2x * dy + num_part) / denom;
                    out[0] = dir1[0] * t + ox;
                    out[1] = t * d1[1] + o1[1];
                    return true;
                }
            }
        }
        false
    }

    pub fn length_of_line(start: &[f32; 3], end: &[f32; 3]) -> f32 {
        let dy = end[1] - start[1];
        let dz = end[2] - start[2];
        let dx = end[0] - start[0];
        (dz * dz + (dy * dy + dx * dx)).sqrt()
    }

    pub fn length_of_line_squared(start: &[f32; 3], end: &[f32; 3]) -> f32 {
        let dy = end[1] - start[1];
        let dz = end[2] - start[2];
        let dx = end[0] - start[0];
        let xy_sq = dy * dy + dx * dx;
        dz * dz + xy_sq
    }

    pub fn length_of_line_2d(start: &[f32; 2], end: &[f32; 2]) -> f32 {
        let dy = end[1] - start[1];
        let dx = end[0] - start[0];
        (dx * dx + dy * dy).sqrt()
    }

    pub fn length_of_line_squared_2d(start: &[f32; 2], end: &[f32; 2]) -> f32 {
        let dy = end[1] - start[1];
        let dx = end[0] - start[0];
        dx * dx + dy * dy
    }

    pub fn cross_product(lhs: &[f32; 3], rhs: &[f32; 3], out: &mut [f32; 3]) {
        out[0] = lhs[1] * rhs[2] - lhs[2] * rhs[1];
        out[1] = lhs[2] * rhs[0] - lhs[0] * rhs[2];
        out[2] = lhs[0] * rhs[1] - lhs[1] * rhs[0];
    }

    pub fn rotate_point_2d(center: &[f32; 2], point: &[f32; 2], angle: f32, out: &mut [f32; 2]) {
        let px = point[0] - center[0];
        let py = point[1] - center[1];
        let (s, c) = sincosf(angle);
        let rx = px * c - py * s;
        let ry = py * c + px * s;
        out[0] = rx + center[0];
        out[1] = ry + center[1];
    }

    /// Woo's "slabs" method: picks the candidate plane per axis, the largest t, and checks the other two axes.
    /// Origin inside the box: returns the origin itself.
    pub fn ray_intersects_bounding_box(
        origin: &[f32; 3],
        dir: &[f32; 3],
        bmin: &[f32; 3],
        bmax: &[f32; 3],
        out: Option<&mut [f32; 3]>,
    ) -> bool {
        let mut inside = true;
        let mut quadrant = [0i32; 3];
        // l64: [0..3] the point, [3..6] the candidate plane (written only on the axes with quadrant != 2;
        // the others are never read).
        let mut l64 = [0f32; 6];
        for i in 0..3 {
            let o = origin[i];
            let bound = bmin[i];
            if bound > o {
                quadrant[i] = 1;
                l64[i + 3] = bound;
                inside = false;
            } else {
                let bound = bmax[i];
                if o > bound {
                    quadrant[i] = 0;
                    l64[i + 3] = bound;
                    inside = false;
                } else {
                    quadrant[i] = 2;
                }
            }
        }
        if inside {
            if let Some(out) = out {
                *out = *origin;
            }
            return true;
        }
        let mut t = [0f32; 3];
        for i in 0..3 {
            t[i] = if quadrant[i] == 2 {
                -1.0
            } else {
                let dir_i = dir[i];
                // `ucomiss` com 0: igual e ordenado dá -1; NaN divide.
                if dir_i == 0.0 { -1.0 } else { (l64[i + 3] - origin[i]) / dir_i }
            };
        }
        let mut max_t = t[0];
        let mut which = 0usize;
        for i in 1..3 {
            if t[i] > max_t {
                which = i;
            }
            max_t = t[which];
        }
        if max_t < 0.0 {
            return false;
        }
        for i in 0..3 {
            if which == i {
                l64[i] = l64[i + 3];
            } else {
                let coord = dir[i] * max_t + origin[i];
                l64[i] = coord;
                if bmin[i] > coord || coord > bmax[i] {
                    return false;
                }
            }
        }
        if let Some(out) = out {
            out.copy_from_slice(&l64[..3]);
        }
        true
    }

    /// Segments a0-a1 and b0-b1; a determinant whose magnitude is below 0.01 counts as parallel.
    pub fn lines_intersect_2d(
        a_start: &[f32; 2],
        a_end: &[f32; 2],
        b0: &[f32; 2],
        b1: &[f32; 2],
        out: Option<&mut [f32; 2]>,
    ) -> bool {
        let dby = b0[1] - b1[1];
        let dbx = b0[0] - b1[0];
        let ax = a_end[0] - a_start[0];
        let ay = a_end[1] - a_start[1];
        let det = dby * ax - ay * dbx;
        if det.abs() < 0.01 {
            return false;
        }
        let ly = b0[1] - a_start[1];
        let lx = b0[0] - a_start[0];
        let num_a = ax * ly - ay * lx;
        let inv_det = 1.0f32 / det;
        let u = num_a * inv_det;
        if (0.0..=1.0).contains(&u) {
            let v = (dby * lx - dbx * ly) * inv_det;
            if (0.0..=1.0).contains(&v) {
                if let Some(out) = out {
                    out[0] = ax * v + a_start[0];
                    let sy = a_start[1];
                    out[1] = (a_end[1] - sy) * v + sy;
                }
                return true;
            }
        }
        false
    }

    /// Möller-Trumbore with a tolerance of 0.01 on the determinant.
    pub fn ray_intersects_triangle(
        origin: &[f32; 3],
        dir: &[f32; 3],
        p0: &[f32; 3],
        p1: &[f32; 3],
        p2: &[f32; 3],
        out: Option<&mut [f32; 3]>,
    ) -> bool {
        let x0 = p0[0];
        let ex = p1[0] - x0;
        let e1y = p1[1] - p0[1];
        let e1z = p1[2] - p0[2];
        let e2x = p2[0] - x0;
        let e2z = p2[2] - p0[2];
        let e2y = p2[1] - p0[1];
        let dz = dir[2];
        let c1 = e2x * dz;
        let q1 = c1 - e2z * dir[0];
        let q2 = e2z * dir[1];
        let q3 = e2y * dir[0];
        let q4 = dir[1] * e2x;
        let pa = q2 - dz * e2y;
        let pb = q3 - q4;
        let da = e1y * q1;
        let db = e1z * pb;
        let det = ex * pa + da + db;
        if det.abs() < 0.01 {
            return false;
        }
        let inv_det = 1.0f32 / det;
        let ox = origin[0] - x0;
        let oy = origin[1] - p0[1];
        let oz = origin[2] - p0[2];
        let ta = q1 * oy;
        let tb = pb * oz;
        let u = (pa * ox + ta + tb) * inv_det;
        if u < 0.0 || u > 1.0 {
            return false;
        }
        let qa = ex * oz - e1z * ox;
        let qb = oy * e1z;
        let qc = ox * e1y;
        let qd = oy * ex;
        let qe = qb - oz * e1y;
        let qf = qc - qd;
        let ra = dir[1] * qa;
        let rb = dz * qf;
        let v = (dir[0] * qe + ra + rb) * inv_det;
        if v < 0.0 || u + v > 1.0 {
            return false;
        }
        if let Some(out) = out {
            let t = inv_det * (e2x * qe + e2y * qa + e2z * qf);
            out[0] = origin[0] + dir[0] * t;
            out[1] = dir[1] * t + origin[1];
            out[2] = t * dir[2] + origin[2];
        }
        true
    }

    pub fn triangle_to_plane_equation(p1: &[f32; 3], p2: &[f32; 3], p3: &[f32; 3], out: &mut [f32; 4]) {
        let p2z2 = p2[2];
        let p3z2 = p3[2];
        let t0 = (p2z2 - p3z2) * p1[1];
        let p1z2 = p1[2];
        out[0] = (p3z2 - p1z2) * p2[1] + t0 + (p1z2 - p2z2) * p3[1];
        let p2x = p2[0];
        let p3x = p3[0];
        let t1 = (p2x - p3x) * p1[2];
        let p1x = p1[0];
        out[1] = (p3x - p1x) * p2[2] + t1 + (p1x - p2x) * p3[2];
        let p2y = p2[1];
        let p3y = p3[1];
        let t2 = (p2y - p3y) * p1[0];
        let p1y = p1[1];
        out[2] = (p3y - p1y) * p2[0] + t2 + (p1y - p2y) * p3[0];
        let p3y2 = p3[1];
        let p3z = p3[2];
        let p2y2 = p2[1];
        let p2z = p2[2];
        let t3 = -((p2y2 * p3z - p3y2 * p2z) * p1[0]);
        let p1y2 = p1[1];
        let p1z = p1[2];
        out[3] = t3 - (p3y2 * p1z - p3z * p1y2) * p2[0] - (p2z * p1y2 - p2y2 * p1z) * p3[0];
    }

    pub fn point_distance_to_ray(point: &[f32; 3], origin: &[f32; 3], dir: &[f32; 3]) -> f32 {
        let dx_dir = dir[0];
        let dy_dir = dir[1];
        let ox = origin[0];
        let oy = origin[1];
        let dz_dir = dir[2];
        let dot0 = dx_dir * ox + dy_dir * oy + dz_dir * origin[2];
        let px = point[0];
        let py = point[1];
        let dpx = dx_dir * px;
        let t = (dy_dir * py + dpx + dz_dir * point[2] - dot0) / (dx_dir * dx_dir + dy_dir * dy_dir + dz_dir * dz_dir);
        let proj_y = dy_dir * t + oy;
        let tz = t * dz_dir;
        let proj_x = ox + t * dx_dir;
        let proj_z = origin[2] + tz;
        let dy = py - proj_y;
        let dy2 = dy * dy;
        let dx = px - proj_x;
        let dz = point[2] - proj_z;
        let dz2 = dz * dz;
        sqrtss(dx * dx + dy2 + dz2)
    }

    /// Distance in the plane: 0 inside, the distance to the side in the bands, to the corner outside them.
    pub fn point_distance_to_rectangle(p: &[f32; 2], rmin: &[f32; 2], rmax: &[f32; 2]) -> f32 {
        let px = p[0];
        let mut xmin = rmin[0];
        let nearest_y;
        if xmin > px {
            let py = p[1];
            let a = rmin[1];
            if a > py {
                nearest_y = a;
            } else {
                let b = rmax[1];
                if !(py > b) {
                    return xmin - px;
                }
                nearest_y = b;
            }
        } else {
            xmin = rmax[0];
            let py2 = p[1];
            if px > xmin {
                let a = rmin[1];
                if a > py2 {
                    nearest_y = a;
                } else {
                    let b = rmax[1];
                    if !(py2 > b) {
                        return px - xmin;
                    }
                    nearest_y = b;
                }
            } else {
                let a = rmin[1];
                if a > py2 {
                    return a - py2;
                }
                let dy = rmax[1];
                if py2 > dy {
                    return py2 - dy;
                }
                return 0.0;
            }
        }
        let dy2 = p[1] - nearest_y;
        let dx2 = px - xmin;
        sqrtss(dx2 * dx2 + dy2 * dy2)
    }

    /// Plane (a, b, c, d). Parallel ray: true only if the origin lies on the plane (|dist| < 0.01), and then returns the origin; false zeroes the output.
    pub fn ray_intersects_plane(
        origin: &[f32; 3],
        dir: &[f32; 3],
        plane: &[f32; 4],
        out: Option<&mut [f32; 3]>,
    ) -> bool {
        let a = plane[0];
        let ox = origin[0];
        let ax = a * ox;
        let partial = origin[1] * plane[1] + ax;
        let c = plane[2];
        let dist = c * origin[2] + partial + plane[3];
        let dx = dir[0];
        let adx = a * dx;
        let denom = dir[2] * c + (adx + dir[1] * plane[1]);
        if denom.abs() < 0.01 {
            if dist.abs() < 0.01 {
                if let Some(out) = out {
                    *out = *origin;
                }
                return true;
            }
            if let Some(out) = out {
                *out = [0.0; 3];
            }
            return false;
        }
        if let Some(out) = out {
            let t = -dist / denom;
            out[0] = ox + dx * t;
            out[1] = dir[1] * t + origin[1];
            out[2] = t * dir[2] + origin[2];
        }
        true
    }

    /// 2D cross product of `dir` with `p - origin`: its sign gives the side.
    pub fn point_relative_to_ray_2d(p: &[f32; 2], origin: &[f32; 2], dir: &[f32; 2]) -> f32 {
        let dx = p[0] - origin[0];
        let dy = p[1] - origin[1];
        dir[1] * dx - dir[0] * dy
    }

    /// Minimum is inclusive, maximum exclusive.
    pub fn point_in_rectangle_2d(p: &[f32; 2], rmin: &[f32; 2], rmax: &[f32; 2]) -> bool {
        let px = p[0];
        if px >= rmin[0] && rmax[0] > px {
            let py = p[1];
            if !(py >= rmin[1]) {
                return false;
            }
            return rmax[1] > py;
        }
        false
    }

    /// Reads vertex 0 even when `count` <= 0.
    pub fn get_bounding_box_of_vertices(verts: &[[f32; 3]], count: i32, bmin: &mut [f32; 3], bmax: &mut [f32; 3]) {
        *bmin = verts[0];
        *bmax = verts[0];
        for v in verts.iter().take(count.max(0).wrap::<usize>()).skip(1) {
            for k in 0..3 {
                if bmin[k] > v[k] {
                    bmin[k] = v[k];
                }
            }
            for k in 0..3 {
                if v[k] > bmax[k] {
                    bmax[k] = v[k];
                }
            }
        }
    }

    pub fn get_bounding_box_of_vertices_2d(verts: &[[f32; 2]], count: i32, bmin: &mut [f32; 2], bmax: &mut [f32; 2]) {
        *bmin = verts[0];
        *bmax = verts[0];
        for v in verts.iter().take(count.max(0).wrap::<usize>()).skip(1) {
            for k in 0..2 {
                if bmin[k] > v[k] {
                    bmin[k] = v[k];
                }
            }
            for k in 0..2 {
                if v[k] > bmax[k] {
                    bmax[k] = v[k];
                }
            }
        }
    }

    /// Boxes (min1, max1) and (min2, max2), open. When `out_min` is given, `out_max` must be given too: it is `expect`ed rather than checked for null.
    pub fn bounding_boxes_intersect(
        min1: &[f32; 3],
        max1: &[f32; 3],
        min2: &[f32; 3],
        max2: &[f32; 3],
        out_min: Option<&mut [f32; 3]>,
        out_max: Option<&mut [f32; 3]>,
    ) -> bool {
        let min1_x = min1[0];
        if min1_x >= max2[0] {
            return false;
        }
        let min2_x = min2[0];
        if min2_x >= max1[0] || min1[1] >= max2[1] || min2[1] >= max1[1] || min1[2] >= max2[2] || min2[2] >= max1[2] {
            return false;
        }
        let Some(out_min) = out_min else { return true };
        out_min[0] = if min1_x > min2_x { min1[0] } else { min2[0] };
        out_min[1] = if min1[1] > min2[1] { min1[1] } else { min2[1] };
        out_min[2] = if min1[2] > min2[2] { min1[2] } else { min2[2] };
        let out_max = out_max.expect("BoundingBoxesIntersect: o original grava a6 sem testar");
        out_max[0] = if max2[0] > max1[0] { max1[0] } else { max2[0] };
        out_max[1] = if max2[1] > max1[1] { max1[1] } else { max2[1] };
        out_max[2] = if max2[2] > max1[2] { max1[2] } else { max2[2] };
        true
    }

    /// Computes (a1 - a2) x (a3 - a2), without normalizing.
    pub fn get_normal_to_triangle(p1: &[f32; 3], p2: &[f32; 3], p3: &[f32; 3], out: &mut [f32; 3]) {
        let p2_x = p2[0];
        let p2_y = p2[1];
        let edge_a_x = p3[0] - p2_x;
        let edge_a_y = p3[1] - p2_y;
        let edge_a_z = p3[2] - p2[2];
        let edge_b_x = p1[0] - p2_x;
        let edge_b_y = p1[1] - p2_y;
        let edge_b_z = p1[2] - p2[2];
        let cross_a = edge_a_z * edge_b_x;
        let cross_b = edge_b_x * edge_a_y;
        out[0] = edge_a_y * edge_b_z - edge_a_z * edge_b_y;
        out[1] = cross_a - edge_b_z * edge_a_x;
        out[2] = edge_b_y * edge_a_x - cross_b;
    }

    /// Keeps a known quirk: returns the magnitude of the cross product without dividing by 2.
    pub fn get_area_of_triangle(p1: &[f32; 3], p2: &[f32; 3], p3: &[f32; 3]) -> f32 {
        let p2_y = p2[1];
        let d1_y = p1[1] - p2_y;
        let d1_x = p1[0] - p2[0];
        let d1_z = p1[2] - p2[2];
        let d2_x = p3[0] - p2[0];
        let d2_z = p3[2] - p2[2];
        let d2_y = p3[1] - p2_y;
        let cross_x = d1_z * d2_x - d2_z * d1_x;
        let term_a = d1_y * d2_z;
        let term_b = d1_x * d2_y;
        let term_c = d2_x * d1_y;
        let cross_z = term_a - d2_y * d1_z;
        let cross_y = term_b - term_c;
        let cross_x_sq = cross_x * cross_x;
        let cross_y_sq = cross_y * cross_y;
        sqrtss(cross_z * cross_z + cross_x_sq + cross_y_sq)
    }

    pub fn point_and_vector_to_plane_equation(point: &[f32; 3], normal: &[f32; 3], out: &mut [f32; 4]) {
        out[0] = normal[0];
        out[1] = normal[1];
        out[2] = normal[2];
        out[3] = -(normal[0] * point[0] + normal[1] * point[1] + normal[2] * point[2]);
    }

    /// Takes the vector to length `len`; with a length <= 0.01 it does not change it.
    pub fn scale_vector_2d(v: &mut [f32; 2], len: f32) {
        let cur_len = sqrtss(v[0] * v[0] + v[1] * v[1]);
        if cur_len > 0.01 {
            let scale = len / cur_len;
            v[0] *= scale;
            v[1] *= scale;
        }
    }

    /// Rotates `point` around `center` in the axis's plane: 0 = (y, z), 1 = (x, z), other = (x, y).
    /// Only writes the two components of the plane into `out`.
    pub fn rotate_point(center: &[f32; 3], point: &[f32; 3], angle: f32, axis: i32, out: &mut [f32; 3]) {
        let (ax_a, ax_b) = match axis {
            0 => (1usize, 2usize),
            1 => (0, 2),
            _ => (0, 1),
        };
        let center_a = center[ax_a];
        let rel_a = point[ax_a] - center_a;
        let center_b = center[ax_b];
        let rel_b = point[ax_b] - center_b;
        let (s, c) = sincosf(angle);
        let rot_a = rel_a * c - rel_b * s;
        let sin_part = rel_a * s;
        let rot_b = rel_b * c + sin_part;
        out[ax_a] = rot_a + center_a;
        out[ax_b] = rot_b + center_b;
    }

    /// Sutherland-Hodgman against the edge start->end: keeps the side with cross product >= 0.
    /// Writes at most `max` points into `out` and the count into `count`.
    /// If a segment is parallel to the edge, the cut point reuses the previous intersection value, starting from zero.
    pub fn clip_polygon_to_edge_2d(
        start: &[f32; 2],
        end: &[f32; 2],
        poly: &[[f32; 2]],
        n: i32,
        out: &mut [[f32; 2]],
        max: i32,
        count: &mut i32,
    ) {
        *count = 0;
        if n <= 0 {
            return;
        }
        let edge_dx = end[0] - start[0];
        let edge_dy = end[1] - start[1];
        let edge_dir = [edge_dx, edge_dy];
        let mut prev = (n - 1).wrap::<usize>();
        let last = poly[prev];
        let mut prev_inside = (last[0] - start[0]) * edge_dy - (last[1] - start[1]) * edge_dx >= 0.0;
        let mut l80 = [0f32; 2];
        let push = |out: &mut [[f32; 2]], count: &mut i32, p: [f32; 2]| {
            if *count < max {
                out[(*count).wrap::<usize>()] = p;
                *count += 1;
            }
        };
        for i in 0..n.wrap::<usize>() {
            let cur_x = poly[i][0];
            let cur_y = poly[i][1];
            let edge_dy_cur = end[1] - start[1];
            let edge_dx_cur = end[0] - start[0];
            let rel_y = cur_y - start[1];
            let cross = (cur_x - start[0]) * edge_dy_cur - rel_y * edge_dx_cur;
            let inside = cross >= 0.0;
            if inside {
                if !prev_inside {
                    let l72 = [cur_x - poly[prev][0], cur_y - poly[prev][1]];
                    Self::rays_intersect_2d(&poly[prev], &l72, start, &edge_dir, Some(&mut l80));
                    push(out, count, l80);
                }
                push(out, count, poly[i]);
            } else if prev_inside {
                let l72 = [cur_x - poly[prev][0], cur_y - poly[prev][1]];
                Self::rays_intersect_2d(&poly[prev], &l72, start, &edge_dir, Some(&mut l80));
                push(out, count, l80);
            }
            prev = i;
            prev_inside = inside;
        }
    }

    /// Clips `poly` (n points) by each edge of `clip` (m points), in a 40-entry stack buffer; the count is limited to `max`.
    /// `out` first receives the whole `poly` (without a limit).
    pub fn clip_polygon_to_polygon_2d(
        poly: &[[f32; 2]],
        n: i32,
        clip: &[[f32; 2]],
        m: i32,
        out: &mut [[f32; 2]],
        max: i32,
        count: &mut i32,
    ) {
        *count = n;
        let copied = n.max(0).wrap::<usize>();
        out[..copied].copy_from_slice(&poly[..copied]);
        let mut l376 = [[0f32; 2]; 40];
        let mut prev = m - 1;
        for i in 0..m {
            let mut l380 = 0i32;
            Self::clip_polygon_to_edge_2d(
                &clip[prev.wrap::<usize>()],
                &clip[i.wrap::<usize>()],
                out,
                *count,
                &mut l376,
                40,
                &mut l380,
            );
            let clamped = if l380 > max { max } else { l380 };
            *count = clamped;
            if clamped > 0 {
                out[..clamped.wrap::<usize>()].copy_from_slice(&l376[..clamped.wrap::<usize>()]);
            }
            prev = i;
        }
    }
}
