//! This module exists only in Avenue, for platform plumbing: what the front end asks of the
//! operating system, one file per OS behind one small interface; the cfg attributes for `target_os`
//! sit here only.
//!
//! - `seed_display_modes(&Window)`: hands the monitor's modes to `avenue::os` where the OS has no
//!   Core Graphics (macOS reads them itself).
//! - `disable_app_nap()`: the `AVENUE_BACKGROUND` App Nap switch (macOS only).
//! - `IntroPlayer`: the intro movies' player on the game window (`new` gives None where there is no
//!   player).
//! - `set_app_icon()`: the running program's icon where the OS shows it outside the window (macOS: the Dock and
//!   the app switcher, through `NSApplication`).
//! - `window_icon()`: the icon winit puts on the window (title bar, taskbar, Alt+Tab); None where winit has no
//!   window icon (macOS).
//! - `set_text_input(&Window, bool)`: what the OS needs besides winit's `set_ime_allowed` for the window to take
//!   text input only while a text box has the keyboard (macOS: no text input context, so no Caps Lock badge).
//! - `ExclusiveDisplay`: the exclusive full screen's display capture where winit's own does not cover the whole
//!   display (macOS: the notch band), with `EXCLUSIVE_DISPLAY_SUPPORTED` and `exclusive_mode()` (the captured mode).

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{
    EXCLUSIVE_DISPLAY_SUPPORTED, ExclusiveDisplay, IntroPlayer, disable_app_nap, exclusive_mode, seed_display_modes,
    set_app_icon, set_text_input, window_icon,
};

#[cfg(not(target_os = "macos"))]
mod other;
#[cfg(not(target_os = "macos"))]
pub use other::{
    EXCLUSIVE_DISPLAY_SUPPORTED, ExclusiveDisplay, IntroPlayer, disable_app_nap, exclusive_mode, seed_display_modes,
    set_app_icon, set_text_input, window_icon,
};
