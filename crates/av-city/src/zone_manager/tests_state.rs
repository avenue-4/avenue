//! Zone type queries, the failure counters and the exemplar tunables the manager loads.
use super::*;
use ::av_lib::property::Property;
use av_testkit::FakePropertyHolder;

fn add_prop(h: &FakePropertyHolder, id: u32, fill: impl FnOnce(&dyn VariantInterface)) {
    let p = Property::new(id);
    fill(&*p.get_property_value_mut());
    let p: Rc<dyn PropertyInterface> = p.into_rc();
    PropertyHolderInterface::add_property(h, Some(&p), true);
}

fn ramp() -> Vec<i32> {
    (0..16).map(|i| 100 + i).collect()
}

/// Behaviour: zone types 1 to 9 are the residential, commercial and industrial zones; type 0 and everything above 9 are not. Why: `IsRCIZone` tests bit n of the mask 1022, which has bits 1 to 9 set.
#[test]
fn rci_zone_types_are_one_to_nine() {
    let m = ZoneManager::new();
    for z in 1..=9 {
        assert!(m.is_rci_zone(z), "zone {z}");
    }
    for z in [0, 10, 11, 12, 13, 14, 15, 16] {
        assert!(!m.is_rci_zone(z), "zone {z}");
    }
}

/// Behaviour: types above 16 are never RCI. Why: `IsRCIZone` returns 0 when the type is greater than 16, before looking at the mask.
#[test]
fn types_above_sixteen_are_not_rci() {
    let m = ZoneManager::new();
    for z in [17, 18, 31, 1000] {
        assert!(!m.is_rci_zone(z), "zone {z}");
    }
}

/// Behaviour: the texture of a zone type 0 to 15 is the fixed zone texture type and group with that type's instance from the tunables. Why: `GetTextureForZone` writes the constant 64-bit type/group and the instance stored for the type, and returns true.
#[test]
fn texture_key_for_a_valid_zone_type() {
    let m = ZoneManager::new();
    *m.zone_textures.borrow_mut() = std::array::from_fn(|i| 0x1000 + u32::try_from(i).unwrap());
    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    assert!(m.get_texture_for_zone(5, &mut key));
    assert_eq!((key.type_id, key.group_id, key.instance_id), (0x7ab5_0e44, 0x1abe_787d, 0x1005));
    assert!(m.get_texture_for_zone(15, &mut key));
    assert_eq!(key.instance_id, 0x100f);
}

/// Behaviour: a zone type below 0 or above 15 has no texture and the key is left alone. Why: `GetTextureForZone` compares the type as unsigned with 15 and returns false without writing.
#[test]
fn texture_key_is_refused_out_of_range() {
    let m = ZoneManager::new();
    let mut key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    assert!(!m.get_texture_for_zone(16, &mut key));
    assert!(!m.get_texture_for_zone(-1, &mut key));
    assert_eq!((key.type_id, key.group_id, key.instance_id), (1, 2, 3));
}

/// Behaviour: each query reads its own table: counts, undeveloped counts, sizes, drag colours. Why: the original reads separate per-type arrays for each getter.
#[test]
fn queries_read_their_own_tables() {
    let m = ZoneManager::new();
    m.zone_counts.borrow_mut()[3] = 30;
    m.undeveloped_counts.borrow_mut()[3] = 31;
    m.min_zone_size.borrow_mut()[3] = 32;
    m.max_zone_size.borrow_mut()[3] = 33;
    m.zone_drag_colors.borrow_mut()[3] = 0xff00_0001;
    m.set_s_undeveloped_tile_count(40);
    m.set_s_abandoned_tile_count(41);
    assert_eq!(m.get_zone_count(3), 30);
    assert_eq!(m.get_undeveloped_tile_count_2(3), 31);
    assert_eq!(m.get_min_zone_size(3), 32);
    assert_eq!(m.get_max_zone_size(3), 33);
    assert_eq!(m.get_zone_drag_color(3), 0xff00_0001u32.cast_signed());
    assert_eq!(m.get_undeveloped_tile_count(), 40);
    assert_eq!(m.get_abandoned_tile_count(), 41);
}

/// Behaviour: a stored failure count is returned for its (zone, result) pair. Why: `GetDevelopmentFailureCount` indexes the failure map by that pair.
#[test]
fn failure_count_reads_the_map() {
    let m = ZoneManager::new();
    m.development_failures.borrow_mut().insert(ZoneDevelopmentResult { zone: 4, result: 7 }, 12);
    assert_eq!(m.get_development_failure_count(4, 7), 12);
    assert_eq!(m.get_development_failure_count(4, 8), 0);
}

/// Behaviour: asking for a pair that has no count returns 0 and adds a zero entry. Why: the original uses the map's index operator, which inserts a default value.
#[test]
fn failure_count_of_a_missing_pair_inserts_a_zero() {
    let m = ZoneManager::new();
    assert_eq!(m.get_development_failure_count(2, 3), 0);
    let map = m.development_failures.borrow();
    assert_eq!(map.len(), 1);
    assert_eq!(map.get(&ZoneDevelopmentResult { zone: 2, result: 3 }), Some(&0));
}

/// Behaviour: a zone above 15 or a result above 18 gives 0 without touching the map. Why: `GetDevelopmentFailureCount` only looks up when type <= 15 and result <= 18.
#[test]
fn failure_count_outside_the_valid_range_is_zero() {
    let m = ZoneManager::new();
    assert_eq!(m.get_development_failure_count(16, 0), 0);
    assert_eq!(m.get_development_failure_count(0, 19), 0);
    assert!(m.development_failures.borrow().is_empty());
    assert_eq!(m.get_development_failure_count(15, 18), 0);
    assert_eq!(m.development_failures.borrow().len(), 1);
}

/// Behaviour: the tunables fill the size tables from their sint32 arrays. Why: the minimum and maximum zone sizes are read from properties 0xe94825b2 and 0xe94825b3.
#[test]
fn tunables_fill_the_size_tables() {
    let m = ZoneManager::new();
    let h = FakePropertyHolder::default();
    add_prop(&h, PROP_MIN_ZONE_SIZE, |v| v.set_sint32_values(&ramp()));
    add_prop(&h, PROP_MAX_ZONE_SIZE, |v| v.set_sint32_values(&ramp().iter().map(|x| x + 50).collect::<Vec<_>>()));
    m.apply_tunables(&h);
    assert_eq!(m.get_min_zone_size(0), 100);
    assert_eq!(m.get_min_zone_size(15), 115);
    assert_eq!(m.get_max_zone_size(0), 150);
    assert_eq!(m.get_max_zone_size(15), 165);
}

/// Behaviour: the tunables fill both cost tables with 64-bit values and the slope table with floats. Why: zoning cost, de-zoning cost and maximum slope are copied from their own properties as sint64 and float32 arrays.
#[test]
fn tunables_fill_costs_and_slopes() {
    let m = ZoneManager::new();
    let h = FakePropertyHolder::default();
    let big: Vec<i64> = (0..16).map(|i| (1i64 << 40) + i).collect();
    let small: Vec<i64> = (0..16).map(|i| -i).collect();
    let slopes: Vec<f32> = (0..16).map(|i| f32::from(i16::try_from(i).unwrap()) * 0.5).collect();
    add_prop(&h, PROP_ZONING_COST, |v| v.set_sint64_values(&big));
    add_prop(&h, PROP_DEZONING_COST, |v| v.set_sint64_values(&small));
    add_prop(&h, PROP_MAX_SLOPE, |v| v.set_float32_values(&slopes));
    m.apply_tunables(&h);
    assert_eq!(m.zoning_cost.borrow()[2], (1i64 << 40) + 2);
    assert_eq!(m.dezoning_cost.borrow()[3], -3);
    assert!((m.max_slope.borrow()[7] - 3.5).abs() < 1e-6);
}

/// Behaviour: the tunables fill the texture instances and drag colours. Why: they are read from properties 0xe94825b6 and 0xe94825b8 as uint32 arrays.
#[test]
fn tunables_fill_textures_and_colours() {
    let m = ZoneManager::new();
    let h = FakePropertyHolder::default();
    let tex: Vec<u32> = (0..16).map(|i| 0xa000 + i).collect();
    let col: Vec<u32> = (0..16).map(|i| 0xff00_0000 + i).collect();
    add_prop(&h, PROP_ZONE_TEXTURES, |v| v.set_uint32_values(&tex));
    add_prop(&h, PROP_ZONE_DRAG_COLORS, |v| v.set_uint32_values(&col));
    m.apply_tunables(&h);
    let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    assert!(m.get_texture_for_zone(9, &mut key));
    assert_eq!(key.instance_id, 0xa009);
    assert_eq!(m.get_zone_drag_color(4), 0xff00_0004u32.cast_signed());
}

/// Behaviour: the display alpha property sets both the current and the default alpha. Why: `ReadSimulatorTunableValues` reads the alpha into the current field and copies it to the default.
#[test]
fn tunables_alpha_sets_current_and_default() {
    let m = ZoneManager::new();
    let h = FakePropertyHolder::default();
    add_prop(&h, PROP_ZONE_DISPLAY_ALPHA, |v| {
        v.set_val_uint8(200);
    });
    m.apply_tunables(&h);
    assert_eq!(m.get_zone_display_alpha(), 200);
    assert_eq!(m.get_default_zone_display_alpha(), 200);
}

/// Behaviour: with no alpha property the current alpha stays and becomes the default. Why: the property read leaves the field alone when absent, and the default is then a copy of the field.
#[test]
fn tunables_without_alpha_copy_the_current_value_to_the_default() {
    let m = ZoneManager::new();
    m.set_s_zone_display_alpha(77);
    m.apply_tunables(&FakePropertyHolder::default());
    assert_eq!(m.get_zone_display_alpha(), 77);
    assert_eq!(m.get_default_zone_display_alpha(), 77);
}

/// Behaviour: a tunable that is absent leaves its table as it was. Why: each table is only copied when its property exists.
#[test]
fn absent_tunables_keep_the_tables() {
    let m = ZoneManager::new();
    m.min_zone_size.borrow_mut()[2] = 9;
    m.max_zone_size.borrow_mut()[2] = 19;
    m.zoning_cost.borrow_mut()[2] = 29;
    m.apply_tunables(&FakePropertyHolder::default());
    assert_eq!((m.get_min_zone_size(2), m.get_max_zone_size(2), m.zoning_cost.borrow()[2]), (9, 19, 29));
}

/// Behaviour: a message other than "occupant inserted" is accepted and ignored. Why: `DoMessage` returns true at once when the message type is not the occupant-inserted one.
#[test]
fn other_messages_are_ignored() {
    let m = ZoneManager::new();
    let msg: MessageRef = StandardMessage::with_type(0x1234_5678);
    assert!(MessageTarget2Interface::do_message(&*m, &msg));
}
