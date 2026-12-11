//! This module exists only in Avenue, as platform plumbing (see docs/ARCHITECTURE.md "Where 1:1
//! applies"): the operating-system queries the framework and the game make below their interfaces,
//! behind one small interface with one file per OS:
//!
//! - `macos.rs`: what the Mac build calls (Foundation, Core Foundation, LaunchServices, Mach),
//!   unchanged;
//! - `unix.rs`: Linux and the other Unixes (passwd, /proc, XDG folders);
//! - `posix.rs`: the libc calls the Mac build makes and every Unix has (opendir/readdir, fnmatch,
//!   stat, open, rename, remove, gethostname), shared by the two above;
//! - `windows.rs`: Windows, through portable crates (whoami, dirs, windows-sys), doing what the
//!   original Windows game does where the Mac build calls an Apple API.
//!
//! `#[cfg(target_os = ...)]` sits here only; the callers (Version, DiskFile, DirectoryListing, the
//! game's platform glue) are the same code on every OS. Every divergence from the Mac build is
//! commented at its function in the OS file.

use std::path::PathBuf;

#[cfg(unix)]
mod posix;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(all(unix, not(target_os = "macos")))]
mod unix;
#[cfg(all(unix, not(target_os = "macos")))]
use unix as imp;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// The user's full name as bytes, or None when the system has no name.
pub fn full_user_name() -> Option<Vec<u8>> {
    imp::full_user_name()
}

/// Returns (total, free) physical memory in MB, each rounded up to a multiple of 4 (`(x - 1 | 3) + 1`), or None when the query fails.
pub fn system_memory() -> Option<(u32, u32)> {
    imp::system_memory()
}

/// The machine's host name (gethostname on the Mac); empty when it fails.
pub fn host_name() -> String {
    imp::host_name()
}

/// The user's home directory.
pub fn home_dir() -> Option<PathBuf> {
    imp::home_dir()
}

/// The user's real Documents folder (the Mac's `~/Documents`, the Windows game's "My
/// Documents"), where the original keeps `SimCity 4`.
pub fn documents_dir() -> Option<PathBuf> {
    imp::documents_dir()
}

/// `ASLCocoa_FindFolderPath`('desk'): the user's Desktop folder (not created here).
pub fn desktop_dir() -> Option<PathBuf> {
    imp::desktop_dir()
}

/// The per-user folder the port keeps its own files in (`sc4port/...` below it): the Mac's
/// `~/Library/Application Support`.
pub fn port_data_dir() -> Option<PathBuf> {
    imp::port_data_dir()
}

/// Where a default Steam install keeps the game's data on this OS, in order of preference.
pub fn game_data_candidates() -> Vec<PathBuf> {
    imp::game_data_candidates()
}

/// Raises (`high`) or lowers the scheduling priority of the game. False when the system refuses,
/// which on Unix is the usual answer to raising it without privileges. On Linux the priority is
/// per thread: it covers the caller and the threads started after the call.
pub fn set_process_priority(high: bool) -> bool {
    imp::set_process_priority(high)
}

/// The folder [`set_temp_folder`] gave, ending in '/'; None: the system's.
static TEMP_FOLDER: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

/// The temporary folder as bytes, ending in '/': the one [`set_temp_folder`] gave, else the
/// system's.
pub fn temp_folder() -> Vec<u8> {
    let set = TEMP_FOLDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    set.unwrap_or_else(imp::temp_folder)
}

/// Exists only in Avenue: makes [`temp_folder`] answer `dir` ('/' appended when missing) for the
/// whole process, or the system's folder again with None. The test kernel gives each game
/// process a folder of its own. The system's folder is shared by every process on the machine,
/// and the deterministic mode fixes `time()`, which names the game's temporary files, so every
/// deterministic game tried the same names: a name another game held at that moment made it try
/// others, and allocate differently, so its replay was no longer bit-exact.
pub fn set_temp_folder(dir: Option<&[u8]>) {
    let dir = dir.map(|d| {
        let mut d = d.to_vec();
        if !d.ends_with(b"/") {
            d.push(b'/');
        }
        d
    });
    *TEMP_FOLDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
}

/// The file system bytes of the first application `LaunchServices` knows for a bundle ID.
/// None when there is none, and on operating systems without `LaunchServices`.
pub fn application_path_for_bundle_id(bundle_id: &str) -> Option<Vec<u8>> {
    imp::application_path_for_bundle_id(bundle_id)
}

/// Whether the caller is the process's main thread (`pthread_main_np` on the Mac).
pub fn is_main_thread() -> bool {
    imp::is_main_thread()
}

/// The CPU time the whole process has used so far (every thread, user and system time), in microseconds: what the
/// Mac's C library `clock()` returns (`CLOCKS_PER_SEC` = 1000000), on every OS. `u64::MAX` when the system cannot
/// tell, as `clock()` answers `(clock_t)-1`.
pub fn process_cpu_time_micros() -> u64 {
    imp::process_cpu_time_micros()
}

/// `pthread_self()` as a number: the calling thread's id, valid even while the thread's Rust
/// thread-locals are being torn down (std's `thread::current` is not).
pub fn current_thread_id() -> usize {
    imp::current_thread_id()
}

/// libc `strcasecmp(a, b)` (C locale): <0, 0 or >0. The strings stop at their first NUL.
pub fn strcasecmp(a: &[u8], b: &[u8]) -> i32 {
    imp::strcasecmp(a, b)
}

/// A path as the file system's bytes (the Mac's `const char*`).
pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    imp::path_from_bytes(bytes)
}

/// `open(path, O_CREAT | O_EXCL, 0600)` then `close`: true when the file did not exist and was
/// created.
pub fn create_new_file(path: &[u8]) -> bool {
    imp::create_new_file(path)
}

/// Opens the file with `O_RDWR | O_CREAT` and mode 0600, then closes it, without failing if it already exists.
/// Returns true when the file exists afterwards.
pub fn create_file(path: &[u8]) -> bool {
    imp::create_file(path)
}

/// `rename(3)`: true on success.
pub fn rename(from: &[u8], to: &[u8]) -> bool {
    imp::rename(from, to)
}

/// `remove(3)` (a file or an empty directory): true on success.
pub fn remove(path: &[u8]) -> bool {
    imp::remove(path)
}

/// `stat(2)` for the directory flag: Some(is a directory), None when stat fails.
pub fn stat_is_dir(path: &[u8]) -> Option<bool> {
    imp::stat_is_dir(path)
}

/// `stat(2)`'s `st_mtime` (seconds since the epoch); None when stat fails.
pub fn stat_mtime(path: &std::path::Path) -> Option<i64> {
    imp::stat_mtime(path)
}

/// True when stat succeeds and the owner has write permission (`S_IWUSR`).
pub fn user_writable(path: &std::path::Path) -> bool {
    imp::user_writable(path)
}

/// Sets the mode to exactly 0600 (`S_IRUSR` | `S_IWUSR`).
pub fn set_user_writable(path: &std::path::Path) {
    imp::set_user_writable(path);
}

/// An open directory listing, `opendir`/`readdir` on the Mac: the names in the order the file
/// system gives them, "." and ".." included.
pub struct DirStream(imp::DirStream);

impl DirStream {
    /// `opendir(path)`; None when it fails.
    pub fn open(path: &[u8]) -> Option<DirStream> {
        imp::DirStream::open(path).map(DirStream)
    }

    /// `readdir`: the next entry's name; None at the end.
    pub fn next_name(&mut self) -> Option<Vec<u8>> {
        self.0.next_name()
    }
}

/// `fnmatch(pattern, name, FNM_CASEFOLD)` == 0.
pub fn fnmatch_casefold(pattern: &[u8], name: &[u8]) -> bool {
    imp::fnmatch_casefold(pattern, name)
}

/// The nine `int` fields of a C `struct tm` (the Mac's has `tm_gmtoff` and `tm_zone` after them,
/// which nothing in the game reads).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tm {
    pub sec: i32,
    pub min: i32,
    pub hour: i32,
    pub mday: i32,
    pub mon: i32,
    pub year: i32,
    pub wday: i32,
    pub yday: i32,
    pub isdst: i32,
}

/// `localtime_r(&t, &tm)` (the Mac build's `localtime` gives the same fields): None when the
/// C library rejects `t`.
pub fn localtime(t: i64) -> Option<Tm> {
    imp::localtime(t)
}

/// `mktime(&tm)`: the local time's seconds since the epoch; the fields come back normalized,
/// as the C call leaves them.
pub fn mktime(tm: &mut Tm) -> i64 {
    imp::mktime(tm)
}
