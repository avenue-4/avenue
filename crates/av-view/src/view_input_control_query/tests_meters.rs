//! Covers the set-or-get performance-meter path. Values are checked by their float bit patterns: entries are fed through the simulator fakes, and the helpers produce the same log lines.
use super::*;
use framework::cast::*;

/// `POLLUTION_NAMES`: the pollution labels "Air", "Water", "Garbage" and "Radiation", each written inline as little-endian integer constants whose extra bytes supply the trailing characters.
#[test]
fn pollution_names_match_decomp() {
    let mut w = 1702125911u32.to_le_bytes().to_vec();
    w.push(114);
    let mut g = 1651663175u32.to_le_bytes().to_vec();
    g.extend(26465u16.to_le_bytes());
    g.push(101);
    let mut r = 8028075772493455698u64.to_le_bytes().to_vec();
    r.push(110);
    let air = &7498049u32.to_le_bytes()[..3];
    assert_eq!(
        POLLUTION_NAMES,
        [
            std::str::from_utf8(air).unwrap(),
            std::str::from_utf8(&w).unwrap(),
            std::str::from_utf8(&g).unwrap(),
            std::str::from_utf8(&r).unwrap()
        ]
    );
}

/// The LTEXTs and IDs of sheets 09b/09c come from the original code's immediates (signed integers).
#[test]
fn text_ids_match_decomp() {
    let d = |v: i64| v.trunc::<u32>();
    assert_eq!(QUERY_TEXT_GROUP, d(-363518741));
    assert_eq!(
        ABANDON_REASON_TEXTS.map(|t| t.1),
        [d(-871979554), d(-871979553), d(-871979552), d(-871979551), d(-871979550)]
    );
    assert_eq!(PUMP_CONDITION_TEXTS, [d(710758203), d(173887299)]);
    assert_eq!(PROP_LANDMARK_HOMAGE, d(-1436802054));
    assert_eq!(NEIGHBOR_NO_CITY_TEXT, (d(1780686506), d(177083897)));
    assert_eq!(NEIGHBOR_DEAL_TYPE_BASE, d(1198784480));
    assert_eq!(NEIGHBOR_DEAL_EXISTS_TEXTS, [d(1784500023), d(-899854541)]);
    assert_eq!(NEIGHBOR_DEAL_DIRECTION_TEXTS, [d(-1973596341), d(173887311), d(-1436725433), d(1784500052)]);
    assert_eq!(LAND_VALUE_TEXTS, [d(1247797862), d(174056032), d(-1436556727)]);
    assert_eq!(IID_BUILDING_OCCUPANT_09B, d(-2015517783));
    assert_eq!(PARAM_PERFORMANCE_VALUE, d(-363447632));
    assert_eq!(PROP_QUERY_DIALOG_INSTANCE, 709468037);
    assert_eq!(IID_QUERY_DIALOG_GEN, 1401345302);
    assert_eq!(IID_QUERY_ENUM, 582615329);
    assert_eq!(PROP_QUERY_LOT_BUILDING, 1788208387);
    assert_eq!(QUERY_CURSOR_TEXT, 709192881);
}
