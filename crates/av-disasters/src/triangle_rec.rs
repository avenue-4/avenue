//! One triangle of a building's mesh, collected when placing flames on the model: the running total of areas (the weight of the random pick), the unit normal, whether the face looks up, and which of x/z dominates the normal.

use av_iface::{Transform, Vector3};
use av_lib::geometry_utilities::GeometryUtilities;

/// The constant 1.0, the same in every unit.
const K_ONE: f32 = 1.0;

/// The up direction, (0, 0, 1).
pub const K_UP_VECTOR: Vector3 = Vector3::new(0.0, 0.0, 1.0);

/// Bound (pi/4 as f32) that the up-vector dot product of the normal is compared against in [`TriangleRec::facing_up`].
pub const FACING_UP_THRESHOLD: f32 = f32::from_bits(0x3f49_0fdb);

/// `TriangleRec`.
/// Unlike the original game, the transform and the three vertices are stored as borrows rather than
/// raw pointers (the vertices sit inside the mesh's vertex buffer);
/// the lifetime rule is the same.
#[derive(Clone, Copy, Debug)]
pub struct TriangleRec<'a> {
    /// The normal's dot with [`K_UP_VECTOR`] is above [`FACING_UP_THRESHOLD`].
    pub facing_up: bool,
    /// The caller's running total plus this triangle's area.
    pub cumulative_area: f32,
    /// A shared reference to an `Transform`.
    pub transform: &'a Transform,
    /// Shared references to the three vertices, which point into the mesh.
    pub v0: &'a Vector3,
    pub v1: &'a Vector3,
    pub v2: &'a Vector3,
    /// The unit normal of `(v1 - v0) x (v2 - v0)`.
    pub normal: Vector3,
    /// Dominant-axis index: `(|n.z| > |n.x|) + 2 * (n.z > n.x)`, where `|v|` is `v < 0 ? -v : v`.
    pub axis: u32,
}

impl<'a> TriangleRec<'a> {
    /// Computes every field in f32. The normal is written once, below, rather than zeroed first. `cumulative_area` is `area + area_before`, where `area` is the triangle's area. Comparisons with NaN are false, so a degenerate triangle gets a NaN normal, `facing_up` false and `axis` 0.
    pub fn new(area_before: f32, transform: &'a Transform, p0: &'a Vector3, p1: &'a Vector3, p2: &'a Vector3) -> Self {
        let area =
            GeometryUtilities::get_area_of_triangle(&[p0.x, p0.y, p0.z], &[p1.x, p1.y, p1.z], &[p2.x, p2.y, p2.z]);
        let cumulative_area = area + area_before;
        // The two edges from v0.
        let e1x = p1.x - p0.x;
        let e1y = p1.y - p0.y;
        let e1z = p1.z - p0.z;
        let e2x = p2.x - p0.x;
        let e2y = p2.y - p0.y;
        let e2z = p2.z - p0.z;
        // Cross product of the two edges.
        let ny = e1z * e2x - e2z * e1x;
        let nx = e1y * e2z - e2y * e1z;
        let nz = e1x * e2y - e2x * e1y;
        // Normalises the normal: divides 1 by its length, then scales each component.
        let inv = K_ONE / ((nx * nx + ny * ny) + nz * nz).sqrt();
        let normal = Vector3::new(inv * nx, inv * ny, inv * nz);
        // Dot product of the normal with the up vector, tested against pi/4 to decide whether the face looks up.
        let dot = K_UP_VECTOR.x * normal.x + normal.y * K_UP_VECTOR.y + K_UP_VECTOR.z * normal.z;
        let facing_up = dot > FACING_UP_THRESHOLD;
        let abs_x = if normal.x < 0.0 { -normal.x } else { normal.x };
        let abs_z = if normal.z < 0.0 { -normal.z } else { normal.z };
        let axis = u32::from(abs_z > abs_x) + 2 * u32::from(normal.z > normal.x);
        TriangleRec { facing_up, cumulative_area, transform, v0: p0, v1: p1, v2: p2, normal, axis }
    }
}
