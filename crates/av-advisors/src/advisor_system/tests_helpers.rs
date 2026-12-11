use super::*;

use crate::advice::Advice;
use av_testkit::{FakeCity, World};

fn sys_ptr(sys: &Rc<AdvisorSystem>) -> *mut std::ffi::c_void {
    Rc::as_ptr(sys).cast_mut().cast::<std::ffi::c_void>()
}

fn detokenize(sys: &Rc<AdvisorSystem>, token: &str) -> (bool, String) {
    let mut out = EngineString::from_str("");
    let ok = g_advice_detokenizer_function(&EngineString::from_str(token), &mut out, sys_ptr(sys));
    (ok, out.to_char().to_string())
}

/// Behaviour: a fractional Lua number is cut toward zero. Why: the original converts with the x86 truncating conversion, so 3.9 gives 3 and -3.9 gives -3, never a rounded value.
#[test]
fn low32_truncates_toward_zero() {
    assert_eq!(cvttsd2si_low32(3.9), 3);
    assert_eq!(cvttsd2si_low32(-3.9), -3);
    assert_eq!(cvttsd2si_low32(0.0), 0);
    assert_eq!(cvttsd2si_low32(-1.0), -1);
}

/// Behaviour: NaN gives 0. Why: the x86 conversion of NaN yields the "integer indefinite" 0x8000000000000000, whose low 32 bits are 0.
#[test]
fn low32_of_nan_is_zero() {
    assert_eq!(cvttsd2si_low32(f64::NAN), 0);
}

/// Behaviour: values beyond the 64-bit range give 0 in both directions. Why: the original's conversion returns the indefinite value (low half 0) when the value does not fit in 64 bits, instead of saturating like Rust.
#[test]
fn low32_out_of_range_is_zero() {
    assert_eq!(cvttsd2si_low32(1.0e19), 0);
    assert_eq!(cvttsd2si_low32(-1.0e19), 0);
    assert_eq!(cvttsd2si_low32(f64::INFINITY), 0);
    assert_eq!(cvttsd2si_low32(f64::NEG_INFINITY), 0);
}

/// Behaviour: only the low 32 bits of the 64-bit result are kept. Why: the original stores the 64-bit result in a 32-bit int, so 2^32 + 5 reads back as 5 and 2^31 reads back as the most negative int.
#[test]
fn low32_keeps_the_low_half() {
    assert_eq!(cvttsd2si_low32(4_294_967_301.0), 5);
    assert_eq!(cvttsd2si_low32(2_147_483_648.0), i32::MIN);
    assert_eq!(cvttsd2si_low32(1_099_511_627_783.0), 7);
    assert_eq!(cvttsd2si_low32(-4_294_967_297.0), -1);
}

/// Behaviour: a plain 8-digit hex field is read whole and the position moves past it. Why: the link text is parsed with a width-8 hex scan, and the advisor id and session id are the two fields.
#[test]
fn hex8_reads_one_full_field() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"0000001d", &mut p), Some(0x1d));
    assert_eq!(p, 8);
}

/// Behaviour: only 8 characters are taken even when more hex digits follow. Why: the scan format has a field width of 8, so a longer run is split between the two fields.
#[test]
fn hex8_stops_at_the_field_width() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"123456789", &mut p), Some(0x1234_5678));
    assert_eq!(p, 8);
    assert_eq!(scan_hex8(b"123456789", &mut p), Some(9));
    assert_eq!(p, 9);
}

/// Behaviour: the field stops at the first character that is not a hex digit. Why: the scan matches the longest hex prefix and leaves the rest unread.
#[test]
fn hex8_stops_at_a_non_hex_character() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"12zz", &mut p), Some(0x12));
    assert_eq!(p, 2);
}

/// Behaviour: leading white space is skipped and does not count toward the width. Why: the scan skips blanks before a hex field, so "  00000001" still reads all eight digits.
#[test]
fn hex8_skips_leading_white_space() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"  \t00000001", &mut p), Some(1));
    assert_eq!(p, 11);
}

/// Behaviour: an empty text or a text with no hex digit gives no value and leaves the position alone. Why: the scan reports a failed match, and the link is then run as plain script text.
#[test]
fn hex8_without_digits_matches_nothing() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"", &mut p), None);
    assert_eq!(scan_hex8(b"   ", &mut p), None);
    assert_eq!(scan_hex8(b"g1", &mut p), None);
    assert_eq!(p, 0);
}

/// Behaviour: a 0x prefix is accepted and the digits after it are read. Why: the hex scan allows the prefix, which counts toward the width of 8.
#[test]
fn hex8_accepts_a_0x_prefix() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"0x1f", &mut p), Some(0x1f));
    assert_eq!(p, 4);
    let mut p = 0;
    assert_eq!(scan_hex8(b"0X1F", &mut p), Some(0x1f));
}

/// Behaviour: a minus sign negates the value as an unsigned 32-bit number, a plus sign keeps it. Why: the scan accepts an optional sign and stores the wrapped value in an unsigned int.
#[test]
fn hex8_applies_a_sign() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"-1", &mut p), Some(0xffff_ffff));
    let mut p = 0;
    assert_eq!(scan_hex8(b"+5", &mut p), Some(5));
}

/// Behaviour: the sign counts toward the width of 8, so only 7 digits follow it. Why: the field width covers every character of the field, sign included.
#[test]
fn hex8_sign_counts_toward_the_width() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"-1234567890", &mut p), Some(0x0123_4567u32.wrapping_neg()));
    assert_eq!(p, 8);
}

/// Behaviour: upper and lower case digits read the same. Why: the scan accepts both cases of A to F.
#[test]
fn hex8_is_case_insensitive() {
    let mut p = 0;
    assert_eq!(scan_hex8(b"AbCdEf01", &mut p), Some(0xabcd_ef01));
}

/// Behaviour: a link made of two 8-digit fields reads both ids in order. Why: the advisor link is "advisor id" then "session id", each as eight hex digits.
#[test]
fn hex8_reads_two_fields_in_a_row() {
    let s = b"0000001d00000005";
    let mut p = 0;
    assert_eq!(scan_hex8(s, &mut p), Some(0x1d));
    assert_eq!(scan_hex8(s, &mut p), Some(5));
    assert_eq!(p, 16);
    assert_eq!(scan_hex8(s, &mut p), None);
}

/// Behaviour: the popup priority thresholds are all 100 before any script data is read. Why: the original fills the three slots with 100 first and returns when there is no scripting context.
#[test]
fn thresholds_default_to_100_without_a_script() {
    let sys = AdvisorSystem::new();
    sys.init_advice_popup_priority_thresholds();
    assert_eq!(sys.popup_priority_thresholds(), [100, 100, 100]);
}

/// Behaviour: a repeated init puts back any changed threshold to 100. Why: the original resets the three slots every time before reading the table.
#[test]
fn thresholds_reset_on_every_init() {
    let sys = AdvisorSystem::new();
    sys.put_popup_priority_thresholds([1, 2, 3]);
    sys.init_advice_popup_priority_thresholds();
    assert_eq!(sys.popup_priority_thresholds(), [100, 100, 100]);
}

/// Behaviour: the threshold follows the city difficulty: level 0 uses the low slot, level 1 the medium slot, level 2 the high slot. Why: the original picks the slot by the city difficulty, and any level other than 1 or 2 falls back to the low slot.
#[test]
fn threshold_follows_the_difficulty_level() {
    for (level, want) in [(0, 10), (1, 20), (2, 30), (3, 10), (-1, 10)] {
        let _w = World::builder().city(FakeCity::new().with_difficulty(level).rc()).build();
        let sys = AdvisorSystem::new();
        sys.put_popup_priority_thresholds([10, 20, 30]);
        assert_eq!(sys.get_advice_popup_priority_threshold(), want, "difficulty {level}");
    }
}

/// Behaviour: a new system has an empty advice context. Why: the context stack only holds advices pushed while a trigger or link script runs.
#[test]
fn context_advice_is_empty_at_first() {
    let sys = AdvisorSystem::new();
    assert!(sys.get_context_advice().is_none());
    assert!(sys.pop_context_advice().is_none());
}

/// Behaviour: pushed advices come back last in, first out, and the top is readable without removing it. Why: nested scripts push the advice they run for and pop it when they end, so the inner one is always the current one.
#[test]
fn context_advice_is_a_stack() {
    let sys = AdvisorSystem::new();
    let a = Advice::new();
    let b = Advice::new();
    let (da, db): (Rc<dyn AdviceInterface>, Rc<dyn AdviceInterface>) = (a.clone(), b.clone());
    sys.push_context_advice(Some(&da));
    sys.push_context_advice(Some(&db));
    let top = sys.get_context_advice().expect("top");
    assert_eq!(Rc::as_ptr(&top).cast::<()>(), Rc::as_ptr(&b).cast::<()>());
    let popped = sys.pop_context_advice().expect("popped");
    assert_eq!(Rc::as_ptr(&popped).cast::<()>(), Rc::as_ptr(&b).cast::<()>());
    let top = sys.get_context_advice().expect("new top");
    assert_eq!(Rc::as_ptr(&top).cast::<()>(), Rc::as_ptr(&a).cast::<()>());
}

/// Behaviour: pushing "no advice" hides the advice below it. Why: the original pushes whatever pointer it is given, so a null push makes the current advice null until it is popped.
#[test]
fn context_advice_null_push_hides_the_one_below() {
    let sys = AdvisorSystem::new();
    let a = Advice::new();
    let da: Rc<dyn AdviceInterface> = a;
    sys.push_context_advice(Some(&da));
    sys.push_context_advice(None);
    assert!(sys.get_context_advice().is_none());
    assert!(sys.pop_context_advice().is_none());
    assert!(sys.get_context_advice().is_some());
}

/// Behaviour: the link token with no current advice writes a link of two zero fields. Why: the link carries the advisor id and the session id of the current advice, both 0 when there is none.
#[test]
fn link_token_without_advice_is_all_zero() {
    let sys = AdvisorSystem::new();
    assert_eq!(detokenize(&sys, "link_id"), (true, "sc4://advice/0000000000000000".to_string()));
}

/// Behaviour: the link token writes the current advice's advisor id and session id as two 8-digit lowercase hex fields. Why: the link text is read back with the same two-field format, so a click finds the same advice again.
#[test]
fn link_token_writes_advisor_and_session_ids() {
    let sys = AdvisorSystem::new();
    let a = Advice::new();
    a.put_advisor_id(0x1d);
    a.put_session_id(0xabc);
    let da: Rc<dyn AdviceInterface> = a;
    sys.push_context_advice(Some(&da));
    assert_eq!(detokenize(&sys, "link_id"), (true, "sc4://advice/0000001d00000abc".to_string()));
}

/// Behaviour: the situation link token writes the same link as the plain one. Why: both tokens are handled by one branch in the original.
#[test]
fn situation_link_token_matches_the_plain_link() {
    let sys = AdvisorSystem::new();
    let a = Advice::new();
    a.put_advisor_id(7);
    a.put_session_id(9);
    let da: Rc<dyn AdviceInterface> = a;
    sys.push_context_advice(Some(&da));
    assert_eq!(detokenize(&sys, "sit_link_id"), detokenize(&sys, "link_id"));
}

/// Behaviour: tokens are trimmed and compared without regard to case. Why: the original trims the token and compares with the case-insensitive string comparison.
#[test]
fn token_is_trimmed_and_case_insensitive() {
    let sys = AdvisorSystem::new();
    assert_eq!(detokenize(&sys, "  LINK_ID \t"), (true, "sc4://advice/0000000000000000".to_string()));
}

/// Behaviour: the advisor name token with no current advice fails and writes the unknown-token text. Why: the original writes "%UNKNOWN TOKEN --token--%" and returns false when a known token cannot be filled in.
#[test]
fn advisor_token_without_advice_is_unknown() {
    let sys = AdvisorSystem::new();
    assert_eq!(detokenize(&sys, "advisor"), (false, "%UNKNOWN TOKEN --advisor--%".to_string()));
}

/// Behaviour: the advisor name token fails when the current advice names an advisor the system does not have. Why: the name is read from the advisor found by id, and a missing advisor leaves the token unknown.
#[test]
fn advisor_token_with_a_missing_advisor_is_unknown() {
    let sys = AdvisorSystem::new();
    let a = Advice::new();
    a.put_advisor_id(0x1234);
    let da: Rc<dyn AdviceInterface> = a;
    sys.push_context_advice(Some(&da));
    assert_eq!(detokenize(&sys, "advisor"), (false, "%UNKNOWN TOKEN --advisor--%".to_string()));
}

/// Behaviour: the reward cost tokens fail with no current advice. Why: both costs come from the data of the advice's event subject, so no advice means no cost.
#[test]
fn reward_cost_tokens_without_advice_are_unknown() {
    let sys = AdvisorSystem::new();
    assert_eq!(
        detokenize(&sys, "building_initial_cost"),
        (false, "%UNKNOWN TOKEN --building_initial_cost--%".to_string())
    );
    assert_eq!(
        detokenize(&sys, "building_monthly_cost"),
        (false, "%UNKNOWN TOKEN --building_monthly_cost--%".to_string())
    );
}

/// Behaviour: the reward cost tokens fail when the advice has no event subject. Why: the original reads the cost from the subject and reports an unknown token when there is none.
#[test]
fn reward_cost_tokens_without_subject_are_unknown() {
    let sys = AdvisorSystem::new();
    let a = Advice::new();
    let da: Rc<dyn AdviceInterface> = a;
    sys.push_context_advice(Some(&da));
    assert!(!detokenize(&sys, "building_initial_cost").0);
    assert!(!detokenize(&sys, "building_monthly_cost").0);
}

/// Behaviour: the mission tokens fail when there is no city. Why: they read the city's situation manager, and without one the original reports an unknown token.
#[test]
fn mission_tokens_without_a_city_are_unknown() {
    av_iface::prelude::ctx().set_city(None);
    let sys = AdvisorSystem::new();
    for tok in [
        "mission_target",
        "num_targets",
        "cur_target_index",
        "num_targets_remaining",
        "mission_mayor_rating",
        "mission_money",
    ] {
        let (ok, text) = detokenize(&sys, tok);
        assert!(!ok, "{tok}");
        assert_eq!(text, format!("%UNKNOWN TOKEN --{tok}--%"));
    }
}

/// Behaviour: the failure tokens of a mission fail when no situation is active. Why: they read the active situation's failure data and report an unknown token when there is none.
#[test]
fn failure_tokens_without_a_city_are_unknown() {
    av_iface::prelude::ctx().set_city(None);
    let sys = AdvisorSystem::new();
    assert!(!detokenize(&sys, "mission_failure_mayor_rating").0);
    assert!(!detokenize(&sys, "mission_failure_money").0);
}

/// Behaviour: the unknown-token text is "%UNKNOWN TOKEN --" then the token then "--%". Why: the original's format is "%%UNKNOWN TOKEN --%s--%%", where "%%" prints one percent sign.
#[test]
fn unknown_token_text_has_single_percent_signs() {
    let mut out = EngineString::from_str("");
    unknown_token(&EngineString::from_str("abc"), &mut out);
    assert_eq!(out.to_char(), "%UNKNOWN TOKEN --abc--%");
}

/// Behaviour: the advisor system names and the cheat strings are the fixed texts the game's scripts and cheat box use. Why: the Lua table is called "advisors", and the cheat box matches "`DollyLlama`" and "Adv".
#[test]
fn fixed_names_match_the_scripts() {
    assert_eq!(K_ADVISOR_TABLE_NAME, "advisors");
    assert_eq!(K_ADVISOR_LINK_PREFIX_FORMAT, "sc4://advice/%08x%08x");
    assert_eq!(K_CHEAT_CODE_ADVISOR_SYSTEM_LLAMA_HEAD_STRING, "DollyLlama");
    assert_eq!(K_CHEAT_CODE_ADVISOR_STRING, "Adv");
}
