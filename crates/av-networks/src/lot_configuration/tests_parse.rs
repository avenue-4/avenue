//! Tests for lot configuration exemplar parsing: converting properties to the object array, correcting object positions, and the property reads performed when loading, all run against a plain property holder.
use super::*;
use ::av_lib::property::PropertyHolder;

/// 16.16 fixed point, as the exemplar's object rows store positions.
fn fx(v: f32) -> u32 {
    ((v * 65536.0).trunc_sat::<i32>()).cast_unsigned()
}

/// One `LotConfigPropertyLotObject` row of version 2: type, detail flags, word 2, the seven
/// fixed-point floats, one more word, the object ID and the resource IDs.
fn row(kind: u32, f1: u32, f2: u32, xyz: [f32; 3], f20: u32, f24: u32, ids: &[u32]) -> Vec<u32> {
    let mut v = vec![kind, f1, f2, fx(xyz[0]), fx(xyz[1]), fx(xyz[2]), fx(-1.0), fx(-2.0), fx(1.0), fx(2.0), f20, f24];
    v.extend_from_slice(ids);
    v
}

/// Version 2 reads the object ID from word 11 and the IDs from word 12; positions are 16.16 fixed
/// point (signed); word 2 gives its low byte and bit 31. The scan stops at the first missing
/// property, and the detail filter keeps a non-building only when `detail << 4` exceeds its
/// `f1 & 0x30`, while type 0 is always kept.
#[test]
fn version_2_rows_detail_filter_and_gap() {
    let h = PropertyHolder::new();
    let building = row(0, 0x30, 0x8000_0005, [1.5, 0.0, 8.0], 0x1234, 0x77, &[0xa, 0xb]);
    let prop = row(1, 0x10, 0, [-1.0, 2.25, 3.0], 0, 0x78, &[0xc]);
    PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST, &building);
    PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST + 1, &prop);
    // After the gap at +2: never read.
    PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST + 3, &building);

    let mut out = Vec::new();
    LotConfiguration::convert_properties_to_object_array(&h, &mut out, 2, 2);
    assert_eq!(out.len(), 2);
    let b = &out[0];
    assert_eq!((b.kind, b.flags_1, b.byte_2, b.flags_3), (0, 0x30, 5, 1));
    assert_eq!((b.x, b.y, b.z), (1.5, 0.0, 8.0));
    assert_eq!((b.rect_18, b.rect_1c, b.rect_10, b.rect_14), (-1.0, -2.0, 1.0, 2.0));
    assert_eq!((b.dword_20, b.object_id, b.ids.as_slice()), (0x1234, 0x77, &[0xa, 0xb][..]));
    assert_eq!(
        (out[1].kind, out[1].x, out[1].y, out[1].object_id, out[1].ids.as_slice()),
        (1, -1.0, 2.25, 0x78, &[0xc][..])
    );

    // Detail 1: 0x10 > 0x10 is false, the prop goes; the building stays.
    LotConfiguration::convert_properties_to_object_array(&h, &mut out, 2, 1);
    assert_eq!(out.iter().map(|o| o.kind).collect::<Vec<_>>(), [0]);
}

/// Version 1 has no object ID word: the IDs start at word 11 and the trailing word comes from the
/// static `nPreviousGuid`, seeded once from `TEST_CREATE_GUID` and incremented per object.
#[test]
fn version_1_numbers_objects_from_the_guid() {
    TEST_CREATE_GUID.with(|c| c.set(Some(|| 100)));
    reset_previous_guid();
    let h = PropertyHolder::new();
    let mut row_words = row(0, 0, 0, [1.0, 0.0, 1.0], 0, 0, &[]);
    row_words[11] = 0xdd; // first resource ID in version 1
    PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST, &row_words);
    PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST + 1, &row_words);
    let mut out = Vec::new();
    LotConfiguration::convert_properties_to_object_array(&h, &mut out, 1, 0);
    TEST_CREATE_GUID.with(|c| c.set(None));
    reset_previous_guid();
    assert_eq!(out.iter().map(|o| o.object_id).collect::<Vec<_>>(), [101, 102]);
    assert_eq!(out[0].ids, [0xdd]);
}

/// Objects outside the lot rectangle shrunk by 0.04 are moved in, their rectangle with them; the
/// return says whether anything moved (null and empty vectors return false).
#[test]
fn correct_object_positions_clamps_into_the_lot() {
    let r = Rect2D { left: 0.0, top: 0.0, right: 16.0, bottom: 16.0 };
    assert!(!LotConfiguration::correct_object_positions(None, &r));
    assert!(!LotConfiguration::correct_object_positions(Some(&mut []), &r));
    let inside = LotConfigurationObject { x: 8.0, z: 8.0, ..Default::default() };
    assert!(!LotConfiguration::correct_object_positions(Some(&mut [inside.clone()]), &r));
    let mut objs = [LotConfigurationObject {
        x: -1.0,
        z: 20.0,
        rect_10: 1.0,
        rect_14: 2.0,
        rect_18: -1.0,
        rect_1c: 18.0,
        ..Default::default()
    }];
    assert!(LotConfiguration::correct_object_positions(Some(&mut objs), &r));
    let o = &objs[0];
    assert!((o.x - 0.04).abs() < 1e-6 && (o.z - 15.96).abs() < 1e-4, "{o:?}");
    assert!((o.rect_18 - 0.04).abs() < 1e-5 && (o.rect_10 - 2.04).abs() < 1e-5, "x moved by 1.04: {o:?}");
    assert!((o.rect_1c - 13.96).abs() < 1e-4 && (o.rect_14 + 2.04).abs() < 1e-4, "z moved by -4.04: {o:?}");
}

/// `Load`'s reads: no version means nothing loaded; the size, zone bits (indexes past the vector
/// ignored), the required roads with the south edge forced on, the fences read from word 2 (the
/// original skips word 1, which its own Save writes the first ID to) and the foundation object.
#[test]
fn load_reads_the_exemplar_properties() {
    let cfg = LotConfiguration::new();
    let h = PropertyHolder::new();
    assert_eq!(cfg.load_from_property_holder(&h, 1, 0), 0, "no version");

    PropertyHelp::set_property_value_uint8(&h, P_VERSION, 2);
    PropertyHelp::set_property_value_uint8_array(&h, P_SIZE, &[2, 3]);
    PropertyHelp::set_property_value_uint8_array(&h, P_ZONE_TYPES, &[1, 3, 200]);
    PropertyHelp::set_property_value_uint8(&h, P_REQUIRED_ROADS, 1);
    PropertyHelp::set_property_value_uint32_array(&h, P_FENCES, &[1, 0xaa, 0xbb, 1, 5, 6, 7, 8]);
    PropertyHelp::set_property_value_uint32(&h, P_FOUNDATION, 0x55);
    PropertyHelp::set_property_value_uint32_array(&h, P_OBJECT_FIRST, &row(0, 0, 0, [-3.0, 0.0, 4.0], 0, 9, &[]));
    assert_eq!(cfg.load_from_property_holder(&h, 0x1234, 0), 2);

    assert_eq!(cfg.id.get(), 0x1234);
    let (mut x, mut z) = (0, 0);
    cfg.get_size(&mut x, &mut z);
    assert_eq!((x, z), (2, 3));
    let zones: Vec<i32> = (0..16).filter(|&i| cfg.is_compatible_with_zone_type(i)).collect();
    assert_eq!(zones, [1, 3]);
    assert_eq!(cfg.required_roads.get(), 9);
    assert_eq!(*cfg.get_fence_id_array(), [0xbb]);
    assert_eq!(*cfg.get_fence_segment_position_array(), [GridRect { x1: 5, y1: 6, x2: 7, y2: 8 }]);
    let objs = cfg.get_lot_configuration_object_array();
    assert_eq!(objs.len(), 2);
    assert!((objs[0].x - 0.04).abs() < 1e-6, "clamped into the 2x3 lot: {:?}", objs[0]);
    assert_eq!((objs[1].kind, objs[1].dword_20, objs[1].x, objs[1].z), (3, 0x55, 0.5, 0.5));
}
