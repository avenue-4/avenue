//! Exercises `CreditsWinProc::init_dialog` using test windows that record each slot as it is initialised.
#![allow(clippy::all)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_ui::credits::CreditsWinProc;
use av_win::{WinInterface, WinRef, Window};
use framework::math::Rect;

thread_local! { static OUT: RefCell<String> = const { RefCell::new(String::new()) }; }
fn out(s: &str) {
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        o.push_str(s);
        o.push('\n');
    });
}

struct FWin {
    base: Window,
    name: &'static str,
    child: RefCell<Option<WinRef>>,
    parent: RefCell<Option<WinRef>>,
    caption: RefCell<String>,
    area: Cell<Rect>,
}
impl FWin {
    fn new(name: &'static str) -> Rc<Self> {
        av_win::win::finish_new(Self {
            base: Window::new(),
            name,
            child: RefCell::new(None),
            parent: RefCell::new(None),
            caption: RefCell::new(String::new()),
            area: Cell::new(Rect::default()),
        })
    }
}
fn name_of(w: &WinRef) -> &'static str {
    (&**w as &dyn std::any::Any).downcast_ref::<FWin>().map_or("?", |f| f.name)
}
impl WinInterface for FWin {
    fn win(&self) -> &Window {
        &self.base
    }
    fn as_win(&self) -> &dyn WinInterface {
        self
    }
    fn get_child_window_from_id_recursive(&self, id: u32) -> Option<WinRef> {
        let c = self.child.borrow().clone();
        out(&format!(
            "{}.GetChildWindowFromIDRecursive 0x{:x} -> {}",
            self.name,
            id,
            if c.is_some() { "child" } else { "null" }
        ));
        c
    }
    fn get_parent_win(&self) -> Option<WinRef> {
        let p = self.parent.borrow().clone();
        out(&format!("{}.GetParentWin -> {}", self.name, if p.is_some() { "parent" } else { "null" }));
        p
    }
    fn get_area(&self) -> Rect {
        out(&format!("{}.GetArea", self.name));
        self.area.get()
    }
    fn set_caption(&self, caption: &str) {
        out(&format!("{}.SetCaption '{}'", self.name, caption));
    }
    fn get_caption(&self) -> String {
        out(&format!("{}.GetCaption", self.name));
        self.caption.borrow().clone()
    }
    fn get_fill_color_native(&self) -> u32 {
        out(&format!("{}.GetFillColor", self.name));
        0x123456
    }
    fn child_add(&self, child: &WinRef) -> bool {
        out(&format!("{}.ChildAdd {}", self.name, name_of(child)));
        true
    }
    fn child_delete(&self, child: &WinRef) -> bool {
        out(&format!("{}.ChildDelete {}", self.name, name_of(child)));
        true
    }
    fn set_area_rect(&self, r: &Rect) {
        out(&format!("{}.SetArea {} {} {} {}", self.name, r.left, r.top, r.right, r.bottom));
    }
    fn set_fill_color_rgb3(&self, r: u8, g: u8, b: u8) {
        out(&format!("{}.SetFillColor {} {} {}", self.name, r, g, b));
    }
}

/// Without the child control 0xa5d0e13, the parent-window lookup runs on a null pointer and segfaults. This port panics in the same situation.
#[test]
#[should_panic(expected = "no child 0xa5d0e13")]
fn t_ui_12_credits_init_dialog_without_child_panics() {
    let w = CreditsWinProc::new();
    *w.dialog.borrow_mut() = Some(FWin::new("dlg") as WinRef);
    w.init_dialog();
}
