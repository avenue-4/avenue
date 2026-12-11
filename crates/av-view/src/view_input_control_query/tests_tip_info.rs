//! Checks `GetBuildingOccupantTipInfo` against the reference behaviour: it runs with the same fakes and detours, and the log of calls and the output of each case must match.
use super::*;

/// Jump table for case I: `0x4100`, `0x4200`, `0x4300` and `0x4400` each select a separate handler, with LTEXT values `0x4a95f2eb`, `0x2a95f324`, `0x6a95f313` and `0xca95f31c` respectively. The rest of the `rol` is above 3.
#[test]
fn t_000app_08_industry_jump_table() {
    assert_eq!(tip_developer_text_08(0x1002, 0x4100), Some(0x4a95_f2eb));
    assert_eq!(tip_developer_text_08(0x1002, 0x4200), Some(0x2a95_f324));
    assert_eq!(tip_developer_text_08(0x1002, 0x4300), Some(0x6a95_f313));
    assert_eq!(tip_developer_text_08(0x1002, 0x4400), Some(0xca95_f31c));
    assert_eq!(tip_developer_text_08(0x1002, 0x4101), None);
    assert_eq!(tip_developer_text_08(0x1002, 0x40ff), None);
}
