use super::*;
use framework::cast::*;

fn obj(kind: u8, x: f32, z: f32, r: [f32; 4]) -> LotConfigurationObject {
    LotConfigurationObject {
        kind,
        x,
        z,
        rect_10: r[0],
        rect_14: r[1],
        rect_18: r[2],
        rect_1c: r[3],
        ..Default::default()
    }
}

fn rect(o: &LotConfigurationObject) -> [f32; 4] {
    [o.rect_10, o.rect_14, o.rect_18, o.rect_1c]
}

/// Unrotated objects are kept inside the lot bounds by checking the near edges first, using a 0.05 margin; the far limit is the lot size minus 0.05.
#[test]
fn clamp_unrotated_uses_position() {
    let mut o = obj(1, -1.0, 20.0, [-2.0, 18.0, 0.0, 22.0]);
    clamp_object_to_lot(&mut o, 16.0, 16.0, false);
    let d = 0.05f32 - -1.0f32;
    let e = 20.0f32 - (16.0f32 + -0.05f32);
    assert_eq!(o.x.to_bits(), (-1.0f32 + d).to_bits());
    assert_eq!(o.z.to_bits(), (20.0f32 - e).to_bits());
    assert_eq!(rect(&o), [d + -2.0, 18.0 - e, 0.0 + d, 22.0 - e]);
    // Inside: untouched.
    let mut o = obj(1, 8.0, 8.0, [7.0, 7.0, 9.0, 9.0]);
    clamp_object_to_lot(&mut o, 16.0, 16.0, false);
    assert_eq!((o.x, o.z, rect(&o)), (8.0, 8.0, [7.0, 7.0, 9.0, 9.0]));
    // An empty lot: x goes to 0.05, then past `0 + -0.05` back to -0.05, then the final
    // step that sets it to 0 if it is below zero.
    let mut o = obj(1, 1.0, 1.0, [0.5, 0.5, 1.5, 1.5]);
    clamp_object_to_lot(&mut o, 0.0, 0.0, false);
    let d = 1.0f32 - (0.0f32 + -0.05);
    assert_eq!(o.x, 0.0);
    assert_eq!(o.z.to_bits(), (1.0f32 - d).to_bits());
}

/// For rotated objects, the rotated extents are checked against the margin and the position against the far edge; the position then follows.
#[test]
fn clamp_rotated_uses_rect() {
    let mut o = obj(0, 3.0, 3.0, [4.0, 4.0, -1.0, 0.0]);
    clamp_object_to_lot(&mut o, 16.0, 16.0, true);
    let dx = 0.05f32 - -1.0f32;
    let dz = 0.05f32 - 0.0f32;
    assert_eq!((o.x, o.z), (3.0 + dx, 3.0 + dz));
    assert_eq!(rect(&o), [dx + 4.0, dz + 4.0, -1.0 + dx, 0.0 + dz]);
    let mut o = obj(0, 15.0, 15.0, [17.0, 16.0, 13.0, 14.0]);
    clamp_object_to_lot(&mut o, 16.0, 16.0, true);
    let dx = 17.0f32 - (16.0f32 + -0.05);
    let dz = 16.0f32 - (16.0f32 + -0.05);
    assert_eq!((o.x, o.z), (15.0 - dx, 15.0 - dz));
    assert_eq!(rect(&o), [17.0 - dx, 16.0 - dz, 13.0 - dx, 14.0 - dz]);
}

/// Space is only consulted for up/down movement, and only a prop (kind 1) moves in height.
#[test]
fn move_by_key_follows_switch() {
    let no_space = || false;
    let mut o = obj(0, 5.0, 5.0, [4.0, 4.0, 6.0, 6.0]);
    move_object_by_key(&mut o, 37, 0.5, || panic!("asked"));
    assert_eq!((o.x, rect(&o)), (4.5, [3.5, 4.0, 5.5, 6.0]));
    move_object_by_key(&mut o, 39, 1.0, || panic!("asked"));
    assert_eq!((o.x, rect(&o)), (5.5, [4.5, 4.0, 6.5, 6.0]));
    move_object_by_key(&mut o, 40, 1.0, no_space);
    assert_eq!((o.z, rect(&o)), (6.0, [4.5, 5.0, 6.5, 7.0]));
    move_object_by_key(&mut o, 38, 2.0, no_space);
    assert_eq!((o.z, rect(&o)), (4.0, [4.5, 3.0, 6.5, 5.0]));
    let before = o.clone();
    move_object_by_key(&mut o, 38, 2.0, || true);
    move_object_by_key(&mut o, 41, 2.0, || panic!("asked"));
    assert_eq!(o, before, "kind 0 with Space and other keys do nothing");
    let mut p = obj(1, 5.0, 5.0, [4.0, 4.0, 6.0, 6.0]);
    move_object_by_key(&mut p, 38, 0.25, || true);
    assert_eq!(p.y, 0.25);
    move_object_by_key(&mut p, 40, 1.0, || true);
    assert_eq!(p.y, -0.75);
    assert_eq!((p.x, p.z, rect(&p)), (5.0, 5.0, [4.0, 4.0, 6.0, 6.0]));
}

/// The rotation value wraps at 4; the rectangle's half extents swap about the position.
#[test]
fn rotate_quarter() {
    let mut o = obj(0, 8.0, 4.0, [10.0, 5.0, 6.0, 3.0]);
    o.byte_2 = 3;
    rotate_object_quarter(&mut o);
    assert_eq!(o.byte_2, 0);
    // v3 = 10 - 6 = 4, v4 = 5 - 3 = 2: the first edge = 8 - 1, the second = 4 - 2, the third = 1 +
    // 8, the fourth = 2 + 4.
    assert_eq!(rect(&o), [9.0, 6.0, 7.0, 2.0]);
}

/// The duplicate's placement offsets it by +4, then -8, then +4 on x only, then x -8 and z +8.
#[test]
fn duplicate_placement_stages() {
    // Fits after +4.
    let mut o = obj(1, 2.0, 2.0, [1.0, 1.0, 3.0, 3.0]);
    o.y = -0.0;
    place_duplicate(&mut o, 16.0, 16.0);
    assert_eq!((o.x, o.z, rect(&o)), (6.0, 6.0, [5.0, 5.0, 7.0, 7.0]));
    assert_eq!(o.y.to_bits(), 0, "`+ 0.0f` turns -0 into +0");
    // +4 leaves the lot (right edge = 17 > 16): -8 gives x 6.
    let mut o = obj(1, 12.0, 8.0, [11.0, 7.0, 13.0, 9.0]);
    place_duplicate(&mut o, 16.0, 16.0);
    assert_eq!((o.x, o.z, rect(&o)), (8.0, 4.0, [7.0, 3.0, 9.0, 5.0]));
    // 16 wide in a 16 lot: +4 out (20 > 16), -8 out (left edge = -4), +4 on x: back to 0..16,
    // z -4.
    let mut o = obj(1, 8.0, 8.0, [0.0, 6.0, 16.0, 10.0]);
    place_duplicate(&mut o, 16.0, 16.0);
    assert_eq!((o.x, o.z, rect(&o)), (8.0, 4.0, [0.0, 2.0, 16.0, 6.0]));
    // Still out after the third: x -8, z +8, no further check.
    let mut o = obj(1, 8.0, 8.0, [0.0, 0.0, 20.0, 20.0]);
    place_duplicate(&mut o, 16.0, 16.0);
    assert_eq!((o.x, o.z, rect(&o)), (0.0, 12.0, [-8.0, 4.0, 12.0, 24.0]));
}

#[test]
fn key_actions_follow_switch() {
    use EditorKeyAction as A;
    assert_eq!(editor_key_action(66, 0, false), A::AddNewBuilding);
    assert_eq!(editor_key_action(27, 0, false), A::CancelPlacement);
    assert_eq!(editor_key_action(67, 0, false), A::CycleViewMode);
    assert_eq!(editor_key_action(82, 0, false), A::Refresh3DView);
    assert_eq!(editor_key_action(70, 0, false), A::AddNewFlora);
    assert_eq!(editor_key_action(70, 1, false), A::FloraBrushMode);
    assert_eq!(editor_key_action(70, 0x100, false), A::AddNewFlora, "only the low byte");
    assert_eq!(editor_key_action(71, 0, false), A::GoTo3DView);
    assert_eq!(editor_key_action(80, 0, false), A::AddNewProp { families: true, props: true });
    assert_eq!(editor_key_action(80, 2, false), A::AddNewProp { families: true, props: false });
    assert_eq!(editor_key_action(80, 3, false), A::AddNewProp { families: false, props: true });
    assert_eq!(editor_key_action(83, 0, false), A::Nothing);
    assert_eq!(editor_key_action(83, 2, false), A::Save);
    assert_eq!(editor_key_action(83, 6, false), A::SaveAs { copy: true });
    assert_eq!(editor_key_action(83, 3, false), A::SaveAs { copy: false });
    assert_eq!(editor_key_action(84, 0, false), A::AddNewLotBaseTexture);
    assert_eq!(editor_key_action(112, 0, false), A::ShowHelp);
    for k in [37, 33, 8, 46, 77, 68, 36, 78] {
        assert_eq!(editor_key_action(k, 2, false), A::Nothing, "{k} without a selection");
    }
    assert_eq!(editor_key_action(38, 5, true), A::Move(38));
    assert_eq!(editor_key_action(34, 0, true), A::Rotate);
    assert_eq!(editor_key_action(46, 0, true), A::Delete);
    assert_eq!(editor_key_action(77, 0, true), A::Mirror);
    assert_eq!(editor_key_action(68, 0, true), A::Nothing);
    assert_eq!(editor_key_action(68, 2, true), A::Duplicate);
    assert_eq!(editor_key_action(36, 0, true), A::Ground);
    assert_eq!(editor_key_action(78, 0, true), A::CycleSelected);
    assert_eq!(editor_key_action(90, 0, true), A::Nothing);
}

/// Object type names are stored as inline small-string words and decoded here, for example "building" from 1818850658 and 1735289188, through to "unknown".
#[test]
fn object_names_by_kind() {
    let want = [
        "building",
        "prop",
        "lot texture",
        "foundation",
        "flora",
        "unknown",
        "unknown",
        "network",
        "unknown",
        "unknown",
    ];
    let caps = ["Building", "Prop", "Lot texture", "Foundation", "Flora", "Unknown", "Unknown", "Network", "Unknown"];
    for (k, w) in want.iter().enumerate() {
        let o = LotConfigurationObject { kind: k.trunc::<u8>(), ..Default::default() };
        let mut s = EngineString::from_str("old");
        WinLotConfigurationEditor::get_lot_configuration_object_name(&o, &mut s, false);
        assert_eq!(s.as_str(), *w);
        if let Some(c) = caps.get(k) {
            WinLotConfigurationEditor::get_lot_configuration_object_name(&o, &mut s, true);
            assert_eq!(s.as_str(), *c);
        }
    }
}

/// Finds the next type in the list, wrapping after the last entry; a type not in the list selects entry 0.
#[test]
fn cycle_successor() {
    assert_eq!(next_in_cycle(&[5, 6, 7], 5), 6);
    assert_eq!(next_in_cycle(&[5, 6, 7], 7), 5);
    assert_eq!(next_in_cycle(&[5, 6, 7], 9), 5);
    assert_eq!(next_in_cycle(&[5], 5), 5);
    assert_eq!(next_in_cycle(&[5, 5, 6], 5), 5);
}

/// Returns the flora family's name from the map, or "<Flora>" as the fallback, assigned over the previous text. "<Flora>" is packed as inline string words 1869366844/24946/62.
#[test]
fn flora_family_name() {
    FLORA_FAMILY_NAME_MAP.with(|m| m.borrow_mut().insert(0x1234, EngineString::from_str("Pines")));
    let mut s = EngineString::from_str("old");
    WinLotConfigurationEditor::get_flora_family_name(0x1234, &mut s);
    assert_eq!(s.as_str(), "Pines");
    WinLotConfigurationEditor::get_flora_family_name(0x1235, &mut s);
    assert_eq!(s.as_str(), "<Flora>");
}
