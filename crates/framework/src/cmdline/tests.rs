use super::*;

fn make_cmdline(args: &[&str]) -> CmdLine {
    CmdLine::new(args.iter().map(std::string::ToString::to_string).collect())
}

#[test]
fn test_find() {
    let cmd = make_cmdline(&["sc4", "-r", "1024x768", "-fullscreen"]);
    assert_eq!(cmd.find("-r"), Some(1));
    assert_eq!(cmd.find("-fullscreen"), Some(3));
    assert_eq!(cmd.find("-windowed"), None);
}

#[test]
fn test_find_sub_string() {
    let cmd = make_cmdline(&["sc4", "-resolution=1024x768"]);
    assert_eq!(cmd.find_sub_string("resolution"), Some(1));
    assert_eq!(cmd.find_sub_string("missing"), None);
}

#[test]
fn test_is_switch_present() {
    let cmd = make_cmdline(&["sc4", "-fullscreen", "/debug"]);
    assert!(cmd.is_switch_present("fullscreen"));
    assert!(cmd.is_switch_present("debug"));
    assert!(!cmd.is_switch_present("windowed"));
}

#[test]
fn test_get_switch_value_equals() {
    let cmd = make_cmdline(&["sc4", "-r=1024x768"]);
    assert_eq!(cmd.get_switch_value("r"), Some("1024x768".to_string()));
}

#[test]
fn test_get_switch_value_space() {
    let cmd = make_cmdline(&["sc4", "-r", "1024x768"]);
    assert_eq!(cmd.get_switch_value("r"), Some("1024x768".to_string()));
}

#[test]
fn test_insert_erase() {
    let mut cmd = make_cmdline(&["sc4", "-debug"]);
    assert_eq!(cmd.argc(), 2);

    cmd.insert_argument(1, "-verbose");
    assert_eq!(cmd.argc(), 3);
    assert_eq!(cmd.argv(1), Some("-verbose"));

    assert!(cmd.erase_argument(1));
    assert_eq!(cmd.argc(), 2);
    assert_eq!(cmd.argv(1), Some("-debug"));
}

#[test]
fn test_get_index_of_switch_nth() {
    let cmd = make_cmdline(&["sc4", "-v", "a", "-v", "b"]);
    assert_eq!(cmd.get_index_of_switch("v", 0), Some(1));
    assert_eq!(cmd.get_index_of_switch("v", 1), Some(3));
    assert_eq!(cmd.get_index_of_switch("v", 2), None);
}
