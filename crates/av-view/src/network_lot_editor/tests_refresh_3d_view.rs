use super::*;

/// Builds the test region: bounds (0,0) to (3,3), a size of 4 by 4, `f20` set to 1, and four rows of one word each, with every word set to -1.
#[test]
fn refresh_region_matches_the_original_body() {
    let r = refresh_region();
    assert_eq!((r.bounds.x1, r.bounds.y1, r.bounds.x2, r.bounds.y2), (0, 0, 3, 3));
    assert_eq!(((u64::from(r.height)) << 32) | u64::from(r.width), 17_179_869_188);
    assert_eq!(r.row_word_count, 1);
    assert_eq!(r.rows, vec![vec![u32::MAX]; 4]);
}
