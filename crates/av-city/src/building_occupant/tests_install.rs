use super::*;

/// With [`BuildingOccupantStatics`] in the static-class slot, `ConvertZoneToDensity` answers from a lookup table: 0 for zones outside 1..9, including the unsigned wrap of zone 0.
#[test]
fn installed_static_side_converts_zone_to_density() {
    av_iface::services::ctx().set_building_occupant_statics(Some(Rc::new(BuildingOccupantStatics)));
    let inj = av_iface::services::ctx().building_occupant_statics();
    let got: Vec<u32> = (0..=10u32).map(|z| inj.convert_zone_to_density(ZoneManager_ZoneType(z))).collect();
    assert_eq!(got, vec![0, 1, 2, 3, 1, 2, 3, 3, 3, 3, 0]);
    assert_eq!(inj.convert_zone_to_density(ZoneManager_ZoneType(u32::MAX)), 0);
}

/// With [`BuildingOccupantStatics`] in the static-class slot, the factory builds a fresh occupant with type `0x278128a0`, completion 1.0, building type 0, orientation 0, not lit; each call creates a new object.
#[test]
fn installed_factory_builds_fresh_building_occupant() {
    av_iface::services::ctx().set_building_occupant_statics(Some(Rc::new(BuildingOccupantStatics)));
    let a = av_iface::services::ctx().building_occupant_statics().new_building_occupant();
    let b = av_iface::services::ctx().building_occupant_statics().new_building_occupant();
    assert!(!Rc::ptr_eq(&a, &b));
    assert_eq!(a.as_occupant().get_type(), OCCUPANT_TYPE_BUILDING);
    assert_eq!(a.get_completion_percent().0.to_bits(), 0x3f80_0000);
    assert_eq!(a.get_building_type(), 0);
    assert_eq!(a.get_orientation(), 0);
    assert!(!a.is_lit());
    a.set_building_type(0x1234);
    assert_eq!(a.get_building_type(), 0x1234);
    assert_eq!(b.get_building_type(), 0);
}

/// The direct impl gives the same values as the free function.
#[test]
fn statics_match_free_function() {
    use av_iface::BuildingOccupantStaticsInterface as _;
    for z in 0..=12u32 {
        assert_eq!(
            BuildingOccupantStatics.convert_zone_to_density(ZoneManager_ZoneType(z)),
            convert_zone_to_density(z)
        );
    }
}
