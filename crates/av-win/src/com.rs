//! The class factories this module registers with the COM registry, keyed by CLSID, and the director's start-up step, which makes the window manager and control manager system services.
//! Looking up a class goes through [`get_class_object`]; a factory returns the object as one of [`WinObject`]'s cases and the caller asks it for the interface it wants.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::ctrl_mgr::WinCtrlMgr;
use crate::ids;
use crate::key_accelerator::WinKeyAccelerator;
use crate::mgr::WindowManager;
use crate::win::WinRef;

/// What a `Window` class factory creates.
#[derive(Clone)]
pub enum WinObject {
    /// Any window class (WinInterface and the control interfaces it answers).
    Win(WinRef),
    WinMgr(Rc<WindowManager>),
    CtrlMgr(Rc<WinCtrlMgr>),
    KeyAccelerator(Rc<WinKeyAccelerator>),
    /// WinToolTipMgr (a service, not a window).
    ToolTipMgr(Rc<crate::controls::tooltip::WinToolTipMgr>),
    /// WinIMEProxy (a service, not a window).
    IMEProxy(Rc<crate::controls::ime::WinIMEProxy>),
}

impl WinObject {
    pub fn as_win(&self) -> Option<WinRef> {
        match self {
            WinObject::Win(w) => Some(w.clone()),
            _ => None,
        }
    }

    /// The interface lookup on the created object: whether it answers `iid`, from the class's
    /// declarative list (a window's [`win_interface_ids!`](crate::win_interface_ids) table, a service's
    /// [`interfaces!`](framework::interfaces) IDs).
    pub fn query_interface(&self, iid: u32) -> bool {
        fn answers<T: framework::Object>(_: &Rc<T>, iid: u32) -> bool {
            T::interface_ids().contains(&iid)
        }
        match self {
            WinObject::Win(w) => w.query_interface(iid),
            WinObject::WinMgr(m) => answers(m, iid),
            WinObject::CtrlMgr(m) => answers(m, iid),
            WinObject::KeyAccelerator(k) => answers(k, iid),
            WinObject::ToolTipMgr(m) => answers(m, iid),
            WinObject::IMEProxy(p) => answers(p, iid),
        }
    }
}

/// A class factory (the `CreateXxx` static functions `AddCls` registers).
pub type ClassFactory = fn() -> Option<WinObject>;

/// The two slots the window manager's message box uses: `AsWin`, and `CreateDlg(title, text, style)`.
pub trait WinMsgBoxInterface {
    fn as_win_ref(&self) -> Option<WinRef>;
    /// CreateDlg(text, caption, style): the first string is the message, the second the window caption.
    fn create_dlg(&self, text: &str, caption: &str, style: u32) -> bool;
}
framework::interface_id!(dyn WinMsgBoxInterface = crate::ids::IID_IGZWINMSGBOX);

/// How `MsgBox` gets a message box (GetClassObject(1427, 1404), else `new
/// WinMsgBox`). Installed by the message box module.
pub type MsgBoxFactory = fn() -> Option<Rc<dyn WinMsgBoxInterface>>;

#[derive(Default)]
struct Registry {
    classes: BTreeMap<u32, ClassFactory>,
    msg_box: Option<MsgBoxFactory>,
}

thread_local! {
    static REG: RefCell<Registry> = RefCell::new(Registry::default());
}

pub fn add_cls(clsid: u32, f: ClassFactory) {
    let _ = REG.try_with(|r| r.borrow_mut().classes.insert(clsid, f));
}

/// Registers a class from a director that is asked after another director that may already have this CLSID. Lookups try directors in the order they were added, so the first director's class answers.
/// This module keeps one registry for all directors' window classes, so a later director's class is only added when the CLSID is still free.
pub fn add_cls_if_absent(clsid: u32, f: ClassFactory) {
    let _ = REG.try_with(|r| {
        r.borrow_mut().classes.entry(clsid).or_insert(f);
    });
}

/// The CLSIDs registered so far.
pub fn registered_clsids() -> Vec<u32> {
    REG.try_with(|r| r.borrow().classes.keys().copied().collect()).unwrap_or_default()
}

/// COM()->GetClassObject(clsid, iid): creates the object and keeps it
/// only if it answers `iid`.
pub fn get_class_object(clsid: u32, iid: u32) -> Option<WinObject> {
    let f = REG.try_with(|r| r.borrow().classes.get(&clsid).copied()).ok().flatten()?;
    let obj = f()?;
    obj.query_interface(iid).then_some(obj)
}

/// GetClassObject(clsid, WinInterface): the window, if the class makes one.
pub fn create_window(clsid: u32) -> Option<WinRef> {
    get_class_object(clsid, ids::IID_IGZWIN).and_then(|o| o.as_win())
}

pub fn set_msg_box_factory(f: Option<MsgBoxFactory>) {
    let _ = REG.try_with(|r| r.borrow_mut().msg_box = f);
}

pub fn create_msg_box() -> Option<Rc<dyn WinMsgBoxInterface>> {
    let f = REG.try_with(|r| r.borrow().msg_box).ok().flatten()?;
    f()
}

/// The framework-hook interface of this director. `PreFrameWorkInit` returns true. `PreAppInit` and `PostAppInit` are inherited from the base director and also return true.
/// None of them does anything; the hook is registered with the framework so it is present.
pub struct WinCOMDirectorHooks;

impl av_base::FrameWorkHooks for WinCOMDirectorHooks {}

thread_local! {
    /// The director is one object: OnStart adds the same hook each time
    /// (AddHook refuses a hook already listed).
    static DIRECTOR_HOOKS: Rc<WinCOMDirectorHooks> = Rc::new(WinCOMDirectorHooks);
}

/// The director's hook object (what `OnStart` passes to `AddHook`).
pub fn director_hooks() -> Rc<dyn av_base::FrameWorkHooks> {
    DIRECTOR_HOOKS.with(std::clone::Clone::clone)
}

pub const fn director_id() -> u32 {
    ids::DIRECTOR_GZWIN
}

pub const fn platform_director_id() -> u32 {
    ids::DIRECTOR_GZWIN_PLATFORM
}

// The class table stores `fn() -> Option<WinObject>` constructors.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_gzwin() -> Option<WinObject> {
    Some(WinObject::Win(crate::win::new_gzwin()))
}

// The class table stores `fn() -> Option<WinObject>` constructors.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_key_accelerator() -> Option<WinObject> {
    Some(WinObject::KeyAccelerator(WinKeyAccelerator::new()))
}

// The class table stores `fn() -> Option<WinObject>` constructors.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_ctrl_mgr() -> Option<WinObject> {
    Some(WinObject::CtrlMgr(WinCtrlMgr::new()))
}

// The class table stores `fn() -> Option<WinObject>` constructors.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_win_mgr() -> Option<WinObject> {
    Some(WinObject::WinMgr(WindowManager::new()))
}

/// WinCOMDirector ctor: AddDirector(Win32COMDirector) (which adds
/// CLSID -2078849976, the window manager), then every `AddCls`. Controls
/// register through their modules' `register` functions.
pub fn register_director() {
    add_cls(ids::CLSID_GZWIN_MGR, create_win_mgr);
    add_cls(ids::CLSID_GZWIN_CTRL_MGR, create_ctrl_mgr);
    add_cls(ids::CLSID_GZWIN, create_gzwin);
    add_cls(ids::CLSID_GZWIN_KEY_ACCELERATOR, create_key_accelerator);
    crate::controls::register_all();
}

/// COM's face of a `Window` object: what [`com_director`]'s entries hand to `GetClassObject`'s
/// caller (downcast it to reach the [`WinObject`]). `Window` itself creates through
/// [`get_class_object`].
pub struct WinComObject(pub WinObject);

impl framework::Object for WinComObject {}

/// A [`com_director`] entry (`framework::class_registry::ClassObjectForward`): the class of `Window`'s
/// registry, created and asked for `iid` there, as a type 1 `AddCls` entry is.
pub(crate) fn forward(clsid: u32, iid: u32) -> Option<Box<dyn framework::Object>> {
    get_class_object(clsid, iid).map(|obj| Box::new(WinComObject(obj)) as Box<dyn framework::Object>)
}

/// This director as the root COM director tree holds it: the nested Win32 director (which adds the window manager, CLSID -2078849976) as its child, then the director's own classes in order ([`ids::DIRECTOR_CLSIDS`]).
/// Structural note: this module keeps its own typed registry ([`add_cls`]), and each entry is forwarded to it, so call [`register_director`] first. A CLSID the registry does not yet have gets no entry.
pub fn com_director() -> framework::class_registry::COMDllDirector {
    let registered = registered_clsids();
    let mut win32 = framework::class_registry::COMDllDirector::new();
    if registered.contains(&ids::CLSID_GZWIN_MGR) {
        win32.add_class_forward(ids::CLSID_GZWIN_MGR, forward);
    }
    let mut d = framework::class_registry::COMDllDirector::new();
    d.add_director(win32);
    for clsid in ids::DIRECTOR_CLSIDS {
        if registered.contains(&clsid) {
            d.add_class_forward(clsid, forward);
        }
    }
    d
}

/// Start-up step: the window manager (CLSID -2078849976) and control manager (CLSID -1027413233) are created and added as system services to the current thread's framework, if there is one, after the director registers itself as a framework hook.
/// They are also installed as the global window and control manager accessors and initialised immediately. The framework would otherwise initialise them in its pre-app-init step, and Init is idempotent.
pub fn on_start() -> (Rc<WindowManager>, Rc<WinCtrlMgr>) {
    let wm = match get_class_object(ids::CLSID_GZWIN_MGR, ids::IID_IGZSYSTEMSERVICE) {
        Some(WinObject::WinMgr(m)) => m,
        _ => WindowManager::new(),
    };
    // The director first adds itself as a framework hook, then adds the window manager as a system service.
    // A service with a duplicate ID is refused, which is what happens when the same managers are added again.
    let fw = av_base::Framework::current();
    if let Some(fw) = fw.as_ref() {
        fw.add_hook(director_hooks());
    }
    crate::services::set_wm(Some(wm.clone()));
    if let Some(fw) = fw.as_ref() {
        fw.add_system_service(wm.clone());
    }
    let cm = match get_class_object(ids::CLSID_GZWIN_CTRL_MGR, ids::IID_IGZSYSTEMSERVICE) {
        Some(WinObject::CtrlMgr(m)) => m,
        _ => WinCtrlMgr::new(),
    };
    crate::services::set_wcm(Some(cm.clone()));
    if let Some(fw) = fw.as_ref() {
        fw.add_system_service(cm.clone());
    }
    wm.init();
    crate::ctrl_mgr::WinCtrlMgrInterface::init(&*cm);
    (wm, cm)
}

#[cfg(test)]
mod director_tests {
    use super::*;
    use framework::class_registry::COMDllDirector;

    /// Every class this module registers is a class of the root COM director, because the root adds this director as a child. Enumerating the root's classes lists them, and looking one up creates it.
    /// The nested Win32 director is reached along two paths (the root adds it as a grandchild first), so the window manager is listed twice.
    #[test]
    fn gzwin_classes_are_classes_of_gzcom() {
        register_director();
        let mut root = COMDllDirector::new();
        root.add_director(com_director());
        let mut listed = Vec::new();
        root.enum_class_objects(&mut |clsid, _| listed.push(clsid));
        for clsid in ids::DIRECTOR_CLSIDS {
            assert_eq!(listed.iter().filter(|&&c| c == clsid).count(), 1, "CLSID {clsid:08x}");
        }
        assert_eq!(listed.iter().filter(|&&c| c == ids::CLSID_GZWIN_MGR).count(), 2);
        assert!(root.get_class_object(ids::CLSID_GZWIN_BTN, ids::IID_IGZWIN).is_some());
        assert!(root.get_class_object(ids::CLSID_GZWIN_MGR, ids::IID_IGZSYSTEMSERVICE).is_some());
        // A window class refuses an interface it does not have, as through Window's registry.
        assert!(root.get_class_object(ids::CLSID_GZWIN_BTN, ids::IID_IGZSYSTEMSERVICE).is_none());
    }

    /// The WWW director is added to the root COM director, and its constructor registers the HTML window class, so that class is also a class of the root.
    #[test]
    fn the_html_window_is_a_class_of_gzcom() {
        crate::html::register_director();
        let mut root = COMDllDirector::new();
        root.add_director(crate::html::com_director());
        let mut listed = Vec::new();
        root.enum_class_objects(&mut |clsid, _| listed.push(clsid));
        assert_eq!(listed, vec![0xaa12e5f5]);
        assert!(root.get_class_object(0xaa12e5f5, ids::IID_IGZWIN).is_some());
    }
}
