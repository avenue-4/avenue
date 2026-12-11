//! File, directory and string helpers used by the radio, with macOS semantics: matching is case-insensitive, there is no `{a,b}` alternation, and a failing stat ends the scan.
//! `FileFindFirst`/`FileFindNext`: the pattern is split at its last '/'. The prefix is opened as a directory and each entry is matched with `fnmatch(pattern, name, 16)`, where 16 is `FNM_CASEFOLD` on macOS. So matching is case-insensitive, `*` also matches a leading '.', and `"*.mp3,*.wav"` is one literal pattern. Each match is `stat`ed as `dir + name`, and a failing stat ends the scan. The directory flag comes from `S_ISDIR(st_mode)`. Without a '/', the directory is "./".
//! Directory listing: the path always ends with '/', and the default filter is "*". `.` and `..` are listed only when requested, which the radio never does. Entries keep `readdir` order, the same as `std::fs::read_dir` on the same file system.
//! `FileExists` is `stat() == 0`. The modification time is `st_mtime` truncated to the low 32 bits, or 0 when stat fails. Encoding conversion before either is the identity for the UTF-8 paths used here.
//! Splitpath: the directory runs up to the last '/', and the extension starts at the last '.' when it lies after that '/'. Each part is capped at 255 bytes.
//! String helpers: split by delimiter or token, Trim (space and tab only), Right, Find/RFind, Erase and Strncpy, all with `std::string` semantics.

use framework::cast::*;
use std::fs;
use std::path::Path;

/// Default directory filter: matches every name.
pub const SZ_DEFAULT_FILTER: &str = "*";
/// Name of the current directory.
pub const SZ_CURRENT_DIR_NAME: &str = ".";
/// Name of the parent directory.
pub const SZ_PARENT_DIR_NAME: &str = "..";

/// DirectoryEntry type: file.
pub const ENTRY_FILE: u32 = 8;
/// DirectoryEntry type: directory.
pub const ENTRY_DIRECTORY: u32 = 4;

// ---------------------------------------------------------------------------
// fnmatch(pattern, name, FNM_CASEFOLD)
// ---------------------------------------------------------------------------

fn fold(c: u8) -> u8 {
    c.to_ascii_lowercase()
}

/// Matches a bracket expression starting after '['; returns (matched,
/// index after ']') or None when the bracket is not terminated (then '['
/// is an ordinary character, as in BSD fnmatch).
fn match_bracket(p: &[u8], mut i: usize, c: u8) -> Option<(bool, usize)> {
    let negate = i < p.len() && (p[i] == b'!' || p[i] == b'^');
    if negate {
        i += 1;
    }
    let mut ok = false;
    let mut first = true;
    loop {
        if i >= p.len() {
            return None;
        }
        if p[i] == b']' && !first {
            i += 1;
            break;
        }
        first = false;
        let mut lo = p[i];
        if lo == b'\\' && i + 1 < p.len() {
            i += 1;
            lo = p[i];
        }
        i += 1;
        if i + 1 < p.len() && p[i] == b'-' && p[i + 1] != b']' {
            let mut hi = p[i + 1];
            i += 2;
            if hi == b'\\' && i < p.len() {
                hi = p[i];
                i += 1;
            }
            if fold(lo) <= fold(c) && fold(c) <= fold(hi) {
                ok = true;
            }
        } else if fold(lo) == fold(c) {
            ok = true;
        }
    }
    Some((ok != negate, i))
}

/// `fnmatch(pattern, name, FNM_CASEFOLD)` == 0 (BSD semantics, bytes).
pub fn fnmatch_casefold(pattern: &str, name: &str) -> bool {
    fn rec(p: &[u8], mut pi: usize, s: &[u8], mut si: usize) -> bool {
        loop {
            if pi == p.len() {
                return si == s.len();
            }
            match p[pi] {
                b'*' => {
                    while pi < p.len() && p[pi] == b'*' {
                        pi += 1;
                    }
                    if pi == p.len() {
                        return true;
                    }
                    for k in si..=s.len() {
                        if rec(p, pi, s, k) {
                            return true;
                        }
                    }
                    return false;
                }
                b'?' => {
                    if si == s.len() {
                        return false;
                    }
                    pi += 1;
                    si += 1;
                }
                b'[' => {
                    if si == s.len() {
                        return false;
                    }
                    match match_bracket(p, pi + 1, s[si]) {
                        Some((true, next)) => {
                            pi = next;
                            si += 1;
                        }
                        Some((false, _)) => return false,
                        None => {
                            if fold(s[si]) != b'[' {
                                return false;
                            }
                            pi += 1;
                            si += 1;
                        }
                    }
                }
                c => {
                    let c = if c == b'\\' && pi + 1 < p.len() {
                        pi += 1;
                        p[pi]
                    } else {
                        c
                    };
                    if si == s.len() || fold(c) != fold(s[si]) {
                        return false;
                    }
                    pi += 1;
                    si += 1;
                }
            }
        }
    }
    rec(pattern.as_bytes(), 0, name.as_bytes(), 0)
}

// ---------------------------------------------------------------------------
// FileFindFirst / FileFindNext
// ---------------------------------------------------------------------------

/// One `FileFindData` result: the entry name and the stat'ed directory flag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindEntry {
    pub name: String,
    pub is_dir: bool,
}

/// Rewrites a path to use only `/` separators. When `backslash_is_separator` is set (Windows), `\` is
/// converted to `/` and a verbatim prefix (`\\?\`, `\\?\UNC\`) is dropped, because verbatim paths
/// do not accept `/` and the plain form is equivalent for the directories the radio scans.
fn normalize_separators(path: &str, backslash_is_separator: bool) -> String {
    if !backslash_is_separator {
        return path.to_string();
    }
    let rest = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return format!("//{}", unc.replace('\\', "/"));
    } else if let Some(r) = path.strip_prefix(r"\\?\") {
        r
    } else {
        path
    };
    rest.replace('\\', "/")
}

/// Splits a find pattern at its last separator into a directory (normalized, ending in `/`) and the
/// wildcard part. Without a separator the directory is `./`.
fn split_find_pattern(pattern: &str, backslash_is_separator: bool) -> (String, String) {
    let norm = normalize_separators(pattern, backslash_is_separator);
    match norm.rfind('/') {
        Some(p) => (norm[..=p].to_string(), norm[p + 1..].to_string()),
        None => ("./".to_string(), norm),
    }
}

/// Normalizes a directory path and makes sure it ends with a single trailing `/`.
fn with_trailing_separator(path: &str, backslash_is_separator: bool) -> String {
    let mut p = normalize_separators(path, backslash_is_separator);
    if !p.ends_with('/') {
        p.push('/');
    }
    p
}

/// Runs FileFindFirst(pattern) + `FileFindNext` until it returns false
/// (at most `limit` results), in readdir order.
pub fn file_find(pattern: &str, limit: usize) -> Vec<FindEntry> {
    let (dir, pat) = split_find_pattern(pattern, cfg!(windows));
    let dir = dir.as_str();
    let mut out = Vec::new();
    if limit == 0 {
        return out;
    }
    let Ok(rd) = fs::read_dir(dir) else { return out };
    // readdir also returns "." and ".."; std hides them. They are
    // directories that the radio never lists (no include flags), and they
    // stat fine, so leaving them out changes nothing.
    for e in rd {
        let Ok(e) = e else { break };
        let name = e.file_name().to_string_lossy().into_owned();
        if !fnmatch_casefold(&pat, &name) {
            continue;
        }
        // stat(dir + name); a failure ends the enumeration.
        let Ok(md) = fs::metadata(format!("{dir}{name}")) else { break };
        out.push(FindEntry { name, is_dir: md.is_dir() });
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// True when at least one entry matches the pattern.
pub fn does_any_entry_exist_that_matches_pattern(pattern: &str) -> bool {
    !file_find(pattern, 1).is_empty()
}

// ---------------------------------------------------------------------------
// DirectoryListing
// ---------------------------------------------------------------------------

/// The subset of DirectoryListing the radio uses (constructed as
/// `DirectoryListing(EngineString(), false, false, false)`).
#[derive(Clone, Debug)]
pub struct DirectoryListing {
    /// f28
    path: String,
    /// f50
    filter: String,
    /// f70 include ".."
    include_parent: bool,
    /// f71 include "."
    include_current: bool,
    /// f0 list of (name, type), directoryEntryCount = len
    entries: Vec<(String, u32)>,
}

impl DirectoryListing {
    /// DirectoryListing(path, readNow, includeParent, includeCurrent).
    pub fn new(path: &str, read_now: bool, include_parent: bool, include_current: bool) -> Self {
        let mut d = DirectoryListing {
            path: path.to_string(),
            filter: SZ_DEFAULT_FILTER.to_string(),
            include_parent,
            include_current,
            entries: Vec::new(),
        };
        d.make_sure_path_ends_with_separator();
        if read_now {
            d.read_directory_entries();
        }
        d
    }

    fn make_sure_path_ends_with_separator(&mut self) {
        self.path = with_trailing_separator(&self.path, cfg!(windows));
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// ChangeDirectory(path, readNow).
    pub fn change_directory(&mut self, path: &str, read_now: bool) -> bool {
        self.path = path.to_string();
        self.make_sure_path_ends_with_separator();
        if read_now {
            self.read_directory_entries();
        }
        true
    }

    /// SetNewDirectoryEntryFilter(filter, readNow): an empty filter becomes "*".
    pub fn set_new_directory_entry_filter(&mut self, filter: &str, read_now: bool) {
        self.filter = if filter.is_empty() { SZ_DEFAULT_FILTER.to_string() } else { filter.to_string() };
        if read_now {
            self.read_directory_entries();
        }
    }

    /// `ReadDirectoryEntries`: files (8) and directories (4); "." / ".." only
    /// with the include flags (then also `push_front`'ed when the scan did not
    /// return them and the filter is "*").
    pub fn read_directory_entries(&mut self) -> bool {
        self.entries.clear();
        let found = file_find(&format!("{}{}", self.path, self.filter), usize::MAX);
        if found.is_empty() {
            // FileFindFirst returned 0: nothing listed, returns false.
            return false;
        }
        let mut seen_current = false;
        let mut seen_parent = false;
        for e in found {
            if !e.is_dir {
                self.entries.push((e.name, ENTRY_FILE));
            } else if e.name == SZ_CURRENT_DIR_NAME {
                seen_current = true;
                if self.include_current {
                    self.entries.push((e.name, ENTRY_DIRECTORY));
                }
            } else if e.name == SZ_PARENT_DIR_NAME {
                seen_parent = true;
                if self.include_parent {
                    self.entries.push((e.name, ENTRY_DIRECTORY));
                }
            } else {
                self.entries.push((e.name, ENTRY_DIRECTORY));
            }
        }
        // readdir always returns "." and ".." (hidden by std): treat them as
        // seen when the filter matches them, so the push_front fallback only
        // runs where the original's would.
        if fnmatch_casefold(&self.filter, SZ_CURRENT_DIR_NAME) {
            seen_current = true;
        }
        if fnmatch_casefold(&self.filter, SZ_PARENT_DIR_NAME) {
            seen_parent = true;
        }
        if !seen_parent && self.include_parent && self.filter == SZ_DEFAULT_FILTER {
            self.entries.insert(0, (SZ_PARENT_DIR_NAME.to_string(), ENTRY_DIRECTORY));
        }
        if !seen_current && self.include_current && self.filter == SZ_DEFAULT_FILTER {
            self.entries.insert(0, (SZ_CURRENT_DIR_NAME.to_string(), ENTRY_DIRECTORY));
        }
        true
    }

    /// `GetDirectoryEntryCount`.
    pub fn get_directory_entry_count(&self) -> u32 {
        self.entries.len().trunc::<u32>()
    }

    /// Returns the name of the entry at index `n`, if there is one.
    pub fn get_nth_entry(&self, n: u32) -> Option<&str> {
        self.entries.get(n as usize).map(|e| e.0.as_str())
    }

    /// ReadDirectorySpecificEntriesIntoStringList(list, flags): appends (the
    /// list is not cleared) the names of the entries matching path + filter:
    /// files with flag 8, directories with flag 4 ("." with 1, ".." with 2).
    pub fn read_directory_specific_entries_into_string_list(&self, list: &mut Vec<String>, flags: u32) -> bool {
        let found = file_find(&format!("{}{}", self.path, self.filter), usize::MAX);
        if found.is_empty() {
            return false;
        }
        for e in found {
            if !e.is_dir {
                if flags & 8 != 0 {
                    list.push(e.name);
                }
                continue;
            }
            if flags & 4 == 0 {
                continue;
            }
            if e.name == SZ_CURRENT_DIR_NAME {
                if flags & 1 != 0 {
                    list.push(e.name);
                }
            } else if e.name == SZ_PARENT_DIR_NAME {
                if flags & 2 != 0 {
                    list.push(e.name);
                }
            } else {
                list.push(e.name);
            }
        }
        true
    }

    /// ReadDirectoryFileEntriesIntoStringList(list): flags 8.
    pub fn read_directory_file_entries_into_string_list(&self, list: &mut Vec<String>) -> bool {
        self.read_directory_specific_entries_into_string_list(list, 8)
    }

    /// ReadDirectoryDirectoryEntriesIntoStringList(list, flags): (flags & 3) | 4.
    pub fn read_directory_directory_entries_into_string_list(&self, list: &mut Vec<String>, flags: u32) -> bool {
        self.read_directory_specific_entries_into_string_list(list, (flags & 3) | 4)
    }
}

// ---------------------------------------------------------------------------
// DiskFile
// ---------------------------------------------------------------------------

/// True when `stat` succeeds on the path.
pub fn file_exists(path: &str) -> bool {
    !path.is_empty() && fs::metadata(Path::new(path)).is_ok()
}

/// Returns the file's modification time in seconds, truncated to `i32`, or 0 if stat fails.
pub fn get_mtime(path: &str) -> i32 {
    if path.is_empty() {
        return 0;
    }
    framework::os::stat_mtime(Path::new(path)).map_or(0, framework::cast::IntCast::trunc::<i32>)
}

fn cap255(b: &[u8]) -> String {
    let n = b.len().min(255);
    String::from_utf8_lossy(&b[..n]).into_owned()
}

/// Splitpath(path) → (directory, name, extension) (drive is always empty).
pub fn splitpath(path: &str) -> (String, String, String) {
    let b = path.as_bytes();
    let mut after_slash: Option<usize> = None;
    let mut last_dot: Option<usize> = None;
    for (i, &c) in b.iter().enumerate() {
        if c == b'/' {
            after_slash = Some(i + 1);
        } else if c == b'.' {
            last_dot = Some(i);
        }
    }
    let start = after_slash.unwrap_or(0);
    let dir = match after_slash {
        Some(p) => cap255(&b[..p]),
        None => String::new(),
    };
    match last_dot {
        Some(d) if d >= start => (dir, cap255(&b[start..d]), cap255(&b[d..])),
        _ => (dir, cap255(&b[start..]), String::new()),
    }
}

/// Returns the file name of the path, with or without its extension.
pub fn get_path_name(path: &str, include_extension: bool) -> String {
    let (_, mut name, ext) = splitpath(path);
    if include_extension {
        name.push_str(&ext);
    }
    name
}

/// Returns the drive and directory part of the path.
pub fn get_path_directory(path: &str) -> String {
    splitpath(path).0
}

// ---------------------------------------------------------------------------
// EngineString helpers
// ---------------------------------------------------------------------------

/// `std::string::npos` as the radio code sees it.
pub const NPOS: u64 = u64::MAX;

/// Splits off the text before the first `delim` and removes it along with the delimiter, returning true. Without a delimiter, `out` takes the whole string, `s` becomes empty, and it returns false.
pub fn split_token_delimited(s: &mut String, delim: char, out: &mut String) -> bool {
    if let Some(p) = s.find(delim) {
        *out = s[..p].to_string();
        s.replace_range(..p + delim.len_utf8(), "");
        true
    } else {
        *out = std::mem::take(s);
        false
    }
}

/// Splits at the first occurrence of `delims`, matched as a whole substring. If found, returns the text before it and removes everything up to and including it. If not found, returns an empty string and leaves `s` unchanged. Empty `delims` returns a copy.
pub fn split_token(s: &mut String, delims: &str) -> String {
    if delims.is_empty() {
        return s.clone();
    }
    match s.find(delims) {
        Some(p) => {
            let r = s[..p].to_string();
            s.replace_range(..p + delims.len(), "");
            r
        }
        None => String::new(),
    }
}

fn is_rz_space(c: u8) -> bool {
    // Matches space or tab only.
    c == b' ' || c == b'\t'
}

/// Trims spaces and tabs from both ends.
pub fn trim(s: &mut String) {
    let b = s.as_bytes();
    let start = b.iter().position(|&c| !is_rz_space(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|&c| !is_rz_space(c)).map_or(0, |p| p + 1);
    *s = if start >= end { String::new() } else { s[start..end].to_string() };
}

/// Returns the last `n` bytes, or the whole string if it is shorter than `n`.
pub fn right(s: &str, n: usize) -> &str {
    if s.len() < n {
        s
    } else {
        // Byte-based like the original; fall back to the whole tail when n
        // would split a UTF-8 sequence.
        let start = s.len() - n;
        if s.is_char_boundary(start) { &s[start..] } else { s }
    }
}

/// Compares for equality ignoring ASCII case. Lengths must match.
pub fn is_equal_nocase(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| x.eq_ignore_ascii_case(&y))
}

/// Returns the position of the first match as an unsigned value.
pub fn find(s: &str, pat: &str) -> u64 {
    s.find(pat).map_or(NPOS, |p| p as u64)
}

/// Returns the position of the last match, searching from the end.
pub fn rfind(s: &str, pat: &str) -> u64 {
    s.rfind(pat).map_or(NPOS, |p| p as u64)
}

/// Removes `count` bytes starting at `start`, with `count` clamped to the string length.
pub fn erase(s: &mut String, start: u32, count: u32) {
    let start = start as usize;
    if start > s.len() {
        // std::out_of_range in the original; never reached by the radio.
        return;
    }
    let end = start.saturating_add(count as usize).min(s.len());
    let mut e = end;
    while !s.is_char_boundary(e) {
        e += 1;
    }
    s.replace_range(start..e, "");
}

/// Resizes to `n` bytes, padding with NUL bytes.
pub fn resize(s: &mut String, n: usize) {
    if n <= s.len() {
        let mut k = n;
        while !s.is_char_boundary(k) {
            k -= 1;
        }
        s.truncate(k);
    } else {
        s.extend(std::iter::repeat_n('\0', n - s.len()));
    }
}

/// Returns at most the first `n` bytes of `src`.
pub fn strncpy(src: &str, n: usize) -> String {
    let sl = src.find('\0').unwrap_or(src.len());
    let k = sl.min(n);
    let mut k2 = k;
    while !src.is_char_boundary(k2) {
        k2 -= 1;
    }
    src[..k2].to_string()
}

/// Mirrors a `std::string` as the bytes visible through `data()`, so bytes read past a short string's terminator are preserved.
#[derive(Clone, Debug)]
pub struct LibcxxStringBytes {
    long: bool,
    buf: Vec<u8>,
    len: usize,
}

impl LibcxxStringBytes {
    /// Short-string capacity of libc++ on `x86_64`.
    const SSO_CAP: usize = 22;

    /// A string built like the station constructor's call sign: short,
    /// inline buffer zeroed then filled.
    pub fn new_short(s: &[u8]) -> Self {
        let mut buf = vec![0u8; Self::SSO_CAP + 1];
        let n = s.len().min(Self::SSO_CAP);
        buf[..n].copy_from_slice(&s[..n]);
        LibcxxStringBytes { long: false, buf, len: n }
    }

    /// `basic_string::assign(p`, n).
    pub fn assign(&mut self, s: &[u8]) {
        let cap = self.buf.len() - 1;
        if s.len() <= cap {
            self.buf[..s.len()].copy_from_slice(s);
            self.buf[s.len()] = 0;
        } else {
            // __grow_by_and_replace: new heap block, capacity rounded to 16.
            let want = s.len().max(2 * cap);
            let new_cap = ((want + 16) & !15) - 1;
            let mut nb = vec![0u8; new_cap + 1];
            nb[..s.len()].copy_from_slice(s);
            self.buf = nb;
            self.long = true;
        }
        self.len = s.len();
    }

    pub fn as_str_lossy(&self) -> String {
        String::from_utf8_lossy(&self.buf[..self.len]).into_owned()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The first four bytes of `data()`.
    pub fn first4(&self) -> [u8; 4] {
        [self.buf[0], self.buf[1], self.buf[2], self.buf[3]]
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod windows_path_tests {
    use super::*;

    #[test]
    fn plain_windows_pattern_splits_at_last_backslash() {
        let (dir, pat) = split_find_pattern(r"C:\foo\bar\*.mp3", true);
        assert_eq!((dir.as_str(), pat.as_str()), ("C:/foo/bar/", "*.mp3"));
    }

    #[test]
    fn mixed_separators_split_cleanly() {
        let (dir, pat) = split_find_pattern(r"C:\foo/Radio/Stations\*.mp3", true);
        assert_eq!((dir.as_str(), pat.as_str()), ("C:/foo/Radio/Stations/", "*.mp3"));
    }

    #[test]
    fn verbatim_prefix_is_dropped() {
        let (dir, pat) = split_find_pattern(r"\\?\C:\foo\Radio/*.mp3", true);
        assert_eq!((dir.as_str(), pat.as_str()), ("C:/foo/Radio/", "*.mp3"));
        let (dir, _) = split_find_pattern(r"\\?\UNC\srv\share\Radio/*", true);
        assert_eq!(dir, "//srv/share/Radio/");
    }

    #[test]
    fn trailing_separator_is_normalized() {
        assert_eq!(with_trailing_separator(r"C:\foo\Radio", true), "C:/foo/Radio/");
        assert_eq!(with_trailing_separator(r"C:\foo\Radio\", true), "C:/foo/Radio/");
        assert_eq!(with_trailing_separator(r"\\?\C:\foo\Radio/", true), "C:/foo/Radio/");
        assert_eq!(with_trailing_separator("/foo/Radio", false), "/foo/Radio/");
    }

    #[test]
    fn backslash_is_kept_when_not_a_separator() {
        let (dir, pat) = split_find_pattern(r"/foo/a\*.mp3", false);
        assert_eq!((dir.as_str(), pat.as_str()), ("/foo/", r"a\*.mp3"));
        let (dir, pat) = split_find_pattern("*.mp3", true);
        assert_eq!((dir.as_str(), pat.as_str()), ("./", "*.mp3"));
    }
}
