//! Framework options as `Log` and the `Tools` director read them.
//! Both read the framework's command line object.
//! * The value-returning lookup, `cmdline_switch_value`-style with `strip_quotes`, reads `filterLevel` and `logLevel` when the logging service initialises;
//! * The presence-only lookup reads `Spy` when the tools director post-initialises.
//!   The `framework` crate's `CmdLine` only supports the `-key=value` form, so the `-key:value` form is implemented here. The same code exists in `net::options`; the two crates do not depend on each other.

use framework::cmdline::CmdLine;

pub trait OptionSource {
    /// `IsSwitchPresent(key, value&, true)`: the value of `-key:value`.
    fn option_value(&self, name: &str) -> Option<String>;
    /// `IsSwitchPresent(key)`: `-key` alone or with a value.
    fn option_present(&self, name: &str) -> bool {
        self.option_value(name).is_some()
    }
}

impl OptionSource for CmdLine {
    fn option_value(&self, name: &str) -> Option<String> {
        cmdline_switch_value(self.args(), name, true)
    }
    fn option_present(&self, name: &str) -> bool {
        cmdline_switch_present(self.args(), name)
    }
}

/// Closure source, handy for tests and for a host that keeps options elsewhere.
impl<F: Fn(&str) -> Option<String>> OptionSource for F {
    fn option_value(&self, name: &str) -> Option<String> {
        self(name)
    }
}

fn is_switch_char(c: u8) -> bool {
    matches!(c, b'/' | b'-' | b'\\')
}

/// Returns the value for switch `key`, optionally stripping quotes from it.
pub fn cmdline_switch_value(args: &[String], key: &str, strip_quotes: bool) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let key = key.as_bytes();
    for arg in args {
        let a = arg.as_bytes();
        if a.is_empty() || !is_switch_char(a[0]) {
            continue;
        }
        if a.len() < key.len() + 3 || a[key.len() + 1] != b':' || !a[1..=key.len()].eq_ignore_ascii_case(key) {
            continue;
        }
        let mut value = a[key.len() + 2..].to_vec();
        if strip_quotes && matches!(value.first(), Some(b'"' | b'\'')) && matches!(value.last(), Some(b'"' | b'\'')) {
            value.remove(0);
            value.pop();
        }
        return Some(String::from_utf8_lossy(&value).into_owned());
    }
    None
}

/// A switch counts as present if a bare `-key` matches (at least two bytes long, exactly one byte longer than `key`, and matching in lowercase) or if it appears in the `-key:value` form.
pub fn cmdline_switch_present(args: &[String], key: &str) -> bool {
    let k = key.as_bytes();
    let bare = args.iter().any(|arg| {
        let a = arg.as_bytes();
        a.len() >= 2 && is_switch_char(a[0]) && a[1..].eq_ignore_ascii_case(k)
    });
    bare || cmdline_switch_value(args, key, true).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(std::string::ToString::to_string).collect()
    }

    #[test]
    fn value_and_presence() {
        let a = args(&["sc4", "-logLevel:Sim=debug:errors", "/gzspy"]);
        assert_eq!(cmdline_switch_value(&a, "LOGLEVEL", true).as_deref(), Some("Sim=debug:errors"));
        assert!(cmdline_switch_present(&a, "GZSpy"));
        assert!(!cmdline_switch_present(&a, "filterLevel"));
    }

    /// `GetIndexOfSwitch` skips arguments shorter than 2 bytes, so a lone "-"
    /// is not an empty-named switch.
    #[test]
    fn lone_switch_char_is_not_a_switch() {
        assert!(!cmdline_switch_present(&args(&["sc4", "-", "/"]), ""));
        assert!(cmdline_switch_present(&args(&["sc4", "\\g"]), "G"));
    }
}
