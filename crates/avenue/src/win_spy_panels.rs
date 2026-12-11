//! The windows the spy tool opens from its tree: the message log, the property sheet, the break filter and the window finder.
//! Windows have no memory address here, so the unique handle ([`av_win::win::Window::handle`]) stands in for the printed pointer (`0x...`). The filters keep weak references where raw pointers would be kept, so a dead window reads as null.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::btn::CLSID_GZWINBTN;
use av_win::controls::r#gen::{CLSID_GZWINGEN, IID_IGZWINGEN, WinProcRects, as_win_gen, as_win_gen_rc};
use av_win::controls::grid::{CLSID_GZWIN_GRID, IID_IGZWINGRID, WinGridInterface, as_grid};
use av_win::message::Message;
use av_win::win::{self, WinInterface, WinMessageFilter, WinProcInterface, WinRef, Window};
use framework::cast::*;

/// The spy's own-window property (`SetParam(1768569599, true)`).
pub const OWN_WINDOW_PROPERTY: u32 = tools::ids::SPY_OWN_WINDOW_PROPERTY;
/// The proc messages the spy windows answer: Init, Paint-begin and Layout.
pub const MSG_INIT: u32 = av_win::controls::r#gen::msg_type::INIT;
pub const MSG_PAINT_BEGIN: u32 = av_win::controls::r#gen::msg_type::PAINT_BEGIN;
pub const MSG_LAYOUT: u32 = av_win::controls::r#gen::msg_type::LAYOUT;
/// Button command code (`NOTIFY_ACTIVATED`, 678582774).
const BTN_ACTIVATED: u64 = 678582774;
/// WinProcShowProperties' "Break" button ID (-884757962).
pub const BREAK_BUTTON_ID: u32 = 3_410_209_334;
/// Its "Find" button ID (1271787197).
pub const FIND_BUTTON_ID: u32 = 1271787197;

/// The flag rows of the property sheet, after the geometry rows: each name with the flag mask it tests, in display order.
pub const SPY_PROPERTY_FLAGS: [(&str, u32); 14] = [
    ("Visible", 1),
    ("Enabled", 2),
    ("Moveable", 256),
    ("Sizeable", 512),
    ("PBuff", 65536),
    ("PBuffTrans", 131072),
    ("PBuffErase", 262144),
    ("MouseTrans", 524288),
    ("PBuffVid", 1048576),
    ("IgnoreMouse", 2097152),
    ("FadeEffects", 32),
    ("DelayedPlot", 134217728),
    ("AcceptFocus", 32768),
    ("AlphaBlend", 4),
];

/// `COM()->CreateInstance(clsid, iid)` of the controls the spy builds.
fn create(clsid: u32, iid: u32) -> Option<WinRef> {
    av_win::com::get_class_object(clsid, iid).and_then(|o| o.as_win())
}

/// The text of `%p` (see the module docs).
pub fn ptr_text(w: Option<&WinRef>) -> String {
    format!("0x{:x}", w.map_or(0, |w| w.win().handle()))
}

/// The own-window mark, the caption and the Gen flags set when a sub-frame initialises: `SetParam(1768569599, true)`, then with the Gen interface flag 65536 cleared through `SetFlag`, and Gen flags 8192, 16384 and 32768 cleared and 2 set.
fn mark_frame(frame: &WinRef, caption: &str) {
    frame.set_param(OWN_WINDOW_PROPERTY, Some(av_win::rz::variant(framework::variant::VariantValue::Bool(true))));
    frame.set_caption(caption);
    if let Some(wg) = as_win_gen(&**frame) {
        frame.set_flag(65536, false);
        for f in [8192, 16384, 32768] {
            wg.set_win_gen_flag(f, false);
        }
        wg.set_win_gen_flag(2, true);
    }
}

/// The `JumpToWindow` entry of the spy interface: what the property sheet's Find button calls.
pub trait SpyJump {
    fn jump_to_window(&self, w: &WinRef);
}

/// The interface the message filter calls with every message the watched window gets.
pub trait SpyTarget {
    fn captured_message(&self, win: Option<&WinRef>, msg: &mut Message);
}

// ---------------------------------------------------------------------------
// WinSpyMessageFilter / WinSpyMessageFilterBreak
// ---------------------------------------------------------------------------

/// A message filter on a window: f18 holds the watched window, f20 the target.
pub struct WinSpyMessageFilter {
    me: Weak<WinSpyMessageFilter>,
    win: RefCell<Option<Weak<dyn WinInterface>>>,
    target: Weak<dyn SpyTarget>,
}

impl WinSpyMessageFilter {
    /// Keeps the window and target, and registers itself as a message filter on the window (`AddMessageFilter`).
    pub fn new(win: &WinRef, target: Weak<dyn SpyTarget>) -> Rc<Self> {
        let f = Rc::new_cyclic(|me| WinSpyMessageFilter {
            me: me.clone(),
            win: RefCell::new(Some(Rc::downgrade(win))),
            target,
        });
        win.add_message_filter(f.clone() as Rc<dyn WinMessageFilter>);
        f
    }

    /// Detaches: takes a temporary reference, removes itself from the window's filters if the window still exists, forgets the window, then releases the reference.
    pub fn detach(&self) {
        let keep = self.me.upgrade();
        let w = self.win.borrow_mut().take().and_then(|w| w.upgrade());
        if let (Some(w), Some(me)) = (w, keep) {
            w.remove_message_filter(&(me as Rc<dyn WinMessageFilter>));
        }
    }

    /// Whether the watched window is still set.
    pub fn is_attached(&self) -> bool {
        self.win.borrow().is_some()
    }
}

impl WinMessageFilter for WinSpyMessageFilter {
    /// With a window set, forwards the message to the target's `CapturedMessage` with the same arguments. Always returns false so the message continues on.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        if self.win.borrow().is_none() {
            return false;
        }
        if let Some(t) = self.target.upgrade() {
            t.captured_message(win, msg);
        }
        false
    }
}

/// The break filter: watches the inspected window and removes itself on the paint filter offer (message type 22).
pub struct WinSpyMessageFilterBreak {
    me: Weak<WinSpyMessageFilterBreak>,
    win: RefCell<Option<Weak<dyn WinInterface>>>,
}

impl WinSpyMessageFilterBreak {
    /// Builds the filter on the target window and registers it as a message filter on that window.
    pub fn new(win: &WinRef) -> Rc<Self> {
        let f = Rc::new_cyclic(|me| WinSpyMessageFilterBreak {
            me: me.clone(),
            win: RefCell::new(Some(Rc::downgrade(win))),
        });
        win.add_message_filter(f.clone() as Rc<dyn WinMessageFilter>);
        f
    }
    pub fn is_attached(&self) -> bool {
        self.win.borrow().is_some()
    }
}

impl WinMessageFilter for WinSpyMessageFilterBreak {
    /// Takes a temporary reference. When the window is set and the message is type 22 (the paint filter offer), removes itself from the window and forgets it. Releases the reference and always returns false.
    fn do_message(&self, _win: Option<&WinRef>, msg: &mut Message) -> bool {
        let keep = self.me.upgrade();
        let w = self.win.borrow().as_ref().and_then(std::rc::Weak::upgrade);
        if w.is_some() && msg.msg_type == 22 {
            if let (Some(w), Some(me)) = (w, keep) {
                w.remove_message_filter(&(me as Rc<dyn WinMessageFilter>));
            }
            *self.win.borrow_mut() = None;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// WinProcSpyMessages
// ---------------------------------------------------------------------------

/// Name and data columns for a log row. Returns `None` for message types that are not logged (13, 21, 22).
pub fn describe_message(m: &Message) -> Option<(String, String)> {
    let (p1, p2, p3) = (m.p1, m.p2, m.p3);
    let ptr = |p: u64| format!("0x{p:x}");
    let xy = || format!("{}, {}", (p1.trunc::<u32>()).cast_signed(), (p2.trunc::<u32>()).cast_signed());
    let keys = || format!("key = {:x}, mod = {:x}, srcWin = {}", p1.trunc::<u32>(), p2.trunc::<u32>(), ptr(p3));
    let (name, data): (&str, String) = match m.msg_type {
        1 => ("ChildDelete", String::new()),
        2 => ("ChildRemove", String::new()),
        3 => ("Command", format!("{p1:08x}, {p2:08x}, {p3:08x}")),
        4 => (
            "Character",
            format!("char = '{}' ({:x}), srcWin = {}", p1.trunc::<u8>() as char, p1.trunc::<u32>(), ptr(p3)),
        ),
        5 => ("KeyDown", keys()),
        6 => ("KeyUp", keys()),
        7 => ("MouseDownL", xy()),
        8 => ("MouseDownR", xy()),
        9 => ("MouseDownM", xy()),
        10 => ("MouseUpL", xy()),
        11 => ("MouseUpR", xy()),
        12 => ("MouseUpM", xy()),
        14 => (
            "MouseWheel",
            format!(
                "{}, {}, mods={:x}, zDelta={}",
                (p1.trunc::<u32>()).cast_signed(),
                (p2.trunc::<u32>()).cast_signed(),
                (p3 >> 16).trunc::<u32>(),
                i32::from((p3.trunc::<u16>()).cast_signed())
            ),
        ),
        15 => ("DlgEnd", format!("child={}, code={}", ptr(p1), (p2.trunc::<u32>()).cast_signed())),
        16 => ("KillFocus", format!("lostTo = {}", ptr(p1))),
        17 => ("SetFocus", format!("gainedFrom = {}", ptr(p1))),
        18 => ("CaptureChanged", format!("lostTo = {}", ptr(p1))),
        19 => ("MouseEnter", String::new()),
        20 => ("MouseExit", String::new()),
        23 => ("WinMoving", String::new()),
        24 => ("WinMoveStart", String::new()),
        25 => ("WinMoveEnd", String::new()),
        13 | 21 | 22 => return None,
        t => return Some((format!("{t:08x}"), format!("{p1:08x}, {p2:08x}, {p3:08x}"))),
    };
    Some((name.to_string(), data))
}

/// WinProcSpyMessages (sizeof 0x48): f20 the log window, f28 the watched window, f30 the
/// filter, f38 the grid, f40 the row counter.
pub struct WinProcSpyMessages {
    me: Weak<WinProcSpyMessages>,
    window: RefCell<Option<WinRef>>,
    target: RefCell<Option<Weak<dyn WinInterface>>>,
    filter: RefCell<Option<Rc<WinSpyMessageFilter>>>,
    grid: RefCell<Option<WinRef>>,
    rows: Cell<i32>,
}

impl WinProcSpyMessages {
    /// Creates the message log with the target window in its target slot and everything else zeroed.
    pub fn new(target: Option<&WinRef>) -> Rc<Self> {
        Rc::new_cyclic(|me| WinProcSpyMessages {
            me: me.clone(),
            window: RefCell::new(None),
            target: RefCell::new(target.map(Rc::downgrade)),
            filter: RefCell::new(None),
            grid: RefCell::new(None),
            rows: Cell::new(0),
        })
    }

    /// The rows logged so far (f40).
    pub fn rows(&self) -> i32 {
        self.rows.get()
    }
    pub fn filter(&self) -> Option<Rc<WinSpyMessageFilter>> {
        self.filter.borrow().clone()
    }
    pub fn grid(&self) -> Option<WinRef> {
        self.grid.borrow().clone()
    }
    fn target(&self) -> Option<WinRef> {
        self.target.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    fn on_init(&self) {
        let Some(frame) = self.window.borrow().clone() else { return };
        mark_frame(&frame, &format!("GZMessages: {}", ptr_text(self.target().as_ref())));
        *self.grid.borrow_mut() = create(CLSID_GZWIN_GRID, IID_IGZWINGRID);
        if let Some(grid) = self.grid() {
            frame.child_add(&grid);
            if let Some(g) = as_grid(&*grid) {
                g.set_grid_flags(102);
                g.set_gutters(0, 0, 0, 0);
                g.set_column_width(0, 1, 28);
                g.set_column_width(1, 1, 80);
                g.set_column_width(2, 1, 200);
                for (col, name) in tools::spy::SPY_MESSAGE_COLUMNS.iter().enumerate() {
                    g.set_cell_text_value(col.trunc::<i32>(), 0, Some(name.as_bytes()), u32::MAX, 1, false);
                }
            }
        }
        frame.set_area(700, 400, 1024, 600);
        let me: Weak<dyn SpyTarget> = self.me.clone();
        let old = self.filter.borrow_mut().take();
        if let Some(t) = self.target() {
            *self.filter.borrow_mut() = Some(WinSpyMessageFilter::new(&t, me));
        }
        drop(old);
        frame.private_buffer(true);
    }

    /// Checks the watched window: if it is no longer valid, detaches the filter and forgets the window.
    pub fn check(&self) {
        let Some(frame) = self.window.borrow().clone() else { return };
        let valid = match (frame.get_window_manager(), self.target()) {
            (Some(wm), Some(t)) => wm.is_window_valid(Some(&t)),
            _ => false,
        };
        if !valid {
            *self.filter.borrow_mut() = None;
            *self.target.borrow_mut() = None;
        }
    }
}

impl SpyTarget for WinProcSpyMessages {
    /// Adds a log row: row number, message type name, and data.
    fn captured_message(&self, _win: Option<&WinRef>, msg: &mut Message) {
        let Some((name, data)) = describe_message(msg) else { return };
        let row = self.rows.get() + 1;
        self.rows.set(row);
        let Some(grid) = self.grid() else { return };
        let Some(g) = as_grid(&*grid) else { return };
        g.set_cell_text_value(0, row, Some(row.to_string().as_bytes()), u32::MAX, 1, false);
        g.set_cell_text_value(1, row, Some(name.as_bytes()), u32::MAX, 1, false);
        g.set_cell_text_value(2, row, Some(data.as_bytes()), u32::MAX, 1, false);
    }
}

impl WinProcInterface for WinProcSpyMessages {
    /// Handles the messages: Init keeps the window and sets up the log; Paint-begin runs the window check and lets the message continue (false); Layout gives the grid the new user area.
    fn do_win_msg(
        &self,
        win: &dyn WinInterface,
        msg_type: u32,
        _p1: u64,
        _p2: u64,
        _p3: u64,
        obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        match msg_type {
            MSG_INIT => {
                *self.window.borrow_mut() = win.win().this();
                self.on_init();
                true
            }
            MSG_PAINT_BEGIN => {
                self.check();
                false
            }
            MSG_LAYOUT => {
                if self.window.borrow().is_none() {
                    return true;
                }
                if let (Some(grid), Some(r)) = (self.grid(), WinProcRects::of_obj(obj)) {
                    grid.set_area_rect(&r.p1.get());
                }
                true
            }
            _ => false,
        }
    }
}

impl Drop for WinProcSpyMessages {
    /// On drop: if the watched window is still valid, detaches the filter. Then releases the grid and the filter.
    fn drop(&mut self) {
        let target = self.target.borrow().as_ref().and_then(std::rc::Weak::upgrade);
        if let Some(t) = target
            && av_win::services::wm().is_some_and(|wm| wm.is_window_valid(Some(&t)))
            && let Some(f) = self.filter.borrow().as_ref()
        {
            f.detach();
        }
    }
}

// ---------------------------------------------------------------------------
// WinProcShowProperties
// ---------------------------------------------------------------------------

/// WinProcShowProperties (sizeof 0x48): f18 the sheet window, f20 the inspected window, f30
/// the grid, f38 the spy, f40 the row counter.
pub struct WinProcShowProperties {
    window: RefCell<Option<WinRef>>,
    target: Weak<dyn WinInterface>,
    grid: RefCell<Option<WinRef>>,
    spy: Option<Rc<dyn SpyJump>>,
    rows: Cell<i32>,
}

impl WinProcShowProperties {
    /// Keeps the window and holds a reference to the spy interface.
    pub fn new(target: &WinRef, spy: Option<Rc<dyn SpyJump>>) -> Rc<Self> {
        Rc::new(WinProcShowProperties {
            window: RefCell::new(None),
            target: Rc::downgrade(target),
            grid: RefCell::new(None),
            spy,
            rows: Cell::new(0),
        })
    }
    pub fn rows(&self) -> i32 {
        self.rows.get()
    }
    pub fn grid(&self) -> Option<WinRef> {
        self.grid.borrow().clone()
    }

    /// Adds a row: name in column 0, value in column 1.
    pub fn add_item(&self, name: &str, value: &str) {
        let Some(grid) = self.grid() else { return };
        let Some(g) = as_grid(&*grid) else { return };
        let row = self.rows.get();
        g.set_cell_text_value(0, row, Some(name.as_bytes()), u32::MAX, 1, false);
        g.set_cell_text_value(1, row, Some(value.as_bytes()), u32::MAX, 1, false);
        self.rows.set(row + 1);
    }

    /// A button of the sheet, created with `CLSID_GZWINBTN`, with a caption, an ID, in cell (1,
    /// row) of the grid, its notification target the sheet window.
    fn add_button(&self, caption: &str, id: u32, row: i32) {
        let Some(frame) = self.window.borrow().clone() else { return };
        let Some(btn) = create(CLSID_GZWINBTN, av_win::ids::IID_IGZWIN) else { return };
        btn.set_caption(caption);
        btn.set_id(id);
        if let Some(grid) = self.grid()
            && let Some(g) = as_grid(&*grid)
        {
            g.set_cell_window(1, row, Some(&btn), true, true, 1);
        }
        btn.set_notification_target(Some(&frame));
    }

    fn on_init(&self) {
        let Some(frame) = self.window.borrow().clone() else { return };
        let Some(target) = self.target.upgrade() else { return };
        mark_frame(&frame, &format!("GZWin: {}", ptr_text(Some(&target))));
        *self.grid.borrow_mut() = create(CLSID_GZWIN_GRID, IID_IGZWINGRID);
        if let Some(grid) = self.grid() {
            frame.child_add(&grid);
            if let Some(g) = as_grid(&*grid) {
                g.set_grid_flags(102);
                g.set_gutters(0, 0, 0, 0);
                // (col 0, count 0) then (col 0, count 1): the original's two calls as they are.
                g.set_column_width(0, 0, 28);
                g.set_column_width(0, 1, 140);
            }
        }
        frame.set_area(700, 400, 1024, 700);
        // Paint(): the label and its "Break" button; the row counter moves after both.
        if let Some(grid) = self.grid()
            && let Some(g) = as_grid(&*grid)
        {
            g.set_cell_text_value(0, self.rows.get(), Some(b"GZPaint()"), u32::MAX, 1, false);
        }
        self.add_button("Break", BREAK_BUTTON_ID, self.rows.get());
        self.rows.set(self.rows.get() + 1);

        let rel = target.get_area();
        let abs = target.get_area_absolute();
        self.add_item("Address", &ptr_text(Some(&target)));
        self.add_item("ID", &format!("{:08x}", target.get_id()));
        self.add_item("RelPos", &format!("{}, {}", rel.left, rel.top));
        self.add_item("AbsPos", &format!("{}, {}", abs.left, abs.top));
        self.add_item("Size", &format!("{}, {}", rel.right - rel.left, rel.bottom - rel.top));
        match target.get_notification_target() {
            None => self.add_item("NotifyTgt", "None"),
            Some(nt) => {
                self.add_item("NotifyTgt", &format!("{} ({:08x})", ptr_text(Some(&nt)), nt.get_id()));
                // The Find button goes to the row after the item, and the counter moves again.
                self.add_button("Find", FIND_BUTTON_ID, self.rows.get());
                self.rows.set(self.rows.get() + 1);
            }
        }
        for (name, mask) in SPY_PROPERTY_FLAGS {
            let on = target.get_flag(mask);
            self.add_item(name, if on { "Yes" } else { "No" });
        }
        frame.private_buffer(true);
    }
}

impl WinProcInterface for WinProcShowProperties {
    /// Handles the messages: Init builds the sheet; Layout gives the grid the user area. The Break button (command IDs 678582774 and 3410209334) puts a break filter on the inspected window. The Find button (1271787197) has the spy jump to its notification target and answers false.
    fn do_win_msg(
        &self,
        win: &dyn WinInterface,
        msg_type: u32,
        p1: u64,
        p2: u64,
        _p3: u64,
        obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        match msg_type {
            MSG_INIT => {
                *self.window.borrow_mut() = win.win().this();
                self.on_init();
                true
            }
            MSG_LAYOUT => {
                if self.window.borrow().is_none() {
                    return true;
                }
                if let (Some(grid), Some(r)) = (self.grid(), WinProcRects::of_obj(obj)) {
                    grid.set_area_rect(&r.p1.get());
                }
                true
            }
            3 => {
                if p1 != BTN_ACTIVATED {
                    return false;
                }
                if p2 == u64::from(BREAK_BUTTON_ID) {
                    if let Some(t) = self.target.upgrade() {
                        let _ = WinSpyMessageFilterBreak::new(&t);
                    }
                    return true;
                }
                if p2 == u64::from(FIND_BUTTON_ID)
                    && let (Some(t), Some(spy)) = (self.target.upgrade(), self.spy.as_ref())
                    && let Some(nt) = t.get_notification_target()
                {
                    spy.jump_to_window(&nt);
                }
                false
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// WinSpyFinder
// ---------------------------------------------------------------------------

/// A full-screen modal capture window that outlines the window under the cursor. It keeps the hovered window.
pub struct WinSpyFinder {
    win: Window,
    hover: RefCell<Option<WinRef>>,
}

impl WinSpyFinder {
    /// Creates the finder with no window hovered yet.
    pub fn new() -> Rc<WinSpyFinder> {
        win::finish_new(WinSpyFinder { win: Window::new(), hover: RefCell::new(None) })
    }
    /// The window found.
    pub fn hover(&self) -> Option<WinRef> {
        self.hover.borrow().clone()
    }
}

impl WinInterface for WinSpyFinder {
    av_win::impl_win_plumbing!(win);

    /// Initialises the base window, clears flag `0x1_0000`, moves the main window's area to the origin, and takes mouse capture.
    fn init(&self) -> bool {
        if !win::base::init(self) {
            return false;
        }
        self.set_flag(65536, false);
        if let Some(main) = self.get_main_window() {
            let a = main.get_area();
            self.set_area(0, 0, a.right - a.left, a.bottom - a.top);
        }
        if let (Some(wm), Some(this)) = (self.get_window_manager(), self.win.this()) {
            wm.set_capture(Some(&this));
        }
        true
    }

    /// Paints: if a window is found, outlines its absolute area 2 pixels wide in RGB(0, 128, 255) on the buffer (locked with flag 32772). Always returns true.
    fn on_paint(&self) -> bool {
        let Some(h) = self.hover() else { return true };
        let Some(buf) = self.win.buffer_to_draw_to_ref() else { return true };
        if !buf.lock(32772) {
            return true;
        }
        let r = h.get_area_absolute();
        let color = buf.convert_rgb_value_to_native(0, 128, 255);
        av_win::draw_support::draw_rectangle_outline_buffer(&*buf, &r, color, 2);
        buf.unlock(32772);
        true
    }

    /// On left mouse up: releases capture and ends the modal loop by posting the close message.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if let (Some(wm), Some(this)) = (self.get_window_manager(), self.win.this()) {
            wm.release_capture(Some(&this));
            wm.end_modal(&this, 0);
        }
        true
    }

    /// On mouse move: hides itself from hit testing, then the child of the main window under the cursor becomes the hovered window. If there is none, the main window itself is used.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (mut x, mut y) = (x, y);
        self.window_to_screen_coordinates(&mut x, &mut y);
        self.set_flag(1, false);
        if let Some(main) = self.get_main_window() {
            let found = main.get_child_window_from_cursor_point(x, y);
            *self.hover.borrow_mut() = found.or(Some(main));
        }
        self.set_flag(1, true);
        true
    }
}

/// Runs the finder modally over the main window and returns the window it ended on. The `hidden` window (the frame, or its parent when modal) is hidden meanwhile.
pub fn run_finder(wm: &av_win::mgr::WindowManager, hidden: &WinRef) -> Option<WinRef> {
    let finder = WinSpyFinder::new();
    let main = wm.get_main_window()?;
    let fw: WinRef = finder.clone();
    hidden.set_flag(1, false);
    main.child_add(&fw);
    wm.do_modal_win(&fw);
    main.child_delete(&fw);
    hidden.set_flag(1, true);
    finder.hover()
}

/// Creates the frame a spy sub-window lives in, with `proc_` as its window procedure. Adds it to `parent` and brings it to the front.
pub fn open_sub_frame(parent: &WinRef, proc_: Rc<dyn WinProcInterface>) -> Option<WinRef> {
    let frame = create(CLSID_GZWINGEN, IID_IGZWINGEN).and_then(|w| as_win_gen_rc(&w))?;
    frame.set_win_proc(Some(proc_));
    let w = frame.as_igz_win()?;
    parent.child_add(&w);
    w.pull_to_front();
    Some(w)
}
