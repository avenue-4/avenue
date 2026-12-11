//! One object with four faces: the drag-and-drop manager interface, a message filter installed on every drop-source proxy window, a system service, and the window itself, which shows the drag image under the cursor and holds the mouse capture while dragging.
//! A left press on a proxy window creates a drag of type `DRAG_TYPE_WINDOW`, with the window in the variant, and starts it pending. The next move over the source takes the capture. The first captured move begins the drag (`MSG_DRAG_BEGIN`, and the window joins the main window). Later moves drag the image and track the window under the cursor (`MSG_DRAG_LEAVE` / `MSG_DRAG_ENTER` / `MSG_DRAG_OVER`). Releasing the drag button drops (`MSG_DROP`). ESC, another press, or losing the capture cancels (`MSG_DRAG_CANCEL`).
//! Messages to the windows are `{code, DragData*, x, y}`. Here `p1` is 0 and the drag data travels in [`Message::obj`] as the manager's `Rc<RefCell<DragData>>` ([`drag_data_of`]). `p2`/`p3` hold the last mouse position, zero-extended.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;
use framework::variant::VariantValue;

use crate::com::{self, WinObject};
use crate::draw::BufferInterface;
use crate::flags::*;
use crate::ids;
use crate::message::{Message, WinPayload, msg, vk};
use crate::services;
use crate::win::{self, WinInterface, WinMessageFilter, WinRef, Window, base};
use framework::cast::*;

// ---------------------------------------------------------------------------
// Identifiers
// ---------------------------------------------------------------------------

/// WinCOMDirector: AddCls(-1408731944, `CreateWinDragAndDropManager`)
pub const CLSID_GZWIN_DRAG_AND_DROP_MANAGER: u32 = ids::CLSID_GZWIN_DRAG_AND_DROP_MANAGER;
/// Interface ID for the drag-and-drop manager face.
pub const IID_IGZWINDRAGANDDROPMANAGER: u32 = 0x4C08_74D7;
/// Interface ID for the message-filter face installed on proxy windows.
pub const IID_IGZWINMESSAGEFILTER: u32 = 0xC6AE_7085;
/// ctor: SystemService(201880774, 1249999, 1249999)
pub const SERVICE_ID: u32 = 0x0C08_74C6;
pub const SERVICE_PRIORITY: i32 = 0x0013_12CF;
pub const SERVICE_TICK_PRIORITY: i32 = 0x0013_12CF;

// ---------------------------------------------------------------------------
// Messages sent to the drop target and the source (SendMessageA)
// ---------------------------------------------------------------------------

/// `OnMouseMove`, first move past the threshold: 0xAC0FE76D (-1408243859).
pub const MSG_DRAG_BEGIN: u32 = 0xAC0F_E76D;
/// `OnMouseMove`, to the previous target when the target changes:
/// 0x6C085F45 (1812488005).
pub const MSG_DRAG_LEAVE: u32 = 0x6C08_5F45;
/// `OnMouseMove`, to a new target: 0xAC085F43 (-1408737469).
pub const MSG_DRAG_ENTER: u32 = 0xAC08_5F43;
/// `OnMouseMove`, every move while dragging: 0xAC085F47 (-1408737465).
pub const MSG_DRAG_OVER: u32 = 0xAC08_5F47;
/// Drop: 0x8C085F48 (-1945608376).
pub const MSG_DROP: u32 = 0x8C08_5F48;
/// `CancelDrag` (not while pending): 0x8C0A1FCC (-1945493556).
pub const MSG_DRAG_CANCEL: u32 = 0x8C0A_1FCC;

/// `DoMessage` (filter, left press): `CreateDragData` type 0xCC0CAE33 (-871584205).
pub const DRAG_TYPE_WINDOW: u32 = 0xCC0C_AE33;
/// The button whose release drops. 0xAC0C7F4A (-1408467126)
/// is the left button (also the `DragData` default).
pub const DRAG_BUTTON_LEFT: u32 = 0xAC0C_7F4A;
/// 0x0C0C7F51 (202145617): the right button (`OnMouseUpR`).
pub const DRAG_BUTTON_RIGHT: u32 = 0x0C0C_7F51;

/// `OnMouseMove`: a pending drag begins when `|dx| > 3` or `|dy| >= 4`.
pub const DRAG_THRESHOLD_X: i32 = 3;
pub const DRAG_THRESHOLD_Y: i32 = 4;
/// `AddWindow`: SetSize(16, 16) without an image.
pub const DEFAULT_IMAGE_SIZE: i32 = 16;
/// `EndCaptureSourceWindowImage`: COM()->GetClassObject(0xC470D325,
/// 0x20732180) (a PixelBuffer) and Init(w, h, {9, 32}).
pub const CLSID_GZBUFFER: u32 = 0xC470_D325;
pub const IID_IGZBUFFER: u32 = 0x2073_2180;
pub const IMAGE_COLOR_TYPE: u32 = 9;

/// The VariantValue of a `DragData`. The framework's `VariantValue` has no case for
/// type 16 (VariantValue(Object*), `AddRef`'d object), which is what the
/// filter stores (the source window), so this adds it.
#[derive(Clone)]
pub enum DragVariant {
    /// Every other VariantValue type.
    Value(VariantValue),
    /// Type 16 holding a window (None = null pointer).
    Win(Option<WinRef>),
    /// Type 16 holding another object (a Object).
    Object(Rc<dyn framework::Object>),
}

impl Default for DragVariant {
    /// `VariantValue()`: type 0.
    fn default() -> Self {
        DragVariant::Value(VariantValue::None)
    }
}

impl DragVariant {
    /// The VariantValue type field.
    pub fn type_id(&self) -> u16 {
        match self {
            DragVariant::Value(v) => v.type_id(),
            DragVariant::Win(_) | DragVariant::Object(_) => 16,
        }
    }

    pub fn as_win(&self) -> Option<WinRef> {
        match self {
            DragVariant::Win(w) => w.clone(),
            _ => None,
        }
    }
}

/// Drag payload record, 0x60 bytes in size.
#[derive(Clone)]
pub struct DragData {
    /// Drag type; 0 = no drag (`is_dragging`).
    pub drag_type: u32,
    /// Variant payload.
    pub data: DragVariant,
    /// Source window (holds a reference).
    pub source: Option<WinRef>,
    /// Press point in source-window coordinates (the grab
    /// offset of the image)
    pub grab_x: i32,
    pub grab_y: i32,
    /// Drop target under the cursor (holds a reference).
    pub target: Option<WinRef>,
    /// Last mouse position, drag-window coordinates
    pub x: i32,
    pub y: i32,
    /// Images (reference-counted buffers).
    pub image: Option<Rc<dyn BufferInterface>>,
    pub image_alt: Option<Rc<dyn BufferInterface>>,
    /// The paint routine draws `image_alt` when this is 1, else `image`.
    pub image_index: u32,
    /// Waiting for the drag threshold.
    pub pending: bool,
    /// The button whose release drops.
    pub button: u32,
}

impl Default for DragData {
    /// The default value, as built inline by Init and the message handler: type 0, empty variant,
    /// fields from `source` through `pending` zero, `button` = `DRAG_BUTTON_LEFT`.
    fn default() -> Self {
        DragData {
            drag_type: 0,
            data: DragVariant::default(),
            source: None,
            grab_x: 0,
            grab_y: 0,
            target: None,
            x: 0,
            y: 0,
            image: None,
            image_alt: None,
            image_index: 0,
            pending: false,
            button: DRAG_BUTTON_LEFT,
        }
    }
}

impl DragData {
    /// Assignment from another value (inlined into `start_drag` and `set_drag_data`): copies every
    /// field, with the reference-counted pointers and the `grab_x` and `grab_y` pair skipped on
    /// self-assignment.
    pub fn assign_from(&mut self, src: &DragData) {
        self.drag_type = src.drag_type;
        self.data = src.data.clone();
        self.source = src.source.clone();
        self.grab_x = src.grab_x;
        self.grab_y = src.grab_y;
        self.target = src.target.clone();
        self.x = src.x;
        self.y = src.y;
        self.image = src.image.clone();
        self.image_alt = src.image_alt.clone();
        self.button = src.button;
        self.image_index = src.image_index;
        self.pending = src.pending;
    }
}

/// The drag data a manager message carries.
pub fn drag_data_of(m: &Message) -> Option<Rc<RefCell<DragData>>> {
    m.drag_data()
}

/// A message `{code, dragData, (u32)x, (u32)y}`, with x and y from the drag data's `x` and `y`.
fn drag_message(code: u32, dd: &Rc<RefCell<DragData>>) -> Message {
    let (x, y) = {
        let d = dd.borrow();
        (d.x, d.y)
    };
    Message::new(code, 0, u64::from(x.cast_unsigned()), u64::from(y.cast_unsigned()))
        .with_payload(WinPayload::DragData(dd.clone()))
}

// ---------------------------------------------------------------------------
// Window non-virtual helpers the manager calls on its window
// ---------------------------------------------------------------------------

/// Sets the mouse capture to this window through the window manager.
fn set_capture(w: &dyn WinInterface) {
    if let (Some(m), Some(me)) = (w.win().wm(), w.win().this()) {
        m.set_capture(Some(&me));
    }
}

/// Returns whether this window currently holds the mouse capture.
fn am_capturing(w: &dyn WinInterface) -> bool {
    w.win().wm().and_then(|m| m.get_capture()).is_some_and(|c| c.win().handle() == w.win().handle())
}

/// Releases the mouse capture held by this window.
fn release_capture(w: &dyn WinInterface) {
    if let (Some(m), Some(me)) = (w.win().wm(), w.win().this()) {
        m.release_capture(Some(&me));
    }
}

/// Gives this window keyboard focus through the window manager.
fn set_focus(w: &dyn WinInterface) {
    if let (Some(m), Some(me)) = (w.win().wm(), w.win().this()) {
        m.set_focus(Some(&me));
    }
}

fn same_win(a: Option<&WinRef>, b: Option<&WinRef>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.win().handle() == b.win().handle(),
        (None, None) => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// WinDragAndDropManagerInterface
// ---------------------------------------------------------------------------

/// WinDragAndDropManagerInterface (IID 1275622615), slots after QI/AddRef/Release.
pub trait WinDragAndDropManagerInterface {
    /// Initialises the window, the same as the base window's init.
    fn init(&self) -> bool;
    /// Shuts the window down, the same as the base window's shutdown.
    fn shutdown(&self) -> bool;
    fn start_drag(&self, drag_data: Option<&Rc<RefCell<DragData>>>, pending: bool) -> bool;
    fn cancel_drag(&self) -> bool;
    fn do_drop(&self) -> bool;
    fn is_dragging(&self) -> bool;
    fn get_drag_data(&self) -> Option<Rc<RefCell<DragData>>>;
    fn set_drag_data(&self, drag_data: &Rc<RefCell<DragData>>);
    #[allow(clippy::too_many_arguments)]
    fn create_drag_data(
        &self,
        dd: &mut DragData,
        drag_type: u32,
        payload: &DragVariant,
        source: Option<&WinRef>,
        button: u32,
        x: i32,
        y: i32,
        image: Option<Rc<dyn BufferInterface>>,
        image_alt: Option<Rc<dyn BufferInterface>>,
    );
    fn add_drop_source_proxy(&self, win: Option<&WinRef>, add: bool) -> bool;
    fn add_drop_source_proxy_id(&self, id: u32, parent: Option<&WinRef>, add: bool) -> bool;
}
framework::interface_id!(dyn WinDragAndDropManagerInterface = IID_IGZWINDRAGANDDROPMANAGER);

// ---------------------------------------------------------------------------
// WinDragAndDropManager
// ---------------------------------------------------------------------------

/// Plain-data manager flags (`Send + Sync`).
#[derive(Clone, Copy, Default, Debug)]
struct DndState {
    /// Set by `init`, cleared by `shutdown`.
    inited: bool,
    /// The source's private-buffer flag before the drag forced it on.
    source_private_buffer: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<DndState>();
};

/// The drag-and-drop manager window.
pub struct WinDragAndDropManager {
    /// The window part of the manager.
    win: Window,
    self_weak: RefCell<Weak<WinDragAndDropManager>>,
    /// Init/Shutdown flag and the source's saved private-buffer flag.
    st: Cell<DndState>,
    /// The current `DragData`, if any (created by Init, deleted by Shutdown).
    drag_data: RefCell<Option<Rc<RefCell<DragData>>>>,
    /// A list of drop-source proxy windows, each reference-counted.
    proxies: RefCell<Vec<WinRef>>,
}

framework::concrete_slot!(WinDragAndDropManager);

impl WinDragAndDropManager {
    /// Starts with no drag data, both state flags cleared, and an empty proxy list.
    pub fn new() -> Rc<WinDragAndDropManager> {
        let m = win::finish_new(WinDragAndDropManager {
            win: Window::new(),
            self_weak: RefCell::new(Weak::new()),
            st: Cell::new(DndState::default()),
            drag_data: RefCell::new(None),
            proxies: RefCell::new(Vec::new()),
        });
        *m.self_weak.borrow_mut() = Rc::downgrade(&m);
        Self::publish_concrete(&m);
        m
    }

    /// Returns the service ID of this system service.
    pub fn service_id(&self) -> u32 {
        SERVICE_ID
    }

    /// Applies `f` to the flag state (a `Copy` read-modify-write; no borrow is held).
    fn update(&self, f: impl FnOnce(&mut DndState)) {
        let mut d = self.st.get();
        f(&mut d);
        self.st.set(d);
    }

    pub fn is_inited(&self) -> bool {
        self.st.get().inited
    }

    pub fn source_private_buffer_flag(&self) -> bool {
        self.st.get().source_private_buffer
    }

    /// The proxy windows, in insertion order.
    pub fn proxies(&self) -> Vec<WinRef> {
        self.proxies.borrow().clone()
    }

    /// `&f8`, the WinMessageFilter face.
    fn as_filter(&self) -> Option<Rc<dyn WinMessageFilter>> {
        let me = self.self_weak.borrow().upgrade()?;
        Some(me)
    }

    fn data(&self) -> Option<Rc<RefCell<DragData>>> {
        self.drag_data.borrow().clone()
    }

    /// (target, source) of the drag data.
    fn ends(dd: &RefCell<DragData>) -> (Option<WinRef>, Option<WinRef>) {
        let d = dd.borrow();
        (d.target.clone(), d.source.clone())
    }

    /// Sends the message to `a`, then to `b`. Each one is only messaged if the window manager knows it and it supports the expected interface. The same message object goes to both.
    pub fn send_message(a: Option<&WinRef>, b: Option<&WinRef>, m: &mut Message) {
        let Some(wm) = services::wm() else { return };
        for w in [a, b].into_iter().flatten() {
            if wm.is_window_valid(Some(w)) && w.query_interface(ids::IID_GZWIN_BASE) {
                w.do_message(m);
            }
        }
    }

    /// Adds the drag window to the main window if it is not already there. It is placed at the press point, converted from source to main-window coordinates, and sized to the image (16x16 without one).
    pub fn add_window(&self) {
        let Some(dd) = self.data() else { return };
        let Some(main) = self.get_main_window() else { return };
        let Some(me) = self.win.this() else { return };
        if main.child_exists(&me) {
            return;
        }
        let (mut x, mut y, src) = {
            let d = dd.borrow();
            (d.grab_x, d.grab_y, d.source.clone())
        };
        // The original calls the source without a null check.
        if let Some(s) = src.as_ref() {
            s.window_to_window_coordinates(Some(&main), &mut x, &mut y);
        }
        self.win_move_to(x, y);
        let img = dd.borrow().image.clone();
        match img {
            None => self.set_size(DEFAULT_IMAGE_SIZE, DEFAULT_IMAGE_SIZE),
            Some(b) => self.set_size(b.width().cast_signed(), b.height().cast_signed()),
        }
        main.child_add(&me);
    }

    /// Resets the drag type to 0 and releases the four window references (source, target, image, `image_alt`, in that order). Other fields are left unchanged.
    pub fn clear_drag_data(&self) {
        let Some(dd) = self.data() else { return };
        let released = {
            let mut d = dd.borrow_mut();
            d.drag_type = 0;
            (d.source.take(), d.target.take(), d.image.take(), d.image_alt.take())
        };
        drop(released);
    }

    /// While dragging with no image, snapshots the source window's private buffer into a new buffer used as both images, and sizes the window to match. Then restores the source's `PRIVATE_BUFFER` flag.
    pub fn end_capture_source_window_image(&self) {
        if !self.is_dragging() {
            return;
        }
        let Some(dd) = self.data() else { return };
        let have = {
            let d = dd.borrow();
            d.image.is_some() && d.image_alt.is_some()
        };
        if have {
            return;
        }
        // COM()->GetClassObject(PixelBuffer): an uninitialised buffer, the
        // same thing GS()->CreateBuffer gives here.
        let img = services::gs().and_then(|g| g.create_buffer());
        let src = dd.borrow().source.clone();
        let pb = src.as_ref().and_then(|s| s.get_private_buffer());
        if let Some(pb) = pb.as_ref() {
            if let Some(img) = img.as_ref() {
                img.init(pb.width(), pb.height(), IMAGE_COLOR_TYPE);
                // GetTransparentColor of the new buffer fails, leaving the
                // stack value uninitialised in the original; 0 here.
                let c = img.get_transparent_color().unwrap_or(0);
                img.fill_all(c, None);
                let sr = pb.get_buffer_area();
                let dr = img.get_buffer_area();
                img.blt(pb.as_ref(), &sr, &dr, None);
            }
            {
                let mut d = dd.borrow_mut();
                d.image = img.clone();
                d.image_alt = img.clone();
            }
            self.set_size(pb.width().cast_signed(), pb.height().cast_signed());
        }
        let src = dd.borrow().source.clone();
        if let Some(s) = src {
            s.set_flag(PRIVATE_BUFFER, self.st.get().source_private_buffer);
        }
    }
}

/// SetDestWinForDragAndDropManager(WinInterface* parent, unsigned id, void* child,
/// void* manager): the `EnumChildren` callback that looks for the drop target
/// under the cursor (`GetCursorScreenPosition`). It skips the drag window and
/// the source, needs VISIBLE and `ACCEPT_FOCUS` without `IGNORE_MOUSE` and the
/// cursor inside; a match becomes the target and its children are searched
/// too, so the last match in depth-first order wins. Always returns true.
pub fn set_dest_win_for_drag_and_drop_manager(
    _parent: &dyn WinInterface,
    _id: u32,
    child: &WinRef,
    mgr: &WinDragAndDropManager,
) -> bool {
    let Some(dd) = mgr.get_drag_data() else { return true };
    let src = dd.borrow().source.clone();
    let (cx, cy) = child.get_window_manager().map_or((0, 0), |m| m.get_cursor_screen_position());
    if child.win().handle() == mgr.win.handle()
        || src.as_ref().is_some_and(|s| s.win().handle() == child.win().handle())
    {
        return true;
    }
    if !child.get_flag(VISIBLE) || !child.get_flag(ACCEPT_FOCUS) || child.get_flag(IGNORE_MOUSE) {
        return true;
    }
    if !child.is_point_in_window_screen_coordinates(cx, cy) {
        return true;
    }
    let old = {
        let mut d = dd.borrow_mut();
        if same_win(d.target.as_ref(), Some(child)) { None } else { d.target.replace(child.clone()) }
    };
    drop(old);
    child.enum_children(ids::IID_IGZWIN, &mut |p, id, c| set_dest_win_for_drag_and_drop_manager(p, id, c, mgr));
    true
}

impl WinDragAndDropManagerInterface for WinDragAndDropManager {
    fn init(&self) -> bool {
        WinInterface::init(self)
    }

    fn shutdown(&self) -> bool {
        WinInterface::shutdown(self)
    }

    /// Starts a drag. It cancels any running drag and copies the data. Type 0 or no data means there is nothing to start, and it returns true. Otherwise it sets `pending`, and if not pending it adds the window at once.
    fn start_drag(&self, drag_data: Option<&Rc<RefCell<DragData>>>, pending: bool) -> bool {
        if !self.st.get().inited {
            return false;
        }
        if self.is_dragging() {
            self.cancel_drag();
        }
        let Some(src) = drag_data else { return true };
        if src.borrow().drag_type == 0 {
            return true;
        }
        let Some(dd) = self.data() else { return true };
        if !Rc::ptr_eq(&dd, src) {
            let copy = src.borrow().clone();
            dd.borrow_mut().assign_from(&copy);
        }
        dd.borrow_mut().pending = pending;
        if pending {
            return true;
        }
        self.add_window();
        true
    }

    /// Cancels the drag. While dragging, a started drag sends `MSG_DRAG_CANCEL` to the target and source, and the data is cleared. The capture is released if this window holds it.
    fn cancel_drag(&self) -> bool {
        if !self.st.get().inited {
            return false;
        }
        if self.is_dragging()
            && let Some(dd) = self.data()
        {
            let pending = dd.borrow().pending;
            if !pending {
                let (t, s) = Self::ends(&dd);
                if t.is_some() || s.is_some() {
                    let mut m = drag_message(MSG_DRAG_CANCEL, &dd);
                    Self::send_message(t.as_ref(), s.as_ref(), &mut m);
                }
            }
            self.clear_drag_data();
        }
        if am_capturing(self) {
            release_capture(self);
        }
        true
    }

    /// Drops the drag: sends `MSG_DROP` to the target and source, then clears the drag data. The capture is kept, because painting removes the window from its parent once nothing is dragged, which releases it.
    fn do_drop(&self) -> bool {
        if !self.st.get().inited {
            return false;
        }
        let Some(dd) = self.data() else { return true };
        let (t, s) = Self::ends(&dd);
        if t.is_some() || s.is_some() {
            let mut m = drag_message(MSG_DROP, &dd);
            Self::send_message(t.as_ref(), s.as_ref(), &mut m);
        }
        self.clear_drag_data();
        true
    }

    /// True when there is drag data with a non-zero type.
    fn is_dragging(&self) -> bool {
        self.data().is_some_and(|d| d.borrow().drag_type != 0)
    }

    /// Returns the current drag data, if any.
    fn get_drag_data(&self) -> Option<Rc<RefCell<DragData>>> {
        self.data()
    }

    /// Copies the given data into the manager's existing drag data, when it has some.
    fn set_drag_data(&self, drag_data: &Rc<RefCell<DragData>>) {
        let Some(dd) = self.data() else { return };
        if Rc::ptr_eq(&dd, drag_data) {
            return;
        }
        let copy = drag_data.borrow().clone();
        dd.borrow_mut().assign_from(&copy);
    }

    /// Fills in the drag data. The target and several other fields are reset.
    fn create_drag_data(
        &self,
        dd: &mut DragData,
        drag_type: u32,
        payload: &DragVariant,
        source: Option<&WinRef>,
        button: u32,
        x: i32,
        y: i32,
        image: Option<Rc<dyn BufferInterface>>,
        image_alt: Option<Rc<dyn BufferInterface>>,
    ) {
        dd.drag_type = drag_type;
        dd.data = payload.clone();
        if !same_win(dd.source.as_ref(), source) {
            dd.source = source.cloned();
        }
        dd.button = button;
        dd.grab_x = x;
        dd.grab_y = y;
        dd.target = None;
        dd.x = 0;
        dd.y = 0;
        dd.image = image;
        dd.image_alt = image_alt;
        dd.image_index = 0;
        dd.pending = false;
    }

    /// Adds or removes a drop-source proxy window. Adding installs the message filter and appends the window, and returns false. Adding a window already in the list, and removing, return true. A null window does nothing and returns false.
    fn add_drop_source_proxy(&self, win: Option<&WinRef>, add: bool) -> bool {
        let pos = win.and_then(|w| self.proxies.borrow().iter().position(|p| p.win().handle() == w.win().handle()));
        if !add {
            if let Some(p) = pos {
                let w = self.proxies.borrow()[p].clone();
                if let Some(f) = self.as_filter() {
                    w.remove_message_filter(&f);
                }
                self.proxies.borrow_mut().remove(p);
            }
            return true;
        }
        if pos.is_some() {
            return true;
        }
        let Some(w) = win else { return false };
        if let Some(f) = self.as_filter() {
            w.add_message_filter(f);
        }
        self.proxies.borrow_mut().push(w.clone());
        false
    }

    /// Adds or removes the window with the given ID below `parent` (the main window when null), found by a recursive child search.
    fn add_drop_source_proxy_id(&self, id: u32, parent: Option<&WinRef>, add: bool) -> bool {
        let parent = if let Some(p) = parent {
            p.clone()
        } else {
            let Some(m) = self.get_main_window() else { return false };
            m
        };
        let Some(w) = parent.get_child_window_from_id_recursive(id) else { return false };
        self.add_drop_source_proxy(Some(&w), add)
    }
}

impl WinMessageFilter for WinDragAndDropManager {
    /// Message filter on the proxy windows. Key down cancels a drag. Left release cancels. Left press creates and starts a pending drag of the window. A move while dragging takes the capture. It never consumes the message.
    fn do_message(&self, win: Option<&WinRef>, m: &mut Message) -> bool {
        let keep = win.cloned();
        let found =
            keep.as_ref().is_some_and(|w| self.proxies.borrow().iter().any(|p| p.win().handle() == w.win().handle()));
        if found {
            match m.msg_type {
                msg::KEY_DOWN => {
                    if self.is_dragging() {
                        self.cancel_drag();
                    }
                }
                msg::MOUSE_UP_L => {
                    self.cancel_drag();
                }
                msg::MOUSE_DOWN_L => {
                    let dd = Rc::new(RefCell::new(DragData::default()));
                    let v = DragVariant::Win(keep.clone());
                    self.create_drag_data(
                        &mut dd.borrow_mut(),
                        DRAG_TYPE_WINDOW,
                        &v,
                        keep.as_ref(),
                        DRAG_BUTTON_LEFT,
                        m.p1.trunc::<i32>(),
                        m.p2.trunc::<i32>(),
                        None,
                        None,
                    );
                    self.start_drag(Some(&dd), true);
                }
                msg::MOUSE_MOVE if self.is_dragging() => {
                    set_capture(self);
                }
                _ => {}
            }
        }
        drop(keep);
        false
    }
}

/// The class itself as a face keyed by its CLSID (the C pattern (3) of docs/ARCHITECTURE.md
/// "Type-safe seams"; a port-only face, the original's interface lookup does not answer a CLSID),
/// for the callers that keep the `Rc` of the concrete object.
impl framework::object::InterfaceId for WinDragAndDropManager {
    const IID: u32 = crate::ids::CLSID_GZWIN_DRAG_AND_DROP_MANAGER;
}
framework::role_slot!(WinDragAndDropManager);

impl WinInterface for WinDragAndDropManager {
    fn as_message_filter(self: Rc<Self>) -> Option<Rc<dyn crate::win::WinMessageFilter>> {
        Some(self)
    }
    // Only four interface IDs are answered. There is no fallback to the base window's interfaces, so neither form falls back to it.
    crate::win_interface_ids! { WinDragAndDropManager: only {
        dyn WinInterface,
        dyn crate::win::WinMessageFilter,
        // The system service interface (0x287fb697) has no face here: the manager's service
        // slots are its own methods, and framework::system_service::SystemServiceInterface takes
        // `&mut self`, which a shared window cannot hand out.
        iid ids::IID_IGZSYSTEMSERVICE,
        dyn WinDragAndDropManagerInterface,
    } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::DragAndDropManager(self))
    }
    crate::impl_win_plumbing!(win);

    /// Init for the service and the window. The first call creates the drag data. Every call sets the window flags 0x40000, 0x20000 and 4, then initialises the base window.
    fn init(&self) -> bool {
        if !self.st.get().inited {
            self.update(|d| d.inited = true);
            if self.drag_data.borrow().is_none() {
                *self.drag_data.borrow_mut() = Some(Rc::new(RefCell::new(DragData::default())));
            }
        }
        self.set_flag(PRIVATE_BUFFER_ERASE, true);
        self.set_flag(PRIVATE_BUFFER_TRANSPARENT, true);
        self.set_flag(ALPHA_BLEND, true);
        base::init(self)
    }

    /// Shutdown deletes the drag data and clears the proxy list. The message filters stay on the windows. Then it shuts down the base window.
    fn shutdown(&self) -> bool {
        if !self.st.get().inited {
            return false;
        }
        self.update(|d| d.inited = false);
        let dd = self.drag_data.borrow_mut().take();
        drop(dd);
        let p = std::mem::take(&mut *self.proxies.borrow_mut());
        drop(p);
        base::shutdown(self)
    }

    /// Paint. Without a drag, the window is removed from its parent and its parent reference is cleared. With a drag, it blits the image (the alternate image when `image_index` is 1) at the area to draw to.
    fn on_paint(&self) -> bool {
        if !self.is_dragging() {
            if let Some(p) = self.win.parent() {
                if let Some(me) = self.win.this() {
                    p.child_remove(&me);
                }
                base::set_parent_win(self, None);
            }
            return true;
        }
        let Some(dd) = self.data() else { return true };
        let img = {
            let d = dd.borrow();
            if d.image_index == 1 { d.image_alt.clone() } else { d.image.clone() }
        };
        let Some(img) = img else { return true };
        let sr = img.get_buffer_area();
        // The area of the window to draw to (read as fields; `get_area_to_draw_to` is not
        // overridden).
        let atd = self.get_area_to_draw_to();
        let dr = Rect::new(atd.left, atd.top, sr.right + atd.left - sr.left, sr.bottom + atd.top - sr.top);
        if let Some(dc) = self.win.draw_context_ref() {
            dc.blt(&img, &sr, &dr);
        }
        true
    }

    /// ESC cancels a drag. Always returns true.
    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        if key == vk::ESCAPE && self.is_dragging() {
            self.cancel_drag();
        }
        true
    }

    /// A left press cancels a drag.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if self.is_dragging() {
            self.cancel_drag();
        }
        true
    }

    /// A right press behaves the same as a left press.
    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if self.is_dragging() {
            self.cancel_drag();
        }
        true
    }

    /// For a left-button drag, releasing drops it, or cancels it if it is still pending.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.mouse_up(DRAG_BUTTON_LEFT);
        true
    }

    /// The same as the left release, for a right-button drag.
    fn on_mouse_up_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.mouse_up(DRAG_BUTTON_RIGHT);
        true
    }

    /// Mouse move, in the coordinates of the drag window, which holds the capture.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !self.is_dragging() {
            self.cancel_drag();
            return true;
        }
        let Some(dd) = self.data() else { return true };
        if dd.borrow().pending {
            let src = dd.borrow().source.clone();
            match src {
                None => dd.borrow_mut().pending = false,
                Some(src) => {
                    // The point is converted to the source's coordinates and
                    // compared with the unconverted one, so the test measures
                    // the offset between the two windows' origins, not the
                    // mouse travel (original behaviour, checked in the
                    // binary).
                    let (mut cx, mut cy) = (x, y);
                    self.window_to_window_coordinates(Some(&src), &mut cx, &mut cy);
                    let begin = x.wrapping_sub(cx).wrapping_abs() > DRAG_THRESHOLD_X
                        || y.wrapping_sub(cy).wrapping_abs() >= DRAG_THRESHOLD_Y;
                    if begin {
                        dd.borrow_mut().pending = false;
                        let (t, s) = Self::ends(&dd);
                        let mut m = drag_message(MSG_DRAG_BEGIN, &dd);
                        Self::send_message(t.as_ref(), s.as_ref(), &mut m);
                        let s = dd.borrow().source.clone();
                        if let Some(s) = s.as_ref() {
                            let flag = s.get_flag(PRIVATE_BUFFER);
                            self.update(|d| d.source_private_buffer = flag);
                        }
                        let s = dd.borrow().source.clone();
                        if let Some(s) = s.as_ref() {
                            s.set_flag(PRIVATE_BUFFER, true);
                        }
                        self.add_window();
                        set_focus(self);
                        return true;
                    }
                }
            }
        }
        if dd.borrow().pending {
            return true;
        }
        self.end_capture_source_window_image();
        let (gx, gy) = {
            let d = dd.borrow();
            (d.grab_x, d.grab_y)
        };
        let dx = x.wrapping_sub(gx);
        let dy = y.wrapping_sub(gy);
        if dx | dy != 0 {
            self.win_offset(dx, dy);
        }
        {
            let mut d = dd.borrow_mut();
            d.x = x;
            d.y = y;
        }
        let old = dd.borrow_mut().target.take();
        let mut p = {
            let s = dd.borrow().source.clone();
            s.and_then(|s| s.get_parent_win())
        };
        while let Some(pw) = p {
            if dd.borrow().target.is_some() {
                break;
            }
            pw.enum_children(ids::IID_IGZWIN, &mut |par, id, c| {
                set_dest_win_for_drag_and_drop_manager(par, id, c, self)
            });
            p = pw.get_parent_win();
        }
        let now = dd.borrow().target.clone();
        if old.is_some() && !same_win(old.as_ref(), now.as_ref()) {
            let s = dd.borrow().source.clone();
            let mut m = drag_message(MSG_DRAG_LEAVE, &dd);
            Self::send_message(old.as_ref(), s.as_ref(), &mut m);
        }
        let now = dd.borrow().target.clone();
        if !same_win(old.as_ref(), now.as_ref()) && now.is_some() {
            let s = dd.borrow().source.clone();
            let mut m = drag_message(MSG_DRAG_ENTER, &dd);
            Self::send_message(now.as_ref(), s.as_ref(), &mut m);
        }
        let (t, s) = Self::ends(&dd);
        if s.is_none() {
            return true;
        }
        let mut m = drag_message(MSG_DRAG_OVER, &dd);
        Self::send_message(t.as_ref(), s.as_ref(), &mut m);
        true
    }

    /// Mouse wheel is handled by the base window.
    fn on_mouse_wheel(&self, _x: i32, _y: i32, _flags: u32, _delta: i32) -> bool {
        false
    }

    /// Losing the capture to another window cancels a drag.
    fn on_capture_changed(&self, _old: Option<&WinRef>, new: Option<&WinRef>) -> bool {
        if new.is_some_and(|n| n.win().handle() == self.win.handle()) {
            return true;
        }
        if self.is_dragging() {
            self.cancel_drag();
        }
        true
    }
}

impl WinDragAndDropManager {
    /// The shared body of `OnMouseUpL` / `OnMouseUpR`.
    fn mouse_up(&self, button: u32) {
        if !self.is_dragging() {
            return;
        }
        let Some(dd) = self.data() else { return };
        let (b, pending) = {
            let d = dd.borrow();
            (d.button, d.pending)
        };
        if b != button {
            return;
        }
        if pending {
            self.cancel_drag();
        } else {
            self.do_drop();
        }
    }
}

impl Drop for WinDragAndDropManager {
    /// ~WinDragAndDropManager clears the proxy list before ~Window (the
    /// drag data is not deleted by the original destructor; it is freed with
    /// the object here).
    fn drop(&mut self) {
        let p = std::mem::take(&mut *self.proxies.borrow_mut());
        drop(p);
    }
}

/// The drag-and-drop manager behind a window.
pub fn as_dnd_manager(w: &dyn WinInterface) -> Option<&WinDragAndDropManager> {
    crate::win_class_as!(w, DragAndDropManager)
}

/// The manager behind a window reference, as an `Rc`.
pub fn dnd_manager_rc(w: &WinRef) -> Option<Rc<WinDragAndDropManager>> {
    WinDragAndDropManager::concrete(w)
}

/// Creates the manager and returns its service face. The interface lookup reaches the other faces.
// The class factory table takes functions returning `Option`.
#[allow(clippy::unnecessary_wraps, reason = "the class factory table stores fn() -> Option<GZWinObject>")]
fn create_dnd_manager() -> Option<WinObject> {
    Some(WinObject::Win(WinDragAndDropManager::new()))
}

/// WinCOMDirector: AddCls(-1408731944, `CreateWinDragAndDropManager`).
pub fn register() {
    com::add_cls(CLSID_GZWIN_DRAG_AND_DROP_MANAGER, create_dnd_manager);
}
