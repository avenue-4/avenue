//! This exists only in Avenue (platform plumbing, docs/ARCHITECTURE.md "Where 1:1 applies"): what
//! the app asks of the operating system below the game's interfaces (the display modes, the video
//! memory, the modal alert, the CPU speed key, the user name of the system info), behind one small
//! interface with one file per OS:
//!
//! - `macos.rs`: what the Mac build calls (Core Graphics, IOKit, CFUserNotification,
//!   sysctl), unchanged;
//! - `other.rs`: Linux, Windows and the rest, through portable crates (winit's modes, handed in
//!   by the front end; native-dialog) and `framework::os`.
//!
//! `#[cfg(target_os = ...)]` sits here only. The game-facing code (MacDisplay's selection in
//! `mac_display_modes` / `mac_display`, the message box call and the system info in `platform`)
//! is the same on every OS. The OS queries the framework also makes (memory, host name,
//! directories) are `framework::os`.

use crate::mac_display::PciDisplayInfo;
use crate::mac_display_modes::CgMode;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
use other as imp;
#[cfg(not(target_os = "macos"))]
pub use other::set_main_display_modes;

/// Returns the main display's available modes and its size in points, or None when there are no modes.
pub fn main_display_modes() -> Option<(Vec<CgMode>, (f64, f64))> {
    imp::main_display_modes()
}

/// Reads the PCI display information for this machine.
pub fn pci_display_info() -> Option<PciDisplayInfo> {
    imp::pci_display_info()
}

/// Shows a modal alert with `text` (at most 511 bytes), using the error style when `error` is set. Blocks until the alert is dismissed.
pub fn show_alert(text: &[u8], error: bool) {
    imp::show_alert(text, error);
}

/// Reads the maximum CPU frequency from the `hw.cpufrequency_max` system value.
pub fn hw_cpu_frequency_max() -> u64 {
    imp::hw_cpu_frequency_max()
}

/// The user name that the Graphics Rules system info logs.
pub fn config_user_name() -> String {
    imp::config_user_name()
}

/// This exists only in Avenue (platform): raises the process's open-file soft limit so a Plugins
/// tree with hundreds of `.dat` files (each segment keeps its file open) is not cut off by the OS
/// default (256 on macOS). The new soft limit, or None when nothing was changed.
pub fn raise_open_file_limit() -> Option<u64> {
    imp::raise_open_file_limit()
}

/// The size in points of the main display's usable area (without the menu bar and the Dock), or
/// None when it cannot be queried (macOS and Windows implement it; other OSes return None).
pub fn usable_bounds() -> Option<(i32, i32)> {
    imp::usable_bounds()
}
