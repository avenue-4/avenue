//! A corrupt save must not size an allocation from its counts.
use super::*;
use av_testkit::RamSegment;

/// Behaviour: an active-style count of u32::MAX makes the read return false instead of aborting on memory. Why: the count comes from the file.
#[test]
fn corrupt_active_style_count_is_refused() {
    let mut bytes = 3u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(&0i32.to_le_bytes()); // current style index
    bytes.extend_from_slice(&0i32.to_le_bytes()); // years since style change
    bytes.push(1); // one style at a time
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    let td = TractDeveloper::new();
    assert!(!seg.read(&*td, 1, 2, 3));
    assert!(td.active_styles_ref().len() < 4096);
}
