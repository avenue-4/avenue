use super::*;

/// A truncating float-to-int conversion (`cvttss2si`) yields 0x80000000 for NaN and out-of-range inputs, which these tests rely on.
#[test]
fn cvtt_is_x86_truncation() {
    assert_eq!(cvtt(f32::NAN), i32::MIN);
    assert_eq!(cvtt(1e10), i32::MIN);
    assert_eq!(cvtt(-2.7), -2);
    assert_eq!(cvtt(2.7), 2);
}

/// Hit testing along the lot edge: a point within 3 pixels of a line is a hit (columns need y <= bottom, rows need x <= right).
/// Also covers the 6-pixel bands, plus the inside and outside cases.
#[test]
fn lot_area_hit_test_follows_decompile() {
    // 2 x 3 cells at scale 1: right 32, bottom 48.
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 0, 10), 3);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 17, 10), 3);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 35, 10), 3);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 10, 17), 3);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 10, 10), 1);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 36, 10), 2);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, -10, 10), 0);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 10, 52), 2);
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 10, 60), 0);
    // A column under the bottom does not count; the row loop and the bands fail too.
    assert_eq!(hit_test_lot_area(2, 3, 1.0, 0, 100), 0);
    // Scale 2: the lines at 0, 8, 16 pixels.
    assert_eq!(hit_test_lot_area(2, 3, 2.0, 16, 5), 3);
    assert_eq!(hit_test_lot_area(2, 3, 2.0, 12, 4), 1);
}

/// Fence toggling: columns 0..=sx produce `{i, y*s/16, i, +1}` and rows 0..=sz produce `{x*s/16, j, +1, j}`.
#[test]
fn fence_segment_follows_decompile() {
    let r = fence_segment_at(2, 3, 1.0, 17, 40).unwrap();
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (1, 2, 1, 3));
    let r = fence_segment_at(2, 3, 1.0, 35, 0).unwrap();
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (2, 0, 2, 1));
    let r = fence_segment_at(2, 3, 1.0, 10, 33).unwrap();
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (0, 2, 1, 2));
    let r = fence_segment_at(2, 3, 1.0, 100, 51).unwrap();
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (6, 3, 7, 3));
    assert!(fence_segment_at(2, 3, 1.0, 10, 10).is_none());
    assert!(fence_segment_at(2, 3, 1.0, 51, 70).is_none());
}

/// Adding a new lot configuration object: the kind depends on mode (`6 - (mode == 6)` for mode 6, `4` for flora, `1` for prop, `2` for texture, `0x20007` otherwise).
/// Covers the ids used for mode 4, the +/-8 rect, and the footprint halves.
#[test]
fn placed_objects_follow_decompile() {
    let o = new_placed_object(6, 10.0, 20.0, &[], 7).unwrap();
    assert_eq!((o.kind, o.object_id, o.y), (5, 7, 0.0));
    assert_eq!((o.rect_10, o.rect_14, o.rect_18, o.rect_1c), (18.0, 28.0, 2.0, 12.0));
    assert_eq!(new_placed_object(7, 0.0, 0.0, &[1], 0).unwrap().kind, 6);
    let o = new_placed_object(4, 1.0, 2.0, &[9], 0).unwrap();
    assert_eq!((o.kind, o.byte_2, o.ids.clone()), (7, 2, vec![0, 0, 0x0200_0000]));
    assert_eq!(new_placed_object(5, 0.0, 0.0, &[3], 0).unwrap().kind, 2);
    assert_eq!(new_placed_object(2, 0.0, 0.0, &[3], 0).unwrap().kind, 4);
    assert_eq!(new_placed_object(3, 0.0, 0.0, &[3], 0).unwrap().kind, 1);
    let mut o = new_placed_object(1, 10.0, 20.0, &[3, 4], 0).unwrap();
    assert_eq!(
        (o.kind, o.ids.clone(), o.rect_10, o.rect_14, o.rect_18, o.rect_1c),
        (0, vec![3, 4], 0.0, 0.0, 1.0, 1.0)
    );
    for m in [1, 2, 3, 5] {
        assert!(new_placed_object(m, 0.0, 0.0, &[], 0).is_none());
    }
    apply_footprint(&mut o, &av_iface::types::Rect2D { right: 3.0, bottom: 2.0, left: -1.0, top: -2.0 });
    assert_eq!((o.rect_10, o.rect_14, o.rect_18, o.rect_1c), (12.0, 22.0, 8.0, 18.0));
}

/// The suffix appended by the foundation name and implementation type lookup.
#[test]
fn implementation_type_suffix() {
    let mut s = EngineString::from_str("Rock");
    assert_eq!(append_implementation_type(&mut s, true, 3), 3);
    assert_eq!(s.as_str(), "Rock (Algorithmic)");
    let mut s = EngineString::from_str("Rock");
    assert_eq!(append_implementation_type(&mut s, true, 1), 1);
    assert_eq!(s.as_str(), "Rock (Custom)");
    let mut s = EngineString::new();
    assert_eq!(append_implementation_type(&mut s, false, 0), 0);
    assert_eq!(s.as_str(), "Unknown implementation type");
}
