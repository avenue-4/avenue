//! Decides at post-frame init whether the net console is created.
//! It reads the `NetCommandGenerator` switch from the command line with quote stripping on, lowercases the value, and enables the console only for `"on"` or `"enabled"`.

use framework::cmdline::CmdLine;

use crate::ids::{OPTION_NAME, OPTION_VALUE_ENABLED, OPTION_VALUE_ON};

/// Anything that can answer "what is the value of framework option X".
/// In the original this is always the command line (`CmdLine`).
pub trait OptionSource {
    fn option_value(&self, name: &str) -> Option<String>;
}

impl OptionSource for CmdLine {
    fn option_value(&self, name: &str) -> Option<String> {
        cmdline_switch_value(self.args(), name, true)
    }
}

impl<F: Fn(&str) -> Option<String>> OptionSource for F {
    fn option_value(&self, name: &str) -> Option<String> {
        self(name)
    }
}

/// Looks up a `key:value` style switch in the command line arguments.
/// An argument matches when it starts with `/`, `-` or `\`, is at least `key.len() + 3` bytes long, has `:` immediately after the key, and the key matches case-insensitively.
/// The value is everything after the `:`. With `strip_quotes`, a value that both starts and ends with `"` or `'` loses its first and last byte.
/// A value that is a single quote character (e.g. `-NetCommandGenerator:"`) yields an empty value here, which leaves the console off.
/// The framework's command-line parser only handles `-key=value` and `-key value`, so the `:` form is parsed here.
pub fn cmdline_switch_value(args: &[String], key: &str, strip_quotes: bool) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let key = key.as_bytes();
    for arg in args {
        let a = arg.as_bytes();
        if a.is_empty() || !matches!(a[0], b'/' | b'-' | b'\\') {
            continue;
        }
        if a.len() < key.len() + 3 || a[key.len() + 1] != b':' {
            continue;
        }
        if !a[1..=key.len()].eq_ignore_ascii_case(key) {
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

/// The test in `PostFrameWorkInit`: lowercase, then exact compare with `"on"`
/// or `"enabled"`. Anything else (including no option at all) leaves the
/// console off.
pub fn is_enabled_value(value: Option<&str>) -> bool {
    match value {
        None => false,
        Some(v) => {
            let v = v.to_ascii_lowercase();
            v == OPTION_VALUE_ON || v == OPTION_VALUE_ENABLED
        }
    }
}

/// Should `Application` create the console? Reads [`OPTION_NAME`] from `options`.
pub fn console_enabled(options: &dyn OptionSource) -> bool {
    is_enabled_value(options.option_value(OPTION_NAME).as_deref())
}

#[cfg(test)]
mod tests;
