use av_iface::msg::{self, MessageId, MessageServer2Ext as _};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;

use av_iface::*;
use av_win::win::{WinInterface, WinRef, Window};

/// The advice list interface, found through interface lookup. It is the subobject at offset 0x150
/// of the window (the interface lookup -> `advice_list_iface`).
pub use av_iface::IID_WIN_ADVICE_LIST;
use framework::cast::*;

/// The HTML window that the list and the tip of the day create via `COM()->CreateInstance(0xaa12e5f5,
/// 0x4a11fd4a)`, by the slots used (still without a port in av_win).
pub trait HTMLWin {
    fn as_igz_win(&self) -> Option<WinRef>;
    /// Scroll position (x, y).
    fn get_scroll_pos(&self) -> (i32, i32);
    /// Scrolls the view back to the top.
    fn set_scroll_pos(&self, x: i32, y: i32);
    /// Scrolls to the anchor.
    fn scroll_to_anchor(&self, anchor: &EngineString);
    /// Takes HTML content as a string, a base URL as a string, and an integer.
    fn set_html(&self, html: &[u8], base_url: &EngineString, flags: i32);
    /// Turns a style on (64, 8, 4).
    fn set_style(&self, style: u32);
    /// Margins.
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32);
    /// Sets a flag on the HTML window. `set_style` above clears a flag instead.
    fn set_flag(&self, flag: i32);
    /// Copies the seven u32 entries (28 bytes) of the text size table into the HTML window.
    fn set_text_size_table(&self, table: &[u32; 7]);
}

/// Class ID of the HTML window component.
pub const CLSID_GZ_WIN_HTML: u32 = 0xaa12_e5f5;
/// Interface ID of the HTML window interface.
pub const IID_IGZ_WIN_HTML: u32 = 0x4a11_fd4a;

/// Creates the HTML window through the component object model. Returns None when it fails.
/// The class comes from av_win, where the HTML window director registers the HTML window
/// (`av_win::html::register_director`).
pub fn gzcom_create_html_win(clsid: u32, iid: u32) -> Option<Rc<dyn HTMLWin>> {
    let w = av_win::com::get_class_object(clsid, iid)?.as_win()?;
    av_win::html::as_html(&*w)?;
    Some(Rc::new(WinHTMLRef(w)))
}

/// The av_win HTML window, seen through its HTML interface. It exposes the window and the methods that the
/// list and the tip of the day use.
pub struct WinHTMLRef(pub WinRef);

impl WinHTMLRef {
    fn html(&self) -> &av_win::html::WinHTML {
        av_win::html::as_html(&*self.0).expect("cGZWinHTML")
    }
}

impl HTMLWin for WinHTMLRef {
    /// Returns this object as the base window interface.
    fn as_igz_win(&self) -> Option<WinRef> {
        Some(self.0.clone())
    }
    /// Reads the scroll position of the HTML window.
    fn get_scroll_pos(&self) -> (i32, i32) {
        self.html().get_scroll_position()
    }
    /// Sets the scroll position of the HTML window.
    fn set_scroll_pos(&self, x: i32, y: i32) {
        self.html().set_scroll_position(x, y);
    }
    /// Scrolls the HTML window to the named anchor.
    fn scroll_to_anchor(&self, anchor: &EngineString) {
        self.html().scroll_to_anchor(anchor.as_str());
    }
    /// Loads HTML into the HTML window, resolving relative links against the base URL.
    fn set_html(&self, html: &[u8], base_url: &EngineString, _flags: i32) {
        self.html().set_document(html, base_url.as_str());
    }
    /// Clears a style flag on the HTML window.
    fn set_style(&self, style: u32) {
        self.html().clear_html_flag(style.cast_signed());
    }
    /// Sets the gutters (margins) of the HTML window.
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        self.html().set_gutters(l, t, r, b);
    }
    /// Sets a flag on the HTML window.
    fn set_flag(&self, flag: i32) {
        self.html().set_html_flag(flag);
    }
    /// Sets the text size table of the HTML window.
    fn set_text_size_table(&self, table: &[u32; 7]) {
        self.html().set_text_size_table(table);
    }
}

/// Message ID for a click on a link in the HTML window.
pub const MSG_HTML_LINK: u32 = 0xe4a8_5d91;
/// SysServPtr<SndSysInterface, 274757586, 600755104>.
pub const SID_SND_SYS: u32 = 600_755_104;
pub const IID_IGZ_SND_SYS: u32 = 274_757_586;
/// Sound played when a link is clicked.
pub const SND_LINK_CLICK: u32 = 0x2a5c_322b;
/// URL prefix that toggles an advice entry's open state.
pub const TRIGGER_TOGGLE: &[u8] = b"sc4://action/toggle?";
pub const TRIGGER_CLOSE: &[u8] = b"sc4://action/close?";
/// Message ID announcing that an advice entry was opened or closed.
pub const MSG_ADVICE_TOGGLED: u32 = <msg::AdviceToggled as MessageId>::ID;
/// Message ID announcing that an advice entry was closed.
pub const MSG_ADVICE_REMOVED: u32 = <msg::AdviceRemoved as MessageId>::ID;

/// `SL::spMS2` (`dyn Any`): the framework's concrete service or an `Rc<dyn MessageServer2Interface>`.
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `sscanf(s, "item=%d", &i) == 1`: the literal, spaces (`isspace`), an optional sign and at least one
/// digit. The `%d` overflows like libc's strtol (saturates to `long` and truncates to `int`).
fn scan_item(s: &[u8]) -> Option<i32> {
    let rest = s.strip_prefix(b"item=")?;
    let mut i = 0;
    while i < rest.len() && matches!(rest[i], b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < rest.len() && (rest[i] == b'+' || rest[i] == b'-') {
        neg = rest[i] == b'-';
        i += 1;
    }
    let start = i;
    let mut v: i64 = 0;
    while i < rest.len() && rest[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add(i64::from(rest[i] - b'0'));
        i += 1;
    }
    if i == start {
        return None;
    }
    Some((if neg { v.saturating_neg() } else { v }).trunc::<i32>())
}

/// The `item` node of the list, counted from the first one: step forward `item` times, or backward for
/// negative values, around the sentinel node. The list is circular with len + 1 nodes. The sentinel is not an
/// entry; reading it would give garbage, so here it panics.
fn list_entry_mut(list: &mut [AdviceEntry], item: i32) -> &mut AdviceEntry {
    let n = list.len().wrap::<i64>() + 1;
    let p = i64::from(item).rem_euclid(n).wrap::<usize>();
    list.get_mut(p).expect("item falls on the std::list sentinel node (the original would read garbage)")
}

/// One advice entry: a close icon, a long title, a short title, a body, link text, the advice object, an open flag, and a flag for entries with no link.
#[derive(Clone, Default)]
pub struct AdviceEntry {
    /// Close icon text.
    /// Title text when open.
    /// Title text when closed.
    pub close_icon: String,
    pub title_open: String,
    pub title_closed: String,
    pub body: String,
    pub link_text: String,
    pub advice: Option<Rc<dyn AdviceInterface>>,
    pub open: bool,
    pub no_links: bool,
}

/// What the HTML child was last loaded with: the child itself, its size and the document.
struct LoadedDocument {
    html: Rc<dyn HTMLWin>,
    size: (i32, i32),
    document: String,
}

/// The advice list window. It holds the base window, the HTML window, the entry list, and the
/// background image.
pub struct WinAdviceList {
    pub base: Window,
    pub html: RefCell<Option<Rc<dyn HTMLWin>>>,
    /// The list of advice entries.
    pub entries: RefCell<Vec<AdviceEntry>>,
    pub bg_image: Cell<u32>,
    pub advice_list_iface: std::cell::OnceCell<Rc<dyn WinAdviceListInterface>>,
    /// Live play only: lets [`Self::rebuild_html`] skip loading the document already shown.
    loaded: RefCell<Option<LoadedDocument>>,
}

impl WinAdviceList {
    /// Creates the list window with no HTML child yet, an empty entry list and background image 0.
    /// Returns the window as its shared `Rc` handle.
    pub fn new() -> Rc<Self> {
        let w = av_win::win::finish_new(Self {
            base: Window::new(),
            html: RefCell::new(None),
            entries: RefCell::new(Vec::new()),
            bg_image: Cell::new(0),
            advice_list_iface: std::cell::OnceCell::new(),
            loaded: RefCell::new(None),
        });
        let face: Rc<dyn WinAdviceListInterface> = Rc::new(AdviceListFace(Rc::downgrade(&w)));
        // The window is what callers hold; its list interface is the face object.
        framework::concrete_slot::publish_role_as(&w, &face);
        let _ = w.advice_list_iface.set(face);
        w
    }
    /// Stores the background image ID.
    pub fn set_bg_image(&self, v: u32) {
        self.bg_image.set(v);
    }
    /// Removes all advice entries from the list.
    pub fn clear_list(&self) {
        self.entries.borrow_mut().clear();
    }
    /// Scrolls the HTML child to the anchor. Does not check that the HTML child exists.
    pub fn scroll_to_anchor(&self, anchor: &EngineString) {
        if let Some(h) = self.html.borrow().clone() {
            h.scroll_to_anchor(anchor);
        }
    }
    /// Disables the HTML child's vertical scrollbar (style flag 8).
    pub fn disable_vertical_scrollbar(&self) {
        self.forget_loaded_document();
        if let Some(h) = self.html.borrow().clone() {
            h.set_style(8);
        }
    }
    /// Sets the gutters on the HTML child, if it exists.
    pub fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        self.forget_loaded_document();
        if let Some(h) = self.html.borrow().clone() {
            h.set_gutters(l, t, r, b);
        }
    }
    /// Appends a new empty entry to the end of the list and fills it in; the filled entry is the last one, found through the list's back link.
    /// Also writes the background image field.
    #[allow(clippy::too_many_arguments)]
    pub fn add_entry(
        &self,
        title_open: &EngineString,
        title_closed: &EngineString,
        body: &EngineString,
        link_text: &EngineString,
        open: bool,
        advice: Option<&Rc<dyn AdviceInterface>>,
        close_icon: &EngineString,
        no_links: bool,
        bg: u32,
    ) {
        let mut list = self.entries.borrow_mut();
        list.push(AdviceEntry::default());
        let e = list.last_mut().expect("push");
        e.open = open;
        e.title_open = title_open.as_str().to_string();
        e.title_closed = title_closed.as_str().to_string();
        e.link_text = link_text.as_str().to_string();
        e.body = body.as_str().to_string();
        e.advice = advice.cloned();
        e.close_icon = close_icon.as_str().to_string();
        e.no_links = no_links;
        drop(list);
        self.bg_image.set(bg);
    }
    /// Builds the HTML of the entries table for the given width.
    pub fn build_html(&self, width: i32) -> String {
        let mut h = if self.bg_image.get() == 0 {
            "<HTML><HEAD></HEAD><BODY BGCOLOR=\"#dee8e3\"><FONT FACE=\"Arta\" SIZE=3><TABLE BORDER=0>".to_string()
        } else {
            format!(
                "<HTML><HEAD></HEAD><BODY BACKGROUND=\"sc4://HTML/46a006b0/{:x}\"><FONT FACE=\"Arta\" SIZE=3><TABLE BORDER=0>",
                self.bg_image.get()
            )
        };
        let mid = format!("</TD><TD WIDTH=\"{}\">", width.wrapping_sub(61));
        for (i, e) in self.entries.borrow().iter().enumerate() {
            let i = i.trunc::<i32>();
            h.push_str("<TR><TD WIDTH=\"18\">");
            let title = if e.open { &e.title_open } else { &e.title_closed };
            if !e.no_links {
                let _ = write!(h, "<A NAME=\"item{i}\" HREF=\"sc4://action/toggle?item={i}\">");
            }
            h.push_str(title);
            if !e.no_links {
                h.push_str("</A>");
            }
            h.push_str(&mid);
            if !e.no_links {
                let _ = write!(h, "<A HREF=\"sc4://action/toggle?item={i}\"><SPAN STYLE=\"text-decoration: none\">");
            }
            h.push_str(e.link_text.as_str());
            if !e.no_links {
                h.push_str("</SPAN></A>");
            }
            if e.open {
                h.push_str("<BR>");
                h.push_str(e.body.as_str());
            }
            let _ = write!(h, "</TD><TD WIDTH=\"18\"><A NAME=\"item{i}\" HREF=\"sc4://action/close?item={i}\">");
            h.push_str(e.close_icon.as_str());
            h.push_str("</A></TD></TR>");
        }
        h.push_str("</TABLE></FONT></BODY></HTML>");
        h
    }
}

impl WinAdviceList {
    /// Rebuilds the HTML display. If `keep` is set, the scroll position is saved first.
    /// The HTML is built using the HTML child's width and loaded with the `sc4://` base URL.
    /// In live play, a document identical to the one already shown at the same size is not loaded again (loading parses it and reloads its images); only the scroll position is reset when `keep` is not set.
    pub fn rebuild_html(&self, keep: bool) {
        let Some(html) = self.html.borrow().clone() else { return };
        let size = html.as_igz_win().map_or((0, 0), |w| (w.get_w(), w.get_h()));
        let s = self.build_html(size.0);
        let shown = !framework::clock::deterministic()
            && self.loaded.borrow().as_ref().is_some_and(|l| {
                std::ptr::addr_eq(Rc::as_ptr(&l.html), Rc::as_ptr(&html)) && l.size == size && l.document == s
            });
        if shown {
            if !keep {
                html.set_scroll_pos(0, 0);
            }
            return;
        }
        let pos = if keep { html.get_scroll_pos() } else { (0, 0) };
        html.set_html(s.as_bytes(), &EngineString::from_str("sc4://"), 0);
        if keep {
            html.set_scroll_pos(pos.0, pos.1);
        }
        *self.loaded.borrow_mut() = Some(LoadedDocument { html, size, document: s });
    }
    /// Makes the next [`Self::rebuild_html`] load its document even if the text is the same.
    fn forget_loaded_document(&self) {
        *self.loaded.borrow_mut() = None;
    }
    /// Initialises the window once. If it is already started (flag 0x4000), returns true.
    /// Otherwise it initialises the base window, creates the HTML child, sizes it to the window, clears flag 64, adds it as a child and stores it. Returns false if creation fails.
    /// The child list keeps the reference after `ChildAdd`, so the local reference is released afterwards.
    pub fn init_list(&self) -> bool {
        self.init_list_with(self, &|| av_win::win::base::init(self), &gzcom_create_html_win)
    }
    /// Body of `init_list`. The window's virtual calls and the base init call go through `this` and `gz_init`, so tests can intercept them.
    pub fn init_list_with(
        &self,
        this: &dyn WinInterface,
        gz_init: &dyn Fn() -> bool,
        create_html: &dyn Fn(u32, u32) -> Option<Rc<dyn HTMLWin>>,
    ) -> bool {
        if this.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        if !gz_init() {
            return false;
        }
        let Some(html) = create_html(CLSID_GZ_WIN_HTML, IID_IGZ_WIN_HTML) else {
            return false;
        };
        let hw = html.as_igz_win().expect("cIGZWinHTML::AsIGZWin");
        let (w, h) = (this.get_w(), this.get_h());
        hw.set_area(0, 0, w, h);
        html.set_style(64);
        let hw = html.as_igz_win().expect("cIGZWinHTML::AsIGZWin");
        this.child_add(&hw);
        *self.html.borrow_mut() = Some(html);
        true
    }
    /// Shuts down the list: clears the entries, then shuts down the base window.
    pub fn shutdown_list(&self) -> bool {
        self.clear_list();
        self.forget_loaded_document();
        av_win::win::base::shutdown(self)
    }
    /// Sets the base window's area, and sets the HTML child to (0, 0) with width `r - l` and height `b - t`.
    pub fn set_area_list(&self, l: i32, t: i32, r: i32, b: i32) {
        av_win::win::base::set_area(self, l, t, r, b);
        if let Some(w) = self.html.borrow().as_ref().and_then(|h| h.as_igz_win()) {
            w.set_area(0, 0, r.wrapping_sub(l), b.wrapping_sub(t));
        }
    }
    /// Handles messages. A click on an HTML link plays the link-click sound.
    /// A URL starting with `sc4://action/toggle?` inverts the entry named by `item=N` and posts the toggle message. A URL starting with `sc4://action/close?` closes the advice list and sends the removal message.
    /// Both rebuild the HTML and return false.
    /// Other URLs go to the link handler, and the result is true when its `DoURL` returns false.
    /// All other messages go to the base window's handling.
    pub fn do_message_list(&self, m: &mut av_win::Message) -> bool {
        if m.msg_type != MSG_HTML_LINK {
            return av_win::win::base::do_message(self, m);
        }
        // A followed link may leave the HTML child showing something else.
        self.forget_loaded_document();
        let url = m.text().expect("the link's cRZString* (p2)");
        let url = &*url;
        // Posts a click event to the sound system service, if a framework and service are
        // available.
        // Without a framework or service, nothing happens.
        if let Some(ss) = ctx().try_snd_sys_service() {
            ss.post_event_data(1, SND_LINK_CLICK, 0, 0, 0);
        }
        let u = url.as_str().as_bytes();
        if u.starts_with(TRIGGER_TOGGLE) {
            if let Some(i) = scan_item(&u[TRIGGER_TOGGLE.len()..]) {
                let advice = {
                    let mut list = self.entries.borrow_mut();
                    let e = list_entry_mut(&mut list, i);
                    e.open = !e.open;
                    (e.advice.clone().expect("cAdviceEntry +0xd0 null (the original does not test)"), e.open)
                };
                let (advice, open) = advice;
                sl_ms2().expect("SL::spMS2 (unchecked)").post(
                    &msg::AdviceToggled {
                        advisor_id: i64::from(advice.get_advisor_id()).cast_unsigned(),
                        mood: advice.get_mood(),
                    },
                    false,
                );
                advice.set_flags(0x20, open);
                self.rebuild_html(true);
            }
            return false;
        }
        if u.starts_with(TRIGGER_CLOSE) {
            if let Some(i) = scan_item(&u[TRIGGER_CLOSE.len()..]) {
                let advice = {
                    let mut list = self.entries.borrow_mut();
                    list_entry_mut(&mut list, i)
                        .advice
                        .clone()
                        .expect("cAdviceEntry +0xd0 null (the original does not test)")
                };
                advice.set_flags(8, true);
                sl_ms2()
                    .expect("SL::spMS2 (unchecked)")
                    .send(&msg::AdviceRemoved { advice: Some(advice.clone()), data1: MSG_ADVICE_REMOVED });
                self.rebuild_html(true);
            }
            return false;
        }
        !::av_automata::html_link_handler::HTMLLinkHandler.do_url(url, std::ptr::null_mut())
    }
}

impl WinInterface for WinAdviceList {
    av_win::impl_win_plumbing!(base);
    /// Answers queries for the base window interfaces and for the advice-list interface (ID `0xca1492a2`).
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_ADVICE_LIST || av_win::win::base::query_interface(iid)
    }
    fn do_message(&self, m: &mut av_win::Message) -> bool {
        self.do_message_list(m)
    }
    fn init(&self) -> bool {
        self.init_list()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_list()
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.set_area_list(l, t, r, b);
    }
}
/// The advice-list interface view of a window; its methods forward to the window.
pub struct AdviceListFace(pub std::rc::Weak<WinAdviceList>);

impl AdviceListFace {
    fn list(&self) -> Rc<WinAdviceList> {
        self.0.upgrade().expect("cSC4WinAdviceList viva")
    }
}

impl framework::Object for AdviceListFace {
    // Querying for the advice-list or base unknown interface returns the face. AddRef and Release use the window's normal reference counting with no extra side effect.
    framework::interfaces! { AdviceListFace {
        dyn WinAdviceListInterface => |o| o.list().advice_list_iface.get().cloned(),
        dyn framework::Object => |o| o.list().advice_list_iface.get().cloned().map(|f| f as Rc<dyn framework::Object>),
    } }
}

impl WinAdviceListInterface for AdviceListFace {
    /// Returns the window as the base window interface.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        Some(self.list() as Rc<dyn WinInterface>)
    }
    fn add_entry(
        &self,
        dot: &EngineString,
        down: &EngineString,
        body: &EngineString,
        title: &EngineString,
        open: bool,
        advice: Option<&Rc<dyn AdviceInterface>>,
        tooltip: &EngineString,
        selected: bool,
        bg_image_id: u32,
    ) {
        self.list().add_entry(dot, down, body, title, open, advice, tooltip, selected, bg_image_id);
    }
    /// Rebuilds the HTML for the advice list.
    fn rebuild_html(&self, force: bool) {
        self.list().rebuild_html(force);
    }
    /// Sets the list's background image.
    fn setbg_image(&self, id: u32) {
        self.list().set_bg_image(id);
    }
    /// Clears the list.
    fn clear_list(&self) {
        // The owner of this window holds a reference that keeps it alive until shutdown. The face
        // here is weak, so at quit the window can be gone first. Its list went with it, so clearing
        // is a no-op then.
        if let Some(l) = self.0.upgrade() {
            l.clear_list();
        }
    }
    framework::delegate! { to self.list();
        /// Sets the four gutter values.
        fn set_gutters(&self, left: i32, top: i32, right: i32, bottom: i32);
        /// Scrolls the list so the given anchor is in view.
        fn scroll_to_anchor(&self, anchor: &EngineString);
        /// Disables the vertical scrollbar.
        fn disable_vertical_scrollbar(&self);
    }
}

// Reference counting is delegated to the embedded `Window`, which is the `Rc`.
// Returns `this` as the `Window` interface.
// Dropping the list clears the `Vec` and drops the embedded `Window`.
// Dropping and cloning an `AdviceEntry` are handled by its `Drop` and `Clone` implementations.

#[cfg(test)]
mod tests;
