//! WinGrid: messages, keyboard, mouse and focus. The scrollbar commands
//! (`DoMessage`), the navigation keys (`OnKeyDown`, `DoArrowKey`), the
//! Escape forwarding, the click / double click / range selection of
//! `OnMouseDownL`, the drop-down mode (the grid keeps the mouse captured
//! and forwards mouse messages that land on its scrollbars), hover
//! notifications and the wheel.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::flags;
use crate::message::{Message, WinPayload, key_flags, msg, vk};
use crate::win::base;

use super::data::{self, HitInfo, WinGridData};
use super::layout::no_limit;
use super::types::{CellCoordinates, hit};
use super::{
    CMD_SCROLLBAR, DOUBLE_CLICK_MS, ID_HORIZONTAL_SCROLLBAR, ID_VERTICAL_SCROLLBAR, WinGridInterface, as_scrollbar,
    grid_flag, notify,
};
use framework::cast::*;

impl WinGridData {
    /// A scrollbar command (`{3, 2289111971, id}`) takes the scrollbar's value as the first visible row / column and flags a recalculation when it changed. Every message then goes on to the base window's message handler.
    pub fn do_message(&self, this: &dyn WinGridInterface, m: &mut Message) -> bool {
        if m.msg_type == msg::COMMAND && m.p1 == u64::from(CMD_SCROLLBAR) {
            if m.p2 == u64::from(ID_VERTICAL_SCROLLBAR) {
                let sb = self.vscroll.borrow().clone();
                if let Some(sb) = sb
                    && let Some(s) = as_scrollbar(&*sb)
                {
                    let v = s.get_value();
                    if v != self.rd(|s| s.first_row) {
                        self.upd(|s| s.first_row = v);
                        self.recalc_and_invalidate(this);
                    }
                }
            } else if m.p2 == u64::from(ID_HORIZONTAL_SCROLLBAR) {
                let sb = self.hscroll.borrow().clone();
                if let Some(sb) = sb
                    && let Some(s) = as_scrollbar(&*sb)
                {
                    let v = s.get_value();
                    if v != self.rd(|s| s.first_col) {
                        self.upd(|s| s.first_col = v);
                        self.recalc_and_invalidate(this);
                    }
                }
            }
        }
        base::do_message(this, m)
    }

    /// Does nothing while disabled. Arrow keys move the selection (see `do_arrow_key`). Escape is passed to the notification target as a key-down message `{5, 27, flags}`. Page Up / Down scroll by the visible rows (columns with Alt). End scrolls to the last column / row (the limit or the used range). Home moves to (0, 0). Insert toggles 0x80. Every key is then notified (`KEY_DOWN`, p2 = the key). Returns true.
    pub fn on_key_down(&self, this: &dyn WinGridInterface, key: u32, kflags: u32) -> bool {
        if !this.get_flag(flags::ENABLED) {
            return true;
        }
        match key {
            vk::LEFT | vk::UP | vk::RIGHT | vk::DOWN => {
                self.do_arrow_key(this, key, kflags);
            }
            vk::ESCAPE => {
                let mut m = Message::new(msg::KEY_DOWN, 27, u64::from(kflags), 0);
                self.notify(this, &mut m);
            }
            vk::PRIOR => {
                if kflags & key_flags::ALT == 0 {
                    this.scroll_cells_vertically((-self.rd(|s| s.visible_rows)).trunc_sat::<i32>());
                } else {
                    this.scroll_cells_horizontally((-self.rd(|s| s.visible_cols)).trunc_sat::<i32>());
                }
            }
            vk::NEXT => {
                if kflags & key_flags::ALT == 0 {
                    this.scroll_cells_vertically(self.rd(|s| s.visible_rows).trunc_sat::<i32>());
                } else {
                    this.scroll_cells_horizontally(self.rd(|s| s.visible_cols).trunc_sat::<i32>());
                }
            }
            vk::END => {
                let mut used = Rect::new(0, 0, 0, 0);
                let f = self.rd(|s| s.flags);
                if !(f & grid_flag::ROW_LIMIT != 0 && (f.trunc::<u16>().cast_signed()) < 0) {
                    this.get_cell_used_range(&mut used);
                }
                if (self.rd(|s| s.flags).trunc::<u16>().cast_signed()) < 0 {
                    let lim = self.rd(|s| s.col_limit);
                    if !no_limit(lim) {
                        this.scroll_to_column(lim.wrapping_sub(1));
                    }
                } else {
                    this.scroll_to_column(used.right);
                }
                if self.rd(|s| s.flags) & grid_flag::ROW_LIMIT == 0 {
                    this.scroll_to_row(used.bottom);
                } else {
                    let lim = self.rd(|s| s.row_limit);
                    if !no_limit(lim) {
                        this.scroll_to_row(lim.wrapping_sub(1));
                    }
                }
            }
            vk::HOME => {
                this.scroll_to_cell(0, 0);
            }
            vk::INSERT => {
                let f = self.rd(|s| s.flags);
                {
                    let v = if f & grid_flag::INSERT_MODE != 0 {
                        f & !grid_flag::INSERT_MODE
                    } else {
                        f | grid_flag::INSERT_MODE
                    };
                    self.upd(|s| s.flags = v);
                };
            }
            _ => {}
        }
        let mut m = Message::new(notify::KEY_DOWN, this.win().handle(), u64::from(key), 0);
        self.notify(this, &mut m);
        true
    }

    /// Escape is passed on as `{6, 27, flags}` and returns false. Other keys return true.
    pub fn on_key_up(&self, this: &dyn WinGridInterface, key: u32, kflags: u32) -> bool {
        if key != vk::ESCAPE {
            return true;
        }
        let mut m = Message::new(msg::KEY_UP, 27, u64::from(kflags), 0);
        self.notify(this, &mut m)
    }

    /// The current cell is the last selected one, or (0, 1) without a selection. It moves one step unless at an edge: 0 for left / up, the limit or the last used column / row for right / down. Moving past the used range is allowed without a limit in limit mode. At a hard edge, sound 2 plays and nothing else happens. At the used range's edge, the cell stays put.
    /// Without Shift the selection is emptied (without invalidation). The SELECTION notification gets the cell, read back after the send. The cell is then selected, scrolled into view, and the scrollbars are updated.
    pub fn do_arrow_key(&self, this: &dyn WinGridInterface, key: u32, kflags: u32) {
        let mut used = Rect::new(0, 0, 0, 0);
        this.get_cell_used_range(&mut used);
        let count = self.selection.borrow().len();
        let mut cur = CellCoordinates::new(0, 1);
        if count != 0
            && let Some(b) = self.selection.borrow().last()
        {
            cur = *b;
        }
        let (col, row) = (cur.col, cur.row);
        let f = self.rd(|s| s.flags);
        let col_mode = (f.trunc::<u16>().cast_signed()) < 0;
        let row_mode = f & grid_flag::ROW_LIMIT != 0;
        match key {
            vk::LEFT => {
                if col <= 0 {
                    this.play_sound(2);
                    return;
                }
                cur.col = col - 1;
            }
            vk::UP => {
                if row <= 0 {
                    this.play_sound(2);
                    return;
                }
                cur.row = row - 1;
            }
            vk::RIGHT => {
                if no_limit(self.rd(|s| s.col_limit)) && col_mode {
                    cur.col = col.wrapping_add(1);
                } else {
                    let n = if col_mode { self.rd(|s| s.col_limit) } else { used.right.wrapping_add(1) };
                    if col < n.wrapping_sub(1) {
                        cur.col = col + 1;
                    } else if col_mode {
                        this.play_sound(2);
                        return;
                    }
                }
            }
            vk::DOWN => {
                if no_limit(self.rd(|s| s.row_limit)) && row_mode {
                    cur.row = row.wrapping_add(1);
                } else {
                    let n = if row_mode { self.rd(|s| s.row_limit) } else { used.bottom.wrapping_add(1) };
                    if row < n.wrapping_sub(1) {
                        cur.row = row + 1;
                    } else if row_mode {
                        this.play_sound(2);
                        return;
                    }
                }
            }
            _ => return,
        }
        if kflags & key_flags::SHIFT == 0 && count != 0 {
            self.selection.borrow_mut().clear();
        }
        let cell = Rc::new(RefCell::new(cur));
        self.notify5(
            this,
            notify::SELECTION,
            this.win().handle(),
            0,
            0,
            Some(WinPayload::CellCoordinates(cell.clone())),
        );
        let cur = *cell.borrow();
        this.add_cell_to_selection(cur.col, cur.row, true);
        match key {
            vk::LEFT => {
                if cur.col < self.rd(|s| s.first_col) {
                    this.scroll_to_column(cur.col);
                }
            }
            vk::UP => {
                if cur.row < self.rd(|s| s.first_row) {
                    this.scroll_to_row(cur.row);
                }
            }
            vk::RIGHT => {
                let vc = self.rd(|s| s.visible_cols);
                if cur.col.to_f32_lossy() >= self.rd(|s| s.first_col).to_f32_lossy() + vc {
                    this.scroll_to_column((cur.col.to_f32_lossy() - vc + 1.0).trunc_sat::<i32>());
                }
            }
            vk::DOWN => {
                let vr = self.rd(|s| s.visible_rows);
                if cur.row.to_f32_lossy() >= self.rd(|s| s.first_row).to_f32_lossy() + vr {
                    this.scroll_to_row((cur.row.to_f32_lossy() - vr + 1.0).trunc_sat::<i32>());
                }
            }
            _ => {}
        }
        self.set_scroll_bar_values(this);
        self.recalc_and_invalidate(this);
    }

    /// The drop-down forwarding of the mouse handlers (verified in the
    /// binary): the point in a scrollbar's coordinates (vertical first);
    /// when inside it, the window manager's capture goes to the scrollbar
    /// for its `DoMessage` (`{type, x, y, flags}`, the key flags in p3 as the
    /// original stores them) and comes back to the grid; the scrollbar's
    /// answer is returned.
    fn forward_to_scrollbar(
        &self,
        this: &dyn WinGridInterface,
        x: i32,
        y: i32,
        kflags: u32,
        msg_type: u32,
    ) -> Option<bool> {
        let bars = [self.vscroll.borrow().clone(), self.hscroll.borrow().clone()];
        for sb in bars.into_iter().flatten() {
            let (mut px, mut py) = (x, y);
            this.window_to_window_coordinates(Some(&sb), &mut px, &mut py);
            if (px | py) >= 0 && px < sb.get_w() && py < sb.get_h() {
                if let Some(m) = this.win().wm() {
                    m.set_capture(Some(&sb));
                }
                let mut m = Message::new(
                    msg_type,
                    i64::from(px).cast_unsigned(),
                    i64::from(py).cast_unsigned(),
                    u64::from(kflags),
                );
                let r = sb.do_message(&mut m);
                data::set_capture(this);
                return Some(r);
            }
        }
        None
    }

    /// Does nothing while disabled. In drop-down mode with capture, a click outside the window notifies `DROP_DOWN_OUTSIDE`, and a click on a scrollbar is forwarded.
    /// Otherwise, double-click timing uses 499 ms, then the hit test runs, and the result is handled by part. A row header selects the row's used columns. A column header selects the column's used rows (the list is emptied first). A cell is selected alone (no modifier), toggled (Control), or extended as a rectangle from the last selected cell (Shift).
    /// Clicking the same part again notifies CLICK (or `DOUBLE_CLICK`) only. A new part records the click and notifies CLICK and SELECTION.
    pub fn on_mouse_down_l(&self, this: &dyn WinGridInterface, x: i32, y: i32, kflags: u32) -> bool {
        if !this.get_flag(flags::ENABLED) {
            return true;
        }
        if data::am_capturing(this) && this.is_grid_flag_set(grid_flag::DROP_DOWN) {
            if !this.is_point_in_window_window_coordinates(x, y) {
                let mut m = Message::new(notify::DROP_DOWN_OUTSIDE, this.win().handle(), 0, 0);
                self.notify(this, &mut m);
                return true;
            }
            return self.forward_to_scrollbar(this, x, y, kflags, msg::MOUSE_DOWN_L).unwrap_or(true);
        }
        let dbl = {
            let mut t = self.click_timer.borrow_mut();
            if t.is_timer_running() && t.get_elapsed_time() <= DOUBLE_CLICK_MS {
                t.reset();
                true
            } else {
                t.restart();
                false
            }
        };
        let mut area = hit::NONE;
        let mut c = CellCoordinates::default();
        this.do_cursor_hit_test(x, y, &mut area, &mut c);
        match area {
            hit::ROW_HEADER => {
                self.selection.borrow_mut().clear();
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                let mut col = used.left;
                while (col.cast_unsigned()) <= (used.right.cast_unsigned()) {
                    this.add_cell_to_selection(col, c.row, true);
                    col = col.wrapping_add(1);
                }
            }
            hit::CELL => match kflags & 7 {
                0 => {
                    this.clear_selection();
                    this.add_cell_to_selection(c.col, c.row, true);
                }
                key_flags::SHIFT => {
                    let anchor = self.selection.borrow().last().copied();
                    match anchor {
                        None => self.selection.borrow_mut().push(c),
                        Some(a) => {
                            let (c0, c1) = if c.col > a.col { (a.col, c.col) } else { (c.col, a.col) };
                            let (r0, r1) = if c.row > a.row { (a.row, c.row) } else { (c.row, a.row) };
                            let mut cc = c0;
                            loop {
                                let mut rr = r0.wrapping_sub(1);
                                loop {
                                    rr = rr.wrapping_add(1);
                                    this.add_cell_to_selection(cc, rr, true);
                                    if rr >= r1 {
                                        break;
                                    }
                                }
                                let more = cc < c1;
                                cc = cc.wrapping_add(1);
                                if !more {
                                    break;
                                }
                            }
                        }
                    }
                }
                key_flags::CONTROL => {
                    let sel = this.get_cell_is_selected(c.col, c.row);
                    this.add_cell_to_selection(c.col, c.row, !sel);
                }
                _ => {}
            },
            hit::COLUMN_HEADER => {
                self.selection.borrow_mut().clear();
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                let mut row = used.top;
                while (row.cast_unsigned()) <= (used.bottom.cast_unsigned()) {
                    this.add_cell_to_selection(c.col, row, true);
                    row = row.wrapping_add(1);
                }
            }
            _ => {}
        }
        let last = self.rd(|s| s.last_click);
        let same = last.area == area && last.col == c.col && last.row == c.row;
        if same && dbl {
            let rec = Rc::new(RefCell::new(last));
            let mut m = Message::new(notify::DOUBLE_CLICK, this.win().handle(), 0, 0)
                .with_payload(crate::message::WinPayload::HitInfo(rec.clone()));
            self.notify(this, &mut m);
            {
                let v = *rec.borrow();
                self.upd(|s| s.last_click = v);
            };
            return true;
        }
        if !same {
            {
                let v = HitInfo { area, col: c.col, row: c.row };
                self.upd(|s| s.last_click = v);
            };
        }
        let rec = Rc::new(RefCell::new(self.rd(|s| s.last_click)));
        self.notify5(this, notify::CLICK, this.win().handle(), 0, 0, Some(WinPayload::HitInfo(rec.clone())));
        {
            let v = *rec.borrow();
            self.upd(|s| s.last_click = v);
        };
        if same {
            return true;
        }
        let cell = Rc::new(RefCell::new(c));
        let mut m = Message::new(notify::SELECTION, this.win().handle(), 0, 0)
            .with_payload(crate::message::WinPayload::CellCoordinates(cell));
        self.notify(this, &mut m);
        self.invalidate(this);
        true
    }

    /// Only in drop-down mode with capture and inside the window. The click is forwarded to a scrollbar under the point. Otherwise the part under the point becomes the last click and CLICK is notified. Returns true, or the scrollbar's answer.
    pub fn on_mouse_up_l(&self, this: &dyn WinGridInterface, x: i32, y: i32, kflags: u32) -> bool {
        if !data::am_capturing(this)
            || !this.is_grid_flag_set(grid_flag::DROP_DOWN)
            || !this.is_point_in_window_window_coordinates(x, y)
        {
            return true;
        }
        if let Some(r) = self.forward_to_scrollbar(this, x, y, kflags, msg::MOUSE_UP_L) {
            return r;
        }
        let mut area = hit::NONE;
        let mut c = CellCoordinates::default();
        if !this.do_cursor_hit_test(x, y, &mut area, &mut c) {
            return true;
        }
        {
            let v = HitInfo { area, col: c.col, row: c.row };
            self.upd(|s| s.last_click = v);
        };
        let rec = Rc::new(RefCell::new(self.rd(|s| s.last_click)));
        let mut m = Message::new(notify::CLICK, this.win().handle(), 0, 0)
            .with_payload(crate::message::WinPayload::HitInfo(rec.clone()));
        self.notify(this, &mut m);
        {
            let v = *rec.borrow();
            self.upd(|s| s.last_click = v);
        };
        true
    }

    /// In drop-down mode with capture, inside the window, the move is forwarded to a scrollbar under the point. Otherwise the cell under the point becomes the only selected cell (when it differs from the last click), and it becomes the last click.
    /// Otherwise, a change of the hovered part (header or cell) notifies HOVER with `{area, col, row}`. The hover record is updated after every successful hit test.
    pub fn on_mouse_move(&self, this: &dyn WinGridInterface, x: i32, y: i32, kflags: u32) -> bool {
        if data::am_capturing(this) && this.is_grid_flag_set(grid_flag::DROP_DOWN) {
            if !this.is_point_in_window_window_coordinates(x, y) {
                return true;
            }
            if let Some(r) = self.forward_to_scrollbar(this, x, y, kflags, msg::MOUSE_MOVE) {
                return r;
            }
            let mut area = hit::NONE;
            let mut c = CellCoordinates::default();
            if !this.do_cursor_hit_test(x, y, &mut area, &mut c) || area != hit::CELL {
                return true;
            }
            let last = self.rd(|s| s.last_click);
            if !(last.area == hit::CELL && last.col == c.col && last.row == c.row) {
                this.clear_selection();
                this.add_cell_to_selection(c.col, c.row, true);
            }
            {
                let v = HitInfo { area: hit::CELL, col: c.col, row: c.row };
                self.upd(|s| s.last_click = v);
            };
            return true;
        }
        let mut area = hit::NONE;
        let mut c = CellCoordinates::default();
        if this.do_cursor_hit_test(x, y, &mut area, &mut c) {
            let h = self.rd(|s| s.last_hover);
            if hit::has_coordinates(area) && !(area == h.area && c.col == h.col && c.row == h.row) {
                let rec = Rc::new(RefCell::new(HitInfo { area, col: c.col, row: c.row }));
                let mut m = Message::new(notify::HOVER, this.win().handle(), 0, 0)
                    .with_payload(crate::message::WinPayload::HitInfo(rec));
                self.notify(this, &mut m);
            }
            {
                let v = HitInfo { area, col: c.col, row: c.row };
                self.upd(|s| s.last_hover = v);
            };
        }
        true
    }

    /// Scrolls vertically by the negative of `delta / 100`, with integer division truncating toward zero.
    pub fn on_mouse_wheel(&self, this: &dyn WinGridInterface, _x: i32, _y: i32, _kflags: u32, delta: i32) -> bool {
        this.scroll_cells_vertically((delta / 100).wrapping_neg());
        true
    }

    /// Invalidates with flag 1, then passes the focus-gained event to the base window handler.
    pub fn on_set_focus(&self, this: &dyn WinGridInterface, old: Option<&crate::win::WinRef>) -> bool {
        if self.rd(|s| s.flags) & grid_flag::INVALIDATE_ON_FOCUS != 0 {
            self.invalidate(this);
        }
        base::on_set_focus(this, old)
    }

    /// Invalidates with flag 1, then passes the focus-lost event to the base window handler, which returns false.
    pub fn on_kill_focus(&self, this: &dyn WinGridInterface, _new: Option<&crate::win::WinRef>) -> bool {
        if self.rd(|s| s.flags) & grid_flag::INVALIDATE_ON_FOCUS != 0 {
            self.invalidate(this);
        }
        false
    }
}
