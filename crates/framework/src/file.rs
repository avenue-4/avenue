use crate::cast::*;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// File access mode flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessMode {
    Read = 1,
    Write = 2,
    ReadWrite = 3,
}

/// File creation disposition matching original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateDisposition {
    OpenExisting = 2,
    CreateAlways = 3,
    OpenAlways = 4,
}

/// File I/O wrapper over POSIX `open`, `read`, `write` and `lseek`.
pub struct DiskFile {
    path: PathBuf,
    file: Option<File>,
    access: AccessMode,
    position: u64,
}

impl DiskFile {
    pub fn new() -> Self {
        Self { path: PathBuf::new(), file: None, access: AccessMode::Read, position: 0 }
    }

    pub fn with_path(path: &str) -> Self {
        Self { path: PathBuf::from(path), file: None, access: AccessMode::Read, position: 0 }
    }

    pub fn open(&mut self, access: AccessMode, create: CreateDisposition, _share: u8) -> io::Result<()> {
        self.access = access;
        let mut opts = OpenOptions::new();

        match access {
            AccessMode::Read => {
                opts.read(true);
            }
            AccessMode::Write => {
                opts.write(true);
            }
            AccessMode::ReadWrite => {
                opts.read(true).write(true);
            }
        }

        match create {
            CreateDisposition::OpenExisting => {}
            CreateDisposition::CreateAlways => {
                opts.create(true).truncate(true);
            }
            CreateDisposition::OpenAlways => {
                opts.create(true);
            }
        }

        self.file = Some(opts.open(&self.path)?);
        self.position = 0;
        Ok(())
    }

    pub fn close(&mut self) {
        self.file = None;
        self.position = 0;
    }

    pub fn is_open(&self) -> bool {
        self.file.is_some()
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let file = self.file.as_mut().ok_or(io::Error::new(io::ErrorKind::NotConnected, "file not open"))?;
        let n = file.read(buf)?;
        self.position += n as u64;
        Ok(n)
    }

    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let file = self.file.as_mut().ok_or(io::Error::new(io::ErrorKind::NotConnected, "file not open"))?;
        let n = file.write(buf)?;
        self.position += n as u64;
        Ok(n)
    }

    pub fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let file = self.file.as_mut().ok_or(io::Error::new(io::ErrorKind::NotConnected, "file not open"))?;
        self.position = file.seek(pos)?;
        Ok(self.position)
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    pub fn length(&mut self) -> io::Result<u64> {
        let file = self.file.as_ref().ok_or(io::Error::new(io::ErrorKind::NotConnected, "file not open"))?;
        Ok(file.metadata()?.len())
    }

    pub fn set_length(&mut self, len: u64) -> io::Result<()> {
        let file = self.file.as_ref().ok_or(io::Error::new(io::ErrorKind::NotConnected, "file not open"))?;
        file.set_len(len)
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if let Some(ref mut file) = self.file { file.flush() } else { Ok(()) }
    }

    pub fn get_path(&self) -> &Path {
        &self.path
    }

    pub fn set_path(&mut self, path: &str) {
        self.path = PathBuf::from(path);
    }

    pub fn exists(path: &str) -> bool {
        Path::new(path).exists()
    }

    pub fn delete(path: &str) -> io::Result<()> {
        fs::remove_file(path)
    }
}

impl Default for DiskFile {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DiskFile {
    fn drop(&mut self) {
        self.close();
    }
}

// Path helpers.

/// Whether `c` separates folders in a path. '/' does everywhere; on Windows '\' does too, since
/// the Windows game's file calls (Win32 and its C runtime) take both, while on the Mac and Linux
/// '\' is an ordinary file name byte.
pub const fn is_path_separator(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}

/// Whether the path ends in a separator ([`is_path_separator`]).
pub fn ends_with_path_separator(path: &str) -> bool {
    path.as_bytes().last().is_some_and(|&c| is_path_separator(c))
}

/// The byte index just past the last separator ([`is_path_separator`]) in `path`; 0 without one.
pub fn file_name_start(path: &[u8]) -> usize {
    path.iter().rposition(|&c| is_path_separator(c)).map_or(0, |p| p + 1)
}

/// The path with its separators made the platform's. The Mac game turns every '\' into '/'
/// (Linux does the same); on Windows the path is kept as given, since both separate folders there.
pub fn adjust_path_separators_for_platform(path: &str) -> String {
    if cfg!(windows) { path.to_owned() } else { path.replace('\\', "/") }
}

/// The bytes a `c_str()` sees: up to the first NUL.
fn c_str_bytes(s: &str) -> &[u8] {
    let b = s.as_bytes();
    b.iter().position(|&c| c == 0).map_or(b, |n| &b[..n])
}

/// On macOS this always returns `None`. It calls `getcwd` into a local buffer and appends '/', but never reads the path or writes the destination.
/// Apart from `getcwd`'s side effects, the result is `None`.
pub fn fullpath_cwd(_path: &[u8], _dest_size: usize) -> Option<Vec<u8>> {
    None
}

/// Joins `base` and `path`, then normalises the result in place. `base` gets a '/' appended unless it already ends in one, and a `base` longer than 512 bytes fails. The joined input may be at most 512 bytes in total, or the call fails.
/// "/." segments are dropped, and "/.." removes the segment before it. A ".." that would climb to or above the first byte fails. Repeated '/' are kept.
/// A trailing '/' is dropped, and restored if the joined string ended in one. An empty result is "/".
/// `dest_size` is the room in the destination: with `Some`, the result must be shorter than it, otherwise the call returns `None`. `None` means there is no destination buffer, so the result is an unlimited copy.
/// The returned bytes are the normalised result.
pub fn fullpath_in(path: &[u8], dest_size: Option<usize>, base: &[u8]) -> Option<Vec<u8>> {
    // buf[0] is the byte before the original's 528-byte buffer (always 0, see above).
    let mut buf = [0u8; 1 + 0x210];
    const O: usize = 1;
    // Base copy: the byte is stored before the index check (rax > 0x1ff fails).
    let mut w = 0usize; // r12 - buf
    if !base.is_empty() {
        let mut i = 0usize;
        loop {
            buf[O + i] = base[i];
            if i > 0x1ff {
                return None;
            }
            i += 1;
            if i == base.len() {
                break;
            }
        }
        w = i;
        if buf[O + i - 1] != b'/' {
            buf[O + i] = b'/';
            w = i + 1;
        }
    }
    let total = (path.len().trunc::<u32>()).wrapping_add(w.trunc::<u32>()).cast_signed();
    if total > 0x200 {
        return None;
    }
    buf[O + w..O + w + path.len()].copy_from_slice(path);
    buf[O + w + path.len()] = 0;
    let trailing = total > 0 && buf[O + total.wrap::<usize>() - 1] == b'/';
    // In-place compaction: `r` reads, `rsi` writes (signed like the original's indices).
    let at = |buf: &[u8], i: i64| buf[(O.wrap::<i64>() + i).wrap::<usize>()];
    let mut r = 0usize;
    let mut rsi: i64 = 0;
    let rdx: i64 = loop {
        let cl = buf[O + r];
        let mut rdx = rsi;
        if cl == b'/' || cl == 0 {
            if rsi >= 2 {
                let al = at(&buf, rsi - 1);
                if al == b'.' && at(&buf, rsi - 2) == b'/' {
                    rdx = rsi - 2;
                } else if rsi >= 3 && al == b'.' && at(&buf, rsi - 2) == b'.' && at(&buf, rsi - 3) == b'/' {
                    if at(&buf, rsi - 4) == 0 {
                        return None;
                    }
                    // rsi >= 4 here: the byte at rsi - 4 of rsi == 3 is the 0 before the buffer.
                    let mut j = rsi;
                    let d = loop {
                        let d = j - 1;
                        if at(&buf, j - 4) == b'/' || j - 3 <= 1 {
                            break d;
                        }
                        j = d;
                    };
                    rdx = d - 3;
                    if rdx == 0 {
                        rdx = -1;
                        if at(&buf, -1) != b'/' {
                            return None;
                        }
                    }
                }
            }
            if cl == 0 {
                break rdx;
            }
        }
        buf[(O.wrap::<i64>() + rdx).wrap::<usize>()] = cl;
        r += 1;
        rsi = rdx + 1;
    };
    let mut rdx = rdx - i64::from(at(&buf, rdx - 1) == b'/');
    if at(&buf, rdx - 1) == 0 {
        buf[(O.wrap::<i64>() + rdx).wrap::<usize>()] = b'/';
        rdx += 1;
    }
    buf[(O.wrap::<i64>() + rdx).wrap::<usize>()] = 0;
    let mut len = buf[O..].iter().position(|&c| c == 0).unwrap().trunc::<i32>();
    if trailing {
        buf[O + len.wrap::<usize>()] = b'/';
        buf[O + len.wrap::<usize>() + 1] = 0;
        len += 1;
    }
    if let Some(size) = dest_size
        && len >= size.trunc::<i32>()
    {
        return None;
    }
    Some(buf[O..O + len.wrap::<usize>()].to_vec())
}

/// Goes through [`fullpath_cwd`], which always fails on macOS: returns `None` there.
pub fn fullpath(path: &crate::string::EngineString) -> Option<crate::string::EngineString> {
    fullpath_cwd(c_str_bytes(path.as_str()), 0x200)
        .map(|b| crate::string::EngineString::from_str(&String::from_utf8_lossy(&b)))
}

/// Runs [`fullpath_in`] with a 512-byte destination and `base` (or an empty base). Returns the resolved path on success.
/// Cuts are made at '/' bytes, so UTF-8 input stays valid UTF-8.
pub fn fullpath_with_base(
    path: &crate::string::EngineString,
    base: Option<&crate::string::EngineString>,
) -> Option<crate::string::EngineString> {
    let base = base.map_or(&b""[..], |b| c_str_bytes(b.as_str()));
    fullpath_in(c_str_bytes(path.as_str()), Some(0x200), base)
        .map(|b| crate::string::EngineString::from_str(&String::from_utf8_lossy(&b)))
}

/// Returns true when the path starts with '/' and contains no "/." anywhere.
pub fn is_full_path(path: &crate::string::EngineString) -> bool {
    let b = c_str_bytes(path.as_str());
    b.first() == Some(&b'/') && !b.windows(2).any(|w| w == b"/.")
}

/// A full path is copied to `out` and returns true. Otherwise it resolves via [`fullpath_with_base`] when `base` is given, or [`fullpath`] when it is not.
pub fn resolve_path(
    out: &mut crate::string::EngineString,
    path: &crate::string::EngineString,
    base: Option<&crate::string::EngineString>,
) -> bool {
    if is_full_path(path) {
        *out = crate::string::EngineString::from_str(path.as_str());
        return true;
    }
    let resolved = match base {
        Some(b) => fullpath_with_base(path, Some(b)),
        None => fullpath(path),
    };
    match resolved {
        Some(r) => {
            *out = r;
            true
        }
        None => false,
    }
}

/// The code page file names are handed to the file system in. On the Mac and Linux it is the
/// system code page (-1): 0 for their UTF-8 locales ("en_US.UTF-8"), where every conversion is a
/// plain copy. On Windows it is UTF-8 (8): [`crate::os`] passes names to the wide-character
/// (UTF-16) file calls, which take every character, while the C runtime's locale names an ANSI
/// code page (1252) the converter has no table for, so a name with a byte >= 0x80 would come
/// back empty.
const FILE_NAME_CODE_PAGE: i32 = if cfg!(windows) { 8 } else { -1 };

/// Converts UTF-8 to the file name code page ([`FILE_NAME_CODE_PAGE`]), then back to UTF-8, as [`make_file_name_valid`] calls them in a row. Each conversion goes into a fresh empty string, and the return values are not used.
/// Both are a plain copy for a UTF-8 code page. Any other code page goes through UTF-16 ([`crate::xglobal::convert_string_encoding_buf`]).
fn convert_to_system_and_back(src: &[u8]) -> Vec<u8> {
    let mut sys = Vec::new();
    crate::xglobal::convert_string_encoding_from_utf8(src, &mut sys, FILE_NAME_CODE_PAGE);
    let mut back = Vec::new();
    crate::xglobal::convert_string_encoding_to_utf8(&sys, FILE_NAME_CODE_PAGE, &mut back);
    back
}

/// The name goes to the system code page and back ([`convert_to_system_and_back`]). Each byte that is '"', '*', '/', '?' or '|' is dropped.
/// A result longer than 256 bytes is cut to 256, then loses its last byte while it is non-empty and not valid UTF-8.
/// The bytes are stored in `dst`. The third argument is unused. Always returns true.
pub fn make_file_name_valid(
    src: &crate::string::EngineString,
    dst: &mut crate::string::EngineString,
    _unused: Option<&crate::string::EngineString>,
) -> bool {
    const BAD: u64 = 0x8000_8404_0000_0000;
    let name = convert_to_system_and_back(src.as_str().as_bytes());
    let mut out: Vec<u8> = Vec::new();
    for &c in &name {
        if (c <= 0x3f && BAD >> c & 1 != 0) || c == b'|' {
            continue;
        }
        out.push(c);
    }
    if out.len() > 0x100 {
        out.truncate(0x100);
        while !out.is_empty() && !crate::xglobal::is_string_valid(&out, out.len().trunc::<u32>(), -2) {
            out.pop();
        }
    }
    // EngineString holds UTF-8 here; what passed IsStringValid(-2) is whole UTF-8 sequences.
    let text = String::from_utf8_lossy(&out).into_owned();
    #[cfg(windows)]
    let text = make_file_name_valid_for_windows(&text);
    dst.copy_from(&crate::string::EngineString::from_str(&text));
    true
}

/// Whether `stem` (the part of a file name before its first dot) is a Windows reserved device name.
fn is_windows_reserved_stem(stem: &str) -> bool {
    let stem = stem.trim_end_matches([' ', '.']);
    const FIXED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    if FIXED.iter().any(|r| stem.eq_ignore_ascii_case(r)) {
        return true;
    }
    let b = stem.as_bytes();
    b.len() == 4
        && (b[..3].eq_ignore_ascii_case(b"COM") || b[..3].eq_ignore_ascii_case(b"LPT"))
        && (b'1'..=b'9').contains(&b[3])
}

/// Makes a file name safe on NTFS: drops `: < > \ " * / ? |` and control characters, trims trailing dots and
/// spaces, and prefixes a reserved device name (`CON`, `NUL`, `COM1`, `LPT1`, ... with or without an extension)
/// with `_`. Pure, so it is testable on every OS; the Windows build applies it in [`make_file_name_valid`].
#[must_use]
pub fn make_file_name_valid_for_windows(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, ':' | '<' | '>' | '\\' | '"' | '*' | '/' | '?' | '|') && *c >= ' ')
        .collect();
    let trimmed = cleaned.trim_end_matches([' ', '.']);
    let stem = trimmed.split('.').next().unwrap_or("");
    if is_windows_reserved_stem(stem) { format!("_{trimmed}") } else { trimmed.to_string() }
}

#[cfg(test)]
mod tests;

/// Converts UTF-8 to the file name code page ([`FILE_NAME_CODE_PAGE`]), into a fresh empty string. The return value is not used.
fn convert_to_system(src: &[u8]) -> Vec<u8> {
    let mut sys = Vec::new();
    crate::xglobal::convert_string_encoding_from_utf8(src, &mut sys, FILE_NAME_CODE_PAGE);
    sys
}

/// The bytes up to the first NUL (`EngineString/std::string` stop there in `c_str()`).
fn c_path(bytes: &[u8]) -> &[u8] {
    let n = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..n]
}

/// Both names are converted to the system code page, then `rename(2)` ([`crate::os::rename`]) is called. Returns true when it returns 0.
pub fn rename(from: &crate::string::EngineString, to: &crate::string::EngineString) -> bool {
    let a = convert_to_system(from.as_str().as_bytes());
    let b = convert_to_system(to.as_str().as_bytes());
    crate::os::rename(c_path(&a), c_path(&b))
}

/// The name is converted to the system code page, then `stat(2)` is called. Returns true when it returns 0.
pub fn file_exists(path: &crate::string::EngineString) -> bool {
    let p = convert_to_system(path.as_str().as_bytes());
    std::fs::metadata(crate::os::path_from_bytes(c_path(&p))).is_ok()
}

/// The name is converted to the system code page, then `remove(3)` ([`crate::os::remove`]) is called. Returns true when it returns 0.
pub fn remove(path: &crate::string::EngineString) -> bool {
    let p = convert_to_system(path.as_str().as_bytes());
    crate::os::remove(c_path(&p))
}

/// The temp folder ([`crate::os::temp_folder`]) split into the folder without its trailing
/// separator and that separator: '/' on the Mac (`NSTemporaryDirectory()`), '\' for the system's
/// folder on Windows (`GetTempPath`), '/' for a folder the process set.
fn asl_find_temp_folder() -> (Vec<u8>, u8) {
    let mut dir = crate::os::temp_folder();
    let sep = dir.pop().unwrap_or(b'/');
    (dir, sep)
}

/// Erases the string. If the temp folder lookup ([`asl_find_temp_folder`]) succeeds, the path is
/// stored as its raw bytes and its separator is appended again: the Mac game appends '/', the
/// Windows game keeps the '\' its `GetTempPath` ends in. Always returns true.
pub fn get_temp_directory(out: &mut crate::string::EngineString) -> bool {
    let (dir, sep) = asl_find_temp_folder();
    let mut s = String::from_utf8_lossy(&dir).into_owned();
    s.push(char::from(sep));
    *out = crate::string::EngineString::from_str(&s);
    true
}

/// Shared loop of [`make_temp_path_name`] and [`make_temp_file_name`].
/// The prefix is the name's bytes. Prefixes of 245 bytes or more are cut to 244, and an empty prefix becomes "RZ_".
/// The extension defaults to ".tmp" when none is given.
/// Makes up to 10000 attempts. Each formats the directory, prefix, attempt number and extension into a name,
/// converts it to the system code page, and creates it exclusively (`O_CREAT|O_EXCL`, mode 0600) via
/// [`crate::os::create_new_file`]. On success the file is closed, the name is stored in `name`, and the
/// function returns true. Otherwise the attempt counter is decremented and the loop retries.
/// Unlike the original game, `EngineString` holds UTF-8, so a prefix cut inside a character is lossy here.
fn make_temp_name(
    dir: &[u8],
    name: &mut crate::string::EngineString,
    ext: Option<&crate::string::EngineString>,
    now: u64,
) -> bool {
    use crate::string::{SprintfArg, sprintf};
    let mut prefix = name.as_str().as_bytes().to_vec();
    if prefix.len() >= 245 {
        prefix.resize(244, 0);
    } else if prefix.is_empty() {
        prefix = b"RZ_".to_vec();
    }
    let ext: Vec<u8> = match ext {
        None => b".tmp".to_vec(),
        Some(e) => e.as_str().as_bytes().to_vec(),
    };
    let mut t = now;
    for _ in 0..10000 {
        let path = sprintf(
            0,
            b"%s%s%d%s",
            &[SprintfArg::Str(dir), SprintfArg::Str(&prefix), SprintfArg::Int(t), SprintfArg::Str(&ext)],
        );
        let sys = convert_to_system(&path);
        if crate::os::create_new_file(c_path(&sys)) {
            *name = crate::string::EngineString::from_str(&String::from_utf8_lossy(&path));
            return true;
        }
        t = u64::from((t.trunc::<u32>()).wrapping_sub(1));
    }
    false
}

/// `time(0)`.
fn time_now() -> u64 {
    // Through the platform clock (crate::clock; fixed in deterministic mode).
    crate::clock::c_time().cast_unsigned()
}

/// `name` is the prefix on input and the full path on output. The directory comes from [`get_temp_directory`]. Creates the file. See [`make_temp_name`].
pub fn make_temp_path_name(name: &mut crate::string::EngineString, ext: Option<&crate::string::EngineString>) -> bool {
    make_temp_path_name_at(time_now(), name, ext)
}

/// [`make_temp_path_name`] with `time(0)` given (tests).
pub fn make_temp_path_name_at(
    now: u64,
    name: &mut crate::string::EngineString,
    ext: Option<&crate::string::EngineString>,
) -> bool {
    let mut dir = crate::string::EngineString::new();
    get_temp_directory(&mut dir);
    make_temp_name(dir.as_str().as_bytes(), name, ext, now)
}

/// As [`make_temp_path_name`], but the directory is `dir`'s bytes, used as given (no '/' added). Creates the file.
pub fn make_temp_file_name(
    dir: &crate::string::EngineString,
    name: &mut crate::string::EngineString,
    ext: Option<&crate::string::EngineString>,
) -> bool {
    make_temp_file_name_at(time_now(), dir, name, ext)
}

/// [`make_temp_file_name`] with `time(0)` given (tests).
pub fn make_temp_file_name_at(
    now: u64,
    dir: &crate::string::EngineString,
    name: &mut crate::string::EngineString,
    ext: Option<&crate::string::EngineString>,
) -> bool {
    make_temp_name(dir.as_str().as_bytes(), name, ext, now)
}

/// Returns only the extension: the last `.` in the whole path counts only if it is at or after the start of the file name. The extension runs from that `.` to the end, capped at 255 bytes. Otherwise it is empty.
fn splitpath_extension(path: &[u8]) -> &[u8] {
    let path = &path[..path.iter().position(|&c| c == 0).unwrap_or(path.len())];
    let mut name_start: Option<usize> = None;
    let mut dot: Option<usize> = None;
    for (i, &c) in path.iter().enumerate() {
        if is_path_separator(c) {
            name_start = Some(i + 1);
        } else if c == b'.' {
            dot = Some(i);
        }
    }
    let name = name_start.unwrap_or(0);
    match dot {
        Some(d) if d >= name => &path[d..path.len().min(d + 255)],
        _ => &[],
    }
}

/// Splits the path's bytes with [`splitpath_extension`] and stores the extension, including its '.', into `ext`. This always happens, even when the extension is empty. Returns whether it is non-empty.
pub fn get_path_extension(path: &crate::string::EngineString, ext: &mut crate::string::EngineString) -> bool {
    let e = splitpath_extension(path.as_str().as_bytes());
    *ext = crate::string::EngineString::from_str(&String::from_utf8_lossy(e));
    !e.is_empty()
}

/// Splits the path's bytes ([`crate::path::splitpath_c`]) and stores the drive (always empty here) plus the directory, including its trailing separator, into `out`. This always happens. Returns whether the result is non-empty.
pub fn get_path_directory(path: &crate::string::EngineString, out: &mut crate::string::EngineString) -> bool {
    let p = crate::path::splitpath_c(path.as_str().as_bytes());
    let mut s = p.drive;
    s.extend_from_slice(&p.dir);
    *out = crate::string::EngineString::from_str(&String::from_utf8_lossy(&s));
    !s.is_empty()
}

/// Splits the path's bytes ([`crate::path::splitpath_c`]) and stores the file name into `out`. With `with_extension`, the extension (including its '.') is appended. This always happens. Returns whether the result is non-empty.
pub fn get_path_name(
    path: &crate::string::EngineString,
    out: &mut crate::string::EngineString,
    with_extension: bool,
) -> bool {
    let p = crate::path::splitpath_c(path.as_str().as_bytes());
    let mut s = p.fname;
    if with_extension {
        s.extend_from_slice(&p.ext);
    }
    *out = crate::string::EngineString::from_str(&String::from_utf8_lossy(&s));
    !s.is_empty()
}

/// A source path containing ".`DS_Store`" is treated as copied: returns true and does nothing.
/// Without `overwrite`, the call fails if the source exists. The check tests the source path, not the destination.
/// The source is opened read-only, and the destination is opened write-only, created and truncated with mode 0600. Data is copied in 256 KiB blocks until a read returns 0 (true) or a read or write fails (false).
pub fn copy(src: &crate::string::EngineString, dst: &crate::string::EngineString, overwrite: bool) -> bool {
    use std::io::{Read, Write};
    let (src, dst) = (src.as_str(), dst.as_str());
    if src.contains(".DS_Store") {
        return true;
    }
    if !overwrite && DiskFile::exists(src) {
        return false;
    }
    let Ok(mut i) = std::fs::File::open(src) else { return false };
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let Ok(mut o) = opts.open(dst) else { return false };
    let mut buf = vec![0u8; 262144];
    loop {
        match i.read(&mut buf) {
            Err(_) => return false,
            Ok(0) => return true,
            Ok(n) => {
                if o.write_all(&buf[..n]).is_err() {
                    return false;
                }
            }
        }
    }
}

/// Interface ID for `FileInterface`.
pub const IID_IGZ_FILE: u32 = 0xe020_3645;

/// The `FileInterface` slots this crate's callers use, in vtable order. The other slots (`SetLength`, `SeekToEnd`, `Seek`, `WriteWithCount`, `Flush`, `Remove`, `Rename`, `Copy`, `GetPathCStr`, `SetPath(char const*)`, `Get`/`SetBuffering`) have no caller here yet.
pub trait FileInterface: crate::Object {
    /// Opens the file with the given access, create and share modes.
    fn open(&self, access: i32, create: i32, share: i32) -> bool;
    /// Reports whether the file is open.
    fn is_open(&self) -> bool;
    /// Closes the file.
    fn close(&self) -> bool;
    /// Returns the current position in the file, or -1 when there is no file.
    fn position(&self) -> i32;
    /// Returns the length of the file.
    fn length(&self) -> u32;
    /// Seeks to the start of the file. Returns 0 on success, -1 otherwise.
    fn seek_to_begin(&self) -> i32;
    /// Seeks by the given offset relative to the current position.
    /// Returns the new position, or -1 on failure.
    fn seek_to_relative_position(&self, delta: i32) -> i32;
    /// Seeks to the given absolute position. Returns the position, or -1 on failure.
    fn seek_to_position(&self, pos: u32) -> i32;
    /// Reads bytes into the buffer.
    fn read(&self, buf: &mut [u8]) -> bool;
    /// Reads bytes into the buffer and reports how many were read.
    fn read_with_count(&self, buf: &mut [u8], count: &mut u32) -> bool;
    /// Writes the given bytes to the file.
    fn write(&self, bytes: &[u8]) -> bool;
    /// Reports whether the file exists.
    fn exists(&self) -> bool;
    /// Returns the file's path.
    fn get_path(&self) -> String;
    /// Sets the file's path.
    fn set_path(&self, path: &str);
    /// Reads the current open access, create and share modes into the given values.
    fn get_open_modes(&self, access: &mut i32, create: &mut i32, share: &mut i32) -> bool;
    /// Whether the file is a database record exposed as a file. Only that kind of file answers
    /// true; the default is false.
    fn is_db_serial_record_file(&self) -> bool {
        false
    }
}
crate::interface_id!(dyn FileInterface = IID_IGZ_FILE);
