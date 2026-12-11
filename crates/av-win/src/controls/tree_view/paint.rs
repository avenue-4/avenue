//! Painting for the tree view: `Paint`, `DrawNode` (lines and boxes) and `DrawItem` (image, highlight and text).

use std::rc::Rc;

use framework::math::Rect;

use super::*;
use crate::draw::BufferInterface;
use crate::draw_support::draw_rectangle_outline_buffer;
use framework::cast::*;

impl WinTreeView {
    /// Recalculates the layout when needed. With the BACKGROUND flag, the target area is first filled with the background colour, and if there are no rows that fill is all that happens.
    /// Otherwise a marked selection is pruned, the off-screen buffer is filled with the background (locked for background use when BACKGROUND is set), the tree is drawn from the root, and the visible part of the buffer, shifted by the horizontal scroll, is blitted to the destination rect.
    pub(super) fn paint_impl(&self) -> bool {
        if self.rd(|s| s.needs_recalc) {
            self.recalculate_all();
        }
        let dc = self.win.draw_context_ref();
        if WinTreeViewInterface::get_tv_flag(self, tv_flag::BACKGROUND)
            && let Some(dc) = &dc
        {
            dc.set_color(self.rd(|s| s.background_color));
            dc.fill(&self.win.area_to_draw_to());
        }
        if self.rd(|s| s.row_count) == 0 {
            return true;
        }
        if self.rd(|s| s.selection_dirty) {
            self.update_selection_list();
            self.upd(|s| s.selection_dirty = false);
        }
        let buffer = self.buffer.borrow().clone();
        if WinTreeViewInterface::get_tv_flag(self, tv_flag::BACKGROUND)
            && let Some(b) = &buffer
            && b.lock(lock::FILL)
        {
            let area = b.get_buffer_area();
            b.fill(self.rd(|s| s.background_color), &area, None);
            b.unlock(lock::FILL);
        }
        let mut row = 0u32;
        let mut lines: Vec<bool> = Vec::new();
        self.draw_node(self.rd(|s| s.root), &mut row, 0, &mut lines, false);
        let mut src = self.rd(|s| s.src_rect);
        let sx = self.rd(|s| s.scroll_x);
        src.left = src.left.wrapping_add(sx);
        src.right = src.right.wrapping_add(sx);
        if let (Some(dc), Some(b)) = (&dc, &buffer) {
            dc.blt(b, &src, &self.rd(|s| s.dst_rect));
        }
        true
    }

    /// Draws one node and, when it is expanded, its children. `lines[i]` says whether depth `i` still has siblings below, which draws a vertical line through this row. `is_last` says whether the node is the last of its siblings.
    /// Rows above the first one on screen are skipped but still counted. The descent stops after the last row on screen, though the root's direct children are all visited.
    /// All coordinates are unsigned, so a box wider than the image column would wrap the centring offset.
    pub(super) fn draw_node(&self, node: Option<i32>, row: &mut u32, depth: u32, lines: &mut Vec<bool>, is_last: bool) {
        let Some(id) = node else { return };
        let Some((is_root, expanded, child_count, children)) = self.with_node_mut(id, |n| {
            n.has_icon_rect = false;
            n.has_box_rect = false;
            n.has_text_rect = false;
            (n.is_root, n.expanded, n.child_count, n.children.clone())
        }) else {
            return;
        };
        let bx = self.rd(|s| s.box_size);
        let center = if WinTreeViewInterface::get_tv_flag(self, tv_flag::ICONS) {
            self.rd(|s| s.icon_width).wrapping_sub(bx) >> 1
        } else {
            0
        };
        let rh = self.rd(|s| s.row_height);
        let buf = self.buffer.borrow().clone();
        let (color, thickness) = (self.rd(|s| s.line_color), self.rd(|s| s.line_thickness));
        let line = |x1: u32, y1: u32, x2: u32, y2: u32| {
            if let Some(b) = &buf {
                b.draw_line(x1.cast_signed(), y1.cast_signed(), x2.cast_signed(), y2.cast_signed(), color, thickness);
            }
        };
        let lock = |flags: u32| buf.as_ref().is_some_and(|b| b.lock(flags));
        let unlock = |flags: u32| {
            if let Some(b) = &buf {
                b.unlock(flags);
            }
        };
        let x: u32;
        let y: u32;
        let indent: u32;
        if is_root {
            if !WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT) {
                // The hidden root: its children at its own depth.
                let mut k = 1i32.wrapping_sub(child_count);
                for c in children {
                    let last = k == 0;
                    lines.push(!last);
                    self.draw_node(Some(c), row, depth, lines, last);
                    lines.pop();
                    k = k.wrapping_add(1);
                }
                return;
            }
            x = 0;
            indent = 0;
            y = 0;
        } else {
            x = bx
                .wrapping_add(center)
                .wrapping_add(self.rd(|s| s.icon_gutter))
                .wrapping_mul(depth)
                .wrapping_add(center);
            let first = self.rd(|s| s.first_row);
            y = rh.wrapping_mul(row.wrapping_sub(first));
            if *row >= first {
                if WinTreeViewInterface::get_tv_flag(self, tv_flag::LINES) {
                    // The vertical lines of the ancestors that have siblings
                    // below.
                    for (i, &has_more) in lines.iter().enumerate() {
                        let i = i.trunc::<u32>();
                        if depth != i && has_more {
                            let step = bx.wrapping_add(center).wrapping_add(self.rd(|s| s.icon_gutter));
                            if lock(lock::LINE) {
                                let lx = (bx >> 1).wrapping_add(center).wrapping_add(step.wrapping_mul(i));
                                line(lx, y, lx, rh.wrapping_add(y));
                                unlock(lock::LINE);
                            }
                        }
                    }
                    let box_top = (rh.wrapping_sub(bx) >> 1).wrapping_add(y);
                    if child_count == 0 {
                        // A leaf: the connector through the box area.
                        if lock(lock::LINE) {
                            let half = bx >> 1;
                            let mid_y = box_top.wrapping_add(half);
                            let mid_x = half.wrapping_add(x);
                            line(mid_x, mid_y, bx.wrapping_add(x), mid_y);
                            let show_root = WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT);
                            if show_root || (!WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT) && *row != 0)
                            {
                                line(mid_x, box_top, mid_x, mid_y);
                            }
                            if !is_last {
                                line(mid_x, mid_y, mid_x, bx.wrapping_add(box_top));
                            }
                            let bx2 = self.rd(|s| s.box_size);
                            let half2 = bx2 >> 1;
                            let icons = WinTreeViewInterface::get_tv_flag(self, tv_flag::ICONS);
                            let x1 = bx2.wrapping_add(x);
                            let ly = half2.wrapping_add(box_top);
                            let mut x2 = self.rd(|s| s.icon_gutter).wrapping_add(x1);
                            if !icons {
                                x2 = x2.wrapping_add(self.rd(|s| s.box_size));
                            }
                            line(x1, ly, x2, ly);
                            let show_root = WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT);
                            if show_root || (!WinTreeViewInterface::get_tv_flag(self, tv_flag::SHOW_ROOT) && *row != 0)
                            {
                                let vx = half2.wrapping_add(x);
                                line(vx, y, vx, box_top);
                            }
                            if !is_last {
                                let vx = half2.wrapping_add(x);
                                line(vx, box_top.wrapping_add(self.rd(|s| s.box_size)), vx, rh.wrapping_add(y));
                            }
                            unlock(lock::LINE);
                        }
                    } else {
                        // A parent: the box, its minus and, collapsed, the
                        // plus.
                        if lock(lock::RECT) {
                            let r = Rect::new(
                                x.cast_signed(),
                                box_top.cast_signed(),
                                bx.wrapping_add(x).cast_signed(),
                                bx.wrapping_add(box_top).cast_signed(),
                            );
                            if let Some(b) = &buf {
                                draw_rectangle_outline_buffer(&**b, &r, color, thickness);
                            }
                            unlock(lock::RECT);
                            self.with_node_mut(id, |n| {
                                n.box_rect = r;
                                n.has_box_rect = true;
                            });
                        }
                        let half = bx >> 1;
                        let shorter = half.wrapping_sub(1);
                        // The sign's length: half - 1 or half by the parity
                        // of the size and of its half (btl $1 / testb $1).
                        let half_odd = half & 1 != 0;
                        let node_x = if half_odd { half } else { shorter };
                        let node_y = if half_odd { shorter } else { half };
                        let len = if bx & 1 == 0 { node_x } else { node_y };
                        let inset = bx.wrapping_sub(len) >> 1;
                        if lock(lock::LINE) {
                            let x1 = inset.wrapping_add(x);
                            let ly = half.wrapping_add(box_top);
                            line(x1, ly, x1.wrapping_add(len), ly);
                            unlock(lock::LINE);
                        }
                        if !expanded && lock(lock::LINE) {
                            let vx = half.wrapping_add(x);
                            let y1 = inset.wrapping_add(box_top);
                            line(vx, y1, vx, len.wrapping_add(y1));
                            unlock(lock::LINE);
                        }
                    }
                }
                indent = self.rd(|s| s.box_size).wrapping_add(self.rd(|s| s.icon_gutter));
            } else {
                indent = 0;
            }
        }
        if *row >= self.rd(|s| s.first_row) {
            if WinTreeViewInterface::get_tv_flag(self, tv_flag::LINES)
                && child_count != 0
                && expanded
                && lock(lock::LINE)
            {
                // The line from the image down to the children.
                let half_row = self.rd(|s| s.row_height) >> 1;
                let lx = (self.rd(|s| s.box_size) >> 1).wrapping_add(center.wrapping_add(x).wrapping_add(indent));
                let y1 = half_row.wrapping_add(y);
                line(lx, y1, lx, half_row.wrapping_add(y1));
                unlock(lock::LINE);
            }
            if let Some(b) = &buf {
                self.draw_item(b, id, indent.wrapping_add(x).cast_signed(), y.cast_signed());
            }
        }
        *row = row.wrapping_add(1);
        if *row > self.rd(|s| s.last_row) || !expanded || child_count == 0 {
            return;
        }
        let d = (u32::from(!is_root)).wrapping_add(depth);
        let mut k = 1i32.wrapping_sub(child_count);
        for c in children {
            let last = k == 0;
            lines.push(!last);
            self.draw_node(Some(c), row, d, lines, last);
            lines.pop();
            k = k.wrapping_add(1);
        }
    }

    /// Draws at (x, y) of `buf`. With ICONS, the node's image is centred in the image column and the row, and its rectangle is recorded. The image is the expanded-with-children or normal variant, or the selected variant when the node is selected and one is set.
    /// The text follows the image column and the icon gutter. A selected node gets the highlight fill and the drop marker. Its text rect uses the mean of default colour 1 and the highlight, and a highlight bar spans the full buffer width across the top quarter of the row. Selected text uses colours 2 and 3; otherwise colours 0 and 1.
    /// The text rect is recorded only when drawing into the tree view's own buffer.
    pub fn draw_item(&self, buf: &Rc<dyn BufferInterface>, id: i32, x: i32, y: i32) {
        let x = x.cast_unsigned();
        let y = y.cast_unsigned();
        let Some((expanded, child_count, selected, icons, font, text, colors)) = self.with_node(id, |n| {
            (n.expanded, n.child_count, n.selected, n.icons, n.font.clone(), n.text.clone(), n.text_colors)
        }) else {
            return;
        };
        let rh = self.rd(|s| s.row_height);
        if WinTreeViewInterface::get_tv_flag(self, tv_flag::ICONS) {
            let mut image = if expanded && child_count != 0 { icons[2] } else { icons[0] };
            if selected {
                let alt = if expanded && child_count != 0 { icons[3] } else { icons[1] };
                if alt != -1 {
                    image = alt;
                }
            }
            if image != -1 {
                // An index past the list reads past the vector in the
                // original; here it draws no image.
                let img = self.images.borrow().get(image.wrap::<usize>()).cloned();
                if let Some(img) = img {
                    let src = img.rect;
                    if buf.lock(lock::BLT) {
                        let w = src.right.wrapping_sub(src.left).cast_unsigned();
                        let h = src.bottom.wrapping_sub(src.top).cast_unsigned();
                        let l = (self.rd(|s| s.icon_width).wrapping_sub(w) >> 1).wrapping_add(x);
                        let t = (rh.wrapping_sub(h) >> 1).wrapping_add(y);
                        let dst = Rect::new(
                            l.cast_signed(),
                            t.cast_signed(),
                            l.wrapping_add(w).cast_signed(),
                            t.wrapping_add(h).cast_signed(),
                        );
                        // A slot without a buffer blits null in the original.
                        if let Some(s) = &img.buffer {
                            buf.blt(&**s, &src, &dst, None);
                        }
                        buf.unlock(lock::BLT);
                        self.with_node_mut(id, |n| {
                            n.icon_rect = dst;
                            n.has_icon_rect = true;
                        });
                    }
                }
            }
        }
        let tx = self.rd(|s| s.icon_gutter).wrapping_add(x.wrapping_add(self.rd(|s| s.icon_width)));
        let tw = font.as_ref().map_or(0, |f| f.get_string_width(text.as_bytes())).cast_unsigned();
        let rect = Rect::new(
            tx.cast_signed(),
            y.cast_signed(),
            tx.wrapping_add(tw).wrapping_add(3).cast_signed(),
            rh.wrapping_add(y).cast_signed(),
        );
        let (fg, bg) = if selected {
            if buf.lock(lock::FILL) {
                let highlight = self.rd(|s| s.default_text_colors[3]);
                if self.rd(|s| s.drop_above) {
                    let (r1, g1, b1) = buf.convert_native_value_to_rgb(self.rd(|s| s.default_text_colors[1]));
                    let (r2, g2, b2) = buf.convert_native_value_to_rgb(highlight);
                    let mixed = buf.convert_rgb_value_to_native(
                        ((u32::from(r1) + u32::from(r2)) >> 1).trunc::<u8>(),
                        ((u32::from(g1) + u32::from(g2)) >> 1).trunc::<u8>(),
                        ((u32::from(b1) + u32::from(b2)) >> 1).trunc::<u8>(),
                    );
                    buf.fill_all(mixed, Some(&rect));
                    let mut bar = rect;
                    // `imull $3; leal 2(...); sarl $2`: the top quarter.
                    bar.bottom = rect.bottom.wrapping_add(rect.top.wrapping_mul(3)).wrapping_add(2) >> 2;
                    bar.left = buf.get_buffer_area().left;
                    bar.right = buf.get_buffer_area().right;
                    buf.fill_all(highlight, Some(&bar));
                } else {
                    buf.fill_all(highlight, Some(&rect));
                }
                buf.unlock(lock::FILL);
            }
            (colors[2], colors[3])
        } else {
            (colors[0], colors[1])
        };
        // DrawTextLine(target, x, y, text, len, colour, colour, null, null);
        // the original has no null check on the font.
        if let Some(f) = &font {
            f.draw_text_line(
                buf,
                tx.wrapping_add(3).cast_signed(),
                y.wrapping_add(1).cast_signed(),
                text.as_bytes(),
                fg,
                bg,
                None,
                None,
            );
        }
        let own = self.buffer.borrow().as_ref().is_some_and(|b| Rc::ptr_eq(b, buf));
        if own {
            self.with_node_mut(id, |n| {
                n.text_rect = rect;
                n.has_text_rect = true;
            });
        }
    }
}
