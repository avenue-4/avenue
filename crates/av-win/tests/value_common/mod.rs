//! Shared fixtures of the value-control tests (slider, scrollbars,
//! spinner, line input).
#![allow(dead_code, reason = "shared test helper; each test binary uses a different subset")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::draw::{BufferInterface, DrawContextInterface};
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::testing::{self, MemBuffer, TestGraphicSystem};
use av_win::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// A parent window that records every message it receives.
pub struct Recorder {
    pub win: Window,
    pub log: RefCell<Vec<(u32, u64, u64, u64)>>,
    /// Extra IIDs the window answers (e.g. the combo IID).
    pub extra_iid: Cell<u32>,
}

impl WinInterface for Recorder {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        (self.extra_iid.get() != 0 && iid == self.extra_iid.get()) || win::base::query_interface(iid)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        self.log.borrow_mut().push((m.msg_type, m.p1, m.p2, m.p3));
        win::base::do_message(self, m)
    }
}

impl Recorder {
    pub fn new() -> Rc<Recorder> {
        win::finish_new(Recorder { win: Window::new(), log: RefCell::new(Vec::new()), extra_iid: Cell::new(0) })
    }

    /// The recorded messages of one type.
    pub fn of_type(&self, t: u32) -> Vec<(u64, u64, u64)> {
        self.log.borrow().iter().filter(|m| m.0 == t).map(|m| (m.1, m.2, m.3)).collect()
    }

    /// The recorded `OnCommand` notifications as (code, param).
    pub fn commands(&self) -> Vec<(u32, u64)> {
        self.of_type(msg::COMMAND).into_iter().map(|(c, p, _)| (c.trunc::<u32>(), p)).collect()
    }

    pub fn clear(&self) {
        self.log.borrow_mut().clear();
    }
}

pub struct Env {
    pub wm: Rc<WindowManager>,
    pub gs: Rc<TestGraphicSystem>,
    pub parent: Rc<Recorder>,
    pub now: Rc<Cell<u32>>,
}

impl Drop for Env {
    /// Destroys the window tree while the thread-local services still
    /// exist (this copy of `services` uses `with`, which panics during
    /// thread-local destruction).
    fn drop(&mut self) {
        av_win::services::clear_all();
        av_win::rz::set_clock(None);
        av_win::controls::value_support::set_buffer_loader(None);
        av_win::controls::value_support::set_language_utility(None);
    }
}

/// A 640 x 480 screen, a recording parent covering it, a manual clock at
/// 1000 ms (Timer reads a start tick of 0 as "stopped").
pub fn env() -> Env {
    let (wm, gs) = testing::setup(640, 480);
    let now = Rc::new(Cell::new(1000u32));
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || n.get())));
    let parent = Recorder::new();
    let main = wm.get_main_window().expect("main window");
    let p: WinRef = parent.clone();
    main.child_add(&p);
    parent.set_area(0, 0, 640, 480);
    Env { wm, gs, parent, now }
}

impl Env {
    /// Adds a control to the recording parent at the given area.
    pub fn add(&self, w: &WinRef, l: i32, t: i32, r: i32, b: i32) {
        let p: WinRef = self.parent.clone();
        assert!(p.child_add(w));
        w.set_area(l, t, r, b);
    }

    pub fn mouse(&self, kind: u32, x: i32, y: i32, flags: u32) -> bool {
        let mut m = Message::mouse(kind, x, y, flags, 0);
        self.wm.process_mouse_message(&mut m)
    }

    pub fn advance(&self, ms: u32) {
        self.now.set(self.now.get() + ms);
    }

    /// The draw context of the screen buffer (where windows without a
    /// private buffer draw).
    pub fn dc(&self) -> Rc<dyn DrawContextInterface> {
        self.gs.screen.draw_context().expect("screen context")
    }

    pub fn take_log(&self) -> Vec<String> {
        self.gs.screen.soft_context().take_log()
    }

    pub fn tick(&self) {
        self.wm.on_tick(0);
    }
}

pub fn buffer(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    MemBuffer::new(w, h)
}
