//! WinTextEdit geometry: the line table (`CalculateAllLineLengths`,
//! `AdjustLinePositionArray`, `AddFirstLineLength`), the visible area
//! (CalculateVisibleWidth/Height, `RecalculateAll`, `SetArea`,
//! `ResizeWindowForExactLineHeights`, the gutters), position conversions
//! (`GetLineAndColumnFromPosition` and friends), scrolling (Scroll*,
//! `PutInsertionPositionInView`, `GetHorizontalScrollPixels`,
//! `GetHorizontalLineMetrics`) and the scrollbars (`SetScrollBarSizes`,
//! `SetScrollBarValues`, `AddScrollBar`, `RemoveScrollBar`,
//! `TestForPossibleScrollBarAdditionOrRemoval`, the scroll images).
//!
//! Integer widths follow the binary: indices, columns and the visible
//! width are `unsigned int`, the first visible line, the remembered x and
//! the two horizontal scroll fields are `int`; comparisons use the
//! signedness of the instruction that makes them (noted where it matters).

use std::rc::Rc;

use framework::math::Rect;

use super::string_helpers;
use super::util;
use super::*;
use framework::cast::*;

/// `IntRect` validity as `AddScrollBar` / `SetScrollBarImage`* test it
/// (`right > left && bottom > top`).
fn rect_is_valid(r: &Rect) -> bool {
    r.right > r.left && r.bottom > r.top
}

/// The WinScrollbarInterface of a scrollbar window the edit keeps.
fn bar_ops(bar: &WinRef) -> Option<&dyn WinScrollbarOps> {
    query_scrollbar(bar.as_win())
}

impl WinTextEditData {
    // -----------------------------------------------------------------
    // Visible area
    // -----------------------------------------------------------------

    /// `CalculateVisibleWidth`: `GetW() - (vscroll->AsWin()->GetW() +
    /// 2 * gutterX)`, 0 when that borrows (`cmovb`).
    pub fn calculate_visible_width(&self, this: &dyn WinTextEditInterface) -> u32 {
        let vs = self.v_scrollbar.borrow().clone();
        let bar = vs.map_or(0, |s| s.get_w()).cast_unsigned();
        let need = bar.wrapping_add(self.rd(|s| s.text_gutter_x).wrapping_mul(2));
        let w = this.get_w().cast_unsigned();
        w.saturating_sub(need)
    }

    /// `CalculateVisibleHeight`: `GetH() - (hscroll->AsWin()->GetH() +
    /// 2 * gutterY)`, 0 when that borrows.
    pub fn calculate_visible_height(&self, this: &dyn WinTextEditInterface) -> u32 {
        let hs = self.h_scrollbar.borrow().clone();
        let bar = hs.map_or(0, |s| s.get_h()).cast_unsigned();
        let need = bar.wrapping_add(self.rd(|s| s.text_gutter_y).wrapping_mul(2));
        let h = this.get_h().cast_unsigned();
        h.saturating_sub(need)
    }

    /// Only runs once the window is initialised. Derives the line height from the font (16 when there is no font), the visible height, the visible line count and the visible width, then rebuilds the line table, the scrollbar ranges and the insertion position.
    /// Clamps the first visible line to the line count, then runs `TestForPossibleScrollBarAdditionOrRemoval` behind a one-time guard flag.
    pub fn recalculate_all(&self, this: &dyn WinTextEditInterface) {
        if !util::is_initialized(this) {
            return;
        }
        let lh = match self.font_ref() {
            Some(f) => f.get_line_height().cast_unsigned(),
            None => NO_FONT_LINE_HEIGHT,
        };
        self.upd(|s| s.line_height = lh);
        let vh = self.calculate_visible_height(this);
        self.upd(|s| s.visible_height = vh);
        // `divl`: a font whose line height is 0 traps in the original; the
        // quotient reads 0 here.
        let q = vh.checked_div(lh).unwrap_or(0);
        let vl = if (vh.cast_signed()) > 0 && lh > vh { 1 } else { q };
        {
            let v = vl.cast_signed();
            self.upd(|s| s.visible_lines = v);
        };
        {
            let v = self.calculate_visible_width(this);
            self.upd(|s| s.visible_width = v);
        };
        self.calculate_all_line_lengths(this, 0);
        self.set_scroll_bar_values(this, true);
        self.fix_insertion_position_if_broken(this);
        let n = self.line_count() as u64;
        if n == 0 {
            self.upd(|s| s.first_visible_line = 0);
        } else if n <= i64::from(self.rd(|s| s.first_visible_line)).cast_unsigned() {
            {
                let v = (n.trunc::<u32>()).wrapping_sub(1).cast_signed();
                self.upd(|s| s.first_visible_line = v);
            };
        }
        let nested = RECALCULATE_NESTING.try_with(std::cell::Cell::get).unwrap_or(0);
        if nested > 0 {
            return;
        }
        let _ = RECALCULATE_NESTING.try_with(|c| c.set(nested + 1));
        self.test_for_possible_scroll_bar_addition_or_removal(this);
        let _ = RECALCULATE_NESTING.try_with(|c| c.set(c.get() - 1));
    }

    /// Sets the area: updates the visible width, recalculates the layout, resizes and resets the scrollbars, and invalidates this control and its parents.
    pub fn set_area(&self, this: &dyn WinTextEditInterface, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(this.as_win(), l, t, r, b);
        {
            let v = self.calculate_visible_width(this);
            self.upd(|s| s.visible_width = v);
        };
        self.recalculate_all(this);
        self.set_scroll_bar_sizes(this);
        self.set_scroll_bar_values(this, true);
        this.invalidate_self_and_parents();
    }

    /// `GetTextArea`: `(gutterX, gutterY, visibleWidth + gutterX,
    /// visibleHeight + gutterY)`.
    pub fn get_text_area(&self) -> Rect {
        let gx = self.rd(|s| s.text_gutter_x);
        let gy = self.rd(|s| s.text_gutter_y);
        Rect::new(
            gx.cast_signed(),
            gy.cast_signed(),
            self.rd(|s| s.visible_width).wrapping_add(gx).cast_signed(),
            self.rd(|s| s.visible_height).wrapping_add(gy).cast_signed(),
        )
    }

    /// `SetTextGutterX`: when it changes, the visible width and (once
    /// initialised) `RecalculateAll` and `InvalidateSelfAndParents`.
    pub fn set_text_gutter_x(&self, this: &dyn WinTextEditInterface, v: u32) {
        if self.rd(|s| s.text_gutter_x) == v {
            return;
        }
        self.upd(|s| s.text_gutter_x = v);
        {
            let v = self.calculate_visible_width(this);
            self.upd(|s| s.visible_width = v);
        };
        if util::is_initialized(this) {
            self.recalculate_all(this);
            this.invalidate_self_and_parents();
        }
    }

    /// `SetTextGutterY`: when it changes, `InvalidateSelfAndParents` once
    /// initialised (no recalculation, as in the original).
    pub fn set_text_gutter_y(&self, this: &dyn WinTextEditInterface, v: u32) {
        if self.rd(|s| s.text_gutter_y) == v {
            return;
        }
        self.upd(|s| s.text_gutter_y = v);
        if util::is_initialized(this) {
            this.invalidate_self_and_parents();
        }
    }

    /// `ResizeWindowForExactLineHeights`: the height becomes a whole number
    /// of lines (at least one) plus the two vertical gutters; then
    /// `SetScrollBarSizes`, SetScrollBarValues(true), `InvalidateSelfAndParents`.
    pub fn resize_window_for_exact_line_heights(&self, this: &dyn WinTextEditInterface) -> bool {
        let lh = self.rd(|s| s.line_height);
        let gy2 = self.rd(|s| s.text_gutter_y).wrapping_mul(2);
        let avail = (this.get_h().cast_unsigned()).wrapping_sub(gy2);
        // A line height of 0 would trap on division, so the quotient is checked: it is kept only when it is positive as a signed int, otherwise it falls back to 1.
        let q = avail.checked_div(lh).unwrap_or(0);
        let k = if (q.cast_signed()) > 0 { q } else { 1 };
        let h = k.wrapping_mul(lh);
        if h != avail {
            this.set_h(h.wrapping_add(gy2).cast_signed());
        }
        self.set_scroll_bar_sizes(this);
        self.set_scroll_bar_values(this, true);
        this.invalidate_self_and_parents();
        true
    }

    // -----------------------------------------------------------------
    // Line table
    // -----------------------------------------------------------------

    /// `AddFirstLineLength`: a 0 entry when the table is empty.
    pub(super) fn add_first_line_length(&self) {
        let mut l = self.lines.borrow_mut();
        if l.is_empty() {
            l.push(0);
        }
    }

    /// AdjustLinePositionArray(length, count): line `count - 1` starts
    /// `length` bytes after line `count - 2`; the table grows to `count`
    /// entries (all with that value) when shorter. `count < 2` writes
    /// `lines[0] = 0`.
    pub(super) fn adjust_line_position_array(&self, length: u32, count: u32) {
        let mut l = self.lines.borrow_mut();
        if (l.len() as u64) < u64::from(count) {
            let prev = l.get(count.wrapping_sub(2) as usize).copied().unwrap_or(0);
            l.resize(count as usize, length.wrapping_add(prev));
        } else if count >= 2 {
            let prev = l[(count - 2) as usize];
            l[(count - 1) as usize] = length.wrapping_add(prev);
        } else if let Some(first) = l.first_mut() {
            *first = 0;
        }
    }

    /// CalculateAllLineLengths(startLine): rebuilds the line starts from
    /// `startLine` on (0 when past the table + 1). Nothing without a font.
    /// Empty text empties the table and zeroes the line, column and index
    /// (not the selection). Each line runs to the end of the text when the
    /// visible width is 0 or in single-line mode; with word wrap it takes
    /// `font->CalculateWordsToFitInWidth(p, end - p, visibleWidth, null,
    /// 2)` bytes; otherwise up to and including the next '\n'. A text that
    /// ends with '\n' gets an empty last line.
    pub fn calculate_all_line_lengths(&self, this: &dyn WinTextEditInterface, start_line: u32) {
        let _ = this;
        let Some(font) = self.font_ref() else { return };
        let count = self.line_count() as u64;
        let mut line = if count + 1 >= u64::from(start_line) { start_line } else { 0 };
        let text = self.text();
        let end = text.len();
        if end == 0 {
            self.lines.borrow_mut().clear();
            self.upd(|s| s.index = 0);
            self.upd(|s| s.line = 0);
            self.upd(|s| s.column = 0);
            return;
        }
        let mut p: usize = if line == 0 {
            if self.lines.borrow().is_empty() {
                self.add_first_line_length();
            }
            0
        } else {
            self.line_start(line) as usize
        };
        line = line.wrapping_add(1);
        if p < end {
            let mut n: u32;
            loop {
                let width = self.rd(|s| s.visible_width);
                let flags = self.rd(|s| s.flags);
                if width == 0 || flags & flag::SINGLE_LINE != 0 {
                    n = (end - p).trunc::<u32>();
                } else if flags & flag::WRAPPED != 0 {
                    let mut unused = 0u32;
                    n = font.calculate_words_to_fit_in_width(&text[p..end], width, &mut unused, 2);
                } else {
                    let nl = text[p..end].iter().position(|&c| c == b'\n');
                    n = match nl {
                        Some(i) => (i + 1).trunc::<u32>(),
                        None => (end - p).trunc::<u32>(),
                    };
                }
                p += n as usize;
                if p >= end {
                    break;
                }
                line = line.wrapping_add(1);
                self.adjust_line_position_array(n, line);
            }
            if text[p - 1] == b'\n' {
                line = line.wrapping_add(1);
                self.adjust_line_position_array(n, line);
            }
        }
        let mut l = self.lines.borrow_mut();
        if l.len() != line as usize {
            l.resize(line as usize, 0);
        }
    }

    /// `FixInsertionPositionIfBroken`: everything 0 for an empty text; else
    /// the index clamped to the length (line and column recomputed through
    /// the vtable) and the selection end clamped (the anchor is not).
    pub fn fix_insertion_position_if_broken(&self, this: &dyn WinTextEditInterface) {
        let len = self.text_len();
        if len == 0 {
            self.set_pos(InsertionPosition::default());
            return;
        }
        if self.rd(|s| s.index) > len {
            self.upd(|s| s.index = len);
        }
        let (line, col) = this.get_line_and_column_from_index(self.rd(|s| s.index));
        self.upd(|s| s.line = line);
        self.upd(|s| s.column = col);
        if self.rd(|s| s.sel_end) > self.text_len() {
            {
                let v = self.text_len();
                self.upd(|s| s.sel_end = v);
            };
        }
    }

    /// GetPixelWidthOfLongestLine(allLines): the widest of the lines (all,
    /// or the visible ones), `font->GetStringWidth(lineStart,
    /// GetCharacterCountOfLine(i))` compared unsigned.
    pub fn get_pixel_width_of_longest_line(&self, this: &dyn WinTextEditInterface, all: bool) -> i32 {
        let (first, last) = if all {
            (0u32, self.line_count().trunc::<u32>())
        } else {
            let f = self.rd(|s| s.first_visible_line).cast_unsigned();
            (f, f.wrapping_add(self.rd(|s| s.visible_lines).cast_unsigned()))
        };
        let mut best: u32 = 0;
        if first >= last {
            return 0;
        }
        let font = self.font_ref();
        let text = self.text();
        let mut i = first;
        while i != last {
            let start = self.line_start(i) as usize;
            let n = this.get_character_count_of_line(i);
            let w = string_width(font.as_ref(), &text, start, n).cast_unsigned();
            if w > best {
                best = w;
            }
            i = i.wrapping_add(1);
        }
        best.cast_signed()
    }

    // -----------------------------------------------------------------
    // Positions
    // -----------------------------------------------------------------

    /// GetCharacterCountOfLine(line): bytes from the line start to the next
    /// line start (to the end of the text for the last line); 0 for an
    /// empty text.
    pub fn get_character_count_of_line(&self, line: u32) -> u32 {
        let len = self.text_len();
        if len == 0 {
            return 0;
        }
        let last = (self.line_count().trunc::<u32>()).wrapping_sub(1);
        if last > line {
            self.line_start(line.wrapping_add(1)).wrapping_sub(self.line_start(line))
        } else {
            len.wrapping_sub(self.line_start(last))
        }
    }

    /// GetLineAndColumnFromIndex(index): (0, 0) without lines, for index 0
    /// or an empty text; the line whose range holds the index; past the
    /// last line start, the last line (column 0 right after a '\n').
    pub fn get_line_and_column_from_index(&self, index: u32) -> (u32, u32) {
        let lc = self.line_count().trunc::<u32>();
        let len = self.text_len();
        if lc == 0 || index == 0 || len == 0 {
            return (0, 0);
        }
        let last = lc - 1;
        let lines = self.lines();
        let mut i: u32 = 0;
        while i < last {
            // `lines[i] > index` never happens (lines[0] is 0 and the walk
            // stops at the first line past the index); the original would
            // spin there.
            if lines[i as usize] <= index {
                if lines[(i + 1) as usize] > index {
                    return (i, index - lines[i as usize]);
                }
                i += 1;
            } else {
                break;
            }
        }
        let text = self.text.borrow();
        let prev = text.get((index - 1) as usize).copied().unwrap_or(0);
        if prev == b'\n' { (last, 0) } else { (last, index.wrapping_sub(lines[last as usize])) }
    }

    /// GetIndexFromLineAndColumn(line, column): false with index 0 without
    /// lines or text; the line clamped to the last one; false with the
    /// index set to the length when `lineStart + column` is past the end.
    pub fn get_index_from_line_and_column(&self, line: u32, column: u32) -> (bool, u32) {
        let lc = self.line_count().trunc::<u32>();
        let len = self.text_len();
        if lc == 0 || len == 0 {
            return (false, 0);
        }
        let l = if lc <= line { lc - 1 } else { line };
        let idx = self.line_start(l).wrapping_add(column);
        if len >= idx { (true, idx) } else { (false, len) }
    }

    /// GetPositionFromLineAndColumn(line, column): the window coordinates
    /// of a position (`(gutterX - hsp, gutterY)` without lines); the line is
    /// clamped to the last one, the column to the end of the text.
    pub fn get_position_from_line_and_column(&self, line: u32, column: u32) -> (i32, i32) {
        let lc = self.line_count().trunc::<u32>();
        let gx = self.rd(|s| s.text_gutter_x).cast_signed();
        let gy = self.rd(|s| s.text_gutter_y).cast_signed();
        let (x, y) = if lc == 0 {
            (gx, gy)
        } else {
            let l = if lc > line { line } else { lc - 1 };
            let ls = self.line_start(l);
            let len = self.text_len();
            let mut col = column;
            if u64::from(len) <= u64::from(ls.wrapping_add(col)) {
                col = len.wrapping_sub(ls);
            }
            let font = self.font_ref();
            let w = {
                let text = self.text.borrow();
                string_width(font.as_ref(), &text, ls as usize, col)
            };
            let y = (l.wrapping_sub(self.rd(|s| s.first_visible_line).cast_unsigned()).cast_signed())
                .wrapping_mul(self.rd(|s| s.line_height).cast_signed())
                .wrapping_add(gy);
            (w.wrapping_add(gx), y)
        };
        (x.wrapping_sub(self.get_horizontal_scroll_pixels()), y)
    }

    /// GetColumnFromPosition(line, x): the first column whose following
    /// character's right edge reaches `x` (in text coordinates: `x -
    /// gutterX + hsp`); 0 left of the text or without lines; the line's
    /// character count past its end.
    pub fn get_column_from_position(&self, this: &dyn WinTextEditInterface, line: u32, x: i32) -> u32 {
        let target = x
            .wrapping_sub(self.rd(|s| s.text_gutter_x).cast_signed())
            .wrapping_add(self.get_horizontal_scroll_pixels());
        if target <= 0 || self.line_count() == 0 {
            return 0;
        }
        let n = this.get_character_count_of_line(line);
        let text = self.text();
        let ls = self.line_start(line) as usize;
        let cp = self.rd(|s| s.code_page);
        let font = self.font_ref();
        let mut col: u32 = 0;
        if col >= n {
            return n;
        }
        loop {
            let at = ls.wrapping_add(col as usize);
            let rest = (text.len().trunc::<u32>()).wrapping_sub(at.trunc::<u32>());
            let clen = string_helpers::get_char_length(text.get(at..).unwrap_or(&[]), rest, cp);
            let w = string_width(font.as_ref(), &text, ls, col.wrapping_add(clen));
            if target <= w {
                return col;
            }
            col = col.wrapping_add(clen);
            if col >= n {
                return n;
            }
        }
    }

    /// GetLineAndColumnFromPosition(x, y): the line under `y` (clamped to
    /// the last one) and the column nearest to `x` (a character is taken
    /// when `x` is past its middle). Password mode measures the password
    /// string (resized to the glyph count first) in code page 0 and maps
    /// the column back with `LengthFromGlyphCount`.
    pub fn get_line_and_column_from_position(&self, this: &dyn WinTextEditInterface, x: i32, y: i32) -> (u32, u32) {
        let mut cp = self.rd(|s| s.code_page);
        let password = self.rd(|s| s.flags) & flag::PASSWORD_MODE != 0;
        let s: Vec<u8> = if password {
            self.update_password_text();
            cp = 0;
            self.password_text()
        } else {
            self.text()
        };
        let (mut x, mut y) = (x, y);
        if y < 0 {
            y = 0;
            x = 0;
        }
        if x < 0 {
            x = 0;
        }
        let gx = self.rd(|s| s.text_gutter_x).cast_signed();
        let hsp = self.get_horizontal_scroll_pixels();
        // `divl`: a line height of 0 traps in the original.
        let lh = self.rd(|s| s.line_height);
        let mut line = (y.cast_unsigned())
            .checked_div(lh)
            .unwrap_or(0)
            .wrapping_add(self.rd(|s| s.first_visible_line).cast_unsigned());
        let count = self.line_count() as u64;
        if count <= u64::from(line) {
            line = (count.trunc::<u32>()).wrapping_sub(1);
        }
        if s.is_empty() {
            return (0, 0);
        }
        let ls = self.line_start(line) as usize;
        let n = this.get_character_count_of_line(line);
        if n == 0 {
            return (line, 0);
        }
        let target = x.wrapping_sub(gx).wrapping_add(hsp);
        let font = self.font_ref();
        let mut col: u32 = 0;
        let mut prev_w: i32 = 0;
        loop {
            let at = ls.wrapping_add(col as usize);
            let rest = (s.len().trunc::<u32>()).wrapping_sub(self.line_start(line).wrapping_add(col));
            let clen = string_helpers::get_char_length(s.get(at..).unwrap_or(&[]), rest, cp);
            col = col.wrapping_add(clen);
            let w = string_width(font.as_ref(), &s, ls, col);
            let over = w.wrapping_sub(target);
            // Signed comparison: true when `w` is greater than `target`.
            if w > target {
                if target.wrapping_sub(prev_w) <= over {
                    col = col.wrapping_sub(clen);
                }
                if password {
                    let text = self.text();
                    col = string_helpers::length_from_glyph_count(&text, col, self.rd(|s| s.code_page));
                }
                return (line, col);
            }
            prev_w = w;
            if col >= n {
                return (line, n);
            }
        }
    }

    /// GetIndexFromPosition(x, y): `lines[line] + column` of
    /// `GetLineAndColumnFromPosition` (through the vtable); 0 for an empty
    /// text.
    pub fn get_index_from_position(&self, this: &dyn WinTextEditInterface, x: i32, y: i32) -> u32 {
        if self.text_len() == 0 {
            return 0;
        }
        let (line, col) = this.get_line_and_column_from_position(x, y);
        self.line_start(line).wrapping_add(col)
    }

    /// The password string resized to the glyph count of the text, filled
    /// with the password character (`Paint` and
    /// `GetLineAndColumnFromPosition` do this before using it).
    pub(super) fn update_password_text(&self) {
        let g = {
            let text = self.text.borrow();
            string_helpers::get_glyph_count_from_string(&text, text.len().trunc::<u32>(), self.rd(|s| s.code_page))
        };
        let mut p = self.password_text.borrow_mut();
        if p.len() != g as usize {
            p.resize(g as usize, self.rd(|s| s.password_char));
        }
    }

    // -----------------------------------------------------------------
    // Scrolling
    // -----------------------------------------------------------------

    /// Returns the pixel offset of the view in
    /// multi-line mode; in single-line mode the width of the text before
    /// the first visible character.
    pub fn get_horizontal_scroll_pixels(&self) -> i32 {
        if self.rd(|s| s.flags) & flag::SINGLE_LINE == 0 {
            return self.rd(|s| s.h_scroll_pixels);
        }
        let font = self.font_ref();
        let text = self.text.borrow();
        string_width(font.as_ref(), &text, 0, self.rd(|s| s.first_visible_char).cast_unsigned())
    }

    /// GetHorizontalLineMetrics(line, hsp): the byte range of `line` that
    /// is visible with the view scrolled `hsp` pixels, and the x offset of
    /// its first character relative to the text left edge (`start`, `end`,
    /// `xOffset`). The start is the character whose right edge is the
    /// first past `hsp`; the end is where the drawn width reaches the
    /// visible width.
    pub fn get_horizontal_line_metrics(&self, this: &dyn WinTextEditInterface, line: u32, hsp: u32) -> (u32, u32, i32) {
        let n = this.get_character_count_of_line(line);
        let ls = self.line_start(line);
        let text = self.text();
        let cp = self.rd(|s| s.code_page);
        let font = self.font_ref();
        let base = ls as usize;
        let p = |off: u32| text.get(base.wrapping_add(off as usize)..).unwrap_or(&[]);
        let width = |off: u32, len: u32| string_width(font.as_ref(), &text, base.wrapping_add(off as usize), len);
        let mut prev_w: i32 = 0;
        let mut last_len: u32;
        let mut r14: u32;
        if hsp == 0 {
            last_len = 0;
            r14 = 0;
        } else {
            r14 = string_helpers::get_char_length(p(0), n, cp);
            last_len = r14;
            if n > r14 {
                let mut w: i32 = 0;
                loop {
                    prev_w = w;
                    w = width(0, r14);
                    if w.cast_unsigned() > hsp {
                        break;
                    }
                    last_len = string_helpers::get_char_length(p(r14), n.wrapping_sub(r14), cp);
                    r14 = r14.wrapping_add(last_len);
                    if n <= r14 {
                        break;
                    }
                }
            }
        }
        let start = ls.wrapping_sub(last_len).wrapping_add(r14);
        let xoff = prev_w.wrapping_sub(hsp.cast_signed());
        let end = if start < ls.wrapping_add(n) {
            let off = start.wrapping_sub(ls);
            let limit = (self.rd(|s| s.visible_width).cast_signed()).wrapping_sub(xoff).cast_unsigned();
            let mut e = string_helpers::get_char_length(p(off), n.wrapping_sub(off), cp).wrapping_add(off);
            while n > e {
                let w = width(off, e.wrapping_sub(off));
                if w.cast_unsigned() >= limit {
                    break;
                }
                e = e.wrapping_add(string_helpers::get_char_length(p(e), n.wrapping_sub(e), cp));
            }
            ls.wrapping_add(e)
        } else {
            start
        };
        (start, end, xoff)
    }

    /// `PutInsertionPositionInView`: scrolls the caret line into the visible
    /// lines (unsigned compares), then horizontally: single-line mode moves
    /// the first visible character (back to the caret, or forward one
    /// character at a time until the caret is within three quarters of the
    /// width); multi-line mode with a horizontal scrollbar (or without
    /// wrap) moves the pixel offset by exactly what is needed.
    /// SetScrollBarValues(false) follows whenever something may have moved.
    pub fn put_insertion_position_in_view(&self, this: &dyn WinTextEditInterface) {
        let _ = this;
        let line = self.rd(|s| s.line);
        let fvl = self.rd(|s| s.first_visible_line).cast_unsigned();
        let vl = self.rd(|s| s.visible_lines).cast_unsigned();
        let mut changed = false;
        if line < fvl {
            {
                let v = line.cast_signed();
                self.upd(|s| s.first_visible_line = v);
            };
            changed = true;
        } else if line >= fvl.wrapping_add(vl) {
            {
                let v = line.wrapping_add(1).wrapping_sub(vl).cast_signed();
                self.upd(|s| s.first_visible_line = v);
            };
            changed = true;
        }
        let has_hs = self.h_scrollbar.borrow().is_some();
        let flags = self.rd(|s| s.flags);
        if !has_hs && flags & (flag::SINGLE_LINE | flag::WRAPPED) == flag::WRAPPED {
            if changed {
                self.set_scroll_bar_values(this, false);
            }
            return;
        }
        let font = self.font_ref();
        if flags & flag::SINGLE_LINE != 0 {
            let col = self.rd(|s| s.column);
            if self.rd(|s| s.first_visible_char).cast_unsigned() > col {
                {
                    let v = col.cast_signed();
                    self.upd(|s| s.first_visible_char = v);
                };
                self.set_scroll_bar_values(this, false);
                return;
            }
            let w = {
                let text = self.text.borrow();
                string_width(font.as_ref(), &text, 0, col)
            };
            let vw = self.rd(|s| s.visible_width).cast_signed();
            if w.wrapping_sub(self.get_horizontal_scroll_pixels()) <= vw {
                self.set_scroll_bar_values(this, false);
                return;
            }
            loop {
                let fvc = self.rd(|s| s.first_visible_char);
                let text = self.text();
                if text.len() as u64 <= i64::from(fvc).cast_unsigned() {
                    break;
                }
                let at = fvc.wrap::<usize>();
                let l = string_helpers::get_char_length(
                    &text[at..],
                    (text.len().trunc::<u32>()).wrapping_sub(fvc.cast_unsigned()),
                    self.rd(|s| s.code_page),
                );
                {
                    let v = fvc.wrapping_add(l.cast_signed());
                    self.upd(|s| s.first_visible_char = v);
                };
                let c = w.wrapping_sub(self.get_horizontal_scroll_pixels());
                if c < vw.wrapping_mul(3) / 4 {
                    break;
                }
            }
            self.set_scroll_bar_values(this, false);
            return;
        }
        if !has_hs && flags & flag::WRAPPED != 0 {
            if changed {
                self.set_scroll_bar_values(this, false);
            }
            return;
        }
        let x = {
            let text = self.text.borrow();
            string_width(font.as_ref(), &text, self.line_start(line) as usize, self.rd(|s| s.column))
        };
        let d = x.wrapping_sub(self.get_horizontal_scroll_pixels());
        if d < 0 {
            {
                let v = self.rd(|s| s.h_scroll_pixels).wrapping_add(d);
                self.upd(|s| s.h_scroll_pixels = v);
            };
            self.set_scroll_bar_values(this, false);
            return;
        }
        let vw = self.rd(|s| s.visible_width).cast_signed();
        if d < vw {
            if changed {
                self.set_scroll_bar_values(this, false);
            }
            return;
        }
        {
            let v = self.rd(|s| s.h_scroll_pixels).wrapping_add(d.wrapping_sub(vw));
            self.upd(|s| s.h_scroll_pixels = v);
        };
        self.set_scroll_bar_values(this, false);
    }

    /// The tail every Scroll* function shares: SetScrollBarValues(false),
    /// `InvalidateSelfAndParents`, true.
    fn scrolled(&self, this: &dyn WinTextEditInterface) -> bool {
        self.set_scroll_bar_values(this, false);
        this.invalidate_self_and_parents();
        true
    }

    /// `ScrollLineUp`: false at the top.
    pub fn scroll_line_up(&self, this: &dyn WinTextEditInterface) -> bool {
        let fvl = self.rd(|s| s.first_visible_line);
        if fvl <= 0 {
            return false;
        }
        self.upd(|s| s.first_visible_line = fvl - 1);
        self.scrolled(this)
    }

    /// `ScrollLineDown`: false when the last line is visible
    /// (`lineCount - firstVisible <= visibleLines`, signed).
    pub fn scroll_line_down(&self, this: &dyn WinTextEditInterface) -> bool {
        let fvl = self.rd(|s| s.first_visible_line);
        let lc = self.line_count().trunc::<i32>();
        if lc.wrapping_sub(fvl) <= self.rd(|s| s.visible_lines) {
            return false;
        }
        {
            let v = fvl.wrapping_add(1);
            self.upd(|s| s.first_visible_line = v);
        };
        self.scrolled(this)
    }

    /// `ScrollLeft` (main vtable only): single-line mode steps the first
    /// visible character back one character; multi-line mode (unless
    /// wrapped without a horizontal scrollbar, which returns at once)
    /// moves the pixel offset one line height left while it is positive.
    pub fn scroll_left(&self, this: &dyn WinTextEditInterface) -> bool {
        let flags = self.rd(|s| s.flags);
        if flags & flag::SINGLE_LINE != 0 {
            let fvc = self.rd(|s| s.first_visible_char);
            if fvc > 0 {
                let text = self.text();
                let n = string_helpers::get_previous_char_length(
                    &text,
                    fvc.wrap::<usize>(),
                    fvc.cast_unsigned(),
                    self.rd(|s| s.code_page),
                );
                {
                    let v = fvc.wrapping_sub(n.cast_signed());
                    self.upd(|s| s.first_visible_char = v);
                };
            }
            this.invalidate_self_and_parents();
            return true;
        }
        if flags & flag::WRAPPED != 0 && self.h_scrollbar.borrow().is_none() {
            return true;
        }
        let h = self.rd(|s| s.h_scroll_pixels);
        if h > 0 {
            {
                let v = h.wrapping_sub(self.rd(|s| s.line_height).cast_signed());
                self.upd(|s| s.h_scroll_pixels = v);
            };
        }
        self.scrolled(this)
    }

    /// `ScrollRight` (main vtable only): single-line mode steps the first
    /// visible character forward; multi-line mode adds one line height to
    /// the pixel offset while it is not past the visible width, then clamps
    /// it to the visible width.
    pub fn scroll_right(&self, this: &dyn WinTextEditInterface) -> bool {
        let flags = self.rd(|s| s.flags);
        if flags & flag::SINGLE_LINE != 0 {
            let fvc = self.rd(|s| s.first_visible_char);
            let text = self.text();
            if text.len() as u64 > i64::from(fvc).cast_unsigned() {
                let at = fvc.wrap::<usize>();
                let n = string_helpers::get_char_length(
                    &text[at..],
                    (text.len().trunc::<u32>()).wrapping_sub(fvc.cast_unsigned()),
                    self.rd(|s| s.code_page),
                );
                {
                    let v = fvc.wrapping_add(n.cast_signed());
                    self.upd(|s| s.first_visible_char = v);
                };
            }
            this.invalidate_self_and_parents();
            return true;
        }
        if flags & flag::WRAPPED != 0 && self.h_scrollbar.borrow().is_none() {
            return true;
        }
        let vw = self.rd(|s| s.visible_width).cast_signed();
        let mut h = self.rd(|s| s.h_scroll_pixels);
        if h <= vw {
            h = h.wrapping_add(self.rd(|s| s.line_height).cast_signed());
            self.upd(|s| s.h_scroll_pixels = h);
        }
        if h > vw {
            self.upd(|s| s.h_scroll_pixels = vw);
        }
        self.scrolled(this)
    }

    /// `ScrollToStart`: false when already there; else the first line, the
    /// first character and pixel offset 0.
    pub fn scroll_to_start(&self, this: &dyn WinTextEditInterface) -> bool {
        if self.rd(|s| s.first_visible_line) == 0 && self.rd(|s| s.first_visible_char) == 0 {
            return false;
        }
        self.upd(|s| s.first_visible_line = 0);
        self.upd(|s| s.first_visible_char = 0);
        self.upd(|s| s.h_scroll_pixels = 0);
        self.scrolled(this)
    }

    /// `ScrollToEnd`: false when the last line is visible; else the last page
    /// and no horizontal scroll.
    pub fn scroll_to_end(&self, this: &dyn WinTextEditInterface) -> bool {
        let lc = self.line_count().trunc::<i32>();
        let vl = self.rd(|s| s.visible_lines);
        if lc.wrapping_sub(self.rd(|s| s.first_visible_line)) <= vl {
            return false;
        }
        {
            let v = lc.wrapping_sub(vl);
            self.upd(|s| s.first_visible_line = v);
        };
        self.upd(|s| s.first_visible_char = 0);
        self.upd(|s| s.h_scroll_pixels = 0);
        self.scrolled(this)
    }

    /// `ScrollPageUp`: false at the top; else one page up (not below 0).
    pub fn scroll_page_up(&self, this: &dyn WinTextEditInterface) -> bool {
        let fvl = self.rd(|s| s.first_visible_line);
        if fvl == 0 {
            return false;
        }
        // `subl` + `cmovl`: 0 when the signed compare says fvl < visibleLines.
        let vl = self.rd(|s| s.visible_lines);
        {
            let v = if fvl < vl { 0 } else { fvl - vl };
            self.upd(|s| s.first_visible_line = v);
        };
        self.scrolled(this)
    }

    /// `ScrollPageDown`: false when the last line is visible; else one page
    /// down, or the last line when that is the last page (64-bit compare).
    pub fn scroll_page_down(&self, this: &dyn WinTextEditInterface) -> bool {
        let lc = self.line_count().trunc::<i32>();
        let fvl = self.rd(|s| s.first_visible_line);
        let vl = self.rd(|s| s.visible_lines);
        if lc.wrapping_sub(fvl) <= vl {
            return false;
        }
        let v = if (self.line_count() as u64).wrapping_sub(i64::from(vl).cast_unsigned())
            <= i64::from(fvl).cast_unsigned()
        {
            lc.wrapping_sub(1)
        } else {
            fvl.wrapping_add(vl)
        };
        self.upd(|s| s.first_visible_line = v);
        self.scrolled(this)
    }

    // -----------------------------------------------------------------
    // Scrollbars
    // -----------------------------------------------------------------

    /// `SetScrollBarSizes`: the horizontal bar along the bottom (short of the
    /// vertical one), the vertical bar along the right edge (one pixel
    /// overlapping it: `W + 1 - barW`), above the horizontal one. Each is
    /// the bar window's `SetArea`.
    pub fn set_scroll_bar_sizes(&self, this: &dyn WinTextEditInterface) {
        let vs = self.v_scrollbar.borrow().clone();
        let hs = self.h_scrollbar.borrow().clone();
        match (vs, hs) {
            (Some(vs), Some(hs)) => {
                let t = this.get_h().wrapping_sub(hs.get_h());
                let r = this.get_w().wrapping_sub(vs.get_w());
                hs.set_area(0, t, r, this.get_h());
                let l = this.get_w().wrapping_add(1).wrapping_sub(vs.get_w());
                let w = this.get_w();
                let b = this.get_h().wrapping_sub(hs.get_h());
                vs.set_area(l, 0, w, b);
            }
            (Some(vs), None) => {
                let l = this.get_w().wrapping_add(1).wrapping_sub(vs.get_w());
                vs.set_area(l, 0, this.get_w(), this.get_h());
            }
            (None, Some(hs)) => {
                let t = this.get_h().wrapping_sub(hs.get_h());
                hs.set_area(0, t, this.get_w(), this.get_h());
            }
            (None, None) => {}
        }
    }

    /// SetScrollBarValues(ranges): with `ranges` (and a non-zero visible
    /// line count) the vertical range `0..max(0, lineCount - visibleLines)`
    /// with `lineCount / visibleLines + 1` pages and the horizontal range
    /// `0..max(0, longest - visibleWidth)` with `longest / visibleWidth + 1`
    /// pages; then the values (first visible line, pixel offset).
    pub fn set_scroll_bar_values(&self, this: &dyn WinTextEditInterface, ranges: bool) {
        let vs = self.v_scrollbar.borrow().clone();
        if let Some(vs) = vs {
            let vl = self.rd(|s| s.visible_lines);
            if ranges && vl != 0 {
                let lc = this.get_line_count();
                let m = (lc.cast_signed()).wrapping_sub(vl);
                let m = if m < 0 { 0 } else { m };
                if let Some(ops) = bar_ops(&vs) {
                    ops.set_min_max(0, m);
                }
                let lc = this.get_line_count();
                let pages = (lc / vl.cast_unsigned()).wrapping_add(1);
                if let Some(ops) = bar_ops(&vs) {
                    ops.set_line_and_page_count(m.cast_unsigned(), pages);
                }
            }
            if let Some(ops) = bar_ops(&vs) {
                ops.set_value(self.rd(|s| s.first_visible_line));
            }
        }
        let hs = self.h_scrollbar.borrow().clone();
        if let Some(hs) = hs {
            if ranges && self.rd(|s| s.visible_lines) != 0 {
                let w = self.get_pixel_width_of_longest_line(this, true);
                let vw = self.rd(|s| s.visible_width).cast_signed();
                let m = w.wrapping_sub(vw);
                let m = if m < 0 { 0 } else { m };
                if let Some(ops) = bar_ops(&hs) {
                    ops.set_min_max(0, m);
                }
                // `idivl` by the visible width: traps in the original when
                // it is 0; one page here.
                let pages = w.checked_div(vw).unwrap_or(0).wrapping_add(1);
                if let Some(ops) = bar_ops(&hs) {
                    ops.set_line_and_page_count(m.cast_unsigned(), pages.cast_unsigned());
                }
            }
            if let Some(ops) = bar_ops(&hs) {
                ops.set_value(self.rd(|s| s.h_scroll_pixels));
            }
        }
    }

    /// `TestForPossibleScrollBarAdditionOrRemoval`: with VSCROLLBAR, a
    /// vertical bar while there are more lines than visible (and a
    /// non-empty view), none otherwise; with HSCROLLBAR and no wrap, a
    /// horizontal bar while the longest line is wider than the view.
    pub fn test_for_possible_scroll_bar_addition_or_removal(&self, this: &dyn WinTextEditInterface) -> bool {
        if self.rd(|s| s.flags) & flag::VSCROLLBAR != 0 {
            let lc = self.line_count() as u64;
            let need = lc > i64::from(self.rd(|s| s.visible_lines)).cast_unsigned()
                && self.rd(|s| s.visible_width) != 0
                && self.rd(|s| s.visible_height) != 0;
            let has = self.v_scrollbar.borrow().is_some();
            if need {
                if !has {
                    self.add_scroll_bar(this, true, false);
                }
            } else if has {
                self.remove_scroll_bar(this, true, false);
            }
        }
        if self.rd(|s| s.flags) & (flag::WRAPPED | flag::HSCROLLBAR) == flag::HSCROLLBAR {
            let w = self.get_pixel_width_of_longest_line(this, true);
            let vw = self.rd(|s| s.visible_width);
            let need = w > vw.cast_signed() && vw != 0 && self.rd(|s| s.visible_height) != 0;
            let has = self.h_scrollbar.borrow().is_some();
            if need {
                if !has {
                    self.add_scroll_bar(this, false, true);
                }
            } else if has {
                self.remove_scroll_bar(this, false, true);
            }
        }
        true
    }

    /// The image a new scrollbar gets: `ImageSetup(rect valid ? rect :
    /// image->GetBufferArea(), image, 0)` when there is an image.
    fn setup_bar_image(bar: &WinRef, image: Option<Rc<dyn BufferInterface>>, rect: Rect) {
        if let Some(img) = image {
            let r = if rect_is_valid(&rect) { rect } else { img.get_buffer_area() };
            if let Some(ops) = bar_ops(bar) {
                ops.image_setup(&r, Some(img), 0);
            }
        }
    }

    /// AddScrollBar(vertical, horizontal): creates the missing bars the
    /// flags allow with `WCM()->CreateScrollbar` (vertical: id 0,
    /// orientation 2; horizontal: id 1, orientation 1; range 0..100, page
    /// 0), gives them their image and makes them children. A bar the
    /// control manager cannot create clears its flag (`ClearFlag` through the
    /// vtable). Then `RecalculateAll`, `SetScrollBarSizes` and
    /// SetScrollBarValues(true) when something changed (always after a
    /// horizontal attempt).
    pub fn add_scroll_bar(&self, this: &dyn WinTextEditInterface, vertical: bool, horizontal: bool) -> bool {
        let mut changed = false;
        if vertical && self.rd(|s| s.flags) & flag::VSCROLLBAR != 0 && self.v_scrollbar.borrow().is_none() {
            if let Some(wcm) = services::wcm() {
                let bar = wcm.create_scrollbar(VSCROLLBAR_ID, VSCROLLBAR_ORIENTATION, 0, 100, 0);
                *self.v_scrollbar.borrow_mut() = bar;
            }
            let vs = self.v_scrollbar.borrow().clone();
            match vs {
                None => this.clear_edit_flag(flag::VSCROLLBAR),
                Some(vs) => {
                    let image = self.v_scroll_image.borrow().clone();
                    Self::setup_bar_image(&vs, image, self.rd(|s| s.v_scroll_image_rect));
                    this.child_add(&vs);
                }
            }
            changed = true;
        }
        if horizontal && self.rd(|s| s.flags) & flag::HSCROLLBAR != 0 && self.h_scrollbar.borrow().is_none() {
            if let Some(wcm) = services::wcm() {
                let bar = wcm.create_scrollbar(HSCROLLBAR_ID, HSCROLLBAR_ORIENTATION, 0, 100, 0);
                *self.h_scrollbar.borrow_mut() = bar;
            }
            let hs = self.h_scrollbar.borrow().clone();
            match hs {
                None => this.clear_edit_flag(flag::HSCROLLBAR),
                Some(hs) => {
                    let image = self.h_scroll_image.borrow().clone();
                    Self::setup_bar_image(&hs, image, self.rd(|s| s.h_scroll_image_rect));
                    this.child_add(&hs);
                }
            }
            changed = true;
        }
        if changed {
            self.recalculate_all(this);
            self.set_scroll_bar_sizes(this);
            self.set_scroll_bar_values(this, true);
        }
        true
    }

    /// RemoveScrollBar(vertical, horizontal): `ChildDelete` and release of
    /// the bars asked for; `RecalculateAll` when one went away.
    pub fn remove_scroll_bar(&self, this: &dyn WinTextEditInterface, vertical: bool, horizontal: bool) {
        let mut changed = false;
        if vertical {
            let vs = self.v_scrollbar.borrow().clone();
            if let Some(vs) = vs {
                this.child_delete(&vs);
                *self.v_scrollbar.borrow_mut() = None;
                changed = true;
            }
        }
        if horizontal {
            let hs = self.h_scrollbar.borrow().clone();
            if let Some(hs) = hs {
                this.child_delete(&hs);
                *self.h_scrollbar.borrow_mut() = None;
                changed = true;
            }
        }
        if changed {
            self.recalculate_all(this);
        }
    }

    /// `UpdateScrollBarsAndWindowPosition`: once initialised
    /// `PutInsertionPositionInView` and
    /// `TestForPossibleScrollBarAdditionOrRemoval`; always
    /// `InvalidateSelfAndParents`.
    pub fn update_scroll_bars_and_window_position(&self, this: &dyn WinTextEditInterface) {
        if util::is_initialized(this) {
            self.put_insertion_position_in_view(this);
            self.test_for_possible_scroll_bar_addition_or_removal(this);
        }
        this.invalidate_self_and_parents();
    }

    /// `SetScrollBarImageVertical` / SetScrollBarImageHorizontal(image,
    /// rect): kept for bars created later, and given to the bar that exists
    /// (`ImageSetup(rect valid ? rect : image->GetBufferArea(), image, 0)`).
    /// Returns true.
    pub fn set_scroll_bar_image(&self, vertical: bool, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        let bar = if vertical {
            *self.v_scroll_image.borrow_mut() = image.clone();
            {
                let v = *rect;
                self.upd(|s| s.v_scroll_image_rect = v);
            };
            self.v_scrollbar.borrow().clone()
        } else {
            *self.h_scroll_image.borrow_mut() = image.clone();
            {
                let v = *rect;
                self.upd(|s| s.h_scroll_image_rect = v);
            };
            self.h_scrollbar.borrow().clone()
        };
        if let (Some(img), Some(bar)) = (image, bar) {
            let r = if rect_is_valid(rect) { *rect } else { img.get_buffer_area() };
            if let Some(ops) = bar_ops(&bar) {
                ops.image_setup(&r, Some(img), 0);
            }
        }
        true
    }
}
