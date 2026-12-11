//! The file system the file browser uses, and the path helpers it calls.
//! Platform calls (behind [`FileSystem`], [`StdFileSystem`] by default, [`set_file_system`] for tests):
//! - checking whether a directory exists
//! - creating a directory
//! - removing a directory, optionally recursively
//! - opening a directory with a `*` filter and reading its subdirectory or file entry names

use framework::cast::*;
use std::cell::RefCell;
use std::rc::Rc;

/// The directory calls of DirectoryListing the browser makes.
pub trait FileSystem {
    fn does_directory_exist(&self, path: &str) -> bool;
    fn create_directory(&self, path: &str) -> bool;
    fn remove_directory(&self, path: &str, recursive: bool) -> bool;
    /// The names DirectoryListing lists for `path` with the entry filter "*":
    /// the subdirectories (`directories`) or the files, in directory order
    /// ("." and ".." are not entries).
    fn read_entries(&self, path: &str, directories: bool) -> Vec<String>;
}

/// [`FileSystem`] on `std::fs`.
pub struct StdFileSystem;

impl FileSystem for StdFileSystem {
    fn does_directory_exist(&self, path: &str) -> bool {
        std::path::Path::new(path).is_dir()
    }
    fn create_directory(&self, path: &str) -> bool {
        std::fs::create_dir(path).is_ok()
    }
    fn remove_directory(&self, path: &str, recursive: bool) -> bool {
        if recursive { std::fs::remove_dir_all(path).is_ok() } else { std::fs::remove_dir(path).is_ok() }
    }
    /// Entries are read in directory order. Names matching `*` case-insensitively are kept, dot files included. Each name is stat'ed, and its kind comes from what it points to, so a symlink counts as its target. If a stat fails (for example on a dangling symlink), listing stops there. "." and ".." are never returned.
    fn read_entries(&self, path: &str, directories: bool) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(path) else { return Vec::new() };
        let mut out = Vec::new();
        for e in rd {
            let Ok(e) = e else { break };
            let Ok(md) = std::fs::metadata(e.path()) else { break };
            if md.is_dir() == directories
                && let Ok(n) = e.file_name().into_string()
            {
                out.push(n);
            }
        }
        out
    }
}

thread_local! {
    static FS: RefCell<Option<Rc<dyn FileSystem>>> = const { RefCell::new(None) };
}

/// Replaces the file system (None restores [`StdFileSystem`]). Production never calls it: the
/// port's DirectoryListing is `std::fs` ([`StdFileSystem`], the default); only tests install a fake tree.
pub fn set_file_system(fs: Option<Rc<dyn FileSystem>>) {
    let old = FS.try_with(|f| std::mem::replace(&mut *f.borrow_mut(), fs)).ok();
    drop(old);
}

/// The installed file system.
pub fn file_system() -> Rc<dyn FileSystem> {
    FS.try_with(|f| f.borrow().clone()).ok().flatten().unwrap_or_else(|| Rc::new(StdFileSystem))
}

/// `strncpy(dst, src, min(n, 255))` + NUL, as Splitpath copies a part.
fn part(s: &[u8], from: usize, to: usize) -> Vec<u8> {
    let n = (to - from).min(255);
    s[from..from + n].to_vec()
}

/// The text up to the first NUL.
fn c_str(s: &[u8]) -> &[u8] {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    &s[..end]
}

/// Splits a path into drive, directory, file name and extension parts.
/// The drive is always empty. The directory is everything up to and including the last '/'. The extension starts at the last '.' when that dot comes after the directory part. A dot anywhere in the path counts, since the scan does not reset at '/'. Each part is cut to 255 bytes.
pub fn splitpath(path: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let s = c_str(path);
    let mut slash = None;
    let mut dot = None;
    for (i, &c) in s.iter().enumerate() {
        if c == b'/' {
            slash = Some(i + 1);
        } else if c == b'.' {
            dot = Some(i);
        }
    }
    let (dir, start) = match slash {
        Some(p) => (part(s, 0, p), p),
        None => (Vec::new(), 0),
    };
    let (fname, ext) = match dot {
        Some(d) if d >= start => (part(s, start, d), part(s, d, s.len())),
        _ => (part(s, start, s.len()), Vec::new()),
    };
    (Vec::new(), dir, fname, ext)
}

/// Splits `path` from its end into at most `count` segments, each ending in '/': the last component first, and in the final slot whatever is left of the front (so with a capacity of 2 the second part is the parent directory).
/// Returns false (with count 0) for an empty path, or for a segment that is empty or longer than 254 bytes.
pub fn split_directory(path: &[u8], parts: &mut Vec<Vec<u8>>, count: &mut i32) -> bool {
    parts.clear();
    let s = c_str(path);
    let len = s.len().trunc::<i32>();
    if len <= 0 {
        *count = 0;
        return false;
    }
    let cap = *count;
    let set = |parts: &mut Vec<Vec<u8>>, idx: i32, mut v: Vec<u8>| {
        if v.last() != Some(&b'/') {
            v.push(b'/');
        }
        let idx = idx.wrap::<usize>();
        if parts.len() <= idx {
            parts.resize(idx + 1, Vec::new());
        }
        parts[idx] = v;
    };
    let mut ebx: i32 = if s[(len - 1).wrap::<usize>()] == b'/' { len - 2 } else { len - 1 };
    let mut ecx_t: i32 = len - 1;
    let mut edi_t: i32 = 0;
    if ebx >= 0 {
        let mut r14: i64 = i64::from(ebx) + 1;
        let mut r15: i32 = ebx.wrapping_neg();
        let mut r12: i32 = 0;
        let mut r13: i32 = len - 1;
        loop {
            if cap <= r12 + 1 {
                ecx_t = r13;
                edi_t = r12;
                break;
            }
            let al = s[(r14 - 1).wrap::<usize>()];
            let (ecx, edi);
            if r14 == 1 || al == b'/' {
                let seg;
                if al == b'/' {
                    r13 = r13.wrapping_add(r15);
                    let from = r14.wrap::<usize>();
                    let n = r13.max(0).wrap::<usize>();
                    seg = s[from..(from + n).min(s.len())].to_vec();
                    ecx = ebx;
                } else {
                    let n = r13.max(0).wrap::<usize>();
                    seg = s[..n.min(s.len())].to_vec();
                    ecx = 0;
                }
                if (r13.wrapping_sub(1).cast_unsigned()) > 0xFD {
                    *count = 0;
                    return false;
                }
                set(parts, r12, seg);
                edi = r12 + 1;
            } else {
                ecx = r13;
                edi = r12;
            }
            ebx -= 1;
            r15 += 1;
            r14 -= 1;
            r12 = edi;
            r13 = ecx;
            if r14 <= 0 {
                ecx_t = ecx;
                edi_t = edi;
                break;
            }
        }
    }
    if ecx_t <= 0 || cap <= edi_t {
        *count = edi_t;
        return true;
    }
    if ecx_t > 0xFE {
        *count = 0;
        return false;
    }
    set(parts, edi_t, s[..ecx_t.wrap::<usize>()].to_vec());
    *count = edi_t + 1;
    true
}

/// '*' matches any run of bytes (a trailing '*' matches the rest at once), '?' matches one byte.
fn match_pattern(s: &[u8], p: &[u8]) -> bool {
    let at = |v: &[u8], i: usize| v.get(i).copied().unwrap_or(0);
    let mut si = 0usize;
    let mut pi = 0usize;
    let mut c = at(p, pi);
    pi += 1;
    loop {
        if c == b'*' && at(p, pi) == 0 {
            return true;
        }
        let sc = at(s, si);
        if sc == 0 {
            return c == 0;
        }
        if c == b'*' {
            if match_pattern(&s[si..], &p[pi..]) {
                return true;
            }
            si += 1;
            continue;
        }
        if c == b'?' || c == sc {
            si += 1;
            c = at(p, pi);
            pi += 1;
            continue;
        }
        return false;
    }
}

/// Both text and pattern are lowercased unless matching is case-sensitive.
pub fn wildcard_match(text: &str, pattern: &str, case_sensitive: bool) -> bool {
    let (mut t, mut p) = (text.as_bytes().to_vec(), pattern.as_bytes().to_vec());
    if !case_sensitive {
        make_lower(&mut t);
        make_lower(&mut p);
    }
    match_pattern(c_str(&t), c_str(&p))
}

/// Lowercases ASCII text only; non-ASCII bytes are not converted (no wide-character handling).
pub fn make_lower(s: &mut [u8]) {
    s.make_ascii_lowercase();
}

/// `MakeLower` on a copy, as text.
pub fn lowered(s: &str) -> String {
    let mut b = s.as_bytes().to_vec();
    make_lower(&mut b);
    String::from_utf8_lossy(&b).into_owned()
}

/// The extension from splitting the path, including its leading dot.
pub fn get_path_extension(path: &str) -> String {
    let (_, _, _, ext) = splitpath(path.as_bytes());
    String::from_utf8_lossy(&ext).into_owned()
}

/// Returns the part after the last '/'.
pub fn file_name_and_extension(path: &str) -> String {
    let (_, _, f, e) = splitpath(path.as_bytes());
    let mut v = f;
    v.extend_from_slice(&e);
    String::from_utf8_lossy(&v).into_owned()
}

/// Sorts in place with a stable sort using plain byte order.
pub fn alphabetize(list: &mut [String]) {
    list.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
}

#[cfg(test)]
mod tests;
