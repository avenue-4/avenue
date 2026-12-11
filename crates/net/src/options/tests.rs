use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(std::string::ToString::to_string).collect()
}

#[test]
fn colon_form_is_parsed() {
    let a = args(&["/Applications/SimCity 4.app", "-NetCommandGenerator:on"]);
    assert_eq!(cmdline_switch_value(&a, OPTION_NAME, true).as_deref(), Some("on"));
}

#[test]
fn key_is_case_insensitive_and_all_prefixes_work() {
    for prefix in ["-", "/", "\\"] {
        let a = args(&[&format!("{prefix}netcommandgenerator:Enabled")]);
        assert_eq!(cmdline_switch_value(&a, OPTION_NAME, true).as_deref(), Some("Enabled"));
    }
    assert_eq!(cmdline_switch_value(&args(&["+NetCommandGenerator:on"]), OPTION_NAME, true), None);
}

#[test]
fn empty_value_is_not_a_match() {
    assert_eq!(cmdline_switch_value(&args(&["-NetCommandGenerator:"]), OPTION_NAME, true), None);
    assert_eq!(cmdline_switch_value(&args(&["-NetCommandGenerator=on"]), OPTION_NAME, true), None);
}

#[test]
fn quotes_are_stripped() {
    let a = args(&["-NetCommandGenerator:\"on\""]);
    assert_eq!(cmdline_switch_value(&a, OPTION_NAME, true).as_deref(), Some("on"));
    assert_eq!(cmdline_switch_value(&a, OPTION_NAME, false).as_deref(), Some("\"on\""));
    // Mixed quotes count too (the original only looks at both ends).
    let a = args(&["-NetCommandGenerator:'on\""]);
    assert_eq!(cmdline_switch_value(&a, OPTION_NAME, true).as_deref(), Some("on"));
}

/// The original aborts here (`erase(npos, 1)` throws); we return "".
#[test]
fn lone_quote_value_is_empty_not_a_crash() {
    let a = args(&["-NetCommandGenerator:\""]);
    assert_eq!(cmdline_switch_value(&a, OPTION_NAME, true).as_deref(), Some(""));
    assert!(!is_enabled_value(cmdline_switch_value(&a, OPTION_NAME, true).as_deref()));
}

#[test]
fn only_on_and_enabled_turn_it_on() {
    assert!(is_enabled_value(Some("on")));
    assert!(is_enabled_value(Some("ON")));
    assert!(is_enabled_value(Some("Enabled")));
    assert!(!is_enabled_value(Some("true")));
    assert!(!is_enabled_value(Some("1")));
    assert!(!is_enabled_value(Some("on ")));
    assert!(!is_enabled_value(Some("")));
    assert!(!is_enabled_value(None));
}

#[test]
fn console_is_off_by_default() {
    let cmd = CmdLine::new(args(&["sc4"]));
    assert!(!console_enabled(&cmd));
    let cmd = CmdLine::new(args(&["sc4", "-NetCommandGenerator:enabled"]));
    assert!(console_enabled(&cmd));
}
