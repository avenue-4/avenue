//! Static singleton (`Get()`) for the `Tools` COM director, which provides the realtime debug display and overlay window.
//! It is registered only when the `kShowFps` preference is true. Otherwise no `Tools` class ID is registered and the realtime debug display service does not exist.
//! The constructor registers the overlay window and realtime debug display classes. The test service window is unused and not implemented here.
//! `OnStart` registers the director with the framework, creates the realtime debug display through COM (CLSID 68461233, IID 679458455) and adds it as a system service.
//! `PreFrameWorkInit` does nothing.
//! `PostAppInit` runs the `RunMiscTests()` hook, which is empty, and installs the spy hot key when the `Spy` option is present.
//! Framework objects are boxed `Object` values. Here the two `Tools` classes are returned as concrete Rust types through [`ToolsCOMDirector::create_instance`].

use std::sync::Arc;

use crate::debug_display::WinDebugDisplay;
use crate::ids::*;
use crate::options::OptionSource;
use crate::rtd::RealtimeDebugDisplay;

/// What `GetClassObject` can make.
pub enum ToolsClass {
    RealtimeDebugDisplay(RealtimeDebugDisplay),
    /// The UI-independent part of `DebugDisplayWindow`; `Window` must wrap it.
    WinDebugDisplay(WinDebugDisplay),
}

/// Result of `PostAppInit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostAppInitActions {
    /// `ToolsInstallWinSpyHotKey()` must run (needs `Window`; see [`crate::spy`]).
    pub install_spy_hotkey: bool,
}

#[derive(Debug, Default)]
pub struct ToolsCOMDirector {
    started: bool,
}

impl ToolsCOMDirector {
    pub const fn new() -> Self {
        Self { started: false }
    }

    /// `GetDirectorID()`.
    pub const fn director_id(&self) -> u32 {
        DIRECTOR_ID
    }

    /// The director is added only when the `kShowFps` preference is true, and defaults to false when the preference is unset.
    pub fn should_load(show_fps: bool) -> bool {
        show_fps
    }

    /// CLSIDs the constructor registers, in `AddCls` order.
    pub const fn registered_clsids() -> [u32; 3] {
        [CLSID_WIN_TEST_SERVICE, CLSID_REALTIME_DEBUG_DISPLAY, CLSID_WIN_DEBUG_DISPLAY]
    }

    /// `GetClassObject(clsid, ...)`. The test-service window is registered in
    /// the original but never used anywhere; it is not ported, so its CLSID
    /// gives `None` like an unknown one.
    pub fn create_instance(&self, clsid: u32) -> Option<ToolsClass> {
        match clsid {
            CLSID_REALTIME_DEBUG_DISPLAY => Some(ToolsClass::RealtimeDebugDisplay(RealtimeDebugDisplay::new())),
            CLSID_WIN_DEBUG_DISPLAY => Some(ToolsClass::WinDebugDisplay(WinDebugDisplay::new())),
            _ => None,
        }
    }

    /// `OnStart(COM*)`: the realtime debug display to add as a system
    /// service (service ID [`SID_REALTIME_DEBUG_DISPLAY`]).
    pub fn on_start(&mut self) -> Arc<RealtimeDebugDisplay> {
        self.started = true;
        Arc::new(RealtimeDebugDisplay::new())
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    /// `PreFrameWorkInit()`.
    pub fn pre_frame_work_init(&self) -> bool {
        true
    }

    /// `PostAppInit()`. `RunMiscTests()` is an empty function in the binary.
    pub fn post_app_init(&self, options: &dyn OptionSource) -> PostAppInitActions {
        PostAppInitActions { install_spy_hotkey: options.option_present(OPTION_GZSPY) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn director_basics() {
        let mut d = ToolsCOMDirector::new();
        assert_eq!(d.director_id(), 1549045916);
        assert!(!ToolsCOMDirector::should_load(false));
        assert!(ToolsCOMDirector::should_load(true));
        assert!(matches!(d.create_instance(CLSID_REALTIME_DEBUG_DISPLAY), Some(ToolsClass::RealtimeDebugDisplay(_))));
        assert!(matches!(d.create_instance(CLSID_WIN_DEBUG_DISPLAY), Some(ToolsClass::WinDebugDisplay(_))));
        assert!(d.create_instance(CLSID_WIN_TEST_SERVICE).is_none());
        let rtd = d.on_start();
        assert!(d.is_started());
        assert!(!rtd.is_visible());
    }

    #[test]
    fn spy_hotkey_only_with_option() {
        let d = ToolsCOMDirector::new();
        let none = |_: &str| None::<String>;
        assert!(!d.post_app_init(&none).install_spy_hotkey);
        let cmd = framework::cmdline::CmdLine::new(vec!["sc4".into(), "-GZSpy".into()]);
        assert!(d.post_app_init(&cmd).install_spy_hotkey);
    }
}
