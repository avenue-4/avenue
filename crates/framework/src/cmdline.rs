/// Command-line parser over the program's arguments.
/// Stores the arguments in a vector and provides find, substring find, switch presence, insert and erase operations.
use crate::cast::*;
pub struct CmdLine {
    /// The arguments.
    args: Vec<String>,
    /// The command line text (set by the constructor that takes a string slice; the
    /// other constructors of this port leave it empty).
    text: String,
}

/// Characters that mark an argument as a switch: `/`, `-` and `\`.
const SWITCH_CHARS: &[u8] = b"/-\\";

/// Blank characters that separate arguments: tab, line feed and space.
fn is_cmd_blank(c: u8) -> bool {
    c <= 32 && (0x1_0000_0600u64 >> c) & 1 != 0
}

/// The quote strip of `ConvertStringArrayToString`: a token that starts and ends with '"'
/// loses the last byte and then, if it is not empty, the first.
fn strip_token_quotes(t: &mut Vec<u8>) {
    if t.first() == Some(&b'"') && t.last() == Some(&b'"') {
        t.pop();
        if !t.is_empty() {
            t.remove(0);
        }
    }
}

impl CmdLine {
    pub fn new(args: Vec<String>) -> Self {
        Self { args, text: String::new() }
    }

    pub fn from_env() -> Self {
        Self { args: std::env::args().collect(), text: String::new() }
    }

    /// Builds from a command-line string: stores the full text and splits it into arguments with [`Self::convert_string_to_string_array`].
    pub fn from_command_line(text: &str) -> Self {
        let mut args = Vec::new();
        Self::convert_string_to_string_array(text, &mut args);
        Self { args, text: text.to_string() }
    }

    /// Splits `text` into arguments in `out`, after emptying it. A copy of the text loses trailing, then leading, blanks (tab, LF, space); empty text leaves `out` empty.
    /// Otherwise the bytes are walked counting '"': a blank seen when the count so far is even ends a token (the slice before it), and the blanks after it are skipped and the count restarts. The remainder is the last token.
    /// Each token that starts and ends with '"' has them removed ([`strip_token_quotes`]) and is pushed, including empty tokens.
    pub fn convert_string_to_string_array(text: &str, out: &mut Vec<String>) {
        out.clear();
        let mut s: Vec<u8> = text.as_bytes().to_vec();
        while s.last().is_some_and(|&c| is_cmd_blank(c)) {
            s.pop();
        }
        while s.first().is_some_and(|&c| is_cmd_blank(c)) {
            s.remove(0);
        }
        let n = s.len();
        if n == 0 {
            return;
        }
        let at = |i: usize| s.get(i).copied().unwrap_or(0);
        let push = |out: &mut Vec<String>, mut t: Vec<u8>| {
            strip_token_quotes(&mut t);
            out.push(String::from_utf8_lossy(&t).into_owned());
        };
        let (mut start, mut i, mut quotes) = (0usize, 0usize, 0u32);
        loop {
            let c = at(i);
            if is_cmd_blank(c) {
                if quotes & 1 == 0 {
                    push(out, s[start..i].to_vec());
                    // The NUL after the text stops the skip.
                    while is_cmd_blank(at(i + 1)) {
                        i += 1;
                    }
                    start = i + 1;
                    quotes = 0;
                }
            } else {
                quotes += u32::from(c == b'"');
            }
            i += 1;
            if i >= n {
                break;
            }
        }
        push(out, s[start.min(i)..i].to_vec());
    }

    /// Returns the full command-line text.
    pub fn command_line_text(&self) -> &str {
        &self.text
    }

    /// Returns the index of the first argument at or after `start` (treated as 0 if negative) that is a switch for `key`: at least 2 bytes, starting with a switch character, whose remainder after that character equals `key` ignoring case.
    /// Returns -1 when no argument matches.
    pub fn get_index_of_switch_from(&self, key: &str, start: i32) -> i32 {
        let k = key.as_bytes().to_ascii_lowercase();
        for i in start.max(0).wrap::<usize>()..self.args.len() {
            let a = self.args[i].as_bytes();
            if a.len() < 2 || !SWITCH_CHARS.contains(&a[0]) || a.len() - 1 != k.len() {
                continue;
            }
            let rest = a[1..].to_ascii_lowercase();
            if rest.starts_with(&k) {
                return i.trunc::<i32>();
            }
        }
        -1
    }

    /// Returns whether switch `key` is present with a `:value` suffix, storing the value in its original case in `value`. An empty key never matches.
    /// The first argument that starts with a switch character, is at least key length + 3 bytes long, has ':' right after the key, and whose remainder matches the key ignoring case wins. Arguments that fail this test do not stop the search.
    /// With `strip_quotes`, a value that starts with '"' or '\'' and ends with either loses its first byte, then its last byte.
    /// A value that is a single quote character panics, since removing its first and last bytes leaves nothing to remove.
    pub fn is_switch_present_value(&self, key: &str, value: &mut String, strip_quotes: bool) -> bool {
        let k = key.as_bytes().to_ascii_lowercase();
        if k.is_empty() {
            return false;
        }
        for arg in &self.args {
            let a = arg.as_bytes();
            if !SWITCH_CHARS.contains(&a.first().copied().unwrap_or(0)) {
                continue;
            }
            if a.len() < k.len() + 3 || a[k.len() + 1] != b':' {
                continue;
            }
            let lower = a.to_ascii_lowercase();
            if lower[1..=k.len()] != k[..] {
                continue;
            }
            let mut v = a[k.len() + 2..].to_vec();
            if strip_quotes && matches!(v[0], b'"' | b'\'') && matches!(v[v.len() - 1], b'"' | b'\'') {
                v.remove(0);
                assert!(!v.is_empty(), "std::string::erase(npos) on an empty value (out_of_range)");
                v.pop();
            }
            *value = String::from_utf8_lossy(&v).into_owned();
            return true;
        }
        false
    }

    pub fn argc(&self) -> usize {
        self.args.len()
    }

    pub fn argv(&self, index: usize) -> Option<&str> {
        self.args.get(index).map(std::string::String::as_str)
    }

    /// Find exact argument match, returns index. Original: Find(str).
    pub fn find(&self, needle: &str) -> Option<usize> {
        self.args.iter().position(|a| a == needle)
    }

    /// Find argument containing substring. Original: FindSubString(str).
    pub fn find_sub_string(&self, needle: &str) -> Option<usize> {
        self.args.iter().position(|a| a.contains(needle))
    }

    /// Returns whether switch `name` is present, either bare or with a `:value`. Checks [`Self::get_index_of_switch_from`] from 0, falling back to [`Self::is_switch_present_value`] with a scratch value and quote stripping.
    pub fn is_switch_present(&self, name: &str) -> bool {
        if self.get_index_of_switch_from(name, 0) >= 0 {
            return true;
        }
        let mut scratch = String::new();
        self.is_switch_present_value(name, &mut scratch, true)
    }

    /// Get the value of a switch (e.g., "-switch=value" or "-switch value").
    /// Original: IsSwitchPresent(char, outValue)
    pub fn get_switch_value(&self, name: &str) -> Option<String> {
        let dash = format!("-{name}");
        let slash = format!("/{name}");

        for (i, arg) in self.args.iter().enumerate() {
            // Check -switch=value format
            for prefix in &[&dash, &slash] {
                if let Some(rest) = arg.strip_prefix(&format!("{prefix}=")) {
                    return Some(rest.to_string());
                }
            }

            // Check -switch value format (next arg is value)
            if (arg == &dash || arg == &slash) && i + 1 < self.args.len() {
                let next = &self.args[i + 1];
                if !next.starts_with('-') && !next.starts_with('/') {
                    return Some(next.clone());
                }
            }
        }
        None
    }

    /// Find the index of the nth occurrence of a switch.
    /// Original: `GetIndexOfSwitch`
    pub fn get_index_of_switch(&self, name: &str, nth: usize) -> Option<usize> {
        let dash = format!("-{name}");
        let slash = format!("/{name}");
        let mut count = 0;

        for (i, arg) in self.args.iter().enumerate() {
            if arg == &dash
                || arg == &slash
                || arg.starts_with(&format!("{dash}="))
                || arg.starts_with(&format!("{slash}="))
            {
                if count == nth {
                    return Some(i);
                }
                count += 1;
            }
        }
        None
    }

    /// Insert argument at position. Original: `InsertArgument`.
    pub fn insert_argument(&mut self, index: usize, argument: &str) {
        let idx = index.min(self.args.len());
        self.args.insert(idx, argument.to_string());
    }

    /// Erase argument at position. Original: `EraseArgument`.
    pub fn erase_argument(&mut self, index: usize) -> bool {
        if index < self.args.len() {
            self.args.remove(index);
            true
        } else {
            false
        }
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }
}

#[cfg(test)]
mod tests;
