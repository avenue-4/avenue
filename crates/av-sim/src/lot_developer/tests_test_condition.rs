use super::*;

// Checks the floor computation against `f32::floor` for the cell coordinates a lot can have (`x * 0.0625` over 0..1024 m in quarter-metre steps) and for the halfway values.
#[test]
fn floor_magic_is_floor() {
    for q in 0..4096 {
        let v = (q.to_f32_lossy() * 0.25) * 0.0625f32;
        assert_eq!(floor_magic(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
}
