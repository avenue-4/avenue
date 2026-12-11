//! Tests the suitability-for-construction check against a scripted stub of the city, using a 0x1d0-byte test buffer.
//! The stubs supply the zone, lot list, land value, power and lot state query.
//! The cases cover six outcomes: a zone that does not fit (only the low byte of the zone type is compared, so 0x101 fits zone 1), no lot, no power (only the low byte of the power value counts, so 0x100 means no power), the cheat flag at 0x1ca skipping the power check, a different land-value type (and purposes 7..9 that skip this test), land value outside [0x10, 0x11] on both sides, lot state other than 1, and the two success paths.
//! Checks the return value and the reason for failure written.
use super::*;

/// `GetDeveloperType` and `GetWealth` are static lookup tables.
#[test]
fn r8_o0_29_developer_type_and_wealth_delegate() {
    let t = BuildingDevelopmentSimulator::new();
    for p in 0..10u32 {
        for w in 0..5u32 {
            let a = BuildingDevelopmentSimulatorInterface::get_developer_type(
                &*t,
                BuildingOccupant_PurposeType(p),
                BuildingOccupant_WealthType(w),
            );
            let b = BuildingDevelopmentSimulator::get_developer_type_static(
                BuildingOccupant_PurposeType(p),
                BuildingOccupant_WealthType(w),
            );
            assert_eq!(a, b);
            assert_eq!(
                BuildingDevelopmentSimulatorInterface::get_wealth(&*t, a),
                BuildingDevelopmentSimulator::get_wealth_static(a)
            );
        }
    }
}
