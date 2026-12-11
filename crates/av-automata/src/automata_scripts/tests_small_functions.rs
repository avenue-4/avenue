//! Covers the small helpers `GetHexFromVariant`, `GetDriveCommand`, the interface lookup, `AddRef`, the map getters and `GetCLSID`, with pointer values normalized to offsets from `this`.
use super::*;

#[test]
fn getters_return_the_members() {
    let s = AutomataScriptSystem::new();
    assert!(std::ptr::eq(&raw const *s.get_automata_group_map(), &raw const *s.automata_groups.borrow()));
    assert!(std::ptr::eq(&raw const *s.get_occupant_group_name_map(), &raw const *s.occupant_groups_by_name.borrow()));
    assert!(std::ptr::eq(&raw const *s.get_occupant_group_id_map(), &raw const *s.occupant_groups_by_id.borrow()));
    assert!(std::ptr::eq(
        &raw const *s.get_special_filter_occupant_groups(),
        &raw const *s.special_filter_groups.borrow()
    ));
    assert!(std::ptr::eq(&raw const *s.get_controller_template_map(), &raw const *s.controller_templates.borrow()));
    assert!(std::ptr::eq(&raw const *s.get_track_building_groups(), &raw const *s.track_building_groups.borrow()));
}
