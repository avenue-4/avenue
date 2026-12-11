//! Lays flat triangles given on the map plane onto the terrain's drawn surface.
//!
//! Each input triangle is cut along the cell grid and along the diagonal every cell is drawn with, so each output
//! triangle lies inside a single terrain triangle and takes its heights from that triangle's plane. The paint
//! therefore follows every fold of the ground: it neither sinks into a ridge nor floats over a valley.

use framework::cast::*;

/// The most vertices one [`drape_triangles`] call produces. A few huge triangles cover the whole city many times
/// over, so the output is bounded independently of the input size; what does not fit is left out.
pub const MAX_DRAPED_VERTICES: usize = 3 << 19;

/// Pieces with a smaller area than this (square metres) are slivers left by the cuts and are dropped.
const MIN_AREA: f64 = 1e-7;

/// The terrain surface as it is drawn.
pub trait TerrainHeights {
    /// The number of cells along x and along z.
    fn cell_count(&self) -> (i32, i32);
    /// The side of a cell in metres (16 in the game).
    fn cell_size(&self) -> f32;
    /// The altitude of the grid vertex (`vx`, `vz`), with `vx` in `0..=cells x` and `vz` in `0..=cells z`.
    fn corner_altitude(&self, vx: i32, vz: i32) -> f32;
    /// Whether the cell is drawn split along the (1,0)-(0,1) diagonal rather than the (0,0)-(1,1) one.
    fn is_diagonal_flipped(&self, cx: i32, cz: i32) -> bool;
}

/// How a texture repeats over the ground.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct UvMap {
    /// The side of one repeat of the texture, in metres. When it is not positive every vertex gets `offset`.
    pub scale_m: f32,
    /// The rotation of the texture, in turns (1.0 is a full circle).
    pub turns: f32,
    /// The shift of the texture, in repeats.
    pub offset: [f32; 2],
}

impl Default for UvMap {
    /// One repeat per cell, not rotated and not shifted.
    fn default() -> Self {
        UvMap { scale_m: 16.0, turns: 0.0, offset: [0.0, 0.0] }
    }
}

impl UvMap {
    /// The texture coordinates of a place on the map.
    pub fn at(&self, x: f32, z: f32) -> (f32, f32) {
        let [u0, v0] = self.offset;
        if !(self.scale_m > 0.0) {
            return (u0, v0);
        }
        let (sin, cos) = (self.turns * std::f32::consts::TAU).sin_cos();
        ((x * cos + z * sin) / self.scale_m + u0, (z * cos - x * sin) / self.scale_m + v0)
    }
}

/// A corner of an input triangle: a place on the map in world metres and its colour.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InputVertex {
    pub x: f32,
    pub z: f32,
    /// Red, green, blue and alpha.
    pub rgba: [u8; 4],
}

/// A flat triangle to lay on the ground, and how its texture repeats.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InputTri {
    pub vertices: [InputVertex; 3],
    pub uv: UvMap,
}

/// A vertex of the draped mesh, laid out as the driver's position + diffuse + one texture coordinate format.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct PaintVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// The colour as the driver reads it: the bytes in memory are red, green, blue and alpha.
    pub diffuse: u32,
    pub u: f32,
    pub v: f32,
}

type Point = [f64; 2];

/// The part of the convex polygon `poly` where `side` is zero or positive. `side` must be linear.
fn clip(poly: &[Point], side: impl Fn(Point) -> f64) -> Vec<Point> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            out.push(a);
        }
        if (da > 0.0 && db < 0.0) || (da < 0.0 && db > 0.0) {
            let t = da / (da - db);
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    out
}

/// Twice the signed area of the triangle `a`, `b`, `c`.
fn cross(a: Point, b: Point, c: Point) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// The cells `first..=last` (inside `0..count`) that the span `lo..hi` overlaps; empty when it misses them all.
fn cell_span(lo: f64, hi: f64, size: f64, count: i32) -> std::ops::RangeInclusive<i32> {
    let first = (lo / size).floor().trunc_sat::<i32>().max(0);
    let last = (hi / size).ceil().trunc_sat::<i32>().saturating_sub(1).min(count - 1);
    first..=last
}

/// The smallest and largest value of one coordinate over the polygon.
fn extent(poly: &[Point], axis: usize) -> (f64, f64) {
    poly.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p[axis]), hi.max(p[axis])))
}

/// One input triangle being cut up: its corners and colours, for interpolation.
struct Source<'a> {
    tri: &'a InputTri,
    corners: [Point; 3],
    doubled_area: f64,
}

impl Source<'_> {
    /// The input colour at `p`, packed as [`PaintVertex::diffuse`].
    fn color_at(&self, p: Point) -> u32 {
        let [a, b, c] = self.corners;
        let w1 = cross(a, p, c) / self.doubled_area;
        let w2 = cross(a, b, p) / self.doubled_area;
        let w0 = 1.0 - w1 - w2;
        let [r, g, b, a] = std::array::from_fn(|k| {
            let [c0, c1, c2] = self.tri.vertices.map(|v| f64::from(v.rgba[k]));
            (w0 * c0 + w1 * c1 + w2 * c2).round().clamp(0.0, 255.0).trunc_sat::<u8>()
        });
        u32::from_le_bytes([r, g, b, a])
    }

    /// Appends the convex polygon `piece` as a fan, taking each height from `height`.
    // World coordinates and heights go to the vertex format's single precision.
    #[allow(clippy::cast_possible_truncation)]
    fn emit(&self, piece: &[Point], height: impl Fn(Point) -> f64, out: &mut Vec<PaintVertex>) {
        let vertex = |p: Point| {
            let (x, z) = (p[0] as f32, p[1] as f32);
            let (u, v) = self.tri.uv.at(x, z);
            PaintVertex { x, y: height(p) as f32, z, diffuse: self.color_at(p), u, v }
        };
        for pair in piece.windows(2).skip(1) {
            if cross(piece[0], pair[0], pair[1]).abs() * 0.5 < MIN_AREA || out.len() + 3 > MAX_DRAPED_VERTICES {
                continue;
            }
            out.extend([vertex(piece[0]), vertex(pair[0]), vertex(pair[1])]);
        }
    }
}

/// Cuts the part of an input triangle inside one cell along the cell's drawn diagonal and appends both halves.
fn drape_cell(
    terrain: &dyn TerrainHeights,
    source: &Source<'_>,
    inside: &[Point],
    (cx, cz): (i32, i32),
    out: &mut Vec<PaintVertex>,
) {
    let size = f64::from(terrain.cell_size());
    let (x0, z0) = (f64::from(cx) * size, f64::from(cz) * size);
    let corner = |dx, dz| f64::from(terrain.corner_altitude(cx + dx, cz + dz));
    let (h00, h10, h01, h11) = (corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1));
    let local = |p: Point| ((p[0] - x0) / size, (p[1] - z0) / size);
    // Each half is the side of the diagonal where `side * sign >= 0`, with the plane through its three corners.
    let mut half = |sign: f64, side: &dyn Fn(f64, f64) -> f64, plane: &dyn Fn(f64, f64) -> f64| {
        let piece = clip(inside, |p| {
            let (lx, lz) = local(p);
            sign * side(lx, lz)
        });
        source.emit(
            &piece,
            |p| {
                let (lx, lz) = local(p);
                plane(lx, lz)
            },
            out,
        );
    };
    if terrain.is_diagonal_flipped(cx, cz) {
        let side = |lx: f64, lz: f64| 1.0 - lx - lz;
        half(1.0, &side, &|lx, lz| h00 + (h10 - h00) * lx + (h01 - h00) * lz);
        half(-1.0, &side, &|lx, lz| h11 + (h01 - h11) * (1.0 - lx) + (h10 - h11) * (1.0 - lz));
    } else {
        let side = |lx: f64, lz: f64| lx - lz;
        half(1.0, &side, &|lx, lz| h00 + (h10 - h00) * lx + (h11 - h10) * lz);
        half(-1.0, &side, &|lx, lz| h00 + (h11 - h01) * lx + (h01 - h00) * lz);
    }
}

/// Lays the triangles on the terrain, returning a triangle list. Parts outside the city are cut away; triangles with
/// no area or a coordinate that is not finite are skipped. The output keeps the order of the input.
pub fn drape_triangles(terrain: &dyn TerrainHeights, triangles: &[InputTri]) -> Vec<PaintVertex> {
    let mut out = Vec::new();
    let (count_x, count_z) = terrain.cell_count();
    let size = f64::from(terrain.cell_size());
    if count_x <= 0 || count_z <= 0 || !(size > 0.0) {
        return out;
    }
    for tri in triangles {
        let corners = tri.vertices.map(|v| [f64::from(v.x), f64::from(v.z)]);
        if !corners.iter().flatten().all(|c| c.is_finite()) {
            continue;
        }
        let doubled_area = cross(corners[0], corners[1], corners[2]);
        if doubled_area.abs() * 0.5 < MIN_AREA {
            continue;
        }
        let source = Source { tri, corners, doubled_area };
        let (z_lo, z_hi) = extent(&corners, 1);
        // Row by row, so a long thin triangle only visits the cells it crosses.
        for cz in cell_span(z_lo, z_hi, size, count_z) {
            let top = f64::from(cz) * size;
            let row = clip(&clip(&corners, |p| p[1] - top), |p| top + size - p[1]);
            if row.is_empty() {
                continue;
            }
            let (x_lo, x_hi) = extent(&row, 0);
            for cx in cell_span(x_lo, x_hi, size, count_x) {
                if out.len() + 3 > MAX_DRAPED_VERTICES {
                    return out;
                }
                let left = f64::from(cx) * size;
                let inside = clip(&clip(&row, |p| p[0] - left), |p| left + size - p[0]);
                drape_cell(terrain, &source, &inside, (cx, cz), &mut out);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic terrain: heights by vertex and a diagonal choice by cell.
    struct Fake {
        cells: (i32, i32),
        height: fn(i32, i32) -> f32,
        flipped: fn(i32, i32) -> bool,
    }

    impl TerrainHeights for Fake {
        fn cell_count(&self) -> (i32, i32) {
            self.cells
        }
        fn cell_size(&self) -> f32 {
            16.0
        }
        fn corner_altitude(&self, vx: i32, vz: i32) -> f32 {
            assert!(vx >= 0 && vz >= 0 && vx <= self.cells.0 && vz <= self.cells.1, "vertex {vx} {vz}");
            (self.height)(vx, vz)
        }
        fn is_diagonal_flipped(&self, cx: i32, cz: i32) -> bool {
            assert!(cx >= 0 && cz >= 0 && cx < self.cells.0 && cz < self.cells.1, "cell {cx} {cz}");
            (self.flipped)(cx, cz)
        }
    }

    fn rough(vx: i32, vz: i32) -> f32 {
        270.0 + ((vx * 7 + vz * 13) % 11).to_f32_lossy() * 2.5
    }

    fn tri(points: [(f32, f32); 3]) -> InputTri {
        InputTri { vertices: points.map(|(x, z)| InputVertex { x, z, rgba: [10, 20, 30, 200] }), uv: UvMap::default() }
    }

    /// The height of the drawn surface of one cell's triangle, found from the triangle's three 3D corners.
    fn plane_height(corners: [[f64; 3]; 3], x: f64, z: f64) -> f64 {
        let [a, b, c] = corners;
        let flat = |p: [f64; 3]| [p[0], p[2]];
        let area = cross(flat(a), flat(b), flat(c));
        let w1 = cross(flat(a), [x, z], flat(c)) / area;
        let w2 = cross(flat(a), flat(b), [x, z]) / area;
        (1.0 - w1 - w2) * a[1] + w1 * b[1] + w2 * c[1]
    }

    /// Asserts that every output triangle sits in one terrain triangle and on its plane.
    fn assert_flush(terrain: &Fake, mesh: &[PaintVertex]) {
        assert_eq!(mesh.len() % 3, 0);
        for t in mesh.as_chunks::<3>().0 {
            let mid_x = f64::from(t[0].x + t[1].x + t[2].x) / 3.0;
            let mid_z = f64::from(t[0].z + t[1].z + t[2].z) / 3.0;
            let (cx, cz) = ((mid_x / 16.0).floor().trunc_sat::<i32>(), (mid_z / 16.0).floor().trunc_sat::<i32>());
            let (lx, lz) = (mid_x / 16.0 - f64::from(cx), mid_z / 16.0 - f64::from(cz));
            let p = |dx: i32, dz: i32| {
                let (vx, vz) = (cx + dx, cz + dz);
                [f64::from(vx) * 16.0, f64::from(terrain.corner_altitude(vx, vz)), f64::from(vz) * 16.0]
            };
            let ground = match (terrain.is_diagonal_flipped(cx, cz), lx + lz <= 1.0, lz >= lx) {
                (true, true, _) => [p(0, 0), p(1, 0), p(0, 1)],
                (true, false, _) => [p(1, 0), p(1, 1), p(0, 1)],
                (false, _, true) => [p(0, 0), p(0, 1), p(1, 1)],
                (false, _, false) => [p(0, 0), p(1, 0), p(1, 1)],
            };
            // The middle of the triangle and the middles of its sides are checked too: a triangle crossing a fold
            // could have all corners on the ground and still leave it in between.
            let mut samples: Vec<(f64, f64, f64)> =
                t.iter().map(|v| (f64::from(v.x), f64::from(v.y), f64::from(v.z))).collect();
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                let (a, b) = (samples[i], samples[j]);
                samples.push(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0));
            }
            samples.push((mid_x, f64::from(t[0].y + t[1].y + t[2].y) / 3.0, mid_z));
            for (x, y, z) in samples {
                let want = plane_height(ground, x, z);
                // Heights near 300 m carry f32 rounding of a few hundredths of a millimetre.
                assert!((y - want).abs() < 1e-4, "({x}, {z}): {y} against {want}");
            }
        }
    }

    /// The height of one mesh triangle above (`x`, `z`), when it covers that point.
    fn height_over(t: &[PaintVertex], x: f64, z: f64) -> Option<f64> {
        let corners = [0, 1, 2].map(|i| [f64::from(t[i].x), f64::from(t[i].y), f64::from(t[i].z)]);
        let [a, b, c] = corners.map(|p| [p[0], p[2]]);
        let area = cross(a, b, c);
        let w1 = cross(a, [x, z], c) / area;
        let w2 = cross(a, b, [x, z]) / area;
        (w1 >= -1e-9 && w2 >= -1e-9 && w1 + w2 <= 1.0 + 1e-9).then(|| plane_height(corners, x, z))
    }

    fn area(mesh: &[PaintVertex]) -> f64 {
        mesh.as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |v: PaintVertex| [f64::from(v.x), f64::from(v.z)];
                cross(p(t[0]), p(t[1]), p(t[2])).abs() * 0.5
            })
            .sum()
    }

    const BIG: [(f32, f32); 3] = [(3.0, 5.0), (90.0, 17.5), (31.0, 77.0)];

    fn input_area(p: [(f32, f32); 3]) -> f64 {
        let [a, b, c] = p.map(|(x, z)| [f64::from(x), f64::from(z)]);
        cross(a, b, c).abs() * 0.5
    }

    #[test]
    fn draped_mesh_lies_on_rough_ground_with_either_diagonal() {
        let splits: [fn(i32, i32) -> bool; 3] = [|_, _| false, |_, _| true, |x, z| (x + z) % 2 == 0];
        for flipped in splits {
            let terrain = Fake { cells: (8, 8), height: rough, flipped };
            let mesh = drape_triangles(&terrain, &[tri(BIG)]);
            assert!(!mesh.is_empty());
            assert_flush(&terrain, &mesh);
            assert!((area(&mesh) - input_area(BIG)).abs() < 1e-3, "{} {}", area(&mesh), input_area(BIG));
        }
    }

    #[test]
    fn paint_follows_the_fold_of_the_drawn_diagonal() {
        // One cell with only vertex (0,0) raised. The main diagonal runs from that vertex, so the centre is half way
        // up; the flipped diagonal joins two low vertices, so the centre is on the ground.
        let height: fn(i32, i32) -> f32 = |x, z| if x == 0 && z == 0 { 10.0 } else { 0.0 };
        let square = [tri([(0.0, 0.0), (16.0, 0.0), (16.0, 16.0)]), tri([(0.0, 0.0), (16.0, 16.0), (0.0, 16.0)])];
        for (flipped, centre) in [(false, 5.0f64), (true, 0.0)] {
            let terrain = Fake { cells: (1, 1), height, flipped: if flipped { |_, _| true } else { |_, _| false } };
            let mesh = drape_triangles(&terrain, &square);
            assert_flush(&terrain, &mesh);
            assert!((area(&mesh) - 256.0).abs() < 1e-3);
            // The paint's own surface at the cell centre, from every triangle that covers it.
            let surface: Vec<f64> = mesh.as_chunks::<3>().0.iter().filter_map(|t| height_over(t, 8.0, 8.0)).collect();
            assert!(!surface.is_empty());
            assert!(surface.iter().all(|y| (y - centre).abs() < 1e-4), "flipped {flipped}: {surface:?}");
        }
    }

    #[test]
    fn triangles_are_clipped_to_the_city() {
        let terrain = Fake { cells: (2, 2), height: rough, flipped: |_, _| false };
        // Covers the whole 32 m city and far beyond it.
        let mesh = drape_triangles(&terrain, &[tri([(-100.0, -100.0), (500.0, -100.0), (-100.0, 500.0)])]);
        assert!(mesh.iter().all(|v| (0.0..=32.0).contains(&v.x) && (0.0..=32.0).contains(&v.z)));
        assert!((area(&mesh) - 1024.0).abs() < 1e-3, "{}", area(&mesh));
        assert_flush(&terrain, &mesh);

        let outside = [
            tri([(-50.0, 1.0), (-20.0, 1.0), (-20.0, 20.0)]),
            tri([(40.0, 40.0), (60.0, 40.0), (40.0, 60.0)]),
            tri([(1.0, -90.0), (20.0, -90.0), (20.0, -40.0)]),
            tri([(1.0e30, 1.0), (1.1e30, 1.0), (1.0e30, 2.0e29)]),
            tri([(f32::NAN, 1.0), (5.0, 1.0), (5.0, 5.0)]),
            tri([(1.0, 1.0), (2.0, 2.0), (3.0, 3.0)]),
        ];
        assert_eq!(drape_triangles(&terrain, &outside), Vec::new());
    }

    #[test]
    fn colour_and_texture_coordinates_are_interpolated() {
        let terrain = Fake { cells: (4, 4), height: rough, flipped: |_, _| false };
        let uv = UvMap { scale_m: 8.0, turns: 0.25, offset: [0.5, -1.0] };
        let vertices = [
            InputVertex { x: 0.0, z: 0.0, rgba: [0, 0, 40, 255] },
            InputVertex { x: 48.0, z: 0.0, rgba: [240, 0, 40, 255] },
            InputVertex { x: 0.0, z: 48.0, rgba: [0, 240, 40, 0] },
        ];
        let mesh = drape_triangles(&terrain, &[InputTri { vertices, uv }]);
        for p in &mesh {
            let [r, g, b, a] = p.diffuse.to_le_bytes();
            assert!((f32::from(r) - p.x * 5.0).abs() <= 0.51, "{p:?}");
            assert!((f32::from(g) - p.z * 5.0).abs() <= 0.51, "{p:?}");
            assert!((f32::from(a) - (255.0 - p.z * 255.0 / 48.0)).abs() <= 0.51, "{p:?}");
            assert_eq!(b, 40);
            // A quarter turn maps (x, z) to (z, -x).
            assert!((p.u - (p.z / 8.0 + 0.5)).abs() < 1e-4 && (p.v - (-p.x / 8.0 - 1.0)).abs() < 1e-4, "{p:?}");
        }
        assert_eq!(UvMap { scale_m: 0.0, ..uv }.at(3.0, 4.0), (0.5, -1.0));
    }

    #[test]
    fn red_and_blue_are_not_swapped() {
        // The driver reads the colour as four normalised bytes in memory order: red, green, blue, alpha.
        let terrain = Fake { cells: (1, 1), height: rough, flipped: |_, _| false };
        for rgba in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            let mut input = tri([(1.0, 1.0), (10.0, 1.0), (1.0, 10.0)]);
            input.vertices = input.vertices.map(|v| InputVertex { rgba, ..v });
            let mesh = drape_triangles(&terrain, &[input]);
            assert!(!mesh.is_empty());
            assert!(mesh.iter().all(|v| v.diffuse.to_le_bytes() == rgba), "{rgba:?}: {mesh:?}");
        }
    }

    #[test]
    fn output_is_bounded() {
        let terrain = Fake { cells: (256, 256), height: rough, flipped: |_, _| false };
        let all = tri([(-10.0, -10.0), (9000.0, -10.0), (-10.0, 9000.0)]);
        let mesh = drape_triangles(&terrain, &[all; 8]);
        assert!(mesh.len() <= MAX_DRAPED_VERTICES && mesh.len() + 64 > MAX_DRAPED_VERTICES, "{}", mesh.len());
        assert_eq!(mesh.len() % 3, 0);
    }
}
