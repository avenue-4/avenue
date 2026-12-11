//! Regressions from the review of the grid against the binary.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use av_win::controls::grid::{self, WinGrid, WinGridInterface, cell_type, grid_flag};
use av_win::ctrl_mgr::{WinCtrlMgr, WinCtrlMgrInterface};
use av_win::draw::BufferInterface;
use av_win::message::{Message, msg, vk};
use av_win::mgr::WindowManager;
use av_win::services;
use av_win::testing::{self, MemBuffer};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;

struct Host {
    win: Window,
    msgs: RefCell<Vec<Message>>,
    answer: std::cell::Cell<bool>,
}

impl WinInterface for Host {
    av_win::impl_win_plumbing!(win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.msgs.borrow_mut().push(m.clone());
        self.answer.get()
    }
}

struct Env {
    _wm: Rc<WindowManager>,
    main: WinRef,
    _mgr: Rc<WinCtrlMgr>,
}

fn env() -> Env {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let mgr = WinCtrlMgr::new();
    mgr.init();
    let font = RecFont::new(8, 12);
    mgr.set_system_font(grid::SYS_FONT_DEFAULT, Some(font.clone()));
    mgr.set_factory(None);
    services::set_wcm(Some(mgr.clone()));
    Env { _wm: wm, main, _mgr: mgr }
}

fn grid_in(env: &Env, flags: u32) -> (Rc<WinGrid>, Rc<Host>) {
    let h =
        finish_new(Host { win: Window::new(), msgs: RefCell::new(Vec::new()), answer: std::cell::Cell::new(false) });
    h.set_area(0, 0, 800, 600);
    let hw: WinRef = h.clone();
    assert!(env.main.child_add(&hw));
    let g = WinGrid::new_with_flags(flags);
    g.set_area(0, 0, 300, 200);
    let gw: WinRef = g.clone();
    assert!(h.child_add(&gw));
    g.set_notification_target(Some(&hw));
    (g, h)
}

const USED_RANGE: u32 = grid::DEFAULT_FLAGS & !(grid_flag::COLUMN_LIMIT | grid_flag::ROW_LIMIT);

/// `SetCellTextValue(INT_MAX, INT_MAX)` on an empty grid uses column 0, then row 0.
#[test]
fn append_both_on_empty_grid_text() {
    let env = env();
    let (g, _h) = grid_in(&env, USED_RANGE);
    assert!(g.set_cell_text_value(i32::MAX, i32::MAX, Some(b"first"), 0, 1, false));
    let (mut c, mut r) = (7, 7);
    g.get_most_recently_added_cell(&mut c, &mut r);
    println!(
        "text: last added = ({c}, {r}), type at (0,0) = {:?}, count = {}",
        g.get_cell_type(0, 0),
        g.get_matrix_data().borrow().count()
    );
    assert_eq!((c, r), (0, 0));
    assert_eq!(g.get_cell_type(0, 0), Some(cell_type::TEXT));
}

/// Same for `SetCellBitmap`.
#[test]
fn append_both_on_empty_grid_bitmap() {
    let env = env();
    let (g, _h) = grid_in(&env, USED_RANGE);
    let b: Rc<dyn BufferInterface> = MemBuffer::new(2, 2);
    assert!(g.set_cell_bitmap(i32::MAX, i32::MAX, Some(b), 1));
    let (mut c, mut r) = (7, 7);
    g.get_most_recently_added_cell(&mut c, &mut r);
    println!("bitmap: last added = ({c}, {r}), type at (0,0) = {:?}", g.get_cell_type(0, 0));
    assert_eq!((c, r), (0, 0));
    assert_eq!(g.get_cell_type(0, 0), Some(cell_type::BITMAP));
}

/// `OnKeyUp(Escape)` returns whatever `SendMsg` returned.
#[test]
fn key_up_escape_returns_the_targets_answer() {
    let env = env();
    let (g, h) = grid_in(&env, USED_RANGE);
    h.answer.set(true);
    let r = g.on_key_up(vk::ESCAPE, 0);
    let seen: Vec<u32> = h.msgs.borrow().iter().map(|m| m.msg_type).collect();
    println!("key up escape -> {r}, target saw {seen:?}");
    assert!(seen.contains(&msg::KEY_UP));
    assert!(r, "the original returns the target's DoMessage answer (true)");
}

/// `SetCellColors` writes `format+8+idx*4` without a bounds check: index 7 is the border colour, index 6 holds the wrap/align/border bytes.
#[test]
fn set_cell_colors_index_6_and_7() {
    let env = env();
    let (g, _h) = grid_in(&env, USED_RANGE);
    assert!(g.set_cell_colors(1, 1, 7, 0x1234_5678));
    assert!(g.set_cell_colors(2, 2, 6, 0x0403_0201));
    let c1 = g.get_matrix_data().borrow().get_cell_ptr(1, 1).cloned().flatten().unwrap();
    let f1 = c1.borrow().format.clone().unwrap();
    let c2 = g.get_matrix_data().borrow().get_cell_ptr(2, 2).cloned().flatten().unwrap();
    let f2 = c2.borrow().format.clone().unwrap();
    println!(
        "idx 7 -> border_color {:#x}; idx 6 -> wrap {} h {} v {} border {}",
        f1.border_color, f2.wrap, f2.h_align, f2.v_align, f2.border
    );
    assert_eq!(f1.border_color, 0x1234_5678);
    assert_eq!((f2.wrap, f2.h_align, f2.v_align, f2.border), (1, 2, 3, 4));
}
