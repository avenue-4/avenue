//! B0044..B0047: the legend button ids of `ShowAllRoutesThatIntersectCityRect` were wrong.

use av_view::view_input_control_query::ROUTE_MASK_BUTTONS;

/// The route legend toggles are read using the constants 0x4bb91326, 0x6bb91318, 0x2bb9131f and 0x4c081783.
/// An earlier version used 0x4bb81126, 0x6bb81118, 0x2bb81c1f and 0x4c082083, so those toggles never cleared their bits.
#[test]
fn route_legend_buttons_are_the_original_immediates() {
    let mask_of = |id: u32| ROUTE_MASK_BUTTONS.iter().find(|(b, _)| *b == id).map(|(_, m)| *m);
    assert_eq!(mask_of(0x4bb9_1326), Some(0x8));
    assert_eq!(mask_of(0x6bb9_1318), Some(0x10));
    assert_eq!(mask_of(0x2bb9_131f), Some(0x20));
    assert_eq!(mask_of(0x4c08_1783), Some(0x100));
    for wrong in [0x4bb8_1126u32, 0x6bb8_1118, 0x2bb8_1c1f, 0x4c08_2083] {
        assert_eq!(mask_of(wrong), None);
    }
}
