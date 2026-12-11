//! Each filter's Read and Write are run against the same scripted byte stream, and the results are compared through the fixture.
use super::*;

/// Checks the class IDs reported by the simple getters and the interface IDs returned by query-interface.
#[test]
fn occupant_filter_ids() {
    assert_eq!(OccupantTypeFilter::default().get_gzclsid(), 0xe9c75ed1);
    assert_eq!(DefaultOccupantFilter::default().get_gzclsid(), 0xc9c75eae);
    assert_eq!(NetworkOccupantFilter::default().get_gzclsid(), 0xeac3a3d2);
    assert_eq!(OccupantTypesFilter::default().get_gzclsid(), 0xe9c75ee8);
    assert_eq!(OccupantTypesFilterHashed::default().get_gzclsid(), 0xaa25cb90);
    assert_eq!(RealisticOccupantFilter::default().get_gzclsid(), 0x8a7a1c2c);
    assert_eq!(ViewLevelOccupantFilter::default().get_gzclsid(), 0xaac3c01d);
    assert_eq!(StringSpecificationOccupantFilter::new().get_gzclsid(), 0x0bceb6c2);
    let f = OccupantFilter::new();
    assert_eq!(f.get_gzclsid(), 0xa9c74dc9);
    let f = f.into_rc();
    assert!(f.clone().by_id(0xe4fda3d4).is_some() && f.clone().by_id(1).is_some());
    assert!(f.clone().by_id(0x46a80026).is_some() && f.clone().by_id(2).is_none());
}

/// A corrupt type count fails the read instead of allocating billions of entries.
#[test]
fn types_filter_read_rejects_corrupt_count() {
    let mut b = Vec::new();
    for v in [3u16, 3] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&u32::MAX.to_le_bytes());
    let seg = av_testkit::ram::RamSegment::new();
    seg.set_record(1, 2, 3, b);
    let f = OccupantTypesFilter::default();
    assert!(!seg.read(&f, 1, 2, 3));
}
