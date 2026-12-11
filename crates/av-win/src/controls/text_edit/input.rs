//! WinTextEdit input: `DoMessage` (caret blink, drag scroll, scrollbar
//! notifications), the two timer callbacks, `DoCursorScroll`,
//! `MakeCaretVisible`, `OnCharacter`, `OnKeyDown` / `OnKeyUp`, the mouse
//! handlers and the focus handlers.

use super::string_helpers;
use super::util;
use super::*;
use framework::cast::*;

use crate::message::{key_flags, vk};

/// CaretTimerCallback(void* edit):
/// `GetSystemService(WM)->PostMessageToTarget(edit, 0x631B56CC, 0, 0, 0)`.
/// The edit is the handle the closure captured; a window that no longer
/// exists gets nothing (a null target would broadcast).
pub(super) fn caret_timer_callback(handle: u64) {
    post_to_self(handle, MSG_CARET_BLINK);
}

/// ScrollTimerCallback(void* edit):
/// `WM()->PostMessageToTarget(edit, 0x631B56CD, 0, 0, 0)`.
pub(super) fn scroll_timer_callback(handle: u64) {
    post_to_self(handle, MSG_CURSOR_SCROLL);
}

fn post_to_self(handle: u64, msg_type: u32) {
    let Some(wm) = services::wm() else { return };
    let Some(w) = wm.window_from_handle(handle) else { return };
    wm.post_message_to_target5(Some(&w), msg_type, 0, 0, 0);
}

/// The tails `OnKeyDown`'s cases jump to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyTail {
    /// Selection end = index (anchor too without Shift),
    /// `PutInsertionPositionInView`, `InvalidateSelfAndParents`.
    SelectView,
    /// `SelectView` plus `MakeCaretVisible` before the repaint.
    SelectViewCaret,
    /// `SelectViewCaret` plus remembered x = -1.
    Horizontal,
    /// Remembered x = -1 only.
    ResetColumn,
    /// Selection collapsed, remembered x = -1, `NOTIFY_ON_CHANGE` sends
    /// [`notify::CHANGED`].
    Edited,
}

impl WinTextEditData {
    /// Handles messages for the text edit: the caret message toggles the caret while the edit has focus; the cursor-scroll message runs `DoCursorScroll`; a type-3 message from scrollbar 0 or 1 takes the scrollbar's value as the first visible line or pixel offset respectively, repainting when it changed. Everything else is forwarded to the base window's message handler.
    pub fn do_message(&self, this: &dyn WinTextEditInterface, m: &mut Message) -> bool {
        match m.msg_type {
            MSG_CARET_BLINK => {
                if util::has_focus(this) {
                    {
                        let v = !self.rd(|s| s.caret_on);
                        self.upd(|s| s.caret_on = v);
                    };
                    this.invalidate_self_and_parents();
                }
                true
            }
            MSG_CURSOR_SCROLL => {
                self.do_cursor_scroll(this);
                true
            }
            crate::message::msg::COMMAND if m.p1 == SCROLLBAR_NOTIFICATION && (m.p2 == 0 || m.p2 == 1) => {
                let vertical = m.p2 == 0;
                let bar = if vertical { self.v_scrollbar.borrow().clone() } else { self.h_scrollbar.borrow().clone() };
                if let Some(bar) = bar
                    && let Some(ops) = query_scrollbar(bar.as_win())
                {
                    let v = ops.get_value();
                    let old = self.rd(|s| if vertical { s.first_visible_line } else { s.h_scroll_pixels });
                    if v != old {
                        self.upd(|s| if vertical { s.first_visible_line = v } else { s.h_scroll_pixels = v });
                        this.invalidate_self_and_parents();
                    }
                }
                true
            }
            _ => base::do_message(this.as_win(), m),
        }
    }

    /// `DoCursorScroll`: while dragging a selection outside the window (3
    /// pixels past an edge), scrolls one step towards the cursor and moves
    /// the selection end there with `OnMouseMove`.
    pub(super) fn do_cursor_scroll(&self, this: &dyn WinTextEditInterface) {
        if !util::am_capturing(this) {
            return;
        }
        let w = this.get_w();
        let h = this.get_h();
        let (Some(wm), Some(me)) = (this.win().wm(), this.win().this()) else { return };
        let (x, y) = wm.get_cursor_relative_position(&me);
        let half = (self.rd(|s| s.line_height) >> 1).cast_signed();
        if y <= -3 {
            if this.scroll_line_up() {
                this.on_mouse_move(x, half, 0);
            }
        } else if y >= h.wrapping_add(2) {
            if this.scroll_line_down() {
                this.on_mouse_move(x, h.wrapping_sub(half), 0);
            }
        } else if x <= -3 {
            if this.scroll_left() {
                this.on_mouse_move(0, y, 0);
            }
        } else if x >= w.wrapping_add(2) && this.scroll_right() {
            this.on_mouse_move(this.get_w(), y, 0);
        }
    }

    /// `MakeCaretVisible`: turns the caret on (and repaints) when the edit
    /// has the focus and the caret is off.
    pub(super) fn make_caret_visible(&self, this: &dyn WinTextEditInterface) {
        if util::has_focus(this) && !self.rd(|s| s.caret_on) {
            self.upd(|s| s.caret_on = true);
            this.invalidate_self_and_parents();
        }
    }

    /// Letters get the case that Shift and Caps Lock give (read from the keyboard state);
    /// a read-only edit drops the composing buffer and returns false; Return becomes '\n';
    /// other control characters return true; UTF-8 (and code pages from 100) collect lead and
    /// follow bytes until the character is complete; then `insert_text_high_level` (not while
    /// capturing) and false.
    pub fn on_character(&self, this: &dyn WinTextEditInterface, ch: i8) -> bool {
        let kb = this.get_keyboard();
        let _ = kb.as_ref().map(|k| k.is_key_down(vk::CONTROL));
        let _ = kb.as_ref().map(|k| k.is_key_down(vk::MENU));
        let shift = kb.as_ref().is_some_and(|k| k.is_key_down(vk::SHIFT));
        let caps = get_key_state(vk::CAPITAL.cast_signed());
        let c = ch.cast_unsigned();
        let c = if c.wrapping_sub(b'A') <= 25 && caps == 0 && !shift {
            c.wrapping_add(0x20)
        } else if c.wrapping_sub(b'a') < 26 && shift {
            c.wrapping_sub(0x20)
        } else {
            c
        };
        if self.rd(|s| s.flags) & flag::EDITABLE == 0 {
            self.composing.borrow_mut().clear();
            return false;
        }
        let c = if c == 13 { 10 } else { c };
        if c <= 0x1F && c != 10 {
            return true;
        }
        let cp = self.rd(|s| s.code_page);
        if cp == string_helpers::CP_UTF8 || cp >= 100 {
            let empty = self.composing.borrow().is_empty();
            if empty && string_helpers::is_lead_byte(c.cast_signed(), cp) {
                self.composing.borrow_mut().push(c);
                return true;
            }
            self.composing.borrow_mut().push(c);
            let (n, first) = {
                let s = self.composing.borrow();
                (s.len() as u64, s[0])
            };
            let need =
                string_helpers::get_follow_byte_count(first.cast_signed(), self.rd(|s| s.code_page)).wrapping_add(1);
            if n < u64::from(need) {
                return true;
            }
        } else {
            *self.composing.borrow_mut() = vec![c];
        }
        if !util::am_capturing(this) {
            let s = self.composing();
            self.insert_text_high_level(this, &s);
        }
        self.composing.borrow_mut().clear();
        false
    }

    /// The common tails of `OnKeyDown`.
    fn key_tail(&self, this: &dyn WinTextEditInterface, tail: KeyTail, kf: u32) -> bool {
        match tail {
            KeyTail::SelectView | KeyTail::SelectViewCaret | KeyTail::Horizontal => {
                let i = self.rd(|s| s.index);
                self.upd(|s| s.sel_end = i);
                if kf & key_flags::SHIFT == 0 {
                    self.upd(|s| s.sel_start = i);
                }
                self.put_insertion_position_in_view(this);
                if tail != KeyTail::SelectView {
                    self.make_caret_visible(this);
                }
                this.invalidate_self_and_parents();
                if tail == KeyTail::Horizontal {
                    self.upd(|s| s.remembered_x = -1);
                }
            }
            KeyTail::ResetColumn => self.upd(|s| s.remembered_x = -1),
            KeyTail::Edited => {
                let i = self.rd(|s| s.index);
                self.upd(|s| s.sel_end = i);
                self.upd(|s| s.sel_start = i);
                self.upd(|s| s.remembered_x = -1);
                if self.rd(|s| s.flags) & flag::NOTIFY_ON_CHANGE != 0 {
                    util::notify(this, notify::CHANGED, 0, 0);
                }
            }
        }
        true
    }

    /// The clipboard half Escape (read-only edits), 'C' and 'X' share:
    /// with Ctrl (SDL), no Shift/Alt in the key flags, the clipboard on and
    /// password mode off, not capturing: the selection (`GetSelection` through
    /// the vtable) goes to the clipboard (SetClipboardText(text, 1, 0));
    /// 'X' then deletes with `OnKeyDown(VK_DELETE`, 0) even without a
    /// selection or clipboard manager.
    fn key_copy(&self, this: &dyn WinTextEditInterface, key: u32, kf: u32, mods: u32) -> bool {
        if kf & (key_flags::SHIFT | key_flags::ALT) != 0 || mods & kmod::CTRL == 0 {
            return true;
        }
        if self.rd(|s| s.flags) & (flag::ENABLE_CLIPBOARD | flag::PASSWORD_MODE) != flag::ENABLE_CLIPBOARD {
            return true;
        }
        if util::am_capturing(this) {
            return true;
        }
        let cb = self.clipboard.borrow().clone();
        if let Some(cb) = cb {
            let (a, b) = this.get_selection();
            if a != b {
                let (lo, hi) = if a > b { (b, a) } else { (a, b) };
                let s = {
                    let t = self.text.borrow();
                    let s = (lo as usize).min(t.len());
                    let e = (hi as usize).min(t.len());
                    t[s..e].to_vec()
                };
                cb.set_clipboard_text(&s, 1, 0);
            }
        }
        if key == u32::from(b'X') {
            this.on_key_down(vk::DELETE, 0);
        }
        true
    }

    /// See the per-key comments; keys without a case return true. Ctrl is read from the SDL
    /// modifier state; Shift and Alt come from the key flags.
    pub fn on_key_down(&self, this: &dyn WinTextEditInterface, key: u32, kf: u32) -> bool {
        let mods = sdl_get_mod_state();
        let ctrl = mods & kmod::CTRL != 0;
        let flags = self.rd(|s| s.flags);
        let editable = flags & flag::EDITABLE != 0;
        let multi = flags & (flag::SINGLE_LINE | flag::EDITABLE) == flag::EDITABLE;
        let no_sel = || self.rd(|s| s.sel_start) == self.rd(|s| s.sel_end);
        match key {
            // Escape: a read-only edit takes the copy path; an editable one
            // collapses the selection and returns SendMsg(target, 5 (key
            // down), 27, keyFlags, 0).
            vk::ESCAPE => {
                if !editable {
                    return self.key_copy(this, key, kf, mods);
                }
                if !no_sel() {
                    let i = self.rd(|s| s.index);
                    self.upd(|s| s.sel_end = i);
                    self.upd(|s| s.sel_start = i);
                    this.invalidate_self_and_parents();
                }
                match this.win().notification_target() {
                    Some(t) => {
                        this.send_msg5(&t, crate::message::msg::KEY_DOWN, u64::from(vk::ESCAPE), u64::from(kf), 0)
                    }
                    None => false,
                }
            }
            // 'C' copy, 'X' cut.
            0x43 | 0x58 => self.key_copy(this, key, kf, mods),
            // 'V' paste: Ctrl, no Shift/Alt, not capturing, the clipboard on
            // and a manager: GetClipboardText(s, 0) then InsertTextHighLevel
            // (there is no EDITABLE check).
            0x56 => {
                if kf & (key_flags::SHIFT | key_flags::ALT) != 0 || !ctrl || util::am_capturing(this) {
                    return true;
                }
                if flags & flag::ENABLE_CLIPBOARD == 0 {
                    return true;
                }
                let cb = self.clipboard.borrow().clone();
                if let Some(cb) = cb {
                    let mut s = Vec::new();
                    if cb.get_clipboard_text(&mut s, 0) {
                        self.insert_text_high_level(this, &s);
                    }
                }
                true
            }
            // 'Y' redo, 'Z' undo: Ctrl without Alt; PlaySound(3) when there
            // is nothing to redo / undo.
            0x59 | 0x5A => {
                if kf & key_flags::ALT != 0 || !ctrl {
                    return true;
                }
                let redo = key == 0x59;
                let empty = if redo { self.redo.borrow().is_empty() } else { self.undo.borrow().is_empty() };
                if empty {
                    this.play_sound(sound::NOTHING_TO_UNDO);
                } else if redo {
                    this.redo();
                } else {
                    this.undo();
                }
                true
            }
            // Return: NOTIFY_ON_RETURN sends KEY with 13.
            vk::RETURN => {
                if flags & flag::NOTIFY_ON_RETURN != 0 {
                    util::notify(this, notify::KEY, u64::from(vk::RETURN), 0);
                }
                true
            }
            // Page Down (multi-line editable only): a page down at the
            // remembered column, measured from the caret's x.
            vk::NEXT => {
                if !multi {
                    return true;
                }
                let line = self.rd(|s| s.line);
                let lc = self.line_count() as u64;
                if lc.wrapping_sub(1) <= u64::from(line) {
                    if no_sel() {
                        this.play_sound(sound::BOUNDARY);
                        return true;
                    }
                    return self.key_tail(this, KeyTail::SelectViewCaret, kf);
                }
                let (x, _) = this.get_position_from_line_and_column(line, self.rd(|s| s.column));
                let vl = self.rd(|s| s.visible_lines);
                let nl = if lc.wrapping_sub(i64::from(vl).cast_unsigned()) <= u64::from(line) {
                    (lc.trunc::<u32>()).wrapping_sub(1)
                } else {
                    (vl.cast_unsigned()).wrapping_add(line)
                };
                self.upd(|s| s.line = nl);
                if self.rd(|s| s.remembered_x) == -1 {
                    self.upd(|s| s.remembered_x = x);
                }
                let col = this.get_column_from_position(nl, x);
                self.upd(|s| s.column = col);
                let (_, idx) = this.get_index_from_line_and_column(nl, col);
                self.upd(|s| s.index = idx);
                self.move_insertion_position_to_before_return_if_necessary();
                self.key_tail(this, KeyTail::SelectViewCaret, kf)
            }
            // Page Up (multi-line editable only).
            vk::PRIOR => {
                if !multi {
                    return true;
                }
                let line = self.rd(|s| s.line);
                if line == 0 {
                    return self.boundary(this, kf);
                }
                let (x, _) = this.get_position_from_line_and_column(line, self.rd(|s| s.column));
                let vl = self.rd(|s| s.visible_lines).cast_unsigned();
                let nl = line.saturating_sub(vl);
                self.upd(|s| s.line = nl);
                if self.rd(|s| s.remembered_x) == -1 {
                    self.upd(|s| s.remembered_x = x);
                }
                let col = this.get_column_from_position(nl, x);
                self.upd(|s| s.column = col);
                let (_, idx) = this.get_index_from_line_and_column(nl, col);
                self.upd(|s| s.index = idx);
                self.move_insertion_position_to_before_return_if_necessary();
                self.key_tail(this, KeyTail::SelectView, kf)
            }
            // Up / Down: single-line or read-only edits send KEY (38 / 40)
            // with NOTIFY_ON_CHANGE; multi-line edits move a line at the
            // remembered x.
            vk::UP | vk::DOWN => {
                if !multi {
                    if flags & flag::NOTIFY_ON_CHANGE != 0 {
                        util::notify(this, notify::KEY, u64::from(key), 0);
                    }
                    return true;
                }
                let line = self.rd(|s| s.line);
                let at_end = if key == vk::UP {
                    line == 0
                } else {
                    (self.line_count() as u64).wrapping_sub(1) <= u64::from(line)
                };
                if at_end {
                    return self.boundary(this, kf);
                }
                let (x, _) = this.get_position_from_line_and_column(line, self.rd(|s| s.column));
                let nl = if key == vk::UP { line.wrapping_sub(1) } else { line.wrapping_add(1) };
                self.upd(|s| s.line = nl);
                let xx = if self.rd(|s| s.remembered_x) == -1 {
                    self.upd(|s| s.remembered_x = x);
                    x
                } else {
                    self.rd(|s| s.remembered_x)
                };
                let col = this.get_column_from_position(nl, xx);
                self.upd(|s| s.column = col);
                let (_, idx) = this.get_index_from_line_and_column(nl, col);
                self.upd(|s| s.index = idx);
                self.move_insertion_position_to_before_return_if_necessary();
                self.key_tail(this, KeyTail::SelectView, kf)
            }
            // Home: the line start (Ctrl: the text start).
            vk::HOME => {
                if !editable {
                    return true;
                }
                if self.rd(|s| s.column) == 0 && no_sel() {
                    return self.key_tail(this, KeyTail::ResetColumn, kf);
                }
                if ctrl {
                    self.upd(|s| s.index = 0);
                    let (l, c) = this.get_line_and_column_from_index(0);
                    self.upd(|s| s.line = l);
                    self.upd(|s| s.column = c);
                } else if self.rd(|s| s.column) != 0 {
                    self.upd(|s| s.column = 0);
                    let (_, idx) = this.get_index_from_line_and_column(self.rd(|s| s.line), 0);
                    self.upd(|s| s.index = idx);
                }
                self.key_tail(this, KeyTail::Horizontal, kf)
            }
            // End: the line end (Ctrl: the text end).
            vk::END => {
                if !editable {
                    return true;
                }
                let n = this.get_character_count_of_line(self.rd(|s| s.line));
                if self.rd(|s| s.column) == n && no_sel() {
                    return self.key_tail(this, KeyTail::ResetColumn, kf);
                }
                if ctrl {
                    let len = self.text_len();
                    self.upd(|s| s.index = len);
                    let (l, c) = this.get_line_and_column_from_index(len);
                    self.upd(|s| s.line = l);
                    self.upd(|s| s.column = c);
                } else if self.rd(|s| s.column) != n {
                    self.upd(|s| s.column = n);
                    let (_, idx) = this.get_index_from_line_and_column(self.rd(|s| s.line), n);
                    self.upd(|s| s.index = idx);
                    self.move_insertion_position_to_before_return_if_necessary();
                }
                self.key_tail(this, KeyTail::Horizontal, kf)
            }
            // Left: one composed character (Ctrl: a word; Alt: the line
            // start).
            vk::LEFT => {
                if !editable {
                    return true;
                }
                if self.rd(|s| s.index) == 0 {
                    if no_sel() {
                        this.play_sound(sound::BOUNDARY);
                        return self.key_tail(this, KeyTail::ResetColumn, kf);
                    }
                    return self.key_tail(this, KeyTail::Horizontal, kf);
                }
                if kf & key_flags::ALT == 0 {
                    if ctrl {
                        this.increment_insertion_position_by_word(-1);
                    } else {
                        this.increment_insertion_position_by_composed_character(-1);
                    }
                } else if self.rd(|s| s.column) != 0 {
                    self.upd(|s| s.column = 0);
                    let (_, idx) = this.get_index_from_line_and_column(self.rd(|s| s.line), 0);
                    self.upd(|s| s.index = idx);
                }
                self.key_tail(this, KeyTail::Horizontal, kf)
            }
            // Right: one composed character (Ctrl: a word); Alt goes to the
            // line end first and then still steps once.
            vk::RIGHT => {
                if !editable {
                    return true;
                }
                if (u64::from(self.text_len())) <= u64::from(self.rd(|s| s.index)) {
                    if no_sel() {
                        this.play_sound(sound::BOUNDARY);
                        return self.key_tail(this, KeyTail::ResetColumn, kf);
                    }
                    return self.key_tail(this, KeyTail::Horizontal, kf);
                }
                if kf & key_flags::ALT != 0 {
                    let n = this.get_character_count_of_line(self.rd(|s| s.line));
                    if self.rd(|s| s.column) != n {
                        self.upd(|s| s.column = n);
                        let (_, idx) = this.get_index_from_line_and_column(self.rd(|s| s.line), n);
                        self.upd(|s| s.index = idx);
                        self.move_insertion_position_to_before_return_if_necessary();
                    }
                }
                if ctrl {
                    this.increment_insertion_position_by_word(1);
                } else {
                    this.increment_insertion_position_by_composed_character(1);
                }
                self.key_tail(this, KeyTail::Horizontal, kf)
            }
            // Insert: toggles OVERWRITE (written directly) when EDITABLE and
            // ALLOW_INSERT.
            vk::INSERT => {
                if flags & flag::EDITABLE != 0 && flags & flag::ALLOW_INSERT != 0 {
                    {
                        let v = flags ^ flag::OVERWRITE;
                        self.upd(|s| s.flags = v);
                    };
                }
                true
            }
            // Delete: the selection, or the composed character after the
            // caret (PlaySound(1) at the end); an undo record.
            vk::DELETE => {
                if !editable {
                    return true;
                }
                if no_sel() {
                    let i = self.rd(|s| s.index);
                    if (u64::from(self.text_len())) <= u64::from(i) {
                        this.play_sound(sound::EDIT_FAILED);
                        return self.key_tail(this, KeyTail::Edited, kf);
                    }
                    let pos = self.pos();
                    let mut removed = Vec::new();
                    if this.remove_char(i, false, Some(&mut removed)) {
                        self.add_undo_record_for_text_text_deletion(pos, pos.index, &removed);
                    } else {
                        this.play_sound(sound::EDIT_FAILED);
                    }
                    self.key_tail(this, KeyTail::Edited, kf)
                } else {
                    self.delete_selection(this, kf)
                }
            }
            // Backspace: the selection, or the character before the caret
            // (PlaySound(1) at the start); an undo record.
            vk::BACK => {
                if !editable {
                    return true;
                }
                if no_sel() {
                    let i = self.rd(|s| s.index);
                    if i == 0 {
                        this.play_sound(sound::EDIT_FAILED);
                        return self.key_tail(this, KeyTail::Edited, kf);
                    }
                    let pos = self.pos();
                    let prev = {
                        let t = self.text.borrow();
                        string_helpers::get_previous_char_length(&t, i as usize, i, self.rd(|s| s.code_page))
                    };
                    let mut removed = Vec::new();
                    if this.remove_char(i.wrapping_sub(prev), true, Some(&mut removed)) {
                        self.add_undo_record_for_text_text_deletion(pos, pos.index.wrapping_sub(prev), &removed);
                    } else {
                        this.play_sound(sound::EDIT_FAILED);
                    }
                    self.key_tail(this, KeyTail::Edited, kf)
                } else {
                    self.delete_selection(this, kf)
                }
            }
            _ => true,
        }
    }

    /// `PageUp` / Up / Down at the first or last line: PlaySound(2) without a
    /// selection, else the selection tail.
    fn boundary(&self, this: &dyn WinTextEditInterface, kf: u32) -> bool {
        if self.rd(|s| s.sel_start) == self.rd(|s| s.sel_end) {
            this.play_sound(sound::BOUNDARY);
            return true;
        }
        self.key_tail(this, KeyTail::SelectView, kf)
    }

    /// Delete / Backspace with a selection: `RemoveText` of the ordered
    /// range (through the vtable), an undo record (PlaySound(1) when nothing
    /// was removed), SetInsertionIndex(start).
    fn delete_selection(&self, this: &dyn WinTextEditInterface, kf: u32) -> bool {
        let (a, b) = (self.rd(|s| s.sel_start), self.rd(|s| s.sel_end));
        let lo = a.min(b);
        let hi = a.max(b);
        let pos = self.pos();
        let mut removed = Vec::new();
        let n = this.remove_text(lo, hi.wrapping_sub(lo), Some(&mut removed));
        if n != 0 {
            let r = &removed[..(n as usize).min(removed.len())];
            self.add_undo_record_for_text_text_deletion(pos, lo, r);
        } else {
            this.play_sound(sound::EDIT_FAILED);
        }
        this.set_insertion_index(lo);
        self.key_tail(this, KeyTail::Edited, kf)
    }

    /// Escape sends a key-up notification (message 6) with key code 27, the key flags, and 0;
    /// everything else returns true.
    pub fn on_key_up(&self, this: &dyn WinTextEditInterface, key: u32, kf: u32) -> bool {
        if key != vk::ESCAPE {
            return true;
        }
        match this.win().notification_target() {
            Some(t) => this.send_msg5(&t, crate::message::msg::KEY_UP, u64::from(vk::ESCAPE), u64::from(kf), 0),
            None => false,
        }
    }

    /// A read-only edit only notifies [`notify::MOUSE_DOWN_L`] with x, y. Otherwise a second click
    /// within the double-click time selects the word; the edit captures the mouse and moves the
    /// caret under the cursor (extending the selection with Shift).
    pub fn on_mouse_down_l(&self, this: &dyn WinTextEditInterface, x: i32, y: i32, mflags: u32) -> bool {
        if self.rd(|s| s.flags) & flag::EDITABLE == 0 {
            util::notify(this, notify::MOUSE_DOWN_L, u64::from(x.cast_unsigned()), u64::from(y.cast_unsigned()));
            return true;
        }
        let double = if self.click_timer.is_timer_running()
            && self.click_timer.get_elapsed_time() < self.rd(|s| s.double_click_ms)
        {
            self.click_timer.reset();
            true
        } else {
            self.click_timer.restart();
            false
        };
        util::set_capture(this);
        let (l, c) = this.get_line_and_column_from_position(x, y);
        this.set_insertion_line_and_column(l, c);
        self.move_insertion_position_to_before_return_if_necessary();
        let i = self.rd(|s| s.index);
        self.upd(|s| s.sel_end = i);
        if mflags & key_flags::SHIFT == 0 {
            self.upd(|s| s.sel_start = i);
        }
        if double {
            self.select_current_word(this);
        }
        this.invalidate_self_and_parents();
        self.upd(|s| s.remembered_x = -1);
        true
    }

    /// Ends a drag (releases the capture, stops the scroll timer).
    pub fn on_mouse_up_l(&self, this: &dyn WinTextEditInterface, _x: i32, _y: i32, _mflags: u32) -> bool {
        if self.rd(|s| s.flags) & flag::EDITABLE != 0 && util::am_capturing(this) {
            util::release_capture(this);
            if self.scroll_timer.is_running() {
                self.scroll_timer.stop();
            }
        }
        true
    }

    /// A read-only edit notifies [`notify::MOUSE_DOWN_R`] with x, y.
    pub fn on_mouse_down_r(&self, this: &dyn WinTextEditInterface, x: i32, y: i32, _mflags: u32) -> bool {
        if self.rd(|s| s.flags) & flag::EDITABLE == 0 {
            util::notify(this, notify::MOUSE_DOWN_R, u64::from(x.cast_unsigned()), u64::from(y.cast_unsigned()));
        }
        true
    }

    /// While dragging, the scroll timer runs (100 ms) and the selection end follows the cursor;
    /// otherwise the scroll timer stops.
    pub fn on_mouse_move(&self, this: &dyn WinTextEditInterface, x: i32, y: i32, _mflags: u32) -> bool {
        if self.rd(|s| s.flags) & flag::EDITABLE == 0 {
            return true;
        }
        if !util::am_capturing(this) {
            if self.scroll_timer.is_running() {
                self.scroll_timer.stop();
            }
            return true;
        }
        if !self.scroll_timer.is_running() {
            self.scroll_timer.start_periodic(SCROLL_TIMER_PERIOD, None);
        }
        let (l, c) = this.get_line_and_column_from_position(x, y);
        this.set_insertion_line_and_column(l, c);
        self.move_insertion_position_to_before_return_if_necessary();
        let i = self.rd(|s| s.index);
        if self.rd(|s| s.sel_end) != i {
            self.upd(|s| s.sel_end = i);
            this.invalidate_self_and_parents();
        }
        true
    }

    /// One `ScrollLineUp` per 100 of positive delta, one `ScrollLineDown` per 100 of negative
    /// delta (not while capturing).
    pub fn on_mouse_wheel(&self, this: &dyn WinTextEditInterface, _x: i32, _y: i32, _mflags: u32, delta: i32) -> bool {
        if util::am_capturing(this) {
            return true;
        }
        if delta > 0 {
            if (delta.cast_unsigned()) < 100 {
                return true;
            }
            let n = delta.cast_unsigned() / 100;
            for _ in 0..n {
                this.scroll_line_up();
            }
        } else if delta < 0 {
            if delta > -100 {
                return true;
            }
            let n = delta / -100;
            for _ in 0..n {
                this.scroll_line_down();
            }
        }
        true
    }

    /// Repaints, sends [`notify::SET_FOCUS`] with `NOTIFY_ON_SET_FOCUS`, then defers to the base window's set-focus handler.
    pub fn on_set_focus(&self, this: &dyn WinTextEditInterface, old: Option<&WinRef>) -> bool {
        this.invalidate_self_and_parents();
        if self.rd(|s| s.flags) & flag::NOTIFY_ON_SET_FOCUS != 0 {
            util::notify(this, notify::SET_FOCUS, 0, 0);
        }
        base::on_set_focus(this.as_win(), old)
    }

    /// Repaints, sends [`notify::KILL_FOCUS`] with `NOTIFY_ON_LOST_FOCUS`, then defers to the base window's kill-focus handler, which returns false.
    pub fn on_kill_focus(&self, this: &dyn WinTextEditInterface, _new: Option<&WinRef>) -> bool {
        this.invalidate_self_and_parents();
        if self.rd(|s| s.flags) & flag::NOTIFY_ON_LOST_FOCUS != 0 {
            util::notify(this, notify::KILL_FOCUS, 0, 0);
        }
        false
    }
}
