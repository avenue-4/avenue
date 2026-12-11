//! Metrics of WinTreeView: `RecalculateAll`, `FindTreeInfo`, the
//! scrollbars (Check/Create/Remove/Layout/UpdateScrollbarValues) and the
//! row hit test (`GetNodeAtCursorPosition`).

use framework::math::Rect;

use super::*;
use crate::controls::scrollbar::{self, WinScrollbarInterface};
use crate::controls::value_support as vs;
use crate::services;
use framework::cast::*;

impl WinTreeView {
    /// The scrollbar interface of a stored scrollbar window.
    fn with_scrollbar<R>(sb: Option<&WinRef>, f: impl FnOnce(&dyn WinScrollbarInterface) -> R) -> Option<R> {
        let w = sb?;
        let s = scrollbar::as_scrollbar(&**w)?;
        Some(f(s))
    }

    /// Rebuilds the rows and sizes the buffer to the widest row by the content height, at most one row more than the window; 1 x 1 without rows. Then updates the scrollbars, the blit rects and the visible row range.
    pub fn recalculate_all(&self) {
        self.part_mut(|s| &mut s.rows).clear();
        for n in self.nodes.borrow_mut().values_mut() {
            n.listed = false;
        }
        let mut max_width: u32 = 0;
        self.upd(|s| s.row_count = 0);
        self.find_tree_info(self.rd(|s| s.root), 0, &mut max_width);
        let a = self.win.area_to_draw_to();
        let rh = self.rd(|s| s.row_height);
        let height = a.bottom.wrapping_sub(a.top).cast_unsigned();
        let content = self.rd(|s| s.row_count).wrapping_mul(rh);
        // `cmovae`: the content height when it fits, else one row more than
        // the window.
        let buf_h = if height >= content { content } else { rh.wrapping_add(height) };
        let buffer = self.buffer.borrow().clone();
        if let Some(b) = &buffer
            && (max_width != b.width() || buf_h != b.height())
        {
            b.uninitialize();
            if self.rd(|s| s.row_count) == 0 {
                b.init(1, 1, 1);
            } else {
                b.init(max_width, buf_h, 1);
            }
        }
        self.check_for_scrollbars();
        self.update_scrollbar_values();
        if !self.rd(|s| s.has_hscroll) {
            self.upd(|s| s.scroll_x = 0);
        }
        let has_v = self.rd(|s| s.has_vscroll);
        if !has_v {
            self.upd(|s| s.first_row = 0);
            {
                let v = self.rd(|s| s.row_count).wrapping_sub(1);
                self.upd(|s| s.last_row = v);
            };
        }
        let sb = self.rd(|s| s.scrollbar_size);
        let mut w =
            (a.right.wrapping_sub(a.left).cast_unsigned()).wrapping_sub(self.rd(|s| s.gutter_x).wrapping_mul(2));
        if has_v {
            w = w.wrapping_sub(sb);
        }
        let mut h =
            (a.bottom.wrapping_sub(a.top).cast_unsigned()).wrapping_sub(self.rd(|s| s.gutter_y).wrapping_mul(2));
        if self.rd(|s| s.has_hscroll) {
            h = h.wrapping_sub(sb);
        }
        // `ja`: unsigned minimum with the buffer size.
        let (bw, bh) = buffer.as_ref().map_or((0, 0), |b| (b.width(), b.height()));
        if bw <= w {
            w = bw;
        }
        if bh <= h {
            h = bh;
        }
        {
            let v = Rect::new(0, 0, w.cast_signed(), h.cast_signed());
            self.upd(|s| s.src_rect = v);
        };
        let l = (a.left.cast_unsigned()).wrapping_add(self.rd(|s| s.gutter_x));
        let t = (a.top.cast_unsigned()).wrapping_add(self.rd(|s| s.gutter_y));
        {
            let v = Rect::new(
                l.cast_signed(),
                t.cast_signed(),
                l.wrapping_add(w).cast_signed(),
                t.wrapping_add(h).cast_signed(),
            );
            self.upd(|s| s.dst_rect = v);
        };
        // divl: a zero row height faults in the original.
        {
            let v = h.checked_div(rh).unwrap_or(0);
            self.upd(|s| s.rows_page = v);
        };
        // cvtsi2ss of the zero-extended values, roundss $0xa (ceil),
        // cvttss2si to 64 bits, stored as 32.
        let visible =
            vs::cvttss2si64((u64::from(h).to_f32_lossy() / u64::from(rh).to_f32_lossy()).ceil()).trunc::<u32>();
        self.upd(|s| s.rows_visible = visible);
        {
            let v = visible.wrapping_add(self.rd(|s| s.first_row)).wrapping_sub(1);
            self.upd(|s| s.last_row = v);
        };
        self.upd(|s| s.needs_recalc = false);
    }

    /// Lists the rows (the root only with `SHOW_ROOT`), numbers them, and measures the widest row: `(box + icon gutter + c) * (depth + 1) + 3` (3 for the root) plus the image column, the icon gutter and the text width, where `c` centres the box in the image column when ICONS is set. Collapsed nodes end the descent; the root's children are at the root's depth.
    pub(super) fn find_tree_info(&self, node: Option<i32>, depth: u32, max_width: &mut u32) {
        let Some(id) = node else { return };
        let Some((is_root, expanded, font, text, children)) =
            self.with_node(id, |n| (n.is_root, n.expanded, n.font.clone(), n.text.clone(), n.children.clone()))
        else {
            return;
        };
        if !is_root || WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT) {
            let row = self.rd(|s| s.row_count);
            self.with_node_mut(id, |n| {
                n.row = row;
                n.listed = true;
            });
            self.part_mut(|s| &mut s.rows).push(id);
        }
        let center = if WinTreeViewInterface::get_tv_flag(self, tv_flag::ICONS) {
            let (iw, bx) = (self.rd(|s| s.icon_width), self.rd(|s| s.box_size));
            if iw > bx { iw.wrapping_sub(bx) >> 1 } else { 0 }
        } else {
            0
        };
        let x = if is_root {
            if !WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT) {
                for c in children {
                    self.find_tree_info(Some(c), depth, max_width);
                }
                return;
            }
            3
        } else {
            let e = self.rd(|s| s.icon_gutter).wrapping_add(self.rd(|s| s.box_size)).wrapping_add(center);
            e.wrapping_mul(depth).wrapping_add(e).wrapping_add(3)
        };
        // The original asks GetTVFlag(4) again here and ignores the answer.
        WinTreeViewInterface::get_tv_flag(self, tv_flag::ICONS);
        let tw = font.as_ref().map_or(0, |f| f.get_string_width(text.as_bytes())).cast_unsigned();
        let width = tw.wrapping_add(x.wrapping_add(self.rd(|s| s.icon_width)).wrapping_add(self.rd(|s| s.icon_gutter)));
        if width > *max_width {
            *max_width = width;
        }
        {
            let v = self.rd(|s| s.row_count).wrapping_add(1);
            self.upd(|s| s.row_count = v);
        };
        if !expanded || children.is_empty() {
            return;
        }
        let d = (u32::from(!is_root)).wrapping_add(depth);
        for c in children {
            self.find_tree_info(Some(c), d, max_width);
        }
    }

    /// A horizontal scrollbar is shown when the buffer plus gutters is wider than the window, and a vertical one when more rows than fit. Each one's thickness can make the other necessary. Creates or removes them, then lays them out.
    pub fn check_for_scrollbars(&self) {
        self.upd(|s| s.has_hscroll = false);
        self.upd(|s| s.has_vscroll = false);
        let a = self.win.area_to_draw_to();
        let bw = self.buffer.borrow().as_ref().map_or(0, |b| b.width());
        let h_over = (a.left.wrapping_sub(a.right))
            .wrapping_add(bw.wrapping_add(self.rd(|s| s.gutter_x).wrapping_mul(2)).cast_signed());
        let avail =
            (a.bottom.wrapping_sub(a.top).cast_unsigned()).wrapping_sub(self.rd(|s| s.gutter_y).wrapping_mul(2));
        let rh = self.rd(|s| s.row_height);
        let fit =
            vs::cvttss2si64((u64::from(avail).to_f32_lossy() / u64::from(rh).to_f32_lossy()).floor()).trunc::<i32>();
        let mut v_over = (self.rd(|s| s.row_count).cast_signed()).wrapping_sub(fit);
        if h_over > 0 {
            self.create_horizontal_scrollbar();
            self.upd(|s| s.has_hscroll = true);
        }
        let no_v = if v_over > 0 {
            self.create_vertical_scrollbar();
            self.upd(|s| s.has_vscroll = true);
            false
        } else {
            !self.rd(|s| s.has_vscroll)
        };
        if self.rd(|s| s.has_hscroll) {
            if no_v {
                v_over = v_over.wrapping_add(vs::cvttss2si(
                    (u64::from(self.rd(|s| s.scrollbar_size)).to_f32_lossy() / u64::from(rh).to_f32_lossy()).ceil(),
                ));
                if v_over > 0 {
                    self.upd(|s| s.has_vscroll = true);
                }
            }
            self.create_horizontal_scrollbar();
        } else if !no_v && h_over.wrapping_add(self.rd(|s| s.scrollbar_size).cast_signed()) > 0 {
            self.upd(|s| s.has_hscroll = true);
            self.create_horizontal_scrollbar();
        } else {
            self.remove_horizontal_scrollbar();
        }
        if self.rd(|s| s.has_vscroll) {
            self.create_vertical_scrollbar();
        } else {
            self.remove_vertical_scrollbar();
        }
        self.layout_scrollbars();
    }

    /// Does nothing if a child with the ID already exists or without `WCM()`. Otherwise creates the scrollbar with zero position and size. A scrollbar without an image gets thickness 16 (set as height for horizontal, width for vertical); otherwise its height or width is the image's thickness. Then adds it as a child.
    fn create_scrollbar(&self, id: u32, direction: i32) {
        if WinInterface::child_exists_id(self, id) {
            return;
        }
        let Some(wcm) = services::wcm() else { return };
        let created = wcm.create_scrollbar(id, direction, 0, 0, 0);
        let slot = if direction == HSCROLLBAR_DIRECTION { &self.hscroll } else { &self.vscroll };
        *slot.borrow_mut() = created.clone();
        let Some(w) = created else { return };
        let Some(sb) = scrollbar::as_scrollbar(&*w) else { return };
        let mut rect = Rect::default();
        let mut image = None;
        let mut extra = 0;
        let has_image = WinScrollbarInterface::get_image(sb, &mut rect, &mut image, &mut extra);
        let sw = WinScrollbarInterface::as_igzwin(sb);
        if !has_image {
            self.upd(|s| s.scrollbar_size = DEFAULT_SCROLLBAR_SIZE);
            if direction == HSCROLLBAR_DIRECTION {
                sw.set_h(DEFAULT_SCROLLBAR_SIZE.cast_signed());
            } else {
                sw.set_w(DEFAULT_SCROLLBAR_SIZE.cast_signed());
            }
        } else if direction == HSCROLLBAR_DIRECTION {
            {
                let v = sw.get_h().cast_unsigned();
                self.upd(|s| s.scrollbar_size = v);
            };
        } else {
            {
                let v = sw.get_w().cast_unsigned();
                self.upd(|s| s.scrollbar_size = v);
            };
        }
        WinInterface::child_add(self, &w);
    }

    pub fn create_horizontal_scrollbar(&self) {
        self.create_scrollbar(HSCROLLBAR_ID, HSCROLLBAR_DIRECTION);
    }

    pub fn create_vertical_scrollbar(&self) {
        self.create_scrollbar(VSCROLLBAR_ID, VSCROLLBAR_DIRECTION);
    }

    /// Deletes the scrollbar from the child list, which destroys the window, then releases it and clears the stored reference.
    fn remove_scrollbar(&self, horizontal: bool) {
        let slot = if horizontal { &self.hscroll } else { &self.vscroll };
        let w = slot.borrow().clone();
        let Some(w) = w else { return };
        WinInterface::child_delete(self, &w);
        *slot.borrow_mut() = None;
    }

    pub fn remove_horizontal_scrollbar(&self) {
        self.remove_scrollbar(true);
    }

    pub fn remove_vertical_scrollbar(&self) {
        self.remove_scrollbar(false);
    }

    /// Places the vertical scrollbar on the right edge, as tall as the window (less the horizontal one's thickness), and the horizontal scrollbar along the bottom.
    pub fn layout_scrollbars(&self) {
        let a = self.win.area_to_draw_to();
        let sb = self.rd(|s| s.scrollbar_size).cast_signed();
        let v = self.vscroll.borrow().clone();
        if let Some(w) = v {
            let has_h = self.rd(|s| s.has_hscroll);
            let mut h = a.bottom.wrapping_sub(a.top);
            if has_h {
                h = h.wrapping_sub(sb);
            }
            w.set_h(h);
            w.win_move_to(a.right.wrapping_sub(a.left).wrapping_sub(sb), 0);
        }
        let hz = self.hscroll.borrow().clone();
        let Some(w) = hz else { return };
        let has_v = self.rd(|s| s.has_vscroll);
        let mut width = a.right.wrapping_sub(a.left);
        if has_v {
            width = width.wrapping_sub(sb);
        }
        w.set_w(width);
        w.win_move_to(0, a.bottom.wrapping_sub(a.top).wrapping_sub(sb));
    }

    /// Horizontal: range 0..(buffer width + gutters - window width, plus the vertical one's thickness), line and page count both set to that value, and the value clamped. Vertical: range 0..(rows - rows that fit, plus the rows the horizontal one covers), page count `(fit + rows - 1) / fit` (the range when not even one row fits), and the value clamped. Does nothing when the maximum is already correct.
    pub fn update_scrollbar_values(&self) {
        let a = self.win.area_to_draw_to();
        if self.rd(|s| s.has_hscroll) {
            let bw = self.buffer.borrow().as_ref().map_or(0, |b| b.width());
            let mut max = (bw.wrapping_add(self.rd(|s| s.gutter_x).wrapping_mul(2)).cast_signed())
                .wrapping_add(a.left.wrapping_sub(a.right));
            if self.rd(|s| s.has_vscroll) {
                max = max.wrapping_add(self.rd(|s| s.scrollbar_size).cast_signed());
            }
            let h = self.hscroll.borrow().clone();
            // The original calls through a null scrollbar when it could not
            // be created; the port skips it.
            Self::with_scrollbar(h.as_ref(), |sb| {
                let (_, cur_max) = sb.get_min_max();
                if cur_max != max {
                    sb.set_min_max(0, max);
                    sb.set_line_and_page_count(max.cast_unsigned(), max.cast_unsigned());
                    if sb.get_value() > max {
                        sb.set_value(max);
                    }
                }
            });
        }
        if !self.rd(|s| s.has_vscroll) {
            return;
        }
        let rh = self.rd(|s| s.row_height);
        let avail =
            (a.bottom.wrapping_sub(a.top).cast_unsigned()).wrapping_sub(self.rd(|s| s.gutter_y).wrapping_mul(2));
        let fit = avail.checked_div(rh).unwrap_or(0);
        let mut max = self.rd(|s| s.row_count).wrapping_sub(fit).cast_signed();
        if self.rd(|s| s.has_hscroll) {
            max = max.wrapping_add(vs::cvttss2si(
                (u64::from(self.rd(|s| s.scrollbar_size)).to_f32_lossy() / u64::from(rh).to_f32_lossy()).ceil(),
            ));
        }
        let v = self.vscroll.borrow().clone();
        let rows = self.rd(|s| s.row_count);
        Self::with_scrollbar(v.as_ref(), |sb| {
            let (_, cur_max) = sb.get_min_max();
            if cur_max == max {
                return;
            }
            sb.set_min_max(0, max);
            let pages = if rh <= avail {
                fit.wrapping_add(rows).wrapping_sub(1).checked_div(fit).unwrap_or(0)
            } else {
                max.cast_unsigned()
            };
            sb.set_line_and_page_count(max.cast_unsigned(), pages);
            if sb.get_value() <= max {
                return;
            }
            sb.set_value(max);
        });
    }

    /// Returns the node of the row under (x, y), given in window coordinates. The gutters are taken off, and the vertical scroll is added to the row index. Returns None outside the blit rect or past the last row on screen.
    pub fn get_node_at_cursor_position(&self, x: i32, y: i32) -> Option<i32> {
        let s = self.rd(|s| s.src_rect);
        let cx = x.wrapping_sub(self.rd(|s| s.gutter_x).cast_signed());
        if s.left > cx {
            return None;
        }
        let cy = y.wrapping_sub(self.rd(|s| s.gutter_y).cast_signed());
        if s.top > cy || s.right < cx || s.bottom < cy {
            return None;
        }
        let row = (cy.cast_unsigned()).checked_div(self.rd(|s| s.row_height))?;
        let first = self.rd(|s| s.first_row);
        if row > self.rd(|s| s.last_row).wrapping_sub(first) {
            return None;
        }
        // The original indexes the row vector without a bound check (the
        // last row on screen can be one past the end when scrolled to the
        // bottom); past the end is no node here.
        let index = first.wrapping_add(row) as usize;
        let id = self.part(|s| &s.rows).get(index).copied()?;
        // A row left from before a RemoveNode (not recalculated yet) is a
        // dangling pointer in the original.
        if !self.node_exists(id) {
            return None;
        }
        Some(id)
    }
}
