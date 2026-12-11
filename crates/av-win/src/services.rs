//! Stand-in for the framework's system-service lookup behind the `XX()` accessors `Window` calls (`WM()`, `WCM()`, `GS()`, `MS()`, `SS()`, …).
//!
//! The UI runs on a single thread, so services are thread-local `Rc`s, like the stand-in the Graphic crate uses ([`graphic::services`]). The game's framework installs them at startup; tests install what they need.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use crate::ctrl_mgr::WinCtrlMgrInterface;
use crate::draw::{DrawSystemInterface, FontSysInterface, GraphicSystemInterface};
use crate::ids;
use crate::mgr::WindowManager;
use crate::rz::{CursorManager, MessageServer};
pub use sound::gzsound::event::SndEvent;
pub use sound::gzsound::sys::SndSys;

/// The event type that `EventCreate` hands out (interface ID 1532115876).
/// The engine's implementation is the `sound` crate's [`SndEvent`]; UI test doubles have their own.
/// `Any` is the supertrait so a test double can read its own event back.
pub trait SndEventStd: Any {
    /// The engine's SndEventStd behind this face (the C pattern (1) of docs/ARCHITECTURE.md
    /// "Type-safe seams": a slot the class answers with itself); None for a test double.
    fn snd_event(self: Rc<Self>) -> Option<Rc<SndEvent>> {
        None
    }
}
impl SndEventStd for SndEvent {
    fn snd_event(self: Rc<Self>) -> Option<Rc<SndEvent>> {
        Some(self)
    }
}

/// Sound-system service (`SS()`, service ID 600755104, interface ID 274757586): the two methods UI button sound playback uses, `EventCreate(1, 1532115876, &ev, soundID, 0, 0, 0)` followed by `DoEvent(ev)`.
///
/// It is also the type of `SL::spSS` (`ctx().try_ss`): the methods the game's readers use are here too, `PostEvent` taking an event and `PostEvent(id, d1, d2, d3, d4)`. Their defaults (false, nothing posted) serve the UI fakes that only see the first two methods; the real object (`av_iface::sl::SndSysFace`) overrides them.
pub trait SndSysInterface {
    /// Creates a new sound event from the given class, interface and four data values. The event is a standard sound event; the
    /// engine's event type is the `sound` crate's `SndEvent`.
    fn event_create(&self, class: u32, iid: u32, sound_id: u32, a: u32, b: u32, c: u32) -> Option<Rc<dyn SndEventStd>>;
    /// Runs the given standard sound event.
    fn do_event(&self, event: &Rc<dyn SndEventStd>) -> bool;
    /// Returns the object behind both 3D listener interfaces (the `sound` crate's
    /// `SndSys`); returns `None` for fakes.
    fn as_snd3d_listener_object(&self) -> Option<Rc<SndSys>> {
        None
    }
    /// Data-carrying form of `DoEvent`: dispatches event `id` with four data words.
    fn do_event_data(&self, _id: u32, _d1: u32, _d2: u32, _d3: u32, _d4: u32) -> bool {
        false
    }
    /// Posts the given sound event.
    fn post_event(&self, _event: Option<&Rc<dyn SndEventStd>>) -> bool {
        false
    }
    /// Posts a sound event with the given id and four data values.
    fn post_event_data(&self, _id: u32, _d1: u32, _d2: u32, _d3: u32, _d4: u32) -> bool {
        false
    }
}
framework::interface_id!(dyn SndSysInterface = IID_IGZSNDSYS);

/// Service ID / IID of `SS()` (SysServPtr<SndSysInterface, 274757586, 600755104>).
pub const SERVICE_SND_SYS: u32 = 600755104;
pub const IID_IGZSNDSYS: u32 = 274757586;
/// Event class used by UI button sounds: `EventCreate` class 1, interface ID 1532115876.
pub const SND_EVENT_CLASS_UI: u32 = 1;
pub const IID_SND_EVENT: u32 = 1532115876;

#[derive(Default)]
struct Registry {
    wm: Option<Rc<WindowManager>>,
    wcm: Option<Rc<dyn WinCtrlMgrInterface>>,
    gs: Option<Rc<dyn GraphicSystemInterface>>,
    ds: Option<Rc<dyn DrawSystemInterface>>,
    fs: Option<Rc<dyn FontSysInterface>>,
    ms: Option<Rc<MessageServer>>,
    ss: Option<Rc<dyn SndSysInterface>>,
}

thread_local! {
    static REG: RefCell<Registry> = RefCell::new(Registry::default());
}

/// `WM()`: the window manager.
pub fn wm() -> Option<Rc<WindowManager>> {
    REG.try_with(|r| r.borrow().wm.clone()).ok().flatten()
}
pub fn set_wm(v: Option<Rc<WindowManager>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().wm, v)).ok();
    drop(old);
}

/// `WCM()`: the control manager.
pub fn wcm() -> Option<Rc<dyn WinCtrlMgrInterface>> {
    REG.try_with(|r| r.borrow().wcm.clone()).ok().flatten()
}
pub fn set_wcm(v: Option<Rc<dyn WinCtrlMgrInterface>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().wcm, v)).ok();
    drop(old);
}

/// `GS()`: the graphic system.
pub fn gs() -> Option<Rc<dyn GraphicSystemInterface>> {
    REG.try_with(|r| r.borrow().gs.clone()).ok().flatten()
}
pub fn set_gs(v: Option<Rc<dyn GraphicSystemInterface>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().gs, v)).ok();
    drop(old);
}

/// GetSystemService(-349264949, 1261347763): the draw system.
pub fn draw_system() -> Option<Rc<dyn DrawSystemInterface>> {
    REG.try_with(|r| r.borrow().ds.clone()).ok().flatten()
}
pub fn set_draw_system(v: Option<Rc<dyn DrawSystemInterface>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().ds, v)).ok();
    drop(old);
}

/// GetSystemService(543635808, 6764896): the font system.
pub fn font_sys() -> Option<Rc<dyn FontSysInterface>> {
    REG.try_with(|r| r.borrow().fs.clone()).ok().flatten()
}
pub fn set_font_sys(v: Option<Rc<dyn FontSysInterface>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().fs, v)).ok();
    drop(old);
}

/// `MS()`: the v1 message server.
pub fn ms() -> Option<Rc<MessageServer>> {
    REG.try_with(|r| r.borrow().ms.clone()).ok().flatten()
}
pub fn set_ms(v: Option<Rc<MessageServer>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().ms, v)).ok();
    drop(old);
}

/// `SS()`: the sound system.
pub fn ss() -> Option<Rc<dyn SndSysInterface>> {
    REG.try_with(|r| r.borrow().ss.clone()).ok().flatten()
}
pub fn set_ss(v: Option<Rc<dyn SndSysInterface>>) {
    let old = REG.try_with(|r| std::mem::replace(&mut r.borrow_mut().ss, v)).ok();
    drop(old);
}

/// The cursor manager is fetched from the COM class registry (class IDs 1129512691, -1555281526). Callers fall back to a new `CursorManager` when none is registered.
///
/// It is looked up from the framework's COM on each call, so there is no installed slot: None without a framework or when no director registers the class.
pub fn cursor_manager() -> Option<Rc<CursorManager>> {
    let fw = av_base::Framework::current()?;
    let obj = fw.com_ref().get_class_object_rc(ids::CLSID_CURSOR_MANAGER, ids::IID_IGZCURSORMANAGER)?;
    framework::object::role::<CursorManager, _>(&obj)
}

/// Drops every service (end of a test / app shutdown).
pub fn clear_all() {
    let old = REG.try_with(|r| std::mem::take(&mut *r.borrow_mut())).ok();
    drop(old);
}
