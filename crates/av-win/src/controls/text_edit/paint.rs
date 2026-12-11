//! Paints in order: the four text colours, the password string, the background (fill, tiled image or 3x3 edge), each visible line with its selection highlight, the caret line, then the focus outline.

use framework::math::Rect;

use super::string_helpers;
use super::util;
use super::*;
use framework::cast::*;

use crate::draw_support::{draw_blt_edge, draw_rectangle_outline};

/// `s[i]`, 0 past the end (the original reads the string's terminator).
fn byte_at(s: &[u8], i: u32) -> u8 {
    s.get(i as usize).copied().unwrap_or(0)
}

impl WinTextEditData {
    /// Paints the text edit. The display string is the text, or the password
    /// string in password mode (the selection then counted in glyphs). The
    /// draw context and buffer are the window members; the area is the
    /// area to draw to. Without a draw context, buffer or font, those calls
    /// are skipped here.
    pub fn on_paint(&self, this: &dyn WinTextEditInterface) -> bool {
        let fvl = self.rd(|s| s.first_visible_line).cast_unsigned();
        let last = fvl.wrapping_add(self.rd(|s| s.visible_lines).cast_unsigned());
        let focused = util::has_focus(this);
        let colors = self.rd(|s| s.colors);
        let c0 = this.convert_packed_rgb_to_native(colors[color_idx::TEXT as usize]);
        let c1 = this.convert_packed_rgb_to_native(colors[color_idx::BACKGROUND as usize]);
        let c4 = this.convert_packed_rgb_to_native(colors[color_idx::HIGHLIGHT_TEXT as usize]);
        let c5 = this.convert_packed_rgb_to_native(colors[color_idx::HIGHLIGHT_BACKGROUND as usize]);
        let (sel_a, sel_b, s) = if self.rd(|s| s.flags) & flag::PASSWORD_MODE != 0 {
            self.update_password_text();
            let text = self.text();
            let cp = self.rd(|s| s.code_page);
            let a = string_helpers::get_glyph_count_from_string(&text, self.rd(|s| s.sel_start), cp);
            let b = string_helpers::get_glyph_count_from_string(&text, self.rd(|s| s.sel_end), cp);
            (a, b, self.password_text())
        } else {
            (self.rd(|s| s.sel_start), self.rd(|s| s.sel_end), self.text())
        };
        let hsp = self.get_horizontal_scroll_pixels();
        let count = self.line_count() as u64;
        let end_line = if count >= u64::from(last) { last } else { count.trunc::<u32>() };
        let dc = this.win().draw_context_ref();
        let area = this.win().area_to_draw_to();

        if self.rd(|s| s.flags) & flag::OPAQUE != 0 {
            let image = self.background_image.borrow().clone();
            match image {
                Some(img) => {
                    let mut src = img.get_buffer_area();
                    if self.rd(|s| s.background_edge) {
                        let mut dst = area;
                        src.right /= 3;
                        src.bottom /= 3;
                        let vs = self.v_scrollbar.borrow().clone();
                        if let Some(vs) = vs {
                            dst.right = dst.right.wrapping_sub(vs.get_w());
                        }
                        let hs = self.h_scrollbar.borrow().clone();
                        if let Some(hs) = hs {
                            dst.bottom = dst.bottom.wrapping_sub(hs.get_h());
                        }
                        if let Some(dc) = &dc {
                            draw_blt_edge(&**dc, &img, &src, &dst, true);
                        }
                    } else if let Some(dc) = &dc {
                        dc.blt_tiled(&img, &src, &area, 0, 0);
                    }
                }
                None => {
                    if let Some(dc) = &dc {
                        dc.set_color(this.get_fill_color_rgb());
                        dc.fill(&area);
                    }
                }
            }
        }

        if self.rd(|s| s.visible_width) != 0 {
            let font = self.font_ref();
            let buffer = this.win().buffer_to_draw_to_ref();
            let lh = self.rd(|s| s.line_height).cast_signed();
            let gx = self.rd(|s| s.text_gutter_x).cast_signed();
            let gy = self.rd(|s| s.text_gutter_y).cast_signed();
            let width = |start: u32, len: u32| string_width(font.as_ref(), &s, start as usize, len);
            let draw = |x: i32, y: i32, start: u32, len: u32, fg: u32, bg: u32, clip: &Rect| {
                if let (Some(f), Some(b)) = (&font, &buffer) {
                    let st = (start as usize).min(s.len());
                    let e = st.saturating_add(len as usize).min(s.len());
                    f.draw_text_line(b, x, y, &s[st..e], fg, bg, Some(clip), None);
                }
            };
            let mut y = gy.wrapping_add(area.top);
            let sel_min = sel_a.min(sel_b);
            let sel_max = sel_a.max(sel_b);
            let mut line = fvl;
            while line < end_line {
                let mut xbase = gx.wrapping_add(area.left);
                let has_hs = self.h_scrollbar.borrow().is_some();
                let (start, end) =
                    if !has_hs && self.rd(|s| s.flags) & (flag::SINGLE_LINE | flag::WRAPPED) == flag::WRAPPED {
                        let st = self.line_start(line);
                        let n = this.get_character_count_of_line(line);
                        (st, st.wrapping_add(n))
                    } else {
                        let (st, e, xoff) = self.get_horizontal_line_metrics(this, line, hsp.cast_unsigned());
                        xbase = xbase.wrapping_add(xoff);
                        (st, e)
                    };
                let n = end.wrapping_sub(start);
                if n != 0 {
                    // The character tested is the one at `end` (the first of
                    // the next line), not the line's last one: the original
                    // does so.
                    let vis = n.wrapping_sub(u32::from(byte_at(&s, end) == b'\n'));
                    let lim = start.wrapping_add(vis);
                    let mut sel_e: u32 = 0;
                    let mut sel_s: u32 = 0;
                    if self.rd(|s| s.sel_start) != self.rd(|s| s.sel_end) && sel_max > start && sel_min < lim {
                        sel_s = if (start.cast_signed()) < (sel_min.cast_signed()) { sel_min } else { start };
                        sel_e = if (sel_max.cast_signed()) > (lim.cast_signed()) { lim } else { sel_max };
                    }
                    let mut clip = area;
                    let vs = self.v_scrollbar.borrow().clone();
                    if let Some(vs) = vs {
                        clip.right = clip.right.wrapping_sub(vs.get_w());
                    }
                    let hs = self.h_scrollbar.borrow().clone();
                    if let Some(hs) = hs {
                        clip.bottom = clip.bottom.wrapping_sub(hs.get_h());
                    }
                    clip.left = clip.left.wrapping_add(gx);
                    clip.right = clip.right.wrapping_sub(gx);
                    clip.top = clip.top.wrapping_add(gy);
                    clip.bottom = clip.bottom.wrapping_sub(gy);
                    let draw_selection = sel_s <= end
                        && sel_e > start
                        && sel_e != sel_s
                        && (focused || self.rd(|s| s.flags) & flag::SHOW_SELECTION_UNFOCUSED != 0);
                    if draw_selection {
                        let w = width(start, vis);
                        if sel_s <= start && sel_e >= lim {
                            if let Some(dc) = &dc {
                                dc.set_color(colors[color_idx::HIGHLIGHT_FILL as usize]);
                                dc.fill(&Rect::new(xbase, y, xbase.wrapping_add(w), y.wrapping_add(lh)));
                            }
                            draw(xbase, y, start, vis, c4, c5, &clip);
                        } else {
                            draw(xbase, y, start, vis, c0, c1, &clip);
                            let off = if sel_s.wrapping_sub(start) != 0 {
                                width(start, sel_s.wrapping_sub(start))
                            } else {
                                0
                            };
                            let w2 = width(sel_s, sel_e.wrapping_sub(sel_s));
                            let x0 = xbase.wrapping_add(off);
                            if let Some(dc) = &dc {
                                dc.set_color(colors[color_idx::HIGHLIGHT_FILL as usize]);
                                dc.fill(&Rect::new(x0, y, x0.wrapping_add(w2), y.wrapping_add(lh)));
                            }
                            draw(x0, y, sel_s, sel_e.wrapping_sub(sel_s), c4, c5, &clip);
                        }
                    } else {
                        draw(xbase, y, start, vis, c0, c1, &clip);
                    }
                }
                y = y.wrapping_add(lh);
                line = line.wrapping_add(1);
            }

            if self.rd(|s| s.caret_on) && focused {
                let line = self.rd(|s| s.line);
                let vl = self.rd(|s| s.visible_lines).cast_unsigned();
                if line >= fvl && line < fvl.wrapping_add(vl) {
                    let ls = if self.line_count() != 0 { self.line_start(line) } else { 0 };
                    let x = area.left.wrapping_sub(hsp).wrapping_add(gx).wrapping_add(string_width(
                        font.as_ref(),
                        &s,
                        ls as usize,
                        self.rd(|s| s.column),
                    ));
                    if x >= gx.wrapping_add(area.left) {
                        let th: i32 = if (self.rd(|s| s.line_height)) < 24 { 1 } else { 2 };
                        let mut x = x;
                        if x >= area.right && self.rd(|s| s.flags) & flag::WRAPPED != 0 {
                            x = area.right.wrapping_sub(gx).wrapping_sub(th);
                        }
                        if x < area.right.wrapping_sub(gx) {
                            let top = (line.wrapping_sub(fvl).cast_signed())
                                .wrapping_mul(lh)
                                .wrapping_add(gy.wrapping_add(area.top));
                            let y0 = if top > area.top { top } else { area.top.wrapping_add(1) };
                            let bottom = top.wrapping_add(lh);
                            let y1 = if bottom <= area.bottom.wrapping_sub(1) {
                                bottom
                            } else {
                                area.bottom.wrapping_sub(1)
                            };
                            if let Some(dc) = &dc {
                                dc.set_color(colors[color_idx::CARET as usize]);
                                dc.set_line_thickness(th.to_f32_lossy());
                                dc.line(x, y0, x, y1);
                                dc.set_line_thickness(1.0);
                            }
                        }
                    }
                }
            }
        }

        if self.rd(|s| s.flags) & flag::OUTLINE != 0
            && focused
            && let Some(dc) = &dc
        {
            draw_rectangle_outline(&**dc, &area, colors[color_idx::OUTLINE as usize], 1);
        }
        true
    }

    /// Only in Avenue (live play): [`Self::on_paint`] is pure while the edit is not focused (focused, the caret
    /// blinks on a timer) and not in password mode (the paint rebuilds the password string). Then hashes
    /// everything it reads: the text and its line starts, the scroll (first line, first character, pixels), the
    /// selection, the caret position, the flags, the colours, the gutters and visible size, the line height, the
    /// background image and its mode, the font, the scrollbars' sizes and the fill colour (and every other
    /// setting kept with them).
    pub fn paint_state(&self, this: &dyn WinTextEditInterface, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        if util::has_focus(this) || self.rd(|s| s.flags) & flag::PASSWORD_MODE != 0 {
            return false;
        }
        self.rd(|s| {
            (s.password_char, s.line, s.column, s.index, s.sel_start, s.sel_end, s.flags, s.code_page).hash(h);
            (s.text_gutter_x, s.text_gutter_y, s.visible_width, s.visible_height, s.visible_lines).hash(h);
            (s.first_visible_line, s.remembered_x, s.first_visible_char, s.h_scroll_pixels, s.background_edge).hash(h);
            (s.max_undo_levels, s.font_style, s.colors, s.line_height, s.max_text).hash(h);
            paint_hash::rect(&s.v_scroll_image_rect, h);
            paint_hash::rect(&s.h_scroll_image_rect, h);
            (s.double_click_ms, s.caret_period, s.caret_on).hash(h);
        });
        self.text.borrow().hash(h);
        self.lines.borrow().hash(h);
        self.composing.borrow().hash(h);
        paint_hash::buffer(self.background_image.borrow().as_ref(), h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        for sb in [&self.v_scrollbar, &self.h_scrollbar] {
            sb.borrow().as_ref().map(|w| (w.get_w(), w.get_h())).hash(h);
        }
        this.get_fill_color_rgb().hash(h);
        true
    }
}
