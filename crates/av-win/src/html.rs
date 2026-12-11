//! The HTML text window that shows the advisor list, the tip of the day and the credits.
//! It holds the document it parses in `set_document`, lays it out and draws it, scrolls (keys, wheel, scrollbars, anchors) and hit-tests for links.
//! Its services come from [`crate::html_doc::env::GameHtmlEnv`]: the game services, the font system and the local image loader.
//! Registered by the WWW COM director via [`register_director`].
//! Loading by URL (`set_url`) goes through the WWW system's `LoadDocument` in [`crate::www`]: an `sc4://` page comes from the URL handler, a `file:` page from disk, and the network schemes fail the way the stub loaders do.
//! An anchor URL (`#name`) of the current document is served by `scroll_to_anchor`.
//! Resolving a relative URL against the base needs the URL merge, which is not yet implemented (a `todo!`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::Object;
use framework::math::Rect;
use framework::message2::{Message2, MessageRef, MessageTarget2Interface, TargetRef};

use crate::controls::scrollbar::{WinScrollbarInterface, as_scrollbar};
use crate::controls::value_support::am_capturing;
use crate::flags::INITIALIZED;
use crate::html_doc::HTMLDocument;
use crate::html_doc::display::DrawContext;
use crate::html_doc::elements::{ElementData, HtmlEnv};
use crate::html_doc::env::{GameHtmlEnv, load_image};
use crate::message::Message;
use crate::rz::Cursor;
use crate::win::{WinInterface, WinRef, Window, base};
use crate::www::system::WWWSystemInterface;
use crate::www::url::URL;

/// Class ID of the window as a signed 32-bit value: -1441602059.
pub const CLSID_GZ_WIN_HTML: u32 = 0xaa12_e5f5;
/// Interface ID of the HTML window interface.
pub const IID_IGZ_WIN_HTML: u32 = 0x4a11_fd4a;
/// Interface ID of the message-target-2 interface the window also exposes.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID of the base window interface; the window answers it with itself.
pub const IID_IGZ_WIN: u32 = 0x22ba_0121;
/// Director ID of the WWW COM director: 0x649b0fbe (1687883710).
pub const DIRECTOR_ID: u32 = 0x649b_0fbe;
/// Load status message sent to the notification target when a load is cancelled or a document is set (-458728049).
pub const MSG_LOAD_STATUS: u32 = 0xe4a8_5d8f;
/// Key-down message, sent first to the notification target (-458728051).
pub const MSG_KEY_DOWN: u32 = 0xe4a8_5d8d;
/// Command ID of the scrollbar command handled by the window's command handler (0x887113a3 / -2005855325).
pub const CMD_SCROLL: u32 = 0x8871_13a3;
/// WWWSystemInterface service (SysServPtr<WWWSystemInterface, 0x449b1912, 0x449b1939>, Init).
pub const SID_WWW_SYSTEM: u32 = 0x449b_1939;
pub const IID_IGZ_WWW_SYSTEM: u32 = 0x449b_1912;
/// GZCOM CLSID of WWWSystem, Init's fallback (-2070210294).
pub const CLSID_GZ_WWW_SYSTEM: u32 = 0x849b_190a;
/// The image factory, created in Init from the class id 0xa2ffb5d3 and interface id 0x02ffbb60 and
/// stored in `av_image`.
pub const CLSID_GZ_GIMEX_FACTORY: u32 = 0xa2ff_b5d3;
pub const IID_IGZ_GIMEX_FACTORY: u32 = 0x02ff_bb60;

/// `GZCOM()->CreateInstance(clsid, iid)` / the framework's `GetSystemService`, for Init. av_win has
/// no GZCOM of its own; the app installs this. Without it the objects stay null, as when the
/// original's GZCOM has no such class.
pub type ComHook = fn(clsid: u32, iid: u32) -> Option<Rc<dyn Object>>;

thread_local! {
    static GZCOM: Cell<Option<ComHook>> = const { Cell::new(None) };
    static SYS_SERVICE: Cell<Option<ComHook>> = const { Cell::new(None) };
}

/// Installs `GZCOM()->CreateInstance` for the HTML window.
pub fn set_gzcom_hook(f: Option<ComHook>) {
    GZCOM.with(|g| g.set(f));
}
/// Installs `GetFramework()->GetSystemService` for the HTML window.
pub fn set_sys_service_hook(f: Option<ComHook>) {
    SYS_SERVICE.with(|g| g.set(f));
}
fn gzcom(clsid: u32, iid: u32) -> Option<Rc<dyn Object>> {
    GZCOM.with(std::cell::Cell::get).and_then(|f| f(clsid, iid))
}
fn sys_service(sid: u32, iid: u32) -> Option<Rc<dyn Object>> {
    SYS_SERVICE.with(std::cell::Cell::get).and_then(|f| f(sid, iid))
}

/// The HTML document, which is also the document of the draw context.
pub type HTMLDocumentRef = Rc<RefCell<HTMLDocument>>;

/// Link message sent when a link is followed (-458728047); the URL is passed as `obj`.
pub const MSG_LINK: u32 = 0xe4a8_5d91;

/// The HTML window. Its base window is held in `base`.
pub struct WinHTML {
    pub base: Window,
    /// The area to paint in: the window area less the gutters.
    pub paint_area: Cell<Rect>,
    /// The visible rect of the document (scroll position: left, top).
    pub view: Cell<Rect>,
    /// Native form of the fill colour, as produced when the fill colour is set.
    pub fill_native: Cell<u32>,
    /// The HTML document, if one is set.
    pub document: RefCell<Option<HTMLDocumentRef>>,
    /// Whether the blink redraw timer runs.
    pub blink_timer: Cell<bool>,
    /// Base URL used to resolve relative links, shared with the document's environment.
    pub base_url: Rc<RefCell<Vec<u8>>>,
    /// A string, the URL being loaded (copied to `url` when its document is set).
    pub new_url: RefCell<String>,
    /// The cursor shown over links (cursor 18, else 17, else 1).
    pub link_cursor: RefCell<Option<Rc<Cursor>>>,
    /// The default cursor (cursor 1).
    pub arrow_cursor: RefCell<Option<Rc<Cursor>>>,
    /// A string holding the path of the stand-in image ("Missing.jpg" in Init).
    pub missing_bitmap_path: RefCell<String>,
    /// Set to 250 in the constructor.
    pub flags: Cell<i32>,
    /// Margins left, top, right, bottom (4, 4, 22, 4).
    pub gutters: Cell<(i32, i32, i32, i32)>,
    /// Set to 10, 1, 0 and 1 in the constructor; read by the document.
    pub document_params_274: [Cell<i32>; 4],
    /// The vertical scrollbar.
    pub vscroll: RefCell<Option<WinRef>>,
    /// The horizontal scrollbar.
    pub hscroll: RefCell<Option<WinRef>>,
    /// The outline colour (flag 0x40, `Paint`).
    pub outline_color: Cell<u32>,
    /// The image factory.
    pub gimex: RefCell<Option<Rc<dyn Object>>>,
    /// The text size table (7 u32 values).
    pub text_size_table: Cell<[u32; 7]>,
    /// A string, the full URL (set in Init when not empty).
    pub url: RefCell<String>,
    /// The WWW system.
    pub www: RefCell<Option<Rc<dyn Object>>>,
    /// Progress of loading: 0 none, 1 loading, 2 loaded.
    pub load_status: Cell<u32>,
}

impl WinHTML {
    /// Builds the window: the base window state, then the fill colour set to (192, 192, 192) through the HTML fill-colour setter [`set_fill_color_html`].
    /// The lock, draw context and blink timer hold no state here: the window is single-threaded, and the draw context and timer belong to the document.
    pub fn new() -> Rc<Self> {
        let w = crate::win::finish_new(Self {
            base: Window::new(),
            paint_area: Cell::new(Rect::default()),
            view: Cell::new(Rect::default()),
            fill_native: Cell::new(0),
            document: RefCell::new(None),
            blink_timer: Cell::new(false),
            base_url: Rc::new(RefCell::new(Vec::new())),
            new_url: RefCell::new(String::new()),
            link_cursor: RefCell::new(None),
            arrow_cursor: RefCell::new(None),
            missing_bitmap_path: RefCell::new(String::new()),
            flags: Cell::new(250),
            gutters: Cell::new((4, 4, 22, 4)),
            document_params_274: [Cell::new(10), Cell::new(1), Cell::new(0), Cell::new(1)],
            vscroll: RefCell::new(None),
            hscroll: RefCell::new(None),
            outline_color: Cell::new(0),
            gimex: RefCell::new(None),
            text_size_table: Cell::new([0; 7]),
            url: RefCell::new(String::new()),
            www: RefCell::new(None),
            load_status: Cell::new(0),
        });
        w.set_fill_color_rgb3(192, 192, 192);
        w
    }

    /// Recomputes the paint area as the stored window rect less the gutters; the view keeps its origin and takes the new size.
    /// Returns true when the paint area changed.
    pub fn set_html_paint_area(&self) -> bool {
        let old = self.paint_area.get();
        let a = self.base.area_to_draw_to();
        let (gl, gt, gr, gb) = self.gutters.get();
        let p = Rect {
            left: a.left.wrapping_add(gl),
            top: a.top.wrapping_add(gt),
            right: a.right.wrapping_sub(gr),
            bottom: a.bottom.wrapping_sub(gb),
        };
        self.paint_area.set(p);
        let mut v = self.view.get();
        v.right = p.right.wrapping_sub(p.left).wrapping_add(v.left);
        v.bottom = p.bottom.wrapping_sub(p.top).wrapping_add(v.top);
        self.view.set(v);
        old.left != p.left || old.top != p.top || old.right != p.right || old.bottom != p.bottom
    }

    /// Cancels a load in progress. While loading (status 1), sets the status to 0, sends the load status message (0, 1) to the notification target, and returns false.
    /// Otherwise returns true.
    pub fn cancel_current_load_request(&self) -> bool {
        if self.load_status.get() != 1 {
            return true;
        }
        self.load_status.set(0);
        self.send_load_status(0);
        false
    }

    /// The message {0xe4a85d8f, this, status, 1} sent to the notification target.
    fn send_load_status(&self, status: u64) {
        self.send_load_status_flag(status, 1);
    }

    /// The same with the last word given (`SetURL` starts a load with {.., 1, 0}).
    fn send_load_status_flag(&self, status: u64, last_value: u64) {
        if let Some(t) = self.base.notification_target() {
            let mut m = Message::new(MSG_LOAD_STATUS, self.base.handle(), status, last_value);
            self.send_msg(&t, &mut m);
        }
    }

    /// Sets flag bit `f`, updating the flag word only when the bit was not already set.
    pub fn set_html_flag(&self, f: i32) {
        if self.flags.get() & f != 0 {
            return;
        }
        self.set_html_flags(self.flags.get() | f);
    }
    /// Clears flag bit `f`.
    pub fn clear_html_flag(&self, f: i32) {
        if self.flags.get() & f == 0 {
            return;
        }
        self.set_html_flags(self.flags.get() & !f);
    }
    /// Reports whether flag bit `f` is set.
    pub fn is_html_flag_set(&self, f: i32) -> bool {
        self.flags.get() & f != 0
    }
    /// Replaces the whole flag word with `f`.
    pub fn set_html_flags(&self, f: i32) {
        if self.flags.get() == f {
            return;
        }
        self.flags.set(f);
    }
    /// Returns the whole flag word.
    pub fn get_html_flags(&self) -> i32 {
        self.flags.get()
    }
    /// Returns the gutters as (left, top, right, bottom).
    pub fn get_gutters(&self) -> (i32, i32, i32, i32) {
        self.gutters.get()
    }
    /// Stores the gutters and recomputes the paint area. With a document, its layout is marked stale and the window and its parents are invalidated for redraw.
    pub fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        self.gutters.set((l, t, r, b));
        self.set_html_paint_area();
        if self.mark_layout_stale() {
            self.invalidate_self_and_parents();
        }
    }
    /// Copies the seven u32 text size values into the window.
    pub fn set_text_size_table(&self, t: &[u32; 7]) {
        self.text_size_table.set(*t);
    }

    /// Sets the fill colour from `r`, `g` and `b`, and updates the native fill colour from them.
    pub fn set_fill_color_html(&self, r: u8, g: u8, b: u8) {
        // The fill colour is packed as r << 16 | g << 8 | b.
        WinInterface::set_fill_color(self, crate::types::pack_rgb(r, g, b));
        self.fill_native.set(self.make_fill_color(r, g, b));
    }

    /// Returns the current scroll position as (x, y).
    pub fn get_scroll_position(&self) -> (i32, i32) {
        let v = self.view.get();
        (v.left, v.top)
    }
    /// Sets the scroll position. The document size is fetched first (laying it out if needed), then the position is clamped to the body's draw rect less the view size.
    /// A changed position moves the view, sets the horizontal and vertical scrollbar values, and invalidates the window.
    /// Without a document, nothing happens.
    pub fn set_scroll_position(&self, x: i32, y: i32) {
        self.get_document_size();
        let (x0, y0) = self.get_scroll_position();
        let v = self.view.get();
        let (w, h) = (v.right.wrapping_sub(v.left), v.bottom.wrapping_sub(v.top));
        let Some((bw, bh)) = self.body_extent() else { return };
        let nx = bw.wrapping_sub(w).min(x).max(0);
        let ny = bh.wrapping_sub(h).min(y).max(0);
        if x0 == nx && y0 == ny {
            return;
        }
        self.view.set(Rect { left: nx, top: ny, right: w.wrapping_add(nx), bottom: h.wrapping_add(ny) });
        if let Some(sb) = self.hscroll.borrow().clone() {
            scrollbar(&sb).map(|s| WinScrollbarInterface::set_value(s, nx));
        }
        if let Some(sb) = self.vscroll.borrow().clone() {
            scrollbar(&sb).map(|s| WinScrollbarInterface::set_value(s, ny));
        }
        self.invalidate_self_and_parents();
    }
    /// Scrolls so the anchor's draw rect is visible. The anchor must be laid out first.
    /// With view width `viewW` and the anchor rect `r`: `d = viewW + x - r.right; if d < 0 { x = d + r.left }; if r.left < x { x = r.left }`, and the same in y. Then the scroll position is set.
    /// The view size is the view area less the gutters. The document is used without a presence check.
    pub fn scroll_to_anchor(&self, anchor: &str) -> bool {
        let Some(d) = self.doc() else { return false };
        let r = {
            let doc = d.borrow();
            let Some(id) = doc.find_anchor(anchor.as_bytes()) else { return false };
            let Some(e) = doc.body.as_ref().and_then(|b| b.find(id)) else { return false };
            if !e.laid_out.get() {
                return false;
            }
            e.draw_rect.get()
        };
        let a = self.base.area();
        let (gl, gt, gr, gb) = self.gutters.get();
        let vw = a.right.wrapping_sub(a.left).wrapping_sub(gl).wrapping_sub(gr);
        let vh = a.bottom.wrapping_sub(a.top).wrapping_sub(gt).wrapping_sub(gb);
        let (mut x, mut y) = self.get_scroll_position();
        let dx = vw.wrapping_add(x).wrapping_sub(r.right);
        if dx < 0 {
            x = dx.wrapping_add(r.left);
        }
        if r.left < x {
            x = r.left;
        }
        let dy = vh.wrapping_add(y).wrapping_sub(r.bottom);
        if dy < 0 {
            y = dy.wrapping_add(r.top);
        }
        if r.top < y {
            y = r.top;
        }
        self.set_scroll_position(x, y);
        true
    }
    /// Returns the body's draw rect right and bottom, laying out first when the layout is stale, or (0, 0) without a body.
    /// The document is read without checking it first.
    pub fn get_document_size(&self) -> (i32, i32) {
        if self.doc().is_none_or(|d| d.borrow().body.is_none()) {
            return (0, 0);
        }
        self.layout_if_stale();
        self.body_extent().unwrap_or((0, 0))
    }

    /// The document.
    pub fn doc(&self) -> Option<HTMLDocumentRef> {
        self.document.borrow().clone()
    }
    /// The body's draw rect (right, bottom), read from the document's body.
    fn body_extent(&self) -> Option<(i32, i32)> {
        let d = self.doc()?;
        let doc = d.borrow();
        let r = doc.body.as_ref()?.draw_rect.get();
        Some((r.right, r.bottom))
    }
    /// Marks the document's page layout as stale (with 0); true when there is a document.
    fn mark_layout_stale(&self) -> bool {
        match self.doc() {
            Some(d) => {
                d.borrow_mut().mark_page_layout_status(false);
                true
            }
            None => false,
        }
    }
    /// The draw context as the paint sees it: the buffer drawn to (copied by `Paint`), the paint
    /// area (`paint_area`), the view (`view`), the native fill colour (`fill_native`). Built for
    /// each use: What is kept between uses (line state and margin stacks) is reset by
    /// `InitForFreshPainting` and emptied by the body's Layout/Draw.
    fn draw_context<'a>(&self, env: &'a dyn HtmlEnv) -> DrawContext<'a> {
        let mut c = DrawContext::new(env);
        c.target = self.base.buffer_to_draw_to_ref();
        c.screen = self.paint_area.get();
        c.doc = self.view.get();
        c.bg_color = self.fill_native.get();
        c
    }
    /// Layout step shared by painting and document-size queries. When the page layout is not done, it initialises fresh painting, lays out the body, runs post-layout, marks the page layout done, and rechecks whether scrollbars must be added or removed.
    fn layout_if_stale(&self) {
        let Some(d) = self.doc() else { return };
        {
            let doc = d.borrow();
            let Some(body) = doc.body.as_ref() else { return };
            if doc.is_page_layout_done() {
                return;
            }
            let env = doc.env.clone().expect("cHTMLDocument without its environment");
            let mut ctx = self.draw_context(&*env);
            ctx.init_for_fresh_painting();
            body.layout(&mut ctx);
            body.post_layout();
        }
        d.borrow_mut().mark_page_layout_status(true);
        self.test_for_possible_scroll_bar_addition_or_removal();
    }

    /// Sets the base URL used to resolve relative links.
    pub fn set_base_url(&self, url: &str) -> bool {
        *self.base_url.borrow_mut() = url.as_bytes().to_vec();
        true
    }

    /// Notifies the target of a link jump, passing the URL string as `obj`.
    /// If the target handled it and flag 0x20 is set, loads the URL without forcing a reload.
    pub fn do_link_jump(&self, url: &[u8]) -> bool {
        let s = framework::string::EngineString::from_str(&String::from_utf8_lossy(url));
        let handled = match self.base.notification_target() {
            Some(t) => {
                let mut m = Message::new(MSG_LINK, self.base.handle(), 0, 0)
                    .with_payload(crate::message::WinPayload::Text(Rc::new(s)));
                self.send_msg(&t, &mut m)
            }
            None => false,
        };
        if handled && self.flags.get() & 0x20 != 0 {
            self.set_url(&String::from_utf8_lossy(url), false);
        }
        handled
    }

    /// Sets the URL by wrapping the string as a URL and loading it.
    /// An anchor of the current document (`#name`) is served by `scroll_to_anchor`. Resolving other relative URLs against the base needs the URL merge, which is not yet implemented.
    pub fn set_url(&self, url: &str, force: bool) -> bool {
        if let Some(a) = url.strip_prefix('#') {
            return self.scroll_to_anchor(a);
        }
        let u = URL::from_str(url);
        self.set_url_rzurl(&u, force)
    }

    /// Loads a URL into the window. Returns false until the window is initialised and holds the WWW system, and for an empty URL.
    /// Without `force`, the URL already shown is not reloaded and the result is true. The pending URL is the current one when the strings are equal, otherwise the new string resolved against the base URL.
    /// While a load runs, an equal URL is left alone (true) and a different one cancels it.
    /// Then the status is set to 1 and the load status message (1, 0) goes to the notification target. The WWW system is asked to load the pending URL, with this window as the message target, preference 0, no custom data, and `force` set when the URL changed.
    /// A job id of 0 resets the status to 0 with message (0, 1). Returns true.
    pub fn set_url_rzurl(&self, url: &URL, force: bool) -> bool {
        if !self.get_flag(INITIALIZED) {
            return false;
        }
        let Some(www) = self.www.borrow().clone() else { return false };
        let full = url.get_full_url();
        if full.is_empty() {
            return false;
        }
        let same = self.url.borrow().as_bytes() == &full[..];
        if !force && same {
            return true;
        }
        let (pending, changed): (URL, bool) = if same {
            let mut p = URL::new();
            p.assign(url);
            p.set_full_url(self.url.borrow().as_bytes(), true);
            (p, false)
        } else {
            let mut p = URL::new();
            let base = self.base_url.borrow().clone();
            let base = URL::from_bytes(&base);
            p.change_url(&full, Some(&base));
            (p, true)
        };
        *self.new_url.borrow_mut() = String::from_utf8_lossy(&pending.get_full_url()).into_owned();
        if self.load_status.get() == 1 {
            if same {
                return true;
            }
            self.cancel_current_load_request();
        }
        self.load_status.set(1);
        self.send_load_status_flag(1, 0);
        let target: Option<TargetRef> = self.base.this().map(|w| Rc::new(HtmlTarget(Rc::downgrade(&w))) as TargetRef);
        let Some(sys) = framework::object::role::<dyn WWWSystemInterface, _>(&www) else {
            self.load_status.set(0);
            self.send_load_status_flag(0, 1);
            return true;
        };
        let pend = URL::from_bytes(self.new_url.borrow().as_bytes());
        let id = sys.load_document(&pend, target, 0, 0, changed);
        if id == 0 {
            self.load_status.set(0);
            self.send_load_status_flag(0, 1);
        }
        true
    }

    /// Handles only the WWW system's job-result message (1970635907); any other message returns false.
    /// A failed job (second data field 0) while loading gives status 2 when a document is held, otherwise 0.
    /// A successful one with data goes through the internal document setter, using the pending URL as base; a failure leaves the status alone, and success gives status 2.
    /// Either way the load status message (status, 1) is sent and the window is invalidated. Returns true.
    pub fn do_message(&self, msg: &dyn Message2) -> bool {
        if msg.get_type() != crate::www::system::MSG_JOB_RESULT {
            return false;
        }
        let ok = msg.get_data(2) != 0;
        if self.load_status.get() != 1 {
            return true;
        }
        let status = if ok {
            // SAFETY: the job outlives the notification that carries it (SendJobResultNotification).
            let data = unsafe { crate::www::system::job_from_message(msg) }.map(|j| j.data.clone()).unwrap_or_default();
            if !data.is_empty() {
                let base = self.new_url.borrow().clone();
                if !self.internal_set_document(&data, &base) {
                    return true;
                }
            }
            2
        } else if self.document.borrow().is_some() {
            2
        } else {
            0
        };
        self.load_status.set(status);
        self.send_load_status_flag(u64::from(status), 1);
        self.invalidate_self();
        true
    }

    /// Returns the current load status.
    pub fn get_load_status(&self) -> u32 {
        self.load_status.get()
    }

    /// Sets the document from HTML and a base URL. If the internal setter succeeds, the status becomes 2 (sending the load status message when it changed), the window is invalidated, and the result is true.
    pub fn set_document(&self, html: &[u8], base_url: &str) -> bool {
        if !self.internal_set_document(html, base_url) {
            return false;
        }
        if self.load_status.get() != 2 {
            self.load_status.set(2);
            self.send_load_status(2);
        }
        self.invalidate_self_and_parents();
        true
    }
    /// Parses the HTML into a new reference-counted document bound to the WWW system and base URL. With a non-zero text size table, the document's font sizes are set from it. A failed parse discards the document and returns false.
    /// Under the lock: the blink timer starts (every 500 ms) when the document has blinking content and is not already running, and stops when it is running without blinking. The base URL is set, and the view returns to the origin at the paint area's size.
    /// The old document is shut down and released. The window and its draw context now reference the new one, the shown URL becomes the pending URL, and both scrollbars are removed. Returns true.
    ///
    /// Images requested during the parse are loaded here, in request order, from the local loader and handed to their elements immediately. The blink timer is only a flag, and the window redraws on its next paint.
    pub fn internal_set_document(&self, html: &[u8], base_url: &str) -> bool {
        let env = Rc::new(GameHtmlEnv::new(self.base_url.clone()));
        let mut doc = HTMLDocument::with_env(env.clone());
        doc.init(base_url.as_bytes());
        let t = self.text_size_table.get();
        if t[0] != 0 {
            doc.set_font_size_table(&t);
        }
        if !doc.parse_sgml_elements(html) {
            return false;
        }
        let requests = std::mem::take(&mut *env.requests.borrow_mut());
        for (id, url) in requests {
            let Some(buf) = load_image(&url) else { continue };
            let size = (buf.width(), buf.height());
            if let Some(e) = doc.body.as_mut().and_then(|b| b.find_mut(id)) {
                let h: crate::html_doc::elements::BufferHandle = buf;
                if matches!(e.data, ElementData::Body { .. }) {
                    e.body_set_bitmap(Some(h));
                } else if e.img_set_bitmap(Some(h), size) {
                    doc.mark_page_layout_status(false);
                }
            }
        }
        let blinking = HTMLDocument::is_blinking_present();
        if blinking != self.blink_timer.get() {
            self.blink_timer.set(blinking);
        }
        self.set_base_url(base_url);
        let p = self.paint_area.get();
        self.view.set(Rect {
            left: 0,
            top: 0,
            right: p.right.wrapping_sub(p.left),
            bottom: p.bottom.wrapping_sub(p.top),
        });
        *self.document.borrow_mut() = Some(Rc::new(RefCell::new(doc)));
        let nu = self.new_url.borrow().clone();
        *self.url.borrow_mut() = nu;
        self.remove_scroll_bar(true, true);
        true
    }

    /// Returns the id of the selectable element at window point (x, y), if the body is laid out and the point is inside the window.
    /// The body's pick is asked at the document point (x + view.left - paint.left, y + view.top - paint.top). An element answering 2 (selectable) gives its id.
    pub fn pick_element(&self, x: i32, y: i32) -> Option<u32> {
        let d = self.doc()?;
        let doc = d.borrow();
        let body = doc.body.as_ref()?;
        if !body.laid_out.get() {
            return None;
        }
        if !self.is_point_in_window_window_coordinates(x, y) {
            return None;
        }
        let (v, p) = (self.view.get(), self.paint_area.get());
        match body.pick(x.wrapping_add(v.left).wrapping_sub(p.left), y.wrapping_add(v.top).wrapping_sub(p.top)) {
            crate::html_doc::elements::PickResult::Hit(id) => Some(id),
            _ => None,
        }
    }

    /// Removes the requested scrollbars that exist. If one was removed and there is a document, its layout is marked stale and the window is invalidated.
    pub fn remove_scroll_bar(&self, vertical: bool, horizontal: bool) {
        let mut removed = false;
        if vertical {
            let v = self.vscroll.borrow_mut().take();
            if let Some(v) = v {
                self.child_delete(&v);
                removed = true;
            }
        }
        if horizontal {
            let h = self.hscroll.borrow_mut().take();
            if let Some(h) = h {
                self.child_delete(&h);
                removed = true;
            }
        }
        if removed && self.mark_layout_stale() {
            self.invalidate_self_and_parents();
        }
    }

    /// Adds a vertical scrollbar (range 0 to 100) when the vertical flag is requested and none exists yet, and a horizontal one likewise. If creation fails, the flag is cleared.
    /// If a bar was added, the layout is marked stale, this window and its parents are invalidated, the bar sizes are reset, and the bar values are refreshed with range.
    /// Scrollbar images are never set by this window, so image setup is skipped.
    pub fn add_scroll_bar(&self, vertical: bool, horizontal: bool) -> bool {
        let mut asked = false;
        if vertical && self.flags.get() & 8 != 0 && self.vscroll.borrow().is_none() {
            let sb = crate::services::wcm().and_then(|m| m.create_scrollbar(0, 2, 0, 100, 0));
            match sb {
                None => self.clear_html_flag(8),
                Some(sb) => {
                    *self.vscroll.borrow_mut() = Some(sb.clone());
                    self.child_add(&sb);
                }
            }
            asked = true;
        }
        if horizontal && self.flags.get() & 4 != 0 && self.hscroll.borrow().is_none() {
            let sb = crate::services::wcm().and_then(|m| m.create_scrollbar(1, 1, 0, 100, 0));
            match sb {
                None => self.clear_html_flag(4),
                Some(sb) => {
                    *self.hscroll.borrow_mut() = Some(sb.clone());
                    self.child_add(&sb);
                }
            }
        } else if !asked {
            return true;
        }
        if self.mark_layout_stale() {
            self.invalidate_self_and_parents();
        }
        self.set_scroll_bar_sizes();
        self.set_scroll_bar_values(true);
        true
    }

    /// Positions the vertical bar along the right edge of the window and the horizontal bar along the bottom edge.
    fn set_scroll_bar_sizes(&self) {
        let (w, h) = (self.get_w(), self.get_h());
        if let Some(v) = self.vscroll.borrow().clone() {
            let vw = v.get_w();
            v.set_area(w + 1 - vw, 0, w, h);
        }
        if let Some(hb) = self.hscroll.borrow().clone() {
            let hh = hb.get_h();
            hb.set_area(0, h - hh, w, h);
        }
    }

    /// With `range`, sets the vertical bar's range to 0 through max(document height - view height, 0), with line size document height / 20 and page size document height / view height + 1.
    /// Its value is the view's top. The horizontal part (range of document width / 15 lines, value of view left) is also applied to the vertical bar slot, which is never created here, so that part is skipped.
    fn set_scroll_bar_values(&self, range: bool) {
        let Some((dw, dh)) = self.body_extent() else { return };
        let v = self.view.get();
        let vb = self.vscroll.borrow().clone();
        if let Some(sb) = vb.as_ref().and_then(|w| scrollbar(w)) {
            if range {
                let vh = v.bottom.wrapping_sub(v.top);
                sb.set_min_max(0, dh.wrapping_sub(vh).max(0));
                sb.set_line_and_page_count(
                    (dh / 20).cast_unsigned(),
                    (if vh == 0 { 0 } else { dh / vh } + 1).cast_unsigned(),
                );
            }
            WinScrollbarInterface::set_value(sb, v.top);
        }
        if self.hscroll.borrow().is_none() {
            return;
        }
        let Some(sb) = vb.as_ref().and_then(|w| scrollbar(w)) else { return };
        if range {
            let vw = v.right.wrapping_sub(v.left);
            sb.set_min_max(0, dw.wrapping_sub(vw).max(0));
            sb.set_line_and_page_count(
                (dw / 15).cast_unsigned(),
                (if vw == 0 { 0 } else { dw / vw } + 1).cast_unsigned(),
            );
        }
        WinScrollbarInterface::set_value(sb, v.left);
    }

    /// With the vertical flag set, removes the vertical bar when the body fits the view height and adds it when it does not. The horizontal flag does the same for width. Removal is checked first.
    pub fn test_for_possible_scroll_bar_addition_or_removal(&self) -> bool {
        let Some((dw, dh)) = self.body_extent() else { return true };
        let v = self.view.get();
        let (mut rm_v, mut add_v, mut rm_h, mut add_h) = (false, false, false, false);
        if self.flags.get() & 8 != 0 {
            let fits = dh <= v.bottom.wrapping_sub(v.top);
            let has = self.vscroll.borrow().is_some();
            rm_v = has && fits;
            add_v = !has && !fits;
        }
        if self.flags.get() & 4 != 0 {
            let has = self.hscroll.borrow().is_some();
            if dw > v.right.wrapping_sub(v.left) {
                add_h = !has;
            } else {
                rm_h = has;
            }
        }
        if rm_h || rm_v {
            self.remove_scroll_bar(rm_v, rm_h);
        }
        if !add_h && !add_v {
            return true;
        }
        self.add_scroll_bar(add_v, add_h);
        true
    }

    fn init_html(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        let r = base::init(self);
        // `get_window_manager()` then `get_cursor_manager()`: the original tests neither.
        let cm = self.get_window_manager().and_then(|m| m.get_cursor_manager());
        let cur = |id| cm.as_ref().and_then(|c| c.get_cursor(id));
        *self.link_cursor.borrow_mut() = cur(18).or_else(|| cur(17)).or_else(|| cur(1));
        *self.arrow_cursor.borrow_mut() = cur(1);
        *self.missing_bitmap_path.borrow_mut() = "Missing.jpg".to_string();
        if self.gimex.borrow().is_none() {
            *self.gimex.borrow_mut() = gzcom(CLSID_GZ_GIMEX_FACTORY, IID_IGZ_GIMEX_FACTORY);
        }
        self.set_caption("HTML Window");
        if self.www.borrow().is_none() {
            let s = sys_service(SID_WWW_SYSTEM, IID_IGZ_WWW_SYSTEM)
                .or_else(|| gzcom(CLSID_GZ_WWW_SYSTEM, IID_IGZ_WWW_SYSTEM));
            *self.www.borrow_mut() = s;
        }
        self.set_html_paint_area();
        if self.url.borrow().is_empty() {
            return r;
        }
        let url = self.url.borrow().clone();
        self.set_url(&url, false);
        r
    }

    /// Cancels any load in progress and drops the objects it holds, then shuts down the base window.
    fn shutdown_html(&self) -> bool {
        if !self.get_flag(INITIALIZED) {
            return true;
        }
        self.cancel_current_load_request();
        *self.gimex.borrow_mut() = None;
        *self.www.borrow_mut() = None;
        *self.link_cursor.borrow_mut() = None;
        *self.arrow_cursor.borrow_mut() = None;
        *self.document.borrow_mut() = None;
        *self.vscroll.borrow_mut() = None;
        *self.hscroll.borrow_mut() = None;
        base::shutdown(self)
    }
}

impl WinInterface for WinHTML {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::HTML(self))
    }
    crate::impl_win_plumbing!(base);

    // Answers the window interface, the id 1, the HTML window interface and the message-target interface; anything else goes to the base window.
    // The HTML window interface has no port trait because callers use the concrete type. The message-target subobject is the HtmlTarget created for each load request, so both are handled as bool-form IIDs.
    crate::win_interface_ids! { WinHTML {
        dyn WinInterface,
        iid crate::ids::IID_IGZUNKNOWN,
        iid IID_IGZ_WIN_HTML,
        iid IID_IGZ_MESSAGE_TARGET2,
    } }
    fn init(&self) -> bool {
        self.init_html()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_html()
    }
    /// Applies the new area through the base window and updates the HTML paint area.
    /// If the size is unchanged, only the parent is invalidated. If the size changed, the document layout is marked stale and this window and its parents are invalidated.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        let a = self.base.area();
        let (w0, h0) = (a.right.wrapping_sub(a.left), a.bottom.wrapping_sub(a.top));
        base::set_area(self, l, t, r, b);
        self.set_html_paint_area();
        let a = self.base.area();
        if w0 == a.right.wrapping_sub(a.left) && h0 == a.bottom.wrapping_sub(a.top) {
            if let Some(p) = self.base.parent() {
                p.invalidate_self_and_parents();
            }
            return;
        }
        if self.mark_layout_stale() {
            self.invalidate_self_and_parents();
        }
    }
    /// Sets the fill colour from separate red, green and blue components.
    fn set_fill_color_rgb3(&self, r: u8, g: u8, b: u8) {
        self.set_fill_color_html(r, g, b);
    }
    /// Draws into the draw context's target. Nothing is drawn until the document is loaded (status 2).
    /// With a body: if the paint area changed, the layout is marked stale, and the body's BGCOLOR becomes the fill colour.
    /// Without a background image and with flag 0x80, the area is filled with the fill colour. With a background image, it is tiled, offset vertically by height minus (view top mod height) unless the background is fixed.
    /// Flag 0x40 draws an outline around the area.
    /// The layout is refreshed if stale, painting is initialised, and the body is drawn.
    /// Without a body, only the flag 0x80 fill is drawn.
    fn on_paint(&self) -> bool {
        if self.load_status.get() != 2 {
            return true;
        }
        let area = self.base.area_to_draw_to();
        let target = self.base.buffer_to_draw_to_ref();
        let fill = |t: &Rc<dyn crate::draw::BufferInterface>| {
            if t.lock(0x8001) {
                t.fill(self.get_fill_color_native(), &area, None);
                t.unlock(0x8001);
            }
        };
        let body_info = self.doc().and_then(|d| {
            let doc = d.borrow();
            match &doc.body.as_ref()?.data {
                ElementData::Body { bgcolor, bitmap, fixed_background, .. } => {
                    Some((*bgcolor, bitmap.clone(), *fixed_background))
                }
                _ => Some((None, None, false)),
            }
        });
        let Some((bgcolor, bitmap, fixed)) = body_info else {
            if self.flags.get() & 0x80 != 0
                && let Some(t) = &target
            {
                fill(t);
            }
            return true;
        };
        if self.set_html_paint_area() {
            self.mark_layout_stale();
        }
        if let Some(c) = bgcolor {
            // Color 0xAARRGGBB; the window keeps 0x00RRGGBB
            WinInterface::set_fill_color(self, c & 0x00ff_ffff);
        }
        let bitmap: Option<Rc<dyn crate::draw::BufferInterface>> = bitmap;
        if let Some(t) = &target {
            match &bitmap {
                None => {
                    if self.flags.get() & 0x80 != 0 {
                        fill(t);
                    }
                }
                Some(b) => {
                    if t.lock(0x8010) {
                        let oy = if fixed {
                            0
                        } else {
                            let h = b.height().cast_signed();
                            h - self.view.get().top % h
                        };
                        crate::controls::graph::rzdraw::draw_blt_tiled(t, b, &b.get_buffer_area(), &area, 0, oy, None);
                        t.unlock(0x8010);
                    }
                }
            }
            if self.flags.get() & 0x40 != 0 && t.lock(0x8008) {
                crate::draw_support::draw_rectangle_outline_buffer(&**t, &area, self.outline_color.get(), 1);
                t.unlock(0x8008);
            }
        }
        self.layout_if_stale();
        let Some(d) = self.doc() else { return true };
        let doc = d.borrow();
        if let Some(body) = doc.body.as_ref() {
            let env = doc.env.clone().expect("cHTMLDocument without its environment");
            let mut ctx = self.draw_context(&*env);
            ctx.init_for_fresh_painting();
            body.draw(&mut ctx);
        }
        true
    }
    /// The notification target is told first. If it handles the key, or there is no body, returns true.
    /// With flag 0x10, the arrow and page keys scroll the view by a 25th of the paint height or the view width. A page is 9/10 of the paint height. Home goes to the origin, and End goes to the bottom with the right edge set to the view height.
    /// 'R' with (flags & 7) == 2 reloads the URL.
    /// A scroll ends by refreshing the scroll bar values and invalidating the window.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let handled = match self.base.notification_target() {
            Some(t) => {
                let mut m = Message::new(MSG_KEY_DOWN, self.base.handle(), u64::from(key), u64::from(flags));
                self.send_msg(&t, &mut m)
            }
            None => false,
        };
        if handled {
            return true;
        }
        let Some((dw, dh)) = self.body_extent() else { return true };
        let scroll = self.flags.get() & 0x10 != 0;
        let p = self.paint_area.get();
        let ph = p.bottom.wrapping_sub(p.top);
        let mut v = self.view.get();
        let up = |v: &mut Rect, step: i32| {
            let vh = v.bottom.wrapping_sub(v.top);
            v.top = v.top.wrapping_sub(step);
            v.bottom = v.top.wrapping_add(vh);
            if v.top < 0 {
                v.top = 0;
                v.bottom = vh;
            }
        };
        let down = |v: &mut Rect, step: i32| {
            let (t0, b0) = (v.top, v.bottom);
            v.top = step.wrapping_add(t0);
            v.bottom = step.wrapping_add(b0);
            if v.bottom > dh {
                v.top = t0.wrapping_sub(b0).wrapping_add(dh);
                v.bottom = dh;
            }
        };
        match key {
            // Page Up (33) is handled here, as is Home when the view is already at the origin.
            33 | 36 if key == 33 || (v.top == 0 && v.left == 0) => {
                if !scroll || v.top <= 0 {
                    return true;
                }
                up(&mut v, ph.wrapping_mul(9) / 10);
            }
            36 => {
                if !scroll {
                    return true;
                }
                let l = v.left;
                v.bottom = v.bottom.wrapping_sub(v.top);
                v.left = 0;
                v.top = 0;
                v.right = v.right.wrapping_sub(l);
            }
            82 => {
                if flags & 7 != 2 {
                    return true;
                }
                let url = self.url.borrow().clone();
                self.set_url(&url, true);
                return true;
            }
            35 => {
                if !scroll || v.bottom == dh {
                    return true;
                }
                let vh = v.bottom.wrapping_sub(v.top);
                let t = dh.wrapping_sub(vh);
                v.top = t;
                v.bottom = dh;
                v.left = 0;
                v.right = vh;
                if t < 0 {
                    v.top = 0;
                    v.bottom = vh;
                }
            }
            37 => {
                if !scroll || v.left <= 0 {
                    return true;
                }
                let vw = v.right.wrapping_sub(v.left);
                v.left = v.left.wrapping_sub(vw / 25);
                v.right = v.left.wrapping_add(vw);
                if v.left < 0 {
                    v.left = 0;
                    v.right = vw;
                }
            }
            38 => {
                if !scroll || v.top <= 0 {
                    return true;
                }
                up(&mut v, ph / 25);
            }
            39 => {
                if !scroll || v.right >= dw {
                    return true;
                }
                let vw = v.right.wrapping_sub(v.left);
                let st = vw / 25;
                v.left = v.left.wrapping_add(st);
                v.right = v.right.wrapping_add(st);
                if v.right > dw {
                    v.left = dw.wrapping_sub(vw);
                    v.right = dw;
                }
            }
            40 => {
                if !scroll || v.bottom >= dh {
                    return true;
                }
                down(&mut v, ph / 25);
            }
            34 => {
                if !scroll || v.bottom >= dh {
                    return true;
                }
                down(&mut v, ph.wrapping_mul(9) / 10);
            }
            _ => return true,
        }
        self.view.set(v);
        self.set_scroll_bar_values(true);
        self.invalidate_self_and_parents();
        true
    }
    /// Forwards the press to the element under the pointer. A link takes the body's active link colour (or the default active colour without a body) and invalidates the window.
    /// The capture lock is a no-op here.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if let Some(id) = self.pick_element(x, y) {
            self.anchor_set_link_color(id, true);
        }
        true
    }
    /// Forwards the release to the element under the pointer. A link takes the body's visited link colour (or the default visited colour without a body).
    /// A link (type 4) then jumps to its absolute HREF if it has one, else to its HREF.
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if let Some(id) = self.pick_element(x, y) {
            let href = self.anchor_set_link_color(id, false);
            if let Some(h) = href {
                self.do_link_jump(&h);
            }
        }
        true
    }
    /// With flag 0x20 set, shows the link cursor over a link and the arrow otherwise, applying the change at once.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.flags.get() & 0x20 != 0 {
            let over_link = self.pick_element(x, y).is_some();
            let c = if over_link { self.link_cursor.borrow().clone() } else { self.arrow_cursor.borrow().clone() };
            self.set_cursor(c, true);
        }
        true
    }
    /// Ignored while capturing. Otherwise sends |delta| / 100 key presses, up (38) for positive and down (40) for negative, with flag 0x10. The 0x10 flag is set only at the end.
    fn on_mouse_wheel(&self, _x: i32, _y: i32, _flags: u32, delta: i32) -> bool {
        if am_capturing(self) {
            return true;
        }
        let f = self.flags.get() | 0x10;
        if delta > 0 && delta.cast_unsigned() >= 100 {
            for _ in 0..(delta.cast_unsigned() / 100) {
                self.on_key_down(38, 0);
            }
        }
        if delta <= -100 {
            for _ in 0..(delta / -100) {
                self.on_key_down(40, 0);
            }
        }
        self.flags.set(f);
        true
    }
    /// A scroll command from the vertical bar (identified by the command parameter) moves the view's top to the bar's value. The horizontal bar sets the view's left instead.
    /// Then invalidates the window.
    fn on_command(&self, code: u32, control_id: u64) -> bool {
        if code != CMD_SCROLL {
            return true;
        }
        let mut v = self.view.get();
        let vb = self.vscroll.borrow().clone();
        let hb = self.hscroll.borrow().clone();
        match (vb, hb) {
            (Some(sb), _) if u64::from(sb.get_id()) == control_id => {
                let vh = v.bottom.wrapping_sub(v.top);
                let val = scrollbar(&sb).map_or(0, WinScrollbarInterface::get_value);
                v.top = val;
                v.bottom = vh.wrapping_add(val);
            }
            (_, Some(sb)) if u64::from(sb.get_id()) == control_id => {
                let vw = v.right.wrapping_sub(v.left);
                let val = scrollbar(&sb).map_or(0, WinScrollbarInterface::get_value);
                v.left = val;
                v.right = vw.wrapping_add(val);
            }
            _ => return true,
        }
        self.view.set(v);
        self.invalidate_self_and_parents();
        true
    }
}

/// The scrollbar of a bar window (`vscroll` and `hscroll` hold that interface).
fn scrollbar(w: &WinRef) -> Option<&crate::controls::scrollbar::WinScrollbar> {
    as_scrollbar(&**w)
}

impl WinHTML {
    /// Sets the anchor's link colour: the body's active link colour on press, or its visited link colour on release (static defaults without a body). Then invalidates. Other elements do nothing.
    /// Returns the absolute HREF if present, else HREF, which the mouse-up handler jumps to.
    fn anchor_set_link_color(&self, id: u32, down: bool) -> Option<Vec<u8>> {
        let d = self.doc()?;
        let href = {
            let mut doc = d.borrow_mut();
            let body = doc.body.as_mut()?;
            let c = match &body.data {
                ElementData::Body { alink, vlink, .. } => {
                    if down {
                        *alink
                    } else {
                        *vlink
                    }
                }
                _ if down => HTMLDocument::get_active_link_color(),
                _ => HTMLDocument::get_visited_link_color(),
            };
            let e = body.find_mut(id)?;
            let ElementData::Anchor { href, href_absolute, .. } = &e.data else { return None };
            let h = href_absolute.clone().or_else(|| href.clone());
            e.set_link_color(c);
            h
        };
        self.invalidate_self_and_parents();
        href
    }
}

/// Shuts the window down, then releases its members.
impl Drop for WinHTML {
    fn drop(&mut self) {
        self.shutdown_html();
    }
}

/// The concrete [`WinHTML`] behind a window, when the window is one.
pub fn as_html(w: &dyn WinInterface) -> Option<&WinHTML> {
    crate::win_class_as!(w, HTML)
}

/// Creates the HTML window's COM object. The director registers it.
pub fn create() -> Option<crate::com::WinObject> {
    Some(crate::com::WinObject::Win(WinHTML::new()))
}

/// The window's message target face as the WWW system holds it: a weak handle to the window,
/// forwarding messages to [`WinHTML::do_message`].
pub struct HtmlTarget(pub std::rc::Weak<dyn WinInterface>);

impl MessageTarget2Interface for HtmlTarget {
    fn do_message(&self, msg: &MessageRef) -> bool {
        let Some(w) = self.0.upgrade() else { return false };
        match w.win_class() {
            Some(crate::win::WinClass::HTML(h)) => h.do_message(&**msg),
            _ => false,
        }
    }
}

/// Registers the HTML window class. A nested Win32 director is also set up, but it registers nothing used on the Mac.
pub fn register_director() {
    crate::com::add_cls(CLSID_GZ_WIN_HTML, create);
}

/// The director's registration of the HTML window class, forwarded to the `Window` registry. Call `register_director` first.
pub fn com_director() -> framework::class_registry::COMDllDirector {
    let mut d = framework::class_registry::COMDllDirector::new();
    d.add_class_forward(CLSID_GZ_WIN_HTML, crate::com::forward);
    d
}

#[cfg(test)]
mod tests;
