//! `Window` windows behind the tools crate's window spy (`tools::spy`), which
//! walks the tree with `EnumChildren(582615329, …)`, reads IDs and captions,
//! `looks up` for the interface names and skips its own windows by the
//! `GetParam(1768569599)` marker.

use std::rc::Rc;

use crate::win::WinRef;

/// A window as `tools::spy::SpyWindow` sees it.
#[derive(Clone)]
pub struct SpyWin(pub WinRef);

impl tools::spy::SpyWindow for SpyWin {
    fn id(&self) -> u32 {
        self.0.get_id()
    }
    fn caption(&self) -> String {
        self.0.get_caption()
    }
    fn supports_interface(&self, iid: u32) -> bool {
        self.0.query_interface(iid)
    }
    fn has_property(&self, property: u32) -> bool {
        self.0.get_param(property).is_some()
    }
    /// EnumChildren(WinInterface) visits the child list front to back.
    fn children(&self) -> Vec<Self> {
        let mut out = Vec::new();
        self.0.enum_children(crate::ids::IID_IGZWIN, &mut |_, _, c| {
            out.push(SpyWin(c.clone()));
            true
        });
        out
    }
    fn same_window(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

// ---------------------------------------------------------------------------
// DebugDisplayWindow on Window: the overlay logic lives in
// tools::debug_display; this window is its Window base (DebugDisplayHost)
// and its draw context (RtdRenderer). Rows are child windows with private
// buffers, like WinRTDEntry / WinRTDGraphEntry.
// ---------------------------------------------------------------------------

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tools::debug_display::{ChildWindow, DebugDisplayHost, Rect as TRect, Rgb, RtdRenderer, WinDebugDisplay};
use tools::rtd::{RealtimeDebugDisplay, RtdEntry, RtdMessageServer};

use crate::draw::BufferInterface;
use crate::message::Message;
use crate::win::{WinInterface, Window, finish_new};

/// The RTD service posts `MSG_RTD`_* from any thread; the overlay reads them
/// on the UI thread ([`DebugDisplayWindow::pump_messages`]).
#[derive(Default)]
pub struct RtdBridge {
    queue: Mutex<VecDeque<u32>>,
}

impl RtdMessageServer for RtdBridge {
    fn post_message(&self, msg_type: u32) {
        self.queue.lock().unwrap().push_back(msg_type);
    }
    fn send_message(&self, msg_type: u32) {
        self.queue.lock().unwrap().push_back(msg_type);
    }
}

/// One RTD row (WinRTDEntry): a window that owns the row's buffer.
pub struct RtdRowWin {
    win: Window,
    buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    entry: Arc<RtdEntry>,
}

impl WinInterface for RtdRowWin {
    crate::impl_win_plumbing!(win);
}

/// DebugDisplayWindow (CLSID 0xC414BAE9, window ID 0x4AAB9145).
pub struct DebugDisplayWindow {
    win: Window,
    dd: RefCell<WinDebugDisplay>,
    rtd: RefCell<Option<Arc<RealtimeDebugDisplay>>>,
    bridge: Arc<RtdBridge>,
    rows: RefCell<Vec<Rc<RtdRowWin>>>,
}

fn to_rect(r: TRect) -> framework::math::Rect {
    framework::math::Rect::new(r.l, r.t, r.r, r.b)
}

fn native(rgb: Rgb) -> u32 {
    crate::types::pack_rgb(rgb.0, rgb.1, rgb.2)
}

framework::concrete_slot!(DebugDisplayWindow);

impl DebugDisplayWindow {
    pub fn new() -> Rc<DebugDisplayWindow> {
        let w = finish_new(DebugDisplayWindow {
            win: Window::new(),
            dd: RefCell::new(WinDebugDisplay::new()),
            rtd: RefCell::new(None),
            bridge: Arc::new(RtdBridge::default()),
            rows: RefCell::new(Vec::new()),
        });
        w.set_id(WinDebugDisplay::window_id());
        Self::publish_concrete(&w);
        w
    }

    /// Attaches the RTD service so its message server becomes the bridge, and configures the overlay as window setup does.
    pub fn attach(&self, rtd: Arc<RealtimeDebugDisplay>) {
        rtd.set_message_server(Some(self.bridge.clone()));
        *self.rtd.borrow_mut() = Some(rtd);
        self.dd.borrow_mut().init();
        let sw = self.screen_width();
        let mut dd = std::mem::take(&mut *self.dd.borrow_mut());
        dd.configure_like_app(sw, &mut Host { owner: self });
        *self.dd.borrow_mut() = dd;
    }

    fn screen_width(&self) -> u32 {
        crate::services::gs().and_then(|g| g.active_draw_buffer()).map_or(0, |b| b.width())
    }

    fn entries(&self) -> Vec<Arc<RtdEntry>> {
        self.rtd.borrow().as_ref().map(|r| r.entries()).unwrap_or_default()
    }

    /// Delivers the RTD messages queued by the service.
    pub fn pump_messages(&self) {
        loop {
            let m = self.bridge.queue.lock().unwrap().pop_front();
            let Some(m) = m else { break };
            let mut msg = Message::new(m, 0, 0, 0);
            self.do_message(&mut msg);
        }
    }

    fn row_for(&self, c: &ChildWindow) -> Option<Rc<RtdRowWin>> {
        self.rows.borrow().iter().find(|r| Arc::ptr_eq(&r.entry, &c.entry)).cloned()
    }

    pub fn set_max_text_width(&self, w: u32) {
        self.dd.borrow_mut().set_max_text_width(w);
    }

    pub fn set_grow_upward(&self, up: bool) {
        self.dd.borrow_mut().set_grow_upward(up);
    }

    pub fn overlay(&self) -> std::cell::Ref<'_, WinDebugDisplay> {
        self.dd.borrow()
    }

    fn with_dd<R>(&self, f: impl FnOnce(&mut WinDebugDisplay, &mut Host<'_>) -> R) -> R {
        let mut dd = std::mem::take(&mut *self.dd.borrow_mut());
        let r = f(&mut dd, &mut Host { owner: self });
        *self.dd.borrow_mut() = dd;
        r
    }
}

struct Host<'a> {
    owner: &'a DebugDisplayWindow,
}

impl DebugDisplayHost for Host<'_> {
    fn screen_width(&self) -> u32 {
        self.owner.screen_width()
    }
    /// font->CharHeight(0, 0) of the row font (the default system font).
    fn font_height(&self) -> i32 {
        crate::services::wcm()
            .and_then(|m| m.system_font(crate::ctrl_mgr::sys::FONT_DEFAULT))
            .map_or(0, |f| f.char_height(&[]))
    }
    fn set_area(&mut self, area: TRect) {
        crate::win::base::set_area(self.owner, area.l, area.t, area.r, area.b);
    }
    fn child_added(&mut self, c: &ChildWindow) {
        let row = finish_new(RtdRowWin { win: Window::new(), buffer: RefCell::new(None), entry: c.entry.clone() });
        row.set_area_rect(&to_rect(c.area));
        let rw: WinRef = row.clone();
        self.owner.child_add(&rw);
        self.owner.rows.borrow_mut().push(row);
    }
    fn child_moved(&mut self, c: &ChildWindow) {
        if let Some(r) = self.owner.row_for(c) {
            r.set_area_rect(&to_rect(c.area));
        }
    }
    fn child_removed(&mut self, c: &ChildWindow) {
        let row = self.owner.row_for(c);
        if let Some(r) = row {
            self.owner.rows.borrow_mut().retain(|x| !Rc::ptr_eq(x, &r));
            let rw: WinRef = r;
            self.owner.child_delete(&rw);
        }
    }
    fn show_window(&mut self) {
        crate::win::base::show_window(self.owner);
    }
    fn hide_window(&mut self) {
        crate::win::base::hide_window(self.owner);
    }
    fn pull_to_front(&mut self) {
        self.owner.pull_to_front();
    }
    fn forward_to_parent(&mut self, msg_type: u32) -> bool {
        match self.owner.get_parent_win() {
            Some(p) => p.do_message(&mut Message::new(msg_type, 0, 0, 0)),
            None => false,
        }
    }
}

struct Painter<'a> {
    owner: &'a DebugDisplayWindow,
}

impl Painter<'_> {
    /// The row's buffer, created the first time (WinRTDEntry's private buffer).
    fn buffer(&self, c: &ChildWindow) -> Option<Rc<dyn BufferInterface>> {
        let row = self.owner.row_for(c)?;
        let w = (c.area.r - c.area.l).max(c.max_text_width).max(1);
        let h = (c.area.b - c.area.t).max(1);
        let mut b = row.buffer.borrow_mut();
        if b.as_ref().is_none_or(|x| (x.width().cast_signed()) < w || (x.height().cast_signed()) < h) {
            *b = crate::services::draw_system()
                .and_then(|d| d.create_private_buffer(w, h, crate::draw::color_type::NATIVE));
        }
        b.clone()
    }
}

impl RtdRenderer for Painter<'_> {
    fn draw_text(&mut self, child: &ChildWindow, text: &str, fg: Rgb, _bg: Rgb) -> i32 {
        let Some(buf) = self.buffer(child) else { return 0 };
        let Some(font) = crate::services::wcm().and_then(|m| m.system_font(crate::ctrl_mgr::sys::FONT_DEFAULT)) else {
            return 0;
        };
        // Text starts at (0, 0), not (2, 0). The paint call passes x 2, y 0, but the pen is zeroed, and the font's line drawing takes its start from that non-null pen.
        let mut end = crate::types::Point::default();
        font.draw_text_line(&buf, 2, 0, text.as_bytes(), native(fg), 0, None, Some(&mut end));
        end.x
    }
    fn clear(&mut self, child: &ChildWindow, bg: Rgb) {
        if let Some(b) = self.buffer(child) {
            b.fill_all(native(bg), None);
        }
    }
    fn fill_rect(&mut self, child: &ChildWindow, rect: TRect, color: Rgb) {
        if let Some(b) = self.buffer(child) {
            b.fill(native(color), &to_rect(rect), None);
        }
    }
    fn blit(&mut self, child: &ChildWindow, src: TRect, dest: TRect) {
        let (Some(b), Some(dc)) = (self.buffer(child), self.owner.get_draw_context()) else { return };
        dc.blt(&b, &to_rect(src), &to_rect(dest));
    }
    fn outline(&mut self, r: TRect) {
        if let Some(dc) = self.owner.get_draw_context() {
            dc.set_color(0xFFFF_FFFF);
            dc.line(r.l, r.t, r.r - 1, r.t);
            dc.line(r.r - 1, r.t, r.r - 1, r.b - 1);
            dc.line(r.r - 1, r.b - 1, r.l, r.b - 1);
            dc.line(r.l, r.b - 1, r.l, r.t);
        }
    }
}

/// The class itself as a face keyed by its CLSID, following pattern (3) of docs/ARCHITECTURE.md "Type-safe seams". This face is port-only, since interface queries do not answer a CLSID. Startup calls `set_max_text_width` and `set_grow_upward` on the concrete type rather than through this face.
impl framework::object::InterfaceId for DebugDisplayWindow {
    const IID: u32 = tools::ids::CLSID_WIN_DEBUG_DISPLAY;
}
framework::role_slot!(DebugDisplayWindow);

impl WinInterface for DebugDisplayWindow {
    crate::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        use tools::ids::{MSG_RTD_HIDE, MSG_RTD_RELAYOUT, MSG_RTD_SHOW};
        if matches!(m.msg_type, MSG_RTD_RELAYOUT | MSG_RTD_SHOW | MSG_RTD_HIDE) {
            let visible = self.rtd.borrow().as_ref().is_some_and(|r| r.is_visible());
            let entries = self.entries();
            return self.with_dd(|dd, h| dd.do_message(m.msg_type, visible, &entries, h));
        }
        crate::win::base::do_message(self, m)
    }

    fn on_paint(&self) -> bool {
        let mut dd = std::mem::take(&mut *self.dd.borrow_mut());
        dd.paint(&mut Painter { owner: self }, &mut Host { owner: self });
        *self.dd.borrow_mut() = dd;
        true
    }

    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        self.with_dd(|dd, h| dd.on_key_down(key, h))
    }
}
