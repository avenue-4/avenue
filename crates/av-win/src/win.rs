//! The base window type: a window is an `Rc` of a struct that embeds [`Window`] (the window's data) and implements [`WinInterface`].
//! The trait mirrors the window's virtual method table slot by slot (offsets in the method docs). Every slot has a default that runs the base implementation in [`base`]. A control overrides the slots its class overrides and calls `base::xxx(self, …)` where it needs the base behaviour. Calls made through the vtable are trait calls on `&dyn WinInterface`, so overrides are reached exactly where they are dispatched.
//! Ownership follows the COM reference counts: the parent's child list, the window manager's capture/focus/modal/mouse/main slots, message filters and key accelerators hold strong references. The parent and notification target pointers are weak.
//! Destruction runs [`Window`]'s `Drop`, which tears the window down with the vtable already reset to the base implementation (base `ChildDeleteAll`, base `Shutdown`, `CleanUpWindowReferences`, `RemoveWindowFromValidList`).
//! Window pointers inside messages are handles ([`Window::handle`]).

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use framework::math::Rect;

use crate::controls::file_browser::grid::WinGridOps;
use crate::controls::ime::{WinIMECandidateListInterface, WinIMECompositionInterface};
use crate::draw::{BufferInterface, DrawContextInterface};
use crate::flags::*;
use crate::ids;
use crate::key_accelerator::WinKeyAcceleratorInterface;
use crate::message::{Message, msg};
use crate::mgr::WindowManager;
use crate::rz::{Cursor, Keyboard, MessageTarget, SharedVariant};
use crate::services;
use crate::types::{Color, Point};
use framework::cast::*;

/// A reference to a window, as the original passes `WinInterface*`.
pub type WinRef = Rc<dyn WinInterface>;

/// Message filter: `DoMessage` is offered every message. A window offers each message to its filters first, passing itself and the message. The window manager's key filters get `DoMessage(None, envelope)`.
pub trait WinMessageFilter {
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool;
}
framework::interface_id!(dyn WinMessageFilter = crate::controls::dnd::IID_IGZWINMESSAGEFILTER);

/// The message hook a generic window forwards its messages to (set with `SetWinProc`). Both message methods default to returning false; implementers override either or both.
/// The generic window offers a message to `DoWinProcMessage` first and, when that returns false, its fields to `DoWinMsg`.
/// `win` is the window passed in (itself). Where messages carry pointers in p1/p2 (rects and flags of the generic-window layout, hit-test and paint messages), the Rust message carries the pointed-to data in [`Message::obj`] and `DoWinMsg` gets it as `obj`; see `controls::gen` for the payload of each message.
pub trait WinProcInterface {
    /// Implementers answer the `IUnknown` id (1) and the win-proc id (585653646).
    fn query_interface(&self, iid: u32) -> bool {
        iid == ids::IID_IGZUNKNOWN || iid == ids::IID_IGZWINPROC
    }
    /// Forwards a window message to the window's handler.
    /// Returns false by default.
    fn do_win_proc_message(&self, _win: &dyn WinInterface, _msg: &mut Message) -> bool {
        false
    }
    /// Dispatches a window message with its type and three parameters.
    /// `obj` is the message's pointer payload (see the trait docs).
    fn do_win_msg(
        &self,
        _win: &dyn WinInterface,
        _msg_type: u32,
        _p1: u64,
        _p2: u64,
        _p3: u64,
        _obj: Option<&crate::message::WinPayload>,
    ) -> bool {
        false
    }
    /// Only in Avenue (live play, [`redraw_skip`]): whether this procedure's answers to the generic window's paint
    /// messages (`PAINT_BEGIN`, `PAINT`, `PAINT_END`, through both methods above) are pure: they change nothing, leave
    /// the area to draw to as it is, and draw the same pixels whenever the window's state and the extra inputs this
    /// procedure hashes into `h` are the same. A procedure that leaves the paint messages unanswered (so the window
    /// paints its default look) returns true and hashes nothing. The default (false) keeps a generic window with this
    /// procedure painting every frame.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        false
    }
}
framework::interface_id!(dyn WinProcInterface = crate::ids::IID_IGZWINPROC);

thread_local! {
    static NEXT_HANDLE: Cell<u64> = const { Cell::new(1) };
}

fn next_handle() -> u64 {
    NEXT_HANDLE
        .try_with(|h| {
            let v = h.get();
            h.set(v + 1);
            v
        })
        .unwrap_or(u64::MAX)
}

/// The Window data (0x150 bytes in the original; offsets in the comments).
pub struct Window {
    st: RefCell<WinState>,
    handle: u64,
    self_weak: RefCell<Option<Weak<dyn WinInterface>>>,
    window_manager: RefCell<Weak<WindowManager>>,
    /// The manager's embedded keyboard.
    keyboard: RefCell<Option<Rc<Keyboard>>>,
    /// Child list, front (topmost) first.
    /// Copy-on-write while iterated.
    children: RefCell<Rc<Vec<WinRef>>>,
    parent: RefCell<Option<Weak<dyn WinInterface>>>,
    notification_target: RefCell<Option<Weak<dyn WinInterface>>>,
    /// The caption, as a string.
    caption: RefCell<String>,
    private_buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    buffer_to_draw_to: RefCell<Option<Rc<dyn BufferInterface>>>,
    draw_context: RefCell<Option<Rc<dyn DrawContextInterface>>>,
    /// The cursor shown over this window.
    cursor: RefCell<Option<Rc<Cursor>>>,
    /// The key accelerator for this window.
    key_accelerator: RefCell<Option<Rc<dyn WinKeyAcceleratorInterface>>>,
    /// Parameters keyed by id.
    params: RefCell<BTreeMap<u32, SharedVariant>>,
    /// Message filters attached to this window.
    filters: RefCell<Vec<Rc<dyn WinMessageFilter>>>,
    /// Filters removed while dispatching.
    filters_removed: RefCell<Vec<Rc<dyn WinMessageFilter>>>,
    /// The MessageTarget face (`this` in the original), made on the first the interface lookup.
    message_target: RefCell<Option<Rc<WinMessageTarget>>>,
}

/// Plain-data state of [`Window`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinState {
    id: u32,
    /// Area in screen coordinates.
    abs_area: Rect,
    /// Area in the coordinates of the buffer drawn to (the clip).
    area_to_draw_to: Rect,
    /// Copy of `area_to_draw_to` offset into the draw target.
    /// Used as the `OffsetAbsolute` and `ClipAbsolute` argument of `PlotComposite`.
    draw_area: Rect,
    /// The notification target pointer value (0 means null).
    /// The original keeps a raw pointer that nothing clears when the target dies: a post to it is
    /// dropped as invalid, never broadcast, and `SetParentWin` only replaces a null one.
    notification_target_handle: u64,
    /// Key equivalent, read by `GetKeyEquivalent` and zeroed by the constructor. It lies inside the caption's 40-byte string storage.
    key_equivalent: u32,
    /// Whether the window needs repainting.
    /// `InvalidateSelf` sets it, and private-buffer windows clear it.
    invalid: bool,
    /// Cleared when the buffer drawn to is the graphic system's own.
    /// Plot then skips `ExecutePlotStrategy`.
    own_buffer: bool,
    /// Whether a message-filter dispatch is running.
    in_filter_dispatch: bool,
    /// Fade-in and fade-out periods in milliseconds, default 500 and 500.
    fade_in_period: i32,
    fade_out_period: i32,
    /// Mouse-down offset, set by `set_mouse_down_offset`.
    mouse_down_offset: (i32, i32),
    /// Area relative to the parent (left, top, right, bottom).
    area: Rect,
    /// Area blitted to the parent's buffer (`recalc_blt_area`).
    blt_area: Rect,
    /// Window flag word, default 35075.
    flags: u32,
    instance_id: u32,
    /// Shade color, default -1.
    shade_color: u32,
    /// Fill color packed as 0x00RRGGBB.
    fill_color_rgb: u32,
    /// Only exists in Avenue (live play): the redraw skip's record of this window's last plot
    /// ([`redraw_skip`]).
    redraw: Option<redraw_skip::Record>,
}

impl WinState {
    /// Values a freshly constructed `Window` starts with.
    fn new() -> Self {
        Self {
            id: 0,
            abs_area: Rect::new(0, 0, 0, 0),
            area_to_draw_to: Rect::new(0, 0, 0, 0),
            draw_area: Rect::new(0, 0, 0, 0),
            notification_target_handle: 0,
            key_equivalent: 0,
            invalid: true,
            own_buffer: false,
            in_filter_dispatch: false,
            fade_in_period: 500,
            fade_out_period: 500,
            mouse_down_offset: (0, 0),
            area: Rect::new(0, 0, 0, 0),
            blt_area: Rect::new(0, 0, 0, 0),
            flags: DEFAULT_FLAGS,
            instance_id: 0,
            shade_color: u32::MAX,
            fill_color_rgb: 0,
            redraw: None,
        }
    }
}

impl Window {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

impl Window {
    /// Creates a window bound to the global window manager and its keyboard. Registration in the valid-window list happens in [`Window::attach`], once the object is behind an `Rc`.
    pub fn new() -> Window {
        let wm = services::wm();
        Self::new_with(wm.as_ref())
    }

    /// Creates a window bound to the given window manager, if any.
    pub fn new_with(wm: Option<&Rc<WindowManager>>) -> Window {
        Window {
            handle: next_handle(),
            self_weak: RefCell::new(None),
            window_manager: RefCell::new(wm.map(Rc::downgrade).unwrap_or_default()),
            keyboard: RefCell::new(wm.map(|m| m.get_keyboard())),
            st: RefCell::new(WinState::new()),
            children: RefCell::new(Rc::new(Vec::new())),
            parent: RefCell::new(None),
            notification_target: RefCell::new(None),
            caption: RefCell::new(String::new()),
            private_buffer: RefCell::new(None),
            buffer_to_draw_to: RefCell::new(None),
            draw_context: RefCell::new(None),
            cursor: RefCell::new(None),
            key_accelerator: RefCell::new(None),
            params: RefCell::new(BTreeMap::new()),
            filters: RefCell::new(Vec::new()),
            filters_removed: RefCell::new(Vec::new()),
            message_target: RefCell::new(None),
        }
    }

    /// The window's MessageTarget face (the interface lookup 0xe98b2f57), one object per window.
    pub fn message_target(&self) -> Rc<dyn MessageTarget> {
        let mut slot = self.message_target.borrow_mut();
        let face = slot.get_or_insert_with(|| {
            let me = self.self_weak.borrow().clone().unwrap_or_else(|| Weak::<Window>::new());
            Rc::new(WinMessageTarget(me))
        });
        face.clone()
    }

    /// Second half of construction: remembers `this` and does what the
    /// constructor's `windowManager->AddWindowToValidList(this)` does.
    pub fn attach(this: &WinRef) {
        let w = this.win();
        *w.self_weak.borrow_mut() = Some(Rc::downgrade(this));
        if let Some(m) = w.wm() {
            m.add_window_to_valid_list(this);
        }
    }

    /// Unique, never reused identity of this window (stands for the
    /// `WinInterface*` value in messages).
    pub fn handle(&self) -> u64 {
        self.handle
    }

    /// `this` as a strong reference (None while the window is being dropped).
    pub fn this(&self) -> Option<WinRef> {
        self.self_weak.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    pub fn wm(&self) -> Option<Rc<WindowManager>> {
        self.window_manager.borrow().upgrade()
    }

    pub fn flags(&self) -> u32 {
        self.rd(|s| s.flags)
    }

    /// Writes the flag word without `SetFlag`'s side effects.
    /// Some places write the flag bytes directly.
    pub fn set_flags_raw(&self, v: u32) {
        self.upd(|s| s.flags = v);
    }

    pub fn area(&self) -> Rect {
        self.rd(|s| s.area)
    }

    pub fn abs_area(&self) -> Rect {
        self.rd(|s| s.abs_area)
    }

    /// Snapshot of the child list (front first). Holding it is the
    /// equivalent of `lock_child_list_read`.
    pub fn children(&self) -> Rc<Vec<WinRef>> {
        self.children.borrow().clone()
    }

    pub fn parent(&self) -> Option<WinRef> {
        self.parent.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    pub fn parent_handle(&self) -> Option<u64> {
        self.parent().map(|p| p.win().handle())
    }

    /// The notification target pointer value (0 means null), alive or not.
    pub fn notification_target_handle(&self) -> u64 {
        self.rd(|s| s.notification_target_handle)
    }

    fn store_notification_target(&self, target: Option<&WinRef>) {
        *self.notification_target.borrow_mut() = target.map(Rc::downgrade);
        {
            let v = handle_of(target);
            self.upd(|s| s.notification_target_handle = v);
        };
    }

    pub fn notification_target(&self) -> Option<WinRef> {
        self.notification_target.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    pub fn private_buffer_ref(&self) -> Option<Rc<dyn BufferInterface>> {
        self.private_buffer.borrow().clone()
    }

    pub fn buffer_to_draw_to_ref(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer_to_draw_to.borrow().clone()
    }

    pub fn draw_context_ref(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.draw_context.borrow().clone()
    }

    pub fn is_invalid(&self) -> bool {
        self.rd(|s| s.invalid)
    }

    pub fn caption_string(&self) -> String {
        self.caption.borrow().clone()
    }

    pub fn fill_color_rgb_raw(&self) -> u32 {
        self.rd(|s| s.fill_color_rgb)
    }

    pub fn shade_color_raw(&self) -> u32 {
        self.rd(|s| s.shade_color)
    }

    pub fn mouse_down_offset(&self) -> (i32, i32) {
        self.rd(|s| s.mouse_down_offset)
    }

    /// `set_mouse_down_offset` (non-virtual)
    pub fn set_mouse_down_offset(&self, x: i32, y: i32) {
        {
            let v = (x, y);
            self.upd(|s| s.mouse_down_offset = v);
        };
    }

    pub fn blt_area(&self) -> Rect {
        self.rd(|s| s.blt_area)
    }

    pub fn draw_area(&self) -> Rect {
        self.rd(|s| s.draw_area)
    }

    /// The area-to-draw-to rect, read as a field.
    /// Controls' `Paint` reads it directly, not through `GetAreaToDrawTo`.
    pub fn area_to_draw_to(&self) -> Rect {
        self.rd(|s| s.area_to_draw_to)
    }

    pub fn cursor_ref(&self) -> Option<Rc<Cursor>> {
        self.cursor.borrow().clone()
    }

    /// Direct access to the private buffer slot, for code that assigns it without going through `PrivateBuffer()` (such as the fade temporary window's buffer steal).
    pub fn private_buffer_cell(&self) -> &RefCell<Option<Rc<dyn BufferInterface>>> {
        &self.private_buffer
    }

    /// Sets the needs-repaint flag directly, for subclasses that write it themselves.
    pub fn set_invalid_raw(&self, v: bool) {
        self.upd(|s| s.invalid = v);
    }

    /// Writes the area-to-draw-to rect directly.
    pub fn set_area_to_draw_to_raw(&self, r: Rect) {
        self.upd(|s| s.area_to_draw_to = r);
    }

    /// Writes the relative area without `SetArea`'s side effects.
    pub fn set_area_raw(&self, r: Rect) {
        self.upd(|s| s.area = r);
    }

    /// Whether a message-filter dispatch is running.
    pub fn in_filter_dispatch(&self) -> bool {
        self.rd(|s| s.in_filter_dispatch)
    }
}

impl Default for Window {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Window {
    /// `Window::`~Window with the vtable reset to Window: `ChildDeleteAll`,
    /// Shutdown, `CleanUpWindowReferences`, `RemoveWindowFromValidList`.
    fn drop(&mut self) {
        let this: &dyn WinInterface = self;
        base::child_delete_all(this);
        base::shutdown(this);
        if let Some(m) = self.wm() {
            m.clean_up_window_references_handle(self.handle, self.notification_target());
            m.remove_window_from_valid_list_handle(self.handle);
        }
    }
}

/// Builds the `Rc`, then [`Window::attach`]es it: the Rust form of
/// `new WinXxx()` (the C++ constructor registers with the manager).
pub fn finish_new<T: WinInterface>(obj: T) -> Rc<T> {
    let rc = Rc::new(obj);
    let dynrc: WinRef = rc.clone();
    Window::attach(&dynrc);
    rc
}

/// Implements the three plumbing methods of [`WinInterface`] for a type whose
/// Window data is reachable through the given field path.
#[macro_export]
macro_rules! impl_win_plumbing {
    ($($field:ident).+) => {
        fn win(&self) -> &$crate::win::Window {
            &self.$($field).+
        }
        fn as_win(&self) -> &dyn $crate::win::WinInterface {
            self
        }
    };
}

/// The `Rc` of a window as WinInterface. Implemented for every sized window by the blanket impl below,
/// so a class writes nothing; the receiver is `self: Rc<Self>`, callable on a `WinRef`.
pub trait WinUpcast {
    /// The window as WinInterface.
    fn into_win(self: Rc<Self>) -> WinRef;
}

impl<T: WinInterface> WinUpcast for T {
    fn into_win(self: Rc<Self>) -> WinRef {
        self
    }
}

/// The window's message-target face. The window answers the message-target interface with itself, and its `DoMessage` is the window's own.
/// The port keeps one such object per window so the face has a single identity, as a window does (a message server's `RemoveNotification` finds what `AddNotification` stored). It holds the window weakly.
struct WinMessageTarget(Weak<dyn WinInterface>);

impl MessageTarget for WinMessageTarget {
    fn do_message(&self, msg: &mut Message) -> bool {
        self.0.upgrade().is_some_and(|w| w.do_message(msg))
    }
}

/// Hands back `typed`, the answer of one of the typed interface accessors of [`WinInterface`] for the
/// window `this`. Debug builds check that it agrees with the class's interface ID table, so a
/// derived class that lists an interface without overriding its accessor is caught at once.
pub(crate) fn typed_face<I: framework::object::InterfaceId + ?Sized>(
    this: &WinRef,
    typed: Option<Rc<I>>,
) -> Option<Rc<I>> {
    debug_assert_eq!(
        typed.is_some(),
        this.query_interface(I::IID),
        "typed window accessor disagrees with the interface ID table"
    );
    typed
}

/// The interface IDs a window class answers, as one declarative list in the order they are checked, inside the class's `impl WinInterface` block:
/// ```ignore
/// impl IGZWin for GZWinBtn {
///     // the class's own interfaces, then the base window's
///     av_win::win_interface_ids! { GZWinBtn { dyn IGZWinBtn } }
/// }
/// impl IGZWin for GZWinDragAndDropManager {
///     // no base-window chain: the class answers its own list only
///     av_win::win_interface_ids! { GZWinDragAndDropManager: only { dyn IGZWin, dyn IGZWinMessageFilter, iid IID_IGZSYSTEMSERVICE } }
/// }
/// ```
/// It defines [`WinInterface::interface_ids`] and [`WinInterface::class_interface_ids`]: the list's IDs in order, then [`base::IIDS`] unless the head says `only`. [`WinInterface::query_interface`] reads that table, which is how a window made from a UI script is matched against the interface ID the script's caller names.
/// Arms: `dyn I` is the ID of the interface `I`; `iid X` is an ID the class answers for which there is no interface type (the comment at the arm says why).
/// The typed way to reach an interface of a window is its accessor on [`WinInterface`] (`as_gen_win`, `as_text_edit_win`, ...), which the class overrides next to this list.
#[macro_export]
macro_rules! win_interface_ids {
    ($ty:ty : only { $($rest:tt)* }) => {
        fn interface_ids(&self) -> &'static [u32] {
            $crate::win_interface_ids!(@iids [] $($rest)*)
        }
        fn class_interface_ids() -> &'static [u32] where Self: Sized {
            $crate::win_interface_ids!(@iids [] $($rest)*)
        }
    };
    ($ty:ty { $($rest:tt)* }) => {
        fn interface_ids(&self) -> &'static [u32] {
            $crate::win_interface_ids!(@iids [] $($rest)* , @base)
        }
        fn class_interface_ids() -> &'static [u32] where Self: Sized {
            $crate::win_interface_ids!(@iids [] $($rest)* , @base)
        }
    };
    // the ID table: the arms' IDs in order, then the base window's when the list ends with `@base`
    (@iids [$($acc:expr),*] $(,)?) => { &[$($acc),*] };
    (@iids [$($acc:expr),*] , @base) => {
        &[$($acc,)* $crate::ids::IID_GZWIN_BASE, $crate::ids::IID_IGZUNKNOWN, $crate::ids::IID_IGZWIN]
    };
    (@iids [$($acc:expr),*] @base) => {
        &[$($acc,)* $crate::ids::IID_GZWIN_BASE, $crate::ids::IID_IGZUNKNOWN, $crate::ids::IID_IGZWIN]
    };
    (@iids [$($acc:expr),*] iid $id:expr $(, $($rest:tt)*)?) => {
        $crate::win_interface_ids!(@iids [$($acc,)* $id] $($($rest)*)?)
    };
    (@iids [$($acc:expr),*] dyn $i:path $(, $($rest:tt)*)?) => {
        $crate::win_interface_ids!(@iids [$($acc,)* <dyn $i as ::framework::object::InterfaceId>::IID] $($($rest)*)?)
    };
}

/// The av_win control class behind a window, for the helpers that hand out the concrete control
/// (`controls::btn::as_btn` and the others): the C pattern (1) of docs/ARCHITECTURE.md
/// "Type-safe seams", a vtable slot ([`WinInterface::win_class`]) the class answers with itself. The
/// helpers first ask the interface lookup for the control's IID, as the original's casts do.
#[derive(Clone, Copy)]
pub enum WinClass<'a> {
    LineInput(&'a crate::controls::line_input::WinLineInput),
    ToolTip(&'a crate::controls::tooltip::WinToolTip),
    TreeView(&'a crate::controls::tree_view::WinTreeView),
    DragAndDropManager(&'a crate::controls::dnd::WinDragAndDropManager),
    TextEdit(&'a crate::controls::text_edit::WinTextEdit),
    PieMenu(&'a crate::controls::pie_menu::WinPieMenu),
    ListBox(&'a crate::controls::list_box::WinListBox),
    Gen(&'a crate::controls::r#gen::WinGen),
    GenTitleBar(&'a crate::controls::r#gen::WinGenTitleBar),
    Custom(&'a crate::controls::custom::WinCustom),
    OptGrp(&'a crate::controls::opt_grp::WinOptGrp),
    Grid(&'a crate::controls::grid::WinGrid),
    Scrollbar2(&'a crate::controls::scrollbar2::WinScrollbar2),
    Scrollbar(&'a crate::controls::scrollbar::WinScrollbar),
    GenDlg(&'a crate::controls::gen_dlg::WinGenDlg),
    Combo(&'a crate::controls::combo::WinCombo),
    MsgBox(&'a crate::controls::msg_box::WinMsgBox),
    Spinner(&'a crate::controls::spinner::WinSpinner),
    FolderRow(&'a crate::controls::folders::WinFolderRow),
    Folders(&'a crate::controls::folders::WinFolders),
    Text(&'a crate::controls::text::WinText),
    Dlg(&'a crate::controls::dlg::WinDlg),
    Btn(&'a crate::controls::btn::WinBtn),
    Outline(&'a crate::controls::outline::WinOutline),
    TextTicker(&'a crate::controls::text_ticker::WinTextTicker),
    IMECandidateList(&'a crate::controls::ime::candidate_list::WinIMECandidateList),
    IMEComposition(&'a crate::controls::ime::composition::WinIMEComposition),
    FileBrowser(&'a crate::controls::file_browser::WinFileBrowser),
    Graph(&'a crate::controls::graph::WinGraph),
    LineGraph(&'a crate::controls::graph::line::WinLineGraph),
    BarGraph(&'a crate::controls::graph::bar::WinBarGraph),
    ScatterGraph(&'a crate::controls::graph::scatter::WinScatterGraph),
    PieGraph(&'a crate::controls::graph::pie::WinPieGraph),
    Slider(&'a crate::controls::slider::WinSlider),
    HTML(&'a crate::html::WinHTML),
    #[cfg(feature = "script")]
    LuaScriptView(&'a crate::lua_script::WinLuaScriptView),
    #[cfg(feature = "script")]
    LuaScriptViewGeneral(&'a crate::lua_script::WinLuaScriptViewGeneral),
}

/// The concrete control behind a window: `Some(&T)` when its [`WinInterface::win_class`] is the `$v`
/// variant. Each control class answers with its own variant, so no interface ID is consulted.
#[macro_export]
macro_rules! win_class_as {
    ($w:expr, $v:ident) => {{
        let w: &dyn $crate::win::WinInterface = $w;
        match w.win_class() {
            ::core::option::Option::Some($crate::win::WinClass::$v(x)) => ::core::option::Option::Some(x),
            _ => ::core::option::Option::None,
        }
    }};
}

/// A borrowed ordering callback for `sort_children`.
type LessFn<'a> = &'a dyn Fn(&WinRef, &WinRef) -> bool;

/// WinInterface. Slot offsets are those of the Window vtable.
pub trait WinInterface: Any + WinUpcast {
    /// The Window part of the object.
    fn win(&self) -> &Window;
    fn as_win(&self) -> &dyn WinInterface;

    /// Whether the window answers the interface ID `iid`, from the class's ID table
    /// ([`win_interface_ids!`](crate::win_interface_ids)). The base window answers [`base::IIDS`].
    fn query_interface(&self, iid: u32) -> bool {
        self.interface_ids().contains(&iid)
    }
    /// The interface IDs the window answers, in the order they are checked: what
    /// [`win_interface_ids!`](crate::win_interface_ids) lists; the default is the base window's
    /// ([`base::IIDS`]).
    fn interface_ids(&self) -> &'static [u32] {
        base::IIDS
    }
    /// [`interface_ids`](WinInterface::interface_ids) without an object (for the class helpers a derived
    /// class's check chains to, e.g. `controls::gen::base::query_interface`).
    fn class_interface_ids() -> &'static [u32]
    where
        Self: Sized,
    {
        base::IIDS
    }

    // Typed interface accessors: the class (stock or derived) that answers the interface hands
    // itself out; every class that lists the interface in its face table overrides the accessor.
    /// The window as its bitmap interface, when its class provides one.
    fn as_bmp_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::bmp::WinBMPInterface>> {
        None
    }
    /// The window as its dialog interface, when its class provides one.
    fn as_dlg_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::dlg::WinDlgInterface>> {
        None
    }
    /// The window as its flat-rectangle interface, when its class provides one.
    fn as_flat_rect_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::flat_rect::WinFlatRectInterface>> {
        None
    }
    /// The window as its generic-window interface, when its class provides one.
    fn as_gen_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::r#gen::WinGenInterface>> {
        None
    }
    /// The window as its generic-dialog interface, when its class provides one.
    fn as_gen_dlg_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::gen_dlg::WinGenDlgInterface>> {
        None
    }
    /// The window as its graph interface, when its class provides one.
    fn as_graph(self: Rc<Self>) -> Option<Rc<dyn crate::controls::graph::GraphInterface>> {
        None
    }
    /// The window as its bar-graph interface, when its class provides one.
    fn as_bar_graph(self: Rc<Self>) -> Option<Rc<dyn crate::controls::graph::bar::BarGraphInterface>> {
        None
    }
    /// The window as its line-graph interface, when its class provides one.
    fn as_line_graph(self: Rc<Self>) -> Option<Rc<dyn crate::controls::graph::line::LineGraphInterface>> {
        None
    }
    /// The window as its pie-graph interface, when its class provides one.
    fn as_pie_graph(self: Rc<Self>) -> Option<Rc<dyn crate::controls::graph::pie::PieGraphInterface>> {
        None
    }
    /// The window as its scatter-graph interface, when its class provides one.
    fn as_scatter_graph(self: Rc<Self>) -> Option<Rc<dyn crate::controls::graph::scatter::ScatterGraphInterface>> {
        None
    }
    /// The window as its grid interface, when its class provides one.
    fn as_grid_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::grid::WinGridInterface>> {
        None
    }
    /// The window as its text interface, when its class provides one.
    fn as_text_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::text::WinTextInterface>> {
        None
    }
    /// The window as its text-edit interface, when its class provides one.
    fn as_text_edit_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::text_edit::WinTextEditInterface>> {
        None
    }
    /// The window as its list-box interface, when its class provides one.
    fn as_list_box_win(self: Rc<Self>) -> Option<Rc<dyn crate::controls::list_box::WinListBoxInterface>> {
        None
    }
    /// The message filter the window offers for itself, when its class provides one.
    fn as_message_filter(self: Rc<Self>) -> Option<Rc<dyn WinMessageFilter>> {
        None
    }

    /// The av_win control class this window is ([`WinClass`]); None for every other window.
    fn win_class(&self) -> Option<WinClass<'_>> {
        None
    }

    /// The WinIMECompositionInterface subobject of a WinIMEComposition (and derived classes):
    /// what the interface lookup (717507216) hands out after `query_interface` said yes.
    fn ime_composition_face(&self) -> Option<&dyn WinIMECompositionInterface> {
        None
    }
    /// The WinIMECandidateListInterface subobject (the interface lookup (717507219)).
    fn ime_candidate_list_face(&self) -> Option<&dyn WinIMECandidateListInterface> {
        None
    }
    /// The WinGridInterface operations of a grid class (the interface lookup (`IID_IGZWINGRID`)).
    fn grid_ops_face(&self) -> Option<&dyn WinGridOps> {
        None
    }

    // The slots one control calls on another after an interface lookup, each on the class that
    // implements it (the borrowed form of the face, for the controls that only need these few
    // slots; their tests answer them with small doubles).

    /// WinTextEdit's scrollbar after the interface lookup (1630689837): `SetValue`, `GetValue`,
    /// `SetMinMax`, `SetLineAndPageCount`, `ImageSetup` of WinScrollbarInterface.
    fn scrollbar_ops_face(&self) -> Option<&dyn crate::controls::text_edit::WinScrollbarOps> {
        None
    }
    /// WinGrid's scrollbars after the interface lookup (1630689837) (the same WinScrollbarInterface slots).
    fn grid_scrollbar_face(&self) -> Option<&dyn crate::controls::grid::GridScrollbar> {
        None
    }
    /// The grid's in-place editor after the interface lookup: `GetText` and
    /// `SetText` of the text edit interface.
    fn grid_text_edit_face(&self) -> Option<&dyn crate::controls::grid::GridTextEdit> {
        None
    }
    /// The `SetFont` the dialog Add helpers call after their interface lookup:
    /// list box, combo, text edit (main vtables), and line input.
    fn set_font_face(&self) -> Option<&dyn crate::controls::gen_dlg::ControlSetFont> {
        None
    }
    /// The `SetText(const char*, unsigned, bool)` method of a text edit control, as added by the generic dialog's `AddTextEdit`.
    fn text_edit_set_text_bytes_face(&self) -> Option<&dyn crate::controls::gen_dlg::TextEditSetTextBytes> {
        None
    }
    /// The text edit's SetText(const string, bool), used by `WinUtils::SetEditText`.
    fn text_edit_set_text_face(&self) -> Option<&dyn crate::controls::utils::WinTextEditSetText> {
        None
    }
    /// The spinner's SetValue(int), used by `WinUtils::SetSpinnerValue`.
    fn spinner_set_value_face(&self) -> Option<&dyn crate::controls::utils::WinSpinnerSetValue> {
        None
    }

    /// Handles a message passed as a `Message`.
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self.as_win(), m)
    }
    /// Initializes the window.
    fn init(&self) -> bool {
        base::init(self.as_win())
    }
    /// Shuts the window down.
    fn shutdown(&self) -> bool {
        base::shutdown(self.as_win())
    }
    /// Returns the window manager.
    fn get_window_manager(&self) -> Option<Rc<WindowManager>> {
        self.win().wm()
    }
    /// Sets the window manager, held as a weak reference.
    /// Returns true when a window manager is given.
    fn set_window_manager(&self, wm: Option<&Rc<WindowManager>>) -> bool {
        *self.win().window_manager.borrow_mut() = wm.map(Rc::downgrade).unwrap_or_default();
        wm.is_some()
    }
    /// Returns the keyboard.
    fn get_keyboard(&self) -> Option<Rc<Keyboard>> {
        self.win().keyboard.borrow().clone()
    }
    /// Sets the keyboard.
    /// Returns true when a keyboard is given.
    fn set_keyboard(&self, kb: Option<Rc<Keyboard>>) -> bool {
        let some = kb.is_some();
        *self.win().keyboard.borrow_mut() = kb;
        some
    }
    /// Returns the main window, asked of the window manager.
    fn get_main_window(&self) -> Option<WinRef> {
        self.win().wm().and_then(|m| m.get_main_window())
    }
    /// Returns the parent window.
    fn get_parent_win(&self) -> Option<WinRef> {
        self.win().parent()
    }
    /// Sets the parent window.
    fn set_parent_win(&self, parent: Option<&WinRef>) -> bool {
        base::set_parent_win(self.as_win(), parent)
    }
    /// Returns the number of children.
    fn get_child_count(&self) -> u32 {
        self.win().children.borrow().len().trunc::<u32>()
    }
    /// Adds a child window.
    fn child_add(&self, child: &WinRef) -> bool {
        base::child_add_absolute(self.as_win(), child)
    }
    /// Removes a child window.
    fn child_remove(&self, child: &WinRef) -> bool {
        base::child_remove_absolute(self.as_win(), child)
    }
    /// Deletes a child window by asking the window manager to destroy it.
    fn child_delete(&self, child: &WinRef) -> bool {
        self.win().wm().is_some_and(|m| m.destroy_window(child))
    }
    /// Deletes a child window, using absolute child handling.
    fn child_delete_absolute(&self, child: &WinRef) -> bool {
        base::child_delete_absolute(self.as_win(), child)
    }
    /// Deletes all child windows.
    fn child_delete_all(&self) -> bool {
        base::child_delete_all(self.as_win())
    }
    /// Returns true when the given window is a child.
    fn child_exists(&self, child: &WinRef) -> bool {
        base::child_exists(self.as_win(), child)
    }
    /// Returns true when a child with the given ID exists.
    fn child_exists_id(&self, id: u32) -> bool {
        self.win().children().iter().any(|c| c.get_id() == id)
    }
    /// Returns true when the given window is in this window's parent chain.
    fn is_win_in_parent_chain(&self, w: &WinRef) -> bool {
        base::is_win_in_parent_chain(self.as_win(), w.win().handle())
    }
    /// Returns true when the given window is in this window's child chain.
    fn is_win_in_child_chain(&self, w: &WinRef) -> bool {
        base::is_win_in_child_chain(self.as_win(), w.win().handle())
    }
    /// Moves this window to the front, by asking the parent.
    fn pull_to_front(&self) -> bool {
        match (self.win().parent(), self.win().this()) {
            (Some(p), Some(t)) => p.child_to_front(&t),
            _ => false,
        }
    }
    /// Moves this window to the back, by asking the parent.
    fn send_to_back(&self) -> bool {
        match (self.win().parent(), self.win().this()) {
            (Some(p), Some(t)) => p.child_to_back(&t),
            _ => false,
        }
    }
    /// Moves the child window to the front.
    fn child_to_front(&self, child: &WinRef) -> bool {
        base::child_to_front(self.as_win(), child)
    }
    /// Moves the child with the given ID to the front.
    /// Finds the child with `get_child_window_from_id`.
    fn child_to_front_id(&self, id: u32) -> bool {
        match self.get_child_window_from_id(id) {
            Some(c) => self.child_to_front(&c),
            None => false,
        }
    }
    /// Moves the child window to the back.
    fn child_to_back(&self, child: &WinRef) -> bool {
        base::child_to_back(self.as_win(), child)
    }
    /// Moves the child window one step toward the front.
    fn child_step_front(&self, child: &WinRef) -> bool {
        base::child_step_front(self.as_win(), child)
    }
    /// Moves the child window one step toward the back.
    fn child_step_back(&self, child: &WinRef) -> bool {
        base::child_step_back(self.as_win(), child)
    }
    /// Moves this window relative to the other window, using the parent.
    /// The bool before is passed through.
    fn move_relative_to(&self, other: &WinRef, before: bool) -> bool {
        match (self.get_parent_win(), self.win().this()) {
            (Some(p), Some(t)) => p.child_move_relative(&t, other, before),
            _ => false,
        }
    }
    /// Moves the child relative to another window.
    fn child_move_relative(&self, child: &WinRef, other: &WinRef, before: bool) -> bool {
        base::child_move_relative(self.as_win(), child, other, before)
    }
    /// Enumerates the children, calling the callback with (parent, child ID, child).
    /// For an iid other than the window interface only children answering it are visited.
    /// Returns true when every callback returned true; false when there are no children.
    fn enum_children(&self, iid: u32, f: &mut dyn FnMut(&dyn WinInterface, u32, &WinRef) -> bool) -> bool {
        base::enum_children(self.as_win(), iid, f)
    }
    /// Sorts the children with the given less function.
    /// `include_fixed` controls whether fixed children are included.
    fn sort_children(&self, less: Option<LessFn<'_>>, include_fixed: bool) -> bool {
        base::sort_children(self.as_win(), less, include_fixed)
    }
    /// Returns the child with the given ID.
    fn get_child_window_from_id(&self, id: u32) -> Option<WinRef> {
        self.win().children().iter().find(|c| c.get_id() == id).cloned()
    }
    /// Returns the child with the given ID, searching recursively.
    fn get_child_window_from_id_recursive(&self, id: u32) -> Option<WinRef> {
        base::get_child_window_from_id_recursive(self.as_win(), id)
    }
    /// Returns the child with that ID if it answers `iid`.
    fn get_child_as(&self, id: u32, iid: u32) -> Option<WinRef> {
        self.get_child_window_from_id(id).filter(|c| c.query_interface(iid))
    }
    /// Returns the child with that ID if it answers `iid`, searching recursively.
    fn get_child_as_recursive(&self, id: u32, iid: u32) -> Option<WinRef> {
        self.get_child_window_from_id_recursive(id).filter(|c| c.query_interface(iid))
    }
    /// Returns the window at the given point, asked of the window manager.
    fn get_window_from_point(&self, x: i32, y: i32) -> Option<WinRef> {
        self.win().wm().and_then(|m| m.get_window_from_point(x, y))
    }
    /// Returns the child window at the given screen coordinates.
    fn get_child_window_from_point(&self, x: i32, y: i32) -> Option<WinRef> {
        base::get_child_window_from_point(self.as_win(), x, y, false)
    }
    /// Returns the child window at the given cursor point.
    /// Skips flag 0x200000.
    fn get_child_window_from_cursor_point(&self, x: i32, y: i32) -> Option<WinRef> {
        base::get_child_window_from_point(self.as_win(), x, y, true)
    }
    /// Returns the width of `area`.
    fn get_w(&self) -> i32 {
        let a = self.win().rd(|s| s.area);
        a.right - a.left
    }
    /// Returns the height of `area`.
    fn get_h(&self) -> i32 {
        let a = self.win().rd(|s| s.area);
        a.bottom - a.top
    }
    /// Returns the left edge of `area`.
    fn get_l(&self) -> i32 {
        self.win().rd(|s| s.area).left
    }
    /// Returns the top edge of `area`.
    fn get_t(&self) -> i32 {
        self.win().rd(|s| s.area).top
    }
    /// Returns the right edge of `area`.
    fn get_r(&self) -> i32 {
        self.win().rd(|s| s.area).right
    }
    /// Returns the bottom edge of `area`.
    fn get_b(&self) -> i32 {
        self.win().rd(|s| s.area).bottom
    }
    /// `GetArea()`: relative to the parent
    fn get_area(&self) -> Rect {
        self.win().rd(|s| s.area)
    }
    /// `GetAreaAbsolute()`: screen coordinates
    fn get_area_absolute(&self) -> Rect {
        self.win().rd(|s| s.abs_area)
    }
    /// SetW(int): SetArea(l, t, l + w, b)
    fn set_w(&self, w: i32) {
        let a = self.get_area();
        self.set_area(a.left, a.top, a.left + w, a.bottom);
    }
    /// SetH(int)
    fn set_h(&self, h: i32) {
        let a = self.get_area();
        self.set_area(a.left, a.top, a.right, a.top + h);
    }
    /// SetSize(int, int)
    fn set_size(&self, w: i32, h: i32) {
        let a = self.get_area();
        self.set_area(a.left, a.top, a.left + w, a.top + h);
    }
    /// SetArea(int l, int t, int r, int b)
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(self.as_win(), l, t, r, b);
    }
    /// SetArea(a rect)
    fn set_area_rect(&self, r: &Rect) {
        self.set_area(r.left, r.top, r.right, r.bottom);
    }
    /// WinMoveTo(x, y)
    fn win_move_to(&self, x: i32, y: i32) {
        let a = self.win().rd(|s| s.area);
        self.set_area(x, y, a.right + x - a.left, a.bottom + y - a.top);
    }
    /// WinOffset(dx, dy)
    fn win_offset(&self, dx: i32, dy: i32) {
        let a = self.win().rd(|s| s.area);
        self.set_area(a.left + dx, a.top + dy, dx + a.right, dy + a.bottom);
    }
    /// FitRectToWindow(a rect, int margin)
    fn fit_rect_to_window(&self, r: &mut Rect, margin: i32) -> bool {
        base::fit_rect_to_window(self.as_win(), r, margin)
    }
    /// ScreenToWindowCoordinates(int&, int&)
    fn screen_to_window_coordinates(&self, x: &mut i32, y: &mut i32) {
        let (mut ox, mut oy) = (0, 0);
        self.window_to_screen_coordinates(&mut ox, &mut oy);
        *x -= ox;
        *y -= oy;
    }
    /// WindowToScreenCoordinates(int&, int&): adds the absolute origin
    fn window_to_screen_coordinates(&self, x: &mut i32, y: &mut i32) {
        let a = self.win().rd(|s| s.abs_area);
        *x += a.left;
        *y += a.top;
    }
    /// WindowToWindowCoordinates(other: Option<&`WinRef`>, int&, int&)
    fn window_to_window_coordinates(&self, other: Option<&WinRef>, x: &mut i32, y: &mut i32) -> bool {
        match other {
            None => false,
            Some(o) => {
                self.window_to_screen_coordinates(x, y);
                o.screen_to_window_coordinates(x, y);
                true
            }
        }
    }
    /// IsPointInWindowScreenCoordinates(x, y)
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        base::is_point_in_window_screen_coordinates(self.as_win(), x, y)
    }
    /// `GetID()`
    fn get_id(&self) -> u32 {
        self.win().rd(|s| s.id)
    }
    /// SetID(unsigned int)
    fn set_id(&self, id: u32) {
        self.win().upd(|s| s.id = id);
    }
    /// `GetInstanceID()`
    fn get_instance_id(&self) -> u32 {
        self.win().rd(|s| s.instance_id)
    }
    /// SetInstanceID(unsigned int)
    fn set_instance_id(&self, id: u32) -> bool {
        self.win().upd(|s| s.instance_id = id);
        true
    }
    /// GetFlag(mask): `(flags & mask) != 0`
    fn get_flag(&self, mask: u32) -> bool {
        self.win().rd(|s| s.flags) & mask != 0
    }
    /// SetFlag(mask, bool)
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        base::set_flag(self.as_win(), mask, on)
    }
    /// `ShowWindow()`
    fn show_window(&self) -> bool {
        base::show_window(self.as_win())
    }
    /// `HideWindow()`
    fn hide_window(&self) -> bool {
        base::hide_window(self.as_win())
    }
    /// `IsVisible()`: GetFlag(1)
    fn is_visible(&self) -> bool {
        self.get_flag(VISIBLE)
    }
    /// `IsEnabled()`: GetFlag(2)
    fn is_enabled(&self) -> bool {
        self.get_flag(ENABLED)
    }
    /// `GetCaption()`
    fn get_caption(&self) -> String {
        self.win().caption.borrow().clone()
    }
    /// SetCaption(a string)
    fn set_caption(&self, caption: &str) {
        base::set_caption(self.as_win(), caption);
    }
    /// `GetKeyboardAccelerator()`
    fn get_keyboard_accelerator(&self) -> Option<Rc<dyn WinKeyAcceleratorInterface>> {
        self.win().key_accelerator.borrow().clone()
    }
    /// SetKeyboardAccelerator(a key accelerator)
    fn set_keyboard_accelerator(&self, acc: Option<Rc<dyn WinKeyAcceleratorInterface>>) {
        *self.win().key_accelerator.borrow_mut() = acc;
    }
    /// AccelerateKeyboardMsg(message): hands the message to the key accelerator
    fn accelerate_keyboard_msg(&self, m: &mut Message) -> bool {
        let acc = self.win().key_accelerator.borrow().clone();
        match acc {
            Some(a) => a.process_accelerator(m),
            None => false,
        }
    }
    /// `GetKeyEquivalent()`
    fn get_key_equivalent(&self) -> u32 {
        self.win().rd(|s| s.key_equivalent)
    }
    /// SetKeyEquivalent(unsigned int)
    fn set_key_equivalent(&self, k: u32) {
        self.win().upd(|s| s.key_equivalent = k);
    }
    /// CheckKeyEquivalent(key, mods): `MakeKeyEquivalent(key, mods) == keyEquivalent`
    fn check_key_equivalent(&self, key: u32, mods: u32) -> bool {
        self.make_key_equivalent(key, mods) == self.win().rd(|s| s.key_equivalent)
    }
    /// MakeKeyEquivalent(key, mods): `mods << 16 | (u16)key`
    fn make_key_equivalent(&self, key: u32, mods: u32) -> u32 {
        mods << 16 | (key & 0xFFFF)
    }
    /// IsChildKeyEquivalent(key, mods): first child whose `CheckKeyEquivalent` matches
    fn is_child_key_equivalent(&self, key: u32, mods: u32) -> Option<WinRef> {
        self.win().children().iter().find(|c| c.check_key_equivalent(key, mods)).cloned()
    }
    /// ProcessCursorMessage(message)
    fn process_cursor_message(&self, m: &mut Message) -> bool {
        base::process_cursor_message(self.as_win(), m)
    }
    /// `UpdateCursor()`
    fn update_cursor(&self) -> bool {
        base::update_cursor(self.as_win())
    }
    /// SetCursor(a cursor, bool update)
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        *self.win().cursor.borrow_mut() = cursor;
        if update { self.update_cursor() } else { false }
    }
    /// SetNotificationTarget(a window)
    fn set_notification_target(&self, target: Option<&WinRef>) {
        self.win().store_notification_target(target);
    }
    /// `GetNotificationTarget()`
    fn get_notification_target(&self) -> Option<WinRef> {
        self.win().notification_target()
    }
    /// `Paint()`: the base window paints nothing.
    fn on_paint(&self) -> bool {
        true
    }
    /// Only in Avenue (live play, [`redraw_skip`]): the screen areas (absolute logical pixels, pushed to `out`) this
    /// window's own `Paint` can write when it draws straight on the screen, or false for its whole area. A window
    /// that paints nothing on the screen (an application window that only counts frames) returns true with nothing,
    /// so its plot is no write over the windows inside it.
    fn paint_screen_areas(&self, _out: &mut Vec<Rect>) -> bool {
        false
    }
    /// Only in Avenue (live play, [`redraw_skip`]): whether this window's own `Paint` draws the same pixels whenever
    /// its window state (areas, flags, shade, buffers) and the extra inputs it hashes into `h` are the same, so a
    /// clean window can be skipped like a plain container. The default (false) never skips a painting window.
    fn paint_state(&self, _h: &mut std::hash::DefaultHasher) -> bool {
        false
    }
    fn plot(&self) -> bool {
        base::plot(self.as_win())
    }
    fn calc_absolute_area(&self) {
        base::calc_absolute_area(self.as_win());
    }
    fn invalidate_self(&self) {
        self.win().upd(|s| s.invalid = true);
    }
    fn invalidate_self_and_parents(&self) {
        base::invalidate_self_and_parents(self.as_win());
    }
    fn get_draw_context(&self) -> Option<Rc<dyn DrawContextInterface>> {
        self.win().draw_context.borrow().clone()
    }
    fn get_buffer_to_draw_to(&self) -> Option<Rc<dyn BufferInterface>> {
        self.win().buffer_to_draw_to.borrow().clone()
    }
    fn set_buffer_to_draw_to(&self) {
        base::set_buffer_to_draw_to(self.as_win());
    }
    fn set_buffer_to_draw_to_recursive(&self) {
        base::set_buffer_to_draw_to_recursive(self.as_win());
    }
    fn set_area_to_draw_to(&self) {
        base::set_area_to_draw_to(self.as_win());
    }
    fn set_area_to_draw_to_recursive(&self) {
        base::set_area_to_draw_to_recursive(self.as_win());
    }
    fn get_area_to_draw_to(&self) -> Rect {
        self.win().rd(|s| s.area_to_draw_to)
    }
    fn private_buffer(&self, on: bool) -> bool {
        base::private_buffer(self.as_win(), on)
    }
    fn get_private_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.win().private_buffer.borrow().clone()
    }
    fn get_fill_color_rgb3(&self) -> (u8, u8, u8) {
        crate::types::unpack_rgb(self.win().rd(|s| s.fill_color_rgb))
    }
    /// Sets the fill colour from separate red, green and blue values.
    /// Stored in `fill_color_rgb` as r << 16 | g << 8 | b.
    fn set_fill_color_rgb3(&self, r: u8, g: u8, b: u8) {
        {
            let v = crate::types::pack_rgb(r, g, b);
            self.win().upd(|s| s.fill_color_rgb = v);
        };
    }
    /// Returns `fill_color_rgb` converted to the native format by `services::gs()`.
    fn get_fill_color_native(&self) -> u32 {
        let (r, g, b) = crate::types::unpack_rgb(self.win().rd(|s| s.fill_color_rgb));
        services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
    }
    /// Converts the native value to RGB through the graphics system, then sets the fill colour from the separate
    /// r, g and b values.
    fn set_fill_color_native(&self, native: u32) {
        base::set_fill_color_native(self.as_win(), native);
    }
    fn get_fill_color(&self) -> Color {
        self.win().rd(|s| s.fill_color_rgb)
    }
    fn set_fill_color(&self, c: Color) -> bool {
        self.win().upd(|s| s.fill_color_rgb = c);
        true
    }
    /// Native colour of the buffer drawn to, for the given r, g and b values.
    fn make_fill_color(&self, r: u8, g: u8, b: u8) -> u32 {
        base::make_fill_color(self.as_win(), r, g, b)
    }
    fn set_fade_effect_period(&self, fade_in: i32, fade_out: i32) {
        self.win().upd(|s| s.fade_in_period = fade_in);
        self.win().upd(|s| s.fade_out_period = fade_out);
    }
    fn get_fade_effect_period(&self) -> (i32, i32) {
        (self.win().rd(|s| s.fade_in_period), self.win().rd(|s| s.fade_out_period))
    }
    fn set_shade_color(&self, c: Color) {
        self.win().upd(|s| s.shade_color = c);
    }
    fn get_shade_color(&self) -> Color {
        self.win().rd(|s| s.shade_color)
    }
    fn get_param(&self, key: u32) -> Option<SharedVariant> {
        self.win().params.borrow().get(&key).cloned()
    }
    /// Replaces (releases) the old value;
    /// a null variant only erases.
    fn set_param(&self, key: u32, v: Option<SharedVariant>) -> bool {
        let mut p = self.win().params.borrow_mut();
        p.remove(&key);
        if let Some(v) = v {
            p.insert(key, v);
        }
        true
    }
    fn enum_params(&self, f: &mut dyn FnMut(&dyn WinInterface, u32, &SharedVariant) -> bool) -> bool {
        let snapshot: Vec<(u32, SharedVariant)> =
            self.win().params.borrow().iter().map(|(k, v)| (*k, v.clone())).collect();
        for (k, v) in snapshot {
            if !f(self.as_win(), k, &v) {
                return false;
            }
        }
        true
    }
    fn add_message_filter(&self, f: Rc<dyn WinMessageFilter>) -> bool {
        self.win().filters.borrow_mut().push(f);
        true
    }
    fn remove_message_filter(&self, f: &Rc<dyn WinMessageFilter>) -> bool {
        base::remove_message_filter(self.as_win(), f)
    }
    /// Sets the size from a point, passing its x and y to `set_size`.
    fn set_size_point(&self, p: Point) {
        self.set_size(p.x, p.y);
    }
    /// Does nothing for a null rect.
    fn center_window_in_rect_opt(&self, r: Option<&Rect>) {
        if let Some(r) = r {
            self.center_window_in_rect(r);
        }
    }
    fn center_window_in_rect(&self, r: &Rect) {
        let a = self.win().rd(|s| s.area);
        let w = a.right - a.left;
        let h = a.bottom - a.top;
        let l = (r.right - r.left - w) / 2 + r.left;
        let t = (r.bottom - r.top - h) / 2 + r.top;
        self.set_area(l, t, w + l, h + t);
    }
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        base::is_point_in_window_window_coordinates(self.as_win(), x, y)
    }
    fn is_point_in_window_parent_coordinates(&self, x: i32, y: i32) -> bool {
        let a = self.win().rd(|s| s.area);
        !(a.left > x || a.top > y || a.right <= x) && a.bottom > y
    }
    fn plot_composite(&self) -> bool {
        base::plot_composite(self.as_win())
    }
    fn plot_present(&self) -> bool {
        base::plot_present(self.as_win())
    }
    fn set_fill_color_rgb(&self, c: u32) {
        self.win().upd(|s| s.fill_color_rgb = c);
    }
    fn get_fill_color_rgb(&self) -> u32 {
        self.win().rd(|s| s.fill_color_rgb)
    }
    fn convert_packed_rgb_to_native(&self, c: u32) -> u32 {
        base::make_fill_color(self.as_win(), (c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>())
    }
    /// Result is `r << 16 | g << 8 | b | 0xFF000000`.
    fn convert_native_to_packed_rgb(&self, native: u32) -> u32 {
        base::convert_native_to_packed_rgb(self.as_win(), native)
    }
    /// Called when a character is typed. Returns whether it was handled.
    fn on_character(&self, _ch: i8) -> bool {
        false
    }
    /// Called when a key is pressed. Returns whether it was handled.
    fn on_key_down(&self, _key: u32, _flags: u32) -> bool {
        false
    }
    /// Called when a key is released. Returns whether it was handled.
    fn on_key_up(&self, _key: u32, _flags: u32) -> bool {
        false
    }
    /// Called when the window gains focus. A hidden window passes focus on
    /// to its notification target.
    fn on_set_focus(&self, old: Option<&WinRef>) -> bool {
        base::on_set_focus(self.as_win(), old)
    }
    /// Called when the window loses focus.
    fn on_kill_focus(&self, _new: Option<&WinRef>) -> bool {
        false
    }
    /// Called on a left mouse button press, with coordinates relative to the window.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }
    /// Called on a right mouse button press.
    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }
    /// Called on a left mouse button release.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }
    /// Called on a right mouse button release.
    fn on_mouse_up_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }
    /// Called when the mouse moves over the window.
    fn on_mouse_move(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        false
    }
    /// Called when the mouse wheel turns.
    fn on_mouse_wheel(&self, _x: i32, _y: i32, _flags: u32, _delta: i32) -> bool {
        false
    }
    /// Called when mouse capture changes hands.
    fn on_capture_changed(&self, _old: Option<&WinRef>, _new: Option<&WinRef>) -> bool {
        false
    }
    /// Called when the mouse enters the window.
    fn on_mouse_enter(&self, _previous: Option<&WinRef>) -> bool {
        false
    }
    /// Called when the mouse leaves the window.
    fn on_mouse_exit(&self, _next: Option<&WinRef>) -> bool {
        false
    }
    /// Called when a command is issued to the window.
    fn on_command(&self, _code: u32, _param_value: u64) -> bool {
        false
    }
    /// Sends a message to the target window, after checking that the target is
    /// still valid in the window manager.
    fn send_msg(&self, target: &WinRef, m: &mut Message) -> bool {
        base::send_msg(self.as_win(), target, m)
    }
    /// Sends a message built from its type and three parameters to the target.
    fn send_msg5(&self, target: &WinRef, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        let mut m = Message::new(msg_type, p1, p2, p3);
        self.send_msg(target, &mut m)
    }
    /// Posts a message to the target window through the window manager.
    fn post_msg(&self, target: Option<&WinRef>, m: &Message) -> bool {
        if let Some(wm) = self.win().wm() {
            wm.post_message_to_target(target, m.clone());
        }
        true
    }
    /// Posts a message built from its type and three parameters to the target.
    fn post_msg5(&self, target: Option<&WinRef>, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        let m = Message::new(msg_type, p1, p2, p3);
        self.post_msg(target, &m)
    }
    /// Posts a message to the notification target. A null target broadcasts.
    /// A target that has died gets a post that is dropped when the queue runs
    /// (its pointer is no longer valid).
    fn post_msg_to_notification_target(&self, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        base::post_msg_to_notification_target(self.as_win(), msg_type, p1, p2, p3)
    }
    /// Reports whether the pixel at x, y is transparent in the private buffer.
    fn is_point_transparent(&self, x: i32, y: i32) -> bool {
        base::is_point_transparent(self.as_win(), x, y)
    }
    /// Creates a private buffer of the given width and height.
    fn create_private_buffer(&self, w: i32, h: i32) -> bool {
        base::create_private_buffer(self.as_win(), w, h)
    }
}
framework::interface_id!(dyn WinInterface = crate::ids::IID_IGZWIN);

/// The bare Window (CLSID -491126546).
impl WinInterface for Window {
    fn win(&self) -> &Window {
        self
    }
    fn as_win(&self) -> &dyn WinInterface {
        self
    }
}

/// `new Window()`.
pub fn new_gzwin() -> Rc<Window> {
    finish_new(Window::new())
}

/// Resolves a window handle carried in a message parameter.
pub fn from_handle(h: u64) -> Option<WinRef> {
    if h == 0 {
        return None;
    }
    services::wm().and_then(|m| m.window_from_handle(h))
}

/// The handle of an optional window (0 for none), for message parameters.
pub fn handle_of(w: Option<&WinRef>) -> u64 {
    w.map_or(0, |w| w.win().handle())
}

pub fn same(a: &WinRef, b: &dyn WinInterface) -> bool {
    a.win().handle() == b.win().handle()
}

/// The Window implementations every [`WinInterface`] default calls, and the
/// non-virtual Window helpers. `this` is the most derived object.
pub mod base {
    use super::*;
    use crate::types::RectExt;

    /// IIDs the base window answers, in the order they are compared: 0xe98b2f57 message target, 1 `IUnknown`, 0x22ba0121 window.
    pub const IIDS: &[u32] = &[ids::IID_GZWIN_BASE, ids::IID_IGZUNKNOWN, ids::IID_IGZWIN];

    /// Whether `iid` is one of [`IIDS`].
    pub fn query_interface(iid: u32) -> bool {
        IIDS.contains(&iid)
    }

    fn wm(this: &dyn WinInterface) -> Option<Rc<WindowManager>> {
        this.win().wm()
    }

    fn is_valid(this: &dyn WinInterface, w: &WinRef) -> bool {
        wm(this).is_some_and(|m| m.is_window_valid(Some(w)))
    }

    pub fn init(this: &dyn WinInterface) -> bool {
        if this.get_flag(INITIALIZED) {
            return true;
        }
        this.set_flag(INITIALIZED, true);
        if this.win().rd(|s| s.flags) & (PRIVATE_BUFFER | VISIBLE) == PRIVATE_BUFFER | VISIBLE {
            this.private_buffer(true);
        }
        this.set_buffer_to_draw_to_recursive();
        true
    }

    pub fn shutdown(this: &dyn WinInterface) -> bool {
        if !this.get_flag(INITIALIZED) {
            return true;
        }
        this.set_flag(INITIALIZED, false);
        let w = this.win();
        let acc = w.key_accelerator.borrow_mut().take();
        drop(acc);
        let f = std::mem::take(&mut *w.filters.borrow_mut());
        drop(f);
        let f = std::mem::take(&mut *w.filters_removed.borrow_mut());
        drop(f);
        this.hide_window();
        this.child_delete_all();
        this.private_buffer(false);
        let params = std::mem::take(&mut *w.params.borrow_mut());
        drop(params);
        true
    }

    pub fn set_flag(this: &dyn WinInterface, mask: u32, on: bool) -> u32 {
        let w = this.win();
        // Port plumbing (crate::exposed): a window leaving the screen exposes its area. Recorded before the flag
        // changes, while the window still counts as on screen.
        if mask & VISIBLE != 0 && !on {
            crate::exposed::record_window(this);
        }
        if on {
            {
                let v = w.rd(|s| s.flags) | mask;
                w.upd(|s| s.flags = v);
            };
        } else {
            {
                let v = w.rd(|s| s.flags) & !mask;
                w.upd(|s| s.flags = v);
            };
        }
        match mask {
            FADE => {
                if on {
                    set_fade_state(this, 0, w.rd(|s| s.fade_in_period));
                } else {
                    set_fade_state(this, 255, 0);
                }
            }
            DRAW_ROOT => {
                this.set_buffer_to_draw_to_recursive();
                this.set_area_to_draw_to_recursive();
            }
            VISIBLE => {
                if this.get_flag(PRIVATE_BUFFER) {
                    this.private_buffer(on);
                } else {
                    child_private_buffers(this, on);
                }
                if !on && let Some(m) = wm(this) {
                    let focus = m.get_focus();
                    if focus.as_ref().is_some_and(|f| f.win().handle() == w.handle()) {
                        let nt = w.notification_target();
                        if m.is_window_valid(nt.as_ref()) {
                            m.set_focus(nt.as_ref());
                        }
                    }
                }
                if let Some(p) = w.parent() {
                    p.invalidate_self_and_parents();
                }
                // *(this + 0x142) = (flags >> 16) & 0xBF: clears 0x400000
                {
                    let v = w.rd(|s| s.flags) & !PRIVATE_BUFFER_DIRTY;
                    w.upd(|s| s.flags = v);
                };
            }
            ENABLED => {
                if on {
                    return w.rd(|s| s.flags);
                }
                if let Some(m) = wm(this) {
                    let cap = m.get_capture();
                    if cap.as_ref().is_some_and(|c| c.win().handle() == w.handle()) {
                        m.release_capture(cap.as_ref());
                    }
                    let focus = m.get_focus();
                    if focus.as_ref().is_some_and(|f| f.win().handle() == w.handle()) {
                        let nt = w.notification_target();
                        if m.is_window_valid(nt.as_ref()) {
                            m.set_focus(nt.as_ref());
                        }
                    }
                }
            }
            PRIVATE_BUFFER => {
                let v = on && this.is_visible();
                this.private_buffer(v);
            }
            PRIVATE_BUFFER_TRANSPARENT if this.get_flag(PRIVATE_BUFFER) => {
                set_private_buffer_transparency(this, on);
                this.invalidate_self_and_parents();
            }
            _ => {}
        }
        w.rd(|s| s.flags)
    }

    /// Recreates or drops the private buffers of the descendants when visibility changes. Returns true when every private buffer change succeeded.
    pub fn child_private_buffers(this: &dyn WinInterface, on: bool) -> bool {
        let mut failed = false;
        for c in this.win().children().iter() {
            if !c.get_flag(PRIVATE_BUFFER) {
                child_private_buffers(c.as_win(), on);
                if on {
                    c.win_move_to(c.get_l(), c.get_t());
                }
            } else if !on {
                failed |= !c.private_buffer(false);
            } else {
                if c.is_visible() {
                    failed |= !c.private_buffer(true);
                } else {
                    child_private_buffers(c.as_win(), false);
                }
                c.win_move_to(c.get_l(), c.get_t());
            }
        }
        !failed
    }

    pub fn set_private_buffer_transparency(this: &dyn WinInterface, on: bool) -> bool {
        let pb = this.win().private_buffer.borrow().clone();
        let Some(pb) = pb else { return false };
        if !on {
            pb.remove_transparency();
            return true;
        }
        let Some(wcm) = services::wcm() else { return false };
        pb.set_transparency(wcm.default_color(ids::SYSTEM_COLOR_PRIVATE_BUFFER_TRANSPARENT.cast_signed()));
        true
    }

    /// Stores the fade parameters (`alpha`, `duration`) and sets the private buffer's shade alpha.
    pub fn set_fade_state(this: &dyn WinInterface, alpha: u8, duration: i32) -> bool {
        use framework::variant::VariantValue;
        let w = this.win();
        if w.rd(|s| s.flags) & (PRIVATE_BUFFER | FADE) != PRIVATE_BUFFER | FADE {
            return true;
        }
        this.set_param(ids::PARAM_FADE_ALPHA, Some(crate::rz::variant(VariantValue::Uint8(alpha))));
        let start = crate::rz::clock_ms();
        this.set_param(ids::PARAM_FADE_START, Some(crate::rz::variant(VariantValue::Uint32(start))));
        this.set_param(ids::PARAM_FADE_DURATION, Some(crate::rz::variant(VariantValue::Sint32(duration))));
        let pb = w.private_buffer.borrow().clone();
        // Without a private buffer, the result is the value (1, true) the last `SetParam` left.
        match pb {
            Some(pb) => pb.set_shade_color(255, 255, 255, alpha),
            None => true,
        }
    }

    /// Reports whether a fade is in progress. Only the first byte of the duration is checked, so durations that are multiples of 256 read as 'not fading'.
    pub fn fade_in_progress(this: &dyn WinInterface) -> bool {
        if this.win().rd(|s| s.flags) & (PRIVATE_BUFFER | FADE) != PRIVATE_BUFFER | FADE {
            return false;
        }
        match this.get_param(ids::PARAM_FADE_DURATION) {
            Some(v) => (v.borrow().get_i32().unwrap_or(0).cast_unsigned() & 0xFF) != 0,
            None => false,
        }
    }

    pub fn fade_advance(this: &dyn WinInterface) {
        let w = this.win();
        if w.rd(|s| s.flags) & (PRIVATE_BUFFER | FADE) != PRIVATE_BUFFER | FADE {
            return;
        }
        let Some(dv) = this.get_param(ids::PARAM_FADE_DURATION) else { return };
        let duration = dv.borrow().get_i32().unwrap_or(0);
        if duration == 0 {
            return;
        }
        let Some(av) = this.get_param(ids::PARAM_FADE_ALPHA) else { return };
        let target = i32::from(av.borrow().get_u8().unwrap_or(0));
        let Some(sv) = this.get_param(ids::PARAM_FADE_START) else { return };
        let start = sv.borrow().get_u32().unwrap_or(0);
        let now = crate::rz::clock_ms();
        let mut value = f64::from(now.wrapping_sub(start)) * 255.0 / f64::from(duration) + f64::from(target);
        let alpha: u8;
        if (0.0..256.0).contains(&value) {
            alpha = (value.trunc_sat::<i32>()).trunc::<u8>();
        } else {
            // end of the fade: duration = 0, alpha pinned
            if let Some(dv) = this.get_param(ids::PARAM_FADE_DURATION) {
                *dv.borrow_mut() = framework::variant::VariantValue::Sint32(0);
            }
            alpha = if value >= 0.0 { 255 } else { 0 };
            value = 0.0;
        }
        let _ = value;
        if w.rd(|s| s.flags) & (PRIVATE_BUFFER | FADE) != PRIVATE_BUFFER | FADE {
            return;
        }
        let pb = w.private_buffer.borrow().clone();
        if let Some(pb) = pb {
            pb.set_shade_color(255, 255, 255, alpha);
        }
    }

    /// Computes the absolute area: own relative area offset by every ancestor's relative origin, then the children are recalculated.
    pub fn calc_absolute_area(this: &dyn WinInterface) {
        let mut a = this.get_area();
        let mut p = this.get_parent_win();
        while let Some(pw) = p {
            let (l, t) = (pw.get_l(), pw.get_t());
            a = a.offset_by(l, t);
            p = pw.get_parent_win();
        }
        this.win().upd(|s| s.abs_area = a);
        for c in this.win().children().iter() {
            c.calc_absolute_area();
        }
    }

    /// Marks this window invalid for every ancestor up to and including the first draw root.
    pub fn invalidate_all_parents(this: &dyn WinInterface) {
        let mut p = this.get_parent_win();
        while let Some(pw) = p {
            // Invalidates the ancestor itself (the parent), not `this`.
            pw.invalidate_self();
            if pw.get_flag(DRAW_ROOT) {
                return;
            }
            p = pw.get_parent_win();
        }
    }

    pub fn invalidate_self_and_parents(this: &dyn WinInterface) {
        this.invalidate_self();
        if this.get_flag(DRAW_ROOT) {
            return;
        }
        invalidate_all_parents(this);
    }

    pub fn set_parent_win(this: &dyn WinInterface, parent: Option<&WinRef>) -> bool {
        let w = this.win();
        let old = w.parent();
        let same_ptr = match (&old, parent) {
            (Some(a), Some(b)) => a.win().handle() == b.win().handle(),
            (None, None) => true,
            _ => false,
        };
        if same_ptr {
            return true;
        }
        // The pointer value decides: only a null target is replaced, a dead one is kept.
        let nt_h = w.notification_target_handle();
        if let (Some(new), Some(old)) = (parent, &old) {
            let Some(t) = w.this() else { return false };
            if !old.child_remove(&t) {
                return false;
            }
            if nt_h == old.win().handle() || w.notification_target_handle() == 0 {
                w.store_notification_target(Some(new));
            }
        } else if w.notification_target_handle() == 0 {
            w.store_notification_target(parent);
        }
        *w.parent.borrow_mut() = parent.map(Rc::downgrade);
        true
    }

    /// Adds a child. Rejects invalid windows and duplicates. Sets this window as the child's parent, initialises the child (shutting it down and detaching it on failure), inserts it at the front (topmost), then calculates its absolute area and sets its draw buffer recursively.
    pub fn child_add_absolute(this: &dyn WinInterface, child: &WinRef) -> bool {
        if !is_valid(this, child) {
            return false;
        }
        if this.win().children().iter().any(|c| Rc::ptr_eq(c, child)) {
            return false;
        }
        let Some(t) = this.win().this() else { return false };
        if !child.set_parent_win(Some(&t)) {
            return false;
        }
        if !child.init() {
            child.shutdown();
            child.set_parent_win(None);
            return false;
        }
        Rc::make_mut(&mut *this.win().children.borrow_mut()).insert(0, child.clone());
        child.calc_absolute_area();
        child.set_buffer_to_draw_to_recursive();
        true
    }

    pub fn child_remove_absolute(this: &dyn WinInterface, child: &WinRef) -> bool {
        let valid = is_valid(this, child);
        if !this.win().children.borrow().iter().any(|c| Rc::ptr_eq(c, child)) {
            return false;
        }
        // Port plumbing (crate::exposed): the removed window's area, while it is still linked.
        crate::exposed::record_window(&**child);
        if valid {
            if let Some(m) = wm(this) {
                m.clean_up_window_references(child);
            }
            child.set_parent_win(None);
        }
        // The original unlinks the node it found; the callbacks above can
        // send messages that edit the list, so look the child up again.
        let removed = {
            let mut list = this.win().children.borrow_mut();
            list.iter().position(|c| Rc::ptr_eq(c, child)).map(|pos| Rc::make_mut(&mut *list).remove(pos))
        };
        drop(removed);
        true
    }

    /// Destroys the front child repeatedly until the child list is empty (or a destroy is deferred).
    pub fn child_delete_all(this: &dyn WinInterface) -> bool {
        let mut failed = false;
        loop {
            let first = this.win().children.borrow().first().cloned();
            let Some(c) = first else { break };
            let ok = if let Some(m) = wm(this) {
                m.destroy_window(&c)
            } else {
                // No manager (detached window): unlink so the loop ends.
                let _ = child_remove_absolute(this, &c);
                true
            };
            failed |= !ok;
            // A deferred destroy (busy manager) returns true without unlinking the child, so the loop would spin on the same child forever. Stop at the first stall instead.
            let still_first = this.win().children.borrow().first().is_some_and(|f| Rc::ptr_eq(f, &c));
            if still_first {
                break;
            }
        }
        !failed
    }

    pub fn child_delete_absolute(this: &dyn WinInterface, child: &WinRef) -> bool {
        let keep = child.clone();
        let shut_failed = if is_valid(this, child) { !child.shutdown() } else { true };
        let removed = child_remove_absolute(this, child);
        let ok = removed && !shut_failed;
        if let Some(m) = wm(this) {
            m.destroy_window(child);
        }
        drop(keep);
        ok
    }

    pub fn child_exists(this: &dyn WinInterface, child: &WinRef) -> bool {
        is_valid(this, child) && this.win().children().iter().any(|c| Rc::ptr_eq(c, child))
    }

    /// Notifies the parent chain first (the parent's `child_to_front` is called with this window), then moves the child to the head if it has flag 0x800.
    pub fn child_to_front(this: &dyn WinInterface, child: &WinRef) -> bool {
        if !is_valid(this, child) {
            return false;
        }
        let snapshot = this.win().children();
        let Some(pos) = snapshot.iter().position(|c| Rc::ptr_eq(c, child)) else { return false };
        drop(snapshot);
        if let (Some(p), Some(t)) = (this.get_parent_win(), this.win().this()) {
            p.child_to_front(&t);
        }
        let movable = child.get_flag(SORTABLE);
        if pos == 0 || !movable {
            return movable;
        }
        let mut list = this.win().children.borrow_mut();
        let v = Rc::make_mut(&mut *list);
        v.retain(|c| !Rc::ptr_eq(c, child));
        v.insert(0, child.clone());
        true
    }

    /// Requires flag 0x800; moves the child to the tail.
    pub fn child_to_back(this: &dyn WinInterface, child: &WinRef) -> bool {
        if !is_valid(this, child) || !this.child_exists(child) || !child.get_flag(SORTABLE) {
            return false;
        }
        let mut list = this.win().children.borrow_mut();
        let v = Rc::make_mut(&mut *list);
        v.retain(|c| !Rc::ptr_eq(c, child));
        v.push(child.clone());
        true
    }

    /// Swaps the child with the previous (more frontal) child.
    pub fn child_step_front(this: &dyn WinInterface, child: &WinRef) -> bool {
        if !is_valid(this, child) {
            return false;
        }
        let mut list = this.win().children.borrow_mut();
        let Some(pos) = list.iter().position(|c| Rc::ptr_eq(c, child)) else { return false };
        if pos == 0 {
            return true;
        }
        Rc::make_mut(&mut *list).swap(pos - 1, pos);
        true
    }

    /// Moves the child after the next child.
    pub fn child_step_back(this: &dyn WinInterface, child: &WinRef) -> bool {
        if !is_valid(this, child) {
            return false;
        }
        let mut list = this.win().children.borrow_mut();
        let Some(pos) = list.iter().position(|c| Rc::ptr_eq(c, child)) else { return false };
        if pos + 1 >= list.len() {
            return true;
        }
        Rc::make_mut(&mut *list).swap(pos, pos + 1);
        true
    }

    /// Splices `child` before `other` (or after it when `before` is false).
    pub fn child_move_relative(this: &dyn WinInterface, child: &WinRef, other: &WinRef, before: bool) -> bool {
        // Checks that both windows are existing children of this window.
        if !this.child_exists(child) || !this.child_exists(other) {
            return false;
        }
        let mut list = this.win().children.borrow_mut();
        let len = list.len();
        let src = list.iter().position(|c| Rc::ptr_eq(c, child)).unwrap_or(len);
        let mut dst = list.iter().position(|c| Rc::ptr_eq(c, other)).unwrap_or(len);
        if !before {
            dst = (dst + 1).min(len);
        }
        if src == dst || src == len {
            return true;
        }
        let v = Rc::make_mut(&mut *list);
        let item = v.remove(src);
        let dst = if src < dst { dst - 1 } else { dst };
        v.insert(dst.min(v.len()), item);
        true
    }

    pub fn enum_children(
        this: &dyn WinInterface,
        iid: u32,
        f: &mut dyn FnMut(&dyn WinInterface, u32, &WinRef) -> bool,
    ) -> bool {
        let snapshot = this.win().children();
        if snapshot.is_empty() {
            return false;
        }
        let mut failures = 0;
        for c in snapshot.iter() {
            if iid == ids::IID_IGZWIN {
                if !f(this, c.get_id(), c) {
                    failures += 1;
                }
            } else if c.query_interface(iid) && !f(this, c.get_id(), c) {
                failures += 1;
            }
        }
        failures == 0
    }

    pub fn lessfunc_id(a: &WinRef, b: &WinRef) -> bool {
        a.get_id() < b.get_id()
    }

    /// Insertion sort of the child list, starting from the second element. Children flagged `0x800` stay in place unless `include_fixed` is set.
    pub fn sort_children(this: &dyn WinInterface, less: Option<LessFn<'_>>, include_fixed: bool) -> bool {
        let less: &dyn Fn(&WinRef, &WinRef) -> bool = match less {
            Some(f) => f,
            None => &lessfunc_id,
        };
        // Sort a copy (the comparator and GetFlag may look at the list), then
        // store it.
        let mut v: Vec<WinRef> = this.win().children.borrow().as_ref().clone();
        if v.len() < 2 {
            return false;
        }
        // Walk prev/cur pairs; when cur < prev, unlink cur and insert it before
        // the first element it is less than.
        let mut i = 1;
        while i < v.len() {
            let cur = v[i].clone();
            if !include_fixed && cur.get_flag(SORTABLE) {
                i += 1;
                continue;
            }
            if !less(&cur, &v[i - 1]) {
                i += 1;
                continue;
            }
            v.remove(i);
            let pos = v.iter().position(|x| less(&cur, x)).unwrap_or(v.len());
            v.insert(pos, cur);
            i = 1;
        }
        *this.win().children.borrow_mut() = Rc::new(v);
        true
    }

    /// Searches depth first through the children, then checks `this`.
    pub fn get_child_window_from_id_recursive(this: &dyn WinInterface, id: u32) -> Option<WinRef> {
        for c in this.win().children().iter() {
            if let Some(w) = c.get_child_window_from_id_recursive(id) {
                return Some(w);
            }
        }
        if this.get_id() == id { this.win().this() } else { None }
    }

    pub fn get_child_window_from_point(this: &dyn WinInterface, x: i32, y: i32, cursor: bool) -> Option<WinRef> {
        for c in this.win().children().iter() {
            if !c.get_flag(VISIBLE) {
                continue;
            }
            if cursor {
                if c.get_flag(IGNORE_MOUSE) {
                    continue;
                }
                if let Some(w) = c.get_child_window_from_cursor_point(x, y) {
                    return Some(w);
                }
            } else if let Some(w) = c.get_child_window_from_point(x, y) {
                return Some(w);
            }
        }
        if this.is_point_in_window_screen_coordinates(x, y) { this.win().this() } else { None }
    }

    pub fn is_win_in_parent_chain(this: &dyn WinInterface, h: u64) -> bool {
        let mut p = this.get_parent_win();
        while let Some(pw) = p {
            if pw.win().handle() == h {
                return true;
            }
            p = pw.get_parent_win();
        }
        false
    }

    pub fn is_win_in_child_chain(this: &dyn WinInterface, h: u64) -> bool {
        for c in this.win().children().iter() {
            if c.win().handle() == h {
                return true;
            }
            let found = match from_handle(h) {
                Some(target) => c.is_win_in_child_chain(&target),
                None => is_win_in_child_chain(c.as_win(), h),
            };
            if found {
                return true;
            }
        }
        false
    }

    pub fn fit_rect_to_window(this: &dyn WinInterface, r: &mut Rect, margin: i32) -> bool {
        let a = this.get_area();
        let w = a.right - a.left;
        let h = a.bottom - a.top;
        if r.left < 0 {
            r.left = margin;
        }
        if r.top < 0 {
            r.top = margin;
        }
        if w < r.right {
            let d = w - r.right - margin;
            r.left += d;
            r.right += d;
        }
        if h < r.bottom {
            let d = h - r.bottom - margin;
            r.top += d;
            r.bottom += d;
        }
        if r.right + margin - r.left > w {
            return false;
        }
        r.bottom + margin - r.top <= h
    }

    /// Runs the message filters first; a filter returning true consumes the message. Then dispatches by message type.
    pub fn do_message(this: &dyn WinInterface, m: &mut Message) -> bool {
        let w = this.win();
        let was = w.rd(|s| s.in_filter_dispatch);
        w.upd(|s| s.in_filter_dispatch = true);
        // Walks the live filter list, re-reading the next node after each filter, so a filter added during the walk sees the message too. Removals are only queued while dispatching.
        let me = w.this();
        let mut i = 0;
        while let Some(f) = live_filter(w, i) {
            if f.do_message(me.as_ref(), m) {
                w.upd(|s| s.in_filter_dispatch = was);
                return true;
            }
            i += 1;
        }
        w.upd(|s| s.in_filter_dispatch = was);
        dispatch(this, m)
    }

    /// The `i`-th message filter of the live list.
    fn live_filter(w: &Window, i: usize) -> Option<Rc<dyn WinMessageFilter>> {
        w.filters.borrow().get(i).cloned()
    }

    /// Dispatches the message by type, after the filters have run.
    pub fn dispatch(this: &dyn WinInterface, m: &mut Message) -> bool {
        match m.msg_type {
            msg::CHILD_DELETE => match from_handle(m.p1) {
                Some(c) => this.child_delete(&c),
                None => false,
            },
            msg::COMMAND => this.on_command(m.p1.trunc::<u32>(), m.p2),
            msg::CHARACTER => this.on_character((m.p1.trunc::<u8>()).cast_signed()),
            msg::KEY_DOWN | msg::KEY_UP => {
                let has_acc = this.win().key_accelerator.borrow().is_some();
                let handled = if m.msg_type == msg::KEY_DOWN {
                    this.on_key_down(m.p1.trunc::<u32>(), m.p2.trunc::<u32>())
                } else {
                    this.on_key_up(m.p1.trunc::<u32>(), m.p2.trunc::<u32>())
                };
                if !has_acc || handled {
                    return has_acc | handled;
                }
                this.accelerate_keyboard_msg(m)
            }
            msg::MOUSE_DOWN_L => this.on_mouse_down_l(m.mouse_x(), m.mouse_y(), m.mouse_flags()),
            msg::MOUSE_DOWN_R => this.on_mouse_down_r(m.mouse_x(), m.mouse_y(), m.mouse_flags()),
            msg::MOUSE_UP_L => this.on_mouse_up_l(m.mouse_x(), m.mouse_y(), m.mouse_flags()),
            msg::MOUSE_UP_R => this.on_mouse_up_r(m.mouse_x(), m.mouse_y(), m.mouse_flags()),
            msg::MOUSE_MOVE => this.on_mouse_move(m.mouse_x(), m.mouse_y(), m.mouse_flags()),
            msg::MOUSE_WHEEL => this.on_mouse_wheel(
                m.p1.trunc::<i32>(),
                m.p2.trunc::<i32>(),
                (m.p3.trunc::<u32>()) >> 16,
                m.wheel_delta(),
            ),
            msg::KILL_FOCUS => this.on_kill_focus(from_handle(m.p1).as_ref()),
            msg::SET_FOCUS => this.on_set_focus(from_handle(m.p1).as_ref()),
            msg::CAPTURE_CHANGED => this.on_capture_changed(from_handle(m.p1).as_ref(), from_handle(m.p2).as_ref()),
            msg::MOUSE_ENTER => this.on_mouse_enter(from_handle(m.p1).as_ref()),
            msg::MOUSE_EXIT => this.on_mouse_exit(from_handle(m.p1).as_ref()),
            _ => false,
        }
    }

    pub fn on_set_focus(this: &dyn WinInterface, _old: Option<&WinRef>) -> bool {
        if this.get_flag(VISIBLE) {
            return false;
        }
        if let Some(m) = wm(this) {
            let nt = this.win().notification_target();
            if m.is_window_valid(nt.as_ref()) {
                m.set_focus(nt.as_ref());
            }
        }
        false
    }

    /// Uses the window's own cursor, or cursor 1 from the cursor manager (cached on the window), and sets it on the cursor manager.
    pub fn update_cursor(this: &dyn WinInterface) -> bool {
        let Some(m) = wm(this) else { return false };
        let Some(cm) = m.get_cursor_manager() else { return false };
        let w = this.win();
        if w.cursor.borrow().is_none() {
            let c = cm.get_cursor(1);
            *w.cursor.borrow_mut() = c;
            if w.cursor.borrow().is_none() {
                return false;
            }
        }
        let c = w.cursor.borrow().clone();
        cm.set_cursor(c)
    }

    /// Hit-tests the children front to back. Only visible windows without flag `0x200000` whose area contains the point are considered, and only enabled ones unless the message is a move. A hit child is recursed into; otherwise the window handles the message itself.
    pub fn process_cursor_message(this: &dyn WinInterface, m: &mut Message) -> bool {
        let t = m.msg_type;
        let x = m.p1.trunc::<i32>();
        let y = m.p2.trunc::<i32>();
        for c in this.win().children().iter() {
            if c.is_visible()
                && !c.get_flag(IGNORE_MOUSE)
                && c.is_point_in_window_screen_coordinates(x, y)
                && (t == msg::MOUSE_MOVE || c.is_enabled())
            {
                return c.process_cursor_message(m);
            }
        }
        if this.get_flag(IGNORE_MOUSE) || !this.is_visible() {
            return false;
        }
        let (mut px, mut py) = (m.p1.trunc::<i32>(), m.p2.trunc::<i32>());
        if this.is_enabled() {
            if t.wrapping_sub(msg::MOUSE_DOWN_L) <= 2 {
                this.pull_to_front();
                if let (Some(mg), Some(me)) = (wm(this), this.win().this()) {
                    mg.set_focus(Some(&me));
                }
            }
            this.screen_to_window_coordinates(&mut px, &mut py);
            if t == msg::MOUSE_MOVE {
                this.update_cursor();
            }
        } else {
            if t != msg::MOUSE_MOVE {
                return false;
            }
            this.screen_to_window_coordinates(&mut px, &mut py);
        }
        set_low32(&mut m.p1, px);
        set_low32(&mut m.p2, py);
        if let Some(mg) = wm(this) {
            let me = this.win().this();
            mg.set_current_mouse_win(me.as_ref());
        }
        this.do_message(m)
    }

    /// The coordinate fields are `int`s in the original; writes
    /// through `int&` only touch the low 32 bits.
    pub fn set_low32(p: &mut u64, v: i32) {
        *p = (*p & 0xFFFF_FFFF_0000_0000) | (u64::from(v.cast_unsigned()));
    }

    /// Visible non-root children are recursed into. Visible draw roots get flag `0x4000000` and are appended to the manager's plot strategy.
    pub fn add_delayedplot_windows(c: &WinRef, m: &Rc<WindowManager>) -> bool {
        if !c.is_visible() {
            return true;
        }
        if !c.get_flag(DRAW_ROOT) {
            let m2 = m.clone();
            c.enum_children(ids::IID_IGZWIN, &mut |_, _, cc| add_delayedplot_windows(cc, &m2));
            return true;
        }
        c.set_flag(PLOT_QUEUED, true);
        m.append_to_plot_strategy(c);
        true
    }

    pub fn plot_composite(this: &dyn WinInterface) -> bool {
        let w = this.win();
        // Only in Avenue (live play): the main window's plot starts a UI frame for the redraw skip.
        let skip_on = redraw_skip::active();
        if skip_on
            && w.parent().is_none()
            && wm(this).and_then(|m| m.get_main_window()).is_some_and(|m| std::ptr::eq(m.win(), w))
        {
            redraw_skip::new_frame();
        }
        if w.rd(|s| s.flags) & FADE == 0 {
            if w.rd(|s| s.flags) & VISIBLE == 0 {
                return false;
            }
        } else {
            if w.rd(|s| s.flags) & VISIBLE == 0 && !fade_in_progress(this) {
                return false;
            }
            fade_advance(this);
        }
        // Offer {22, 0, 0, 0} to the filters.
        let mut pm = Message::new(msg::PLOT_FILTER, 0, 0, 0);
        let was = w.rd(|s| s.in_filter_dispatch);
        w.upd(|s| s.in_filter_dispatch = true);
        // Walks the live list, as with message dispatch.
        let me = w.this();
        let mut consumed = false;
        let mut i = 0;
        while let Some(f) = live_filter(w, i) {
            if f.do_message(me.as_ref(), &mut pm) {
                consumed = true;
                break;
            }
            i += 1;
        }
        if was {
            w.upd(|s| s.in_filter_dispatch = was);
        } else {
            w.upd(|s| s.in_filter_dispatch = false);
            // Apply the removals requested during dispatch.
            let removed = std::mem::take(&mut *w.filters_removed.borrow_mut());
            if !removed.is_empty() {
                let mut fl = w.filters.borrow_mut();
                for r in &removed {
                    if let Some(pos) = fl.iter().position(|f| Rc::ptr_eq(f, r)) {
                        fl.remove(pos);
                    }
                }
            }
        }
        if consumed {
            return true;
        }
        // Only in Avenue (live play): a clean subtree whose pixels are already on the screen is not plotted
        // again.
        if skip_on && redraw_skip::try_skip(this) {
            return true;
        }
        if !w.rd(|s| s.invalid) {
            // Not dirty: only queue the draw roots below for the strategy.
            if let Some(m) = wm(this) {
                this.enum_children(ids::IID_IGZWIN, &mut |_, _, c| add_delayedplot_windows(c, &m));
            }
            return true;
        }
        if w.private_buffer.borrow().is_some() {
            if w.parent().is_some() {
                w.upd(|s| s.invalid = false);
            }
            if w.rd(|s| s.flags) & (PRIVATE_BUFFER_TRANSPARENT | PRIVATE_BUFFER_ERASE)
                == PRIVATE_BUFFER_TRANSPARENT | PRIVATE_BUFFER_ERASE
            {
                fill_private_buffer_with_transparent_color(this);
            }
        }
        let dc = w.draw_context.borrow().clone();
        if let Some(dc) = dc.as_ref() {
            let da = w.rd(|s| s.draw_area);
            dc.push_transform();
            dc.offset_absolute(Point::new(da.left, da.top));
            dc.clip_absolute(&da);
            dc.clip_reset();
            dc.get_transform_stack_depth();
            dc.push_state();
            dc.reset_to_default_state();
            let blend = if this.get_flag(ALPHA_BLEND) { !this.get_flag(PRIVATE_BUFFER) } else { false };
            dc.set_alpha_blend(i32::from(blend));
            dc.set_blt_modulate(blend);
            if this.get_flag(SHADE) && !this.get_flag(PRIVATE_BUFFER) {
                dc.set_color(w.rd(|s| s.shade_color));
            } else {
                dc.set_color(u32::MAX);
            }
            dc.resume();
        }
        // Only in Avenue (live play): the redraw skip's write range of this plot, and this paint's screen
        // write.
        // A buffered window's range also covers its present, so `plot` makes its record.
        let skip_start = (skip_on && w.private_buffer.borrow().is_none()).then(redraw_skip::begin_plot);
        if skip_on && !w.rd(|s| s.own_buffer) && !redraw_skip::is_plain(this) {
            if redraw_skip::layered() && w.rd(|s| s.id) == redraw_skip::VIEW3D_WIN_ID {
                // The 3D view lives on its own layer, so its whole-view paint writes nothing a panel over it
                // could lose; what is plotted after it is held on the UI layer ([`redraw_skip::held_areas`]).
                redraw_skip::view_plotted(this);
            } else {
                redraw_skip::note_paint(this);
            }
        }
        // Only in Avenue: frame-log tally of the painted windows (AVENUE_FRAME_LOG), no effect
        // otherwise.
        if framework::perf::enabled() {
            let a = w.rd(|s| s.abs_area);
            framework::perf::note_paint(w.rd(|s| s.id), [a.left, a.top, a.right, a.bottom]);
        }
        // Only when `AVENUE_FRAME_LOG=2` is set: records each paint's own time, to tell the HUD's software paint apart from the 3D walk, and the frame stage in which the 3D view's paint runs inside the UI plot.
        if framework::perf::paint_list_enabled() {
            let t0 = std::time::Instant::now();
            this.on_paint();
            note_paint_time(w.rd(|s| s.id), w.rd(|s| s.abs_area), t0.elapsed());
        } else {
            this.on_paint();
        }
        if w.private_buffer.borrow().is_some() {
            {
                let v = w.rd(|s| s.flags) | PRIVATE_BUFFER_DIRTY;
                w.upd(|s| s.flags = v);
            };
        }
        if let Some(dc) = dc.as_ref() {
            dc.suspend();
            dc.pop_state();
            dc.pop_transform();
        }
        drop(dc);
        // Children back to front.
        let snapshot = w.children();
        let mgr = wm(this);
        if this.get_flag(DRAW_ROOT) {
            for c in snapshot.iter().rev() {
                c.set_flag(PLOT_QUEUED, true);
                if let Some(m) = mgr.as_ref() {
                    m.append_to_plot_strategy(c);
                }
            }
        } else {
            let mut covered: Vec<Rect> = Vec::new();
            for c in snapshot.iter().rev() {
                if !c.is_visible() {
                    continue;
                }
                if c.get_flag(DRAW_ROOT) {
                    c.set_flag(PLOT_QUEUED, true);
                    if let Some(m) = mgr.as_ref() {
                        m.append_to_plot_strategy(c);
                    }
                    covered.push(c.get_area_absolute());
                } else {
                    if !covered.is_empty() {
                        let ca = c.get_area_absolute();
                        if covered.iter().any(|r| ca.overlaps(r)) {
                            covered.push(ca);
                            c.set_flag(PLOT_QUEUED, true);
                            if let Some(m) = mgr.as_ref() {
                                m.append_to_plot_strategy(c);
                            }
                            continue;
                        }
                    }
                    c.plot();
                }
            }
        }
        if let Some(start) = skip_start {
            redraw_skip::end_plot(this, start);
        }
        true
    }

    thread_local! {
        /// Only in Avenue: the Paint calls of the current plot with their times
        /// ([`note_paint_time`]).
        static PAINT_TIMES: RefCell<Vec<(u32, Rect, std::time::Duration)>> = const { RefCell::new(Vec::new()) };
    }

    /// Only in Avenue (`AVENUE_FRAME_LOG=2`): records one `Paint` (window id, absolute area,
    /// time).
    pub fn note_paint_time(id: u32, area: Rect, t: std::time::Duration) {
        let _ = PAINT_TIMES.try_with(|v| v.borrow_mut().push((id, area, t)));
    }

    /// Only in Avenue: the `Paint` calls recorded since the last call, in paint order.
    pub fn take_paint_times() -> Vec<(u32, Rect, std::time::Duration)> {
        PAINT_TIMES.try_with(|v| std::mem::take(&mut *v.borrow_mut())).unwrap_or_default()
    }

    pub fn fill_private_buffer_with_transparent_color(this: &dyn WinInterface) -> bool {
        let pb = this.win().private_buffer.borrow().clone();
        let Some(pb) = pb else { return false };
        if !pb.lock(crate::draw::lock_flags::WRITE_DISCARD) {
            return false;
        }
        if let Some(c) = pb.get_transparent_color() {
            pb.fill(c, &this.win().rd(|s| s.area_to_draw_to), None);
        }
        pb.unlock(crate::draw::lock_flags::WRITE_DISCARD);
        true
    }

    /// Blits the private buffer onto the parent's buffer, or the graphics system's active draw buffer, applying alpha and shade.
    pub fn plot_present(this: &dyn WinInterface) -> bool {
        let w = this.win();
        let Some(pb) = w.private_buffer.borrow().clone() else { return true };
        let mut dst_rect = w.rd(|s| s.blt_area);
        let parent = w.parent();
        let target: Option<Rc<dyn BufferInterface>>;
        if !this.get_flag(PLOT_QUEUED) {
            match parent.as_ref().and_then(|p| p.get_buffer_to_draw_to()) {
                Some(b) => target = Some(b),
                None => target = services::gs().and_then(|g| g.active_draw_buffer()),
            }
        } else if parent.is_none() {
            target = services::gs().and_then(|g| g.active_draw_buffer());
        } else {
            target = services::gs().and_then(|g| g.active_draw_buffer());
            dst_rect = w.rd(|s| s.abs_area);
            this.set_flag(PLOT_QUEUED, false);
        }
        let Some(target) = target else { return true };
        // Only in Avenue (live play): a blit to the screen is a screen write for the redraw skip.
        if redraw_skip::active() && redraw_skip::is_screen(&target) {
            redraw_skip::note_write(dst_rect.union_rect(&w.rd(|s| s.abs_area)));
        }
        let src_rect = w.rd(|s| s.area_to_draw_to);
        match target.lock_context() {
            None => {
                if target.lock(crate::draw::lock_flags::WRITE_BLT) {
                    target.blt(pb.as_ref(), &src_rect, &dst_rect, None);
                    target.unlock(crate::draw::lock_flags::WRITE_BLT);
                }
            }
            Some(dc) => {
                dc.clip_reset();
                dc.offset_absolute(Point::new(0, 0));
                dc.push_state();
                let blend = this.get_flag(ALPHA_BLEND);
                dc.set_alpha_blend(i32::from(blend));
                dc.set_blt_modulate(this.get_flag(ALPHA_BLEND));
                if this.get_flag(SHADE) {
                    dc.set_color(w.rd(|s| s.shade_color));
                } else {
                    dc.set_color(u32::MAX);
                }
                if let Some((r, g, b, a)) = pb.get_shade_color() {
                    let alpha = (u32::from(a)) << 24;
                    if this.get_flag(SHADE) {
                        let s = w.rd(|s| s.shade_color);
                        dc.set_color(((s >> 16) & 0xFF) << 16 | alpha | ((s >> 8) & 0xFF) << 8 | (s & 0xFF));
                    } else {
                        dc.set_color((u32::from(r)) << 16 | alpha | (u32::from(g)) << 8 | u32::from(b));
                    }
                }
                dc.blt(&pb, &src_rect, &dst_rect);
                dc.pop_state();
                target.unlock_context();
            }
        }
        true
    }

    /// Runs composite then present. When the window draws straight into the graphics system's buffer (flag cleared), the manager's plot strategy is executed.
    pub fn plot(this: &dyn WinInterface) -> bool {
        // Only in Avenue (live play): a buffered window skipped as a whole is not presented again, and the record
        // of a buffered window's plot covers its present.
        let start = (redraw_skip::active() && this.win().private_buffer.borrow().is_some())
            .then(redraw_skip::begin_buffered_plot);
        let r = if !this.plot_composite() {
            false
        } else if let Some(start) = start {
            if redraw_skip::skipped(this) {
                true
            } else {
                let r = this.plot_present();
                redraw_skip::end_plot(this, start);
                r
            }
        } else {
            this.plot_present()
        };
        if !this.win().rd(|s| s.own_buffer)
            && let Some(m) = wm(this)
        {
            m.execute_plot_strategy();
        }
        r
    }

    /// Uses the window's own private buffer; otherwise the first ancestor's private buffer, stopping at a draw root; otherwise the graphics system's active draw buffer. Then sets the draw context for that buffer.
    pub fn set_buffer_to_draw_to(this: &dyn WinInterface) {
        let w = this.win();
        let mut buf = this.get_private_buffer();
        w.upd(|s| s.own_buffer = true);
        if buf.is_none() {
            let mut p = this.get_parent_win();
            while let Some(pw) = p {
                if let Some(b) = pw.get_private_buffer() {
                    buf = Some(b);
                    break;
                }
                if this.get_flag(DRAW_ROOT) {
                    break;
                }
                p = pw.get_parent_win();
            }
            if buf.is_none()
                && let Some(gs) = services::gs()
            {
                buf = gs.active_draw_buffer();
                w.upd(|s| s.own_buffer = false);
            }
        }
        *w.buffer_to_draw_to.borrow_mut() = buf.clone();
        *w.draw_context.borrow_mut() = buf.and_then(|b| b.draw_context());
        this.set_area_to_draw_to_recursive();
    }

    pub fn set_buffer_to_draw_to_recursive(this: &dyn WinInterface) {
        this.set_buffer_to_draw_to();
        for c in this.win().children().iter() {
            c.set_buffer_to_draw_to_recursive();
        }
    }

    thread_local! {
        /// The function-static `sbDrawActive` of SetAreaToDrawTo: whether a
        /// draw system exists (then areas are relative to the draw target).
        static DRAW_ACTIVE: Cell<Option<bool>> = const { Cell::new(None) };
    }

    /// Resets the cached `sbDrawActive` (tests install services after the
    /// first window).
    pub fn reset_draw_active_cache() {
        let _ = DRAW_ACTIVE.try_with(|d| d.set(None));
    }

    pub fn set_area_to_draw_to(this: &dyn WinInterface) {
        let w = this.win();
        if w.private_buffer.borrow().is_none() {
            let mut a = w.rd(|s| s.area);
            let mut p = this.get_parent_win();
            while let Some(pw) = p {
                if pw.get_private_buffer().is_some() {
                    break;
                }
                if this.get_flag(DRAW_ROOT) {
                    a = w.rd(|s| s.abs_area);
                    break;
                }
                a = a.offset_by(pw.get_l(), pw.get_t());
                p = pw.get_parent_win();
            }
            w.upd(|s| s.area_to_draw_to = a);
            let active = DRAW_ACTIVE
                .try_with(|d| {
                    if let Some(v) = d.get() {
                        v
                    } else {
                        let v = services::draw_system().is_some();
                        d.set(Some(v));
                        v
                    }
                })
                .unwrap_or(false);
            if active {
                let a = w.rd(|s| s.area_to_draw_to);
                {
                    let v = Rect::new(0, 0, a.right - a.left, a.bottom - a.top);
                    w.upd(|s| s.area_to_draw_to = v);
                };
            }
        } else {
            let a = w.rd(|s| s.area);
            {
                let v = Rect::new(0, 0, a.right - a.left, a.bottom - a.top);
                w.upd(|s| s.area_to_draw_to = v);
            };
            recalc_blt_area(this);
        }
        // `area_to_draw_to` is copied into `draw_area` first, then, from `this` up: stop at a
        // window with a private buffer; a draw root adds its absolute origin and stops; any other
        // window adds its relative origin.
        let mut da = w.rd(|s| s.area_to_draw_to);
        if this.get_private_buffer().is_some() {
            w.upd(|s| s.draw_area = da);
            return;
        }
        if this.get_flag(DRAW_ROOT) {
            let aa = this.get_area_absolute();
            {
                let v = da.offset_by(aa.left, aa.top);
                w.upd(|s| s.draw_area = v);
            };
            return;
        }
        let a = this.get_area();
        da = da.offset_by(a.left, a.top);
        let mut cur = this.get_parent_win();
        while let Some(c) = cur {
            if c.get_private_buffer().is_some() {
                break;
            }
            if c.get_flag(DRAW_ROOT) {
                let aa = c.get_area_absolute();
                da = da.offset_by(aa.left, aa.top);
                break;
            }
            let a = c.get_area();
            da = da.offset_by(a.left, a.top);
            cur = c.get_parent_win();
        }
        w.upd(|s| s.draw_area = da);
    }

    /// Computes the window's area in the coordinates of the nearest ancestor with a private buffer.
    pub fn recalc_blt_area(this: &dyn WinInterface) {
        let w = this.win();
        let mut a = this.get_area();
        let mut p = this.get_parent_win();
        while let Some(pw) = p {
            if pw.get_private_buffer().is_some() {
                break;
            }
            a = a.offset_by(pw.get_l(), pw.get_t());
            p = pw.get_parent_win();
        }
        w.upd(|s| s.blt_area = a);
    }

    pub fn set_area_to_draw_to_recursive(this: &dyn WinInterface) {
        this.set_area_to_draw_to();
        for c in this.win().children().iter() {
            c.set_area_to_draw_to_recursive();
        }
    }

    pub fn private_buffer(this: &dyn WinInterface, on: bool) -> bool {
        let w = this.win();
        let mut ok = true;
        let mut want = on;
        if want {
            // Any hidden ancestor drops the request.
            let mut p = this.get_parent_win();
            while let Some(pw) = p {
                if !pw.is_visible() {
                    want = false;
                    break;
                }
                p = pw.get_parent_win();
            }
        }
        if want {
            {
                let v = w.rd(|s| s.flags) | PRIVATE_BUFFER;
                w.upd(|s| s.flags = v);
            };
            let a = w.rd(|s| s.area);
            let need = match w.private_buffer.borrow().as_ref() {
                None => true,
                Some(pb) => {
                    let ba = pb.get_buffer_area();
                    ba.right - ba.left != a.right - a.left || ba.bottom - ba.top != a.bottom - a.top
                }
            };
            if need {
                if this.create_private_buffer(a.right - a.left, a.bottom - a.top) {
                    if this.get_flag(PRIVATE_BUFFER_TRANSPARENT) {
                        set_private_buffer_transparency(this, true);
                    }
                    this.set_area(a.left, a.top, a.right, a.bottom);
                } else {
                    ok = false;
                }
            }
        } else {
            let pb = w.private_buffer.borrow().clone();
            if let Some(pb) = pb {
                if pb.is_ready() {
                    if this.get_flag(FADE) && this.get_flag(PRIVATE_BUFFER_DIRTY) {
                        let spawn_fade = this.get_param(ids::PARAM_FADE_TMP_WIN).is_none();
                        this.set_flag(PRIVATE_BUFFER_DIRTY, false);
                        let mut hidden_ancestor = false;
                        let mut p = this.get_parent_win();
                        while let Some(pw) = p {
                            if !pw.is_visible() {
                                hidden_ancestor = true;
                                break;
                            }
                            p = pw.get_parent_win();
                        }
                        if hidden_ancestor || !spawn_fade {
                            pb.shutdown();
                        } else if let Some(me) = w.this() {
                            crate::fade::spawn_fade_tmp_win(&me);
                        }
                    } else {
                        pb.shutdown();
                    }
                }
                *w.private_buffer.borrow_mut() = None;
            }
        }
        this.set_buffer_to_draw_to_recursive();
        let vis = this.get_flag(VISIBLE);
        child_private_buffers(this, vis);
        this.invalidate_self_and_parents();
        ok
    }

    /// Creates a private buffer of the given size through the draw system. Without one, a graphics-system buffer is initialised at that size.
    pub fn create_private_buffer(this: &dyn WinInterface, width: i32, height: i32) -> bool {
        let w = this.win();
        if width <= 0 && height <= 0 {
            *w.private_buffer.borrow_mut() = None;
            return false;
        }
        if let Some(ds) = services::draw_system() {
            if let Some(old) = w.private_buffer.borrow_mut().take() {
                old.shutdown();
            }
            let nb = ds.create_private_buffer(width, height, crate::draw::color_type::NATIVE);
            let ok = nb.is_some();
            *w.private_buffer.borrow_mut() = nb;
            return ok;
        }
        let existing = w.private_buffer.borrow().clone();
        if let Some(pb) = existing {
            pb.shutdown();
            if pb.init(width.cast_unsigned(), height.cast_unsigned(), crate::draw::color_type::NATIVE) {
                true
            } else {
                *w.private_buffer.borrow_mut() = None;
                false
            }
        } else {
            let Some(gs) = services::gs() else { return false };
            let Some(nb) = gs.create_buffer() else { return false };
            if nb.init(width.cast_unsigned(), height.cast_unsigned(), crate::draw::color_type::NATIVE) {
                *w.private_buffer.borrow_mut() = Some(nb);
                true
            } else {
                false
            }
        }
    }

    pub fn make_fill_color(this: &dyn WinInterface, r: u8, g: u8, b: u8) -> u32 {
        if let Some(buf) = this.win().buffer_to_draw_to.borrow().clone() {
            return buf.convert_rgb_value_to_native(r, g, b);
        }
        services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
    }

    /// Stores the caption string.
    pub fn set_caption(this: &dyn WinInterface, caption: &str) {
        *this.win().caption.borrow_mut() = caption.to_string();
    }

    /// Converts the native colour to RGB, then sets the fill colour from those components.
    pub fn set_fill_color_native(this: &dyn WinInterface, native: u32) {
        let (r, g, b) = services::gs().map_or((0, 0, 0), |gs| gs.convert_native_value_to_rgb(native));
        this.set_fill_color_rgb3(r, g, b);
    }

    pub fn convert_native_to_packed_rgb(this: &dyn WinInterface, native: u32) -> u32 {
        let (r, g, b) = if let Some(buf) = this.win().buffer_to_draw_to.borrow().clone() {
            buf.convert_native_value_to_rgb(native)
        } else if let Some(gs) = services::gs() {
            gs.convert_native_value_to_rgb(native)
        } else {
            (0, 0, 0)
        };
        (u32::from(r)) << 16 | (u32::from(g)) << 8 | u32::from(b) | 0xFF00_0000
    }

    /// Only answers when the window has a private buffer; reads the pixel's transparency under a lock.
    pub fn is_point_transparent(this: &dyn WinInterface, x: i32, y: i32) -> bool {
        let pb = this.win().private_buffer.borrow().clone();
        let Some(pb) = pb else { return false };
        // Checks the buffer's transparency. If it has any, locks the buffer, tests the pixel, and unlocks.
        if !pb.get_transparency() {
            return false;
        }
        if !pb.lock(crate::draw::lock_flags::READ) {
            return false;
        }
        let r = pb.is_pixel_transparent(x.cast_unsigned(), y.cast_unsigned());
        pb.unlock(crate::draw::lock_flags::READ);
        r
    }

    pub fn set_area(this: &dyn WinInterface, l: i32, t: i32, r: i32, b: i32) {
        let w = this.win();
        let a = w.rd(|s| s.area);
        let same_size = r - l == a.right - a.left && b - t == a.bottom - a.top;
        // Port plumbing (crate::exposed): a window on screen that moves or resizes exposes its old area.
        if a != Rect::new(l, t, r, b) {
            crate::exposed::record_window(this);
        }
        {
            let v = Rect::new(l, t, r, b);
            w.upd(|s| s.area = v);
        };
        if !same_size && w.rd(|s| s.flags) & PRIVATE_BUFFER != 0 {
            this.private_buffer(true);
        }
        this.calc_absolute_area();
        this.set_area_to_draw_to_recursive();
    }

    /// The point must be inside the window. When flag `0x80000` is set, it must also not be on a transparent pixel.
    pub fn is_point_in_window_window_coordinates(this: &dyn WinInterface, x: i32, y: i32) -> bool {
        let a = this.win().rd(|s| s.area);
        let inside = (x | y) >= 0 && a.bottom - a.top > y && a.right - a.left > x;
        if !inside || !this.get_flag(MOUSE_TRANSPARENT) {
            return inside;
        }
        !this.is_point_transparent(x, y)
    }

    pub fn is_point_in_window_screen_coordinates(this: &dyn WinInterface, x: i32, y: i32) -> bool {
        let a = this.win().rd(|s| s.abs_area);
        let inside = a.left <= x && a.top <= y && a.right > x && a.bottom > y;
        if !inside || !this.get_flag(MOUSE_TRANSPARENT) {
            return inside;
        }
        let (mut wx, mut wy) = (x, y);
        this.screen_to_window_coordinates(&mut wx, &mut wy);
        !this.is_point_transparent(wx, wy)
    }

    pub fn show_window(this: &dyn WinInterface) -> bool {
        if this.get_flag(VISIBLE) {
            return true;
        }
        this.set_flag(VISIBLE, true);
        if !this.get_flag(FADE) {
            return false;
        }
        set_fade_state(this, 0, this.win().rd(|s| s.fade_in_period))
    }

    pub fn hide_window(this: &dyn WinInterface) -> bool {
        if !this.get_flag(VISIBLE) {
            return false;
        }
        this.set_flag(VISIBLE, false);
        if !this.get_flag(FADE) {
            return false;
        }
        set_fade_state(this, 255, 0)
    }

    /// Erases the filter now, or queues it for removal when a dispatch is running.
    pub fn remove_message_filter(this: &dyn WinInterface, f: &Rc<dyn WinMessageFilter>) -> bool {
        let w = this.win();
        let pos = w.filters.borrow().iter().position(|x| Rc::ptr_eq(x, f));
        let Some(pos) = pos else { return false };
        if w.rd(|s| s.in_filter_dispatch) {
            let x = w.filters.borrow()[pos].clone();
            w.filters_removed.borrow_mut().push(x);
        } else {
            w.filters.borrow_mut().remove(pos);
        }
        true
    }

    /// Posts a message to the notification target, with the pointer value semantics of the
    /// original (see [`Window::notification_target_handle`]).
    pub fn post_msg_to_notification_target(this: &dyn WinInterface, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        let w = this.win();
        match w.notification_target() {
            Some(t) => this.post_msg5(Some(&t), msg_type, p1, p2, p3),
            None => match (w.notification_target_handle(), wm(this)) {
                (0, _) => this.post_msg5(None, msg_type, p1, p2, p3),
                (h, Some(m)) => m.post_message_to_handle(h, Message::new(msg_type, p1, p2, p3)),
                (_, None) => false,
            },
        }
    }

    pub fn send_msg(this: &dyn WinInterface, target: &WinRef, m: &mut Message) -> bool {
        match wm(this) {
            Some(mg) if mg.is_window_valid(Some(target)) => target.do_message(m),
            _ => false,
        }
    }
}

/// Only in Avenue (live play, `!framework::clock::deterministic()`): skips the plot of a clean
/// subtree whose pixels are already on the screen.
///
/// Avenue plumbing, no original counterpart. A bufferless window never clears its `invalid` flag,
/// so every frame `PlotComposite` re-plots its children and `PlotPresent` re-blits each clean
/// private buffer to the screen (at 2x on a Retina screen, four times the pixels). Here the screen
/// is a persistent layer (the front end only clears the 3D view's hole), so a subtree that writes
/// the same pixels to the same place, with nothing else written over that place, leaves the screen
/// exactly as the full plot would. The skip is deliberately narrow:
///
/// - the window has a parent; every bufferless window of the subtree draws straight to the screen
///   and is a plain `Window` container (its `Paint` paints nothing) or has a pure paint
///   ([`WinInterface::paint_state`]); the buffered windows of the subtree are clean (not `invalid`:
///   `PlotComposite` would not repaint them); a buffered window skipped as a whole presents straight
///   to the screen (then its present is skipped too); none of the subtree is a draw root, has a fade
///   running or is the 3D view (0x9a47b417), and no window below the skipped one has message filters (the
///   skipped window's own filters are still offered the plot message); nothing inside the 3D view is
///   skipped unless the GUI is a retained alpha layer ([`set_layered`]);
/// - the subtree's signature (windows, flags, areas, visibility, child order, buffers, shade
///   colours, pure paints' inputs) is the one of its last full plot, so any invalidate, move,
///   resize, show, hide or reparent forces a full plot;
/// - the window was visited (plotted or skipped) in the previous frame, and no other screen write
///   recorded by av_win (a `Paint` that draws on the screen, over its whole area or over the areas
///   it reports in [`WinInterface::paint_screen_areas`]; a `PlotPresent` to the screen) touched the
///   subtree's screen areas in the previous frame or so far in this one. The 3D view paints its
///   whole area every frame, so nothing over it is skipped, unless the GUI is a retained alpha
///   layer: then the view's paint writes nothing on that layer, the front end's stage clears what
///   was painted there (except what [`held_areas`] holds) before the windows over the view paint,
///   and in a frame where the stage ran only the windows it held are skipped over the view (held
///   windows may overlap: the last frame's writes of each other's plots are kept with them).
///
/// The deterministic kernel never skips and records nothing, so its plots stay the original's.
pub mod redraw_skip {
    use std::any::{Any, TypeId};
    use std::cell::{Cell, RefCell};
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::rc::{Rc, Weak};

    use framework::math::Rect;

    use super::{WinInterface, WinRef, Window};
    use crate::draw::BufferInterface;
    use crate::flags::{DRAW_ROOT, FADE, PLOT_QUEUED, PRIVATE_BUFFER, PRIVATE_BUFFER_DIRTY, VISIBLE};
    use crate::services;
    use crate::types::RectExt;

    #[cfg(test)]
    mod tests_layered;

    /// `View3DWin`'s window id (av_view `VIEW3D_WIN_ID`): the 3D view, and without a UI layer everything inside it,
    /// always plot.
    pub const VIEW3D_WIN_ID: u32 = 0x9a47_b417;

    /// A window's last plot: the full plot's signature, frame and write range, and the last frame it was visited.
    #[derive(Clone, Copy, Debug)]
    pub struct Record {
        sig: u64,
        frame: u64,
        start: u64,
        end: u64,
        seen: u64,
        /// The [`forget_all`] epoch the record was made in.
        epoch: u64,
    }

    /// A window visited over the 3D view: its screen areas then, and whether it was skipped (its pixels are the
    /// ones kept on the UI layer).
    struct Held {
        win: Weak<dyn WinInterface>,
        areas: Vec<Rect>,
        skipped: bool,
    }

    /// The screen writes of this frame and the previous one (write number, logical area).
    struct Frames {
        frame: u64,
        seq: u64,
        prev: Vec<(u64, Rect)>,
        cur: Vec<(u64, Rect)>,
        epoch: u64,
        /// The 3D view was plotted in this frame already: what is visited from now on is over it.
        after_view: bool,
        /// The 3D view plotted in this frame.
        view: Option<Weak<dyn WinInterface>>,
        /// The front end's stage ran in this frame ([`held_areas`]): it cleared what was painted over the view.
        staged: bool,
        /// Windows plotted or skipped after the 3D view, last frame and this one (only with a UI layer).
        held_prev: Vec<Held>,
        held_cur: Vec<Held>,
        /// The windows [`held_areas`] promised not to clear this frame (handle, held areas).
        exempt: Vec<(u64, Vec<Rect>)>,
    }

    thread_local! {
        static FRAMES: RefCell<Frames> = const {
            RefCell::new(Frames {
                frame: 0,
                seq: 0,
                prev: Vec::new(),
                cur: Vec::new(),
                epoch: 0,
                after_view: false,
                view: None,
                staged: false,
                held_prev: Vec::new(),
                held_cur: Vec::new(),
                exempt: Vec::new(),
            })
        };
        /// The front end keeps the GUI on a separate alpha layer that is cleared only where told to.
        static LAYERED: Cell<bool> = const { Cell::new(false) };
        /// The handle of the last window skipped as a whole: a skipped buffered window is not presented.
        static LAST_SKIP: Cell<Option<u64>> = const { Cell::new(None) };
    }

    /// Tells the skip that the GUI is a retained alpha layer over the 3D view (the compositor's UI layer, live play
    /// only). Then the 3D view's own paint is no screen write that forces the panels over it or inside it to plot
    /// again, and the front end keeps the pixels of the panels it was told are held ([`held_areas`]). Off in
    /// deterministic, automated and readback runs, which never have such a layer.
    pub fn set_layered(on: bool) {
        let _ = LAYERED.try_with(|l| l.set(on));
    }

    /// Whether the GUI is a retained layer and the skip runs.
    pub fn layered() -> bool {
        active() && LAYERED.try_with(Cell::get).unwrap_or(false)
    }

    /// The 3D view starts its plot: every window plotted after it in this frame is over it.
    pub fn view_plotted(view: &dyn WinInterface) {
        let weak = view.win().self_weak.borrow().clone();
        let _ = FRAMES.try_with(|f| {
            let mut f = f.borrow_mut();
            f.after_view = true;
            f.view = weak;
        });
    }

    /// Every window plots again (a full clear of the UI layer's hole took the held panels' pixels away).
    pub fn forget_all() {
        let _ = FRAMES.try_with(|f| {
            let mut f = f.borrow_mut();
            f.epoch += 1;
            f.held_prev.clear();
            f.held_cur.clear();
            f.exempt.clear();
        });
    }

    /// Whether the skip and its bookkeeping run (live play only).
    pub fn active() -> bool {
        !framework::clock::deterministic()
    }

    /// A new UI frame (the manager's main window starts its plot).
    pub fn new_frame() {
        let _ = FRAMES.try_with(|f| {
            let mut f = f.borrow_mut();
            let f = &mut *f;
            f.frame += 1;
            std::mem::swap(&mut f.prev, &mut f.cur);
            f.cur.clear();
            f.after_view = false;
            f.view = None;
            f.staged = false;
            f.exempt.clear();
            f.held_prev.clear();
            std::mem::swap(&mut f.held_prev, &mut f.held_cur);
        });
    }

    /// Remembers a window visited over the 3D view (its screen areas, whether it was skipped), for [`held_areas`].
    fn hold(this: &dyn WinInterface, areas: Vec<Rect>, skipped: bool) {
        let Some(win) = this.win().self_weak.borrow().clone() else { return };
        let _ = FRAMES.try_with(|f| {
            let mut f = f.borrow_mut();
            if f.after_view {
                f.held_cur.push(Held { win, areas, skipped });
            }
        });
    }

    /// Whether a window with record `rec` (signature `sig`, screen areas `areas`) was visited last frame and nothing
    /// wrote over `areas` so far in this frame; `foreign_prev` also requires that nothing wrote over them outside
    /// its own plot in the last frame (the stage checks those writes itself, see [`held_areas`]).
    fn is_clean(rec: Record, sig: u64, areas: &[Rect], foreign_prev: bool) -> bool {
        let hit = |r: &Rect| areas.iter().any(|a| a.overlaps(r));
        FRAMES
            .try_with(|f| {
                let f = f.borrow();
                let prev = f.frame.wrapping_sub(1);
                rec.sig == sig
                    && rec.epoch == f.epoch
                    && rec.seen == prev
                    && f.cur.iter().all(|(_, r)| !hit(r))
                    && (!foreign_prev || f.prev.iter().all(|(q, r)| !hit(r) || in_plot(rec, prev, *q)))
            })
            .unwrap_or(false)
    }

    /// Whether write `q` of the last frame (`prev`) was made by the full plot `rec` records.
    fn in_plot(rec: Record, prev: u64, q: u64) -> bool {
        rec.frame == prev && q > rec.start && q <= rec.end
    }

    /// A window visited last frame that may be held this frame.
    struct Candidate {
        win: WinRef,
        rec: Record,
        areas: Vec<Rect>,
        /// The last frame's writes over `areas` made outside its own plot.
        foreign: Vec<u64>,
        /// Its areas when it was visited last frame, and whether it was skipped then (its pixels are kept).
        old: Vec<Rect>,
        skipped: bool,
    }

    /// Called by the front end in the 3D view's stage, before anything over the view paints: the screen areas
    /// (logical pixels, into `out`, cleared first) of the windows over the view that will be skipped in this frame,
    /// so the pixels they painted earlier stay on the UI layer and must not be cleared with the rest of the hole;
    /// `clear` holds the areas the front end clears anyway, and gets the areas it must clear as well appended.
    ///
    /// A window is held only when it is clean now (same signature, visited last frame, nothing wrote over it in this
    /// frame), every write over its areas in the last frame came from its own plot or from the plot of another
    /// window held now (overlapping held windows keep each other's pixels as the last frame left them), and nothing
    /// that may write in this frame after the stage touches its areas: no area in `clear`, and no window plotted
    /// after the 3D view that is not held (a window that paints on the screen, a buffered window presenting to it,
    /// a held window of last frame that plots again). A window that is not held gives up its record and plots again;
    /// when its pixels were kept last frame (it was skipped) its old areas go to `clear`, so it paints over a clear
    /// hole as in a full plot. A held window that still plots (a write came after this call) exposes its areas, so
    /// the next frame clears them and paints them afresh.
    pub fn held_areas(clear: &mut Vec<Rect>, out: &mut Vec<Rect>) {
        out.clear();
        if !layered() {
            return;
        }
        let Ok((held, view)) = FRAMES.try_with(|f| {
            let mut f = f.borrow_mut();
            f.staged = true;
            (std::mem::take(&mut f.held_prev), f.view.as_ref().and_then(Weak::upgrade))
        }) else {
            return;
        };
        let (prev, prev_writes) = FRAMES
            .try_with(|f| {
                let f = f.borrow();
                (f.frame.wrapping_sub(1), f.prev.clone())
            })
            .unwrap_or_default();
        let mut cands = Vec::new();
        let mut cleared = Vec::new();
        for h in held {
            let clean = h.win.upgrade().and_then(|w| {
                let rec = w.win().rd(|s| s.redraw)?;
                let (sig, areas) = signature(w.as_ref())?;
                is_clean(rec, sig, &areas, false).then_some((w, rec, areas))
            });
            match clean {
                Some((win, rec, areas)) => {
                    let foreign = prev_writes
                        .iter()
                        .filter(|(q, r)| areas.iter().any(|a| a.overlaps(r)) && !in_plot(rec, prev, *q))
                        .map(|(q, _)| *q)
                        .collect();
                    cands.push(Candidate { win, rec, areas, foreign, old: h.areas, skipped: h.skipped });
                }
                None if h.skipped => cleared.extend(h.areas),
                None => {}
            }
        }
        let mut writes = Vec::new();
        if !cands.is_empty()
            && let Some(view) = view.as_ref()
        {
            let handles: Vec<u64> = cands.iter().map(|c| c.win.win().handle()).collect();
            writes_after(view, &handles, &mut writes);
        }
        // Each window dropped plots again: its writes, and the last frame's writes of its plot, may drop more.
        loop {
            let ranges: Vec<Record> = cands.iter().map(|c| c.rec).collect();
            let (keep, dropped): (Vec<Candidate>, Vec<Candidate>) = cands.into_iter().partition(|c| {
                !c.areas.iter().any(|a| clear.iter().chain(&cleared).chain(&writes).any(|r| r.overlaps(a)))
                    && c.foreign.iter().all(|q| ranges.iter().any(|rec| in_plot(*rec, prev, *q)))
            });
            cands = keep;
            if dropped.is_empty() {
                break;
            }
            let handles: Vec<u64> = cands.iter().map(|c| c.win.win().handle()).collect();
            for d in dropped {
                d.win.win().upd(|s| s.redraw = None);
                if d.skipped {
                    cleared.extend(d.old);
                }
                writes_of(d.win.as_ref(), &handles, &mut writes);
            }
        }
        let mut exempt = Vec::with_capacity(cands.len());
        for c in cands {
            out.extend_from_slice(&c.areas);
            exempt.push((c.win.win().handle(), c.areas));
        }
        clear.extend(cleared);
        let _ = FRAMES.try_with(|f| f.borrow_mut().exempt = exempt);
    }

    /// The screen areas the windows plotted after the 3D view's paint may write in this frame (its children, then
    /// what is in front of it and of each of its ancestors), leaving out the subtrees in `held`.
    fn writes_after(view: &WinRef, held: &[u64], out: &mut Vec<Rect>) {
        for c in view.win().children().iter() {
            writes_of(c.as_ref(), held, out);
        }
        let mut node = view.clone();
        while let Some(parent) = node.win().parent() {
            let kids = parent.win().children();
            // Children are plotted back to front: the ones before `node` in the list are plotted after it.
            for k in kids.iter().take_while(|k| !std::ptr::eq(k.win(), node.win())) {
                writes_of(k.as_ref(), held, out);
            }
            node = parent;
        }
    }

    /// The screen areas a full plot of `w`'s subtree may write, leaving out the subtrees in `held`.
    fn writes_of(w: &dyn WinInterface, held: &[u64], out: &mut Vec<Rect>) {
        let s = w.win();
        let f = s.rd(|s| s.flags);
        // A hidden window plots (and its children with it) only while a fade is in progress.
        if (f & VISIBLE == 0 && !super::base::fade_in_progress(w)) || held.contains(&s.handle()) {
            return;
        }
        let buffered = s.private_buffer.borrow().is_some();
        let bbox = screen_box(s, buffered);
        if buffered {
            // Its present, unless it presents into an ancestor's private buffer.
            if f & (DRAW_ROOT | PLOT_QUEUED) != 0 || s.parent().is_none_or(|p| !p.win().rd(|s| s.own_buffer)) {
                out.push(bbox);
            }
        } else if !s.rd(|s| s.own_buffer) && !is_plain(w) && !(s.rd(|s| s.id) == VIEW3D_WIN_ID && layered()) {
            let n = out.len();
            if !w.paint_screen_areas(out) {
                out.truncate(n);
                out.push(bbox);
            }
        }
        for c in s.children().iter() {
            writes_of(c.as_ref(), held, out);
        }
    }

    /// Records a write that can change `r` (logical pixels) of the screen.
    pub fn note_write(r: Rect) {
        if r.is_empty_area() {
            return;
        }
        let _ = FRAMES.try_with(|f| {
            let mut f = f.borrow_mut();
            f.seq += 1;
            let q = f.seq;
            f.cur.push((q, r));
        });
    }

    /// Records the screen write of `this`'s own `Paint` (drawing straight on the screen): the areas it reports
    /// ([`WinInterface::paint_screen_areas`]), else its whole area.
    pub fn note_paint(this: &dyn WinInterface) {
        let mut areas = Vec::new();
        if this.paint_screen_areas(&mut areas) {
            for r in areas {
                note_write(r);
            }
        } else {
            note_write(this.win().rd(|s| s.abs_area));
        }
    }

    fn now() -> (u64, u64) {
        FRAMES.try_with(|f| (f.borrow().frame, f.borrow().seq)).unwrap_or((0, 0))
    }

    /// A buffer's identity: the Graphic buffer behind a `GBuf` (a new wrapper every `ActiveDrawBuffer`), else the
    /// buffer itself.
    fn buffer_id(b: &Rc<dyn BufferInterface>) -> usize {
        #[cfg(feature = "graphic")]
        if let Some(g) = b.graphic_buffer() {
            return Rc::as_ptr(&g).cast::<()>() as usize;
        }
        Rc::as_ptr(b).cast::<()>() as usize
    }

    /// Hashes what a paint reading `b` (a bitmap it blits) depends on: the buffer, its size and, for a Graphic
    /// buffer, its change counter (bumped by every write lock).
    pub fn hash_buffer(b: &Rc<dyn BufferInterface>, h: &mut DefaultHasher) {
        buffer_id(b).hash(h);
        (b.width(), b.height()).hash(h);
        #[cfg(feature = "graphic")]
        if let Some(g) = b.graphic_buffer() {
            g.get_change_counter().hash(h);
        }
    }

    fn screen_id() -> usize {
        services::gs().and_then(|g| g.active_draw_buffer()).map_or(0, |b| buffer_id(&b))
    }

    /// Whether `b` is the screen.
    pub fn is_screen(b: &Rc<dyn BufferInterface>) -> bool {
        let id = buffer_id(b);
        id != 0 && id == screen_id()
    }

    fn hash_rect(r: Rect, h: &mut DefaultHasher) {
        (r.left, r.top, r.right, r.bottom).hash(h);
    }

    /// A plain `Window` (its `Paint` paints nothing), not a subclass.
    pub fn is_plain(w: &dyn WinInterface) -> bool {
        let any: &dyn Any = w;
        any.type_id() == TypeId::of::<Window>()
    }

    /// No draw root below a clean buffered window (`PlotComposite` would queue it for the strategy).
    fn no_draw_root_below(w: &dyn WinInterface) -> bool {
        w.win().children().iter().all(|c| !c.get_flag(DRAW_ROOT) && no_draw_root_below(c.as_ref()))
    }

    /// Whether a plot of `w` (flags `f`) changes it through a fade in this frame: a shown fade-capable window advances
    /// a fade of any non-zero duration (`fade_advance`), and a hidden one plots only while a fade is in progress. The
    /// fade flag itself stays on a fade-capable window for good; while no fade runs its plot is like any other.
    fn fade_running(w: &dyn WinInterface, f: u32) -> bool {
        if f & (PRIVATE_BUFFER | FADE) != PRIVATE_BUFFER | FADE {
            return false;
        }
        if f & VISIBLE == 0 {
            return super::base::fade_in_progress(w);
        }
        w.get_param(crate::ids::PARAM_FADE_DURATION).is_some_and(|v| v.borrow().get_i32().unwrap_or(0) != 0)
    }

    /// The screen box a plot of `s` can write: a window with a private buffer presents it at its blit area (at its own
    /// area when queued as a draw root); one without draws at its own area only, and its blit area, computed only
    /// while it has a private buffer, may be long out of date.
    fn screen_box(s: &Window, buffered: bool) -> Rect {
        let abs = s.rd(|s| s.abs_area);
        if buffered { abs.union_rect(&s.rd(|s| s.blt_area)) } else { abs }
    }

    fn push_area(areas: &mut Vec<Rect>, r: Rect) {
        if !r.is_empty_area() {
            areas.push(r);
        }
    }

    /// Hashes `w`'s subtree into `h` and pushes its screen areas, or returns false when it may not be skipped.
    /// `root`: `w` is the window skipped (its own filters see the plot message before the skip).
    fn walk(w: &dyn WinInterface, root: bool, h: &mut DefaultHasher, areas: &mut Vec<Rect>) -> bool {
        let s = w.win();
        let f = s.rd(|s| s.flags);
        if f & DRAW_ROOT != 0
            || fade_running(w, f)
            || s.rd(|s| s.id) == VIEW3D_WIN_ID
            || (!root && !s.filters.borrow().is_empty())
        {
            return false;
        }
        (std::ptr::from_ref(s) as usize).hash(h);
        (f & !(PLOT_QUEUED | PRIVATE_BUFFER_DIRTY)).hash(h);
        for r in [s.rd(|s| s.abs_area), s.rd(|s| s.blt_area), s.rd(|s| s.area_to_draw_to), s.rd(|s| s.draw_area)] {
            hash_rect(r, h);
        }
        s.rd(|s| s.shade_color).hash(h);
        if f & VISIBLE == 0 {
            return true;
        }
        let pb = s.private_buffer.borrow().clone();
        let bbox = screen_box(s, pb.is_some());
        if let Some(pb) = pb {
            if s.rd(|s| s.invalid) || !no_draw_root_below(w) {
                return false;
            }
            buffer_id(&pb).hash(h);
            pb.get_shade_color().hash(h);
            push_area(areas, bbox);
            return true;
        }
        if s.rd(|s| s.own_buffer) {
            return false;
        }
        if is_plain(w) {
            push_area(areas, bbox);
        } else if w.paint_state(h) {
            let mut painted = Vec::new();
            if w.paint_screen_areas(&mut painted) {
                for r in painted {
                    push_area(areas, r);
                }
            } else {
                push_area(areas, bbox);
            }
        } else {
            return false;
        }
        let kids = s.children();
        kids.len().hash(h);
        kids.iter().all(|c| walk(c.as_ref(), false, h, areas))
    }

    /// The subtree's signature and screen areas, or None when the subtree may never be skipped.
    fn signature(this: &dyn WinInterface) -> Option<(u64, Vec<Rect>)> {
        let w = this.win();
        let parent = w.parent()?;
        if w.private_buffer.borrow().is_some() {
            // Skipped as a whole only when its present goes straight to the screen.
            let pw = parent.win();
            if pw.rd(|s| s.own_buffer) || pw.private_buffer.borrow().is_some() || w.rd(|s| s.flags) & PLOT_QUEUED != 0 {
                return None;
            }
        }
        if !layered() {
            let mut p = Some(parent);
            while let Some(pw) = p {
                if pw.win().rd(|s| s.id) == VIEW3D_WIN_ID {
                    return None;
                }
                p = pw.win().parent();
            }
        }
        let mut h = DefaultHasher::new();
        screen_id().hash(&mut h);
        let mut areas = Vec::new();
        if !walk(this, true, &mut h, &mut areas) {
            return None;
        }
        Some((h.finish(), areas))
    }

    /// `PlotComposite`'s question: whether this window's plot can be skipped this frame (then it is marked seen).
    pub fn try_skip(this: &dyn WinInterface) -> bool {
        let w = this.win();
        let handle = w.handle();
        let (cleared, promised) = FRAMES
            .try_with(|f| {
                let mut f = f.borrow_mut();
                let i = f.exempt.iter().position(|(h, _)| *h == handle);
                (f.after_view && f.staged, i.map(|i| f.exempt.swap_remove(i).1))
            })
            .unwrap_or((false, None));
        let layered = layered();
        // Over the 3D view the stage cleared what was painted, except what it held; without a stage in this frame
        // nothing was cleared.
        let allowed = !(layered && cleared) || promised.is_some();
        let clean = match (allowed, w.rd(|s| s.redraw)) {
            (true, Some(rec)) => signature(this)
                .filter(|(sig, areas)| is_clean(rec, *sig, areas, promised.is_none()))
                .map(|(_, a)| (rec, a)),
            _ => None,
        };
        if let Some((rec, areas)) = clean {
            {
                let v = Some(Record { seen: rec.seen.wrapping_add(1), ..rec });
                w.upd(|s| s.redraw = v);
            };
            if layered {
                hold(this, areas, true);
            }
            let _ = LAST_SKIP.try_with(|l| l.set(Some(handle)));
            #[cfg(test)]
            let _ = tests::SKIPPED.try_with(|n| n.borrow_mut().push(handle));
            return true;
        }
        // Promised to stay on the UI layer but plotted after all: the pixels there are the old paint, so the next
        // frame clears the areas and the window paints them again.
        for r in promised.unwrap_or_default() {
            crate::exposed::record(r);
        }
        false
    }

    /// The write number before a full plot ([`end_plot`] takes it back).
    pub fn begin_plot() -> u64 {
        now().1
    }

    /// [`begin_plot`] for a buffered window's `Plot`, which then asks [`skipped`] whether to present.
    pub fn begin_buffered_plot() -> u64 {
        let _ = LAST_SKIP.try_with(|l| l.set(None));
        begin_plot()
    }

    /// Whether `this` was skipped as a whole since its [`begin_buffered_plot`].
    pub fn skipped(this: &dyn WinInterface) -> bool {
        LAST_SKIP.try_with(Cell::get).ok().flatten() == Some(this.win().handle())
    }

    /// After a full plot: records the subtree's signature and the writes the plot made.
    pub fn end_plot(this: &dyn WinInterface, start: u64) {
        let (frame, end) = now();
        let epoch = FRAMES.try_with(|f| f.borrow().epoch).unwrap_or(0);
        let sig = signature(this);
        let rec = sig.as_ref().map(|(sig, _)| Record { sig: *sig, frame, start, end, seen: frame, epoch });
        this.win().upd(|s| s.redraw = rec);
        if let Some((_, areas)) = sig
            && layered()
        {
            hold(this, areas, false);
        }
    }

    #[cfg(test)]
    pub(super) mod tests {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        use framework::math::Rect;

        use super::VIEW3D_WIN_ID;
        use crate::flags::PRIVATE_BUFFER;
        use crate::testing::{self, TestGraphicSystem};
        use crate::win::{WinInterface, WinRef, Window, finish_new};

        thread_local! {
            /// The handles of the windows skipped on this thread, in order.
            pub(in crate::win) static SKIPPED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
        }

        /// The skips made on this thread.
        pub(in crate::win) fn skips() -> u32 {
            SKIPPED.with(|s| u32::try_from(s.borrow().len()).unwrap_or(u32::MAX))
        }

        /// The skips of `w` made on this thread.
        pub(in crate::win) fn skips_of(w: &dyn WinInterface) -> u32 {
            let h = w.win().handle();
            SKIPPED.with(|s| u32::try_from(s.borrow().iter().filter(|x| **x == h).count()).unwrap_or(u32::MAX))
        }

        /// A window whose `Paint` fills its area with one colour and counts its paints.
        struct Painter {
            win: Window,
            color: Cell<u32>,
            paints: Cell<u32>,
        }

        impl WinInterface for Painter {
            crate::impl_win_plumbing!(win);
            fn on_paint(&self) -> bool {
                self.paints.set(self.paints.get() + 1);
                if let Some(dc) = self.get_draw_context() {
                    let a = self.get_area();
                    dc.set_color(self.color.get());
                    dc.fill(&Rect::new(0, 0, a.width(), a.height()));
                }
                true
            }
        }

        fn painter(parent: &WinRef, color: u32, area: [i32; 4], buffered: bool) -> Rc<Painter> {
            let p = finish_new(Painter { win: Window::new(), color: Cell::new(color), paints: Cell::new(0) });
            p.init();
            p.set_area(area[0], area[1], area[2], area[3]);
            let r: WinRef = p.clone();
            parent.child_add(&r);
            if buffered {
                p.set_flag(PRIVATE_BUFFER, true);
            }
            p.show_window();
            p
        }

        fn container(parent: &WinRef, area: [i32; 4]) -> WinRef {
            let c: WinRef = finish_new(Window::new());
            c.init();
            c.set_area(area[0], area[1], area[2], area[3]);
            parent.child_add(&c);
            c.show_window();
            c
        }

        /// A plain container (40, 10)-(100, 60) holding a buffered red painter, plotted once.
        fn scene() -> (Rc<crate::mgr::WindowManager>, Rc<TestGraphicSystem>, WinRef, WinRef, Rc<Painter>) {
            let (wm, gs) = testing::setup(160, 80);
            let main = wm.get_main_window().unwrap();
            let c = container(&main, [40, 10, 100, 60]);
            let p = painter(&c, 0xFFFF_0000, [5, 5, 45, 35], true);
            wm.invalidate_all_windows();
            wm.plot();
            (wm, gs, main, c, p)
        }

        fn pixel(gs: &TestGraphicSystem, x: usize, y: usize) -> [u8; 3] {
            let px = gs.screen.to_rgba();
            let i = (y * 160 + x) * 4;
            [px[i], px[i + 1], px[i + 2]]
        }

        /// Nothing changed: the second frame skips the container and the screen keeps the same pixels.
        #[test]
        fn a_clean_container_is_skipped_and_the_screen_is_unchanged() {
            let (wm, gs, _main, _c, p) = scene();
            let before = gs.screen.to_rgba();
            let n = skips();
            wm.plot();
            assert_eq!(skips(), n + 1, "the clean container was skipped");
            assert_eq!(p.paints.get(), 1, "the clean private buffer was not repainted");
            assert_eq!(gs.screen.to_rgba(), before);
            assert_eq!(pixel(&gs, 50, 20), [255, 0, 0]);
            wm.plot();
            assert_eq!(skips(), n + 2, "and stays skipped while nothing changes");
        }

        /// An invalidate below the container plots it again, and the new pixels reach the screen.
        #[test]
        fn an_invalidated_child_is_plotted_again() {
            let (wm, gs, _main, _c, p) = scene();
            wm.plot();
            let n = skips();
            p.color.set(0xFF00_00FF);
            p.invalidate_self();
            wm.plot();
            assert_eq!(skips(), n, "an invalid buffered child forces the full plot");
            assert_eq!(p.paints.get(), 2);
            assert_eq!(pixel(&gs, 50, 20), [0, 0, 255]);
        }

        /// A move, a resize, a hide or a show of anything in the subtree changes its signature.
        #[test]
        fn geometry_and_visibility_changes_force_the_full_plot() {
            let (wm, _gs, _main, c, p) = scene();
            wm.plot();
            let n = skips();
            p.set_area(6, 5, 46, 35);
            wm.plot();
            assert_eq!(skips(), n, "moved child");
            wm.plot();
            assert_eq!(skips(), n + 1);
            c.set_area(40, 10, 110, 60);
            wm.plot();
            assert_eq!(skips(), n + 1, "resized container");
            wm.plot();
            p.hide_window();
            wm.plot();
            assert_eq!(skips(), n + 2, "hidden child");
            wm.plot();
            p.show_window();
            wm.plot();
            assert_eq!(skips(), n + 3, "shown child");
        }

        /// Another window painting over the container's area every frame keeps it from being skipped; one
        /// elsewhere does not.
        #[test]
        fn a_foreign_write_over_the_area_forces_the_full_plot() {
            let (wm, _gs, main, c, _p) = scene();
            let over = painter(&main, 0x8000_FF00, [90, 50, 120, 70], false);
            wm.plot();
            let n = skips_of(c.as_ref());
            wm.plot();
            wm.plot();
            assert_eq!(skips_of(c.as_ref()), n, "a sibling paints over the container every frame");
            over.set_area(130, 65, 150, 75);
            wm.plot();
            wm.plot();
            assert!(skips_of(c.as_ref()) > n, "a sibling elsewhere does not block the skip");
        }

        /// The 3D view (its hole is cleared every frame) and everything inside it always plot.
        #[test]
        fn the_3d_view_and_its_descendants_are_never_skipped() {
            let (wm, _gs, main, c, _p) = scene();
            c.set_id(VIEW3D_WIN_ID);
            let inner = container(&c, [0, 0, 20, 20]);
            let _q = painter(&inner, 0xFF00_FF00, [0, 0, 10, 10], true);
            let other = container(&main, [0, 62, 30, 80]);
            let _r = painter(&other, 0xFF00_FF00, [0, 0, 10, 10], true);
            other.set_id(VIEW3D_WIN_ID);
            wm.invalidate_all_windows();
            wm.plot();
            let n = skips();
            wm.plot();
            wm.plot();
            assert_eq!(skips(), n);
        }

        /// A container with a painting window inside it is not a plain container: never skipped.
        #[test]
        fn a_subtree_that_paints_on_the_screen_is_never_skipped() {
            let (wm, _gs, _main, c, _p) = scene();
            let _q = painter(&c, 0xFF00_FF00, [0, 40, 10, 50], false);
            wm.plot();
            let n = skips_of(c.as_ref());
            wm.plot();
            wm.plot();
            assert_eq!(skips_of(c.as_ref()), n);
        }

        /// A stand-in 3D view: like the front end's stage, its paint first asks which windows over it are held.
        struct View3d {
            win: Window,
            avoid: RefCell<Vec<Rect>>,
            held: RefCell<Vec<Rect>>,
        }

        impl WinInterface for View3d {
            crate::impl_win_plumbing!(win);
            fn on_paint(&self) -> bool {
                super::held_areas(&mut self.avoid.borrow().clone(), &mut self.held.borrow_mut());
                true
            }
        }

        /// A 3D view (id `VIEW3D_WIN_ID`, a painting window the whole screen wide) under a panel that is a plain
        /// container holding a buffered painter, plotted once.
        fn city_scene() -> (Rc<crate::mgr::WindowManager>, Rc<View3d>, WinRef, Rc<Painter>) {
            let (wm, _gs) = testing::setup(160, 80);
            let main = wm.get_main_window().unwrap();
            // A window added later is in front (children are plotted back to front), so the panel comes second.
            let view = finish_new(View3d {
                win: Window::new(),
                avoid: RefCell::new(Vec::new()),
                held: RefCell::new(Vec::new()),
            });
            view.init();
            view.set_area(0, 0, 160, 80);
            let r: WinRef = view.clone();
            main.child_add(&r);
            view.show_window();
            view.set_id(VIEW3D_WIN_ID);
            let c = container(&main, [40, 10, 100, 60]);
            let p = painter(&c, 0xFFFF_0000, [5, 5, 45, 35], true);
            wm.invalidate_all_windows();
            wm.plot();
            (wm, view, c, p)
        }

        /// Behaviour (the classic UI over the 3D view, live play with the GUI on its own alpha layer): the 3D view's
        /// paint of its whole area is no write that can change a panel over it, so the panel paints once and is
        /// skipped from then on, listed as held (its pixels stay on the layer) until something invalidates, moves or
        /// hides it. Why: the 3D view lives on another layer; only the panel's own pixels are on the UI layer.
        #[test]
        fn a_panel_over_the_3d_view_is_skipped_while_the_ui_is_a_layer() {
            super::set_layered(true);
            let (wm, view, c, p) = city_scene();
            let n = skips();
            for i in 1..=3 {
                wm.plot();
                assert_eq!(skips(), n + i, "frame {i}: the panel is skipped");
                if i > 1 {
                    let held = view.held.borrow();
                    assert!(
                        held.iter().any(|r| r.left <= 40 && r.top <= 10 && r.right >= 100 && r.bottom >= 60),
                        "{held:?}"
                    );
                }
            }
            assert_eq!(p.paints.get(), 1, "painted once");
            // Invalidated: the next stage does not hold it (it is cleared like any paint) and it plots again.
            p.color.set(0xFF00_00FF);
            p.invalidate_self();
            let m = skips();
            wm.plot();
            assert!(view.held.borrow().is_empty(), "{:?}", view.held.borrow());
            assert_eq!(skips(), m, "invalidated: plotted");
            assert_eq!(p.paints.get(), 2);
            wm.plot();
            assert_eq!(skips(), m + 1, "and skipped again once painted");
            // An area the front end clears anyway (a window that left it) is never held: the panel plots again.
            view.avoid.borrow_mut().push(Rect::new(50, 20, 60, 30));
            let k = skips();
            wm.plot();
            assert!(view.held.borrow().is_empty());
            assert_eq!(skips(), k, "its record is gone: plotted");
            view.avoid.borrow_mut().clear();
            wm.plot();
            wm.plot();
            assert!(!view.held.borrow().is_empty());
            // Hidden: not held (and not plotted: the front end clears the area it exposed).
            c.hide_window();
            wm.plot();
            assert!(view.held.borrow().is_empty(), "{:?}", view.held.borrow());
            super::set_layered(false);
        }

        /// Without a UI layer (the old composition, deterministic and automated runs) the 3D view's paint is a write
        /// over the panel's area every frame: the panel is never skipped and nothing is held.
        #[test]
        fn a_panel_over_the_3d_view_is_never_skipped_without_a_ui_layer() {
            super::set_layered(false);
            let (wm, _view, _c, p) = city_scene();
            let n = skips();
            for _ in 0..3 {
                wm.plot();
            }
            assert_eq!(skips(), n);
            assert_eq!(p.paints.get(), 1, "a valid buffered panel is not painted again, only presented");
            assert!(_view.held.borrow().is_empty());
        }

        /// Plots a clean subtree (a container with a buffered painter) twice under the given mode and returns how many of
        /// the two plots were full plots (the others were skipped).
        fn full_plots_of_two(deterministic: bool) -> u32 {
            let _mode = framework::clock::deterministic_on_this_thread(deterministic);
            let (wm, _gs) = testing::setup(160, 80);
            let main = wm.get_main_window().unwrap();
            let c = container(&main, [40, 10, 100, 60]);
            let p = painter(&c, 0xFFFF_0000, [5, 5, 45, 35], true);
            wm.invalidate_all_windows();
            let skips_before = skips();
            wm.plot();
            wm.plot();
            assert_eq!(p.paints.get(), 1, "the buffered painter paints once in either mode");
            2 - (skips() - skips_before)
        }

        /// Behaviour: a clean subtree plotted twice is plotted twice in the deterministic kernel and once in live play,
        /// and a retained UI layer changes nothing in the deterministic kernel (no skip, no record, nothing held).
        /// Why: the skip is a live-only optimisation; the deterministic run must plot exactly like the original.
        #[test]
        fn the_deterministic_kernel_never_skips() {
            assert_eq!(full_plots_of_two(false), 1, "live play skips the second plot of the clean subtree");
            assert_eq!(full_plots_of_two(true), 2, "the deterministic kernel plots it again");

            let _mode = framework::clock::deterministic_on_this_thread(true);
            super::set_layered(true);
            assert!(!super::active());
            assert!(!super::layered(), "a UI layer is never on in the deterministic kernel");
            let (wm, _gs, _main, c, _p) = scene();
            wm.plot();
            wm.plot();
            assert!(c.win().rd(|s| s.redraw).is_none(), "nothing is recorded");
            let mut held = vec![Rect::new(0, 0, 1, 1)];
            super::held_areas(&mut Vec::new(), &mut held);
            assert!(held.is_empty());
            super::set_layered(false);
        }
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WinState::new();
        assert_eq!(s.id, 0);
        assert_eq!(s.notification_target_handle, 0);
        assert_eq!(s.key_equivalent, 0);
        assert_eq!(s.invalid, true);
        assert_eq!(s.own_buffer, false);
        assert_eq!(s.in_filter_dispatch, false);
        assert_eq!(s.fade_in_period, 500);
        assert_eq!(s.fade_out_period, 500);
        assert_eq!(s.instance_id, 0);
        assert_eq!(s.fill_color_rgb, 0);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let cell = RefCell::new(WinState::new());
        {
            let v = cell.borrow().id.clone();
            cell.borrow_mut().id = v;
        }
        {
            let v = cell.borrow().abs_area.clone();
            cell.borrow_mut().abs_area = v;
        }
        {
            let v = cell.borrow().area_to_draw_to.clone();
            cell.borrow_mut().area_to_draw_to = v;
        }
        {
            let v = cell.borrow().draw_area.clone();
            cell.borrow_mut().draw_area = v;
        }
        {
            let v = cell.borrow().notification_target_handle.clone();
            cell.borrow_mut().notification_target_handle = v;
        }
        {
            let v = cell.borrow().key_equivalent.clone();
            cell.borrow_mut().key_equivalent = v;
        }
        {
            let v = cell.borrow().invalid.clone();
            cell.borrow_mut().invalid = v;
        }
        {
            let v = cell.borrow().own_buffer.clone();
            cell.borrow_mut().own_buffer = v;
        }
        {
            let v = cell.borrow().in_filter_dispatch.clone();
            cell.borrow_mut().in_filter_dispatch = v;
        }
        {
            let v = cell.borrow().fade_in_period.clone();
            cell.borrow_mut().fade_in_period = v;
        }
        {
            let v = cell.borrow().fade_out_period.clone();
            cell.borrow_mut().fade_out_period = v;
        }
        {
            let v = cell.borrow().mouse_down_offset.clone();
            cell.borrow_mut().mouse_down_offset = v;
        }
        {
            let v = cell.borrow().area.clone();
            cell.borrow_mut().area = v;
        }
        {
            let v = cell.borrow().blt_area.clone();
            cell.borrow_mut().blt_area = v;
        }
        {
            let v = cell.borrow().flags.clone();
            cell.borrow_mut().flags = v;
        }
        {
            let v = cell.borrow().instance_id.clone();
            cell.borrow_mut().instance_id = v;
        }
        {
            let v = cell.borrow().shade_color.clone();
            cell.borrow_mut().shade_color = v;
        }
        {
            let v = cell.borrow().fill_color_rgb.clone();
            cell.borrow_mut().fill_color_rgb = v;
        }
        {
            let v = cell.borrow().redraw.clone();
            cell.borrow_mut().redraw = v;
        }
        let _shared = (cell.borrow(), cell.borrow());
    }
}
