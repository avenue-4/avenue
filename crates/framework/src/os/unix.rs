//! Linux and the other Unixes (not macOS): the same queries through the system's own sources
//! (the passwd entry, /proc, the XDG folders). The libc calls the Mac build makes are shared
//! with macOS (`posix.rs`).

use std::path::PathBuf;

pub use super::posix::{
    DirStream, create_file, create_new_file, current_thread_id, fnmatch_casefold, host_name, localtime, mktime,
    path_from_bytes, process_cpu_time_micros, remove, rename, set_process_priority, set_user_writable, stat_is_dir,
    stat_mtime, strcasecmp, user_writable,
};

/// On this platform there is no full-name API like the Mac's. The full name comes from the passwd
/// entry's GECOS field, and if that is empty the login name is used instead (whoami::realname).
pub fn full_user_name() -> Option<Vec<u8>> {
    let name = whoami::realname();
    (!name.is_empty()).then(|| name.into_bytes())
}

/// Unlike the original game, this does not use Mach to read memory sizes. The total and available
/// physical memory are read from /proc/meminfo (MemTotal, MemAvailable, else MemFree), in MB,
/// rounded up to a multiple of 4 as the original does.
pub fn system_memory() -> Option<(u32, u32)> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| -> Option<u64> {
        let line = info.lines().find(|l| l.starts_with(name))?;
        line[name.len()..].trim().trim_end_matches("kB").trim().parse::<u64>().ok()
    };
    let total_kb = field("MemTotal:")?;
    let free_kb = field("MemAvailable:").or_else(|| field("MemFree:"))?;
    let round4 = |kb: u64| (((kb >> 10) as u32).wrapping_sub(1) | 3).wrapping_add(1);
    Some((round4(total_kb), round4(free_kb)))
}

pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// The XDG Documents folder (`xdg-user-dir DOCUMENTS`), else `~/Documents`.
pub fn documents_dir() -> Option<PathBuf> {
    dirs::document_dir().or_else(|| Some(home_dir()?.join("Documents")))
}

/// The XDG Desktop folder (`xdg-user-dir DESKTOP`), else `~/Desktop`.
pub fn desktop_dir() -> Option<PathBuf> {
    dirs::desktop_dir().or_else(|| Some(home_dir()?.join("Desktop")))
}

/// `$XDG_DATA_HOME`, else `~/.local/share`.
pub fn port_data_dir() -> Option<PathBuf> {
    dirs::data_dir()
}

/// The Steam install's game folder (it holds the same files as the Mac's GameData): the native
/// client's (`$XDG_DATA_HOME/Steam`, `~/.steam/steam`) and the Flatpak one's.
pub fn game_data_candidates() -> Vec<PathBuf> {
    const APP: &str = "steamapps/common/SimCity 4 Deluxe";
    let mut out = Vec::new();
    if let Some(d) = dirs::data_dir() {
        out.push(d.join("Steam").join(APP));
    }
    if let Some(h) = home_dir() {
        out.push(h.join(".steam/steam").join(APP));
        out.push(h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam").join(APP));
    }
    out
}

/// Unlike the original game, the temp folder is not found through the Mac's API. It uses $TMPDIR if
/// set, else "/tmp/" (what the Mac's emulation falls back to), and always ends in '/'.
pub fn temp_folder() -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut dir = match std::env::var_os("TMPDIR") {
        Some(t) if !t.is_empty() => t.as_bytes().to_vec(),
        _ => b"/tmp/".to_vec(),
    };
    if !dir.ends_with(b"/") {
        dir.push(b'/');
    }
    dir
}

/// Unlike the original game, there is no LaunchServices here, because the Mac version of The Sims
/// does not exist on this platform. Nothing is found, as on a Mac without The Sims.
pub fn application_path_for_bundle_id(_bundle_id: &str) -> Option<Vec<u8>> {
    None
}

/// std names the process's main thread "main".
pub fn is_main_thread() -> bool {
    std::thread::current().name() == Some("main")
}
