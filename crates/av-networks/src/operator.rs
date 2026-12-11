//! Matrix product of two 4x4 matrices. The type and the `*` trait both belong to other crates, so the operator is provided as the free function [`mul`].

use av_iface::types::Matrix4;

/// Computes the row-major product `r[i][j] = ((a[i][0]*b[0][j] + a[i][1]*b[1][j]) + a[i][2]*b[2][j]) + a[i][3]*b[3][j]`, using one scalar multiply and one add per step with no fused multiply-add.
/// The result is built fresh and returned by value.
/// Some sums list their operands in swapped order. Float addition is commutative, so the bits are unchanged.
/// A NaN produced by an invalid operation (0*inf, inf-inf) takes its bit pattern from the host's floating-point hardware, so it may differ across platforms.
pub fn mul(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    let mut r = [[0.0f32; 4]; 4];
    for (i, row) in r.iter_mut().enumerate() {
        let ai = &a.m[i];
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = ai[0] * b.m[0][j] + ai[1] * b.m[1][j] + ai[2] * b.m[2][j] + ai[3] * b.m[3][j];
        }
    }
    Matrix4 { m: r }
}
