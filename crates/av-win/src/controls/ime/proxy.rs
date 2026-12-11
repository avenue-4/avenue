//! Proxy system service (service id 717509705) that shows the IME composition and candidate list windows. It listens on the message service for the server's START/END messages and creates those windows as children of the main window, or destroys them. It creates them through the COM class registry, falling back to direct construction, and uses fonts acquired once. When the server reports an IME, it joins the framework tick and, every few ticks, asks whether the focus window (or anything answering [`msg_type::QUERY_TEXT_INPUT`]) takes text. When nothing does, composition is turned off.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::system_service::{SystemService, SystemServiceInterface};

use super::candidate_list::{WinIMECandidateList, as_ime_candidate_list};
use super::composition::{WinIMEComposition, as_ime_composition};
use super::server::WinIMEServerInterface;
use super::*;
use crate::draw::FontInterface;
use crate::flags::SORTABLE;
use crate::message::Message;
use crate::mgr::WindowManager;
use crate::rz::{MessageServer, MessageTarget};
use crate::services;
use crate::win::{WinRef, handle_of};
use framework::cast::*;

/// `SetupDefaultFonts`: `WCM()->SystemFont(1754676300)` gives the name.
pub const FONT_DEFAULT: i32 = 0x6896_3C4C;
/// `SetupDefaultFonts`: FontAcquire(name, 0, 18, 0, true) (`movl $0x12,
/// %ecx`): font type 0, size 18, style 0, shared.
pub const DEFAULT_FONT_SIZE: u32 = 18;
/// The "no position" value of the position (ctor and `OnTick`:
/// 0x7FFFFFFF7FFFFFFF).
pub const NO_POSITION: i32 = i32::MAX;
/// The messages Init registers for and Shutdown unregisters, in that order.
pub const REGISTERED_MESSAGES: [u32; 4] = [
    msg_type::START_COMPOSITION,
    msg_type::END_COMPOSITION,
    msg_type::START_CANDIDATE_LIST,
    msg_type::END_CANDIDATE_LIST,
];
/// `OnTick`: the query runs every 4th tick (`testb $0x3, %al`), every 8th
/// while the focus window is the same (`testb $0x7, 0x40(%rbx)`).
pub const QUERY_TICK_MASK: u32 = 3;
pub const SAME_FOCUS_TICK_MASK: u32 = 7;
/// `OnTick`: the query message `{0x0BE10A20, 0, 2, 2}`.
pub const QUERY_P2: u64 = 2;
pub const QUERY_P3: u64 = 2;

/// The `WinIMEProxyInterface` interface: the primary interface of the proxy (after
/// The interface lookup and the reference count; the destructors are also here.
pub trait WinIMEProxyInterface {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn get_composition_win_enabled(&self) -> bool;
    fn set_composition_win_enabled(&self, on: bool);
    /// Returns the composition window: the composition object's window here;
    /// [`as_ime_composition`] gives the interface.
    fn get_composition_win(&self) -> Option<WinRef>;
    fn get_composition_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn set_composition_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn get_candidate_list_win_enabled(&self) -> bool;
    fn set_candidate_list_win_enabled(&self, on: bool);
    /// Returns the candidate list window, which is the candidate list object's
    /// window; [`as_ime_candidate_list`] gives the interface.
    fn get_candidate_list_win(&self) -> Option<WinRef>;
    fn get_candidate_list_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn set_candidate_list_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn do_message(&self, m: &mut Message) -> bool;
    fn on_tick(&self, elapsed: u32) -> bool;
}
framework::interface_id!(dyn WinIMEProxyInterface = crate::controls::ime::IID_IGZWINIMEPROXY);

/// WinIMEProxy.
pub struct WinIMEProxy {
    self_weak: Weak<WinIMEProxy>,
    /// Scalar state (plain `Send + Sync` data).
    st: Cell<ImeState>,
    system_service: RefCell<SystemService>,
    /// Service id copy, stored by the constructor next to the reference count. Nothing in this module reads it.
    service_id_copy: u32,
    message_server: RefCell<Option<Rc<MessageServer>>>,
    /// The IME server.
    ime_server: RefCell<Option<Rc<dyn WinIMEServerInterface>>>,
    window_manager: RefCell<Option<Rc<WindowManager>>>,
    composition_win: RefCell<Option<WinRef>>,
    composition_font: RefCell<Option<Rc<dyn FontInterface>>>,
    candidate_list_win: RefCell<Option<WinRef>>,
    candidate_list_font: RefCell<Option<Rc<dyn FontInterface>>>,
}

fn same_rc<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

/// Plain-data scalar state of the proxy.
#[derive(Clone, Copy)]
struct ImeState {
    initialized: bool,
    tick_count: u32,
    position: (i32, i32),
    skip_query: bool,
    last_focus: u64,
    composition_win_enabled: bool,
    candidate_list_win_enabled: bool,
}

impl Default for ImeState {
    fn default() -> Self {
        ImeState {
            initialized: false,
            tick_count: 0,
            position: (NO_POSITION, NO_POSITION),
            skip_query: false,
            last_focus: 0,
            composition_win_enabled: true,
            candidate_list_win_enabled: true,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ImeState>();
};

impl WinIMEProxy {
    /// Creates the proxy as system service 717509705 with priority -1000000. It starts uninitialised with the tick counter at 0, no services, the position at (0x7FFFFFFF, 0x7FFFFFFF) meaning none, both windows enabled but not created, and no fonts.
    pub fn new() -> Rc<WinIMEProxy> {
        Rc::new_cyclic(|w| WinIMEProxy {
            self_weak: w.clone(),
            st: Cell::new(ImeState::default()),
            system_service: RefCell::new(SystemService::new(SERVICE_IME_PROXY, PRIORITY_IME_PROXY)),
            service_id_copy: SERVICE_IME_PROXY,
            message_server: RefCell::new(None),
            ime_server: RefCell::new(None),
            window_manager: RefCell::new(None),
            composition_win: RefCell::new(None),
            composition_font: RefCell::new(None),
            candidate_list_win: RefCell::new(None),
            candidate_list_font: RefCell::new(None),
        })
    }

    /// Read-modify-write of the `Copy` state; no borrow is held afterwards.
    fn upd(&self, f: impl FnOnce(&mut ImeState)) {
        let mut s = self.st.get();
        f(&mut s);
        self.st.set(s);
    }

    fn me(&self) -> Option<Rc<WinIMEProxy>> {
        self.self_weak.upgrade()
    }

    /// The `MessageTarget` interface (what Init registers).
    pub fn as_target(&self) -> Option<Rc<dyn MessageTarget>> {
        self.me().map(|m| m as Rc<dyn MessageTarget>)
    }

    /// The `TickService` interface (what Init adds to the tick).
    pub fn as_tick_service(&self) -> Option<Rc<dyn TickService>> {
        self.me().map(|m| m as Rc<dyn TickService>)
    }

    /// The system service part: service 717509705, priority
    /// -1000000.
    pub fn service_id(&self) -> u32 {
        self.system_service.borrow().service_id()
    }
    pub fn service_priority(&self) -> i32 {
        self.system_service.borrow().service_priority()
    }
    pub fn service_id_copy(&self) -> u32 {
        self.service_id_copy
    }
    pub fn is_initialized(&self) -> bool {
        self.st.get().initialized
    }
    pub fn tick_count(&self) -> u32 {
        self.st.get().tick_count
    }
    pub fn message_server(&self) -> Option<Rc<MessageServer>> {
        self.message_server.borrow().clone()
    }
    pub fn position(&self) -> (i32, i32) {
        self.st.get().position
    }
    pub fn skip_query(&self) -> bool {
        self.st.get().skip_query
    }
    /// Writes the skip-query flag.
    pub fn set_skip_query(&self, on: bool) {
        self.upd(|s| s.skip_query = on);
    }
    pub fn ime_server(&self) -> Option<Rc<dyn WinIMEServerInterface>> {
        self.ime_server.borrow().clone()
    }
    pub fn window_manager(&self) -> Option<Rc<WindowManager>> {
        self.window_manager.borrow().clone()
    }
    /// The handle of the window, 0 for none.
    pub fn last_focus(&self) -> u64 {
        self.st.get().last_focus
    }

    /// Does nothing when both fonts are already set. Otherwise it takes the name of the system font (empty if there is none) and acquires each missing font by that name with type 0, size 18, style 0, shared.
    pub fn setup_default_fonts(&self) {
        if self.composition_font.borrow().is_some() && self.candidate_list_font.borrow().is_some() {
            return;
        }
        let fs = services::font_sys();
        let wcm = services::wcm();
        let (Some(fs), Some(wcm)) = (fs, wcm) else { return };
        let name = wcm.system_font(FONT_DEFAULT).map(|f| f.get_name()).unwrap_or_default();
        if self.composition_font.borrow().is_none() {
            // The trait's parameters are (name, size, style, code page,
            // flag) by name; positionally the call is the original's
            // (name, 0, 18, 0, true), as `controls::graph` makes it.
            let f = fs.font_acquire(&name, 0, DEFAULT_FONT_SIZE, 0, true);
            *self.composition_font.borrow_mut() = f;
        }
        if self.candidate_list_font.borrow().is_none() {
            let f = fs.font_acquire(&name, 0, DEFAULT_FONT_SIZE, 0, true);
            *self.candidate_list_font.borrow_mut() = f;
        }
    }

    /// Does nothing when composition is disabled or a window already exists. Otherwise it takes the main window from the window manager, gets the composition window from the COM class registry (or constructs it directly), sets up the default fonts, and applies the composition font to the window. It then adds the window as a child of the main window (which initialises it), brings it to the front, and moves it to the queried position if there is one. Flag 0x800 is cleared. Without a window manager or main window, nothing is created or the window is not added.
    pub fn start_composition(&self) {
        if !self.st.get().composition_win_enabled || self.composition_win.borrow().is_some() {
            return;
        }
        let Some(wm) = services::wm() else { return };
        let main = wm.get_main_window();
        let old = self.composition_win.borrow_mut().take();
        drop(old);
        let win = com::get_class_object(CLSID_GZWIN_IME_COMPOSITION, IID_IGZWINIMECOMPOSITION)
            .and_then(|o| o.as_win())
            .unwrap_or_else(|| WinIMEComposition::new() as WinRef);
        *self.composition_win.borrow_mut() = Some(win.clone());
        self.setup_default_fonts();
        let font = self.composition_font.borrow().clone();
        if let Some(c) = as_ime_composition(&*win) {
            // Set the font on the composition window.
            c.set_font(font);
        }
        // The window itself.
        if let Some(main) = main {
            main.child_add(&win);
        }
        win.pull_to_front();
        let (x, y) = self.st.get().position;
        if x != NO_POSITION {
            win.win_move_to(x, y);
        }
        win.set_flag(SORTABLE, false);
    }

    /// If a composition window exists, destroys it through the window manager and releases the reference.
    pub fn end_composition(&self) {
        let Some(cw) = self.composition_win.borrow().clone() else { return };
        // The binary calls DestroyWindow through the service pointer without
        // checking it.
        if let Some(wm) = services::wm() {
            wm.destroy_window(&cw);
        }
        let old = self.composition_win.borrow_mut().take();
        drop(old);
    }

    /// Like `start_composition`, but for the candidate list: it uses the candidate list font, window and class, falling back to direct construction. It does not move the window to the queried position.
    pub fn start_candidate_list(&self) {
        if !self.st.get().candidate_list_win_enabled || self.candidate_list_win.borrow().is_some() {
            return;
        }
        let Some(wm) = services::wm() else { return };
        let main = wm.get_main_window();
        let old = self.candidate_list_win.borrow_mut().take();
        drop(old);
        let win = com::get_class_object(CLSID_GZWIN_IME_CANDIDATE_LIST, IID_IGZWINIMECANDIDATELIST)
            .and_then(|o| o.as_win())
            .unwrap_or_else(|| WinIMECandidateList::new() as WinRef);
        *self.candidate_list_win.borrow_mut() = Some(win.clone());
        self.setup_default_fonts();
        let font = self.candidate_list_font.borrow().clone();
        if let Some(c) = as_ime_candidate_list(&*win) {
            // Set the font on the candidate list window.
            c.set_font(font);
        }
        if let Some(main) = main {
            main.child_add(&win);
        }
        win.pull_to_front();
        win.set_flag(SORTABLE, false);
    }

    /// If a candidate list window exists, destroys it through the window manager and releases the reference.
    pub fn end_candidate_list(&self) {
        let Some(cw) = self.candidate_list_win.borrow().clone() else { return };
        if let Some(wm) = services::wm() {
            wm.destroy_window(&cw);
        }
        let old = self.candidate_list_win.borrow_mut().take();
        drop(old);
    }
}

impl WinIMEProxyInterface for WinIMEProxy {
    /// Runs once. Stores the message service (when it differs), the IME server if present (enabling it), and the window manager if present (when it differs). Registers notifications for the four START/END messages. When the server reports an IME is available, adds this to the framework tick. Returns true.
    fn init(&self) -> bool {
        if self.st.get().initialized {
            return true;
        }
        self.upd(|s| s.initialized = true);
        let ms = services::ms();
        if !same_rc(self.message_server.borrow().as_ref(), ms.as_ref()) {
            let old = std::mem::replace(&mut *self.message_server.borrow_mut(), ms);
            drop(old);
        }
        if let Some(server) = ime_server_service() {
            if !same_rc(self.ime_server.borrow().as_ref(), Some(&server)) {
                let old = (*self.ime_server.borrow_mut()).replace(server);
                drop(old);
            }
            let s = self.ime_server.borrow().clone();
            if let Some(s) = s {
                s.set_enabled(true);
            }
        }
        if let Some(wm) = services::wm()
            && !same_rc(self.window_manager.borrow().as_ref(), Some(&wm))
        {
            let old = (*self.window_manager.borrow_mut()).replace(wm);
            drop(old);
        }
        if let (Some(ms), Some(me)) = (services::ms(), self.as_target()) {
            for t in REGISTERED_MESSAGES {
                ms.add_notification(&me, t);
            }
        }
        let server = self.ime_server.borrow().clone();
        if let Some(s) = server
            && s.is_ime_available()
            && let Some(me) = self.as_tick_service()
        {
            framework_add_to_tick(me);
        }
        true
    }

    /// Runs once, after initialisation. Removes the proxy from the tick and releases the message service, IME server and window manager. Clears the last query's focus window and releases both fonts; the windows stay. Disables the IME server (looked up again) and removes the notifications for the four messages. Returns true.
    fn shutdown(&self) -> bool {
        if !self.st.get().initialized {
            return true;
        }
        self.upd(|s| s.initialized = false);
        if let Some(me) = self.as_tick_service() {
            framework_remove_from_tick(&me);
        }
        let ms = self.message_server.borrow_mut().take();
        drop(ms);
        let s = self.ime_server.borrow_mut().take();
        drop(s);
        let wm = self.window_manager.borrow_mut().take();
        drop(wm);
        self.upd(|s| s.last_focus = 0);
        let f = self.composition_font.borrow_mut().take();
        drop(f);
        let f = self.candidate_list_font.borrow_mut().take();
        drop(f);
        if let Some(server) = ime_server_service() {
            server.set_enabled(false);
        }
        if let (Some(ms), Some(me)) = (services::ms(), self.as_target()) {
            for t in REGISTERED_MESSAGES {
                ms.remove_notification(&me, t);
            }
        }
        true
    }

    /// Returns whether the composition window is enabled.
    fn get_composition_win_enabled(&self) -> bool {
        self.st.get().composition_win_enabled
    }

    /// Sets whether the composition window is enabled, only when the value changes.
    fn set_composition_win_enabled(&self, on: bool) {
        if self.st.get().composition_win_enabled == on {
            return;
        }
        self.upd(|s| s.composition_win_enabled = on);
    }

    /// Returns the composition window without taking a new reference.
    fn get_composition_win(&self) -> Option<WinRef> {
        self.composition_win.borrow().clone()
    }

    /// Returns the composition font.
    fn get_composition_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.composition_font.borrow().clone()
    }

    /// Replaces the composition font when the new one differs.
    fn set_composition_font(&self, font: Option<Rc<dyn FontInterface>>) {
        if same_rc(self.composition_font.borrow().as_ref(), font.as_ref()) {
            return;
        }
        let old = std::mem::replace(&mut *self.composition_font.borrow_mut(), font);
        drop(old);
    }

    /// Returns whether the candidate list window is enabled.
    fn get_candidate_list_win_enabled(&self) -> bool {
        self.st.get().candidate_list_win_enabled
    }

    /// Sets whether the candidate list window is enabled, only when the value changes.
    fn set_candidate_list_win_enabled(&self, on: bool) {
        if self.st.get().candidate_list_win_enabled == on {
            return;
        }
        self.upd(|s| s.candidate_list_win_enabled = on);
    }

    /// Returns the candidate list window without taking a new reference.
    fn get_candidate_list_win(&self) -> Option<WinRef> {
        self.candidate_list_win.borrow().clone()
    }

    /// Returns the candidate list font.
    fn get_candidate_list_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.candidate_list_font.borrow().clone()
    }

    /// Replaces the candidate list font when the new one differs.
    fn set_candidate_list_font(&self, font: Option<Rc<dyn FontInterface>>) {
        if same_rc(self.candidate_list_font.borrow().as_ref(), font.as_ref()) {
            return;
        }
        let old = std::mem::replace(&mut *self.candidate_list_font.borrow_mut(), font);
        drop(old);
    }

    /// Handles the four START/END messages: `END_COMPOSITION` ends composition, `END_CANDIDATE_LIST` ends the candidate list, `START_COMPOSITION` starts composition, and `START_CANDIDATE_LIST` starts the candidate list. Always returns true.
    fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            msg_type::END_COMPOSITION => self.end_composition(),
            msg_type::END_CANDIDATE_LIST => self.end_candidate_list(),
            msg_type::START_COMPOSITION => self.start_composition(),
            msg_type::START_CANDIDATE_LIST => self.start_candidate_list(),
            _ => {}
        }
        true
    }

    /// Advances the tick counter. The rest runs only every 4th tick, and only with a window manager and an IME server. It reads the focus window. If that is the same window as the last query's, the rest runs only every 8th tick. The focus window is remembered and the position reset to none. When the skip-query flag is set, nothing more happens.
    /// If the focus window answers the text edit, IME composition or IME candidate list interface, that is enough. Otherwise a [`msg_type::QUERY_TEXT_INPUT`] message is sent through the message service. A handler that sets the first parameter supplies the position (p2, p3). Without one, composition is turned off on the server if it reports being enabled. Always returns true.
    /// A missing focus window answers none of these interfaces, and without a message service nothing answers.
    fn on_tick(&self, _elapsed: u32) -> bool {
        let n = self.st.get().tick_count.wrapping_add(1);
        self.upd(|s| s.tick_count = n);
        if n & QUERY_TICK_MASK != 0 {
            return true;
        }
        let wm = self.window_manager.borrow().clone();
        let server = self.ime_server.borrow().clone();
        let (Some(wm), Some(server)) = (wm, server) else { return true };
        let focus = wm.get_focus();
        let h = handle_of(focus.as_ref());
        if h == self.st.get().last_focus && self.st.get().tick_count & SAME_FOCUS_TICK_MASK != 0 {
            return true;
        }
        self.upd(|s| s.last_focus = h);
        self.upd(|s| s.position = (NO_POSITION, NO_POSITION));
        if self.st.get().skip_query {
            return true;
        }
        let takes_text = match &focus {
            Some(f) => {
                // a text edit, a composition window or a candidate list (stock or derived)
                crate::controls::text_edit::as_text_edit(&**f).is_some()
                    || f.ime_composition_face().is_some()
                    || f.ime_candidate_list_face().is_some()
            }
            None => false,
        };
        drop(focus);
        if takes_text {
            return true;
        }
        let mut m = Message::new(msg_type::QUERY_TEXT_INPUT, 0, QUERY_P2, QUERY_P3);
        let ms = self.message_server.borrow().clone();
        if let Some(ms) = ms {
            ms.message_send(&mut m);
        }
        if m.p1 != 0 {
            self.upd(|s| s.position = (m.p2.trunc::<i32>(), m.p3.trunc::<i32>()));
            return true;
        }
        if server.get_composition_enabled() {
            server.set_composition_enabled(false);
        }
        true
    }
}

impl MessageTarget for WinIMEProxy {
    /// The `MessageTarget` interface: the thunk to `DoMessage`.
    fn do_message(&self, m: &mut Message) -> bool {
        WinIMEProxyInterface::do_message(self, m)
    }
}

impl TickService for WinIMEProxy {
    /// Forwards the service tick to the proxy's `on_tick`.
    fn on_tick(&self, elapsed: u32) -> bool {
        WinIMEProxyInterface::on_tick(self, elapsed)
    }
}

impl Drop for WinIMEProxy {
    /// Dropping the last reference runs shutdown, then releases the candidate font, candidate window, composition font, composition window, window manager, IME server and message service, in that order.
    fn drop(&mut self) {
        WinIMEProxyInterface::shutdown(self);
        let f = self.candidate_list_font.borrow_mut().take();
        drop(f);
        let w = self.candidate_list_win.borrow_mut().take();
        drop(w);
        let f = self.composition_font.borrow_mut().take();
        drop(f);
        let w = self.composition_win.borrow_mut().take();
        drop(w);
        let wm = self.window_manager.borrow_mut().take();
        drop(wm);
        let s = self.ime_server.borrow_mut().take();
        drop(s);
        let ms = self.message_server.borrow_mut().take();
        drop(ms);
    }
}

/// Answers the proxy's own interface ids (1 and 717507305) with this proxy, and the message target id (0xE98B2F57) with the message target. Any other id is passed to the system service's query.
impl framework::Object for WinIMEProxy {
    framework::interfaces! { WinIMEProxy {
        dyn framework::Object,
        dyn WinIMEProxyInterface,
        dyn MessageTarget,
        // Answers the system service interface without a typed face, since the service slots here (`av_base::Service`) have no interface id type of their own.
        id crate::ids::IID_IGZSYSTEMSERVICE => |_o| None::<framework::DynObj>,
    } }
}
