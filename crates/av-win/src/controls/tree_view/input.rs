//! Input of WinTreeView: the Window overrides (`DoMessage`, mouse, keys,
//! wheel), the drag start and `NotifyDrag`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use super::*;
use crate::controls::scrollbar::{self, WinScrollbarInterface};
use crate::controls::value_support::{Timer, timer_units};
use crate::message::{Message, msg, vk};
use crate::services;
use crate::win::base;
use framework::cast::*;

/// Static state shared by every tree view, used by the mouse-down handler: a millisecond timer, built on first use, that measures the gap between clicks; the last click time (0 before any click, 1 after the first, then the timer's elapsed time); and the last node selected and area clicked.
struct ClickStatics {
    timer: Timer,
    last_click_time: Cell<u32>,
    last_node: Cell<i32>,
    last_area: Cell<Rect>,
}

thread_local! {
    static CLICK: RefCell<Option<Rc<ClickStatics>>> = const { RefCell::new(None) };
}

fn click_statics() -> Rc<ClickStatics> {
    CLICK.with(|c| {
        c.borrow_mut()
            .get_or_insert_with(|| {
                Rc::new(ClickStatics {
                    // The timer runs in milliseconds.
                    timer: Timer::new(timer_units::MILLISECONDS),
                    last_click_time: Cell::new(0),
                    last_node: Cell::new(0),
                    last_area: Cell::new(Rect::default()),
                })
            })
            .clone()
    })
}

/// `sLastAreaClicked` of `OnMouseDownL` (the rect the last press hit).
pub fn last_area_clicked() -> Rect {
    click_statics().last_area.get()
}

/// Reports whether `key` is held down right now, using the platform's async key state (`GetAsyncKeyState(key) & 0x8000`). Without a platform key state, it falls back to the window manager's message-driven key table.
fn is_key_down_now_static(key: u32) -> bool {
    services::wm().is_some_and(|m| m.keyboard().is_key_down_now(key))
}

/// `(l <= x && t <= y && r >= x && b >= y)`: the inclusive test the mouse
/// handlers use on the recorded rects.
fn hit(r: &Rect, x: i32, y: i32) -> bool {
    r.left <= x && r.top <= y && r.right >= x && r.bottom >= y
}

impl WinTreeView {
    /// A scrollbar notification (message type 3 from scrollbar ID 0x887113A3) updates the horizontal scroll or the first and last visible rows. Every message is then passed on to the base window's message handling.
    pub(super) fn do_message_impl(&self, m: &mut Message) -> bool {
        if m.msg_type == msg::COMMAND && m.p1 == u64::from(SCROLLBAR_NOTIFY) {
            if m.p2 == u64::from(HSCROLLBAR_ID) {
                let h = self.hscroll.borrow().clone();
                // The original reads the value through a null scrollbar
                // when it does not exist.
                if let Some(v) =
                    h.as_ref().and_then(|w| scrollbar::as_scrollbar(&**w)).map(WinScrollbarInterface::get_value)
                {
                    self.upd(|s| s.scroll_x = v);
                }
            }
            if m.p1 == u64::from(SCROLLBAR_NOTIFY) && m.p2 == u64::from(VSCROLLBAR_ID) {
                let v = self.vscroll.borrow().clone();
                if let Some(value) =
                    v.as_ref().and_then(|w| scrollbar::as_scrollbar(&**w)).map(WinScrollbarInterface::get_value)
                {
                    let first = value.cast_unsigned();
                    self.upd(|s| s.first_row = first);
                    let a = first.wrapping_add(self.rd(|s| s.rows_visible)).wrapping_sub(1);
                    let b = self.rd(|s| s.row_count).wrapping_sub(1);
                    // `cmovbel`: the unsigned minimum.
                    {
                        let v = if a <= b { a } else { b };
                        self.upd(|s| s.last_row = v);
                    };
                }
            }
        }
        base::do_message(self, m)
    }

    /// On a row, the node is first made visible. A double click is a second press on the same node within the system double-click time.
    /// A press in the expand box toggles the node.
    /// A press on the image or text: a double click on the same part sends the "activated" notification and toggles a node with a box (or the root). Otherwise, including on a single click, the node is selected. Ctrl+click with `MULTI_SELECT` toggles the node within the selection instead.
    /// Every press on a row ends with the "clicked" notification.
    pub(super) fn on_mouse_down_l_impl(&self, x: i32, y: i32) -> bool {
        let st = click_statics();
        let ctrl = is_key_down_now_static(vk::CONTROL);
        let Some(id) = self.get_node_at_cursor_position(x, y) else { return false };
        WinTreeViewInterface::set_node_visible(self, id);
        let double;
        if st.last_click_time.get() == 0 {
            st.timer.restart();
            st.last_click_time.set(1);
            st.last_node.set(id);
            double = false;
        } else {
            if st.last_node.get() == id {
                let elapsed = st.timer.get_elapsed_time();
                let delta = elapsed.wrapping_sub(st.last_click_time.get());
                let limit = services::wcm().map_or(0, |w| w.get_double_click_time_milliseconds());
                double = delta < limit;
            } else {
                double = false;
            }
            st.last_node.set(id);
            st.last_click_time.set(st.timer.get_elapsed_time());
        }
        let cx = self.rd(|s| s.scroll_x).wrapping_sub(self.rd(|s| s.gutter_x).cast_signed()).wrapping_add(x);
        let cy = y.wrapping_sub(self.rd(|s| s.gutter_y).cast_signed());
        let Some((has_box, box_rect, has_icon, icon_rect, has_text, text_rect)) = self.with_node(id, |n| {
            (n.has_box_rect, n.box_rect, n.has_icon_rect, n.icon_rect, n.has_text_rect, n.text_rect)
        }) else {
            return true;
        };
        enum Action {
            None,
            Double,
            Select,
        }
        let action;
        if has_box && hit(&box_rect, cx, cy) {
            st.last_area.set(box_rect);
            self.toggle_expanded(id);
            action = Action::None;
        } else if has_icon && hit(&icon_rect, cx, cy) {
            if double && st.last_area.get() == icon_rect {
                action = Action::Double;
            } else {
                st.last_area.set(icon_rect);
                action = Action::Select;
            }
        } else if has_text && hit(&text_rect, cx, cy) {
            if double && st.last_area.get() == text_rect {
                action = Action::Double;
            } else {
                st.last_area.set(text_rect);
                action = Action::Select;
            }
        } else {
            action = Action::None;
        }
        let select = match action {
            Action::None => false,
            Action::Select => true,
            Action::Double => {
                self.notify_id(notify::ACTIVATED, u64::from(id.cast_unsigned()));
                let (has_box, is_root) = self.with_node(id, |n| (n.has_box_rect, n.is_root)).unwrap_or((false, false));
                if !has_box && !is_root {
                    true
                } else {
                    self.toggle_expanded(id);
                    false
                }
            }
        };
        if select {
            if ctrl && WinTreeViewInterface::get_tv_flag(self, tv_flag::MULTI_SELECT) {
                if self.with_node(id, |n| n.selected).unwrap_or(false) {
                    WinTreeViewInterface::remove_selection(self, id);
                } else {
                    WinTreeViewInterface::add_selection(self, id, false);
                }
            } else {
                WinTreeViewInterface::add_selection(self, id, true);
            }
        }
        self.notify(notify::CLICKED, u64::from(id.cast_unsigned()), 0);
        true
    }

    /// On a row, the node is made visible. On its image or text, the node becomes the only selection, and the right-click and clicked notifications follow.
    pub(super) fn on_mouse_down_r_impl(&self, x: i32, y: i32) -> bool {
        let Some(id) = self.get_node_at_cursor_position(x, y) else { return false };
        WinTreeViewInterface::set_node_visible(self, id);
        let cx = self.rd(|s| s.scroll_x).wrapping_sub(self.rd(|s| s.gutter_x).cast_signed()).wrapping_add(x);
        let cy = y.wrapping_sub(self.rd(|s| s.gutter_y).cast_signed());
        let Some((has_icon, icon_rect, has_text, text_rect)) =
            self.with_node(id, |n| (n.has_icon_rect, n.icon_rect, n.has_text_rect, n.text_rect))
        else {
            return true;
        };
        let on_icon = has_icon && hit(&icon_rect, cx, cy);
        let on_text = has_text && hit(&text_rect, cx, cy);
        if !on_icon && !on_text {
            return true;
        }
        WinTreeViewInterface::add_selection(self, id, true);
        self.notify(notify::RIGHT_CLICK, u64::from(id.cast_unsigned()), 0);
        self.notify(notify::CLICKED, u64::from(id.cast_unsigned()), 0);
        true
    }

    /// Starts a drag when the left button is held (key flag 0x10) over something other than a selected row, while there is a selection and the notification target allows it (it must answer true with `allow` set).
    /// The selected rows are drawn into a buffer as wide as their recorded rects reach, one row each. The selection is cleared and a modal drag window runs. Meanwhile `NotifyDrag` selects the node under the pointer as the drop target.
    /// Afterwards the dragged nodes are reselected, and the drop notification reports the new parent and insert-after value. Dropping below the target's middle makes the dragged nodes the target's first children; dropping above it places them after the target's previous sibling, or first if there is none.
    pub(super) fn on_mouse_move_impl(&self, x: i32, y: i32, flags: u32) -> bool {
        if flags.trunc::<u8>() & 0x10 == 0 || self.part(|s| &s.selection).is_empty() {
            return true;
        }
        if let Some(id) = self.get_node_at_cursor_position(x, y)
            && self.with_node(id, |n| n.selected).unwrap_or(false)
        {
            return true;
        }
        // Delivers the message straight to the target, skipping the validity check that `SendMsg`
        // performs.
        // There is no null check here either: when there is no target, the port gives up.
        let Some(target) = self.win.notification_target() else { return true };
        let answer = Rc::new(Cell::new(false));
        let mut q = Message::new(notify::BEGIN_DRAG, u64::from(WinInterface::get_id(self)), 0, 0)
            .with_payload(crate::message::WinPayload::DragAnswer(answer.clone()));
        let handled = target.do_message(&mut q);
        drop(target);
        if !answer.get() || !handled {
            return true;
        }
        // The extent of the dragged rows: the union of each one's box,
        // image and text rects, the widest left/right over all of them.
        let sel = self.part(|s| &s.selection).clone();
        let mut right: i32 = 0;
        let mut left: i32 = 0;
        let mut height: i32 = 0;
        for id in &sel {
            let Some((hb, br, hi, ir, ht, tr)) = self.with_node(*id, |n| {
                (n.has_box_rect, n.box_rect, n.has_icon_rect, n.icon_rect, n.has_text_rect, n.text_rect)
            }) else {
                continue;
            };
            let mut r = Rect::new(0, 0, 0, 0);
            if hb {
                r = br;
            }
            for (has, other) in [(hi, ir), (ht, tr)] {
                if has {
                    if r.right > r.left && r.bottom > r.top {
                        r = Rect::new(
                            if r.left < other.left { r.left } else { other.left },
                            if r.top < other.top { r.top } else { other.top },
                            if r.right > other.right { r.right } else { other.right },
                            if r.bottom > other.bottom { r.bottom } else { other.bottom },
                        );
                    } else {
                        r = other;
                    }
                }
            }
            if r.left <= left {
                left = r.left;
            }
            if right < r.right {
                right = r.right;
            }
            height = height.wrapping_add(self.rd(|s| s.row_height).cast_signed());
        }
        let Some(gs) = services::gs() else { return true };
        let Some(buf) = gs.create_buffer() else { return true };
        if buf.init(right.wrapping_sub(left).cast_unsigned(), height.cast_unsigned(), 1) {
            if buf.lock(lock::FILL) {
                buf.fill_all(u32::MAX, None);
                buf.unlock(lock::FILL);
            }
            let dragged = Rc::new(self.part(|s| &s.selection).clone());
            WinTreeViewInterface::clear_selection(self);
            let mut yy = 0i32;
            for id in dragged.iter() {
                self.draw_item(&buf, *id, 0, yy);
                yy = yy.wrapping_add(self.rd(|s| s.row_height).cast_signed());
            }
            let drag = WinTreeViewDrag::new(self.self_weak.borrow().clone(), dragged.clone(), Some(buf.clone()));
            let drag_win: WinRef = drag.clone();
            if let Some(wm) = WinInterface::get_window_manager(self) {
                wm.do_modal_win(&drag_win);
            }
            drop(drag_win);
            drop(drag);
            let first = self.part(|s| &s.selection).first().copied();
            if let Some(target) = first {
                let target = self.with_node(target, |n| n.id).unwrap_or(target);
                let (parent, after) = if self.rd(|s| s.drop_above) {
                    let parent = WinTreeViewInterface::get_node_parent(self, target);
                    let mut after = target;
                    if self.node_exists(target)
                        && let Some(siblings) = self.with_node(parent, |n| n.children.clone())
                    {
                        after = insert_after::FIRST;
                        if let Some(i) = siblings.iter().position(|c| *c == target)
                            && i != 0
                        {
                            after = self.with_node(siblings[i - 1], |n| n.id).unwrap_or(siblings[i - 1]);
                        }
                    }
                    (parent, after)
                } else {
                    (target, insert_after::FIRST)
                };
                WinTreeViewInterface::clear_selection(self);
                for id in dragged.iter() {
                    let nid = self.with_node(*id, |n| n.id).unwrap_or(*id);
                    WinTreeViewInterface::add_selection(self, nid, false);
                }
                self.notify_id_with(notify::DROP, u64::from(parent.cast_unsigned()), u64::from(after.cast_unsigned()));
            }
            self.upd(|s| s.drop_above = false);
            WinInterface::invalidate_self_and_parents(self);
            buf.shutdown();
        }
        drop(buf);
        true
    }

    /// `SendMsg(target, code, GetID(), p2, p3)`.
    fn notify_id_with(&self, code: u32, p2: u64, p3: u64) -> bool {
        match self.win.notification_target() {
            Some(t) => {
                let id = WinInterface::get_id(self);
                WinInterface::send_msg5(self, &t, code, u64::from(id), p2, p3)
            }
            None => false,
        }
    }

    /// The drag window's position (in tree view coordinates) is tested a quarter row lower. The row under it becomes the selection (the drop target), unless it or an ancestor is being dragged; in that case, or when over no row, the selection is cleared.
    /// The marker says whether that point is in the upper half of its row. Nothing changes while both the target and the marker stay the same.
    pub fn notify_drag(&self, dragged: &[i32], x: i32, y: i32, _flag: bool) {
        let rh = self.rd(|s| s.row_height);
        let ty = (rh >> 2).wrapping_add(y.cast_unsigned()).cast_signed();
        let node = self.get_node_at_cursor_position(x, ty);
        // divl: a zero row height faults in the original.
        let rem = (ty.cast_unsigned()).wrapping_sub(self.rd(|s| s.gutter_y)).checked_rem(rh).unwrap_or(0);
        let half = rh >> 1;
        let above = rem < half;
        let first = self.part(|s| &s.selection).first().copied();
        if first == node && self.rd(|s| s.drop_above) == above {
            return;
        }
        match node {
            None => {
                self.upd(|s| s.drop_above = above);
                WinTreeViewInterface::clear_selection(self);
            }
            Some(id) => {
                let mut cur = Some(id);
                while let Some(c) = cur {
                    if dragged.contains(&c) {
                        self.upd(|s| s.drop_above = above);
                        WinTreeViewInterface::clear_selection(self);
                        WinInterface::invalidate_self_and_parents(self);
                        return;
                    }
                    cur = self.with_node(c, |n| n.parent).flatten();
                }
                self.upd(|s| s.drop_above = above);
                let nid = self.with_node(id, |n| n.id).unwrap_or(id);
                WinTreeViewInterface::add_selection(self, nid, true);
            }
        }
        WinInterface::invalidate_self_and_parents(self);
    }

    /// Escape clears the selection. Enter sends the "activated" notification for each selected node and toggles those with a box (or the root).
    /// The arrow keys, Page Up/Down, Home and End select the row they lead to, relative to the last selected node's row. Left collapses a node or moves to its parent; Right expands a node or moves down. Always handled.
    pub(super) fn on_key_down_impl(&self, key: u32) -> bool {
        if key == vk::ESCAPE {
            WinTreeViewInterface::clear_selection(self);
            return true;
        }
        if key == vk::RETURN {
            let mut i = 0;
            loop {
                let entry = self.part(|s| &s.selection).get(i).copied();
                let Some(id) = entry else { break };
                let nid = self.with_node(id, |n| n.id).unwrap_or(id);
                self.notify_id(notify::ACTIVATED, u64::from(nid.cast_unsigned()));
                let (has_box, is_root) = self.with_node(id, |n| (n.has_box_rect, n.is_root)).unwrap_or((false, false));
                if has_box || is_root {
                    self.toggle_expanded(id);
                }
                i += 1;
            }
            return true;
        }
        let n = self.part(|s| &s.selection).len().trunc::<u32>();
        let mut row: i32 = if n == 0 {
            0
        } else {
            let idx = if n == 1 { 0 } else { n - 1 };
            let id = self.part(|s| &s.selection)[idx as usize];
            self.with_node(id, |nd| nd.row).unwrap_or(0).cast_signed()
        };
        let mut home = false;
        match key {
            vk::PRIOR => row = row.wrapping_sub(self.rd(|s| s.rows_page).cast_signed()),
            vk::NEXT => row = row.wrapping_add(self.rd(|s| s.rows_page).cast_signed()),
            vk::END => row = (self.rd(|s| s.row_count).cast_signed()).wrapping_sub(1),
            vk::UP => row = row.wrapping_sub(1),
            vk::LEFT => {
                if n != 0 {
                    // The row vector is indexed with the selected node's row
                    // without a bound check in the original.
                    let at = self.part(|s| &s.rows).get(row.wrap::<usize>()).copied();
                    if let Some(at) = at
                        && let Some((expanded, parent, nid)) = self.with_node(at, |nd| (nd.expanded, nd.parent, nd.id))
                    {
                        if expanded {
                            WinTreeViewInterface::set_node_expanded(self, nid, false);
                        } else if let Some(p) = parent
                            && let Some(r) = self.with_node(p, |nd| nd.row)
                        {
                            row = r.cast_signed();
                        }
                    }
                }
            }
            vk::RIGHT => {
                if n != 0 {
                    let at = self.part(|s| &s.rows).get(row.wrap::<usize>()).copied();
                    if let Some(at) = at
                        && let Some((expanded, nid)) = self.with_node(at, |nd| (nd.expanded, nd.id))
                    {
                        if expanded {
                            row = row.wrapping_add(1);
                        } else {
                            WinTreeViewInterface::set_node_expanded(self, nid, true);
                        }
                    }
                }
            }
            vk::DOWN => row = row.wrapping_add(1),
            vk::HOME => home = true,
            _ => return true,
        }
        // `cmovns`, then the unsigned minimum with the last row.
        let target = if home {
            0u32
        } else if row >= 0 {
            row.cast_unsigned()
        } else {
            0
        };
        let count = self.rd(|s| s.row_count);
        let index = if target < count { target } else { count.wrapping_sub(1) };
        // f190[-1] with no rows in the original.
        let at = self.part(|s| &s.rows).get(index.cast_signed().wrap::<usize>()).copied();
        if let Some(at) = at {
            let nid = self.with_node(at, |nd| nd.id).unwrap_or(at);
            WinTreeViewInterface::add_selection(self, nid, true);
        }
        true
    }

    /// With a vertical scrollbar, a negative delta scrolls one row down while rows remain below the page. Any other delta scrolls one row up while not at the top.
    pub(super) fn on_mouse_wheel_impl(&self, delta: i32) -> bool {
        let v = self.vscroll.borrow().clone();
        let Some(sb) = v.as_ref().and_then(|w| scrollbar::as_scrollbar(&**w)) else { return true };
        let first = self.rd(|s| s.first_row);
        if delta < 0 {
            if self.rd(|s| s.rows_page).wrapping_add(first) >= self.rd(|s| s.row_count) {
                return true;
            }
            WinScrollbarInterface::set_value(sb, first.wrapping_add(1).cast_signed());
            return true;
        }
        if first == 0 {
            return true;
        }
        WinScrollbarInterface::set_value(sb, first.wrapping_sub(1).cast_signed());
        true
    }
}

impl WinInterface for WinTreeView {
    // Matches interface IDs in order: 988330706 returns the tree view; anything else is handled by the base window's the interface lookup.
    crate::win_interface_ids! { WinTreeView { dyn crate::controls::tree_view::WinTreeViewInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::TreeView(self))
    }
    crate::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }

    /// Runs the base window's init (its result is ignored), performs internal init if not already done, then recalculates everything. Returns true.
    fn init(&self) -> bool {
        base::init(self);
        if !self.rd(|s| s.internal_init_done) {
            self.internal_init();
        }
        self.recalculate_all();
        true
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Sets the area through the base window, then recalculates.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(self, l, t, r, b);
        self.upd(|s| s.needs_recalc = true);
    }

    fn on_paint(&self) -> bool {
        self.paint_impl()
    }

    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.on_mouse_down_l_impl(x, y)
    }

    fn on_mouse_down_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.on_mouse_down_r_impl(x, y)
    }

    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        self.on_mouse_move_impl(x, y, flags)
    }

    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        self.on_key_down_impl(key)
    }

    /// Forwards to the base window's key-up handler, which returns false.
    fn on_key_up(&self, _key: u32, _flags: u32) -> bool {
        false
    }

    fn on_mouse_wheel(&self, _x: i32, _y: i32, _flags: u32, delta: i32) -> bool {
        self.on_mouse_wheel_impl(delta)
    }
}

impl Drop for WinTreeView {
    /// The final release calls Shutdown before freeing the object. Dropping the tree view only frees its own storage; the embedded `Window` is then dropped.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}
