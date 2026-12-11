//! The layout and drawing of the element tree: the draw context and the layout, post-layout, draw and inline-element methods of every element type.
//! The draw context keeps a list of shared references to inline elements while its callers walk the same tree. The layout state of the elements lives in `Cell`/`RefCell` fields (`elements.rs`), so the order of operations is preserved without aliasing `&mut`.

use super::elements::{ColumnInfo, ElementData, HTMLElement, HtmlEnv, RenderArea};
use super::shared::html_backspace;
use crate::draw::BufferInterface;
use framework::cast::*;
use framework::math::Rect;
use std::rc::Rc;

/// The y limit the table cells push their margins with (0x3fffffff).
const NO_LIMIT: i32 = 0x3fff_ffff;

/// `cHTMLDrawContext::tLeftMarginStackItem` (16 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeftMarginItem {
    /// +0 1 for `ChangeLeftMargin` (popped by `IncrementCurrentDrawY`), 0 for `PushLeftMargin`
    pub kind: i32,
    /// +4 the y at which the margin ends
    pub y_limit: i32,
    /// +8 the saved left margin
    pub left: i32,
    /// The saved hanging left margin
    pub hang: i32,
}

/// `cHTMLDrawContext::tRightMarginStackItem` (8 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RightMarginItem {
    /// +0 the y at which the margin ends
    pub y_limit: i32,
    /// +4 the saved right margin
    pub right: i32,
}

/// The HTML window keeps one of these. The copy the table code makes (a plain copy of the struct,
/// plus the list and the two vectors) is `Clone`.
#[derive(Clone)]
pub struct DrawContext<'a> {
    /// The framework calls and the window: what the elements ask of the framework.
    pub env: &'a dyn HtmlEnv,
    /// The buffer drawn to
    pub target: Option<Rc<dyn BufferInterface>>,
    /// The window area on the buffer (screen coordinates)
    pub screen: Rect,
    /// The visible part of the document (document coordinates)
    pub doc: Rect,
    /// The current line's height
    pub line_height: i32,
    /// The current line's ascent
    pub line_ascent: i32,
    /// The pen's horizontal position
    pub x: i32,
    /// The pen's vertical position
    pub y: i32,
    /// The background colour (an IMG without bitmap is filled with it)
    pub bg_color: u32,
    /// The left margin
    pub left: i32,
    /// The left margin of the next lines (hanging indent)
    pub hang_left: i32,
    /// The right margin
    pub right: i32,
    /// The inline elements of the line being built
    pub inline: Vec<&'a HTMLElement>,
    pub left_stack: Vec<LeftMarginItem>,
    pub right_stack: Vec<RightMarginItem>,
}

impl<'a> DrawContext<'a> {
    /// Starts with every field zeroed.
    pub fn new(env: &'a dyn HtmlEnv) -> Self {
        DrawContext {
            env,
            target: None,
            screen: Rect::default(),
            doc: Rect::default(),
            line_height: 0,
            line_ascent: 0,
            x: 0,
            y: 0,
            bg_color: 0,
            left: 0,
            hang_left: 0,
            right: 0,
            inline: Vec::new(),
            left_stack: Vec::new(),
            right_stack: Vec::new(),
        }
    }

    /// A change of output style ends the line; the element is queued and the full lines are rendered.
    pub fn attach_inline_element(&mut self, e: &'a HTMLElement) {
        if let Some(last) = self.inline.last()
            && last.inline_output_style() != e.inline_output_style()
        {
            self.render_line_elements(true);
        }
        self.inline.push(e);
        self.render_line_elements(false);
    }

    pub fn render_line_elements(&mut self, force: bool) {
        while !self.inline.is_empty() {
            // drop the finished elements at the head
            while let Some(&e) = self.inline.first() {
                if !e.skip_white_spaces() {
                    break;
                }
                self.inline.remove(0);
            }
            if self.inline.is_empty() {
                return;
            }
            let mut rem = 0;
            let fits = self.compute_current_line_height_and_width(&mut rem);
            if !fits && !force {
                return;
            }
            let align = self.inline[0].inline_output_style();
            if rem < 0 {
                rem = 0;
            }
            match align {
                0 => self.x = self.left,
                1 => self.x = ((rem.cast_unsigned()) >> 1).cast_signed() + self.left,
                2 => self.x = rem + self.left,
                _ => {}
            }
            let mut i = 0;
            while i < self.inline.len() {
                let e = self.inline[i];
                if e.render_one_line(self) {
                    self.inline.remove(i);
                } else {
                    i += 1;
                }
                if self.x >= self.right {
                    break;
                }
            }
            if self.line_height > 0 {
                let h = self.line_height;
                self.increment_current_draw_y(h);
                self.x = self.left;
                self.line_height = 0;
                self.line_ascent = 0;
            }
        }
    }

    pub fn change_left_margin(&mut self, left: i32, y_limit: i32) {
        self.left_stack.push(LeftMarginItem { kind: 1, y_limit, left: self.left, hang: self.hang_left });
        self.left = left;
        self.hang_left = left;
    }

    pub fn change_right_margin(&mut self, right: i32, y_limit: i32) {
        self.right_stack.push(RightMarginItem { y_limit, right: self.right });
        self.right = right;
    }

    pub fn begin_hanging_indent(&mut self) {
        let mut w = 0;
        self.compute_current_line_height_and_width(&mut w);
        self.hang_left = self.right - w;
    }

    /// Grows the line height and ascent over the queued elements and takes their widths off the line; returns true when one of them fills it.
    pub fn compute_current_line_height_and_width(&mut self, w: &mut i32) -> bool {
        *w = self.right - self.left;
        for i in 0..self.inline.len() {
            let e = self.inline[i];
            let (asc, h) = e.inline_get_height(self.env);
            if self.line_ascent < asc {
                self.line_ascent = asc;
            }
            if self.line_height < h {
                self.line_height = h;
            }
            let mut used = 0;
            let mut fits = e.calculate_width_that_fits_in_line(self.env, *w, &mut used, false);
            *w = w.wrapping_sub(used);
            if used == 0
                && fits
                && self.left_stack.last().is_none_or(|m| m.y_limit >= NO_LIMIT)
                && self.right_stack.last().is_none_or(|m| m.y_limit >= NO_LIMIT)
                && i == 0
            {
                fits = e.calculate_width_that_fits_in_line(self.env, *w, &mut used, true);
                *w = w.wrapping_sub(used);
            }
            if fits {
                return true;
            }
        }
        false
    }

    pub fn document_rect_to_screen_rect(&self, r: &Rect) -> Rect {
        Rect {
            left: r.left.wrapping_sub(self.doc.left).wrapping_add(self.screen.left),
            top: r.top.wrapping_sub(self.doc.top).wrapping_add(self.screen.top),
            right: r.right.wrapping_sub(self.doc.left).wrapping_add(self.screen.left),
            bottom: r.bottom.wrapping_sub(self.doc.top).wrapping_add(self.screen.top),
        }
    }

    pub fn document_pt_to_screen_pt(&self, x: i32, y: i32) -> (i32, i32) {
        (
            self.screen.left.wrapping_add(x.wrapping_sub(self.doc.left)),
            self.screen.top.wrapping_add(y.wrapping_sub(self.doc.top)),
        )
    }

    pub fn screen_rect_to_document_rect(&self, r: &Rect) -> Rect {
        Rect {
            left: r.left.wrapping_sub(self.screen.left).wrapping_add(self.doc.left),
            top: r.top.wrapping_sub(self.screen.top).wrapping_add(self.doc.top),
            right: r.right.wrapping_sub(self.screen.left).wrapping_add(self.doc.left),
            bottom: r.bottom.wrapping_sub(self.screen.top).wrapping_add(self.doc.top),
        }
    }

    /// Moves to the next line; floated margins that end above the new y are restored.
    pub fn increment_current_draw_y(&mut self, dy: i32) {
        self.y = self.y.wrapping_add(dy);
        let y = self.y;
        self.line_height = 0;
        self.line_ascent = 0;
        self.left = self.hang_left;
        while let Some(m) = self.left_stack.last().copied() {
            if m.kind == 0 || m.y_limit > y {
                break;
            }
            self.left = m.left;
            self.hang_left = m.hang;
            self.left_stack.pop();
        }
        while let Some(m) = self.right_stack.last().copied() {
            if m.y_limit > y {
                break;
            }
            self.right = m.right;
            self.right_stack.pop();
        }
    }

    pub fn init_for_fresh_painting(&mut self) {
        self.line_height = 0;
        self.line_ascent = 0;
        self.x = self.screen.left;
        self.y = self.screen.top.wrapping_sub(self.doc.top);
        let l = self.screen.left.wrapping_sub(self.doc.left);
        self.left = l;
        self.hang_left = l;
        self.right = self.screen.right.wrapping_sub(self.doc.left);
    }

    /// The rect must meet the visible document; with `whole`, it must lie inside it (or cover it all).
    pub fn is_object_visible(&self, r: &Rect, whole: bool) -> bool {
        let d = &self.doc;
        if !(r.right > d.left && r.left < d.right && r.bottom > d.top && r.top < d.bottom) {
            return false;
        }
        let c = Rect {
            left: if r.left > d.left { r.left } else { d.left },
            top: if r.top > d.top { r.top } else { d.top },
            right: if r.right < d.right { r.right } else { d.right },
            bottom: if r.bottom < d.bottom { r.bottom } else { d.bottom },
        };
        if !whole || c == *r {
            return true;
        }
        c == *d
    }

    pub fn pop_left_margin(&mut self) {
        if let Some(m) = self.left_stack.pop() {
            self.left = m.left;
            self.hang_left = m.hang;
        }
    }

    pub fn push_left_margin(&mut self, left: i32) {
        self.left_stack.push(LeftMarginItem { kind: 0, y_limit: 0, left: self.left, hang: self.hang_left });
        self.left = left;
        self.hang_left = left;
    }
}

impl HTMLElement {
    fn text(&self) -> &super::elements::TextSegment {
        match &self.data {
            ElementData::Text(t) => t,
            _ => unreachable!("not a cHTMLTextSegment"),
        }
    }

    fn is_hanging_indent(&self) -> bool {
        matches!(self.data, ElementData::HangingIndent)
    }

    // ---- cHTMLInlineElement (cHTMLTextSegment and cHTMLIMG) ----

    /// Returns the element's output style; text segments and images each provide their own.
    pub fn inline_output_style(&self) -> i32 {
        self.output_style()
    }

    /// Returns the ascent and height of the element. For text, height is the larger of the line height and the character height, and ascent is the smaller of the size above the baseline and that height. Images provide their own.
    pub fn inline_get_height(&self, env: &dyn HtmlEnv) -> (i32, i32) {
        match &self.data {
            ElementData::Text(_) => self.text_get_height(env),
            _ => self.img_get_height(),
        }
    }

    fn text_get_height(&self, _env: &dyn HtmlEnv) -> (i32, i32) {
        let t = self.text();
        // the original calls through the font without a check
        let Some(f) = &t.font else { return (0, 0) };
        let mut h = f.line_height();
        let ch = f.char_height();
        if h < ch {
            h = ch;
        }
        let a = f.above_baseline();
        (if a <= h { a } else { h }, h)
    }

    /// Calculates the width that fits in the line, dispatching on the element's kind.
    pub fn calculate_width_that_fits_in_line(&self, env: &dyn HtmlEnv, w: i32, used: &mut i32, force: bool) -> bool {
        match &self.data {
            ElementData::Text(_) => self.text_calculate_width(env, w, used, force),
            ElementData::Img { width, .. } => {
                let iw = (*width).cast_signed();
                if iw > w && !force {
                    *used = 0;
                    return true;
                }
                *used = iw;
                iw == w
            }
            _ => false,
        }
    }

    /// How much of the rest of the text fits in `w` (whole words; with `force`, characters of a word wider than the line, growing the width until something fits). Returns true when text is left.
    fn text_calculate_width(&self, _env: &dyn HtmlEnv, w: i32, used: &mut i32, force: bool) -> bool {
        let t = self.text();
        let len = t.text.len().trunc::<u32>();
        let pos = t.pos.get();
        let rem = (len.cast_signed()).wrapping_sub(pos);
        if t.pre {
            // std::string::find('\n', pos)
            let found = t
                .text
                .iter()
                .skip(pos.wrap::<usize>())
                .position(|&c| c == b'\n')
                .map_or(u32::MAX, |i| (i + pos.wrap::<usize>()).trunc::<u32>());
            let end = if len <= found { len } else { found.wrapping_add(1) };
            *used = w;
            t.fit.set((end.cast_signed()).wrapping_sub(pos));
            return rem > t.fit.get();
        }
        let s = &t.text[(pos.wrap::<usize>()).min(t.text.len())..];
        let s = &s[..(rem.max(0).wrap::<usize>()).min(s.len())];
        let Some(f) = &t.font else {
            // the original calls through the font without a check
            *used = 0;
            t.fit.set(0);
            return rem > 0;
        };
        *used = 0;
        let mut w = w;
        let mut n = f.words_to_fit(s, w.cast_unsigned()).cast_signed();
        t.fit.set(n);
        if n == 0 {
            if !force {
                return rem > t.fit.get();
            }
            loop {
                let mut out = 0u32;
                let c = f.chars_to_fit(s, w.cast_unsigned(), &mut out).cast_signed();
                t.fit.set(c);
                if c != 0 {
                    let o = out.cast_signed();
                    *used = if w <= o { w } else { o };
                    return rem > t.fit.get();
                }
                w = w.wrapping_add(1);
                n = f.words_to_fit(s, w.cast_unsigned()).cast_signed();
                t.fit.set(n);
                if n != 0 {
                    break;
                }
            }
        }
        let sw = f.string_width(&s[..(n.wrap::<usize>()).min(s.len())]);
        *used = if sw > w { w } else { sw };
        rem > t.fit.get()
    }

    /// Renders one line of the element, returning true when the element is done.
    pub fn render_one_line<'a>(&'a self, ctx: &mut DrawContext<'a>) -> bool {
        match &self.data {
            ElementData::Text(_) => self.text_render_one_line(ctx),
            ElementData::Img { width, height, align, .. } => {
                let x0 = ctx.x;
                let (w, h) = ((*width).cast_signed(), *height);
                let top = match *align {
                    2 => ctx.y,
                    3 => (ctx.y.cast_unsigned())
                        .wrapping_add(ctx.line_ascent.cast_unsigned())
                        .wrapping_sub(h >> 1)
                        .cast_signed(),
                    _ => (ctx.y.cast_unsigned())
                        .wrapping_add(ctx.line_ascent.cast_unsigned())
                        .wrapping_sub(h)
                        .cast_signed(),
                };
                let r = Rect { left: x0, top, right: x0.wrapping_add(w), bottom: (h.cast_signed()).wrapping_add(top) };
                self.draw_rect.set(ctx.screen_rect_to_document_rect(&r));
                self.laid_out.set(true);
                ctx.x = ctx.x.wrapping_add(w);
                true
            }
            _ => true,
        }
    }

    /// The fitted bytes become one line area (trailing spaces are left out of the rect but not of the pen advance).
    fn text_render_one_line(&self, ctx: &mut DrawContext<'_>) -> bool {
        let t = self.text();
        let len = t.text.len().trunc::<i32>();
        let asc = ctx.line_ascent;
        let Some(f) = &t.font else { return true };
        let above = f.above_baseline();
        let x0 = ctx.x;
        let pos = t.pos.get();
        let s = &t.text[(pos.max(0).wrap::<usize>()).min(t.text.len())..];
        let fit = t.fit.get();
        let mut n = fit;
        // HTMLBackspace on the whole string with an index relative to the position (as the
        // original), the byte read relative to the position
        while n > 0 {
            let p = html_backspace(&t.text, n);
            if s.get(p.wrap::<usize>()) == Some(&b' ') {
                n = p;
            } else {
                break;
            }
        }
        let dy = asc.wrapping_sub(above);
        let sub = |k: i32| &s[..(k.max(0).wrap::<usize>()).min(s.len())];
        let w_trim = f.string_width(sub(n));
        let w_full = if n == fit { w_trim } else { f.string_width(sub(fit)) };
        ctx.x = ctx.x.wrapping_add(w_full);
        let r = Rect {
            left: x0,
            top: dy.wrapping_add(ctx.y),
            right: w_trim.wrapping_add(x0),
            bottom: ctx.line_height.wrapping_add(ctx.y),
        };
        let d = ctx.screen_rect_to_document_rect(&r);
        self.add_draw_rect(&d);
        t.rects.borrow_mut().push(RenderArea { rect: d, start: pos, len: fit });
        let np = fit.wrapping_add(pos);
        t.pos.set(np);
        if (np.cast_unsigned()) < len.cast_unsigned() {
            return false;
        }
        self.laid_out.set(true);
        true
    }

    /// Steps over spaces and reports done once the end is reached. Images never skip white space.
    pub fn skip_white_spaces(&self) -> bool {
        let ElementData::Text(t) = &self.data else { return false };
        let len = t.text.len().trunc::<i32>();
        if t.pre {
            return false;
        }
        let mut p = t.pos.get();
        while p < len {
            if t.text[p.wrap::<usize>()] != b' ' {
                return false;
            }
            p += 1;
            t.pos.set(p);
        }
        self.laid_out.set(true);
        true
    }

    // ---- Layout ----

    fn layout_children<'a>(&'a self, ctx: &mut DrawContext<'a>) {
        self.has_draw_rect.set(false);
        for c in &self.children {
            c.layout(ctx);
        }
    }

    /// Lays out the element by its class.
    pub fn layout<'a>(&'a self, ctx: &mut DrawContext<'a>) {
        use super::elements::obj::*;
        match self.obj_type {
            BODY => {
                ctx.init_for_fresh_painting();
                self.layout_children(ctx);
                ctx.render_line_elements(true);
            }
            TEXT => {
                let t = self.text();
                t.rects.borrow_mut().clear();
                t.pos.set(0);
                self.has_draw_rect.set(false);
                self.laid_out.set(false);
                ctx.attach_inline_element(self);
            }
            HEADING | DIV | DT => {
                ctx.render_line_elements(true);
                self.layout_children(ctx);
                ctx.render_line_elements(true);
            }
            IMG => self.img_layout(ctx),
            HR => self.hr_layout(ctx),
            UL | OL | DD => {
                ctx.render_line_elements(true);
                let l = ctx.left + 20;
                ctx.push_left_margin(l);
                ctx.x = ctx.left;
                self.layout_children(ctx);
                ctx.render_line_elements(true);
                ctx.pop_left_margin();
            }
            LIST_ITEM if self.is_hanging_indent() => ctx.begin_hanging_indent(),
            LIST_ITEM => {
                ctx.render_line_elements(true);
                let l = ctx.left;
                ctx.push_left_margin(l);
                self.layout_children(ctx);
                ctx.render_line_elements(true);
                ctx.pop_left_margin();
            }
            TABLE => self.table_layout(ctx),
            // Does nothing.
            TR => {}
            TD => self.td_layout(ctx),
            BLOCKQUOTE => {
                ctx.render_line_elements(true);
                ctx.increment_current_draw_y(12);
                let l = ctx.left + 20;
                ctx.push_left_margin(l);
                ctx.x = ctx.left;
                self.layout_children(ctx);
                ctx.render_line_elements(true);
                ctx.pop_left_margin();
                ctx.increment_current_draw_y(12);
            }
            P => {
                ctx.render_line_elements(true);
                ctx.increment_current_draw_y(6);
                self.layout_children(ctx);
                ctx.render_line_elements(true);
                ctx.increment_current_draw_y(6);
            }
            BR => {
                ctx.render_line_elements(true);
                let r = Rect { left: ctx.x, top: ctx.y, right: ctx.x, bottom: ctx.y };
                self.draw_rect.set(ctx.screen_rect_to_document_rect(&r));
                self.laid_out.set(true);
            }
            // Container elements lay out their children; plain elements do nothing.
            _ if self.container => self.layout_children(ctx),
            _ => {}
        }
    }

    /// ALIGN=LEFT/RIGHT floats the image against the margin (the margin comes back below it); the others go inline.
    fn img_layout<'a>(&'a self, ctx: &mut DrawContext<'a>) {
        let ElementData::Img { width, height, align, .. } = &self.data else { return };
        let (w, h) = ((*width).cast_signed(), (*height).cast_signed());
        if w == 0 || h == 0 {
            self.laid_out.set(true);
            return;
        }
        match *align {
            0 => {
                ctx.render_line_elements(true);
                let r =
                    Rect { left: ctx.left, top: ctx.y, right: ctx.left.wrapping_add(w), bottom: h.wrapping_add(ctx.y) };
                self.draw_rect.set(ctx.screen_rect_to_document_rect(&r));
                self.laid_out.set(true);
                ctx.x = r.right;
                ctx.change_left_margin(r.right, r.bottom);
            }
            1 => {
                ctx.render_line_elements(true);
                let v = ctx.right.wrapping_sub(w);
                let l = if v < ctx.left { ctx.left } else { v };
                let r = Rect { left: l, top: ctx.y, right: w.wrapping_add(l), bottom: h.wrapping_add(ctx.y) };
                self.draw_rect.set(ctx.screen_rect_to_document_rect(&r));
                self.laid_out.set(true);
                ctx.change_right_margin(r.left, r.bottom);
            }
            _ => ctx.attach_inline_element(self),
        }
    }

    /// A line of SIZE pixels, WIDTH pixels or percent of the width less 10, 5 pixels in.
    fn hr_layout(&self, ctx: &mut DrawContext<'_>) {
        ctx.render_line_elements(true);
        let (mut size, mut width, pct) = match &self.data {
            ElementData::Hr { size, width, percent, .. } => ((*size).cast_signed(), (*width).cast_signed(), *percent),
            _ => (0, 0, 0),
        };
        if size <= 0 {
            size = 1;
        }
        if width < 0 {
            width = 0;
        }
        let mut v = width;
        if pct != 0 {
            if v >= 101 {
                width = 100;
            }
            v = (ctx.right.wrapping_sub(10).wrapping_sub(ctx.left)).wrapping_mul(width) / 100;
        }
        // The original writes the clamped SIZE and WIDTH back; the clamps are idempotent and Draw
        // only asks SIZE >= 2, so the tree keeps the parsed values.
        let r = Rect {
            left: ctx.x + 5,
            top: ctx.y + 5,
            right: v.wrapping_add(ctx.x).wrapping_add(5),
            bottom: size.wrapping_add(ctx.y).wrapping_add(5),
        };
        self.draw_rect.set(ctx.screen_rect_to_document_rect(&r));
        self.laid_out.set(true);
        ctx.increment_current_draw_y(size + 10);
    }

    /// Lays out the cell on a copy of the context; its rect is the union of its laid-out children, grown to its fixed width.
    fn td_layout<'a>(&'a self, ctx: &mut DrawContext<'a>) {
        let mut c = ctx.clone();
        self.layout_children(&mut c);
        c.render_line_elements(true);
        self.post_layout_container();
        self.has_draw_rect.set(false);
        self.laid_out.set(false);
        self.draw_rect.set(Rect::default());
        for ch in &self.children {
            if ch.laid_out.get() {
                self.add_draw_rect(&ch.draw_rect.get());
            }
        }
        self.td_expand_draw_rect(&c);
        self.laid_out.set(true);
    }

    /// The final pass: the cell takes the rect the table gives it.
    fn td_layout_rect<'a>(&'a self, ctx: &mut DrawContext<'a>, r: &Rect) {
        self.layout_children(ctx);
        ctx.render_line_elements(true);
        self.post_layout_container();
        self.has_draw_rect.set(true);
        self.draw_rect.set(ctx.screen_rect_to_document_rect(r));
        self.td_expand_draw_rect(ctx);
        self.laid_out.set(true);
    }

    /// A cell with a pixel WIDTH is at least that wide; an empty one gets a 1x1 rect at the pen.
    fn td_expand_draw_rect(&self, ctx: &DrawContext<'_>) {
        let ElementData::Td { width, .. } = &self.data else { return };
        if width.percent != 0 {
            return;
        }
        if !self.has_draw_rect.get() {
            let r = Rect { left: ctx.x, top: ctx.y, right: ctx.x + 1, bottom: ctx.y + 1 };
            self.draw_rect.set(ctx.screen_rect_to_document_rect(&r));
            self.has_draw_rect.set(true);
        }
        let mut d = self.draw_rect.get();
        if ((d.right.cast_unsigned()).wrapping_sub(d.left.cast_unsigned())) >= width.value {
            return;
        }
        d.right = width.value.wrapping_add(d.left.cast_unsigned()).cast_signed();
        self.draw_rect.set(d);
    }

    /// Measures the rows (minimum and maximum width per column), shares the spare width among the columns' slack, re-measures while a column overflows, then places the rows.
    fn table_layout<'a>(&'a self, ctx: &mut DrawContext<'a>) {
        ctx.render_line_elements(true);
        let ElementData::Table { rows, layout, .. } = &self.data else { return };
        let rows: Vec<&HTMLElement> = rows.iter().map(|&i| &self.children[i]).collect();
        let nrows = rows.len();
        let ncols = rows.iter().map(|r| r.tr_cells().len()).max().unwrap_or(0);
        let x0 = ctx.x.wrapping_add(ctx.doc.left).wrapping_sub(ctx.screen.left);
        let y0 = ctx.y.wrapping_add(ctx.doc.top).wrapping_sub(ctx.screen.top);
        {
            let mut l = layout.borrow_mut();
            l.row_heights.resize(nrows, 0);
            l.row_tops.resize(nrows + 1, 0);
            l.cols.resize(ncols + 1, ColumnInfo::default());
            l.row_heights.iter_mut().for_each(|v| *v = 0);
            l.row_tops.iter_mut().for_each(|v| *v = 0);
            let avail = ctx.right.wrapping_sub(ctx.left);
            for c in &mut l.cols[..ncols] {
                c.min = 0;
                c.max = 0;
                c.fixed_max = 0;
                c.fixed_min = avail;
                c.x = 0;
            }
        }
        for (i, r) in rows.iter().enumerate() {
            r.tr_layout(ctx, self, i, false, false);
        }
        loop {
            let (sum_slack, sum_min, avail);
            {
                let mut l = layout.borrow_mut();
                let mut x = x0;
                let (mut ss, mut sm) = (0i32, 0i32);
                avail = ctx.right.wrapping_sub(ctx.left);
                if ncols > 0 {
                    for c in &mut l.cols[..ncols] {
                        let s = c.max.wrapping_sub(c.min);
                        ss = ss.wrapping_add(s);
                        sm = sm.wrapping_add(c.min);
                        c.slack = s;
                        c.width = c.min;
                    }
                    let d = avail.wrapping_sub(sm);
                    let mut extra = if d < 0 { 0 } else { d };
                    let mut left = ss;
                    for c in &mut l.cols[..ncols] {
                        let add = if c.slack == 0 {
                            0
                        } else {
                            let a = left.wrapping_add(c.slack.wrapping_mul(extra)).wrapping_sub(1).wrapping_div(left);
                            left = left.wrapping_sub(c.slack);
                            extra = extra.wrapping_sub(a);
                            a
                        };
                        c.x = x;
                        x = x.wrapping_add(add).wrapping_add(c.min);
                    }
                }
                l.cols[ncols].x = x;
                let mut acc = y0;
                l.row_tops[0] = acc;
                for r in 0..nrows {
                    acc = acc.wrapping_add(l.row_heights[r]);
                    l.row_tops[r + 1] = acc;
                }
                sum_slack = ss;
                sum_min = sm;
            }
            if sum_slack == 0 || avail < sum_min {
                break;
            }
            for (i, r) in rows.iter().enumerate() {
                r.tr_layout(ctx, self, i, true, false);
            }
            let l = layout.borrow();
            if l.cols[..ncols].iter().any(|c| c.min > c.width) {
                continue;
            }
            break;
        }
        layout.borrow_mut().row_heights.iter_mut().for_each(|v| *v = 0);
        for (i, r) in rows.iter().enumerate() {
            r.tr_layout(ctx, self, i, true, false);
        }
        {
            let mut l = layout.borrow_mut();
            l.row_tops.clear();
            let mut acc = y0;
            for r in 0..=nrows {
                l.row_tops.push(acc);
                if r < nrows {
                    acc = acc.wrapping_add(l.row_heights[r]);
                }
            }
        }
        for (i, r) in rows.iter().enumerate() {
            let top = layout.borrow().row_tops[i];
            ctx.y = ctx.screen.top.wrapping_add(top.wrapping_sub(ctx.doc.top));
            r.tr_layout(ctx, self, i, true, true);
        }
        let l = layout.borrow();
        ctx.y = ctx.screen.top.wrapping_add(l.row_tops[nrows].wrapping_sub(ctx.doc.top));
        self.has_draw_rect.set(true);
        self.draw_rect.set(Rect {
            left: l.cols[0].x,
            top: l.row_tops[0],
            right: l.cols[ncols].x,
            bottom: l.row_tops[nrows],
        });
        self.laid_out.set(true);
    }

    fn tr_cells(&self) -> &[usize] {
        match &self.data {
            ElementData::Tr { cells, .. } => cells,
            _ => &[],
        }
    }

    /// Lays out each cell of the row on a copy of the context. First pass (`placed` false): measured freely (a pixel WIDTH fixes its margins). Then placed at its column's x; with `last`, given its final rect.
    fn tr_layout<'a>(&'a self, ctx: &DrawContext<'a>, table: &HTMLElement, row: usize, placed: bool, last: bool) {
        let ElementData::Table { layout, .. } = &table.data else { return };
        let cells: Vec<&HTMLElement> = self.tr_cells().iter().map(|&i| &self.children[i]).collect();
        let size = |e: &HTMLElement| {
            let d = e.draw_rect.get();
            (d.right.wrapping_sub(d.left), d.bottom.wrapping_sub(d.top))
        };
        if !placed {
            for (ci, cell) in cells.iter().enumerate() {
                let mut c = ctx.clone();
                let fixed = match &cell.data {
                    ElementData::Td { width, .. } if width.percent == 0 => Some(width.value.cast_signed()),
                    _ => None,
                };
                if let Some(w) = fixed {
                    let off = ctx.screen.left.wrapping_sub(ctx.doc.left);
                    {
                        let mut l = layout.borrow_mut();
                        let col = &mut l.cols[ci];
                        col.fixed_max = if col.fixed_max < w { w } else { col.fixed_max };
                        col.fixed_min = if col.fixed_min > w { w } else { col.fixed_min };
                    }
                    c.change_left_margin(off, NO_LIMIT);
                    c.change_right_margin(w.wrapping_add(off), NO_LIMIT);
                    c.x = off;
                }
                cell.layout(&mut c);
                let (w, h) = size(cell);
                let mut l = layout.borrow_mut();
                if l.row_heights[row] < h {
                    l.row_heights[row] = h;
                }
                let col = &mut l.cols[ci];
                if col.max < w {
                    col.max = w;
                }
                if col.max < col.min {
                    col.max = col.min;
                }
                if fixed.is_some() {
                    if col.min < w {
                        col.min = w;
                    }
                    if col.max < col.min {
                        col.max = col.min;
                    }
                }
            }
            return;
        }
        let off = ctx.screen.left.wrapping_sub(ctx.doc.left);
        let (top, bottom) = {
            let l = layout.borrow();
            (
                l.row_tops[row].wrapping_add(ctx.screen.top).wrapping_sub(ctx.doc.top),
                l.row_tops[row + 1].wrapping_add(ctx.screen.top.wrapping_sub(ctx.doc.top)),
            )
        };
        self.has_draw_rect.set(false);
        for (ci, cell) in cells.iter().enumerate() {
            let (l, r) = {
                let lay = layout.borrow();
                (lay.cols[ci].x.wrapping_add(off), lay.cols[ci + 1].x.wrapping_add(off))
            };
            let mut c = ctx.clone();
            c.change_left_margin(l, NO_LIMIT);
            c.change_right_margin(r, NO_LIMIT);
            c.x = l;
            c.y = top;
            if last {
                cell.td_layout_rect(&mut c, &Rect { left: l, top, right: r, bottom });
            } else {
                cell.layout(&mut c);
            }
            let (w, h) = size(cell);
            {
                let mut lay = layout.borrow_mut();
                if lay.row_heights[row] < h {
                    lay.row_heights[row] = h;
                }
                if w > r.wrapping_sub(l) {
                    let col = &mut lay.cols[ci];
                    if col.min < w {
                        col.min = w;
                    }
                    if col.max < col.min {
                        col.max = col.min;
                    }
                }
            }
            self.add_draw_rect(&cell.draw_rect.get());
        }
        self.laid_out.set(true);
    }

    // ---- PostLayout ----

    /// Post-layout pass. Containers run [`post_layout_container`]; plain elements and table cells do nothing.
    pub fn post_layout(&self) {
        if self.container && self.obj_type != super::elements::obj::TD {
            self.post_layout_container();
        }
    }

    /// Runs post layout on the children, then lays this container out from the children's laid-out rects.
    pub fn post_layout_container(&self) {
        for c in &self.children {
            c.post_layout();
            if c.laid_out.get() {
                self.add_draw_rect(&c.draw_rect.get());
            }
        }
        self.laid_out.set(true);
    }

    // ---- Draw ----

    /// Draws the visible children and returns the result of the last visibility test (false when there are no children).
    pub fn draw_container<'a>(&'a self, ctx: &mut DrawContext<'a>) -> bool {
        let mut v = false;
        for c in &self.children {
            v = ctx.is_object_visible(&c.draw_rect.get(), false);
            if v {
                c.draw(ctx);
            }
        }
        v
    }

    /// Draws the element by its class.
    pub fn draw<'a>(&'a self, ctx: &mut DrawContext<'a>) -> bool {
        use super::elements::obj::*;
        match self.obj_type {
            TEXT => {
                self.text_draw(ctx);
                false
            }
            IMG => {
                if !self.laid_out.get() {
                    self.layout(ctx);
                }
                let r = self.draw_rect.get();
                if !ctx.is_object_visible(&r, false) {
                    return false;
                }
                let s = ctx.document_rect_to_screen_rect(&r);
                self.img_draw_given_screen_rect(&s, ctx)
            }
            HR => self.hr_draw(ctx),
            // Draws nothing.
            LIST_ITEM if self.is_hanging_indent() => false,
            // Lays out if not yet laid out, then draws the container for headings, lists, list items, definitions, divs, block quotes, paragraphs and tables.
            HEADING | UL | OL | LIST_ITEM | DD | DT | DIV | BLOCKQUOTE | P | TABLE => {
                if !self.laid_out.get() {
                    self.layout(ctx);
                }
                self.draw_container(ctx)
            }
            TD => self.td_draw(ctx),
            // Lays out if not yet laid out; the return value is left unset.
            BR => {
                if !self.laid_out.get() {
                    self.layout(ctx);
                }
                false
            }
            // Drawn only during the second half of each second (blinking).
            BLINK => {
                if ctx.env.millisecond_time() % 1000 >= 501 {
                    self.draw_container(ctx);
                }
                false
            }
            // Containers and table rows draw their children; other elements draw nothing.
            _ if self.container => self.draw_container(ctx),
            _ => false,
        }
    }

    /// Draws every line area with the font.
    fn text_draw<'a>(&'a self, ctx: &mut DrawContext<'a>) {
        if !self.laid_out.get() {
            self.layout(ctx);
        }
        let t = self.text();
        let Some(f) = &t.font else { return };
        let areas = t.rects.borrow().clone();
        for a in areas {
            let (x, y) = ctx.document_pt_to_screen_pt(a.rect.left, a.rect.top);
            let s = (a.start.max(0).wrap::<usize>()).min(t.text.len());
            let e = (s + a.len.max(0).wrap::<usize>()).min(t.text.len());
            if let Some(tg) = &ctx.target {
                f.draw_text_line(tg, x, y, &t.text[s..e], t.color, 0x0800_0000, Some(&ctx.screen));
            }
        }
    }

    /// Draws the bitmap, stretched when its size differs from the element's, or the background if there is no bitmap.
    pub fn img_draw_given_screen_rect(&self, r: &Rect, ctx: &DrawContext<'_>) -> bool {
        let Some(tg) = &ctx.target else { return false };
        if !tg.lock(0x8010) {
            return false;
        }
        let ElementData::Img { bitmap, width, height, .. } = &self.data else { return false };
        match bitmap.as_ref() {
            None => {
                tg.fill(ctx.bg_color, r, Some(&ctx.screen));
            }
            Some(b) => {
                let area = b.get_buffer_area();
                if *width == b.width() && *height == b.height() {
                    tg.blt(&**b, &area, r, Some(&ctx.screen));
                } else {
                    ctx.env.blt_stretch(tg, b, &area, r, Some(&ctx.screen));
                }
            }
        }
        tg.unlock(0x8010);
        false
    }

    /// Draws a dark top line; from size 2 up, draws a box with a dark left edge and light bottom and right edges.
    fn hr_draw<'a>(&'a self, ctx: &mut DrawContext<'a>) -> bool {
        // the static nLightLineColor / nDarkLineColor (160 and 64 grey)
        let light = ctx.env.rgb_to_native(160, 160, 160);
        let dark = ctx.env.rgb_to_native(64, 64, 64);
        if !self.laid_out.get() {
            self.layout(ctx);
        }
        let Some(tg) = ctx.target.clone() else { return false };
        if !tg.lock(0x8004) {
            return false;
        }
        let s = ctx.document_rect_to_screen_rect(&self.draw_rect.get());
        tg.draw_line(s.left, s.top, s.right, s.top, dark, 1);
        if matches!(self.data, ElementData::Hr { size, .. } if size.cast_signed() >= 2) {
            tg.draw_line(s.left, s.top, s.left, s.bottom, dark, 1);
            tg.draw_line(s.left, s.bottom, s.right, s.bottom, light, 1);
            tg.draw_line(s.right, s.top, s.right, s.bottom, light, 1);
        }
        tg.unlock(0x8004);
        false
    }

    /// Draws the background, then the children between the cell's margins.
    fn td_draw<'a>(&'a self, ctx: &mut DrawContext<'a>) -> bool {
        let s = ctx.document_rect_to_screen_rect(&self.draw_rect.get());
        if let ElementData::Td { bgcolor, has_bgcolor: true, .. } = &self.data
            && let Some(tg) = &ctx.target
            && tg.lock(0x8001)
        {
            tg.fill(*bgcolor, &s, None);
            tg.unlock(0x8001);
        }
        let mut c = ctx.clone();
        c.change_left_margin(s.left, NO_LIMIT);
        c.change_right_margin(s.right, NO_LIMIT);
        self.draw_container(&mut c);
        c.render_line_elements(true);
        false
    }
}
