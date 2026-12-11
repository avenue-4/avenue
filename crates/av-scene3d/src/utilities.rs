//! Math helpers for triangle normals, the "align" frames used by automata, particles and shadows, and random directions.
//! `Vector3` is `[f32; 3]`; `Matrix3` is `[f32; 9]`, row-major (elements 0, 1, 2 / 3, 4, 5 / 6, 7, 8). Float operations are kept in a fixed evaluation order; the `0.0 * x` terms stay because they decide the sign of zeros.

use framework::cast::*;
use framework::random::Random;

pub type Vector3 = [f32; 3];
pub type Matrix3 = [f32; 9];

/// Returns the sum of the projected trapezoid areas per axis, i.e. twice the area-weighted normal. The result is not normalised.
pub fn triangle_double_area_normal(p1: &Vector3, p2: &Vector3, p3: &Vector3) -> Vector3 {
    let axis = |a: usize, b: usize| {
        let s = (p1[a] - p2[a]) * (p1[b] + p2[b]);
        let s = (p2[a] - p3[a]) * (p2[b] + p3[b]) + s;
        (p1[b] + p3[b]) * (p3[a] - p1[a]) + s
    };
    [axis(1, 2), axis(2, 0), axis(0, 1)]
}

/// Draws two values in [-1, 1] and returns the normalised vector. The rejection test is written inverted (`if (!(len2 > 1)) break; while (len2 < 0.0001)`), so the first sample is always accepted: exactly two draws per call, and a zero vector divides by zero.
pub fn random_direction2(rng: &mut Random) -> [f32; 2] {
    let x = rng.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
    let y = rng.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
    let l = x * x + y * y;
    let k = 1.0 / l.sqrt();
    [x * k, k * y]
}

/// Draws three values per try and retries while `len2 > 1` or `len2 < 0.0001` (the second test is done in double precision).
pub fn random_direction3(rng: &mut Random) -> Vector3 {
    loop {
        let x = rng.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
        let y = rng.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
        let z = rng.random_double_range_uniform(-1.0, 1.0).to_f32_lossy();
        let l = x * x + y * y + z * z;
        if !(l > 1.0) && !(f64::from(l) < 0.0001) {
            let k = 1.0 / l.sqrt();
            return [x * k, y * k, k * z];
        }
    }
}

/// Builds a frame with column 2 = `d`, column 0 the horizontal perpendicular to it, and column 1 their product.
pub fn align_z_to_dir_with_y_up(d: &Vector3) -> Matrix3 {
    let mut m = [0.0f32; 9];
    m[2] = d[0];
    m[5] = d[1];
    m[8] = d[2];
    let (x, z) = (d[0], d[2]);
    let l = (z * z + 0.0 + x * x).sqrt();
    if l > -0.0 {
        let k = -1.0 / l;
        let a = z * k;
        let b = -a;
        let c = 0.0 * k;
        let e = x * k;
        m[0] = b;
        m[3] = c;
        m[6] = e;
        m[1] = e * d[1] - c * d[2];
        m[4] = b * d[2] - e * d[0];
        m[7] = a * d[1] + c * d[0];
    } else {
        m[0] = 0.0;
        m[3] = 0.0;
        m[6] = 1.0;
        m[1] = 1.0;
        m[4] = 0.0;
        m[7] = 0.0;
    }
    m
}

/// Builds a frame with column 0 = `d` (Y-up variant).
pub fn align_x_to_dir_with_y_up(d: &Vector3) -> Matrix3 {
    let mut m = [0.0f32; 9];
    m[0] = d[0];
    m[3] = d[1];
    m[6] = d[2];
    let (x, z) = (d[0], d[2]);
    let l = (z * z + 0.0 + x * x).sqrt();
    if l > 0.0 {
        let k = 1.0 / l;
        let a = z * k;
        let b = -a;
        let c = 0.0 * k;
        let e = x * k;
        m[2] = b;
        m[5] = c;
        m[8] = e;
        m[1] = c * d[2] - e * d[1];
        m[4] = a * d[2] + e * d[0];
        m[7] = b * d[1] - c * d[0];
    } else {
        m[1] = 0.0;
        m[2] = 1.0;
        m[4] = 0.0;
        m[5] = 0.0;
        m[7] = 1.0;
        m[8] = 0.0;
    }
    m
}

/// Builds a frame with column 1 = `d`; the other two columns are built from the larger of |x| and |z|.
pub fn align_y_to_dir(d: &Vector3) -> Matrix3 {
    let mut m = [0.0f32; 9];
    m[1] = d[0];
    m[4] = d[1];
    m[7] = d[2];
    let (x, y, z) = (d[0], d[1], d[2]);
    let nx = -x;
    let ax = if x < 0.0 { nx } else { x };
    let az = if z < 0.0 { -z } else { z };
    if ax > az {
        let k = 1.0 / (y * y + x * x + 0.0).sqrt();
        let a = y * k;
        let b = nx * k;
        let c = k * 0.0;
        m[2] = z * b - y * c;
        m[8] = y * a - x * b;
        m[0] = a;
        m[3] = b;
        m[5] = x * c - z * a;
        m[6] = c;
    } else {
        let k = 1.0 / (z * z + 0.0 + y * y).sqrt();
        let a = k * -0.0;
        let b = z * k;
        let nb = -b;
        let c = k * y;
        m[0] = y * c + b * z;
        m[3] = z * a - x * c;
        m[6] = nb * x - y * a;
        m[2] = a;
        m[5] = nb;
        m[8] = c;
    }
    m
}

/// Same construction as the Z-to-direction frame, but its rows hold the columns (row 2 = `d`).
pub fn align_dir_to_z_with_y_up(d: &Vector3) -> Matrix3 {
    let mut m = [0.0f32; 9];
    m[6] = d[0];
    m[7] = d[1];
    m[8] = d[2];
    let (x, z) = (d[0], d[2]);
    let l = (z * z + 0.0 + x * x).sqrt();
    if l > -0.0 {
        let k = -1.0 / l;
        let a = z * k;
        let b = -a;
        let c = 0.0 * k;
        let e = x * k;
        m[0] = b;
        m[1] = c;
        m[2] = e;
        m[3] = e * d[1] - c * d[2];
        m[4] = b * d[2] - e * d[0];
        m[5] = a * d[1] + c * d[0];
    } else {
        m[0] = 0.0;
        m[1] = 0.0;
        m[2] = 1.0;
        m[3] = 1.0;
        m[4] = 0.0;
        m[5] = 0.0;
    }
    m
}

/// Builds a frame with row 0 = `d`.
pub fn align_dir_to_x_with_y_up(d: &Vector3) -> Matrix3 {
    let mut m = [0.0f32; 9];
    m[0] = d[0];
    m[1] = d[1];
    m[2] = d[2];
    let (x, z) = (d[0], d[2]);
    let l = (z * z + 0.0 + x * x).sqrt();
    if l > 0.0 {
        let k = 1.0 / l;
        let a = z * k;
        let b = -a;
        let c = 0.0 * k;
        let e = x * k;
        m[6] = b;
        m[7] = c;
        m[8] = e;
        m[3] = c * d[2] - e * d[1];
        m[4] = a * d[2] + e * d[0];
        m[5] = b * d[1] - c * d[0];
    } else {
        m[3] = 0.0;
        m[4] = 0.0;
        m[5] = 1.0;
        m[6] = 1.0;
        m[7] = 0.0;
        m[8] = 0.0;
    }
    m
}

/// Zero constant (+0.0), read back as an f32 unchanged.
pub const SCENE_K_ZERO: f32 = 0.0;
/// One constant (1.0).
pub const SCENE_K_ONE: f32 = 1.0;

/// The vector members used by the audio code, using the shared value type [`av_iface::types::Vector3`] (x at offset 0, y at 4, z at 8). Copy and assignment are plain member copies; the `(float, float, float)` constructor is [`av_iface::types::Vector3::new`].
pub trait Vector3Ops: Sized {
    /// Default constructor: each component is zero (`SCENE_K_ZERO`).
    fn zero() -> Self;
    /// Copies the three components in order (x, y, z).
    fn copy_of(other: &Self) -> Self;
    /// Copies the three components in order (x, y, z) and returns the receiver.
    fn assign(&mut self, other: &Self) -> &mut Self;
    /// Mutable access to component `i` (0 = x, 1 = y, 2 = z). Unlike unchecked indexing, an index outside 0..=2 panics here to keep memory safe.
    fn at_mut(&mut self, i: i32) -> &mut f32;
    /// Read-only access to component `i` (0 = x, 1 = y, 2 = z). An index outside 0..=2 panics rather than reading past the vector.
    fn at(&self, i: i32) -> f32;
    /// Returns the Euclidean length, computed as `sqrt(x*x + y*y + z*z)` in f32, summed left to right. The square root is taken directly with no extra handling.
    fn get_length(&self) -> f32;
    /// Scales the vector to unit length: computes `k = SCENE_K_ONE / length` and multiplies each component by `k`. No zero guard: a zero vector becomes NaN (1/0 = inf, inf*0).
    fn normalize(&mut self) -> &mut Self;
}

impl Vector3Ops for av_iface::types::Vector3 {
    fn zero() -> Self {
        Self { x: SCENE_K_ZERO, y: SCENE_K_ZERO, z: SCENE_K_ZERO }
    }

    fn copy_of(other: &Self) -> Self {
        Self { x: other.x, y: other.y, z: other.z }
    }

    fn assign(&mut self, other: &Self) -> &mut Self {
        self.x = other.x;
        self.y = other.y;
        self.z = other.z;
        self
    }

    fn at_mut(&mut self, i: i32) -> &mut f32 {
        match i {
            0 => &mut self.x,
            1 => &mut self.y,
            2 => &mut self.z,
            _ => panic!("cS3DVector3::operator[]: index {i} outside the vector"),
        }
    }

    fn at(&self, i: i32) -> f32 {
        match i {
            0 => self.x,
            1 => self.y,
            2 => self.z,
            _ => panic!("cS3DVector3::operator[] const: index {i} outside the vector"),
        }
    }

    fn get_length(&self) -> f32 {
        let s = self.x * self.x + self.y * self.y + self.z * self.z;
        s.sqrt()
    }

    fn normalize(&mut self) -> &mut Self {
        let k = SCENE_K_ONE / self.get_length();
        self.x *= k;
        self.y *= k;
        self.z *= k;
        self
    }
}
