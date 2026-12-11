use super::*;

/// A terrain whose altitude at vertex (x, z) is `10 * z + x`, written with `out[o + c * col]` and `o += row` per row.
fn terrain(q: &GridRect<i32>, out: &mut [f32], row: i64, col: i64) {
    let mut o = 0i64;
    for z in q.y1..=q.y2 {
        for (c, x) in (q.x1..=q.x2).enumerate() {
            out[(o + c.wrap::<i64>() * col).wrap::<usize>()] = (10 * z + x).to_f32_lossy();
        }
        o += row;
    }
}

/// With a view rotation whose stride is -1 (the zoom and rotation change sets the
/// stride to 0xffffffff) the heights land below the start element, as the original's pointer
/// arithmetic puts them; the port sliced from the start element and panicked (index -1).
#[test]
fn negative_strides_write_below_the_base() {
    let mut out = vec![-1.0f32; 12];
    read_altitudes_strided(&terrain, &[1, 0, 2, 1], &mut out, 2, 4, -1);
    assert_eq!(out, vec![-1.0, 2.0, 1.0, -1.0, -1.0, 12.0, 11.0, -1.0, -1.0, -1.0, -1.0, -1.0]);
}

/// Positive strides give what the direct call gives; an empty rect writes nothing.
#[test]
fn positive_strides_and_empty_rect() {
    let mut a = vec![0.0f32; 12];
    let mut b = vec![0.0f32; 12];
    read_altitudes_strided(&terrain, &[0, 0, 3, 2], &mut a, 0, 4, 1);
    terrain(&rect(&[0, 0, 3, 2]), &mut b, 4, 1);
    assert_eq!(a, b);
    let mut c = vec![7.0f32; 4];
    read_altitudes_strided(&terrain, &[2, 0, 1, 0], &mut c, 0, 1, 1);
    assert_eq!(c, vec![7.0; 4]);
}
