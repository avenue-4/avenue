//! The services the command system's support objects look up through the framework and global handles, wired to the app's services.
//! The window command support looks up the window manager, canvas, command server, graphic system, message server, window-from-script factory and game delay service. It is created during post-framework init.
//! The misc command support is created during post-framework init and shut down before framework shutdown.
//! In this port these services are reached through the av_lib `Command*` traits. The adapters below translate them to av_win's windows (`WinRef`).

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::command_support::{
    CommandCanvas, CommandGraphicSystem, CommandGrid, CommandListBox, CommandLuaScriptServer, CommandServerReg,
    CommandSupportFramework, CommandTimer, CommandWin, CommandWinFace, CommandWinMgr, IID_GZ_WIN_GRID, IID_IGZ_WIN_BTN,
    IID_IGZ_WIN_LIST_BOX, Message, WinCommandSystemSupport,
};
use av_iface::PersistResourceKey;
use av_win::WinRef;
use framework::EngineString;
use framework::message2::MessageServer2Interface;
use script::lua::script_server::LuaScriptServer;

use crate::ids::IID_IGZCANVAS;
use crate::twenty_four_hour_clock::Timer;

/// `GetFramework()` as MiscCommandSystemSupport sees it: each method is one
/// `GetSystemService` (or global read) made at the point the original makes it.
pub(crate) struct MiscCommandFramework;

/// The window manager handle, used to check whether a modal dialog is open and to flush queued input messages.
struct WmUtil(Rc<av_win::mgr::WindowManager>);
impl av_lib::utility::WinMgrUtil for WmUtil {
    fn flush_input_message_queue(&self) {
        self.0.flush_input_message_queue();
    }
    fn is_modal(&self) -> bool {
        self.0.is_modal()
    }
}

/// Implements `CityLock` for the city service, answering `ui_get_lock_count` from the city
/// interface.
struct CityUtil(Rc<dyn av_iface::CityInterface>);
impl av_lib::utility::CityLock for CityUtil {
    fn ui_get_lock_count(&self) -> i32 {
        av_lib::utility::CityLock::ui_get_lock_count(&*self.0)
    }
}

/// Implements `AppUtil` for the application service. The popup dialog setting is the 24-hour
/// clock's `HiddenPause`.
struct AppUtilRef(Rc<dyn av_iface::ApplicationInterface>);
impl av_lib::utility::AppUtil for AppUtilRef {
    fn get_popup_dialogs_enabled(&self) -> bool {
        av_lib::utility::AppUtil::get_popup_dialogs_enabled(&*self.0)
    }
    fn hidden_pause_clock(&self, pause: bool) {
        av_lib::utility::AppUtil::hidden_pause_clock(&*self.0, pause);
    }
}

/// The Lua script server face, which wraps a `RefCell<LuaScriptServer>`. Services.rs registers it
/// under the IDs 0x4bd10133 and 0x4bd10129.
/// The four operations that message dispatch invokes.
///
/// Unlike the original game, the server lives in a `RefCell` that `OnTick` borrows while it resumes
/// a script, and the commands a running script sends arrive here inside that borrow.
/// `GetCurrentRunningScriptID` and `SetScriptAutoYieldEnabled` go through the script crate's
/// running-script accessors, which give the same answer for the running script.
/// Unlike the original game, `RunScriptString` and `RunScriptFile`, which would start a script from
/// inside another one, answer -1 instead of panicking on the second borrow. The script execution
/// status stays 2.
struct LuaServerFace(Rc<RefCell<LuaScriptServer>>);

impl CommandLuaScriptServer for LuaServerFace {
    fn run_script_string(&self, script: &EngineString, name: &EngineString, args: &EngineString) -> i32 {
        match self.0.try_borrow_mut() {
            Ok(mut s) => s.run_script_string(script.as_str().as_bytes(), name.as_str(), args.as_str()),
            Err(_) => -1,
        }
    }
    fn run_script_file(&self, path: &EngineString, args: &EngineString) -> i32 {
        match self.0.try_borrow_mut() {
            Ok(mut s) => s.run_script_file(path.as_str(), args.as_str()),
            Err(_) => -1,
        }
    }
    fn get_current_running_script_id(&self) -> i32 {
        match self.0.try_borrow() {
            Ok(s) => s.current_running_script_id(),
            Err(_) => script::lua::script_server::running_script_id(),
        }
    }
    fn set_script_auto_yield_enabled(&self, id: i32, enabled: bool) {
        match self.0.try_borrow_mut() {
            Ok(mut s) => {
                s.set_script_auto_yield_enabled(id, enabled);
            }
            Err(_) => {
                script::lua::script_server::set_running_script_auto_yield(id, enabled);
            }
        }
    }
}

impl CommandSupportFramework for MiscCommandFramework {
    /// Only the window command support asks for the window manager; the misc support never does.
    /// No implementation of the command trait is registered, so this returns `None`, the same as a failed service lookup.
    fn get_win_mgr(&self) -> Option<Rc<dyn CommandWinMgr>> {
        None
    }
    /// CanvasInterface (0xa3460deb, 0x66b217a1): WinCommandSystemSupport only; None as above.
    fn get_canvas(&self) -> Option<Rc<dyn CommandCanvas>> {
        None
    }
    /// Looks up the command server service during init. A failed lookup yields `None`.
    fn get_command_server(&self) -> Option<Rc<dyn CommandServerReg>> {
        av_iface::prelude::ctx().try_command_server_service()
    }
    /// GraphicSystem2Interface (0xc416025c, 0xc47b747c): WinCommandSystemSupport only; None.
    fn get_graphic_system2(&self) -> Option<Rc<dyn CommandGraphicSystem>> {
        None
    }
    /// Looks up the message server service, used when registering notifications.
    fn get_message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        av_iface::prelude::ctx().try_ms2_service()
    }
    /// `CreateWindowFromScript`: WinCommandSystemSupport's `WinCreateWindow` only; the Misc
    /// support never calls it. None (no window).
    fn create_window_from_script(
        &self,
        _key: &PersistResourceKey,
        _parent: &Rc<dyn CommandWin>,
        _id: u32,
    ) -> Option<Rc<dyn CommandWin>> {
        None
    }
    /// Sets the framework's debug level. Without a framework, nothing happens; the caller checks for one first.
    fn set_debug_level(&self, level: i32) {
        if let Some(fw) = ctx().try_fw() {
            fw.set_debug_level(level);
        }
    }
    /// Looks up the Lua script server service.
    fn get_lua_script_server(&self) -> Option<Rc<dyn CommandLuaScriptServer>> {
        av_iface::prelude::ctx()
            .try_lua_script_server()
            .map(|s| Rc::new(LuaServerFace(s)) as Rc<dyn CommandLuaScriptServer>)
    }
    /// The utility services are looked up for popup-dialog checks (key state, window manager, city) and for game pause (graphic system, animation tick manager, simulator, app).
    /// The app object is the same as service 102. Looking up a service the call does not use has no effect.
    fn with_utility_services(&self, f: &mut dyn FnMut(&av_lib::utility::UtilityServices<'_>)) {
        let key: &dyn Fn(i32) -> i16 = &av_win::controls::text_edit::get_key_state;
        let wm = av_win::services::wm().map(WmUtil);
        let city = ctx().try_city().map(CityUtil);
        let app = ctx().try_sc4().map(AppUtilRef);
        let gs = super::graphic_system().map(super::GsPause);
        let atm = av_iface::prelude::ctx().try_animation_tick_manager().map(super::AtmPause);
        let sim = av_iface::prelude::ctx().try_simulator_service().map(super::SimPause);
        let svc = av_lib::utility::UtilityServices {
            get_key_state: Some(key),
            wm: wm.as_ref().map(|w| w as &dyn av_lib::utility::WinMgrUtil),
            city: city.as_ref().map(|c| c as &dyn av_lib::utility::CityLock),
            app: app.as_ref().map(|a| a as &dyn av_lib::utility::AppUtil),
            gs: gs.as_ref().map(|g| g as &dyn av_lib::utility::GraphicSystemPause),
            atm: atm.as_ref().map(|a| a as &dyn av_lib::utility::AnimationTickPause),
            sim: sim.as_ref().map(|s| s as &dyn av_lib::utility::SimulatorPause),
            ..Default::default()
        };
        f(&svc);
    }
}

/// Creates the misc command support as a shared handle, adding a reference and initialising it in the same order used during post-framework init.
pub(crate) fn new_misc_command_support() -> Rc<av_lib::command_support::MiscCommandSystemSupport> {
    use av_lib::command_support::CommandSystemSupport;
    let misc = av_lib::command_support::MiscCommandSystemSupport::new(Some(Rc::new(MiscCommandFramework)));
    // The count is the class's own (av_lib: Release runs FinalRelease), not the `Rc`'s.
    misc.add_ref();
    misc
}

/// The service ID under which the canvas is registered.
pub const SID_CANVAS: u32 = graphic::simgl::canvas::SERVICE_GZCANVAS;

/// A av_win window as the av_lib `WinInterface` face.
pub struct CmdWin(pub WinRef);

/// `Some(CmdWin)` around a av_win window.
fn wrap(w: Option<WinRef>) -> Option<Rc<dyn CommandWin>> {
    w.map(|w| Rc::new(CmdWin(w)) as Rc<dyn CommandWin>)
}

/// The av_win window behind a `CommandWin` the adapters made.
fn unwrap(w: &Rc<dyn CommandWin>) -> WinRef {
    w.win().expect("a CommandWin made by avenue's CmdWin")
}

impl CommandWin for CmdWin {
    fn win(&self) -> Option<WinRef> {
        Some(self.0.clone())
    }
    fn get_id(&self) -> u32 {
        self.0.get_id()
    }
    fn get_child_window_from_id_recursive(&self, id: u32) -> Option<Rc<dyn CommandWin>> {
        wrap(self.0.get_child_window_from_id_recursive(id))
    }
    /// The interface lookup for the three IIDs `DoMessage` asks: WinBtnInterface (only `Some` matters),
    /// WinListBoxInterface (`Rc<dyn CommandListBox>`) and WinGrid (`Rc<dyn CommandGrid>`).
    fn query_interface(&self, iid: u32) -> Option<CommandWinFace> {
        match iid {
            IID_IGZ_WIN_BTN => self.0.query_interface(iid).then_some(CommandWinFace::Button),
            IID_IGZ_WIN_LIST_BOX => av_win::controls::list_box::as_list_box(&*self.0)
                .map(|_| CommandWinFace::ListBox(Rc::new(CmdListBox(self.0.clone())))),
            IID_GZ_WIN_GRID => av_win::controls::grid::query_grid(&*self.0)
                .map(|_| CommandWinFace::Grid(Rc::new(CmdGrid(self.0.clone())))),
            _ => None,
        }
    }
    framework::delegate! { to self.0;
        fn get_w(&self) -> i32;
        fn get_h(&self) -> i32;
    }
    /// Moves the window to the given position. The av_win move call returns nothing, so this always reports success (`true`), which the message handler ignores.
    fn win_move_to(&self, x: i32, y: i32) -> bool {
        self.0.win_move_to(x, y);
        true
    }
    framework::delegate! { to self.0;
        fn window_to_screen_coordinates(&self, x: &mut i32, y: &mut i32);
        fn show_window(&self) -> bool;
        fn hide_window(&self) -> bool;
    }
    /// Same note as `WinMoveTo` (`DoMessage` ignores the result).
    fn set_caption(&self, s: &EngineString) -> bool {
        self.0.set_caption(s.to_char());
        true
    }
}

/// WinListBoxInterface of a av_win window (queried again at each call: the face borrows the window).
struct CmdListBox(WinRef);
impl CommandListBox for CmdListBox {
    fn set_selection(&self, index: i32, b: bool) -> bool {
        use av_win::controls::list_box::WinListBoxInterface;
        av_win::controls::list_box::as_list_box(&*self.0).is_some_and(|lb| lb.set_selection(index, b))
    }
}

/// WinGrid of a av_win window.
struct CmdGrid(WinRef);
impl CommandGrid for CmdGrid {
    fn set_selection(&self, a: i32, b: i32) -> bool {
        av_win::controls::grid::query_grid(&*self.0).is_some_and(|g| g.set_selection(a, b))
    }
}

/// `WM()` as WinMgrInterface.
pub struct CmdWinMgr(pub Rc<av_win::WindowManager>);

impl CommandWinMgr for CmdWinMgr {
    fn get_main_window(&self) -> Option<Rc<dyn CommandWin>> {
        wrap(self.0.get_main_window())
    }
    /// Posts the message to the target window. The message carries a type and three data values.
    fn post_message_to_target(&self, win: &Rc<dyn CommandWin>, msg: &Message) -> bool {
        self.0.post_message_to_target5(
            Some(&unwrap(win)),
            msg.msg_type,
            msg.data1.cast_unsigned(),
            msg.data2.cast_unsigned(),
            msg.data3.cast_unsigned(),
        )
    }
    fn destroy_window(&self, win: &Rc<dyn CommandWin>) -> bool {
        self.0.destroy_window(&unwrap(win))
    }
    fn do_modal_win(&self, win: &Rc<dyn CommandWin>) -> i64 {
        i64::from(self.0.do_modal_win(&unwrap(win)))
    }
    /// Shows a message box. Unlike the original game, the av_win version takes text, a caption and a
    /// style; the bool and the last unsigned value of the original's signature are not in that
    /// port.
    fn msg_box(&self, text: &EngineString, title: &EngineString, flags: u32, _b: bool, _x: u32) -> u32 {
        self.0.msg_box(text.to_char(), title.to_char(), flags).cast_unsigned()
    }
}

/// CanvasInterface (LastCursorPositionX/Y).
struct CmdCanvas(Rc<dyn graphic::simgl::graphic_system::CanvasInterface>);
impl CommandCanvas for CmdCanvas {
    framework::delegate! { to self.0;
        fn last_cursor_position_x(&self) -> i32;
        fn last_cursor_position_y(&self) -> i32;
    }
}

/// The graphic system wrapper used to enable cursor emulation.
struct CmdGraphicSystem(Rc<dyn graphic::simgl::graphic_system::GraphicSystem2Interface>);
impl CommandGraphicSystem for CmdGraphicSystem {
    fn enable_cursor_emulation(&self, enable: bool) {
        self.0.enable_cursor_emulation(enable);
    }
}

/// Sleeps for `n` milliseconds. A value of 0 sleeps for 1 nanosecond instead.
fn mac_tools_sleep(n: u32) {
    let d = if n == 0 {
        std::time::Duration::from_nanos(1)
    } else {
        std::time::Duration::from_secs(u64::from(n / 1000))
            + std::time::Duration::from_nanos(u64::from(n % 1000) * 1_000_000)
    };
    std::thread::sleep(d);
}

/// Millisecond timer (unit 4) backed by the platform timer implementation, used for cursor timing.
pub struct CmdTimer(pub Timer);

impl CommandTimer for CmdTimer {
    /// Reports whether the timer is running, i.e. its start time is set (nonzero).
    fn is_timer_running(&self) -> bool {
        self.0.start != 0
    }
    fn start(&mut self) {
        self.0.start();
    }
    fn get_elapsed_time(&self) -> u32 {
        self.0.get_elapsed_time()
    }
    fn restart(&mut self) {
        self.0.restart();
    }
    /// Blocks for `ms` milliseconds. It starts a fresh timer with the same units now (using SDL ticks) and polls it until its elapsed time reaches `ms`, sleeping `ms / 1000` between polls. Units 4 means milliseconds, 3 means milliseconds times 1000, and other units count as 0. `self` is not modified.
    /// It reads the same clock as `self`, so the time waited is the time that cursor movement later reads back from the timer.
    /// In this port the wait runs inside `framework::clock::begin_wait`. On the real clock this changes nothing. On the test kernel's virtual clock, which does not move between reads outside a sim step, each read advances it, so the wait ends deterministically and the timer sees the elapsed time.
    fn delay(&mut self, ms: u32) {
        let _wait = framework::clock::begin_wait();
        let mut t = Timer::new(self.0.units);
        t.start();
        loop {
            if t.get_elapsed_time() >= ms {
                return;
            }
            mac_tools_sleep(ms / 1000);
        }
    }
    fn stop(&mut self) {
        self.0.stop();
    }
}

/// `GetFramework()->GetSystemService` for WinCommandSystemSupport.
pub struct WinCommandFramework;

impl CommandSupportFramework for WinCommandFramework {
    /// GetSystemService(0xa417445e, 0x5a4): `WM()`.
    fn get_win_mgr(&self) -> Option<Rc<dyn CommandWinMgr>> {
        av_win::services::wm().map(|wm| Rc::new(CmdWinMgr(wm)) as Rc<dyn CommandWinMgr>)
    }
    /// GetSystemService(0xa3460deb, 0x66b217a1).
    fn get_canvas(&self) -> Option<Rc<dyn CommandCanvas>> {
        av_iface::prelude::ctx()
            .service_any::<dyn graphic::simgl::graphic_system::CanvasInterface>(SID_CANVAS, IID_IGZCANVAS)
            .map(|c| Rc::new(CmdCanvas(c)) as Rc<dyn CommandCanvas>)
    }
    /// GetSystemService(0xeb903a32, 0xcb90253a).
    fn get_command_server(&self) -> Option<Rc<dyn CommandServerReg>> {
        av_iface::prelude::ctx().try_command_server_service()
    }
    /// GetSystemService(0xc416025c, 0xc47b747c).
    fn get_graphic_system2(&self) -> Option<Rc<dyn CommandGraphicSystem>> {
        graphic::services::graphic_system().map(|g| Rc::new(CmdGraphicSystem(g)) as Rc<dyn CommandGraphicSystem>)
    }
    /// Looks up the message server service, used when registering notifications.
    fn get_message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        av_iface::prelude::ctx().try_ms2_service()
    }
    /// Creates a window from the named script key, under the given parent and id.
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        parent: &Rc<dyn CommandWin>,
        id: u32,
    ) -> Option<Rc<dyn CommandWin>> {
        let key =
            crate::iface::ResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        wrap(crate::sl::create_window_from_script_key(&key, &unwrap(parent), id))
    }
    /// Delays the game by `ms` milliseconds. `flag` is passed through as given.
    fn game_delay(&self, ms: u32, show_window: bool) {
        ::av_lib::utility::game_delay(ms, show_window);
    }
    /// Sets the framework's debug level.
    fn set_debug_level(&self, level: i32) {
        if let Some(fw) = ctx().try_fw() {
            fw.set_debug_level(level);
        }
    }
    /// Only the misc support's message handling uses the Lua script server. The window support gets this framework and never calls it.
    fn get_lua_script_server(&self) -> Option<Rc<dyn CommandLuaScriptServer>> {
        unreachable!("cGZWinCommandSystemSupport never asks for cIGZLuaScriptServer")
    }
    /// Same note: `Utility`'s services are only used by the Misc support.
    fn with_utility_services(&self, _f: &mut dyn FnMut(&::av_lib::utility::UtilityServices<'_>)) {
        unreachable!("cGZWinCommandSystemSupport never uses SC4Utility's services")
    }
}

/// Creates the window command support with the framework and a millisecond timer.
/// The timer's tick base starts at the first tick read. A timer started at tick 0 would look stopped (its start time is 0), so a cursor move with a wait would never see time pass. The tick base is set at launch, before any script can move the cursor.
pub fn new_win_command_system_support() -> Rc<WinCommandSystemSupport> {
    let _ = crate::twenty_four_hour_clock::sdl_get_ticks();
    WinCommandSystemSupport::new(Some(Rc::new(WinCommandFramework)), Box::new(CmdTimer(Timer::new(4))))
}

#[cfg(test)]
mod misc_tests;

#[cfg(test)]
mod win_tests;
