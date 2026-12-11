//! Command-line parsing: the constructor from a C-style string splits the raw command line into arguments. Lookups then check whether a switch is present, read a switch's value (the `IsSwitchPresent` overload that takes a value out-parameter and a bool), and find the index of a switch.

use framework::cmdline::CmdLine;

/// Result of `is_switch_present_value` as (found, value).
fn value(cmd: &CmdLine, key: &str, strip: bool) -> (bool, String) {
    let mut v = "unset".to_string();
    let r = cmd.is_switch_present_value(key, &mut v, strip);
    (r, v)
}

/// Blanks (tab, LF, space; CR is not a blank) split tokens; keys match case-insensitively with
/// the switch characters; "key:value" returns the value with the original's case.
#[test]
fn splits_on_blanks_and_finds_switches() {
    let cmd = CmdLine::from_command_line("  sc4 -w   -r1024x768\t/CustomResolution:enabled \n -Intro:off\r  ");
    let args: Vec<&str> = cmd.args().iter().map(std::string::String::as_str).collect();
    assert_eq!(args, ["sc4", "-w", "-r1024x768", "/CustomResolution:enabled", "-Intro:off\r"]);
    assert!(cmd.is_switch_present("w") && cmd.is_switch_present("W"));
    assert!(!cmd.is_switch_present("x") && !cmd.is_switch_present("intro:"));
    assert_eq!(cmd.get_index_of_switch_from("w", 0), 1);
    assert_eq!(cmd.get_index_of_switch_from("w", 2), -1);
    assert_eq!(cmd.get_index_of_switch_from("r1024x768", 2), 2);
    assert_eq!(value(&cmd, "customresolution", true), (true, "enabled".to_string()));
    assert_eq!(value(&cmd, "intro", true), (true, "off\r".to_string()));
    // A switch without ":value" leaves the output untouched.
    assert_eq!(value(&cmd, "w", true), (false, "unset".to_string()));
}

/// Empty and blank-only lines have no arguments.
#[test]
fn empty_lines_have_no_arguments() {
    for line in ["", "   \t\n  "] {
        let cmd = CmdLine::from_command_line(line);
        assert_eq!(cmd.argc(), 0);
        assert!(!cmd.is_switch_present("a"));
        assert_eq!(cmd.get_index_of_switch_from("a", 0), -1);
    }
}

/// A blank inside an odd number of quotes does not split; only a token wrapped in '"' loses
/// them; the value keeps its quotes unless `strip` is set.
#[test]
fn quotes_and_value_stripping() {
    let cmd = CmdLine::from_command_line("\"C:\\Program Files\\sc4.exe\" -UserDir:\"C:\\My Docs\\\" \"\" \"x -k:'v'");
    let args: Vec<&str> = cmd.args().iter().map(std::string::String::as_str).collect();
    assert_eq!(args, ["C:\\Program Files\\sc4.exe", "-UserDir:\"C:\\My Docs\\\"", "", "\"x -k:'v'"]);
    assert_eq!(value(&cmd, "userdir", true), (true, "C:\\My Docs\\".to_string()));
    assert_eq!(value(&cmd, "UserDir", false), (true, "\"C:\\My Docs\\\"".to_string()));
    assert!(!cmd.is_switch_present("k"));

    let cmd = CmdLine::from_command_line("a \"b c\" d\"e f\"g \"h");
    let args: Vec<&str> = cmd.args().iter().map(std::string::String::as_str).collect();
    assert_eq!(args, ["a", "b c", "d\"e f\"g", "\"h"]);
}

/// The quote strip: '"' or '\'' at both ends (also mixed), an odd '"' keeps the next blank.
#[test]
fn value_quote_strip() {
    let cmd = CmdLine::from_command_line("-dd:\"z\" -ee:'' -mm:'z\" -hh:\"a' -gg:'x\"");
    assert_eq!(value(&cmd, "dd", true), (true, "z".to_string()));
    assert_eq!(value(&cmd, "dd", false), (true, "\"z\"".to_string()));
    assert_eq!(value(&cmd, "ee", true), (true, String::new()));
    assert_eq!(value(&cmd, "ee", false), (true, "''".to_string()));
    assert_eq!(value(&cmd, "gg", true), (true, "x".to_string()));
    assert_eq!(value(&cmd, "mm", true), (true, "z\" -hh:\"a".to_string()));
    assert!(!cmd.is_switch_present("hh"));
}

/// Every switch character, a lone '-', and the index search from a start position.
#[test]
fn switch_characters_and_index_search() {
    let cmd = CmdLine::from_command_line("-a \\B -c:One /c:Two - -:x");
    assert!(cmd.is_switch_present("a") && cmd.is_switch_present("b"));
    assert_eq!(value(&cmd, "c", true), (true, "One".to_string()));
    assert!(!cmd.is_switch_present(""));

    let cmd = CmdLine::from_command_line("-k -kk -k -k:v");
    assert_eq!(cmd.get_index_of_switch_from("k", 0), 0);
    assert_eq!(cmd.get_index_of_switch_from("k", 2), 2);
    assert_eq!(cmd.get_index_of_switch_from("kk", 0), 1);
    assert_eq!(cmd.get_index_of_switch_from("kk", 2), -1);
    assert_eq!(value(&cmd, "k", true), (true, "v".to_string()));
    assert_eq!(value(&cmd, "kk", true), (false, "unset".to_string()));

    let cmd = CmdLine::from_command_line("x y z -gzspy");
    assert_eq!(cmd.get_index_of_switch_from("GZSpy", 0), 3);
    assert_eq!(cmd.get_index_of_switch_from("GZSpy", 2), 3);
    assert!(!cmd.is_switch_present("gz"));
}

/// The command line text is kept as given, not the trimmed copy.
#[test]
fn keeps_the_text() {
    assert_eq!(CmdLine::from_command_line("  a b ").command_line_text(), "  a b ");
}
