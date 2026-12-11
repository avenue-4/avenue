use super::*;
use framework::object::RoleLookup;

/// The constructor sets height to 1, id to -1, a value of 100.0, alpha to 1.0, orientation to 1, and the box maximum fields to 0.1.
#[test]
fn constructor_values_match_decompile() {
    let o = TextDecalOccupant::new();
    assert_eq!(((-3229614080i64).cast_unsigned()).trunc::<u32>(), o.text_height.get().to_bits());
    assert_eq!(((-3229614080i64).cast_unsigned() >> 32) as u32, o.decal_id.get());
    assert_eq!(1120403456, o.text_width.get().to_bits());
    assert_eq!(5360320512u64.trunc::<u32>(), o.alpha.get().to_bits());
    assert_eq!((5360320512u64 >> 32) as u32, o.orientation.get());
    assert_eq!([1036831949u32; 3], o.prop.bbox_max.get().map(f32::to_bits));
}

/// The test builds the occupant as a COM object. Querying the decal interface returns the decal, and querying the occupant interface returns the occupant. The occupant's lot-tag query returns false for the constructor's id of -1, and its box maximum is the constructor's 0.1.
#[test]
fn text_decal_object_faces() {
    use av_iface::TextDecalOccupantInterface;
    let obj = TextDecalOccupantObject::new();
    let d = obj.role::<dyn TextDecalOccupantInterface>().expect("0x2b3b7d86");
    // the typed accessors answer with the same object as the interface lookups
    assert!(std::ptr::addr_eq(
        Rc::as_ptr(&obj.as_text_decal_occupant().expect("as_text_decal_occupant")),
        Rc::as_ptr(&d)
    ));
    assert!(obj.as_prop_occupant().is_some() && obj.as_signpost_occupant().is_none());
    let occ = d.as_occupant().expect("AsOccupant");
    assert!(obj.role::<dyn OccupantInterface>().is_some());
    let mut tag = 7u32;
    assert!(!occ.get_lot_tag(&mut tag));
    assert_eq!(tag, 7);
    let (mut lo, mut hi) = ([9.0f32; 3], [9.0f32; 3]);
    occ.get_bounding_box(&mut lo, &mut hi);
    assert_eq!([1036831949u32; 3], hi.map(f32::to_bits));
    assert_eq!(obj.decal.orientation.get(), 1);
}
