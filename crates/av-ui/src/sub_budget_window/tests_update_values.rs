//! The local funding purpose tree that the item IDs are chosen from.
use super::*;

#[test]
fn local_funding_purpose_tree() {
    // The comparison tree that the local funding purpose lookup searches.
    assert_eq!(local_funding_purpose(0xa2963983u32.cast_signed()), Some(0x0a56_7baa));
    assert_eq!(local_funding_purpose(0xa2963984u32.cast_signed()), Some(0x0a56_7baa));
    assert_eq!(local_funding_purpose(0x8910bc8au32.cast_signed()), Some(0xca58_e540));
    assert_eq!(local_funding_purpose(0xaa538cb3u32.cast_signed()), Some(0xca56_5486));
    assert_eq!(local_funding_purpose(0x09188f42), Some(0xca56_5486));
    assert_eq!(local_funding_purpose(0x09188f4c), Some(0xea56_54b6));
    assert_eq!(local_funding_purpose(0x4a538cc6), Some(0xea56_54b6));
    assert_eq!(local_funding_purpose(0x28f55a9f), Some(0xea56_7bc3));
    assert_eq!(local_funding_purpose(0x09188f41), None);
}
