//! This exists only in Avenue: what the headless test kernel switches on around the real boot so
//! nothing waits for a person. The pieces: the null GPU (`graphic::wgpu_driver::NullDriver`),
//! the hang watchdogs (`av_win::headless`), and here the app-side switches.

use crate::app::Application;

/// Before `Framework::s_init`: no OS alerts, no audio device.
pub fn before_init() {
    crate::platform::set_os_alerts_suppressed(true);
    crate::platform::set_audio_output_muted(true);
}

/// Disables popup modal dialogs on the app, which is the same effect as the game's `SetPopupModalDialogsEnabled` cheat. Once the app is running, this sets the popup-dialog flag and returns the value now in effect, which is `false`.
pub fn disable_popups(app: &Application) -> bool {
    app.set_popup_dialogs_enabled(false);
    av_lib::command_support::set_popup_modal_dialogs_enabled(false);
    app.get_popup_dialogs_enabled()
}

#[cfg(test)]
mod tests {
    #[test]
    fn popups_off() {
        let app = crate::app::Application::new("SimCity 4");
        assert!(app.get_popup_dialogs_enabled(), "core.rs: on by default");
        assert!(!super::disable_popups(&app));
    }
}
