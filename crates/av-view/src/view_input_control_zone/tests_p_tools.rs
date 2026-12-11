use super::*;

/// Every tool the view creates is a control-input COM object. Querying the base interface returns the trait object for the matching interface ID, and the ID the constructor writes is returned through vtable slot 5. For the zone tool, its type ID is written at construction.
#[test]
fn tools_are_view_input_controls() {
    let zone = ViewInputControlZone::new_rc(ZoneManager_ZoneType(1));
    assert!(zone.target.borrow().is_some(), "+0x40 target set by new_rc");
    let tools: Vec<Rc<dyn ViewInputControlInterface>> = vec![
        zone,
        crate::view_input_control_query::ViewInputControlQuery::new_rc(0, 50),
        crate::view_input_control_demolish::ViewInputControlDemolish::new().into_rc(),
        crate::view_input_control_place_lot::ViewInputControlPlaceLot::new_rc(0, 0, 0, false),
        crate::view_input_control_flora::ViewInputControlFlora::new(0).into_rc(),
        crate::view_input_control_level_terrain::ViewInputControlLevelTerrain::new().into_rc(),
        crate::view_input_control_dispatch::ViewInputControlDispatch::new_rc(0),
        crate::view_input_control_label_tool::ViewInputControlLabelTool::new_rc(),
        crate::view_input_control_sign_tool::ViewInputControlSignTool::new_rc(),
        crate::view_input_control_sign_label_demolish::ViewInputControlSignLabelDemolish::new().into_rc(),
        crate::view_input_control_game_of_life::ViewInputControlGameOfLife::new_rc(),
        crate::view_input_control_city_situations::ViewInputControlCitySituations::new_rc(),
        crate::view_input_control_terrain_scrubber::ViewInputControlTerrainScrubber::new_rc(0, false),
        ::av_city::obliterate_city::ObliterateCity::new_rc(),
        ::av_networks::view_input_control_network_intx_tool::ViewInputControlNetworkIntxTool::new(0),
    ];
    assert_eq!(tools[0].get_id(), ZONE_CONTROL_ID);
    for t in &tools {
        assert!(t.clone().by_id(IID_VIEW_INPUT_CONTROL).is_some());
        t.set_id(0x1234);
        assert_eq!(t.get_id(), 0x1234);
    }
}
