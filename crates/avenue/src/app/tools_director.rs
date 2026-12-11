//! The director is added under the framework's root director when the show-FPS option is set.
//! The UI-independent parts (IDs, the classes, the option test in `PostAppInit`) live in the `tools` crate as [`tools::ToolsCOMDirector`]. This module holds the base class table the constructor fills, the singleton `get()` and `on_start`.
//! Structure: the debug display window is a `Window` window, so its class is registered in `Window`'s class registry (`av_win::com::add_cls`), where this port creates windows by CLSID.
//! Not registered: the test service window class (CLSID 0x440df2a6). Nothing asks COM for that CLSID, and `GetClassObject` returns no object for it, as for an unknown CLSID.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use framework::Object;
use framework::class_registry::COMDllDirector;
use framework::cmdline::CmdLine;
use framework::object::IID_OBJECT;
use tools::ids::{
    CLSID_REALTIME_DEBUG_DISPLAY, CLSID_WIN_DEBUG_DISPLAY, IID_REALTIME_DEBUG_DISPLAY, IID_SYSTEM_SERVICE,
};
use tools::rtd::RealtimeDebugDisplay;

use crate::com::ComService;

/// The IIDs answered by the realtime debug display's query-interface: its own interface, the system-service interface and the unknown interface.
const RTD_IIDS: &[u32] = &[IID_REALTIME_DEBUG_DISPLAY, IID_SYSTEM_SERVICE, IID_OBJECT];

/// `COM_CreateRealtimeDebugDisplay()`: `new RealtimeDebugDisplay` (SystemService
/// 0x8414a2c2, priority 4000000), the class object `AddSystemService` takes.
fn create_realtime_debug_display() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(ComService::new("cGZRealtimeDebugDisplay", RTD_IIDS, || {
        Rc::new(RefCell::new(RealtimeDebugDisplay::new())) as av_base::ServiceRef
    }))))
}

/// `COM_CreateWinDebugDisplay()`: `new DebugDisplayWindow` (`Window`'s registry, module notes).
// Registered as a class factory callback, whose signature returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn create_win_debug_display() -> Option<av_win::com::WinObject> {
    Some(av_win::com::WinObject::Win(av_win::tools_host::DebugDisplayWindow::new() as av_win::WinRef))
}

/// Constructs the director: runs the base initialisation, then registers the realtime debug display and win debug display classes.
/// The test service window is not registered (see the note above).
pub fn new_tools_com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_class(CLSID_REALTIME_DEBUG_DISPLAY, create_realtime_debug_display);
    av_win::com::add_cls(CLSID_WIN_DEBUG_DISPLAY, create_win_debug_display);
    d
}

thread_local! {
    /// The singleton director, created on first access by `get()`.
    static DIRECTOR: OnceCell<Rc<COMDllDirector>> = const { OnceCell::new() };
}

/// Returns the shared director, constructing it on the first call.
pub fn get() -> Rc<COMDllDirector> {
    DIRECTOR.with(|g| g.get_or_init(|| Rc::new(new_tools_com_director())).clone())
}

/// The FrameWorkHooks face (this+8) `OnStart` adds to the framework.
struct ToolsHooks {
    tools: tools::ToolsCOMDirector,
    framework: std::rc::Weak<av_base::Framework>,
}

impl av_base::FrameWorkHooks for ToolsHooks {
    /// Returns true and does nothing else.
    fn pre_framework_init(&self) {
        self.tools.pre_frame_work_init();
    }
    fn post_app_init(&self) {
        let args = self.framework.upgrade().map(|fw| fw.command_line()).unwrap_or_default();
        post_app_init(&self.tools, &CmdLine::new(args));
    }
}

/// Runs the (currently empty) misc tests, then checks the framework's command line for the `Spy` switch and installs the spy hot key if it is present.
/// Returns whether the hot key was installed, rather than always returning true.
fn post_app_init(tools: &tools::ToolsCOMDirector, cmd: &dyn tools::options::OptionSource) -> bool {
    let install = tools.post_app_init(cmd).install_spy_hotkey;
    if install {
        install_win_spy_hot_key();
    }
    install
}

/// Registers the win-spy key filter with the window manager so the spy can be opened by a hot key. Only reached when the show-FPS option and `-Spy` are both set.
/// The filter is [`crate::win_spy`]'s hot-key filter. Without a window manager nothing is registered.
pub fn install_win_spy_hot_key() {
    if let Some(wm) = av_win::services::wm() {
        wm.register_key_filter(crate::win_spy::WinSpyHotKeyFilter::new());
    }
}

/// Called on start: hooks the director into the framework, then looks up the class object for CLSID 0x0414a2b1 with IID 0x287fb697. If an object exists, it is registered as a system service and the local reference is released.
/// Always returns true.
pub fn on_start(fw: &Rc<av_base::Framework>) -> bool {
    fw.add_hook(Rc::new(ToolsHooks { tools: tools::ToolsCOMDirector::new(), framework: Rc::downgrade(fw) }));
    let obj = fw.com_ref().get_class_object_rc(CLSID_REALTIME_DEBUG_DISPLAY, IID_SYSTEM_SERVICE);
    let Some(obj) = obj else { return true };
    if let Some(s) = crate::com::com_service(&obj).and_then(|c| c.take_service()) {
        fw.add_system_service(s);
    }
    true
}

#[cfg(test)]
mod tests;
