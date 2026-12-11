//! Giant-city (512x512) indexing of the transport layout grid.
use super::LayoutGridDims;

/// Roads at (300, 400) and (510, 510) get distinct in-bounds slots and their packed owner cell round-trips.
#[test]
fn large_city_roads_index_and_roundtrip() {
    let d = LayoutGridDims::new(512, 512);
    assert_eq!(d.len(), 512 * 512 * 4);
    let (a, b) = (d.cell(300, 400), d.cell(510, 510));
    assert_ne!(a, b);
    assert!(a + 4 <= d.len() && b + 4 <= d.len());
    assert_eq!(d.cell(1, 0) - d.west_step(), d.cell(0, 0));
    for (mi, x, z) in [(2u32, 300u32, 400u32), (13, 510, 510), (0, 511, 0)] {
        let v = d.pack(mi, x, z).cast_unsigned();
        assert_eq!(d.unpack(v), (mi + 1, x, z));
    }
}

/// Vanilla cities keep the classic 256 stride and packing bit for bit.
#[test]
fn vanilla_layout_is_unchanged() {
    let d = LayoutGridDims::new(256, 256);
    assert_eq!(d.len(), 262144);
    assert_eq!(d.cell(3, 5), (3 * 256 + 5) * 4);
    assert_eq!(d.west_step(), 1024);
    assert_eq!(d.pack(4, 7, 9), (4 + (9 << 16) + (7 << 8) + 1) as i32);
    assert_eq!(d.unpack(d.pack(4, 7, 9).cast_unsigned()), (5, 7, 9));
    // Smaller cities share the same 256 allocation.
    assert_eq!(LayoutGridDims::new(64, 128), LayoutGridDims { stride: 256, columns: 256, wide: false });
}
