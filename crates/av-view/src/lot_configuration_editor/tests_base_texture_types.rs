use super::*;

/// Collapse loop: the index advances with 32-bit wraparound and an unsigned comparison, and an erase keeps the current index in place. The loop runs while more than one entry remains past the current index. One early branch bypasses the loop entirely.
#[test]
fn collapse_follows_disassembly() {
    let mut v = vec![20, 0xffff_ffff, 12, 16, 10, 0xffff_fffd, 14];
    collapse_lot_base_texture_types(&mut v);
    assert_eq!(v, [10, 16, 0xffff_fffd, 0xffff_ffff]);
    let mut one = vec![7];
    collapse_lot_base_texture_types(&mut one);
    assert_eq!(one, [7]);
    let mut same = vec![3, 3, 8, 7];
    collapse_lot_base_texture_types(&mut same);
    assert_eq!(same, [3, 8]);
}

#[test]
fn fallback_thumbnail_is_red_32x32() {
    let b = red_fallback_thumbnail();
    let g = b.clone();
    assert_eq!(g.width(), 32);
    assert_eq!(g.height(), 32);
    // Type 3 is the native type: create_surfaces resolves it, so the type read back is not 3.
    let red = g.convert_rgb_value_to_native(255, 0, 0);
    assert_eq!(g.get_pixel(0, 0), red);
    assert_eq!(g.get_pixel(31, 31), red);
    assert!(thumbnail_for_grid(Some(&b)).is_some());
}
