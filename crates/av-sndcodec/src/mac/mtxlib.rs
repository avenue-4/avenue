//! The 4x4 float matrix used by the 3D listener: 16 floats, with row `i` starting at byte offset `16 * i`. `vector4` is 4 floats.

use framework::x86_libm;

pub type Matrix44 = [f32; 16];

/// Rotates the matrix by `rad` radians about the x, y or z axis (`'x'/'X'`, `'y'/'Y'`, `'z'/'Z'`), using the platform's sin/cos routine. Any other axis leaves the 3x3 part as it was.
/// The result is written into the caller's matrix.
pub fn rotate_rad_matrix44(m: &mut Matrix44, axis: u8, rad: f32) {
    let (sn, c) = x86_libm::sincosf(rad);
    match i32::from(axis.cast_signed()).wrapping_sub(0x58) {
        0 | 32 => {
            m[0] = 1.0;
            m[1] = 0.0;
            m[2] = 0.0;
            m[4] = 0.0;
            m[5] = c;
            m[6] = sn;
            m[8] = 0.0;
            m[9] = -sn;
            m[10] = c;
        }
        1 | 33 => {
            m[0] = c;
            m[1] = 0.0;
            m[2] = -sn;
            m[4] = 0.0;
            m[5] = 1.0;
            m[6] = 0.0;
            m[8] = sn;
            m[9] = 0.0;
            m[10] = c;
        }
        2 | 34 => {
            m[0] = c;
            m[1] = sn;
            m[2] = 0.0;
            m[4] = -sn;
            m[5] = c;
            m[6] = 0.0;
            m[8] = 0.0;
            m[9] = 0.0;
            m[10] = 1.0;
        }
        _ => {}
    }
    m[3] = 0.0;
    m[7] = 0.0;
    m[11] = 0.0;
    m[12] = 0.0;
    m[13] = 0.0;
    m[14] = 0.0;
    m[15] = 1.0;
}

/// Multiplies the matrix by a vector, computing `v.x*row0 + v.y*row1 + v.z*row2 + v.w*row3`. The sum is accumulated left to right as `((x*r0 + y*r1) + z*r2) + w*r3`, with each product rounded to `f32`.
pub fn mul_matrix44_vector4(m: &Matrix44, v: &[f32; 4]) -> [f32; 4] {
    let mut r = [0f32; 4];
    for (k, o) in r.iter_mut().enumerate() {
        let a = v[1] * m[4 + k] + v[0] * m[k];
        let b = v[2] * m[8 + k] + a;
        *o = v[3] * m[12 + k] + b;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations_place_sin_and_cos_per_axis() {
        let (s, c) = x86_libm::sincosf(0.5);
        let mut m = [9.0f32; 16];
        rotate_rad_matrix44(&mut m, b'y', 0.5);
        assert_eq!(m, [c, 0.0, -s, 0.0, 0.0, 1.0, 0.0, 0.0, s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0]);
        rotate_rad_matrix44(&mut m, b'X', 0.5);
        assert_eq!(&m[..11], &[1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c]);
        rotate_rad_matrix44(&mut m, b'z', 0.5);
        assert_eq!(&m[..11], &[c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0]);
        let mut m = [9.0f32; 16];
        rotate_rad_matrix44(&mut m, b'q', 0.5);
        assert_eq!(m, [9.0, 9.0, 9.0, 0.0, 9.0, 9.0, 9.0, 0.0, 9.0, 9.0, 9.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn matrix_times_vector_combines_rows() {
        let m: Matrix44 = std::array::from_fn(framework::cast::ToFloat::to_f32_lossy);
        assert_eq!(mul_matrix44_vector4(&m, &[1.0, 0.0, 0.0, 0.0]), [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(mul_matrix44_vector4(&m, &[0.0, 0.0, 0.0, 1.0]), [12.0, 13.0, 14.0, 15.0]);
        assert_eq!(mul_matrix44_vector4(&m, &[1.0, 2.0, 3.0, 4.0]), [80.0, 90.0, 100.0, 110.0]);
    }
}
