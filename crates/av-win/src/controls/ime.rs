//! The IME layer: the server, the service between the platform input method and the UI; the proxy, which opens and closes the IME windows when the server announces them; the composition window, a text edit showing the string being composed with its attribute underlines; and the candidate list window, a general window holding a grid of the candidates.
//! It also holds the data the server hands the windows: the composition string data and the candidate list data. The text-edit methods used here live in `controls::text_edit`.
//! Flow. The server sends the [`msg_type`] messages through `MS()` (`MessageSend`). `START_COMPOSITION` / `END_COMPOSITION` and `START_CANDIDATE_LIST` / `END_CANDIDATE_LIST` reach the proxy, which creates the windows through COM (CLSIDs 717508976 / 717508979, falling back to `new`) as children of the main window, and destroys them through the window manager's `DestroyWindow`. `COMPOSITION_STRING` / `COMPOSITION_CARET` / `COMPOSITION_POSITION` reach the composition window, and `CANDIDATE_LIST_DATA` / `CANDIDATE_LIST_SELECTION` reach the candidate list, with a pointer to the server's data in p1. Here p1 is 0 and the data travels in [`Message::obj`] as the server's shared `Rc<RefCell<…>>`: [`ime_message`], [`composition_data_of`], [`candidate_data_of`]. When the server says an IME is available, the proxy also polls on each tick for a focus window that takes text, and turns composition off when there is none.
//! Mac build. There is no IMM on macOS, and nothing here calls the OS input method. The framework starts and stops SDL text input, but nothing connects that to these types. The platform layer's functions that would reach the input method are stubs there:
//! - `is_ime_available`: always false. So the proxy never adds itself to the framework tick, and its tick never runs.
//! - `set_enabled`: stores the value when it changes, and nothing else.
//! - `get_composition_enabled`: always true.
//! - `set_composition_enabled`: returns true and stores nothing.
//! - `set_composition_active`: reads the current active state (result dropped), then returns true.
//! - `set_candidate_list_active`: reads the current active state (result dropped), then returns true.
//! - `set_candidate_list_selection`: returns `index < count` and stores nothing.
//! - Nothing fills the composition attributes, caret, active flag or candidate strings, calls the data's `set()` (only their constructors do), or sends the IME messages. On macOS the IME windows only appear if something else sends the messages.
//!   Those points go through [`IMEPlatform`]. [`NoIme`] is what the macOS build uses, and the server uses it unless another platform is installed ([`server::WinIMEServer::set_platform`]). A platform that feeds an input method fills the server's data (`composition_data_ex`, `candidate_list_data_ex`), calls their `set()`, and sends the messages with [`ime_message`] through `MS()`.
//!   Services taken from the framework's system-service lookup that `crate::services` does not provide are hooks here: the IME server ([`set_ime_server_service`]), the language manager ([`set_language_manager_service`]), `MS2()` ([`set_ms2_service`]) and the framework tick list ([`framework_add_to_tick`], [`framework_tick`]).

pub mod candidate_list;
pub mod composition;
pub mod data;
pub mod proxy;
pub mod server;

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use framework::message2::MessageServer2Interface;

use crate::com::{self, WinObject};
use crate::ids;
use crate::message::Message;
use crate::rz::MessageTarget;
use crate::win::WinInterface;

pub use candidate_list::{WinGridOps, WinIMECandidateList, WinIMECandidateListInterface, as_ime_candidate_list};
pub use composition::{WinIMEComposition, WinIMECompositionInterface, as_ime_composition};
pub use data::{IMECandidateListData, IMECandidateListDataEx, IMECompositionStringData, IMECompositionStringDataEx};
pub use proxy::{WinIMEProxy, WinIMEProxyInterface};
pub use server::{WinIMEServer, WinIMEServerInterface};

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

/// WinCOMDirector ctor: AddCls(717508973, `CreateWinIMEProxy`).
pub const CLSID_GZWIN_IME_PROXY: u32 = ids::CLSID_GZWIN_IME_PROXY;
/// Registered with the COM director under CLSID 717508976 (creator `CreateWinIMEComposition`). The proxy asks COM for it when composition starts.
pub const CLSID_GZWIN_IME_COMPOSITION: u32 = ids::CLSID_GZWIN_IME_COMPOSITION;
/// Registered with the COM director under CLSID 717508979 (creator `CreateWinIMECandidateList`). The proxy asks COM for it when a candidate list starts. The game's scripted window director registers its own candidate list class under the same CLSID.
pub const CLSID_GZWIN_IME_CANDIDATE_LIST: u32 = ids::CLSID_GZWIN_IME_CANDIDATE_LIST;
/// Application (the IME setup): GetClassObject(717508971, 717507303) for the
/// server, else `new WinIMEServer` (no director registers this CLSID).
pub const CLSID_GZWIN_IME_SERVER: u32 = 717508971;

/// Interface ID answered by the server's interface query.
pub const IID_IGZWINIMESERVER: u32 = 0x2AC4_4AE7;
/// Interface ID answered by the proxy's interface query.
pub const IID_IGZWINIMEPROXY: u32 = 0x2AC4_4AE9;
/// The proxy's interface query returns its message-target interface for this ID.
pub const IID_IGZMESSAGETARGET: u32 = 0xE98B_2F57;
/// Interface ID answered by the system service's interface query.
pub const IID_IGZSYSTEMSERVICE: u32 = ids::IID_IGZSYSTEMSERVICE;
/// Interface ID answered by the composition window's interface query. It is also the ID the proxy passes to COM when starting composition.
pub const IID_IGZWINIMECOMPOSITION: u32 = 0x2AC4_4A90;
/// Interface ID answered by the candidate list's interface query. It is also the ID the proxy passes to COM when starting a candidate list.
pub const IID_IGZWINIMECANDIDATELIST: u32 = 0x2AC4_4A93;
/// The text-edit interface that the proxy's tick and the composition window's init ask the focus window for.
pub const IID_IGZWINTEXTEDIT: u32 = ids::IID_IGZWINTEXTEDIT;

/// WinIMEServer ctor: SystemService(0x2AC45447, 0xFFF0BDC1).
pub const SERVICE_IME_SERVER: u32 = 0x2AC4_5447;
pub const PRIORITY_IME_SERVER: i32 = -999_999;
/// WinIMEProxy ctor: SystemService(0x2AC45449, 0xFFF0BDC0).
pub const SERVICE_IME_PROXY: u32 = 0x2AC4_5449;
pub const PRIORITY_IME_PROXY: i32 = -1_000_000;

/// The messages of the IME (`MS()`, `MessageSend`). Where the original
/// passes the server's data in p1, the Rust message has p1 = 0 and the data
/// in `obj` ([`ime_message`]).
pub mod msg_type {
    /// 0x2AC44C0E: composition begins. The proxy starts the composition window.
    pub const START_COMPOSITION: u32 = 0x2AC4_4C0E;
    /// 0x2AC44C11: composition ends. The proxy ends the composition window.
    pub const END_COMPOSITION: u32 = 0x2AC4_4C11;
    /// 0x2AC44C14: the composition string changed. The data is the composition string data. The composition window sets the string, then updates its window colours when the language changed.
    pub const COMPOSITION_STRING: u32 = 0x2AC4_4C14;
    /// 0x2AC44C1A: the caret moved. The data is the composition string data. The composition window moves its caret position.
    pub const COMPOSITION_CARET: u32 = 0x2AC4_4C1A;
    /// 0x2AC44C1B: the composition window's position is set.
    pub const COMPOSITION_POSITION: u32 = 0x2AC4_4C1B;
    /// 0x2AC44ED1: a candidate list opens. The proxy starts the candidate list window.
    pub const START_CANDIDATE_LIST: u32 = 0x2AC4_4ED1;
    /// 0x2AC44ED4: the candidate list closes. The proxy ends the candidate list window.
    pub const END_CANDIDATE_LIST: u32 = 0x2AC4_4ED4;
    /// 0x2AC44ED8: the candidates changed. The data is candidate list data, which the candidate list window sets.
    pub const CANDIDATE_LIST_DATA: u32 = 0x2AC4_4ED8;
    /// 0x2AC44EF0: the selection moved. The data is candidate list data, and the candidate list window moves its selection position.
    pub const CANDIDATE_LIST_SELECTION: u32 = 0x2AC4_4EF0;
    /// The proxy's tick asks whether something other than a `Window` text window takes text input, sending `{type, 0, 2, 2}`. A handler sets p1 != 0 and gives the composition window's position in p2 / p3. The game's sign-placing tool answers it while a sign is being placed.
    pub const QUERY_TEXT_INPUT: u32 = 0x0BE1_0A20;
}

/// Set as the composition window's ID when it is initialised.
pub const ID_COMPOSITION_WIN: u32 = 0x0AC5_7ECE;
/// Set as the candidate list window's ID when it is initialised.
pub const ID_CANDIDATE_LIST_WIN: u32 = 0x0AC5_7ED7;

/// The language manager's language 20 (Korean, `framework::language::Language::
/// Korean`): the composition window shows it without underlines, in the
/// colours of a selection, one line taller (the positioning, colouring and paint code all check for
/// 20).
pub const LANGUAGE_KOREAN: u32 = 20;

/// The attribute bytes of a composition string. Setting the composition string keeps
/// 0..=3 and stores anything else as 0; painting underlines 1..=3 in the colour of its
/// slot (twice for 2). The numbering is that of the Win32 IMM ATTR_* values.
pub mod attr {
    /// `ATTR_INPUT`: no underline.
    pub const INPUT: u8 = 0;
    /// `ATTR_TARGET_CONVERTED`: one line.
    pub const TARGET_CONVERTED: u8 = 1;
    /// `ATTR_CONVERTED`: two lines.
    pub const CONVERTED: u8 = 2;
    /// `ATTR_TARGET_NOTCONVERTED`: one line.
    pub const TARGET_NOTCONVERTED: u8 = 3;
    /// `SetCompositionString`: `if (attr >= 4) attr = 0`.
    pub const LIMIT: u8 = 4;
}

// ---------------------------------------------------------------------------
// The platform side of WinIMEServer
// ---------------------------------------------------------------------------

/// The input-method calls of WinIMEServer: one method per function whose
/// Mac body is a stub (see the module docs). The server makes its own part
/// of each function (stores, virtual calls) and asks the platform for the
/// rest; [`NoIme`] answers exactly what the original game does.
pub trait IMEPlatform {
    /// Whether an IME is available; always false on macOS.
    fn is_ime_available(&self) -> bool;
    /// Called after the server has stored a changed enabled value. Does nothing on macOS.
    fn set_enabled(&self, enabled: bool);
    /// Whether composition is enabled; always true on macOS.
    fn get_composition_enabled(&self) -> bool;
    /// Sets whether composition is enabled. On macOS it returns true and stores nothing.
    fn set_composition_enabled(&self, on: bool) -> bool;
    /// Given the previous state (`was_active`) from the server's getter, sets composition active. Always returns true on macOS.
    fn set_composition_active(&self, active: bool, was_active: bool) -> bool;
    /// Given the previous state (`was_active`) from the server's getter, sets the candidate list active. Always returns true on macOS.
    fn set_candidate_list_active(&self, active: bool, was_active: bool) -> bool;
    /// Selects the candidate at `index`, given the number of candidate strings the server holds. On macOS it returns `index < count` and stores nothing.
    fn set_candidate_list_selection(&self, index: u32, count: u64) -> bool;
}

/// The Mac build: the stub bodies of WinIMEServer.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoIme;

impl IMEPlatform for NoIme {
    fn is_ime_available(&self) -> bool {
        false
    }
    fn set_enabled(&self, _enabled: bool) {}
    fn get_composition_enabled(&self) -> bool {
        true
    }
    fn set_composition_enabled(&self, _on: bool) -> bool {
        true
    }
    fn set_composition_active(&self, _active: bool, _was_active: bool) -> bool {
        true
    }
    fn set_candidate_list_active(&self, _active: bool, _was_active: bool) -> bool {
        true
    }
    /// `cmpq %rax, %rdx; seta %al`: count > index (both 64-bit).
    fn set_candidate_list_selection(&self, index: u32, count: u64) -> bool {
        count > u64::from(index)
    }
}

// ---------------------------------------------------------------------------
// Services the IME takes from the framework
// ---------------------------------------------------------------------------

/// The slot of LanguageManagerInterface (GetSystemService(1142837360, 5552085))
/// the data constructors call.
pub trait LanguageManagerInterface {
    fn get_current_language(&self) -> u32;
}

impl LanguageManagerInterface for RefCell<framework::LanguageManager> {
    fn get_current_language(&self) -> u32 {
        self.borrow().get_current_language()
    }
}

/// The service type the framework's tick list calls on each tick, through `on_tick`.
pub trait TickService {
    fn on_tick(&self, elapsed: u32) -> bool;
}

thread_local! {
    static IME_SERVER: RefCell<Option<Rc<dyn WinIMEServerInterface>>> = const { RefCell::new(None) };
    static LANGUAGE_MANAGER: RefCell<Option<Rc<dyn LanguageManagerInterface>>> = const { RefCell::new(None) };
    static MS2: RefCell<Option<Rc<dyn MessageServer2Interface>>> = const { RefCell::new(None) };
    static TICK_LIST: RefCell<Vec<Rc<dyn TickService>>> = const { RefCell::new(Vec::new()) };
}

/// Installs GetSystemService(717509703, 717507303): the IME server the
/// proxy uses (Application adds a WinIMEServer as a system service).
pub fn set_ime_server_service(s: Option<Rc<dyn WinIMEServerInterface>>) {
    let old = IME_SERVER.try_with(|c| std::mem::replace(&mut *c.borrow_mut(), s)).ok();
    drop(old);
}

/// GetSystemService(717509703, 717507303)
pub fn ime_server_service() -> Option<Rc<dyn WinIMEServerInterface>> {
    IME_SERVER.try_with(|c| c.borrow().clone()).ok().flatten()
}

/// Installs GetSystemService(1142837360, 5552085), the language manager.
pub fn set_language_manager_service(lm: Option<Rc<dyn LanguageManagerInterface>>) {
    let old = LANGUAGE_MANAGER.try_with(|c| std::mem::replace(&mut *c.borrow_mut(), lm)).ok();
    drop(old);
}

/// GetSystemService(1142837360, 5552085)
pub fn language_manager_service() -> Option<Rc<dyn LanguageManagerInterface>> {
    LANGUAGE_MANAGER.try_with(|c| c.borrow().clone()).ok().flatten()
}

/// Installs `MS2()`, the message server 2 that the server keeps. Nothing in this module calls it.
pub fn set_ms2_service(ms2: Option<Rc<dyn MessageServer2Interface>>) {
    let old = MS2.try_with(|c| std::mem::replace(&mut *c.borrow_mut(), ms2)).ok();
    drop(old);
}

/// `MS2()`
pub fn ms2_service() -> Option<Rc<dyn MessageServer2Interface>> {
    MS2.try_with(|c| c.borrow().clone()).ok().flatten()
}

fn same_service(a: &Rc<dyn TickService>, b: &Rc<dyn TickService>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// Adds a service to the framework's tick list. The list keeps a reference to it (a
/// reference-counted pointer); a service already in the list is not added again.
pub fn framework_add_to_tick(s: Rc<dyn TickService>) -> bool {
    TICK_LIST
        .try_with(|l| {
            let mut l = l.borrow_mut();
            if l.iter().any(|x| same_service(x, &s)) {
                return false;
            }
            l.push(s);
            true
        })
        .unwrap_or(false)
}

/// Removes a service from the framework's tick list.
pub fn framework_remove_from_tick(s: &Rc<dyn TickService>) -> bool {
    let removed = TICK_LIST
        .try_with(|l| {
            let mut l = l.borrow_mut();
            let pos = l.iter().position(|x| same_service(x, s));
            pos.map(|p| l.remove(p))
        })
        .ok()
        .flatten();
    removed.is_some()
}

/// Whether `s` is in the framework tick list.
pub fn framework_is_in_tick(s: &Rc<dyn TickService>) -> bool {
    TICK_LIST.try_with(|l| l.borrow().iter().any(|x| same_service(x, s))).unwrap_or(false)
}

/// The number of services in the framework tick list.
pub fn framework_tick_count() -> usize {
    TICK_LIST.try_with(|l| l.borrow().len()).unwrap_or(0)
}

/// Ticks each service in the framework tick list with the elapsed time. The list is copied first, so a service may remove itself.
pub fn framework_tick(elapsed: u32) {
    let list: Vec<Rc<dyn TickService>> = TICK_LIST.try_with(|l| l.borrow().clone()).unwrap_or_default();
    for s in list {
        s.on_tick(elapsed);
    }
}

/// Empties the framework tick list (end of a test / app shutdown).
pub fn framework_clear_tick() {
    let old = TICK_LIST.try_with(|l| std::mem::take(&mut *l.borrow_mut())).ok();
    drop(old);
}

// ---------------------------------------------------------------------------
// Messages carrying the server's data
// ---------------------------------------------------------------------------

/// An IME message the way the server sends it, `{type, &data, 0, 0}`: p1 0
/// and the data in `obj` (shared with the server, as the pointer is).
pub fn ime_message<T: ImeData>(msg_type: u32, shared_data: &Rc<RefCell<T>>) -> Message {
    Message::new(msg_type, 0, 0, 0).with_payload(T::payload(shared_data.clone()))
}

/// The two data blocks the IME server hands its clients, as the message payload they travel in.
pub trait ImeData: Sized {
    fn payload(shared_data: Rc<RefCell<Self>>) -> crate::message::WinPayload;
}

impl ImeData for IMECompositionStringData {
    fn payload(shared_data: Rc<RefCell<Self>>) -> crate::message::WinPayload {
        crate::message::WinPayload::ImeComposition(shared_data)
    }
}

impl ImeData for IMECandidateListData {
    fn payload(shared_data: Rc<RefCell<Self>>) -> crate::message::WinPayload {
        crate::message::WinPayload::ImeCandidateList(shared_data)
    }
}

/// The IMECompositionStringData* of a `COMPOSITION_STRING` /
/// `COMPOSITION_CARET` message (None for a null pointer).
pub fn composition_data_of(m: &Message) -> Option<Rc<RefCell<IMECompositionStringData>>> {
    m.ime_composition()
}

/// The IMECandidateListData* of a `CANDIDATE_LIST_DATA` /
/// `CANDIDATE_LIST_SELECTION` message (None for a null pointer).
pub fn candidate_data_of(m: &Message) -> Option<Rc<RefCell<IMECandidateListData>>> {
    m.ime_candidate_list()
}

/// Whether the window's initialised flag (0x4000) is set.
pub(crate) fn is_initialized(w: &dyn WinInterface) -> bool {
    w.win().flags() & crate::flags::INITIALIZED != 0
}

/// Whether this window currently holds mouse capture, meaning the window manager's capture is this window.
pub(crate) fn am_capturing(w: &dyn WinInterface) -> bool {
    w.win().wm().and_then(|m| m.get_capture()).is_some_and(|c| c.win().handle() == w.win().handle())
}

/// Makes this window capture input, through the window manager.
pub(crate) fn set_capture(w: &dyn WinInterface) {
    if let (Some(m), Some(me)) = (w.win().wm(), w.win().this()) {
        m.set_capture(Some(&me));
    }
}

/// Releases the capture held by this window, through the window manager.
pub(crate) fn release_capture(w: &dyn WinInterface) {
    if let (Some(m), Some(me)) = (w.win().wm(), w.win().this()) {
        m.release_capture(Some(&me));
    }
}

/// The message-target face of an IME window. The composition and candidate list windows register themselves (their window part, with its message handler) with `MS()`.
pub(crate) struct WinMessageTarget {
    pub(crate) win: Weak<dyn WinInterface>,
}

impl MessageTarget for WinMessageTarget {
    fn do_message(&self, m: &mut Message) -> bool {
        match self.win.upgrade() {
            Some(w) => w.do_message(m),
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------
// COM registration
// ---------------------------------------------------------------------------

/// Creates a new IME proxy.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_proxy() -> Option<WinObject> {
    Some(WinObject::IMEProxy(WinIMEProxy::new()))
}

/// Creates a new composition window.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_composition() -> Option<WinObject> {
    Some(WinObject::Win(WinIMEComposition::new()))
}

/// Creates a new candidate list window.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_candidate_list() -> Option<WinObject> {
    Some(WinObject::Win(WinIMECandidateList::new()))
}

/// The proxy inside a class-factory result (GetClassObject(717508973, …)).
pub fn as_ime_proxy(obj: &WinObject) -> Option<Rc<WinIMEProxy>> {
    match obj {
        WinObject::IMEProxy(p) => Some(p.clone()),
        _ => None,
    }
}

/// Registers the three IME classes with the COM director, under CLSIDs 717508973 (`CreateWinIMEProxy`), 717508976 (`CreateWinIMEComposition`) and 717508979 (`CreateWinIMECandidateList`). The two window classes answer their own interfaces through the typed [`WinInterface::ime_composition_face`] / [`WinInterface::ime_candidate_list_face`]. The casts of the base classes' interfaces (the composition as a text edit interface, the candidate list as a general window interface) are made by `controls::link`.
/// The game's scripted window director registers its own candidate list class under the same CLSID. It is the first child director of the main COM director, before this one. COM therefore uses the game's class, so this one is added only when no earlier director has the CLSID ([`com::add_cls_if_absent`]).
pub fn register() {
    com::add_cls(CLSID_GZWIN_IME_PROXY, create_proxy);
    com::add_cls(CLSID_GZWIN_IME_COMPOSITION, create_composition);
    com::add_cls_if_absent(CLSID_GZWIN_IME_CANDIDATE_LIST, create_candidate_list);
}
