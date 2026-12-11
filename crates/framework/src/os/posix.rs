//! The libc calls the Mac build makes that every Unix has (macOS and Linux share them).

use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// The bytes up to the first NUL as a C string (`EngineString/std::string` stop there in `c_str()`).
fn c_path(bytes: &[u8]) -> CString {
    let n = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    CString::new(&bytes[..n]).expect("no NUL before n")
}

/// The nice values of the two priorities.
pub fn set_process_priority(high: bool) -> bool {
    let nice = if high { -5 } else { 10 };
    // SAFETY: setpriority takes plain integers; id 0 names the caller.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, nice) == 0 }
}

/// The C library's `clock()`, which counts the process's CPU time in microseconds on macOS and Linux alike
/// (`CLOCKS_PER_SEC` is 1000000 on both).
pub fn process_cpu_time_micros() -> u64 {
    unsafe extern "C" {
        fn clock() -> libc::clock_t;
    }
    // SAFETY: clock() takes no arguments and has no preconditions.
    let ticks = unsafe { clock() };
    ticks as u64
}

pub fn current_thread_id() -> usize {
    // SAFETY: pthread_self has no preconditions and never fails.
    unsafe { libc::pthread_self() as usize }
}

pub fn strcasecmp(a: &[u8], b: &[u8]) -> i32 {
    let (a, b) = (c_path(a), c_path(b));
    // SAFETY: both are valid NUL-terminated strings.
    unsafe { libc::strcasecmp(a.as_ptr(), b.as_ptr()) }
}

pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

pub fn host_name() -> String {
    let mut buf = [0 as std::ffi::c_char; 256];
    // SAFETY: gethostname writes at most len bytes into buf.
    if unsafe { libc::gethostname(buf.as_mut_ptr(), buf.len()) } != 0 {
        return String::new();
    }
    buf[255] = 0;
    // SAFETY: NUL-terminated above.
    unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned()
}

pub fn create_new_file(path: &[u8]) -> bool {
    let p = c_path(path);
    // SAFETY: a valid C string; the descriptor is closed at once.
    let fd = unsafe { libc::open(p.as_ptr(), libc::O_CREAT | libc::O_EXCL, 0o600 as libc::c_uint) };
    if fd == -1 {
        return false;
    }
    // SAFETY: `fd` came from open above.
    unsafe { libc::close(fd) };
    true
}

pub fn create_file(path: &[u8]) -> bool {
    let p = c_path(path);
    // SAFETY: a valid C string; the descriptor is closed at once.
    let fd = unsafe { libc::open(p.as_ptr(), libc::O_RDWR | libc::O_CREAT, 0o600 as libc::c_uint) };
    if fd == -1 {
        return false;
    }
    // SAFETY: `fd` came from open above.
    unsafe { libc::close(fd) };
    true
}

pub fn rename(from: &[u8], to: &[u8]) -> bool {
    let (a, b) = (c_path(from), c_path(to));
    // SAFETY: valid C strings.
    unsafe { libc::rename(a.as_ptr(), b.as_ptr()) == 0 }
}

pub fn remove(path: &[u8]) -> bool {
    let p = c_path(path);
    // SAFETY: a valid C string.
    unsafe { libc::remove(p.as_ptr()) == 0 }
}

pub fn stat_is_dir(path: &[u8]) -> Option<bool> {
    let p = CString::new(path).ok()?;
    // SAFETY: libc::stat is plain data; all-zero bytes are a valid value.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `p` is a NUL-terminated CString and `st` a live stat buffer stat() fills.
    if unsafe { libc::stat(p.as_ptr(), &raw mut st) } != 0 {
        return None;
    }
    Some((st.st_mode & libc::S_IFMT) == libc::S_IFDIR)
}

pub fn stat_mtime(path: &std::path::Path) -> Option<i64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| m.mtime())
}

pub fn user_writable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o200 != 0)
}

pub fn set_user_writable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

pub fn fnmatch_casefold(pattern: &[u8], name: &[u8]) -> bool {
    let (Ok(p), Ok(n)) = (CString::new(pattern), CString::new(name)) else { return false };
    // SAFETY: both are valid C strings. 0x10 is the Mac's FNM_CASEFOLD, the flag the original
    // passes (glibc's is the same bit).
    unsafe { libc::fnmatch(p.as_ptr(), n.as_ptr(), 0x10) == 0 }
}

/// `opendir`/`readdir`/`closedir`.
pub struct DirStream(*mut libc::DIR);

impl DirStream {
    pub fn open(path: &[u8]) -> Option<DirStream> {
        let p = c_path(path);
        // SAFETY: a valid C string.
        let dir = unsafe { libc::opendir(p.as_ptr()) };
        // Lazily: a DirStream built for a null DIR* would be dropped, and closedir(NULL) crashes.
        (!dir.is_null()).then(|| DirStream(dir))
    }

    pub fn next_name(&mut self) -> Option<Vec<u8>> {
        // SAFETY: the DIR* is open until drop.
        let ent = unsafe { libc::readdir(self.0) };
        if ent.is_null() {
            return None;
        }
        // SAFETY: `ent` is non-null (checked above) and points at the dirent readdir returned, valid until the next
        // readdir/closedir on this stream; the bytes are copied out before that.
        let name = unsafe { (*ent).d_name.as_ptr() };
        // SAFETY: d_name of a dirent from readdir is NUL-terminated.
        Some(unsafe { CStr::from_ptr(name) }.to_bytes().to_vec())
    }
}

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: the DIR* came from opendir and is closed once, here.
        unsafe { libc::closedir(self.0) };
    }
}

fn to_c_tm(t: &super::Tm) -> libc::tm {
    // SAFETY: libc::tm is plain data (the zone pointer may be null).
    let mut c: libc::tm = unsafe { std::mem::zeroed() };
    (c.tm_sec, c.tm_min, c.tm_hour, c.tm_mday, c.tm_mon, c.tm_year) = (t.sec, t.min, t.hour, t.mday, t.mon, t.year);
    (c.tm_wday, c.tm_yday, c.tm_isdst) = (t.wday, t.yday, t.isdst);
    c
}

fn from_c_tm(c: &libc::tm) -> super::Tm {
    super::Tm {
        sec: c.tm_sec,
        min: c.tm_min,
        hour: c.tm_hour,
        mday: c.tm_mday,
        mon: c.tm_mon,
        year: c.tm_year,
        wday: c.tm_wday,
        yday: c.tm_yday,
        isdst: c.tm_isdst,
    }
}

pub fn localtime(t: i64) -> Option<super::Tm> {
    let t = t as libc::time_t;
    // SAFETY: libc::tm is plain data; all-zero bytes are valid (the zone pointer may be null).
    let mut c: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call; localtime_r only writes `c`.
    if unsafe { libc::localtime_r(&raw const t, &raw mut c) }.is_null() {
        return None;
    }
    Some(from_c_tm(&c))
}

pub fn mktime(tm: &mut super::Tm) -> i64 {
    let mut c = to_c_tm(tm);
    // SAFETY: a valid struct tm for the call.
    let r = unsafe { libc::mktime(&raw mut c) } as i64;
    *tm = from_c_tm(&c);
    r
}
