use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::EngineString;
use av_testkit::api::FakeAdviceInterface;
use av_win::win::{WinRef, Window};
use framework::Object;

use super::{HTMLWin, WinAdviceList};
use crate::news_ticker_win_proc::NewsTickerWinProc;

/// An HTML child that counts document loads and remembers its scroll position.
struct Html {
    win: WinRef,
    loads: Cell<u32>,
    document: RefCell<Vec<u8>>,
    scroll: Cell<(i32, i32)>,
}

impl HTMLWin for Html {
    fn as_igz_win(&self) -> Option<WinRef> {
        Some(self.win.clone())
    }
    fn get_scroll_pos(&self) -> (i32, i32) {
        self.scroll.get()
    }
    fn set_scroll_pos(&self, x: i32, y: i32) {
        self.scroll.set((x, y));
    }
    fn scroll_to_anchor(&self, _anchor: &EngineString) {}
    fn set_html(&self, html: &[u8], _base_url: &EngineString, _flags: i32) {
        self.loads.set(self.loads.get() + 1);
        *self.document.borrow_mut() = html.to_vec();
        self.scroll.set((0, 0));
    }
    fn set_style(&self, _style: u32) {}
    fn set_gutters(&self, _l: i32, _t: i32, _r: i32, _b: i32) {}
    fn set_flag(&self, _flag: i32) {}
    fn set_text_size_table(&self, _table: &[u32; 7]) {}
}

fn list_with_html() -> (Rc<WinAdviceList>, Rc<Html>) {
    let win: WinRef = av_win::win::finish_new(Window::new());
    win.set_area(0, 0, 300, 100);
    let html =
        Rc::new(Html { win, loads: Cell::new(0), document: RefCell::new(Vec::new()), scroll: Cell::new((0, 0)) });
    let list = WinAdviceList::new();
    *list.html.borrow_mut() = Some(html.clone());
    (list, html)
}

fn add(list: &WinAdviceList, title: &str, open: bool) {
    let s = EngineString::from_str(title);
    list.add_entry(&s, &s, &s, &s, open, None, &s, false, 0);
}

#[test]
fn an_identical_rebuild_is_not_loaded_again() {
    let (list, html) = list_with_html();
    add(&list, "fire", false);
    list.rebuild_html(true);
    html.scroll.set((0, 40));
    list.clear_list();
    add(&list, "fire", false);
    list.rebuild_html(true);
    assert_eq!(html.loads.get(), 1);
    assert_eq!(html.scroll.get(), (0, 40), "the scroll position is kept");
    list.rebuild_html(false);
    assert_eq!(html.loads.get(), 1);
    assert_eq!(html.scroll.get(), (0, 0), "a rebuild that does not keep the position returns to the top");
}

#[test]
fn a_changed_entry_state_or_width_is_loaded_at_once() {
    let (list, html) = list_with_html();
    add(&list, "fire", false);
    list.rebuild_html(true);
    list.entries.borrow_mut()[0].open = true;
    list.rebuild_html(true);
    assert_eq!(html.loads.get(), 2);
    add(&list, "water", false);
    list.rebuild_html(true);
    assert_eq!(html.loads.get(), 3);
    assert!(String::from_utf8_lossy(&html.document.borrow()).contains("water"));
    html.win.set_area(0, 0, 400, 100);
    list.rebuild_html(true);
    assert_eq!(html.loads.get(), 4);
    html.win.set_area(0, 0, 400, 150);
    list.rebuild_html(true);
    assert_eq!(html.loads.get(), 5);
}

#[test]
fn changing_the_view_settings_loads_the_document_again() {
    let (list, html) = list_with_html();
    add(&list, "fire", false);
    list.rebuild_html(true);
    list.set_gutters(0, 0, 0, 0);
    list.rebuild_html(true);
    list.disable_vertical_scrollbar();
    list.rebuild_html(true);
    assert_eq!(html.loads.get(), 3);
}

struct Advice {
    title: RefCell<&'static str>,
}
impl Object for Advice {}
impl FakeAdviceInterface for Advice {
    fn get_mood(&self) -> i32 {
        1
    }
    fn check_flags(&self, mask: i32) -> bool {
        mask == 2
    }
    fn get_text_title(&self) -> EngineString {
        EngineString::from_str(*self.title.borrow())
    }
    fn get_text_message(&self) -> EngineString {
        EngineString::from_str("message")
    }
}

#[test]
fn the_news_ticker_reloads_its_body_only_when_the_advice_text_changes() {
    let (list, html) = list_with_html();
    let ticker = NewsTickerWinProc::new();
    *ticker.body_list.borrow_mut() = list.advice_list_iface.get().cloned();
    let advice = Rc::new(Advice { title: RefCell::new("Fire!") });
    ticker.messages.borrow_mut().push(Some(advice.clone() as Rc<dyn av_iface::AdviceInterface>));
    for _ in 0..5 {
        ticker.update_body_text_ctrl();
    }
    assert_eq!(html.loads.get(), 1);
    *advice.title.borrow_mut() = "Flood!";
    ticker.update_body_text_ctrl();
    assert_eq!(html.loads.get(), 2);
    assert!(String::from_utf8_lossy(&html.document.borrow()).contains("Flood!"));
}
