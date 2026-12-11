//! Exercises setting the URL on the HTML view and the message handling around it, through the WWW document-loading job: an `sc4://` page served by a registered URL handler, a `file:` page, network schemes that are expected to fail, and the status messages emitted in between.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::html::WinHTML;
use av_win::win::WinRef;
use av_win::www::url::URL;
use av_win::www::{URLHandler, WWWSystem};
use framework::Object;

struct Pages {
    loads: Cell<u32>,
    body: RefCell<Option<Vec<u8>>>,
}
impl URLHandler for Pages {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn test_url(&self, url: &URL) -> bool {
        url.get_scheme() == b"sc4"
    }
    fn load_document(&self, _url: &URL, out: &mut Vec<u8>) -> bool {
        self.loads.set(self.loads.get() + 1);
        match self.body.borrow().as_ref() {
            Some(b) => {
                out.extend_from_slice(b);
                true
            }
            None => false,
        }
    }
}

fn window(sys: &Rc<WWWSystem>) -> Rc<WinHTML> {
    let h = WinHTML::new();
    let w: WinRef = h.clone();
    assert!(w.init());
    let www: Rc<dyn Object> = sys.clone();
    *h.www.borrow_mut() = Some(www);
    h
}

#[test]
fn uninitialized_or_empty_url_is_false() {
    let h = WinHTML::new();
    assert!(!h.set_url("sc4://html/a", false));
    let sys = WWWSystem::new();
    let h = window(&sys);
    assert!(!h.set_url("", false));
    // no WWW system: false
    *h.www.borrow_mut() = None;
    assert!(!h.set_url("sc4://html/a", false));
}

#[test]
fn handler_page_is_loaded_and_shown() {
    let sys = WWWSystem::new();
    let pages =
        Rc::new(Pages { loads: Cell::new(0), body: RefCell::new(Some(b"<html><body>Hello</body></html>".to_vec())) });
    assert!(sys.add_url_handler(pages.clone()));
    let h = window(&sys);
    assert!(h.set_url("sc4://html/start", false));
    assert_eq!(pages.loads.get(), 1);
    assert_eq!(h.get_load_status(), 2);
    assert!(h.doc().is_some());
    assert_eq!(*h.url.borrow(), "sc4://html/start");
    assert_eq!(*h.new_url.borrow(), "sc4://html/start");
    // the same URL again without force is not loaded again
    assert!(h.set_url("sc4://html/start", false));
    assert_eq!(pages.loads.get(), 1);
    // with force it is
    assert!(h.set_url("sc4://html/start", true));
    assert_eq!(pages.loads.get(), 2);
    assert_eq!(h.get_load_status(), 2);
}

#[test]
fn failed_handler_load_keeps_no_document() {
    let sys = WWWSystem::new();
    let pages = Rc::new(Pages { loads: Cell::new(0), body: RefCell::new(None) });
    sys.add_url_handler(pages.clone());
    let h = window(&sys);
    assert!(h.set_url("sc4://html/none", false));
    assert_eq!(pages.loads.get(), 1);
    // the result said failure: status 0 (no document yet)
    assert_eq!(h.get_load_status(), 0);
    assert!(h.doc().is_none());
}

#[test]
fn network_url_fails_offline_and_resets_the_status() {
    let sys = WWWSystem::new();
    let h = window(&sys);
    assert!(h.set_url("http://www.example.invalid/index.html", false));
    assert_eq!(h.get_load_status(), 0);
    assert!(h.doc().is_none());
    assert!(h.set_url("ftp://ftp.example.invalid/x", false));
    assert_eq!(h.get_load_status(), 0);
}

#[test]
fn file_page_is_loaded() {
    let dir = std::env::temp_dir().join(format!("sc4html_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("p.htm");
    std::fs::write(&f, b"<html><body>From file</body></html>").unwrap();
    let sys = WWWSystem::new();
    let h = window(&sys);
    assert!(h.set_url(&format!("file://{}", f.display()), false));
    assert_eq!(h.get_load_status(), 2);
    assert!(h.doc().is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn do_message_ignores_other_types_and_a_window_not_loading() {
    let sys = WWWSystem::new();
    let h = window(&sys);
    let m = framework::message2::StandardMessage::with_type(5);
    assert!(!h.do_message(&*m));
    let m = framework::message2::StandardMessage::with_type(av_win::www::system::MSG_JOB_RESULT);
    assert!(h.do_message(&*m));
    assert_eq!(h.get_load_status(), 0);
}
