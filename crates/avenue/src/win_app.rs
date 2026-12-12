//! The game's root window, a child of the window manager's main window. It owns the current screen (splash, region screen or city view) and swaps it.
//! Window ID 0x6104489a.
//! Not ported yet, so these calls are left out and marked: the FPS text registration, the cheat-code manager's target slot, the real-time-string cheat (0xea5edb88) and the time display mini-window's modeless window proc.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, match_msg};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::value_support::{Timer, get_init_flag};
use av_win::win::{WinInterface, Window, base};
use av_win::{Message, WinRef};
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::app::Application;
use crate::app::core::{K_SHOW_FPS, mac_preferences_get_boolean};
use crate::sl;
use crate::ui::splash::SplashScreen;
use framework::cast::*;

/// `SetID` in Init.
pub const WIN_APP_ID: u32 = 0x6104489a;
/// `SetCaption` in Init.
pub const WIN_APP_CAPTION: &str = "WinSC4App";
/// The interface lookup: 0x452294aa (MessageTarget2Interface) -> `self_ref`.
pub const IID_IGZMESSAGETARGET2: u32 = 0x452294aa;
/// The MS2 notification Init subscribes to (the cheat-code entry dialog).
pub const MSG_CHEAT_ENTRY: u32 = <msg::CheatEntry as MessageId>::ID;
/// Message type of the app focus change (`DoMessage`).
pub const MSG_APP_FOCUS: u32 = <msg::AppFocus as MessageId>::ID;
/// Message type of a cheat code (`DoMessage`), with the show-realtime id.
pub const MSG_CHEAT: u32 = <msg::Cheat as MessageId>::ID;
pub const CHEAT_SHOW_REAL_TIME: u32 = 0xea5edb88;

thread_local! {
    /// sReadyToHearMusic (set by CreateRegionScreen).
    static READY_TO_HEAR_MUSIC: Cell<bool> = const { Cell::new(false) };
}

/// sReadyToHearMusic.
pub fn ready_to_hear_music() -> bool {
    READY_TO_HEAR_MUSIC.with(std::cell::Cell::get)
}
pub fn set_ready_to_hear_music(v: bool) {
    READY_TO_HEAR_MUSIC.with(|c| c.set(v));
}

pub struct WinApp {
    pub win: Window,
    /// The `Rc` of this object, held as a weak reference.
    pub self_ref: RefCell<Weak<WinApp>>,
    /// The app (ctor argument).
    pub app: Weak<Application>,
    /// The graphic system, `AddRef`'d in Init, and its second interface face.
    pub gs: RefCell<Option<Rc<dyn av_win::draw::GraphicSystemInterface>>>,
    pub gs2: RefCell<Option<Rc<dyn av_iface::GraphicSystem2Interface>>>,
    /// The current screen.
    pub current_screen: RefCell<Option<WinRef>>,
    /// The city view (View3DWin), cleared by `DestroyCurrentScreen`.
    pub view3d: RefCell<Option<Rc<crate::view3_d_win::View3DWin>>>,
    /// The realtime debug display, `RDD()` when kShowFps.
    pub rdd: RefCell<Option<Rc<dyn av_iface::sl::RealtimeDebugDisplay>>>,
    /// The key accelerator built from the resource
    /// {0xa2e3d533, 0x6a231eaa, 0x6a9362f1} (Init).
    pub key_accelerator: RefCell<Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>>>,
    /// The frame timer (units 3), the frame rate (ctor 1.0f), the FPS text.
    pub frame_timer: Timer,
    pub frame_rate: Cell<f32>,
    pub fps_text: RefCell<String>,
    /// Eight u32 set to 1000000 by the ctor.
    pub frame_times: [Cell<u32>; 8],
    /// The frame count.
    pub frame_count: Cell<i32>,
    /// Set to 0 by the ctor.
    pub object_208: Cell<u32>,
    /// This exists only in Avenue: the current screen is the region screen, whose opening the mods heard.
    region_screen_up: Cell<bool>,
}

impl WinApp {
    /// Constructs the window for the given application.
    pub fn new(app: &Rc<Application>) -> Rc<WinApp> {
        let me = av_win::win::finish_new(WinApp {
            win: Window::new(),
            self_ref: RefCell::new(Weak::new()),
            app: Rc::downgrade(app),
            gs: RefCell::new(None),
            gs2: RefCell::new(None),
            current_screen: RefCell::new(None),
            view3d: RefCell::new(None),
            rdd: RefCell::new(None),
            key_accelerator: RefCell::new(None),
            frame_timer: Timer::new(3),
            frame_rate: Cell::new(1.0),
            fps_text: RefCell::new(String::new()),
            frame_times: std::array::from_fn(|_| Cell::new(1_000_000)),
            frame_count: Cell::new(0),
            object_208: Cell::new(0),
            region_screen_up: Cell::new(false),
        });
        *me.self_ref.borrow_mut() = Rc::downgrade(&me);
        me
    }

    /// Returns the city view stored in the window, if any.
    pub fn view3d(&self) -> Option<Rc<crate::view3_d_win::View3DWin>> {
        self.view3d.borrow().clone()
    }

    /// Tears down the window: shuts it down, releases the frame-rate string and frame timer, and releases the current screen without clearing the reference.
    /// Nothing extra is released for the u32 set in the constructor, and the memory is owned by the `Rc`.
    pub fn drop_d2(&self) {
        WinInterface::shutdown(self);
        self.fps_text.borrow_mut().clear();
        let s = self.current_screen.borrow_mut().take();
        drop(s);
    }

    fn target(&self) -> Option<TargetRef> {
        let t: TargetRef = self.self_ref.borrow().upgrade()?;
        Some(t)
    }

    /// Replaces `current_screen` with `s` (`ChildAdd`, `ShowWindow`, `SetFocusTo`).
    fn install_screen(&self, s: &WinRef) {
        *self.current_screen.borrow_mut() = Some(s.clone());
        self.child_add(s);
        s.show_window();
        if let Some(m) = self.win.wm() {
            m.set_focus(Some(s));
        }
    }

    pub fn create_splash_screen(&self) -> bool {
        if self.current_screen.borrow().is_some() {
            return false;
        }
        let s: WinRef = SplashScreen::new();
        self.install_screen(&s);
        true
    }
    /// Creates the region screen and marks the game as ready to hear music.
    pub fn create_region_screen(&self) -> bool {
        if self.current_screen.borrow().is_some() {
            return false;
        }
        let s: WinRef = av_ui::win_region_screen::WinRegionScreen::new();
        self.install_region_screen(&s);
        true
    }
    /// Makes `s` the current screen as the region screen: the game is ready to hear music, and the mods hear that the
    /// region opened.
    fn install_region_screen(&self, s: &WinRef) {
        self.install_screen(s);
        set_ready_to_hear_music(true);
        sound::radio::itunes::set_ready_to_hear_music(true);
        // The region station switch comes only from the radio-station message (data 1) that the region screen posts while it initialises; the audio event handler listens to it. Switching here too would reshuffle the station's cycle a second time.
        self.region_screen_up.set(true);
        av_mods::site::region_opened();
    }
    /// Creates the city view and makes it the current screen: it is added as a child, shown and given focus.
    /// Returns false if a screen already exists.
    pub fn create_city_screen(&self) -> bool {
        if self.current_screen.borrow().is_some() {
            return false;
        }
        let v = crate::view3_d_win::View3DWin::new();
        *self.view3d.borrow_mut() = Some(v.clone());
        let s: WinRef = v;
        self.install_screen(&s);
        true
    }
    pub fn destroy_current_screen(&self) -> bool {
        // The screen going away takes its HUD (overlay, key filters, compositor layer) with it.
        #[cfg(feature = "blitz-ui")]
        crate::ui_bridge::screen_closing();
        let Some(s) = self.current_screen.borrow().clone() else { return false };
        // The mods hear that the region screen closes while it is still up.
        if self.region_screen_up.replace(false) {
            av_mods::site::region_closed();
        }
        self.child_delete(&s);
        *self.current_screen.borrow_mut() = None;
        *self.view3d.borrow_mut() = None;
        true
    }
    /// Only the open-cheat-code-dialog command (0x2a9496c9, bound to Ctrl+X in the key config) does anything: it creates the cheat code entry dialog, runs it modally through the window manager and then destroys it.
    /// Always returns 0.
    pub fn process_command(&self, id: u32) -> i32 {
        if id != MSG_CHEAT_ENTRY {
            return 0;
        }
        let dlg: WinRef = av_ui::win_cheat_code_entry::CheatCodeEntryDialog::new();
        // The window manager is always present in the game window, so this reads it unchecked.
        let wm = self.get_window_manager().expect("cGZWin +0x8 (WM) null");
        wm.do_modal_win(&dlg);
        wm.destroy_window(&dlg);
        0
    }
    /// Returns the current frame rate.
    pub fn get_frame_rate(&self) -> f32 {
        self.frame_rate.get()
    }
    /// Returns the current frame count.
    pub fn get_frame_count(&self) -> i32 {
        self.frame_count.get()
    }
}

impl WinInterface for WinApp {
    av_win::impl_win_plumbing!(win);
    /// Interface queries are handled by the window itself; `AddRef` and Release are forwarded to the underlying window via `impl_win_plumbing`.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZMESSAGETARGET2 || base::query_interface(iid)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            MSG_APP_FOCUS => {
                if let Some(app) = self.app.upgrade() {
                    app.gain_lose_focus(m.p1 != 0);
                }
                if let Some(ms2) = sl::ms2() {
                    ms2.send(&msg::AppFocus { active: m.p1 });
                }
                base::do_message(self, m)
            }
            // DoModelessWin of the realtime display: not ported.
            MSG_CHEAT if m.p1.trunc::<u32>() == CHEAT_SHOW_REAL_TIME => true,
            // The key post-pass envelope (27) of a key down/up (p2 5/6): the accelerator in
            // `key_accelerator` (`TestForAccelerator` with the inner message's key and modifiers)
            // gives the command, which goes to the command server's `ExecuteCommand` (two null
            // sets); its MS2 message comes back to `DoMessage(Message2*)` for
            // OpenCheatCodeDialog. No command: false.
            av_win::message::msg::KEY_FILTER_POST if (m.p2.trunc::<u32>()).wrapping_sub(5) <= 1 => {
                let is_down = m.p2.trunc::<u32>() == 5;
                let inner = m.envelope_inner().expect("envelope 27 without the message");
                let (key, mods) = {
                    let i = inner.borrow();
                    (i.p1.trunc::<u32>(), i.p2.trunc::<u32>())
                };
                // The accelerator is always set by Init unless KEYCFG 0x6a9362f1 is missing, in
                // which case this returns "not handled" instead of failing.
                let Some(acc) = self.key_accelerator.borrow().clone() else { return false };
                let Some(cmd) = acc.test_for_accelerator_key_cmd(key, mods, is_down) else { return false };
                ctx().command_server().execute_command_id(cmd);
                true
            }
            _ => base::do_message(self, m),
        }
    }
    fn init(&self) -> bool {
        if get_init_flag(self) {
            return true;
        }
        base::init(self);
        self.set_caption(WIN_APP_CAPTION);
        self.set_id(WIN_APP_ID);
        self.set_flag(0x800, false);
        if let Some(main) = self.get_main_window() {
            self.set_area(0, 0, main.get_w(), main.get_h());
        }
        // Loads the key configuration 0x6a9362f1 into a new accelerator table held by the window.
        if let Some(acc) = crate::com::classes_misc::load_key_accelerator(0x6a93_62f1) {
            *self.key_accelerator.borrow_mut() = Some(acc);
        }
        if mac_preferences_get_boolean(K_SHOW_FPS, false) {
            *self.rdd.borrow_mut() = sl::with(|g| g.rdd.clone());
        }
        self.frame_timer.start();
        self.create_splash_screen();
        *self.gs.borrow_mut() = sl::gs();
        *self.gs2.borrow_mut() = sl::with(|g| g.gs2.clone());
        if let (Some(ms2), Some(t)) = (sl::ms2(), self.target()) {
            ms2.subscribe::<msg::CheatEntry>(&t);
        }
        true
    }
    fn shutdown(&self) -> bool {
        *self.key_accelerator.borrow_mut() = None;
        if let (Some(ms2), Some(t)) = (sl::ms2(), self.target()) {
            ms2.unsubscribe::<msg::CheatEntry>(&t);
        }
        *self.view3d.borrow_mut() = None;
        *self.gs.borrow_mut() = None;
        *self.gs2.borrow_mut() = None;
        *self.rdd.borrow_mut() = None;
        base::shutdown(self)
    }
    fn on_paint(&self) -> bool {
        self.frame_count.set(self.frame_count.get() + 1);
        self.frame_rate.set(1_000_000.0f32 / self.frame_timer.get_elapsed_time().to_f32_lossy());
        self.frame_timer.restart();
        // This exists only in Avenue, for mods: the region jobs' turn (pack, publish, and on the region screen the
        // delivery no tick does). Returns at once with no mod loaded.
        crate::region_job::pump_frame();
        if !mac_preferences_get_boolean(K_SHOW_FPS, false) {
            return true;
        }
        let r = self.frame_rate.get();
        *self.fps_text.borrow_mut() =
            if r < 1.0 { "We'll be right back...".to_string() } else { format!("FPS: {r:4.1}") };
        true
    }
    /// Only in Avenue (live play, the redraw skip): the paint above only counts frames and keeps the FPS text, so it
    /// writes nothing on the screen and its plot is no write over the screens it holds.
    fn paint_screen_areas(&self, _out: &mut Vec<framework::math::Rect>) -> bool {
        true
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let _ = (key, flags);
        false
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        let _ = (key, flags);
        false
    }
    /// Always returns true.
    fn on_command(&self, code: u32, control_id: u64) -> bool {
        let _ = (code, control_id);
        true
    }
}

/// Implements the message target interface's message handler.
impl MessageTarget2Interface for WinApp {
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::CheatEntry(_) => {
                self.process_command(MSG_CHEAT_ENTRY);
            }
            _ => {}
        });
        true
    }
}

#[cfg(test)]
mod tests;

/// cWinApp as the crates below call it through `SL::spWinApp`.
impl av_iface::WinAppInterface for WinApp {
    fn get_frame_rate(&self) -> f32 {
        WinApp::get_frame_rate(self)
    }
    fn get_frame_count(&self) -> i32 {
        WinApp::get_frame_count(self)
    }
    /// Returns the city view as its view interface.
    fn view_3d(&self) -> Option<Rc<dyn av_iface::View3DWinInterface>> {
        self.view3d().map(|v| v as Rc<dyn av_iface::View3DWinInterface>)
    }
    fn create_region_screen(&self) -> bool {
        WinApp::create_region_screen(self)
    }
    fn destroy_current_screen(&self) -> bool {
        WinApp::destroy_current_screen(self)
    }
}
