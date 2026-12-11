use super::*;

const ORIGINAL_NAMES: [&str; 38] = [
    "advice_info",
    "trend_value",
    "trend_slope",
    "trend_count",
    "camera_jump",
    "camera_zoom",
    "ordinance_is_on",
    "ordinance_set_off",
    "ordinance_set_on",
    "ordinance_is_available",
    "ordinance_name",
    "ordinance_description",
    "ordinance_enact_fee",
    "ordinance_repeal_fee",
    "ordinance_monthly_cost",
    "difficulty_level",
    "event_feedback",
    "expire_advice",
    "retire_advice",
    "advice_subject",
    "trigger_event",
    "building_is_group",
    "event_building_distance",
    "mysim_distance_to_closest_building",
    "mysim_distance_to_closest_landmark_or_reward",
    "mysim_local_school_grade",
    "mysim_local_hospital_grade",
    "mysim_dispatch_tool",
    "event_disaster_distance",
    "random_chance",
    "nd_cancel",
    "reward_instance_count",
    "unlock_reward_building",
    "get_reward_building_state",
    "is_tutorial",
    "_combine_guids",
    "_dofile_from_resource",
    "print",
];

fn registered() -> Vec<(&'static str, bool)> {
    global_init();
    with_g_lua_extensions(|v| v.iter().map(|e| (e.name, e.global)).collect())
}

/// Behaviour: the advisor scripting API offers 38 functions. Why: the original registers 35 game functions and 3 global ones, and the advice scripts call them by name.
#[test]
fn there_are_38_entries() {
    assert_eq!(COLLECTOR_ENTRIES.len(), 38);
    assert_eq!(registered().len(), 38);
}

/// Behaviour: the function names and their order match the original's registration order. Why: scripts call the functions by name, and the order is the one the game registers them in.
#[test]
fn names_follow_the_original_order() {
    let names: Vec<&str> = registered().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ORIGINAL_NAMES.to_vec());
}

/// Behaviour: the first 35 entries go in the "game" table and the last three are global. Why: the original passes flag 0 for the game functions and flag 1 for `_combine_guids`, `_dofile_from_resource` and `print`.
#[test]
fn only_the_last_three_are_global() {
    let r = registered();
    assert!(r[..35].iter().all(|(_, g)| !*g));
    assert!(r[35..].iter().all(|(_, g)| *g));
}

/// Behaviour: setting up again replaces the list instead of adding to it. Why: the unit's static initialiser clears the list before the collector fills it.
#[test]
fn global_init_resets_the_list() {
    global_init();
    global_init();
    assert_eq!(with_g_lua_extensions(|v| v.len()), 38);
}

/// Behaviour: no two entries share a name. Why: a duplicated name would hide one function behind the other in the Lua table.
#[test]
fn names_are_unique() {
    let mut names: Vec<&str> = COLLECTOR_ENTRIES.iter().map(|e| e.0).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 38);
}

/// Behaviour: going back 0 months stays on the same day. Why: the trend window start is `today + months * -30`, so 0 months is today.
#[test]
fn months_back_zero_is_today() {
    assert_eq!(months_back(1000, 0.0), 1000);
}

/// Behaviour: each month goes back 30 days. Why: the original moves `30 * months` days into the past.
#[test]
fn months_back_is_thirty_days_a_month() {
    assert_eq!(months_back(1000, 1.0), 970);
    assert_eq!(months_back(1000, 3.0), 910);
}

/// Behaviour: a fractional month count is cut toward zero. Why: the count is converted to an integer with the truncating conversion before it is multiplied.
#[test]
fn months_back_truncates_the_month_count() {
    assert_eq!(months_back(1000, 2.9), 940);
    assert_eq!(months_back(1000, -2.9), 1060);
}

/// Behaviour: a negative month count goes forward in time. Why: the product `months * -30` is simply added to the day, so a negative count adds days.
#[test]
fn months_back_negative_goes_forward() {
    assert_eq!(months_back(1000, -2.0), 1060);
}

/// Behaviour: going back past day 0 wraps around in 32 bits. Why: the day number is an unsigned 32-bit number and the original adds without a check.
#[test]
fn months_back_wraps_below_zero() {
    assert_eq!(months_back(10, 1.0), 10u32.wrapping_sub(30));
}

/// Behaviour: the count window starts `30 * months - 1` days back, so 0 months starts one day after today. Why: the original subtracts `(float)(months * 30 - 1)` from the day, and for 0 months that is minus one.
#[test]
fn count_start_zero_months_starts_tomorrow() {
    assert_eq!(count_start(1000, 0.0), 1001);
}

/// Behaviour: the count window of one month starts 29 days back. Why: 30 days minus 1, so the window covers 30 days counting today.
#[test]
fn count_start_one_month_is_29_days_back() {
    assert_eq!(count_start(1000, 1.0), 971);
    assert_eq!(count_start(1000, 12.0), 1000 - 359);
}

/// Behaviour: the count window start also uses the whole number of months. Why: the month count is truncated first, like the other trend functions.
#[test]
fn count_start_truncates_the_month_count() {
    assert_eq!(count_start(1000, 1.9), 971);
}

/// Behaviour: a flat history gives a slope of 0. Why: the scale is `atan(slope) * 200/pi`, which is 0 at slope 0.
#[test]
fn slope_scale_of_zero_is_zero() {
    assert_eq!(slope_scale(0.0), 0.0);
}

/// Behaviour: a slope of 1 gives 50 and -1 gives -50. Why: atan(1) is a quarter of pi, and a quarter of pi times 200/pi is 50.
#[test]
fn slope_scale_of_one_is_fifty() {
    // atanf(1) = 0x3f490fdb, times the stored float 63.66183 (0x427ea5b7), in f32: 49.999886.
    assert_eq!(slope_scale(1.0).to_bits(), 0x4247_ffe2);
    assert_eq!(slope_scale(-1.0).to_bits(), 0xc247_ffe2);
}

/// Behaviour: a very steep slope approaches 100 but never exceeds it. Why: atan stays below pi/2, and pi/2 times 200/pi is 100.
#[test]
fn slope_scale_is_bounded_by_100() {
    // atanf(1e9) = 0x3fc90fda (pi/2 in f32) times 63.66183 in f32 is 99.99976, below 100.
    assert_eq!(slope_scale(1.0e9).to_bits(), 0x42c7_ffe1);
    assert_eq!(slope_scale(-1.0e9).to_bits(), 0xc2c7_ffe1);
}

/// Behaviour: the slope scale is odd, so the sign of the slope is kept. Why: atan is an odd function.
#[test]
fn slope_scale_keeps_the_sign() {
    for s in [0.1f32, 0.5, 2.0, 10.0] {
        assert_eq!(slope_scale(-s), -slope_scale(s));
        assert!(slope_scale(s) > 0.0);
    }
}

/// Behaviour: the difficulty numbers pushed to Lua are 0, 1 and 2. Why: the original table of difficulty levels holds the doubles 0.0, 1.0 and 2.0.
#[test]
fn difficulty_numbers() {
    assert_eq!(K_DIFFICULTY, [0.0, 1.0, 2.0]);
}

/// Behaviour: float to integer conversions truncate toward zero and give the "indefinite" value for NaN and huge numbers. Why: the original uses the x86 truncating conversions.
#[test]
fn truncating_conversions() {
    assert_eq!(cvttsd2si64(2.9), 2);
    assert_eq!(cvttsd2si64(-2.9), -2);
    assert_eq!(cvttsd2si64(1.0e19), i64::MIN);
    assert_eq!(cvttss2si64(2.5), 2);
    assert_eq!(cvttss2si64(-2.5), -2);
    assert_eq!(cvttss2si64(f32::NAN), i64::MIN);
}
