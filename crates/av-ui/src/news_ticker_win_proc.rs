//! The news ticker window procedure. It has a body list, a three-line flipper that scrolls every 40 ms through a callback timer, and an advice list ordered by priority.
//! COM references are `Rc`. The `add_ref` and release calls on list nodes and temporaries are explicit because the reference count is observable. The list is a `Vec` kept in the same order.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::controls::r#gen::{WinGenInterface, as_win_gen};
use av_win::message::Message;
use av_win::rz::CallbackTimer;
use av_win::win::{WinInterface, WinProcInterface, WinRef};
use framework::math::Rect;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// IID for the message-target interface, served as the primary interface.
pub const IID_NEWS_TICKER_TARGET: u32 = 0x452294aa;
/// IID for the window-procedure interface, served from the second interface sub-object.
pub const IID_NEWS_TICKER_WIN_PROC: u32 = 0x22e85d8e;

/// Message the ticker subscribes to when advice is activated.
pub const MSG_ADVICE_ADDED: u32 = <msg::AdviceActivated as MessageId>::ID;
pub const MSG_ADVICE_CHANGED: u32 = <msg::AdviceDeactivated as MessageId>::ID;
pub const MSG_ADVISOR_REMOVED: u32 = <msg::AdvisorAdvicesChanged as MessageId>::ID;
pub const MSG_ADVICE_REMOVED: u32 = <msg::AdviceRemoved as MessageId>::ID;
/// The four notifications the ticker subscribes to and unsubscribes from, in this order.
const SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::AdviceDeactivated, msg::AdvisorAdvicesChanged, msg::AdviceActivated, msg::AdviceRemoved];
/// The tick message the news timer posts to the ticker.
pub const MSG_NEWS_TICK: u32 = <msg::NewsTick as MessageId>::ID;
/// IID used to ask an incoming message's unknown object for its advice interface.
pub const IID_ADVICE_IN_MSG: u32 = 0x8a09f5f5;

/// Window ID of the body toggle button, used when the window is created and when handling window messages.
pub const ID_EXPAND_BTN_A: u32 = 0xca2aedcc;
pub const ID_EXPAND_BTN_B: u32 = 0xca2aedcd;
pub const ID_CLOSE_BTN: u32 = 0x4a231510;
pub const ID_BODY_FRAME: u32 = 0xaa231508;
pub const ID_BODY_LIST: u32 = 0x6a231531;
pub const ID_FLIPPER_FRAME: u32 = 0xca2aedc0;
pub const ID_FLIPPER_LIST: u32 = 0xaa12f33c;
pub const ID_FLIPPER_BACK: u32 = 0xca2aeec0;
/// Message type 3 with p1 = button (`DoWinProcMessage`).
pub const MSG_BUTTON_P1: u64 = 0x287259f6;
/// `DoWinProcMessage` types that turn the subscription on/off.
pub const WINMSG_REGISTER: u32 = 0xa2bf8ad5;
pub const WINMSG_UNREGISTER: u32 = 0xa2bf8ad6;
/// Last argument of `AddEntry` in the body (updateBodyTextCtrl) and in the flipper.
pub const BODY_ENTRY_TAG: u32 = 0x14416264;
pub const FLIPPER_ENTRY_TAG: u32 = 0x14416265;

// Markup strings for the flipper lines, built from immediate values. Icons in order: dot, right, down, X.
pub const K_EXPIRED_PRIORITY_HEADER: &str = "<FONT COLOR=\"#8e9499\"";
pub const K_BACKGROUND_HEADER: &str = "<BACKGROUND=\"sc4://HTML/46a006b0/14416264\">";
pub const K_LOW_PRIORITY_HEADER: &str = "<FONT COLOR=\"#3f4967\"";
pub const K_MEDIUM_PRIORITY_HEADER: &str = "<FONT COLOR=\"#095a22\"";
pub const K_HIGH_PRIORITY_HEADER: &str = "<FONT COLOR=\"#b00000\"";
pub const K_HIGHEST_PRIORITY_HEADER: &str = "<BLINK><FONT COLOR=\"#f70a0b\"";
pub const K_STANDARD_PRIORITY_HEADER: &str = "<FONT COLOR=\"#0f0f0f\"";
pub const K_PRIORITY_FOOTER: &str = "</B></FONT>";
pub const K_BODY_FOOTER: &str = "</I></FONT>";
pub const K_HIGHEST_PRIORITY_FOOTER: &str = "</B></FONT></BLINK>";
pub const K_HEADER_FONT: &str = " FACE=\"StocletITC TT\" SIZE=3><B>";
pub const K_HEADER_FONT_J: &str = " FACE=\"StocletITC TT\" SIZE=2><B>";
pub const K_BODY_FONT: &str = "<FONT COLOR=\"#3f4967\" FACE=\"Arta\" SIZE=3><I>";
pub const K_BODY_FONT_DEACTIVE: &str = "<FONT COLOR=\"#8e9499\" FACE=\"Arta\" SIZE=3><I>";
pub const K_ALARM: [&str; 4] = [
    "<IMG SRC=\"sc4://HTML/46a006b0/14416250\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416251\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416252\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416253\">",
];
pub const K_BAD: [&str; 4] = [
    "<IMG SRC=\"sc4://HTML/46a006b0/14416254\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416255\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416256\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416257\">",
];
pub const K_NEUTRAL: [&str; 4] = [
    "<IMG SRC=\"sc4://HTML/46a006b0/14416258\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/14416259\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/1441625A\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/1441625B\">",
];
pub const K_GOOD: [&str; 4] = [
    "<IMG SRC=\"sc4://HTML/46a006b0/1441625C\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/1441625D\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/1441625E\">",
    "<IMG SRC=\"sc4://HTML/46a006b0/1441625F\">",
];

pub type AdviceRef = Rc<dyn AdviceInterface>;

fn same<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn same_opt(a: Option<&AdviceRef>, b: Option<&AdviceRef>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => same(x, y),
        (None, None) => true,
        _ => false,
    }
}

/// A window requested as WinAdviceListInterface (`GetChildAsRecursive` with the IID 0xca1492a2): the control
/// answers with the `Rc<dyn WinAdviceListInterface>` in the `query_object`.
fn advice_list_of(w: &WinRef) -> Option<Rc<dyn WinAdviceListInterface>> {
    framework::concrete_slot::role_of::<dyn WinAdviceListInterface, _>(w).map(|f| av_iface::advice_list_ref(&f))
}

/// Line height of the system font used by the ticker. The font pointer is not checked for null.
fn ticker_line_height() -> i32 {
    let wcm = av_win::services::wcm().expect("RZ::WCM()");
    wcm.system_font(0xaa0f4ab4u32.cast_signed()).expect("SystemFont(0xaa0f4ab4)").get_line_height()
}

/// Language 15 uses the Japanese header font. The current language is used without being checked.
fn header_font() -> &'static str {
    let lm = av_win::controls::ime::language_manager_service().expect("RZ::LM() (the original does not test it)");
    if lm.get_current_language() == 15 { K_HEADER_FONT_J } else { K_HEADER_FONT }
}

/// Plain-data state of the news ticker (everything except the timer and the list/message handles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NewsTickerState {
    pub ref_count: u32,
    pub initialized: bool,
    pub registered: bool,
    /// Whether the body is open.
    pub expanded: bool,
    /// Step size of the scroll (0 = stopped).
    pub scroll_step: u32,
    /// Rectangle of the flipper list.
    pub flipper_rect: Rect,
    pub line_count: u32,
    /// Whether the flipper has scrolled since the last refresh.
    pub scrolled: bool,
    /// Whether the flipper HTML must be rebuilt.
    pub dirty: bool,
    pub line_height: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<NewsTickerState>();
};

impl Default for NewsTickerState {
    /// Zeroed, with the dirty flag set.
    fn default() -> Self {
        Self {
            ref_count: 0,
            initialized: false,
            registered: false,
            expanded: false,
            scroll_step: 0,
            flipper_rect: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            line_count: 0,
            scrolled: false,
            dirty: true,
            line_height: 0,
        }
    }
}

pub struct NewsTickerWinProc {
    me: Weak<NewsTickerWinProc>,
    /// Plain-data state; never borrowed across window, list or timer calls.
    pub st: RefCell<NewsTickerState>,
    pub timer: CallbackTimer,
    /// The advice list shown in the ticker body.
    pub body_list: RefCell<Option<Rc<dyn WinAdviceListInterface>>>,
    /// The advice list that feeds the flipper.
    pub flipper_list: RefCell<Option<Rc<dyn WinAdviceListInterface>>>,
    /// A list of advice references, ordered by descending priority.
    pub messages: RefCell<Vec<Option<AdviceRef>>>,
    pub win_gen: RefCell<Option<Rc<dyn WinGenInterface>>>,
    /// The three lines of the flipper.
    pub lines: RefCell<[Option<AdviceRef>; 3]>,
}

impl NewsTickerWinProc {
    /// Creates a zeroed ticker with the dirty flag set, a new callback timer, and an empty list. Since everything was just zeroed, there are no flipper lines to release.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(NewsTickerState::default()),
            timer: CallbackTimer::new(),
            body_list: RefCell::new(None),
            flipper_list: RefCell::new(None),
            messages: RefCell::new(Vec::new()),
            win_gen: RefCell::new(None),
            lines: RefCell::new([None, None, None]),
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("self") as TargetRef
    }

    /// Increments the reference count.
    pub fn add_ref(&self) -> u32 {
        let n = self.st.borrow().ref_count.wrapping_add(1);
        self.st.borrow_mut().ref_count = n;
        n
    }

    /// Decrements the reference count. At zero the object is destroyed, which in this port is done by the owner of the `Rc`.
    pub fn release(&self) -> u32 {
        let n = self.st.borrow().ref_count.wrapping_sub(1);
        self.st.borrow_mut().ref_count = n;
        n
    }

    /// Accepts the message-target IDs (and the value 1) for the primary interface, and the window-procedure ID for the second interface. A successful query adds a reference.
    pub fn query_interface(&self, iid: u32) -> bool {
        let ok = iid == IID_NEWS_TICKER_TARGET || iid == 1 || iid == IID_NEWS_TICKER_WIN_PROC;
        if ok {
            self.add_ref();
        }
        ok
    }

    fn wingen(&self) -> Rc<dyn WinGenInterface> {
        self.win_gen.borrow().clone().expect("+0x78 cIGZWinGen")
    }

    fn parent_win(&self) -> WinRef {
        let w = self.wingen().as_igz_win().expect("AsIGZWin");
        w.get_parent_win().expect("GetParentWin")
    }

    /// Initializes the ticker from the window generator and returns whether it succeeded.
    // Public API with callers in other crates, which hand over their `Rc`.
    #[allow(clippy::needless_pass_by_value, reason = "1179 call sites; the Option is stored and also used")]
    pub fn init(&self, wingen: Option<Rc<dyn WinGenInterface>>) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        *self.win_gen.borrow_mut() = wingen.clone();
        if let Some(g) = &wingen {
            let me = self.me.upgrade().expect("self") as Rc<dyn WinProcInterface>;
            g.set_win_proc(Some(me));
        }
        let zero = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        self.wingen().set_user_area(&zero);
        self.hide_ticker();
        let igz_win = self.wingen().as_igz_win().expect("AsIGZWin");
        let parent_win = igz_win.get_parent_win().expect("GetParentWin");
        for id in [ID_EXPAND_BTN_A, ID_EXPAND_BTN_B, ID_CLOSE_BTN] {
            let w = parent_win.get_child_window_from_id_recursive(id).expect("button");
            w.set_notification_target(Some(&igz_win));
        }
        let body = parent_win.get_child_window_from_id_recursive(ID_BODY_FRAME).expect("0xaa231508");
        *self.body_list.borrow_mut() = None;
        *self.body_list.borrow_mut() =
            body.get_child_as_recursive(ID_BODY_LIST, IID_WIN_ADVICE_LIST).and_then(|w| advice_list_of(&w));
        let flip = parent_win.get_child_window_from_id_recursive(ID_FLIPPER_FRAME).expect("0xca2aedc0");
        *self.flipper_list.borrow_mut() = None;
        *self.flipper_list.borrow_mut() =
            flip.get_child_as_recursive(ID_FLIPPER_LIST, IID_WIN_ADVICE_LIST).and_then(|w| advice_list_of(&w));
        let fl = self.flipper_list.borrow().clone().expect("+0x58");
        fl.disable_vertical_scrollbar();
        fl.set_gutters(0, 0, 0, 0);
        self.st.borrow_mut().flipper_rect = fl.as_igz_win().expect("AsIGZWin").get_area();
        if let Some(w) = parent_win.get_child_window_from_id_recursive(ID_BODY_FRAME)
            && let Some(g) = as_win_gen(&*w)
        {
            g.set_user_area(&zero);
        }
        let me = self.me.clone();
        self.timer.set_callback_function(Some(Box::new(move || {
            if let Some(t) = me.upgrade() {
                news_tick_callback(&(t as TargetRef));
            }
        })));
        let h = ticker_line_height();
        self.st.borrow_mut().line_height = h.cast_unsigned();
        let mut r = self.st.borrow().flipper_rect;
        r.bottom = h.wrapping_mul(3).wrapping_add(r.top);
        self.st.borrow_mut().flipper_rect = r;
        if let Some(back) = parent_win.get_child_window_from_id_recursive(ID_FLIPPER_BACK) {
            let w = back.get_w();
            let hh = back.get_h().cast_unsigned();
            let two = self.st.borrow().line_height << 1;
            back.set_size(w, (if two >= hh { hh } else { two }).cast_signed());
        }
        self.st.borrow_mut().initialized = true;
        true
    }

    /// Shuts the ticker down.
    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = false;
        self.timer.stop();
        self.body_list.borrow().clone().expect("+0x50").clear_list();
        self.flipper_list.borrow().clone().expect("+0x58").clear_list();
        for m in std::mem::take(&mut *self.messages.borrow_mut()).into_iter().flatten() {
            framework::refcount::release(&*m); // Releases the reference held during shutdown.
        }
        *self.body_list.borrow_mut() = None;
        *self.flipper_list.borrow_mut() = None;
        for i in 0..3 {
            self.assign_line(i, None);
        }
        let g = self.wingen();
        g.set_win_proc(None);
        // Gets the window manager from the window; the result is not used.
        let _ = g.as_igz_win().expect("AsIGZWin").get_window_manager();
        *self.win_gen.borrow_mut() = None;
        self.register_message_notification(false);
        true
    }

    /// Subscribes to or unsubscribes from the four notifications on the message server, recording the state in a flag.
    pub fn register_message_notification(&self, on: bool) {
        let ms2 = sl_ms2();
        let was = self.st.borrow().registered;
        if !on {
            if !was {
                return;
            }
            self.st.borrow_mut().registered = false;
            if let Some(m) = &ms2 {
                let t = self.target();
                SUBSCRIPTIONS.remove(&**m, &t);
            }
        }
        if was {
            return;
        }
        self.st.borrow_mut().registered = true;
        let Some(m) = ms2 else { return };
        let t = self.target();
        SUBSCRIPTIONS.add(&*m, &t);
    }

    /// Shows the ticker window.
    pub fn show_ticker(&self) -> bool {
        let parent = self.parent_win();
        let flip = parent.get_child_window_from_id_recursive(ID_FLIPPER_FRAME).expect("0xca2aedc0");
        flip.set_flag(2048, true);
        flip.pull_to_front();
        flip.set_flag(2048, false);
        flip.set_flag(1, true);
        let body = parent.get_child_window_from_id_recursive(ID_BODY_FRAME).expect("0xaa231508");
        body.set_flag(2048, true);
        body.pull_to_front();
        body.set_flag(2048, false);
        if self.st.borrow().expanded {
            body.set_flag(1, true);
            self.update_body_text_ctrl();
        }
        if self.timer.is_running() {
            return false;
        }
        self.timer.start_periodic(3000, self.me.upgrade().map(|me| av_win::rz::KeepAlive::WinProc(me)))
    }

    /// Hides the ticker window.
    pub fn hide_ticker(&self) -> bool {
        let parent = self.parent_win();
        parent.get_child_window_from_id_recursive(ID_BODY_FRAME).expect("0xaa231508").set_flag(1, false);
        parent.get_child_window_from_id_recursive(ID_FLIPPER_FRAME).expect("0xca2aedc0").set_flag(1, false);
        if !self.timer.is_running() {
            return false;
        }
        self.timer.stop()
    }

    /// Removes the first entry pointing at this advice. Dropping the entry releases its reference.
    pub fn remove_message(&self, advice: Option<&AdviceRef>) {
        let a = advice.cloned();
        let pos = self.messages.borrow().iter().position(|m| same_opt(m.as_ref(), a.as_ref()));
        if let Some(i) = pos {
            let old = self.messages.borrow_mut().remove(i);
            if let Some(o) = old {
                framework::refcount::release(&*o); // Releases the reference the removed entry held.
            }
        }
    }

    /// Adds advice unless it is already in the list. Otherwise inserts it before the first entry with priority less than or equal to its own, or appends it if there is none. Each entry visited during the search takes and releases a temporary reference.
    pub fn add_message(&self, advice: Option<&AdviceRef>) {
        let snapshot: Vec<Option<AdviceRef>> = self.messages.borrow().clone();
        for entry in &snapshot {
            match entry {
                None => {
                    if advice.is_none() {
                        return;
                    }
                }
                Some(x) => {
                    framework::refcount::add_ref(&**x); // Takes a temporary reference while comparing the entry.
                    framework::refcount::release(&**x); // Drops the temporary reference taken for the comparison.
                    if advice.is_some_and(|a| same(a, x)) {
                        return;
                    }
                }
            }
        }
        let n = snapshot.len();
        let mut at = n;
        if n != 0 {
            let a = advice.expect("cISC4Advice (the original calls +0x38 without testing)");
            for (i, node) in snapshot.iter().enumerate() {
                let p9 = a.get_priority();
                let p10 = node.as_ref().expect("node null").get_priority();
                if p9 >= p10 {
                    at = i;
                    break;
                }
            }
        }
        // l56 = a2 (AddRef), copy into the node (AddRef), ~l56 (Release).
        if let Some(a) = advice {
            framework::refcount::add_ref(&**a); // Takes a temporary reference on the advice.
            framework::refcount::add_ref(&**a); // Takes a temporary reference on the advice.
        }
        self.messages.borrow_mut().insert(at, advice.cloned());
        if let Some(a) = advice {
            framework::refcount::release(&**a); // Drops the temporary reference on the advice.
        }
    }

    /// Removes all entries whose flag 2 is not set.
    pub fn remove_inactive(&self) {
        let mut i = 0;
        loop {
            let cur = {
                let m = self.messages.borrow();
                if i >= m.len() {
                    break;
                }
                m[i].clone()
            };
            let a = cur.expect("node null");
            if !a.check_flags(2) {
                self.messages.borrow_mut().remove(i);
                framework::refcount::release(&*a); // Drops the reference held by the removed entry.
                continue;
            }
            i += 1;
        }
    }

    /// Rebuilds the body list: clears it, sets its background image, adds one entry per advice, and rebuilds the HTML. The mood chooses the figure: 0 alarm, 1 bad, 5 good, others neutral. Advice without flag 2 appears as expired. Mood 7 is only used with the title.
    pub fn update_body_text_ctrl(&self) {
        let Some(list) = self.body_list.borrow().clone() else { return };
        list.clear_list();
        list.setbg_image(BODY_ENTRY_TAG);
        let msgs: Vec<Option<AdviceRef>> = self.messages.borrow().clone();
        for m in msgs {
            let a = m.expect("node null");
            let mood = a.get_mood();
            let (mut header, mut icons) = match mood {
                0 => (K_HIGH_PRIORITY_HEADER, K_ALARM),
                1 => (K_HIGH_PRIORITY_HEADER, K_BAD),
                5 => (K_MEDIUM_PRIORITY_HEADER, K_GOOD),
                _ => (K_LOW_PRIORITY_HEADER, K_NEUTRAL),
            };
            let mut body_font = K_BODY_FONT;
            if !a.check_flags(2) {
                header = K_EXPIRED_PRIORITY_HEADER;
                icons = K_NEUTRAL;
                body_font = K_BODY_FONT_DEACTIVE;
            }
            let [dot, right, down, x] = icons;
            let title = format!("{header}{K_HEADER_FONT}{}{K_PRIORITY_FOOTER}", a.get_text_title().to_char());
            let title = EngineString::from_str(&title);
            let dot = EngineString::from_str(dot);
            let x = EngineString::from_str(x);
            if mood == 7 {
                list.add_entry(&dot, &dot, &title, &title, false, Some(&a), &x, true, BODY_ENTRY_TAG);
            } else {
                let body = format!("{body_font}{}{K_BODY_FOOTER}", a.get_text_message().to_char());
                let body = EngineString::from_str(&body);
                let links = a.check_flags(32);
                let down = EngineString::from_str(down);
                let right = EngineString::from_str(right);
                list.add_entry(&down, &right, &body, &title, links, Some(&a), &x, false, BODY_ENTRY_TAG);
            }
        }
        list.rebuild_html(true);
    }

    /// Assignment to a flipper line: adds a reference to the new one and releases the old one,
    /// unless it is the same pointer.
    fn assign_line(&self, i: usize, v: Option<AdviceRef>) {
        let old = self.lines.borrow()[i].clone();
        if same_opt(old.as_ref(), v.as_ref()) {
            return;
        }
        if let Some(n) = &v {
            framework::refcount::add_ref(&**n); // AddRef of AutoRefCount<T>::operator= (the member it replaces)
        }
        self.lines.borrow_mut()[i] = v;
        if let Some(o) = old {
            framework::refcount::release(&*o); // Release of AutoRefCount<T>::operator= (the member it replaces)
        }
    }

    /// Shows one line in the flipper. With no advice it shows a low-priority header, a font tag, a 0x2002 space and the expired footer. With advice, the mood chooses the header: 0 highest priority (with the highest-priority footer), 1 high, 5 medium, otherwise low. Then comes the font, the title and the footer. The font is the Japanese header font for language 15, otherwise the standard header font.
    pub fn display_news_flipper_line(&self, advice: Option<&AdviceRef>) {
        let (header, footer, title) = match advice {
            None => {
                let font = header_font();
                (K_LOW_PRIORITY_HEADER, K_PRIORITY_FOOTER, format!("{font} "))
            }
            Some(a) => {
                let (h, f) = match a.get_mood() {
                    0 => (K_HIGHEST_PRIORITY_HEADER, K_HIGHEST_PRIORITY_FOOTER),
                    1 => (K_HIGH_PRIORITY_HEADER, K_PRIORITY_FOOTER),
                    5 => (K_MEDIUM_PRIORITY_HEADER, K_PRIORITY_FOOTER),
                    _ => (K_LOW_PRIORITY_HEADER, K_PRIORITY_FOOTER),
                };
                let font = header_font();
                (h, f, format!("{font}{}", a.get_text_title().to_char()))
            }
        };
        let line = EngineString::from_str(&format!("{header}{title}{footer}"));
        let empty = EngineString::from_str("");
        let fl = self.flipper_list.borrow().clone().expect("+0x58 (the original does not test)");
        fl.add_entry(&empty, &empty, &line, &line, false, advice, &empty, false, FLIPPER_ENTRY_TAG);
    }

    /// Chooses the flipper's next line. Resets the line count and the scroll offset; without a flipper list it stops there. Otherwise it clears the list, sets its background image, counts the occupied lines, and keeps the last one and its priority.
    /// The limit is 59 if any active advice has priority above 59 (compared as signed), otherwise 0. If the last line's priority reaches the limit (compared as unsigned), it searches after it for the next active advice with priority at least the limit, wrapping to the start if none is found.
    /// If it finds one that is not the last line, it appends it, scrolling the lines up if all three are full. If it finds none, it scrolls one line up, except when the only candidate is already the last line and line 1 is empty.
    /// Then it displays the three lines and, if dirty, rebuilds the HTML and clears the flag.
    pub fn do_flipper_message(&self) {
        self.st.borrow_mut().line_count = 0;
        self.st.borrow_mut().scrolled = false;
        let Some(fl) = self.flipper_list.borrow().clone() else { return };
        fl.clear_list();
        fl.setbg_image(FLIPPER_ENTRY_TAG);
        // v2: the last occupied row (AddRef/Release of the local AutoRefCount: net zero).
        let mut last: Option<AdviceRef> = None;
        let mut last_priority: u32 = 0;
        for i in 0..3 {
            let line = self.lines.borrow()[i].clone();
            if let Some(l) = line {
                last_priority = l.get_priority().cast_unsigned();
                last = Some(l);
                {
                    let new_line_count = self.st.borrow().line_count.wrapping_add(1);
                    self.st.borrow_mut().line_count = new_line_count;
                }
            }
        }
        let mut l72: Option<AdviceRef> = None;
        let mut skipped_last = false;
        let nodes: Vec<Option<AdviceRef>> = self.messages.borrow().clone();
        if !nodes.is_empty() {
            let mut limit: u32 = 0;
            for node in &nodes {
                // AddRef/Release of the temporary: net zero. CheckFlags without checking for null.
                let a = node.as_ref().expect("node null");
                if a.check_flags(2) && a.get_priority() > 59 {
                    limit = 59;
                    break;
                }
            }
            // The search candidate: active and priority >= limit. Some(true) = stop.
            let mut done = false;
            if last_priority >= limit {
                let mut found = false;
                for candidate in &nodes {
                    if !found {
                        if same_opt(candidate.as_ref(), last.as_ref()) {
                            found = true;
                        }
                        continue;
                    }
                    let a = candidate.as_ref().expect("node null");
                    if !a.check_flags(2) || (a.get_priority().cast_unsigned()) < limit {
                        continue;
                    }
                    let n = self.st.borrow().line_count;
                    if n == 0 {
                        self.st.borrow_mut().line_count = 1;
                        self.assign_line(0, candidate.clone());
                        done = true;
                        break;
                    }
                    if !same_opt(candidate.as_ref(), self.lines.borrow()[(n - 1) as usize].as_ref()) {
                        l72 = candidate.clone();
                        done = true;
                        break;
                    }
                    skipped_last = true;
                }
            }
            if !done {
                for next_line in &nodes {
                    let a = next_line.as_ref().expect("node null");
                    if !a.check_flags(2) || (a.get_priority().cast_unsigned()) < limit {
                        continue;
                    }
                    let n = self.st.borrow().line_count;
                    if n == 0 || !same_opt(next_line.as_ref(), self.lines.borrow()[(n - 1) as usize].as_ref()) {
                        l72 = next_line.clone();
                        break;
                    }
                    skipped_last = true;
                }
            }
        }
        if l72.is_none() {
            if !skipped_last || self.lines.borrow()[1].is_some() {
                for i in 0..2 {
                    let next = self.lines.borrow()[i + 1].clone();
                    self.assign_line(i, next);
                    self.st.borrow_mut().scrolled = true;
                }
            }
            if self.lines.borrow()[2].is_some() {
                self.assign_line(2, None);
            }
        } else {
            if self.lines.borrow()[2].is_some() {
                for i in 0..2 {
                    let next = self.lines.borrow()[i + 1].clone();
                    self.assign_line(i, next);
                    self.st.borrow_mut().scrolled = true;
                }
                {
                    let new_line_count = self.st.borrow().line_count.wrapping_sub(1);
                    self.st.borrow_mut().line_count = new_line_count;
                }
            }
            let fill_idx = self.st.borrow().line_count;
            self.st.borrow_mut().line_count = fill_idx.wrapping_add(1);
            self.assign_line(fill_idx as usize, l72.clone());
        }
        for i in 0..3 {
            let l = self.lines.borrow()[i].clone();
            self.display_news_flipper_line(l.as_ref());
        }
        if self.st.borrow().dirty {
            fl.rebuild_html(true);
            self.st.borrow_mut().dirty = false;
        }
        drop(last);
    }

    /// Handles the news tick. Without a flipper list it stops. On step 0 it sets the whole area, marks it dirty, runs the flipper, and sets the step to 1 if it has already scrolled or to the line height otherwise, with a period of 3000.
    /// Otherwise it moves the lines up by `step` pixels. Below the line height the step grows and the period is 40; then it resets to step 0 and period 3000.
    fn tick(&self) -> bool {
        let Some(fl) = self.flipper_list.borrow().clone() else {
            self.timer.stop();
            return true;
        };
        let step = self.st.borrow().scroll_step;
        let period;
        if step == 0 {
            let rect = self.st.borrow().flipper_rect;
            fl.as_igz_win().expect("AsIGZWin").set_area_rect(&rect);
            self.st.borrow_mut().dirty = true;
            self.do_flipper_message();
            {
                let new_scroll_step = if !self.st.borrow().scrolled { self.st.borrow().line_height } else { 1 };
                self.st.borrow_mut().scroll_step = new_scroll_step;
            }
            period = 3000;
        } else {
            let mut r = self.st.borrow().flipper_rect;
            r.top = r.top.wrapping_sub(step.cast_signed());
            r.bottom = r.bottom.wrapping_sub(step.cast_signed());
            fl.as_igz_win().expect("AsIGZWin").set_area_rect(&r);
            if self.st.borrow().scroll_step < self.st.borrow().line_height {
                {
                    let new_scroll_step = self.st.borrow().scroll_step + 1;
                    self.st.borrow_mut().scroll_step = new_scroll_step;
                }
                period = 40;
            } else {
                self.st.borrow_mut().scroll_step = 0;
                period = 3000;
            }
        }
        self.timer.set_period(period);
        true
    }
}

/// `SL::spMS2` as MessageServer2Interface (stored as `dyn Any`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Posts a news-tick message to the ticker. The message server comes from the shared service holder, which holds the same service the framework would look up.
pub fn news_tick_callback(target: &TargetRef) {
    let Some(ms2) = sl_ms2() else { return };
    let msg: MessageRef = msg::make::<msg::NewsTick>(&msg::NewsTick::default());
    ms2.general_message_post_to_target(&msg, target);
}

/// The advice a message carries as its typed object payload.
fn msg_advice(msg: &MessageRef) -> Option<AdviceRef> {
    framework::message2::take_unknown::<dyn AdviceInterface>(av_iface::msg::AsMessage2::as_message2(&**msg))
}

impl MessageTarget2Interface for NewsTickerWinProc {
    /// Handles incoming messages. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::AdviceRemoved(_) => {
                if let Some(a) = msg_advice(msg) {
                    self.remove_message(Some(&a));
                    self.update_body_text_ctrl();
                    self.st.borrow_mut().dirty = true;
                }
            }
            msg::AdviceDeactivated(_) => {
                if msg_advice(msg).is_some() {
                    self.update_body_text_ctrl();
                    self.st.borrow_mut().dirty = true;
                }
            }
            msg::AdvisorAdvicesChanged(_) => {
                let adv = framework::message2::take_unknown::<dyn AdvisorInterface>(
                    av_iface::msg::AsMessage2::as_message2(&**msg),
                );
                if let Some(adv) = adv {
                    let id = adv.get_id();
                    let mut removed = false;
                    let mut i = 0;
                    loop {
                        let cur = {
                            let m = self.messages.borrow();
                            if i >= m.len() {
                                break;
                            }
                            m[i].clone()
                        };
                        let a = cur.expect("node null");
                        if a.get_advisor_id() == id {
                            self.messages.borrow_mut().remove(i);
                            framework::refcount::release(&*a); // Drops the reference the message holder took.
                            removed = true;
                        } else {
                            i += 1;
                        }
                    }
                    if removed {
                        self.update_body_text_ctrl();
                        self.st.borrow_mut().dirty = true;
                        self.do_flipper_message();
                    }
                }
            }
            msg::NewsTick(_) => return self.tick(),
            msg::AdviceActivated(_) => {
                if let Some(a) = msg_advice(msg)
                    && !a.check_flags(8192)
                {
                    self.st.borrow_mut().dirty = true;
                    self.add_message(Some(&a));
                    self.update_body_text_ctrl();
                }
            }
            _ => {}
        });
        true
    }
}

impl WinProcInterface for NewsTickerWinProc {
    /// Forwards the query to the window-procedure interface of the ticker.
    fn query_interface(&self, iid: u32) -> bool {
        NewsTickerWinProc::query_interface(self, iid)
    }

    /// Handles messages for the ticker's own window only. IDs 0xa2bf8ad5 and 0xa2bf8ad6 turn the subscription on and off; the body toggle IDs toggle the body; 0x4a231510 closes the window. Always returns false.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        let mine = self.wingen().as_igz_win();
        let is_mine =
            mine.is_some_and(|w| std::ptr::addr_eq(Rc::as_ptr(&w), std::ptr::from_ref::<dyn WinInterface>(win)));
        if !is_mine {
            return false;
        }
        match msg.msg_type {
            WINMSG_REGISTER => self.register_message_notification(true),
            WINMSG_UNREGISTER => self.register_message_notification(false),
            3 => {
                if msg.p1 != MSG_BUTTON_P1 {
                    return false;
                }
                let body = self.parent_win().get_child_window_from_id_recursive(ID_BODY_FRAME).expect("0xaa231508");
                if msg.p2.wrapping_sub(u64::from(ID_EXPAND_BTN_A)) < 2 {
                    if self.st.borrow().expanded {
                        body.set_flag(1, false);
                    } else {
                        body.set_flag(1, true);
                        self.remove_inactive();
                        self.update_body_text_ctrl();
                    }
                    {
                        let new_expanded = !self.st.borrow().expanded;
                        self.st.borrow_mut().expanded = new_expanded;
                    }
                    return false;
                }
                if msg.p2 != u64::from(ID_CLOSE_BTN) {
                    return false;
                }
                body.set_flag(1, false);
                self.st.borrow_mut().expanded = false;
            }
            _ => {}
        }
        false
    }
}

impl Drop for NewsTickerWinProc {
    /// Releases the three flipper lines and the window generator, empties the advice list, then releases the two body lists and the timer.
    fn drop(&mut self) {
        for i in (0..3).rev() {
            if let Some(l) = self.lines.borrow_mut()[i].take() {
                framework::refcount::release(&*l); // Releases the COM reference count held on this object.
            }
        }
        *self.win_gen.borrow_mut() = None;
        for m in std::mem::take(&mut *self.messages.borrow_mut()).into_iter().flatten() {
            framework::refcount::release(&*m); // Releases the COM reference count held on this object.
        }
        *self.flipper_list.borrow_mut() = None;
        *self.body_list.borrow_mut() = None;
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<NewsTickerState>();
    }

    #[test]
    fn new_ticker_is_zeroed_and_dirty() {
        let t = NewsTickerWinProc::new();
        let st = *t.st.borrow();
        assert!(st.dirty && !st.scrolled && !st.expanded && !st.initialized && !st.registered);
        assert_eq!((st.ref_count, st.scroll_step, st.line_count, st.line_height), (0, 0, 0, 0));
        assert_eq!(st.flipper_rect, Rect { left: 0, top: 0, right: 0, bottom: 0 });
        assert!(t.lines.borrow().iter().all(Option::is_none));
    }

    #[test]
    fn add_ref_release_balance() {
        let t = NewsTickerWinProc::new();
        assert_eq!(t.add_ref(), 1);
        assert_eq!(t.release(), 0);
    }
}
