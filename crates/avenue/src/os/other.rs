//! Linux, Windows and the other non-Apple targets: the same queries through the windowing crate
//! (winit, via the front end), native-dialog and the framework's OS module. The original the game is a
//! Windows game; where the Mac build calls an Apple API, this does what the Windows game does.

use crate::mac_display::{DEFAULT_VRAM_MB, PciDisplayInfo};
use crate::mac_display_modes::CgMode;

/// The modes the front end seeded ([`set_main_display_modes`]).
static MODES: std::sync::OnceLock<(Vec<CgMode>, (f64, f64))> = std::sync::OnceLock::new();

/// This platform has no Core Graphics. The front end hands the primary monitor's display modes from
/// the windowing crate (the portable equivalent of the Windows game's display-mode enumeration,
/// winit's `MonitorHandle::video_modes`) through [`set_main_display_modes`] before the first
/// `display_lists`; the display selection then runs on them unchanged. None before that.
pub fn main_display_modes() -> Option<(Vec<CgMode>, (f64, f64))> {
    MODES.get().cloned()
}

/// The main display's modes (`(width, height, bits per pixel)`, pixels) and its size, as the
/// windowing crate enumerates them. Those modes are pixels (no points), so `width ==
/// pixel_width`. A depth of 24 or more is the 32-bit X8R8G8B8 mode the game asks for (X11 reports
/// 24), 16 stays 16, anything else 0. Only the first call counts; call it before
/// `display_lists`.
pub fn set_main_display_modes(modes: impl IntoIterator<Item = (u32, u32, u16)>, size: (u32, u32)) {
    let modes = modes
        .into_iter()
        .map(|(w, h, bits)| {
            let depth = match bits {
                24.. => 32,
                16 => 16,
                _ => 0,
            };
            CgMode { width: w as i32, height: h as i32, pixel_width: w as i32, pixel_height: h as i32, depth }
        })
        .collect();
    let _ = MODES.set((modes, (size.0 as f64, size.1 as f64)));
}

/// Unlike the original game, this platform has no IOKit registry and no portable video-memory
/// query.
/// The Windows game asks DirectDraw, which the wgpu driver does not expose. The answer is the one
/// the original lookup gives for a display adapter without a "VRAM,totalMB" property (512 MB,
/// [`DEFAULT_VRAM_MB`]), not the 16 MB of a failed lookup, which would make the Graphics Rules
/// force the software driver and turn off every vehicle and pedestrian (B0308 / B0313).
pub fn pci_display_info() -> Option<PciDisplayInfo> {
    Some(PciDisplayInfo { vram_mb: DEFAULT_VRAM_MB, ..PciDisplayInfo::default() })
}

/// Shows a modal message box with the given text, using native-dialog: MessageBoxW on Windows, zenity or kdialog on Linux.
/// Uses the error icon when `error` is set, otherwise the information icon. The title is empty and there is no parent window.
/// Where no dialog can be shown (Linux without zenity or kdialog), the text is written to stderr instead, as in background mode.
pub fn show_alert(text: &[u8], error: bool) {
    use native_dialog::{DialogBuilder, MessageLevel};
    let msg = String::from_utf8_lossy(text).into_owned();
    let level = if error { MessageLevel::Error } else { MessageLevel::Info };
    if DialogBuilder::message().set_level(level).set_title("").set_text(&msg).alert().show().is_err() {
        crate::log_line!("SimCity 4: {msg}");
    }
}

/// Stands in for the `hw.cpufrequency_max` sysctl, which is not available on this platform.
/// Returns [`crate::platform::ROSETTA_HW_CPUFREQUENCY_MAX`], the value Apple silicon reports, so the Graphics Rules choose the same detail levels on every OS.
pub fn hw_cpu_frequency_max() -> u64 {
    crate::platform::ROSETTA_HW_CPUFREQUENCY_MAX
}

/// Unlike the original game, this platform does not use NSFullUserName. The framework's OS module
/// answers instead (the passwd full name on Linux, the display or login name on Windows), and the
/// result is empty when it fails.
pub fn config_user_name() -> String {
    framework::os::full_user_name().map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default()
}

/// Raises the soft `RLIMIT_NOFILE` to the hard limit on Linux (Windows handles have no such limit).
/// None when the soft limit is already there or a call fails (the limit stays as it was).
#[cfg(target_os = "linux")]
pub fn raise_open_file_limit() -> Option<u64> {
    #[repr(C)]
    struct RLimit {
        cur: core::ffi::c_ulong,
        max: core::ffi::c_ulong,
    }
    // SAFETY: both declarations match the C prototypes; the reference parameters are always valid
    // `rlimit` pointers, so the calls have no further preconditions and can be declared `safe`.
    unsafe extern "C" {
        safe fn getrlimit(resource: i32, rlim: &mut RLimit) -> i32;
        safe fn setrlimit(resource: i32, rlim: &RLimit) -> i32;
    }
    const RLIMIT_NOFILE: i32 = 7;
    let mut lim = RLimit { cur: 0, max: 0 };
    if getrlimit(RLIMIT_NOFILE, &mut lim) != 0 || lim.cur >= lim.max {
        return None;
    }
    let new = RLimit { cur: lim.max, max: lim.max };
    if setrlimit(RLIMIT_NOFILE, &new) != 0 {
        return None;
    }
    Some(u64::from(new.cur))
}

/// Windows handles have no descriptor limit to raise: nothing to do.
#[cfg(not(target_os = "linux"))]
pub fn raise_open_file_limit() -> Option<u64> {
    None
}

/// The size in logical pixels of the primary monitor's work area (without the taskbar) on Windows:
/// `SystemParametersInfoW(SPI_GETWORKAREA)` in physical pixels, divided by the system DPI scale.
#[cfg(windows)]
pub fn usable_bounds() -> Option<(i32, i32)> {
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[link(name = "user32")]
    // SAFETY: the declarations match the Win32 prototypes; `GetDpiForSystem` takes no arguments and
    // has no preconditions, so it is declared `safe`.
    unsafe extern "system" {
        fn SystemParametersInfoW(action: u32, param: u32, data: *mut core::ffi::c_void, win_ini: u32) -> i32;
        safe fn GetDpiForSystem() -> u32;
    }
    const SPI_GETWORKAREA: u32 = 0x0030;
    let mut r = Rect::default();
    // SAFETY: `r` is a valid RECT the call fills; SPI_GETWORKAREA takes no other argument.
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0) } != 0;
    if !ok {
        return None;
    }
    let dpi = GetDpiForSystem();
    work_area_logical_size((r.left, r.top, r.right, r.bottom), dpi)
}

/// No usable-area query on this platform: the caller falls back to the full desktop size.
#[cfg(not(windows))]
pub fn usable_bounds() -> Option<(i32, i32)> {
    None
}

/// The logical size of a work area `(left, top, right, bottom)` in physical pixels at `dpi` (96 is
/// 100%). `None` for an empty rectangle. A zero DPI (the query failed) counts as 96.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn work_area_logical_size(rect: (i32, i32, i32, i32), dpi: u32) -> Option<(i32, i32)> {
    let (w, h) = (rect.2.saturating_sub(rect.0), rect.3.saturating_sub(rect.1));
    if w <= 0 || h <= 0 {
        return None;
    }
    let dpi = if dpi == 0 { 96 } else { dpi };
    let scale = |v: i32| i32::try_from(i64::from(v) * 96 / i64::from(dpi)).ok();
    Some((scale(w)?, scale(h)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_area_excludes_the_taskbar_and_is_logical() {
        // 1080p with a 40 px taskbar at the bottom, 100%.
        assert_eq!(work_area_logical_size((0, 0, 1920, 1040), 96), Some((1920, 1040)));
        // 150%: 1920x1080 physical is 1280x720 logical; the 60 px taskbar is 40 logical.
        assert_eq!(work_area_logical_size((0, 0, 1920, 1020), 144), Some((1280, 680)));
        // A taskbar on the left.
        assert_eq!(work_area_logical_size((48, 0, 1920, 1080), 96), Some((1872, 1080)));
        assert_eq!(work_area_logical_size((0, 0, 0, 0), 96), None);
        assert_eq!(work_area_logical_size((0, 0, 1000, 500), 0), Some((1000, 500)));
    }
}
