//! WinGrid: painting. `Paint` (background, grid lines with their
//! owner-draw hooks, column and row headings, the separate cell
//! background pass, the cells with the cell owner-draw hook, the corner
//! between the scrollbars, the outlines), `DrawCellBackground`,
//! `CalcCellDrawingParams` and `DrawCell`.
//!
//! The `OwnerDrawInfo` the original fills is one stack struct reused for
//! every call; the cell and background passes only copy the buffer into
//! it, so its draw-context slot keeps whatever the grid lines or headings
//! left there (nothing when neither ran). The port keeps that value in
//! `stale_dc`.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::{DrawContextInterface, FontInterface};
use crate::draw_support::draw_rectangle_outline;
use crate::flags;
use crate::message::Message;

use super::WinGridInterface;
use super::data::WinGridData;
use super::grid_flag;
use super::types::{CellFormat, OwnerDrawInfo, UNSET_COLOR, cell_type, owner_draw};
use framework::cast::*;

/// The BufferInterface lock flags `DrawCellBackground` / `DrawCell` fill with.
const LOCK_FILL: u32 = 0x8001;
/// The lock flags `DrawCell` blits bitmaps with.
const LOCK_BLT: u32 = 0x8010;

/// The IntRect intersection the paint code inlines: `a` clipped to `c`
/// when they overlap (edges inclusive), else the empty rect.
fn clip_to(a: Rect, c: &Rect) -> Rect {
    if a.right >= c.left && a.left <= c.right && a.bottom >= c.top && a.top <= c.bottom {
        Rect::new(
            if a.left > c.left { a.left } else { c.left },
            if a.top > c.top { a.top } else { c.top },
            if a.right < c.right { a.right } else { c.right },
            if a.bottom < c.bottom { a.bottom } else { c.bottom },
        )
    } else {
        Rect::new(0, 0, 0, 0)
    }
}

impl WinGridData {
    /// Whether the vertical / horizontal grid lines are drawn (flag and a
    /// set colour), the test every paint helper repeats.
    fn vlines_on(&self) -> bool {
        self.rd(|s| s.flags) & grid_flag::VERTICAL_LINES != 0 && self.rd(|s| s.vline_color) != UNSET_COLOR
    }

    fn hlines_on(&self) -> bool {
        self.rd(|s| s.flags) & grid_flag::HORIZONTAL_LINES != 0 && self.rd(|s| s.hline_color) != UNSET_COLOR
    }

    /// Sends an owner-draw message `{type, grid, &info, 0}` to the
    /// owner-draw target; returns its `DoMessage` answer and the info as the
    /// target left it.
    fn owner_draw_send(
        &self,
        this: &dyn WinGridInterface,
        msg_type: u32,
        info: OwnerDrawInfo,
    ) -> (bool, OwnerDrawInfo) {
        let target = self.owner_draw.borrow().clone();
        let Some(t) = target else { return (true, info) };
        let cell = Rc::new(RefCell::new(info));
        let mut m = Message::new(msg_type, this.win().handle(), 0, 0)
            .with_payload(crate::message::WinPayload::OwnerDrawInfo(cell.clone()));
        let r = t.do_message(&mut m);
        let info = cell.borrow().clone();
        (r, info)
    }

    /// See the module docs for the order of the passes.
    pub fn on_paint(&self, this: &dyn WinGridInterface) -> bool {
        let mut fmt;
        if self.rd(|s| s.needs_recalc) {
            self.recalculate_all(this);
        }
        self.upd(|s| s.invalidate_pending = false);
        let atd = this.win().area_to_draw_to();
        let c0 = this.get_cell_area();
        let ca = Rect::new(atd.left + c0.left, atd.top + c0.top, atd.left + c0.right, atd.top + c0.bottom);
        let mut used = Rect::new(0, 0, 0, 0);
        this.get_cell_used_range(&mut used);
        let f = self.rd(|s| s.flags);
        let first_col = self.rd(|s| s.first_col);
        let first_row = self.rd(|s| s.first_row);
        let mut col_end = (self.rd(|s| s.visible_cols).ceil().trunc_sat::<i64>().trunc::<u32>())
            .wrapping_add(first_col.cast_unsigned());
        let vrows = (self.rd(|s| s.visible_rows).ceil().trunc_sat::<i64>()).trunc::<u32>();
        if (f.trunc::<u16>().cast_signed()) >= 0 {
            let ur = used.right.cast_unsigned();
            if ur <= col_end {
                col_end = ur.wrapping_add(1);
            }
        }
        let mut row_end = vrows.wrapping_add(first_row.cast_unsigned());
        if f & grid_flag::ROW_LIMIT == 0 {
            let ub = used.bottom.cast_unsigned();
            row_end = if ub > row_end { row_end } else { ub.wrapping_add(1) };
        }
        let dc = this.win().draw_context_ref();
        let buffer = this.win().buffer_to_draw_to_ref();
        let grid = this.win().handle();
        let mut stale_dc: Option<Rc<dyn DrawContextInterface>> = None;

        // Background.
        if f & grid_flag::FILL_BACKGROUND != 0
            && let Some(dc) = dc.as_ref()
        {
            let bmp = self.background_bitmap.borrow().clone();
            match bmp {
                None => {
                    dc.set_color(this.get_fill_color_rgb());
                    dc.fill(&atd);
                }
                Some(b) => {
                    let area = b.get_buffer_area();
                    dc.blt_tiled(&b, &area, &atd, 0, 0);
                }
            }
        }

        // Grid lines.
        let vl = self.vlines_on();
        let hl_flag =
            self.rd(|s| s.flags) & grid_flag::HORIZONTAL_LINES != 0 && self.rd(|s| s.hline_color) != UNSET_COLOR;
        if vl || hl_flag {
            let mut line_bottom = ca.bottom - 1;
            let mut line_right = ca.right - 1;
            let f = self.rd(|s| s.flags);
            if vl {
                let lim = self.rd(|s| s.row_limit);
                if f & grid_flag::ROW_LIMIT == 0 || lim != -1 {
                    let n = if f & grid_flag::ROW_LIMIT == 0 { used.bottom.wrapping_add(1) } else { lim };
                    let th = this.get_row_height(first_row, n.wrapping_sub(first_row));
                    if th.wrapping_add(ca.top) < line_bottom {
                        line_bottom = th.wrapping_add(ca.top) - 1;
                    }
                }
            }
            let f = self.rd(|s| s.flags);
            if f & grid_flag::HORIZONTAL_LINES != 0 && self.rd(|s| s.hline_color) != UNSET_COLOR {
                let lim = self.rd(|s| s.col_limit);
                if (f.trunc::<u16>().cast_signed()) >= 0 || lim != -1 {
                    let n = if (f.trunc::<u16>().cast_signed()) < 0 { lim } else { used.right.wrapping_add(1) };
                    let tw = this.get_column_width(first_col, n.wrapping_sub(first_col));
                    if tw.wrapping_add(ca.left) < line_right {
                        line_right = tw.wrapping_add(ca.left) - 1;
                    }
                }
            }
            let mut x = self.get_column_width_internal(first_col).wrapping_add(ca.left);
            let last = col_end.wrapping_sub(1);
            if (first_col.cast_unsigned()) < last {
                let mut c = first_col;
                loop {
                    if self.vlines_on() {
                        let mut draw = true;
                        if self.owner_draw.borrow().is_some() {
                            let r = Rect::new(x, ca.top, x, ca.bottom);
                            let info = OwnerDrawInfo {
                                grid,
                                col: c,
                                row: 0,
                                rect: r,
                                clip: Some(r),
                                cell_area: ca,
                                buffer: buffer.clone(),
                                dc: dc.clone(),
                                format: None,
                                data: None,
                                selected: false,
                                enabled: this.get_flag(flags::ENABLED),
                            };
                            stale_dc = dc.clone();
                            draw = self.owner_draw_send(this, owner_draw::VERTICAL_LINE, info).0;
                        }
                        if draw
                            && self.vlines_on()
                            && let Some(dc) = dc.as_ref()
                        {
                            dc.set_color(self.rd(|s| s.vline_color));
                            dc.set_line_thickness(self.rd(|s| s.vline_thickness).to_f32_lossy());
                            dc.line(x, ca.top, x, line_bottom);
                            dc.set_line_thickness(1.0);
                        }
                    }
                    if c == first_col {
                        let mut y = self.get_row_height_internal(this, first_row).wrapping_add(ca.top);
                        if (first_row.cast_unsigned()) < row_end.wrapping_sub(1) {
                            let mut r = first_row.wrapping_add(1);
                            loop {
                                if self.hlines_on() {
                                    let mut draw = true;
                                    if self.owner_draw.borrow().is_some() {
                                        // The original fills the rect with the
                                        // vertical line's x, not this line's y.
                                        let rr = Rect::new(x, ca.top, x, ca.bottom);
                                        let info = OwnerDrawInfo {
                                            grid,
                                            col: first_col,
                                            row: 0,
                                            rect: rr,
                                            clip: Some(rr),
                                            cell_area: ca,
                                            buffer: buffer.clone(),
                                            dc: dc.clone(),
                                            format: None,
                                            data: None,
                                            selected: false,
                                            enabled: this.get_flag(flags::ENABLED),
                                        };
                                        stale_dc = dc.clone();
                                        draw = self.owner_draw_send(this, owner_draw::HORIZONTAL_LINE, info).0;
                                    }
                                    if draw
                                        && self.hlines_on()
                                        && let Some(dc) = dc.as_ref()
                                    {
                                        dc.set_color(self.rd(|s| s.hline_color));
                                        dc.set_line_thickness(self.rd(|s| s.hline_thickness).to_f32_lossy());
                                        dc.line(ca.left, y, line_right, y);
                                        dc.set_line_thickness(1.0);
                                    }
                                }
                                y = self.get_row_height_internal(this, r).wrapping_add(y);
                                r = r.wrapping_add(1);
                                if r.cast_unsigned() == row_end {
                                    break;
                                }
                            }
                        }
                    }
                    c = c.wrapping_add(1);
                    x = self.get_column_width_internal(c).wrapping_add(x);
                    if c.cast_unsigned() == last {
                        break;
                    }
                }
            }
        }

        // Column headings.
        let heading = self.heading_format.borrow().clone();
        if self.rd(|s| s.flags) & grid_flag::COLUMN_HEADERS != 0 {
            let vr = this.get_cell_visible_range();
            let mut c = vr.left;
            if c <= vr.right {
                loop {
                    let s = self.heading_text(true, c);
                    let rect = this.column_header_area(c).unwrap_or(Rect::new(0, 0, 0, 0));
                    let rect0 = Rect::new(
                        atd.left + rect.left,
                        atd.top + rect.top,
                        atd.left + rect.right,
                        atd.top + rect.bottom,
                    );
                    stale_dc = dc.clone();
                    self.draw_heading(this, &heading, &s, c, -1, rect0, ca, buffer.clone(), dc.clone());
                    let more = c < vr.right;
                    c = c.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
        }

        // Row headings.
        if self.rd(|s| s.flags) & grid_flag::ROW_HEADERS != 0 {
            let vr = this.get_cell_visible_range();
            let mut r = vr.top;
            if (r.cast_unsigned()) <= (vr.bottom.cast_unsigned()) {
                loop {
                    let s = self.heading_text(false, r);
                    let rect = this.row_header_area(r).unwrap_or(Rect::new(0, 0, 0, 0));
                    let rect0 = Rect::new(
                        atd.left + rect.left,
                        atd.top + rect.top,
                        atd.left + rect.right,
                        atd.top + rect.bottom,
                    );
                    stale_dc = dc.clone();
                    self.draw_heading(this, &heading, &s, -1, r, rect0, ca, buffer.clone(), dc.clone());
                    r = r.wrapping_add(1);
                    if (r.cast_unsigned()) > (vr.bottom.cast_unsigned()) {
                        break;
                    }
                }
            }
        }

        // Separate cell backgrounds.
        if self.rd(|s| s.flags) & grid_flag::SEPARATE_BACKGROUNDS != 0 {
            let mut x_l = ca.left;
            let mut x_r = self.get_column_width_internal(first_col).wrapping_add(x_l);
            let mut c = first_col;
            while (c.cast_unsigned()) < col_end {
                let mut y_t = ca.top;
                let mut y_b = self.get_row_height_internal(this, first_row).wrapping_add(y_t);
                if (first_row.cast_unsigned()) < row_end {
                    let mut r = first_row;
                    loop {
                        fmt = this.cell_format(c, r);
                        let rect = Rect::new(x_l, y_t, x_r, y_b);
                        let clip = clip_to(rect, &ca);
                        let info = OwnerDrawInfo {
                            grid,
                            col: c,
                            row: r,
                            rect,
                            clip: Some(clip),
                            cell_area: ca,
                            buffer: buffer.clone(),
                            dc: stale_dc.clone(),
                            format: Some(fmt.clone()),
                            data: None,
                            selected: this.get_cell_is_selected(c, r),
                            enabled: this.get_flag(flags::ENABLED),
                        };
                        self.draw_cell_background(&info);
                        y_t = y_b;
                        r = r.wrapping_add(1);
                        y_b = self.get_row_height_internal(this, r).wrapping_add(y_b);
                        if row_end == r.cast_unsigned() {
                            break;
                        }
                    }
                }
                x_l = x_r;
                c = c.wrapping_add(1);
                x_r = self.get_column_width_internal(c).wrapping_add(x_r);
            }
        }

        // Cells.
        let mut x_l = ca.left;
        let mut x_r = self.get_column_width_internal(first_col).wrapping_add(x_l);
        let mut c = first_col;
        while (c.cast_unsigned()) < col_end {
            let mut y_t = ca.top;
            let mut y_b = self.get_row_height_internal(this, first_row).wrapping_add(y_t);
            if (first_row.cast_unsigned()) < row_end {
                let mut r = first_row;
                loop {
                    let rect = Rect::new(x_l, y_t, x_r, y_b);
                    let clip = clip_to(rect, &ca);
                    fmt = this.cell_format(c, r);
                    let data = self.cells.borrow().get_cell_ptr(c, r).cloned().flatten();
                    let info = OwnerDrawInfo {
                        grid,
                        col: c,
                        row: r,
                        rect,
                        clip: Some(clip),
                        cell_area: ca,
                        buffer: buffer.clone(),
                        dc: stale_dc.clone(),
                        format: Some(fmt.clone()),
                        data,
                        selected: this.get_cell_is_selected(c, r),
                        enabled: this.get_flag(flags::ENABLED),
                    };
                    if self.owner_draw.borrow().is_none() {
                        self.draw_cell(this, &info);
                    } else {
                        let (go, info) = self.owner_draw_send(this, owner_draw::CELL, info);
                        if go {
                            self.draw_cell(this, &info);
                        }
                    }
                    y_t = y_b;
                    r = r.wrapping_add(1);
                    y_b = self.get_row_height_internal(this, r).wrapping_add(y_b);
                    if row_end == r.cast_unsigned() {
                        break;
                    }
                }
            }
            x_l = x_r;
            c = c.wrapping_add(1);
            x_r = self.get_column_width_internal(c).wrapping_add(x_r);
        }

        // The corner between the scrollbars.
        let vs = self.vscroll.borrow().clone();
        let hs = self.hscroll.borrow().clone();
        if let (Some(v), Some(_h)) = (vs.as_ref(), hs.as_ref())
            && self.rd(|s| s.flags) & grid_flag::FILL_BACKGROUND != 0
        {
            let mut corner = atd;
            corner.left = atd.right - v.get_w();
            // The original subtracts the vertical scrollbar's height
            // here, not the horizontal one's.
            corner.top = atd.bottom - v.get_h();
            if self.rd(|s| s.flags) & grid_flag::OUTLINE_WINDOW != 0 {
                corner.right = atd.right - 1;
                corner.bottom = atd.bottom - 1;
            }
            if let Some(dc) = dc.as_ref() {
                let bmp = self.background_bitmap.borrow().clone();
                match bmp {
                    None => {
                        dc.set_color(this.get_fill_color_rgb());
                        dc.fill(&corner);
                    }
                    Some(b) => {
                        dc.push_state();
                        dc.clip(&corner);
                        let area = b.get_buffer_area();
                        dc.blt_tiled(&b, &area, &atd, 0, 0);
                        dc.pop_state();
                    }
                }
            }
        }

        // Outlines.
        if let Some(dc) = dc.as_ref() {
            if self.rd(|s| s.flags) & grid_flag::OUTLINE_CELLS != 0 {
                draw_rectangle_outline(&**dc, &ca, self.rd(|s| s.outline_color), 1);
            }
            if self.rd(|s| s.flags) & grid_flag::OUTLINE_WINDOW != 0 {
                draw_rectangle_outline(&**dc, &atd, self.rd(|s| s.outline_color), 1);
            }
        }
        true
    }

    /// The heading text `Paint` draws: the map entry (operator[] creates
    /// it); an empty one becomes "Column #%d" / "Row #%d" (stored) with
    /// flag `0x10_0000`.
    fn heading_text(&self, column: bool, idx: i32) -> String {
        let map = if column { &self.col_headings } else { &self.row_headings };
        let mut m = map.borrow_mut();
        let s = m.entry(idx.cast_unsigned()).or_default();
        if s.is_empty() && self.rd(|s| s.flags) & grid_flag::DEFAULT_HEADINGS != 0 {
            *s = if column { format!("Column #{idx}") } else { format!("Row #{idx}") };
        }
        s.clone()
    }

    /// One heading of `Paint`: the background (`DrawCellBackground` with the
    /// heading format), then the text with the heading font, clipped to the
    /// header rect.
    #[allow(clippy::too_many_arguments)]
    fn draw_heading(
        &self,
        this: &dyn WinGridInterface,
        heading: &CellFormat,
        s: &str,
        col: i32,
        row: i32,
        rect: Rect,
        ca: Rect,
        buffer: Option<Rc<dyn crate::draw::BufferInterface>>,
        dc: Option<Rc<dyn DrawContextInterface>>,
    ) {
        let info = OwnerDrawInfo {
            grid: this.win().handle(),
            col,
            row,
            rect,
            clip: Some(rect),
            cell_area: ca,
            buffer: buffer.clone(),
            dc,
            format: Some(heading.clone()),
            data: None,
            selected: false,
            enabled: this.get_flag(flags::ENABLED),
        };
        self.draw_cell_background(&info);
        let clip = rect;
        let mut r = rect;
        let mut style = 1i32;
        let (mut fg, mut bg) = (0u32, 0u32);
        self.calc_cell_drawing_params(s.as_bytes(), &info, &mut r, &mut style, &mut fg, &mut bg);
        let font = self.heading_format.borrow().font.clone();
        if let (Some(font), Some(buf)) = (font, buffer) {
            font.draw_text_paragraph(&buf, &r, s.as_bytes(), style, fg, bg, Some(&clip), None);
        }
    }

    /// Fills the cell rect, past the grid lines and clipped, with the background colour when one is set. Selected cells use the selected background, and nothing is drawn when flag 0x80000 is set.
    pub fn draw_cell_background(&self, info: &OwnerDrawInfo) {
        let mut r = info.rect;
        if self.vlines_on() {
            r.left = r.left.wrapping_add(self.rd(|s| s.vline_thickness).cast_signed());
        }
        if self.hlines_on() {
            r.top = r.top.wrapping_add(self.rd(|s| s.hline_thickness).cast_signed());
        }
        if let Some(c) = info.clip.as_ref() {
            if c.left <= r.right && r.left <= c.right && c.top <= r.bottom && r.top <= c.bottom {
                r = Rect::new(
                    if r.left > c.left { r.left } else { c.left },
                    if r.top > c.top { r.top } else { c.top },
                    if c.right > r.right { r.right } else { c.right },
                    if c.bottom > r.bottom { r.bottom } else { c.bottom },
                );
            } else {
                r = Rect::new(0, 0, 0, 0);
            }
        }
        // The original dereferences the format and the buffer.
        let Some(fmt) = info.format.as_ref() else { return };
        let color = if info.selected {
            if self.rd(|s| s.flags) & grid_flag::LINE_BACKGROUNDS != 0 {
                return;
            }
            fmt.colors[5]
        } else {
            fmt.colors[1]
        };
        if color == UNSET_COLOR {
            return;
        }
        let Some(buf) = info.buffer.as_ref() else { return };
        if !buf.lock(LOCK_FILL) {
            return;
        }
        buf.fill(color, &r, None);
        buf.unlock(LOCK_FILL);
    }

    /// Output style comes from the horizontal alignment: centre gives 1, right gives 2, otherwise 0.
    /// The rect is shrunk to one line of the font's CharHeight(text). It is centred for vertical alignment 6, otherwise placed at the bottom unless the horizontal alignment is 5.
    /// Colours depend on state: selected 4/5, enabled 0/1, disabled 2/3. Without a font the height is 0.
    pub fn calc_cell_drawing_params(
        &self,
        text: &[u8],
        info: &OwnerDrawInfo,
        rect: &mut Rect,
        style: &mut i32,
        fg: &mut u32,
        bg: &mut u32,
    ) {
        let fmt = info.format.clone().unwrap_or_default();
        let h = fmt.font.as_ref().map_or(0, |f| f.char_height(text));
        let ha = fmt.h_align;
        *style = if ha == 3 {
            1
        } else if ha == 4 {
            2
        } else {
            0
        };
        if fmt.v_align == 6 {
            let mid = (rect.top.wrapping_add(rect.bottom)) / 2 - h / 2;
            rect.top = mid;
            rect.bottom = mid.wrapping_add(h);
        } else if fmt.h_align != 5 {
            rect.top = rect.bottom.wrapping_sub(h);
        }
        if info.selected {
            *fg = fmt.colors[4];
            *bg = fmt.colors[5];
        } else if info.enabled {
            *fg = fmt.colors[0];
            *bg = fmt.colors[1];
        } else {
            *fg = fmt.colors[2];
            *bg = fmt.colors[3];
        }
    }

    /// The rect past the grid lines, clipped to the info's clip. Unless backgrounds have their own pass (0x20000), the background is filled first.
    /// Then, inside the cell gutters: a text cell's string is drawn with the format's font (to the cell area's right edge when 0x20000 is set; with 0x80000 each wrapped line's width is first filled with the background colour, with every fill over the same band). Otherwise a bitmap is aligned by the format and blitted.
    pub fn draw_cell(&self, this: &dyn WinGridInterface, info: &OwnerDrawInfo) {
        let f = self.rd(|s| s.flags);
        let mut rect = info.rect;
        if self.vlines_on() {
            rect.left = rect.left.wrapping_add(self.rd(|s| s.vline_thickness).cast_signed());
        }
        if self.hlines_on() {
            rect.top = rect.top.wrapping_add(self.rd(|s| s.hline_thickness).cast_signed());
        }
        let mut clip = rect;
        if let Some(c) = info.clip.as_ref() {
            clip = clip_to(rect, c);
        }
        let Some(fmt) = info.format.as_ref() else { return };
        if f & grid_flag::SEPARATE_BACKGROUNDS == 0 {
            let color = if info.selected { fmt.colors[5] } else { fmt.colors[1] };
            if color != UNSET_COLOR
                && let Some(buf) = info.buffer.as_ref()
                && buf.lock(LOCK_FILL)
            {
                buf.fill(color, &clip, None);
                buf.unlock(LOCK_FILL);
            }
        }
        let g = self.rd(|s| s.cell_gutters);
        rect.left = rect.left.wrapping_add(g[0]);
        rect.top = rect.top.wrapping_add(g[1]);
        rect.right = rect.right.wrapping_sub(g[2]);
        rect.bottom = rect.bottom.wrapping_sub(g[3]);
        let Some(data) = info.data.as_ref() else { return };
        let (ty, value) = {
            let d = data.borrow();
            (d.cell_type, d.data.clone())
        };
        if ty == cell_type::TEXT {
            let Some(text) = value.text() else { return };
            let font: Option<Rc<dyn FontInterface>> = fmt.font.clone();
            let mut style = 0i32;
            let (mut fg, mut bg) = (0u32, 0u32);
            self.calc_cell_drawing_params(text, info, &mut rect, &mut style, &mut fg, &mut bg);
            let f = self.rd(|s| s.flags);
            if f & grid_flag::SEPARATE_BACKGROUNDS != 0 {
                rect.right = info.cell_area.right;
                clip.right = info.cell_area.right;
            }
            let Some(font) = font else { return };
            if f & grid_flag::LINE_BACKGROUNDS != 0 && bg != UNSET_COLOR && !text.is_empty() {
                let mut p = 0usize;
                while p < text.len() {
                    let mut w = 0u32;
                    let n = font.calculate_words_to_fit_in_width(
                        &text[p..],
                        rect.right.wrapping_sub(rect.left).cast_unsigned(),
                        &mut w,
                        2,
                    );
                    p += n as usize;
                    let band = Rect::new(rect.left, rect.top, (w.cast_signed()).wrapping_add(rect.left), rect.bottom);
                    if let Some(dc) = this.win().draw_context_ref() {
                        dc.set_color(this.convert_native_to_packed_rgb(bg));
                        dc.fill(&band);
                    }
                    // The original loops forever when nothing fits.
                    if n == 0 {
                        break;
                    }
                }
            }
            if let Some(buf) = info.buffer.as_ref() {
                font.draw_text_paragraph(buf, &rect, text, style, fg, bg, Some(&clip), None);
            }
        } else if ty == cell_type::BITMAP {
            let Some(bmp) = value.bitmap().cloned() else { return };
            let src = bmp.get_buffer_area();
            let w = src.right - src.left;
            let h = src.bottom - src.top;
            let mut dst = Rect::new(rect.left, rect.top, rect.left.wrapping_add(w), rect.top.wrapping_add(h));
            match fmt.h_align {
                3 => {
                    dst.left = (rect.right - rect.left) / 2 - w / 2 + rect.left;
                    dst.right = dst.left.wrapping_add(w);
                }
                4 => {
                    dst.right = rect.right;
                    dst.left = rect.right.wrapping_sub(w);
                }
                _ => {}
            }
            match fmt.v_align {
                6 => {
                    dst.top = (rect.bottom - rect.top) / 2 - h / 2 + rect.top;
                    dst.bottom = dst.top.wrapping_add(h);
                }
                7 => {
                    dst.bottom = rect.bottom;
                    dst.top = rect.bottom.wrapping_sub(h);
                }
                _ => {}
            }
            if self.rd(|s| s.flags) & grid_flag::SEPARATE_BACKGROUNDS != 0 {
                clip.right = info.cell_area.right;
            }
            let Some(buf) = info.buffer.as_ref() else { return };
            if !buf.lock(LOCK_BLT) {
                return;
            }
            buf.blt(&*bmp, &src, &dst, Some(&clip));
            buf.unlock(LOCK_BLT);
        }
    }
}
