//! Overlay that shows the RTD entries.
//! The window base class is not available yet, so this module holds everything that does not depend on it: the row layout (`SelfSetArea`), show/hide/relayout message handling, key handling, static metrics and colours, text-width growth and bar geometry.
//! It talks to the window system through two traits:
//! * [`DebugDisplayHost`] covers what the overlay needs from its window base: set area, add/remove child windows, show/hide, pull to front, forward a message to the parent, screen width and font height.
//! * [`RtdRenderer`] covers what the rows need from a draw context: measure and draw text, fill a rectangle, outline a rectangle.
//!   Pending window integration: implement both traits on top of the real window and draw context. Create the overlay during app window setup via CLSID [`CLSID_WIN_DEBUG_DISPLAY`] with area `(4,4,8,8)`, max text width `screenW - 4`, grow upward `false`, then `Show`/`Hide` based on `kShowFps`. Subscribe it to [`MSG_RTD_RELAYOUT`], [`MSG_RTD_SHOW`] and [`MSG_RTD_HIDE`] on the message server, and route key-down and mouse-move (click-through to the parent) to it.

use std::sync::Arc;

use crate::ids::*;
use crate::rtd::{RtdEntry, RtdPayload};

/// `IntRect` (left, top, right, bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Rect {
    pub const fn new(l: i32, t: i32, r: i32, b: i32) -> Self {
        Self { l, t, r, b }
    }
    pub fn width(&self) -> i32 {
        self.r - self.l
    }
    pub fn height(&self) -> i32 {
        self.b - self.t
    }
}

pub type Rgb = (u8, u8, u8);

/// The class statics of `WinRTDEntry` (initial values from `__DATA`).
#[derive(Debug, Clone, PartialEq)]
pub struct RtdMetrics {
    /// `sbStaticInit`.
    pub initialized: bool,
    pub bg_color: Rgb,
    pub fg_color: Rgb,
    pub def_width_text: i32,
    pub def_height_text: i32,
    pub def_width_bar: i32,
    pub def_height_bar: i32,
}

impl Default for RtdMetrics {
    fn default() -> Self {
        let fg = RTD_STATIC_FG_COLOR_INITIAL.to_le_bytes();
        Self {
            initialized: false,
            bg_color: (0, 0, 0),
            fg_color: (fg[0], fg[1], fg[2]),
            def_width_text: RTD_STATIC_DEF_WIDTH_TEXT_INITIAL,
            def_height_text: RTD_STATIC_DEF_HEIGHT_TEXT_INITIAL,
            def_width_bar: RTD_STATIC_DEF_WIDTH_BAR_INITIAL,
            def_height_bar: RTD_STATIC_DEF_HEIGHT_BAR_INITIAL,
        }
    }
}

impl RtdMetrics {
    /// Sets the colours, then the default sizes: `sDefWidthText` is `screen_width` plus 65276 truncated to `u16` (that is, screen width minus 260), `sDefHeightText` is the font height, and `sDefWidthBar` equals `sDefWidthText`.
    /// `sDefHeightBar` keeps its static value of 4.
    pub fn static_init(&mut self, screen_width: u32, font_height: i32) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.bg_color = RTD_BG_RGB;
        self.fg_color = RTD_FG_RGB;
        self.def_width_text = i32::from((screen_width.trunc::<u16>()).wrapping_add(RTD_TEXT_WIDTH_ADD));
        self.def_height_text = font_height & 0xFFFF;
        self.def_width_bar = self.def_width_text;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildKind {
    /// `WinRTDEntry` (entry kind 0).
    Text,
    /// `WinRTDGraphEntry` (entry kind 1).
    Graph,
}

/// One row window.
#[derive(Debug, Clone)]
pub struct ChildWindow {
    pub entry: Arc<RtdEntry>,
    pub kind: ChildKind,
    /// Area in the overlay's coordinates.
    pub area: Rect,
    /// `f160`: text rows never grow wider than this.
    pub max_text_width: i32,
    /// `f164`: widest text drawn so far.
    pub text_width: i32,
    /// `f158 != 0` (private buffer created on first paint).
    pub buffer_created: bool,
}

/// One coloured block of a bar row, in the row's own coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarSegment {
    pub rect: Rect,
    pub color: Rgb,
}

/// The `Window` side of the overlay. Default methods do nothing.
pub trait DebugDisplayHost {
    /// Screen width, used by the static init.
    fn screen_width(&self) -> u32;
    /// Height of the row font.
    fn font_height(&self) -> i32;
    fn set_area(&mut self, _area: Rect) {}
    fn child_added(&mut self, _child: &ChildWindow) {}
    fn child_moved(&mut self, _child: &ChildWindow) {}
    fn child_removed(&mut self, _child: &ChildWindow) {}
    fn show_window(&mut self) {}
    fn hide_window(&mut self) {}
    fn pull_to_front(&mut self) {}
    /// Unhandled messages go to the parent window.
    fn forward_to_parent(&mut self, _msg_type: u32) -> bool {
        false
    }
}

/// Minimal host for tests and headless runs.
#[derive(Debug, Clone)]
pub struct HeadlessHost {
    pub screen_width: u32,
    pub font_height: i32,
    pub window_shown: bool,
}

impl HeadlessHost {
    pub fn new(screen_width: u32, font_height: i32) -> Self {
        Self { screen_width, font_height, window_shown: false }
    }
}

impl DebugDisplayHost for HeadlessHost {
    fn screen_width(&self) -> u32 {
        self.screen_width
    }
    fn font_height(&self) -> i32 {
        self.font_height
    }
    fn show_window(&mut self) {
        self.window_shown = true;
    }
    fn hide_window(&mut self) {
        self.window_shown = false;
    }
}

/// The draw-context side of the rows.
pub trait RtdRenderer {
    /// Draw `text` into the row buffer and return its width in pixels.
    fn draw_text(&mut self, child: &ChildWindow, text: &str, fg: Rgb, bg: Rgb) -> i32;
    /// Clear the row buffer to `bg`.
    fn clear(&mut self, child: &ChildWindow, bg: Rgb);
    /// Fill one bar block.
    fn fill_rect(&mut self, child: &ChildWindow, rect: Rect, color: Rgb);
    /// Blit the visible part of the row buffer to the screen at `dest`.
    fn blit(&mut self, child: &ChildWindow, src: Rect, dest: Rect);
    /// Debug rectangle, white, 1 px (`DrawRectangleOutline(buf, rect, -1, 1)`).
    fn outline(&mut self, rect: Rect);
}

use framework::cast::*;
pub use framework::x86::cvttss2si;

/// Bar geometry: blocks are laid side by side, each `(int)value` wide. Values are truncated and may be negative; NaN or huge values give `INT_MIN` (see [`cvttss2si`]). The running right edge is clamped to the row's right edge `right`.
/// Block `i` uses palette entry `i`; indices past the 16-entry palette clamp to the last entry.
pub fn bar_segments(values: &[f32], right: i32, height: i32) -> Vec<BarSegment> {
    let mut x = 0i32;
    let mut out = Vec::with_capacity(values.len());
    for (i, v) in values.iter().enumerate() {
        let x0 = x;
        x = cvttss2si(*v).wrapping_add(x);
        if x >= right {
            x = right;
        }
        out.push(BarSegment { rect: Rect::new(x0, 0, x, height), color: RTD_GRAPH_PALETTE[i.min(15)] });
    }
    out
}

/// `DebugDisplayWindow` (object 424 bytes) plus the `WinRTDEntry` statics.
#[derive(Debug, Clone)]
pub struct WinDebugDisplay {
    /// Area in the parent (main window) coordinates.
    pub area: Rect,
    /// `f150`.
    pub visible: bool,
    /// `f151`.
    pub grow_upward: bool,
    /// `f188` (= `sDefWidthText` at construction, then `SetMaxTextWidth`).
    pub max_text_width: u32,
    /// `f168` (`SetStatus`; never read).
    pub status: String,
    /// `f190` list.
    pub children: Vec<ChildWindow>,
    pub metrics: RtdMetrics,
    /// Whether the entry's rows are currently visible.
    pub rows_visible: bool,
    /// Toggled with `R`.
    pub show_rects: bool,
    pub initialized: bool,
}

impl Default for WinDebugDisplay {
    fn default() -> Self {
        Self::new()
    }
}

impl WinDebugDisplay {
    /// Creates a new overlay. It starts hidden and grows upward until growth is switched off, which app window setup does right away.
    pub fn new() -> Self {
        let metrics = RtdMetrics::default();
        Self {
            area: Rect::default(),
            visible: false,
            grow_upward: true,
            max_text_width: metrics.def_width_text.cast_unsigned(),
            status: String::new(),
            children: Vec::new(),
            metrics,
            rows_visible: false,
            show_rects: false,
            initialized: false,
        }
    }

    pub fn window_id() -> u32 {
        WIN_DEBUG_DISPLAY_ID
    }

    pub fn window_name() -> &'static str {
        WIN_DEBUG_DISPLAY_NAME
    }

    /// Applies the settings the app applies right after creating the overlay, including turning off upward growth.
    pub fn configure_like_app(&mut self, screen_width: u32, host: &mut dyn DebugDisplayHost) {
        let (l, t, r, b) = OVERLAY_INITIAL_AREA;
        self.set_area(Rect::new(l, t, r, b), host);
        self.set_max_text_width(screen_width.wrapping_sub(OVERLAY_TEXT_WIDTH_MARGIN));
        self.set_grow_upward(false);
    }

    pub fn set_area(&mut self, area: Rect, host: &mut dyn DebugDisplayHost) {
        self.area = area;
        host.set_area(area);
    }

    pub fn set_max_text_width(&mut self, w: u32) {
        self.max_text_width = w;
    }

    pub fn set_grow_upward(&mut self, up: bool) {
        self.grow_upward = up;
    }

    pub fn set_status(&mut self, s: &str) {
        self.status = s.to_string();
    }

    /// `Init()`: name/ID, grab the RTD and subscribe to the three messages.
    /// Returns the message types the host must route to [`Self::do_message`].
    pub fn init(&mut self) -> [u32; 3] {
        self.initialized = true;
        [MSG_RTD_RELAYOUT, MSG_RTD_SHOW, MSG_RTD_HIDE]
    }

    /// `Shutdown()`: unsubscribe, shut every row down, release the RTD.
    pub fn shutdown(&mut self, host: &mut dyn DebugDisplayHost) {
        for c in self.children.drain(..) {
            host.child_removed(&c);
        }
        self.initialized = false;
    }

    fn grow(&mut self, overflow: u32, host: &mut dyn DebugDisplayHost) {
        let mut a = self.area;
        if self.grow_upward {
            a.t = (a.t.cast_unsigned()).wrapping_sub(overflow).cast_signed();
        } else {
            a.b = (a.b.cast_unsigned()).wrapping_add(overflow).cast_signed();
        }
        self.set_area(a, host);
    }

    fn height_u(&self) -> u32 {
        self.area.height().cast_unsigned()
    }

    /// `SelfSetArea()`: stack one row per RTD entry from the top, creating
    /// missing rows (kind 0 -> text row, kind 1 -> bar row, others none),
    /// growing the overlay (down, or up with `grow_upward`) when rows overflow,
    /// dropping rows whose entry is gone, then shrinking to fit.
    pub fn self_set_area(&mut self, entries: &[Arc<RtdEntry>], host: &mut dyn DebugDisplayHost) {
        let mut y: u32 = 0;
        for e in entries {
            if let Some(i) = self.children.iter().position(|c| Arc::ptr_eq(&c.entry, e)) {
                let h = self.children[i].area.height().cast_unsigned();
                let w = self.children[i].area.width();
                self.children[i].area = Rect::new(0, y.cast_signed(), w, y.cast_signed() + h.cast_signed());
                host.child_moved(&self.children[i]);
                y = y.wrapping_add(h);
                if y > self.height_u() {
                    let over = y - self.height_u();
                    self.grow(over, host);
                }
                continue;
            }
            let (kind, h, w) = match e.kind() {
                RTD_KIND_TEXT => {
                    (ChildKind::Text, self.metrics.def_height_text.cast_unsigned(), self.max_text_width.cast_signed())
                }
                RTD_KIND_BAR_GRAPH => {
                    (ChildKind::Graph, self.metrics.def_height_bar.cast_unsigned(), self.metrics.def_width_bar)
                }
                _ => continue,
            };
            let y2 = y.wrapping_add(h);
            let child = ChildWindow {
                entry: e.clone(),
                kind,
                area: Rect::new(0, y.cast_signed(), w, y2.cast_signed()),
                max_text_width: if kind == ChildKind::Text { self.max_text_width.cast_signed() } else { 0 },
                text_width: 0,
                buffer_created: false,
            };
            if y2 > self.height_u() {
                let over = y2 - self.height_u();
                self.grow(over, host);
            }
            host.child_added(&child);
            if kind == ChildKind::Text {
                // Initialisation runs when the row joins the tree. Screen width and font height are read from the host.
                let (sw, fh) = (host.screen_width(), host.font_height());
                self.metrics.static_init(sw, fh);
            }
            self.children.push(child);
            y = y2;
        }
        // Drop rows whose entry left the RTD.
        let mut i = 0;
        while i < self.children.len() {
            if entries.iter().any(|e| Arc::ptr_eq(e, &self.children[i].entry)) {
                i += 1;
            } else {
                let c = self.children.remove(i);
                host.child_removed(&c);
            }
        }
        let h = self.height_u();
        if y < h {
            let under = h - y;
            let mut a = self.area;
            if self.grow_upward {
                a.t = (a.t.cast_unsigned()).wrapping_add(under).cast_signed();
            } else {
                a.b = (a.b.cast_unsigned()).wrapping_sub(under).cast_signed();
            }
            self.set_area(a, host);
        }
    }

    /// `ShowWindow()`: re-layout, pull to front, base show.
    pub fn show_window(&mut self, entries: &[Arc<RtdEntry>], host: &mut dyn DebugDisplayHost) {
        self.self_set_area(entries, host);
        host.pull_to_front();
        host.show_window();
    }

    /// `DoMessage(msg)`. `rtd_visible` is `RDD->IsVisible()`.
    pub fn do_message(
        &mut self,
        msg_type: u32,
        rtd_visible: bool,
        entries: &[Arc<RtdEntry>],
        host: &mut dyn DebugDisplayHost,
    ) -> bool {
        let show = match msg_type {
            MSG_RTD_RELAYOUT => {
                self.self_set_area(entries, host);
                rtd_visible
            }
            MSG_RTD_SHOW => true,
            MSG_RTD_HIDE => false,
            _ => return host.forward_to_parent(msg_type),
        };
        if show {
            self.visible = true;
            self.rows_visible = true;
            self.show_window(entries, host);
            host.pull_to_front();
        } else {
            self.visible = false;
            self.rows_visible = false;
            host.hide_window();
        }
        true
    }

    /// `OnKeyDown(key)`: Esc hides the window (the visible flags stay as
    /// they are), `R` toggles the debug rectangles.
    pub fn on_key_down(&mut self, key: u32, host: &mut dyn DebugDisplayHost) -> bool {
        match key {
            KEY_ESCAPE => {
                host.hide_window();
                true
            }
            KEY_R => {
                self.show_rects = !self.show_rects;
                true
            }
            _ => false,
        }
    }

    /// `Paint` of the overlay plus its rows (the rows paint themselves in
    /// `Window`; here they are painted in list order).
    pub fn paint(&mut self, renderer: &mut dyn RtdRenderer, host: &mut dyn DebugDisplayHost) {
        if self.visible {
            host.pull_to_front();
        }
        if !self.rows_visible {
            return;
        }
        let metrics = self.metrics.clone();
        let show_rects = self.show_rects;
        for c in &mut self.children {
            match c.kind {
                ChildKind::Text => paint_text_row(c, &metrics, show_rects, renderer),
                ChildKind::Graph => paint_graph_row(c, &metrics, show_rects, renderer),
            }
        }
    }
}

/// Paints a text row. `show_rects` controls whether rectangle outlines are drawn.
fn paint_text_row(c: &mut ChildWindow, m: &RtdMetrics, show_rects: bool, r: &mut dyn RtdRenderer) {
    if !c.buffer_created {
        c.buffer_created = true;
        c.area.r = c.area.l + c.max_text_width;
        c.area.b = c.area.t + m.def_height_text;
        r.clear(c, m.bg_color);
        c.text_width = 0;
        c.area.r = c.area.l; // SetW(0)
    }
    if c.entry.is_dirty() {
        r.clear(c, m.bg_color);
        if let RtdPayload::Text { .. } = c.entry.payload() {
            let w = r.draw_text(c, &c.entry.cached_text(), m.fg_color, m.bg_color).min(c.max_text_width);
            if w > c.text_width {
                c.text_width = w;
                c.area.r = c.area.l + w;
            }
        }
    }
    let src = Rect::new(0, 0, c.text_width, m.def_height_text);
    let dest = Rect::new(c.area.l, c.area.t, c.area.l + c.text_width, c.area.t + m.def_height_text);
    r.blit(c, src, dest);
    if show_rects {
        r.outline(dest);
    }
}

/// Paints a graph row. Labels are never drawn, since value entries have no label text.
fn paint_graph_row(c: &mut ChildWindow, m: &RtdMetrics, show_rects: bool, r: &mut dyn RtdRenderer) {
    if !c.buffer_created {
        c.buffer_created = true;
        c.area.r = c.area.l + m.def_width_bar;
        c.area.b = c.area.t + m.def_height_bar;
        r.clear(c, m.bg_color);
    }
    if c.entry.is_dirty() {
        r.clear(c, m.bg_color);
        for s in bar_segments(&c.entry.snapshot(), c.area.r, c.area.height()) {
            r.fill_rect(c, s.rect, s.color);
        }
    }
    let src = Rect::new(0, 0, c.area.width(), c.area.height());
    r.blit(c, src, c.area);
    if show_rects {
        r.outline(c.area);
    }
}

#[cfg(test)]
mod tests;
