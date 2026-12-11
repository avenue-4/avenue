//! This module holds two directors. The scripted-window director has `DirectorID` 0xe8c5b006 (-389697530) and provides 17 window classes that UI scripts create by CLSID. The `GDrivers` director has `DirectorID` 0x64b2a903 (1689430275) and provides the DX7 driver class.
//! Scripted windows are created by UI scripts through `Window`'s class registry (`av_win::com::create_window`), so this director also registers its window factories there (`av_win::com::add_cls`). Only the transparent-generic and text windows are ported; the others register `not_ported_factory!`.

use std::rc::Rc;

use av_win::WinRef;
use av_win::com::WinObject;
use framework::Object;
use framework::cast::*;
use framework::class_registry::COMDllDirector;

use crate::ui::{win_gen_transparent, win_text};

pub const SCRIPTED_WINDOW_DIRECTOR_ID: u32 = 0xe8c5b006;
/// The trend bar window's CLSID, as registered by the scripted window director's constructor.
pub const CLSID_WIN_TREND_BAR: u32 = 0xaa5c2f86;
pub const GDRIVERS_DIRECTOR_ID: u32 = 0x64b2a903;
/// `COM_cSGLDriverDX7CLSID()` returns -1160025850.
pub const GDRIVERS_CLSID_SGL_DX7: u32 = 0xbadb6906;

/// One class registration made by the scripted window director's constructor.
pub struct WindowClass {
    pub clsid: u32,
    pub class_name: &'static str,
    /// Whether av_win's registry gets a factory for it ([`register_scripted_windows_with_gzwin`]),
    /// so UI layouts can create it.
    pub ported: bool,
}

/// The 17 class registrations, in constructor order. The first five CLSIDs come from the class-id helper functions; the other twelve are literal values (-921123073 = 0xc918c6ff, ...).
/// The building-family and building choosers have factories that return nothing, so `GetClassObject` has no object to hand out. This port reproduces that with a not-ported object.
pub static WINDOW_CLASSES: [WindowClass; 17] = [
    WindowClass { clsid: 0xca1492ac, class_name: "cSC4WinAdviceList", ported: true },
    WindowClass { clsid: 0xca318388, class_name: "cSC4WinMiniMap", ported: true },
    WindowClass { clsid: 0xaa5d16a9, class_name: "cSC4WinAuraBar", ported: true },
    WindowClass { clsid: 0xca5d3294, class_name: "cSC4WinAlertBorder", ported: true },
    WindowClass { clsid: win_text::CLSID_WINTEXT, class_name: "cSC4WinText", ported: true },
    WindowClass { clsid: 0x28c5a41f, class_name: "cSC4WinMapView", ported: true },
    WindowClass { clsid: 0xc918c6ff, class_name: "cSC4WinLotConfigurationChooser", ported: true },
    WindowClass { clsid: 0x4918c704, class_name: "cSC4WinLotConfigurationEditor", ported: true },
    WindowClass { clsid: 0x8918c708, class_name: "BuildingFamilyChooser", ported: false },
    WindowClass { clsid: 0xe918c70c, class_name: "BuildingChooser", ported: false },
    WindowClass { clsid: 0x29aad0f6, class_name: "cSC4WinNetworkLotChooser", ported: true },
    WindowClass { clsid: 0x29ab0142, class_name: "cSC4WinNetworkLotEditor", ported: true },
    WindowClass { clsid: 0xc7a0e17e, class_name: "cSC4WinRCI", ported: true },
    WindowClass { clsid: 0xaa5c2f86, class_name: "cSC4WinTrendBar", ported: true },
    WindowClass {
        clsid: win_gen_transparent::CLSID_WINGENTRANSPARENT,
        class_name: "cSC4WinGenTransparent",
        ported: true,
    },
    WindowClass { clsid: 0x2ac45173, class_name: "cSC4WinIMECandidateList", ported: true },
    WindowClass { clsid: 0xcbcbf1e0, class_name: "cGZWinKnob", ported: true },
];

/// A window as the `Object` the COM director hands out. The interface lookup
/// answers what the window answers and exposes the window as a [`ComWindowHandle`], so a caller
/// gets the window back with `role::<ComWindowHandle>()`.
pub struct ComWindow(pub WinRef);

/// The window behind a [`ComWindow`]: the face its interface lookup hands out (the window's own IIDs
/// and the port's concrete one, [`IID_PORT_COM_WINDOW`]).
pub struct ComWindowHandle(pub WinRef);

/// This IID identifies the window handle type, the concrete form of a window. It exists only in
/// Avenue and is not part of the original game.
pub const IID_PORT_COM_WINDOW: u32 = 0xffff_0d31;
impl framework::object::InterfaceId for ComWindowHandle {
    const IID: u32 = IID_PORT_COM_WINDOW;
}
framework::role_slot!(ComWindowHandle);

impl Object for ComWindowHandle {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The window is an `Rc`: the count stands for its strong count.
            framework::refcount::Op::AddRef | framework::refcount::Op::Release | framework::refcount::Op::Get => {
                Rc::strong_count(&self.0).trunc::<u32>()
            }
        }
    }
}

impl Object for ComWindow {
    // What the window answers: every hit is the window, handed out as the handle under that IID.
    framework::interfaces! { ComWindow {
        struct ComWindowHandle => |o| Rc::new(ComWindowHandle(o.0.clone())),
        _ id => |o, iid| o.0.query_interface(iid).then(|| framework::answer!(dyn Object, Rc::new(ComWindowHandle(o.0.clone())))),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The window is an `Rc`: the count stands for its strong count.
            framework::refcount::Op::AddRef | framework::refcount::Op::Release | framework::refcount::Op::Get => {
                Rc::strong_count(&self.0).trunc::<u32>()
            }
        }
    }
}

fn create_text_com() -> Box<dyn Object> {
    match win_text::create() {
        Some(w) => Box::new(crate::com::ComRc(std::rc::Rc::new(ComWindow(w)))),
        None => Box::new(crate::not_ported::NotPorted { class_name: "cSC4WinText", owner: "SC4UI" }),
    }
}

fn create_gen_transparent_com() -> Box<dyn Object> {
    match win_gen_transparent::create() {
        Some(w) => Box::new(crate::com::ComRc(std::rc::Rc::new(ComWindow(w)))),
        None => Box::new(crate::not_ported::NotPorted { class_name: "cSC4WinGenTransparent", owner: "SC4UI" }),
    }
}

/// The window as the Object a factory returns (`&w->f8`, or `&w->f150` for the lot and
/// network lot editors and choosers: the Object subobject of the new window).
fn com_window(w: WinRef) -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(ComWindow(w))))
}

/// What `GetClassObject` gets from a factory that returns 0: no object, so no IID answers (the
/// original asks nothing and fails; the empty object fails the same way, without the
/// not-ported report).
struct NoObject;

impl Object for NoObject {}

fn no_object() -> Box<dyn Object> {
    Box::new(NoObject)
}

/// Creates the lot configuration chooser window, returned as its `Object` interface.
pub fn create_win_lot_configuration_chooser() -> Box<dyn Object> {
    com_window(crate::lot_configuration_editor::WinLotConfigurationChooser::new())
}

/// Creates the lot configuration editor window, returned as its `Object` interface.
pub fn create_win_lot_configuration_editor() -> Box<dyn Object> {
    com_window(crate::lot_configuration_editor::WinLotConfigurationEditor::new())
}

/// Returns no object (`None`): the building family chooser is not provided.
pub fn create_win_building_family_chooser() -> Option<Box<dyn Object>> {
    None
}

/// Returns no object (`None`): the building chooser is not provided.
pub fn create_win_building_chooser() -> Option<Box<dyn Object>> {
    None
}

/// Creates the network lot chooser window, returned as its `Object` interface.
pub fn create_win_network_lot_chooser() -> Box<dyn Object> {
    com_window(crate::network_lot_editor::WinNetworkLotChooser::new())
}

/// Creates the network lot editor window, returned as its `Object` interface.
pub fn create_win_network_lot_editor() -> Box<dyn Object> {
    com_window(crate::network_lot_editor::WinNetworkLotEditor::new())
}

/// Creates the RCI window, returned as its `Object` interface.
pub fn create_win_rci() -> Box<dyn Object> {
    com_window(::av_ui::win_rci::WinRCI::new())
}

/// Creates the trend bar window, returned as its `Object` interface.
pub fn create_win_trend_bar() -> Box<dyn Object> {
    com_window(::av_ui::win_trend_bar::WinTrendBar::new())
}

/// Creates the IME candidate list window, returned as its `Object` interface.
/// The window's `Init` is the class's own; `SetupWindow` is still inherited from the base.
pub fn create_win_ime_candidate_list() -> Box<dyn Object> {
    com_window(::av_ui::win_ime::StyledIMECandidateList::new_win())
}

/// Creates a `Window` knob window, returned as its `Object` interface.
pub fn create_gz_win_knob() -> Box<dyn Object> {
    com_window(::av_ui::win_knob::WinKnob::new())
}

/// Returns the scripted window director's ID, 0xe8c5b006.
pub fn scripted_window_get_director_id() -> u32 {
    SCRIPTED_WINDOW_DIRECTOR_ID
}

/// Registers the 17 window classes, in order. Its windows also go to av_win's registry (see [`register_scripted_windows_with_gzwin`]).
/// Dropping the director has nothing to do beyond dropping the returned director itself.
pub fn scripted_window_com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_class(0xca1492ac, crate::com::classes_misc::create_win_advice_list);
    d.add_class(0xca318388, crate::com::classes_misc::create_win_mini_map);
    d.add_class(0xaa5d16a9, crate::com::classes_misc::create_win_aura_bar);
    d.add_class(0xca5d3294, crate::com::classes_misc::create_win_alert_border);
    d.add_class(win_text::CLSID_WINTEXT, create_text_com);
    d.add_class(0x28c5a41f, crate::com::classes_misc::create_win_map_view);
    d.add_class(0xc918c6ff, create_win_lot_configuration_chooser);
    d.add_class(0x4918c704, create_win_lot_configuration_editor);
    // CreateWinBuildingFamilyChooser / CreateWinBuildingChooser return 0.
    d.add_class(0x8918c708, no_object);
    d.add_class(0xe918c70c, no_object);
    d.add_class(0x29aad0f6, create_win_network_lot_chooser);
    d.add_class(0x29ab0142, create_win_network_lot_editor);
    d.add_class(0xc7a0e17e, create_win_rci);
    d.add_class(CLSID_WIN_TREND_BAR, create_win_trend_bar);
    d.add_class(win_gen_transparent::CLSID_WINGENTRANSPARENT, create_gen_transparent_com);
    d.add_class(0x2ac45173, create_win_ime_candidate_list);
    d.add_class(0xcbcbf1e0, create_gz_win_knob);
    register_scripted_windows_with_gzwin();
    d
}

/// Returns the `GDrivers` director's ID, 0x64b2a903.
pub fn gdrivers_get_director_id() -> u32 {
    GDRIVERS_DIRECTOR_ID
}

/// Dropping this director only runs the base director's cleanup.
/// Registers the DX7 driver class; its factory is [`create_sgl_driver_dx7`].
/// Unlike the original game, the renderer is `graphic::wgpu_driver::WgpuDriver`, which replaces DX7 and GL. It needs a window (or a headless size) to exist, so it cannot be built by a factory that takes no arguments. The binary (`bin/avenue`) creates it and passes it to the graphic system, which never asks this registry for a driver class.
/// The DX7 class ID stays registered so the class list is unchanged, but its factory makes a [`SGLDriverDX7Absent`] that answers no IID. `GetClassObject` for it fails rather than producing a driver nobody would use.
pub fn gdrivers_com_director() -> COMDllDirector {
    let mut d = COMDllDirector::new();
    d.add_class(GDRIVERS_CLSID_SGL_DX7, create_sgl_driver_dx7);
    d
}

/// What `COM_CreatecSGLDriverDX7` gives in the port: the wgpu driver takes the DX7 driver's
/// place outside COM (see [`gdrivers_com_director`]), so this object answers no IID and
/// `GetClassObject` deletes it (the AddRef/Release of a miss).
pub struct SGLDriverDX7Absent;

impl Object for SGLDriverDX7Absent {}

/// Factory for the DX7 driver class; see [`SGLDriverDX7Absent`].
fn create_sgl_driver_dx7() -> Box<dyn Object> {
    Box::new(SGLDriverDX7Absent)
}

fn gzwin_text() -> Option<WinObject> {
    win_text::create().map(WinObject::Win)
}

/// Creates the advice list window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_advice_list() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_advice_list::WinAdviceList::new()))
}

/// Creates a new mini-map window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_mini_map() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_mini_map::WinMiniMap::new()))
}

/// Creates a new map view window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_map_view() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_map_view::WinMapView::new()))
}

/// Creates the trend bar window. The six "City Opinion Polls" bars of the mayor panel (layout 0x15200003, ids 0x6a5e6edc..0x6a5e6ee1) use this class. Without the factory the layout produced no window, so the recursive child lookup for trend bars (0xca5c2f84) found none.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_trend_bar() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_trend_bar::WinTrendBar::new()))
}

/// Creates the RCI window. The three bars of the city view's RCI gauge (ids 0x09d27eb0, 0x29d27ec0, 0x49d27ed0) use this class.
/// Without the factory the layout made a plain window, so the post-city-init lookup for the RCI interface (0x89e1574c) found no RCI window to supply its demand types and colour, and the gauge stayed empty.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_rci() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_rci::WinRCI::new()))
}

/// Creates the aura bar window. The region signposts' mayor rating bar (0x4a553000) uses this class in their layouts; the signpost setup finds it with a recursive child lookup for the aura bar interface (0x4a5d1208).
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_aura_bar() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_aura_bar::WinAuraBar::new()))
}

/// Creates the alert border window. The city view makes its alert border through the class registry with this CLSID.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_alert_border() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_alert_border::WinAlertBorder::new()))
}

/// Creates the lot configuration chooser window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_lot_configuration_chooser() -> Option<WinObject> {
    Some(WinObject::Win(crate::lot_configuration_editor::WinLotConfigurationChooser::new()))
}

/// Creates the lot configuration editor window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_lot_configuration_editor() -> Option<WinObject> {
    Some(WinObject::Win(crate::lot_configuration_editor::WinLotConfigurationEditor::new()))
}

/// Creates the network lot chooser window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_network_lot_chooser() -> Option<WinObject> {
    Some(WinObject::Win(crate::network_lot_editor::WinNetworkLotChooser::new()))
}

/// Creates the network lot editor window.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_network_lot_editor() -> Option<WinObject> {
    Some(WinObject::Win(crate::network_lot_editor::WinNetworkLotEditor::new()))
}

/// Creates the IME candidate list window. `Window`'s own director also registers a class for this same CLSID; this one is the one that answers, see av_win's `ime::register`.
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_ime_candidate_list() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_ime::StyledIMECandidateList::new_win()))
}

/// Creates a knob window. The player-drive controls look up their knobs by child lookup for the knob interface (0x0bcbf1df).
// A class factory function pointer returns an `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class registry stores this as a fn returning Option")]
fn gzwin_knob() -> Option<WinObject> {
    Some(WinObject::Win(::av_ui::win_knob::WinKnob::new()))
}

fn gzwin_gen_transparent() -> Option<WinObject> {
    win_gen_transparent::create().map(WinObject::Win)
}

/// The scripted windows' `Window` factories (`av_win::com::add_cls`), so UI layouts can create them:
/// the 15 classes of [`scripted_window_com_director`] that make an object, in its `AddCls` order.
/// `BuildingFamilyChooser` and `BuildingChooser` (factories that return 0) stay absent, which is what
/// a layout sees for a class whose factory fails.
pub fn register_scripted_windows_with_gzwin() {
    av_win::com::add_cls(0xca1492ac, gzwin_advice_list);
    av_win::com::add_cls(0xca318388, gzwin_mini_map);
    av_win::com::add_cls(0xaa5d16a9, gzwin_aura_bar);
    av_win::com::add_cls(0xca5d3294, gzwin_alert_border);
    av_win::com::add_cls(win_text::CLSID_WINTEXT, gzwin_text);
    av_win::com::add_cls(0x28c5a41f, gzwin_map_view);
    av_win::com::add_cls(0xc918c6ff, gzwin_lot_configuration_chooser);
    av_win::com::add_cls(0x4918c704, gzwin_lot_configuration_editor);
    av_win::com::add_cls(0x29aad0f6, gzwin_network_lot_chooser);
    av_win::com::add_cls(0x29ab0142, gzwin_network_lot_editor);
    av_win::com::add_cls(0xc7a0e17e, gzwin_rci);
    av_win::com::add_cls(CLSID_WIN_TREND_BAR, gzwin_trend_bar);
    av_win::com::add_cls(win_gen_transparent::CLSID_WINGENTRANSPARENT, gzwin_gen_transparent);
    av_win::com::add_cls(0x2ac45173, gzwin_ime_candidate_list);
    av_win::com::add_cls(0xcbcbf1e0, gzwin_knob);
}
