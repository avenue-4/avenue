//! Windows: the queries through portable crates (whoami, dirs, glob) and windows-sys, doing
//! what the original Windows game does where the Mac build calls an Apple API or libc.

use std::path::PathBuf;

/// Unlike the original game, there is no NSFullUserName. The user's display name (GetUserNameExW
/// NameDisplay), else the login name (GetUserNameW), through whoami::realname.
pub fn full_user_name() -> Option<Vec<u8>> {
    let name = whoami::realname();
    (!name.is_empty()).then(|| name.into_bytes())
}

/// Unlike the original game, there is no Mach. The total and the available physical memory come
/// from GlobalMemoryStatusEx (what the Windows game's GlobalMemoryStatus answers), in MB with the
/// original's round-up to a multiple of 4.
pub fn system_memory() -> Option<(u32, u32)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: MEMORYSTATUSEX is plain data; dwLength is set to its size, as the call requires.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `m` is a live MEMORYSTATUSEX with dwLength set above.
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return None;
    }
    let round4 = |bytes: u64| (((bytes >> 20) as u32).wrapping_sub(1) | 3).wrapping_add(1);
    Some((round4(m.ullTotalPhys), round4(m.ullAvailPhys)))
}

/// The process priority class: high, or below normal.
pub fn set_process_priority(high: bool) -> bool {
    use windows_sys::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, HIGH_PRIORITY_CLASS, SetPriorityClass,
    };
    let class = if high { HIGH_PRIORITY_CLASS } else { BELOW_NORMAL_PRIORITY_CLASS };
    // SAFETY: the pseudo handle of the current process is always valid.
    unsafe { SetPriorityClass(GetCurrentProcess(), class) != 0 }
}

/// Unlike the original game, the computer's name is used (GetComputerNameExW, through whoami)
/// in place of the Mac's gethostname; empty when it fails.
pub fn host_name() -> String {
    whoami::fallible::hostname().unwrap_or_default()
}

pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// The "My Documents" known folder (FOLDERID_Documents, the Windows game's CSIDL_PERSONAL).
pub fn documents_dir() -> Option<PathBuf> {
    dirs::document_dir()
}

/// The Desktop known folder (FOLDERID_Desktop, the Windows game's CSIDL_DESKTOPDIRECTORY).
pub fn desktop_dir() -> Option<PathBuf> {
    dirs::desktop_dir()
}

/// The roaming application data folder (FOLDERID_RoamingAppData, `%APPDATA%`).
pub fn port_data_dir() -> Option<PathBuf> {
    dirs::data_dir()
}

/// The default install folders of the Steam, GOG and EA App / Origin editions (they hold the same
/// files as the Mac's GameData), most likely first. Where an install keeps its data one level
/// down in `Apps`, that folder is the candidate.
pub fn game_data_candidates() -> Vec<PathBuf> {
    let program_files: Vec<String> = ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|v| v.to_string_lossy().into_owned())
        .collect();
    let libraries = steam_libraries(&program_files);
    candidates_from(&program_files, &libraries, |dir| dir.join("SimCity_1.dat").is_file())
}

/// The Steam library folders listed in `libraryfolders.vdf` of each Program Files' Steam install.
fn steam_libraries(program_files: &[String]) -> Vec<String> {
    let mut libs = Vec::new();
    for pf in program_files {
        let vdf = PathBuf::from(pf).join("Steam").join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(vdf) {
            libs.extend(crate::install_discovery::parse_libraryfolders_vdf(&text));
        }
    }
    libs
}

/// The install roots (see [`crate::install_discovery::install_roots`]), each resolved to the folder that holds
/// `SimCity_1.dat` (the root, else its `Apps` folder, else the root itself). `has_dat` answers whether a folder
/// holds that file.
fn candidates_from(
    program_files: &[String],
    steam_libraries: &[String],
    has_dat: impl Fn(&std::path::Path) -> bool,
) -> Vec<PathBuf> {
    crate::install_discovery::install_roots(program_files, steam_libraries)
        .into_iter()
        .map(|root| {
            let apps = root.join("Apps");
            if has_dat(&root) {
                root
            } else if has_dat(&apps) {
                apps
            } else {
                root
            }
        })
        .collect()
}

/// Unlike the original game, the temp folder is found with GetTempPathW (std's temp_dir), the
/// Windows equivalent of NSTemporaryDirectory, ending in a separator.
pub fn temp_folder() -> Vec<u8> {
    let mut dir = std::env::temp_dir().to_string_lossy().into_owned().into_bytes();
    if !dir.ends_with(b"/") && !dir.ends_with(b"\\") {
        dir.push(b'\\');
    }
    dir
}

/// Unlike the original game, there is no LaunchServices. The Windows game finds The Sims in the
/// registry; the port skips the lookup (nothing is found, as on a Mac without The Sims), so the My
/// Sim import from The Sims is not offered.
pub fn application_path_for_bundle_id(_bundle_id: &str) -> Option<Vec<u8>> {
    None
}

/// std names the process's main thread "main".
pub fn is_main_thread() -> bool {
    std::thread::current().name() == Some("main")
}

/// GetCurrentThreadId (pthread_self's Windows counterpart).
pub fn current_thread_id() -> usize {
    // SAFETY: no arguments, never fails.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() as usize }
}

/// The process's CPU time (kernel plus user time of every thread, GetProcessTimes), in microseconds: what the Mac's
/// `clock()` measures. The Microsoft C runtime's own `clock()` is not used: it counts the wall time since the
/// process started, in milliseconds.
pub fn process_cpu_time_micros() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut creation, mut exit, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the pseudo handle of the current process is always valid, and the four pointers are live FILETIMEs
    // the call only writes.
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut creation, &mut exit, &mut kernel, &mut user) } == 0 {
        return u64::MAX;
    }
    // A FILETIME counts 100 ns intervals.
    let intervals = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    (intervals(kernel) + intervals(user)) / 10
}

/// The C runtime's `_stricmp` (strcasecmp's Windows name; both fold ASCII in the C locale).
pub fn strcasecmp(a: &[u8], b: &[u8]) -> i32 {
    unsafe extern "C" {
        fn _stricmp(a: *const std::ffi::c_char, b: *const std::ffi::c_char) -> i32;
    }
    let cut = |s: &[u8]| -> std::ffi::CString {
        let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        std::ffi::CString::new(&s[..n]).expect("no NUL before n")
    };
    let (a, b) = (cut(a), cut(b));
    // SAFETY: both are valid NUL-terminated strings.
    unsafe { _stricmp(a.as_ptr(), b.as_ptr()) }
}

/// The bytes up to the first NUL (what the Mac's C calls see), as UTF-8 (EngineString's encoding).
fn as_path(bytes: &[u8]) -> PathBuf {
    let n = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    PathBuf::from(String::from_utf8_lossy(&bytes[..n]).into_owned())
}

pub fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

pub fn create_new_file(path: &[u8]) -> bool {
    std::fs::OpenOptions::new().write(true).create_new(true).open(as_path(path)).is_ok()
}

pub fn create_file(path: &[u8]) -> bool {
    std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(as_path(path)).is_ok()
}

/// The C runtime's rename: fails when the target exists (std's rename would replace it).
pub fn rename(from: &[u8], to: &[u8]) -> bool {
    let to = as_path(to);
    if to.symlink_metadata().is_ok() {
        return false;
    }
    std::fs::rename(as_path(from), to).is_ok()
}

pub fn remove(path: &[u8]) -> bool {
    let p = as_path(path);
    std::fs::remove_file(&p).is_ok() || std::fs::remove_dir(&p).is_ok()
}

pub fn stat_is_dir(path: &[u8]) -> Option<bool> {
    std::fs::metadata(path_from_bytes(path)).ok().map(|m| m.is_dir())
}

/// The last write time (GetFileAttributesExW through std), in seconds since the epoch.
pub fn stat_mtime(path: &std::path::Path) -> Option<i64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    })
}

/// Unlike the original game, there are no POSIX mode bits; the read-only attribute
/// (FILE_ATTRIBUTE_READONLY, what the Windows game's file attributes are) answers.
pub fn user_writable(path: &std::path::Path) -> bool {
    std::fs::metadata(path).map(|m| !m.permissions().readonly()).unwrap_or(false)
}

/// Unlike the original game, this clears the read-only attribute, as there are no POSIX mode bits.
pub fn set_user_writable(path: &std::path::Path) {
    if let Ok(m) = std::fs::metadata(path) {
        let mut p = m.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        let _ = std::fs::set_permissions(path, p);
    }
}

/// fnmatch's `*`, `?` and `[...]` without case (glob::Pattern); a pattern glob rejects (an
/// unclosed '[') compares as a literal, as fnmatch does with it.
pub fn fnmatch_casefold(pattern: &[u8], name: &[u8]) -> bool {
    let (pattern, name) = (String::from_utf8_lossy(pattern), String::from_utf8_lossy(name));
    let opts = glob::MatchOptions {
        case_sensitive: false,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    match glob::Pattern::new(&pattern) {
        Ok(p) => p.matches_with(&name, opts),
        Err(_) => pattern.eq_ignore_ascii_case(&name),
    }
}

/// A directory listing (FindFirstFileW/FindNextFileW through std's read_dir). std leaves out
/// "." and "..", which FindFirstFile (and readdir) give first in a directory below a root; they
/// are put back in front.
pub struct DirStream {
    dots: std::vec::IntoIter<Vec<u8>>,
    rest: std::fs::ReadDir,
}

impl DirStream {
    pub fn open(path: &[u8]) -> Option<DirStream> {
        let p = as_path(path);
        let rest = std::fs::read_dir(&p).ok()?;
        let at_root = p.parent().is_none();
        let dots = if at_root { Vec::new() } else { vec![b".".to_vec(), b"..".to_vec()] };
        Some(DirStream { dots: dots.into_iter(), rest })
    }

    pub fn next_name(&mut self) -> Option<Vec<u8>> {
        if let Some(d) = self.dots.next() {
            return Some(d);
        }
        loop {
            match self.rest.next()? {
                Ok(e) => return Some(e.file_name().to_string_lossy().into_owned().into_bytes()),
                Err(_) => continue,
            }
        }
    }
}

// The C runtime's 64-bit time calls (MSVC's `struct tm` is exactly the nine ints).
unsafe extern "C" {
    fn _localtime64_s(tm: *mut [i32; 9], t: *const i64) -> i32;
    fn _mktime64(tm: *mut [i32; 9]) -> i64;
}

fn to_c_tm(t: &super::Tm) -> [i32; 9] {
    [t.sec, t.min, t.hour, t.mday, t.mon, t.year, t.wday, t.yday, t.isdst]
}

fn from_c_tm(c: &[i32; 9]) -> super::Tm {
    super::Tm {
        sec: c[0],
        min: c[1],
        hour: c[2],
        mday: c[3],
        mon: c[4],
        year: c[5],
        wday: c[6],
        yday: c[7],
        isdst: c[8],
    }
}

/// The C runtime's `_localtime64_s` (localtime_r's Windows form).
pub fn localtime(t: i64) -> Option<super::Tm> {
    let mut c = [0i32; 9];
    // SAFETY: both pointers are valid for the call; it only writes `c`.
    (unsafe { _localtime64_s(&mut c, &t) } == 0).then(|| from_c_tm(&c))
}

/// The C runtime's `_mktime64` (what MSVC's `mktime` is).
pub fn mktime(tm: &mut super::Tm) -> i64 {
    let mut c = to_c_tm(tm);
    // SAFETY: a valid struct tm for the call.
    let r = unsafe { _mktime64(&mut c) };
    *tm = from_c_tm(&c);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_in_apps_resolves_to_apps() {
        let gog = PathBuf::from(r"C:\GOG Games\SimCity 4 Deluxe Edition");
        let apps = gog.join("Apps");
        let c = candidates_from(&[], &[], |d| d == apps);
        assert!(c.contains(&apps));
        assert!(!c.contains(&gog));
    }

    #[test]
    fn data_in_root_stays_root() {
        let gog = PathBuf::from(r"C:\GOG Games\SimCity 4 Deluxe Edition");
        let c = candidates_from(&[], &[], |d| d == gog || d == gog.join("Apps"));
        assert!(c.contains(&gog));
    }

    #[test]
    fn secondary_steam_library_is_a_candidate() {
        let c = candidates_from(&[], &[r"D:\SteamLibrary".to_string()], |_| false);
        assert!(c.contains(&PathBuf::from(r"D:\SteamLibrary\steamapps\common\SimCity 4 Deluxe")));
    }
}
