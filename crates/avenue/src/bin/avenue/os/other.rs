//! Linux, Windows and the other non-Apple targets: the display modes from winit; no App Nap;
//! no intro movie player; text input switched by winit alone.

use std::path::Path;
use std::sync::Arc;

use avenue::intro_movie::{MoviePlayer, ScaleMode};
use framework::cast::*;
use winit::window::Window;

/// The monitor's video modes and size from winit, handed to avenue::os before the game thread
/// reads the display lists (platform display enumeration).
pub fn seed_display_modes(window: &Window) {
    if let Some(m) = window.current_monitor().or_else(|| window.primary_monitor()) {
        let sz = m.size();
        // The modes and the size are physical pixels; the game's desktop is logical.
        let scale = window.scale_factor();
        let logical =
            ((f64::from(sz.width) / scale).trunc_sat::<u32>(), (f64::from(sz.height) / scale).trunc_sat::<u32>());
        let modes = avenue::canvas_mode::logical_display_modes(
            m.video_modes().map(|v| (v.size().width, v.size().height, v.bit_depth())),
            logical,
            scale,
        );
        avenue::os::set_main_display_modes(modes, logical);
    }
}

/// App Nap exists only on macOS; nothing throttles a background process here.
pub fn disable_app_nap() {}

/// Nothing outside the window shows the program's icon here but what the window carries ([`window_icon`]); the
/// Windows executable's own icon is a resource (`build.rs`).
pub fn set_app_icon() {}

/// The AV4 icon (`avenue::platform::app_icon`) as winit's window icon: the title bar, the taskbar and Alt+Tab on
/// Windows, the window manager's icon on X11.
pub fn window_icon() -> Option<winit::window::Icon> {
    let icon = avenue::platform::app_icon::rgba()?;
    winit::window::Icon::from_rgba(icon.rgba, icon.width, icon.height).ok()
}

/// winit's `set_ime_allowed` is the whole text input switch here: no system badge follows a window's text input.
pub fn set_text_input(_window: &Window, _on: bool) {}

/// The intro movies are not played on this platform: there is no portable player,
/// so the sequence is skipped. [`IntroPlayer::new`] returns None and the front end goes
/// straight to the game, as it does with the intro turned off.
pub enum IntroPlayer {}

impl IntroPlayer {
    pub fn new(_window: &Window) -> Option<Self> {
        None
    }

    /// The movie layer on the window's bounds (macOS); never reached here.
    pub fn fit(&self) {
        match *self {}
    }
}

/// Never constructed (an empty enum): the methods cannot be reached.
impl MoviePlayer for IntroPlayer {
    fn open(&mut self, _path: &Path, _mode: ScaleMode) -> bool {
        match *self {}
    }
    fn is_open(&self) -> bool {
        match *self {}
    }
    fn play(&mut self) {
        match *self {}
    }
    fn started(&self) -> bool {
        match *self {}
    }
    fn is_playing(&self) -> bool {
        match *self {}
    }
    fn close(&mut self) {
        match *self {}
    }
}

/// Winit's own exclusive full screen is the whole display here: the display is never captured by hand.
pub const EXCLUSIVE_DISPLAY_SUPPORTED: bool = false;

/// No display capture here ([`EXCLUSIVE_DISPLAY_SUPPORTED`]); main.rs uses winit's `Fullscreen::Exclusive`.
pub struct ExclusiveDisplay;

impl ExclusiveDisplay {
    /// Never captures: `None`, and the caller keeps winit's exclusive full screen.
    pub fn enter(_window: &Arc<Window>) -> Option<Self> {
        None
    }

    /// The captured mode (never reached: [`ExclusiveDisplay::enter`] makes none).
    pub fn mode(&self) -> (u32, u32, f64) {
        (0, 0, 0.0)
    }
}

/// No display is ever captured here.
pub fn exclusive_mode() -> Option<(u32, u32, f64)> {
    None
}
