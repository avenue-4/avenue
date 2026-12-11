//! Exercises `MakeRoutePath` with fake city, terrain, origin, traffic simulator, traffic network map (two chained tile infos), network occupants and path info. `NewPath` and `AddPathVertex` calls are recorded as a log, and the result is compared against a recorded reference run of the same scenario.
use super::*;

/// The sTravelTypeAttrs table holds 9 travel types. Reading past its end runs into the per-zoom thickness data, where the value 2.0f (bit pattern 0x40000000) is read as a tenth type.
#[test]
fn t_000app_09_travel_type_attrs_len() {
    assert_eq!(TRAVEL_TYPE_ATTRS.len() * 20, 0xb4);
    assert_eq!(ROUTE_THICKNESS_BY_ZOOM[0].to_bits(), 0x4000_0000);
}
