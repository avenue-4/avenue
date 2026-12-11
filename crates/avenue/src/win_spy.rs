//! Hot key filter that opens the "`GZSpy`++" window inspector. It is only installed when the show-FPS option is on and the `-Spy` command-line flag is given.
//! It implements the window manager's message filter interface and is reference counted.
//! The frame's window procedure (the tree, status lines and Find button) lives in this module. The message log, property sheet, break filter and finder are in [`crate::win_spy_panels`].

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::win_spy_panels::*;
use av_win::controls::btn::{CLSID_GZWINBTN, IID_IGZWINBTN, WinBtnInterface, as_btn};
use av_win::controls::r#gen::{CLSID_GZWINGEN, IID_IGZWINGEN, WinProcRects, as_win_gen, as_win_gen_rc};
use av_win::controls::text::{CLSID_GZWIN_TEXT, IID_IGZWINTEXT, WinTextInterface, as_text};
use av_win::controls::tree_view::{CLSID_GZWIN_TREE_VIEW, IID_IGZWINTREEVIEW, WinTreeViewInterface, as_tree_view};
use av_win::ids::IID_IGZWIN;
use av_win::message::Message;
use av_win::win::{WinInterface, WinMessageFilter, WinProcInterface, WinRef};
use framework::cast::*;
use framework::math::Rect;

/// Message type of the frame's `Init` message, which builds the controls.
pub const MSG_SPY_INIT: u32 = av_win::controls::r#gen::msg_type::INIT;

/// The frame's procedure. It keeps the `bool` it is built with (whether the window manager is modal), the window it is the procedure of (set from the Init message), the tree, three status texts and the Find button, the tree's window list with its iterator, parent node and "differs" flag, and the user area saved before Init.
/// The interface table is [`tools::spy::SPY_INTERFACE_LIST`].
pub struct WinProcSpy {
    me: Weak<WinProcSpy>,
    modal: bool,
    window: RefCell<Option<WinRef>>,
    inited: Cell<bool>,
    tree: RefCell<Option<WinRef>>,
    mouse_text: RefCell<Option<WinRef>>,
    keyboard_text: RefCell<Option<WinRef>>,
    capture_text: RefCell<Option<WinRef>>,
    find_btn: RefCell<Option<WinRef>>,
    /// cWinNode list: (window handle, tree node ID).
    nodes: RefCell<Vec<(u64, i32)>>,
    check_pos: Cell<usize>,
    parent_node: Cell<i32>,
    tally_count: Cell<u32>,
    differs: Cell<bool>,
    saved_area: Cell<(Rect, Rect)>,
}

/// The frame's own messages.
const MSG_SPY_PAINT_BEGIN: u32 = av_win::controls::r#gen::msg_type::PAINT_BEGIN;
const MSG_SPY_DETACH: u32 = av_win::controls::r#gen::msg_type::DETACH;
const MSG_SPY_LAYOUT: u32 = av_win::controls::r#gen::msg_type::LAYOUT;
/// The message updateTree posts to the frame: pull it to the front (1274897067).
pub const MSG_SPY_TO_FRONT: u32 = 1274897067;
/// The Find button's ID (1799087073).
pub const FIND_ID: u32 = 1799087073;

fn create(clsid: u32, iid: u32) -> Option<WinRef> {
    av_win::com::get_class_object(clsid, iid).and_then(|o| o.as_win())
}

impl WinProcSpy {
    /// Builds the frame procedure. `modal` says whether the window manager is modal.
    pub fn new(modal: bool) -> Rc<Self> {
        Rc::new_cyclic(|me| WinProcSpy {
            me: me.clone(),
            modal,
            window: RefCell::new(None),
            inited: Cell::new(false),
            tree: RefCell::new(None),
            mouse_text: RefCell::new(None),
            keyboard_text: RefCell::new(None),
            capture_text: RefCell::new(None),
            find_btn: RefCell::new(None),
            nodes: RefCell::new(Vec::new()),
            check_pos: Cell::new(0),
            parent_node: Cell::new(0),
            tally_count: Cell::new(0),
            differs: Cell::new(false),
            saved_area: Cell::new((Rect::new(0, 0, 0, 0), Rect::new(0, 0, 0, 0))),
        })
    }
    pub fn is_modal(&self) -> bool {
        self.modal
    }
    /// The window the Init message gave.
    pub fn window(&self) -> Option<WinRef> {
        self.window.borrow().clone()
    }
    pub fn tree(&self) -> Option<WinRef> {
        self.tree.borrow().clone()
    }
    pub fn node_count(&self) -> usize {
        self.nodes.borrow().len()
    }
    pub fn mouse_text(&self) -> Option<WinRef> {
        self.mouse_text.borrow().clone()
    }
    pub fn keyboard_text(&self) -> Option<WinRef> {
        self.keyboard_text.borrow().clone()
    }
    pub fn capture_text(&self) -> Option<WinRef> {
        self.capture_text.borrow().clone()
    }

    /// Returns the first entry of the interface table that the window answers, or "unknown" if none does.
    pub fn get_interface_from_igz_win(w: &WinRef) -> &'static str {
        tools::spy::interface_name(|iid| w.query_interface(iid))
    }

    /// Handles Init by building the controls.
    fn on_init(&self) {
        let Some(frame) = self.window() else { return };
        let interrupt = frame.get_window_manager().is_some_and(|wm| wm.is_modal());
        frame.set_caption(if interrupt { tools::spy::SPY_CAPTION_INTERRUPT } else { tools::spy::SPY_CAPTION });
        if let Some(wg) = as_win_gen(&*frame) {
            for f in [8192, 16384, 32768] {
                wg.set_win_gen_flag(f, false);
            }
            wg.set_win_gen_flag(2, true);
        }
        *self.tree.borrow_mut() = create(CLSID_GZWIN_TREE_VIEW, IID_IGZWINTREEVIEW);
        for slot in [&self.mouse_text, &self.keyboard_text, &self.capture_text] {
            *slot.borrow_mut() = create(CLSID_GZWIN_TEXT, IID_IGZWINTEXT);
        }
        *self.find_btn.borrow_mut() = create(CLSID_GZWINBTN, IID_IGZWINBTN);
        if let Some(tree) = self.tree() {
            frame.child_add(&tree);
            if let Some(tv) = as_tree_view(&*tree) {
                let color = tree.win().buffer_to_draw_to_ref().map_or(0, |b| b.convert_rgb_value_to_native(0, 0, 0));
                tv.set_line_properties(color, 1);
            }
        }
        for t in [self.mouse_text(), self.keyboard_text(), self.capture_text()].into_iter().flatten() {
            if let Some(tx) = as_text(&*t) {
                t.set_caption("");
                tx.set_win_text_flag(4, false);
                frame.child_add(&t);
                tx.fit_window_to_text(false, false);
            }
        }
        if let Some(b) = self.find_btn.borrow().clone() {
            b.set_caption("Find");
            b.set_id(FIND_ID);
            frame.child_add(&b);
            if let Some(btn) = as_btn(&*b) {
                btn.fit_size_to_content();
            }
        }
        frame.set_area(700, 100, 1024, 400);
        self.inited.set(true);
        let (a, b) = self.saved_area.get();
        self.on_user_area_changed(a, b);
        frame.private_buffer(true);
    }

    /// Before Init the two rects are only kept, and false is returned.
    /// After Init the tree takes the user area minus the three status lines and the button, which are stacked under it from the bottom up.
    pub fn on_user_area_changed(&self, a: Rect, b: Rect) -> bool {
        if !self.inited.get() {
            self.saved_area.set((a, b));
            return false;
        }
        let h = |w: Option<WinRef>| w.map_or(0, |w| w.get_h());
        let (h7, h9, h11, h13) =
            (h(self.mouse_text()), h(self.keyboard_text()), h(self.capture_text()), h(self.find_btn.borrow().clone()));
        let mut r = a;
        r.bottom -= h7 + h9 + h11 + h13;
        if let Some(t) = self.tree() {
            t.set_area_rect(&r);
        }
        r.top = r.bottom;
        r.bottom += h13;
        if let Some(w) = self.find_btn.borrow().clone() {
            w.set_area_rect(&r);
        }
        for (hh, w) in [(h7, self.mouse_text()), (h9, self.keyboard_text()), (h11, self.capture_text())] {
            r.top = r.bottom;
            r.bottom += hh;
            if let Some(w) = w {
                w.set_area_rect(&r);
            }
        }
        true
    }

    /// Walks the live tree in the list's order. The first window not where the list expects it sets "differs". The frame and the spy's own windows are skipped.
    fn window_check(&self, w: &WinRef) {
        let frame = self.window();
        if self.differs.get() || frame.as_ref().is_some_and(|f| Rc::ptr_eq(f, w)) {
            return;
        }
        if w.get_param(tools::ids::SPY_OWN_WINDOW_PROPERTY).is_some() {
            return;
        }
        let pos = self.check_pos.get();
        let hit = self.nodes.borrow().get(pos).is_some_and(|n| n.0 == w.win().handle());
        if hit {
            self.check_pos.set(pos + 1);
            w.enum_children(IID_IGZWIN, &mut |_, _, c| {
                self.window_check(c);
                true
            });
            return;
        }
        self.differs.set(true);
    }

    /// Appends the window to the list and to the tree under its parent node, then recurses into its children.
    fn window_tally(&self, w: &WinRef) {
        let frame = self.window();
        if frame.as_ref().is_some_and(|f| Rc::ptr_eq(f, w)) {
            return;
        }
        if w.get_param(tools::ids::SPY_OWN_WINDOW_PROPERTY).is_some() {
            return;
        }
        let Some(tree) = self.tree() else { return };
        let Some(tv) = as_tree_view(&*tree) else { return };
        self.tally_count.set(self.tally_count.get() + 1);
        let line = tools::spy::format_tree_line(w.get_id(), Self::get_interface_from_igz_win(w), &w.get_caption());
        let handle = w.win().handle();
        let node = tv.insert_node(self.parent_node.get(), -3, &line, handle.wrap::<usize>());
        self.nodes.borrow_mut().push((handle, node));
        let saved = self.parent_node.replace(node);
        w.enum_children(IID_IGZWIN, &mut |_, _, c| {
            self.window_tally(c);
            true
        });
        self.parent_node.set(saved);
    }

    /// Rebuilds the tree when the window tree has changed, then writes the Mouse, Keyboard and Capture status lines.
    pub fn update_tree(&self) -> bool {
        let Some(frame) = self.window() else { return true };
        let Some(wm) = frame.get_window_manager() else { return true };
        let Some(main) = wm.get_main_window() else { return true };
        self.check_pos.set(0);
        self.differs.set(false);
        self.window_check(&main);
        if self.differs.get() {
            self.nodes.borrow_mut().clear();
            self.parent_node.set(0);
            if let Some(t) = self.tree()
                && let Some(tv) = as_tree_view(&*t)
            {
                tv.remove_all_nodes();
            }
            self.window_tally(&main);
        }
        let (x, y) = wm.get_cursor_screen_position();
        let mouse = main.get_child_window_from_cursor_point(x, y);
        let line = |which, w: Option<&WinRef>| {
            let caption = w.map(|w| w.get_caption());
            let info = w.map(|w| (w.win().handle().wrap::<usize>(), w.get_id(), Self::get_interface_from_igz_win(w)));
            tools::spy::format_status_line(which, info.zip(caption.as_deref()).map(|((a, i, n), c)| (a, i, n, c)))
        };
        let m = line(tools::spy::SpyStatus::Mouse, mouse.as_ref().or(Some(&main)));
        let k = line(tools::spy::SpyStatus::Keyboard, wm.get_focus().as_ref());
        let c = line(tools::spy::SpyStatus::Capture, wm.get_capture().as_ref());
        for (slot, s) in [(&self.mouse_text, m), (&self.keyboard_text, k), (&self.capture_text, c)] {
            if let Some(t) = slot.borrow().as_ref() {
                t.set_caption(&s);
            }
        }
        true
    }

    /// Runs the finder over the main window with the frame hidden (its parent when modal). The window it ends on is jumped to.
    pub fn do_find(&self) {
        let Some(frame) = self.window() else { return };
        let Some(wm) = av_win::services::wm() else { return };
        let hidden = if self.modal { frame.get_parent_win().unwrap_or_else(|| frame.clone()) } else { frame.clone() };
        if let Some(found) = run_finder(&wm, &hidden) {
            self.jump_to_window(&found);
        }
    }

    /// The tree's selected window (the user data of the selected node).
    // `None` is no selection, `Some(None)` a selected node without a window.
    #[allow(clippy::option_option)]
    fn selected_window(&self) -> Option<Option<WinRef>> {
        let tree = self.tree()?;
        let tv = as_tree_view(&*tree)?;
        let sel = tv.get_selection();
        if sel < 0 {
            return None;
        }
        Some(av_win::win::from_handle(tv.get_node_user_data(sel) as u64))
    }
}

impl SpyJump for WinProcSpy {
    /// Makes the window's node visible and selects only it. Does nothing when the tree is missing or the window is not in the list.
    fn jump_to_window(&self, w: &WinRef) {
        let Some(tree) = self.tree() else { return };
        let Some(tv) = as_tree_view(&*tree) else { return };
        let handle = w.win().handle();
        let node = self.nodes.borrow().iter().find(|n| n.0 == handle).map(|n| n.1);
        if let Some(node) = node {
            tv.set_node_visible(node);
            tv.add_selection(node, true);
        }
    }
}

impl WinProcInterface for WinProcSpy {
    /// Handles the frame's messages. Paint-begin updates the tree and posts the to-front message (returns false). Detach ends the modal parent and releases the controls. Init stores the window and runs the init handler. Layout updates the user area. The Find button runs the finder (returns false). To-front raises the frame. A double click on the tree opens the message log of the selected window, and a right click opens its property sheet.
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
            MSG_SPY_PAINT_BEGIN => {
                self.update_tree();
                if let (Some(wm), Some(f)) = (av_win::services::wm(), self.window()) {
                    wm.post_message_to_target5(Some(&f), MSG_SPY_TO_FRONT, 0, 0, 0);
                }
                false
            }
            MSG_SPY_DETACH => {
                if self.modal
                    && let Some(parent) = win.get_parent_win()
                    && parent.get_flag(4096)
                    && let Some(wm) = parent.get_window_manager()
                {
                    wm.end_modal(&parent, 0);
                }
                for slot in [&self.tree, &self.mouse_text, &self.keyboard_text, &self.capture_text, &self.find_btn] {
                    *slot.borrow_mut() = None;
                }
                true
            }
            MSG_SPY_INIT => {
                *self.window.borrow_mut() = win.win().this();
                self.on_init();
                true
            }
            MSG_SPY_LAYOUT => match WinProcRects::of_obj(obj) {
                Some(r) => self.on_user_area_changed(r.p1.get(), r.p2.get()),
                None => false,
            },
            3 if p1 == 678582774 && p2 == u64::from(FIND_ID) => {
                self.do_find();
                false
            }
            MSG_SPY_TO_FRONT => {
                if let Some(f) = self.window() {
                    f.pull_to_front();
                }
                true
            }
            av_win::controls::tree_view::notify::ACTIVATED | av_win::controls::tree_view::notify::RIGHT_CLICK => {
                let Some(target) = self.selected_window() else { return true };
                let Some(frame) = self.window() else { return true };
                let proc_: Option<Rc<dyn WinProcInterface>> =
                    if msg_type == av_win::controls::tree_view::notify::ACTIVATED {
                        Some(WinProcSpyMessages::new(target.as_ref()))
                    } else {
                        target.as_ref().map(|t| {
                            let spy = self.me.upgrade().map(|s| s as Rc<dyn SpyJump>);
                            WinProcShowProperties::new(t, spy) as Rc<dyn WinProcInterface>
                        })
                    };
                if let (Some(p), Some(parent)) = (proc_, frame.get_parent_win()) {
                    open_sub_frame(&parent, p);
                }
                true
            }
            _ => false,
        }
    }
}

/// A message filter registered on the window manager's key filters.
pub struct WinSpyHotKeyFilter;

impl WinSpyHotKeyFilter {
    /// The `new WinSpyHotKeyFilter` of `ToolsInstallWinSpyHotKey` (`AddRef`'d by the manager).
    pub fn new() -> Rc<Self> {
        Rc::new(WinSpyHotKeyFilter)
    }
}

impl WinMessageFilter for WinSpyHotKeyFilter {
    /// Handles the key-press filter message (type 26, sub type 5), which carries the key. With the modifier bit 0 set and `(key | 0x10) == 19` (`tools::spy::is_spy_hotkey`), the spy opens; otherwise returns false.
    /// Opening: if there is no main window, nothing is made. An existing child with the spy ID is brought to the front and given focus, and a new one is still created after that.
    /// A frame control is created through the control manager (`CreateCtrl`) with a new procedure built from the modal flag and the spy ID. Without a modal window it is added to the main window.
    /// Modal: a second control generator (flags 0x8000 and 0x1000, the main window's area, flag `0x1_0000` off, property 1768569599 = true) holds it, is added to the main window and run with `DoModalWin`, then deleted.
    /// Always returns true once the hot key matched.
    fn do_message(&self, _win: Option<&WinRef>, msg: &mut Message) -> bool {
        if msg.msg_type != 26 || msg.p2 != 5 {
            return false;
        }
        let Some(inner) = msg.envelope() else { return false };
        let (key, mods) = {
            let m = inner.borrow();
            (m.p1, m.p2.trunc::<u8>())
        };
        if !tools::spy::is_spy_hotkey(msg.msg_type, msg.p2, key, mods) {
            return false;
        }
        if let Some(wm) = av_win::services::wm()
            && let Some(main) = wm.get_main_window()
        {
            if let Some(old) = main.get_child_window_from_id(tools::ids::SPY_WINDOW_ID) {
                old.pull_to_front();
                if let Some(owner) = old.get_window_manager() {
                    owner.set_focus(Some(&old));
                }
            }
            open_spy_frame(&wm, &main);
        }
        true
    }
}

/// Creation half of the hot key handling: builds the frame, its procedure and where it is placed.
fn open_spy_frame(wm: &av_win::mgr::WindowManager, main: &WinRef) {
    let Some(frame) = create(CLSID_GZWINGEN, IID_IGZWINGEN).and_then(|w| as_win_gen_rc(&w)) else { return };
    let modal = wm.is_modal();
    frame.set_win_proc(Some(WinProcSpy::new(modal) as Rc<dyn WinProcInterface>));
    let Some(frame_win) = frame.as_igz_win() else { return };
    frame_win.set_id(tools::ids::SPY_WINDOW_ID);
    if !wm.is_modal() {
        main.child_add(&frame_win);
        return;
    }
    let Some(holder) = create(CLSID_GZWINGEN, IID_IGZWINGEN).and_then(|w| as_win_gen_rc(&w)) else { return };
    holder.set_win_gen_flag(0x8000, true);
    holder.set_win_gen_flag(0x1000, true);
    let Some(holder_win) = holder.as_igz_win() else { return };
    let a = main.get_area();
    holder_win.set_area(a.left, a.top, a.right, a.bottom);
    holder_win.set_flag(0x1_0000, false);
    holder_win.set_param(
        tools::ids::SPY_OWN_WINDOW_PROPERTY,
        Some(av_win::rz::variant(framework::variant::VariantValue::Bool(true))),
    );
    holder_win.child_add(&frame_win);
    main.child_add(&holder_win);
    wm.do_modal_win(&holder_win);
    main.child_delete(&holder_win);
}

#[cfg(test)]
mod tests;
