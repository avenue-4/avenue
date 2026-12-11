//! Command-line parsing for the queries `ReadCommandLine`, `IsStartupResolutionOK` and `DoPreferencesChanged`.
//! Syntax: string switches are `-name:value`, with `-`, `/` or `\` as the prefix. Char switches are `-xVALUE`, with only `-` as the prefix. This differs from `framework::cmdline::CmdLine`, which accepts `-name=value` and `-name value`.
//! Arguments are byte strings. Case-folding and comparisons are bytewise ASCII lowercase.

/// Prefix characters of the string switches and of `GetIndexOfSwitch`: the
/// short `std::string` "/-\\" (6, 0x5c2d2f) both build.
use framework::cast::*;
const SWITCH_PREFIXES: &[u8] = b"/-\\";

/// The command line as far as the preferences code reads it: the argument vector,
/// argv[0] included.
pub struct CmdLine<'a> {
    pub args: &'a [String],
}

fn lower(s: &[u8]) -> Vec<u8> {
    s.to_ascii_lowercase()
}

impl CmdLine<'_> {
    /// Reports whether the single-char switch `c` is present, matching case-insensitively. The argument must be at least 2 bytes, start with `-`, and have `c` as its second byte. The rest of the argument is the value.
    /// With `quotes`, a `-c"..."` value of 4+ bytes loses its quotes. A bare `-c` returns true without assigning `value`, so the caller's existing value is kept.
    pub fn is_char_switch_present(&self, c: u8, value: &mut Vec<u8>, quotes: bool) -> bool {
        let (lo, up) = (c.to_ascii_lowercase(), c.to_ascii_uppercase());
        for a in self.args.iter().map(std::string::String::as_bytes) {
            if a.len() < 2 || a[0] != b'-' || (a[1] != lo && a[1] != up) {
                continue;
            }
            let n = a.len();
            if n == 2 {
                return true;
            }
            if quotes && n >= 4 && a[2] == b'"' && a[n - 1] == b'"' {
                // len 4 -> "" (resize 0), else substr(3, min(n-4, n-3)).
                *value = if n == 4 { Vec::new() } else { a[3..3 + (n - 4)].to_vec() };
                return true;
            }
            *value = a[2..].to_vec();
            return true;
        }
        false
    }

    /// Reports whether the named switch is present with a value after `:`. The argument must start with `/`, `-` or `\`, be at least `name.len() + 3` bytes, have `:` right after the name, and match the name case-insensitively.
    /// `value` receives the bytes after the `:`, in original case. With `quotes`, a value that starts and ends with `"` or `'` loses both ends. An empty name is never present.
    pub fn is_switch_present(&self, name: &str, value: &mut Vec<u8>, quotes: bool) -> bool {
        let name = lower(name.as_bytes());
        let n = name.len();
        if n == 0 {
            return false;
        }
        for a in self.args.iter().map(std::string::String::as_bytes) {
            if a.is_empty() || !SWITCH_PREFIXES.contains(&a[0]) {
                continue;
            }
            if a.len() < n + 3 || a[n + 1] != b':' {
                continue;
            }
            let la = lower(a);
            if la[1..=n] != name[..] {
                continue;
            }
            let mut v = a[n + 2..].to_vec();
            if quotes && matches!(v[0], b'"' | b'\'') && matches!(v[v.len() - 1], b'"' | b'\'') {
                // erase(0, 1) then erase(size - 1, 1). A lone quote leaves an
                // empty string and the second erase(npos, 1) throws
                // out_of_range in the original; here it stays empty.
                v.remove(0);
                v.pop();
            }
            *value = v;
            return true;
        }
        false
    }

    /// Returns the index of the first argument at or after `start` that is `name` with a `/`, `-` or `\` prefix, compared case-insensitively. Returns -1 if none.
    pub fn get_index_of_switch(&self, name: &str, start: i32) -> i32 {
        let name = lower(name.as_bytes());
        for (i, a) in self.args.iter().map(std::string::String::as_bytes).enumerate().skip(start.max(0).wrap::<usize>())
        {
            if a.len() >= 2 && SWITCH_PREFIXES.contains(&a[0]) && a.len() - 1 == name.len() && lower(&a[1..]) == name {
                return i.trunc::<i32>();
            }
        }
        -1
    }
}

/// The on/off tests `ReadCommandLine` repeats per switch after `MakeLower`:
/// "off"/"disabled" -> Some(false), "on"/"enabled" -> Some(true), anything
/// else leaves the preference alone.
pub fn on_off(lowered: &[u8]) -> Option<bool> {
    match lowered {
        b"off" | b"disabled" => Some(false),
        b"on" | b"enabled" => Some(true),
        _ => None,
    }
}

/// `sscanf(s, "%ux%ux%u", &a, &b, &c)`: each `%u` skips white space, takes
/// an optional sign and decimal digits (strtoul: saturating, a minus negates
/// modulo 2^64) and stores the low 32 bits; each literal `x` must be the next
/// byte. Stops at the first failure; earlier stores stay.
pub fn scan_uxuxu(s: &[u8], out: [&mut u32; 3]) {
    let mut i = 0;
    for (k, slot) in out.into_iter().enumerate() {
        if k > 0 {
            if s.get(i) != Some(&b'x') {
                return;
            }
            i += 1;
        }
        while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            i += 1;
        }
        let neg = s.get(i) == Some(&b'-');
        if matches!(s.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let start = i;
        let mut v: u64 = 0;
        let mut overflow = false;
        while i < s.len() && s[i].is_ascii_digit() {
            match v.checked_mul(10).and_then(|x| x.checked_add(u64::from(s[i] - b'0'))) {
                Some(x) => v = x,
                None => overflow = true,
            }
            i += 1;
        }
        if i == start {
            return;
        }
        if overflow {
            v = u64::MAX;
        } else if neg {
            v = v.wrapping_neg();
        }
        *slot = v.trunc::<u32>();
    }
}

/// Returns true if `s` is an absolute path with no `/.` (or `\.`) component start.
/// A Unix path starts with `/`; a Windows path starts with a drive (`C:/` or `C:\`) or
/// is a UNC path (`\\server\share`), with either kind of separator.
pub fn is_full_path(s: &[u8]) -> bool {
    let rooted = s.first() == Some(&b'/')
        || matches!(s, [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic())
        || s.starts_with(b"\\\\");
    rooted && !s.windows(2).any(|w| matches!(w, [b'/' | b'\\', b'.']))
}

/// The user data folder a `UserDir` value names, ending in a path separator because file names
/// are appended to it directly. None when the value is not a full path ([`is_full_path`]).
pub fn user_dir_path(value: &[u8]) -> Option<String> {
    if !is_full_path(value) {
        return None;
    }
    let mut dir = String::from_utf8_lossy(value).into_owned();
    if !dir.ends_with(['/', '\\']) {
        dir.push('/');
    }
    Some(dir)
}

/// A `CPUPriority` value: "high" gives true, "low" false, in any case; anything else None.
pub fn cpu_priority(value: &[u8]) -> Option<bool> {
    if value.eq_ignore_ascii_case(b"high") {
        Some(true)
    } else if value.eq_ignore_ascii_case(b"low") {
        Some(false)
    } else {
        None
    }
}

/// Parses a hexadecimal `u32`. Skips leading white space and an optional `0x`, then reads up to 8 hex digits.
pub fn ato_uint32_hex_a(s: &[u8]) -> u32 {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while matches!(at(i), b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    if at(i) == b'0' && (at(i + 1) | 0x20) == b'x' {
        i += 2;
    }
    let mut v: u32 = 0;
    for k in 0..8 {
        let Some(d) = (at(i + k) as char).to_digit(16) else { break };
        v = (v << 4) | d;
    }
    v
}

/// `std::string::find(needle) != npos`.
pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// File names are appended to the user folder as it is, so it must end in a separator.
    #[test]
    fn user_dir_gets_a_trailing_separator() {
        assert_eq!(user_dir_path(b"D:\\SC4").as_deref(), Some("D:\\SC4/"));
        assert_eq!(user_dir_path(b"D:\\SC4\\").as_deref(), Some("D:\\SC4\\"));
        assert_eq!(user_dir_path(b"/home/a/SC4").as_deref(), Some("/home/a/SC4/"));
        assert_eq!(user_dir_path(b"/home/a/SC4/").as_deref(), Some("/home/a/SC4/"));
        for rejected in [&b"relative"[..], b"/home/a/.sc4", b"D:\\a\\.\\b", b""] {
            assert_eq!(user_dir_path(rejected), None, "{}", String::from_utf8_lossy(rejected));
        }
    }

    #[test]
    fn cpu_priority_switch_values() {
        let read = |arg: &str| {
            let args = ["sc4".to_string(), arg.to_string()];
            let mut v = Vec::new();
            CmdLine { args: &args }.is_switch_present("CPUPriority", &mut v, true).then(|| cpu_priority(&v)).flatten()
        };
        assert_eq!(read("-CPUPriority:low"), Some(false));
        assert_eq!(read("-CPUPriority:high"), Some(true));
        assert_eq!(read("/cpupriority:\"HIGH\""), Some(true));
        assert_eq!(read("-CPUPriority:normal"), None);
        assert_eq!(read("-CPUPriority"), None);
    }
}
