//! macOS: what the Mac build calls, unchanged in behaviour. Foundation, Core Foundation
//! and `LaunchServices` through the objc2 crates; Mach and libc directly (libSystem).

use crate::cast::*;
use std::path::PathBuf;

pub use super::posix::{
    DirStream, create_file, create_new_file, current_thread_id, fnmatch_casefold, host_name, localtime, mktime,
    path_from_bytes, process_cpu_time_micros, remove, rename, set_process_priority, set_user_writable, stat_is_dir,
    stat_mtime, strcasecmp, user_writable,
};

/// Returns the current user's full name from `NSFullUserName`, converted to UTF-8.
/// Foundation documents `NSFullUserName` as never nil, which the objc2 binding relies on.
#[allow(clippy::unnecessary_wraps, reason = "same signature as the other platforms, where the lookup can fail")]
pub fn full_user_name() -> Option<Vec<u8>> {
    Some(objc2_foundation::NSFullUserName().to_string().into_bytes())
}

/// Reads system memory figures through Mach host calls: VM statistics (`host_statistics`, flavour 2, count 15) and basic host info (`host_info`, flavour 1, count 12).
/// Returns None when `host_info` fails. Otherwise the total memory is `max_mem >> 20` (MiB), and the free memory is the free plus inactive page counts converted to MiB using 64-bit products.
/// Both values are rounded up to a multiple of 4 with `(x - 1 | 3) + 1`, computed in 32 bits.
/// The process runs natively (arm64 or `x86_64`), so the page size and totals come from the native process's view of the Mach host.
pub fn system_memory() -> Option<(u32, u32)> {
    type MachPort = u32;
    unsafe extern "C" {
        fn mach_host_self() -> MachPort;
        fn host_page_size(host: MachPort, out: *mut usize) -> i32;
        fn host_statistics(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
        fn host_info(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }
    // The virtual memory statistics (15 natural_t values) and basic host information (12 ints, with
    // max_mem as a u64).
    let mut vm = [0i32; 16];
    let mut basic = [0i32; 12];
    let mut page: usize = 0;
    // SAFETY: mach_host_self takes no arguments and returns a send right owned by this task.
    let host = unsafe { mach_host_self() };
    // SAFETY: `page` is a live usize, the out-pointer host_page_size writes to.
    unsafe { host_page_size(host, &raw mut page) };
    let mut count: u32 = 15;
    // SAFETY: `vm` holds 16 ints, more than the 15 (`count`) host_statistics writes; `count` is a live u32.
    unsafe { host_statistics(host, 2, vm.as_mut_ptr(), &raw mut count) };
    count = 12;
    // SAFETY: `basic` holds exactly the 12 ints (`count`) host_info writes for HOST_BASIC_INFO.
    let kr = unsafe { host_info(host, 1, basic.as_mut_ptr(), &raw mut count) };
    if kr != 0 {
        return None;
    }
    let page = page as u64;
    let free = u64::from(vm[0].cast_unsigned());
    let inactive = u64::from(vm[2].cast_unsigned());
    let max_mem = u64::from(basic[10].cast_unsigned()) | (u64::from(basic[11].cast_unsigned()) << 32);
    let total = ((((max_mem >> 20).trunc::<u32>()).wrapping_sub(1)) | 3).wrapping_add(1);
    let free_mb = (((((free * page) >> 20).trunc::<u32>()).wrapping_add(((inactive * page) >> 20).trunc::<u32>()))
        .wrapping_sub(1)
        | 3)
    .wrapping_add(1);
    Some((total, free_mb))
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn documents_dir() -> Option<PathBuf> {
    Some(home_dir()?.join("Documents"))
}

/// Unlike the original game, this does not call Cocoa here. It returns `$HOME/Desktop`.
pub fn desktop_dir() -> Option<PathBuf> {
    Some(home_dir()?.join("Desktop"))
}

pub fn port_data_dir() -> Option<PathBuf> {
    Some(home_dir()?.join("Library/Application Support"))
}

/// The Steam install's `GameData` inside the game's .app.
pub fn game_data_candidates() -> Vec<PathBuf> {
    home_dir()
        .map(|h| {
            h.join("Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData")
        })
        .into_iter()
        .collect()
}

/// Returns the temporary folder path, as `NSTemporaryDirectory` would, ending in '/'.
/// Foundation is not called here. The path is built from `confstr(_CS_DARWIN_USER_TEMP_DIR)` (65537), then `$TMPDIR`, then "/tmp/".
pub fn temp_folder() -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; 1024];
    // SAFETY: confstr writes at most len bytes into buf.
    let n = unsafe { libc::confstr(65537, buf.as_mut_ptr().cast(), buf.len()) };
    let mut dir: Vec<u8> = if n > 0 && n <= buf.len() {
        buf.truncate(n - 1);
        buf
    } else if let Some(t) = std::env::var_os("TMPDIR") {
        t.as_bytes().to_vec()
    } else {
        b"/tmp/".to_vec()
    };
    if !dir.ends_with(b"/") {
        dir.push(b'/');
    }
    dir
}

/// Finds the installed location of the game's bundle through `LaunchServices` (`LSCopyApplicationURLsForBundleIdentifier`) and takes the first URL, converted to a filesystem path of up to 2048 bytes.
/// An empty result gives None.
#[allow(deprecated)]
pub fn application_path_for_bundle_id(bundle_id: &str) -> Option<Vec<u8>> {
    use objc2_core_foundation::{CFString, CFURL};
    let id = CFString::from_str(bundle_id);
    // SAFETY: a null error pointer is allowed.
    let urls = unsafe { objc2_core_services::LSCopyApplicationURLsForBundleIdentifier(&id, std::ptr::null_mut()) }?;
    if urls.count() <= 0 {
        return None;
    }
    // SAFETY: index 0 exists (count > 0), so the call is in range.
    let first = unsafe { urls.value_at_index(0) };
    // SAFETY: LaunchServices' array holds CFURLs; `urls` keeps the element alive for as long as `url` is used.
    let url = unsafe { &*(first.cast::<CFURL>()) };
    let mut buf = [0u8; 2048];
    // SAFETY: the buffer has the 2048 bytes passed.
    if !unsafe { url.file_system_representation(false, buf.as_mut_ptr(), 2048) } {
        return None;
    }
    let n = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Some(buf[..n].to_vec())
}

pub fn is_main_thread() -> bool {
    unsafe extern "C" {
        fn pthread_main_np() -> i32;
    }
    // SAFETY: no arguments, no state.
    unsafe { pthread_main_np() != 0 }
}
