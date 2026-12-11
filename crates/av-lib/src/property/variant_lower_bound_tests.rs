use super::*;

/// Looks up a property by ID with a `lower_bound` search, then checks that the ID matches. A missing ID (between two present IDs, below all of them, or above all of them) yields no result.
#[test]
fn get_property_lower_bound() {
    let h = PropertyHolder::new();
    for id in [20u32, 5, 9] {
        let p: Rc<dyn PropertyInterface> = Property::new(id).into_rc();
        h.add_property(Some(&p), false);
    }
    // Adding a property keeps the vector sorted by ID.
    assert_eq!(h.properties().iter().map(|d| d.id).collect::<Vec<_>>(), [5, 9, 20]);
    // Same ID: the entry's pointer is replaced, no new entry.
    let q: Rc<dyn PropertyInterface> = Property::new(9).into_rc();
    h.add_property(Some(&q), false);
    assert_eq!(h.properties().len(), 3);
    assert!(Rc::ptr_eq(&h.get_property(9).unwrap(), &q));
    // SetPropertyValue through the real holder and VariantValue.
    PropertyHelp::set_property_value_uint32(&h, 7, 0x77);
    PropertyHelp::set_property_value_float32(&h, 5, 2.5);
    assert_eq!(h.properties().iter().map(|d| d.id).collect::<Vec<_>>(), [5, 7, 9, 20]);
    assert_eq!(h.get_property(7).unwrap().get_property_value_mut().get_val_uint32_2(), 0x77);
    assert_eq!(h.get_property(5).unwrap().get_property_value_mut().get_val_float32_2(), 2.5);
    for (id, want) in [(5u32, true), (9, true), (20, true), (0, false), (6, false), (21, false)] {
        let got = h.get_property(id);
        assert_eq!(got.is_some(), want, "{id}");
        if let Some(p) = got {
            assert_eq!(p.get_property_id(), id);
        }
    }
}

/// The typed variant constructors store the value with a type tag and a zero count: `()` gets type 0, `bool` type 1, `unsigned char` type 2, `unsigned int` type 6, `int` type 7, and `float` type 10.
#[test]
fn variant_typed_ctors() {
    let empty = VariantCom::new().into_rc();
    assert_eq!((empty.get_type(), empty.get_count()), (0, 0));
    let b = VariantCom::from_bool(true).into_rc();
    assert_eq!((b.get_type(), b.get_count(), b.get_val_bool_2()), (1, 0, true));
    let u8v = VariantCom::from_uint8(0xab).into_rc();
    assert_eq!((u8v.get_type(), u8v.get_val_uint8_2()), (2, 0xab));
    let u = VariantCom::from_uint32(0xdead_beef).into_rc();
    assert_eq!((u.get_type(), u.get_val_uint32_2()), (6, 0xdead_beef));
    let i = VariantCom::from_sint32(-5).into_rc();
    assert_eq!((i.get_type(), i.get_val_sint32_2()), (7, -5));
    let f = VariantCom::from_float32(1.5).into_rc();
    assert_eq!((f.get_type(), f.get_val_float32_2()), (10, 1.5));
}
