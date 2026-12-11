//! Behaviour tests of the redraw skip (live play only) for what the city screen actually holds: panels inside the 3D
//! view with the GUI on a retained layer, buffered windows skipped as a whole, windows with message filters, windows
//! whose paint says where it writes (the application window, the alert border), and generic windows whose paint is a
//! pure function of their state. Each test says what a full plot of every frame would leave on the screen and checks
//! that the skip leaves the same.

use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash};
use std::rc::Rc;

use framework::math::Rect;

use super::VIEW3D_WIN_ID;
use crate::controls::r#gen::{WinGen, WinGenInterface};
use crate::flags::{PRIVATE_BUFFER, SHADE};
use crate::message::Message;
use crate::testing::{self, TestGraphicSystem};
use crate::win::{WinInterface, WinMessageFilter, WinProcInterface, WinRef, Window, finish_new};

const RED: u32 = 0xFFFF_0000;
const BLUE: u32 = 0xFF00_00FF;
const GREEN: u32 = 0xFF00_FF00;

use super::tests::{skips, skips_of};

mod controls;
mod hud_blockers;

/// A window whose `Paint` fills its area with one colour; counts its paints and its presents.
struct Painter {
    win: Window,
    color: Cell<u32>,
    paints: Cell<u32>,
    presents: Cell<u32>,
}

impl WinInterface for Painter {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.paints.set(self.paints.get() + 1);
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color.get());
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
    fn plot_present(&self) -> bool {
        self.presents.set(self.presents.get() + 1);
        crate::win::base::plot_present(self)
    }
}

fn painter(parent: &WinRef, color: u32, area: [i32; 4], buffered: bool) -> Rc<Painter> {
    let p = finish_new(Painter {
        win: Window::new(),
        color: Cell::new(color),
        paints: Cell::new(0),
        presents: Cell::new(0),
    });
    p.init();
    p.set_area(area[0], area[1], area[2], area[3]);
    let r: WinRef = p.clone();
    parent.child_add(&r);
    if buffered {
        p.set_flag(PRIVATE_BUFFER, true);
    }
    p.show_window();
    p
}

fn container(parent: &WinRef, area: [i32; 4]) -> WinRef {
    let c: WinRef = finish_new(Window::new());
    c.init();
    c.set_area(area[0], area[1], area[2], area[3]);
    parent.child_add(&c);
    c.show_window();
    c
}

fn pixel(gs: &TestGraphicSystem, x: usize, y: usize) -> [u8; 3] {
    let px = gs.screen.to_rgba();
    let i = (y * 160 + x) * 4;
    [px[i], px[i + 1], px[i + 2]]
}

/// A stand-in 3D view: like the front end's stage, its paint (when `stage` is on) asks which windows over it are
/// held, handing in the areas it clears anyway and getting back, after them, the areas it must clear as well.
struct View3d {
    win: Window,
    stage: Cell<bool>,
    avoid: RefCell<Vec<Rect>>,
    held: RefCell<Vec<Rect>>,
    cleared: RefCell<Vec<Rect>>,
}

impl WinInterface for View3d {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if self.stage.get() {
            let mut clear = self.avoid.borrow().clone();
            let n = clear.len();
            super::held_areas(&mut clear, &mut self.held.borrow_mut());
            *self.cleared.borrow_mut() = clear.split_off(n);
        }
        true
    }
}

fn view3d(parent: &WinRef, area: [i32; 4]) -> Rc<View3d> {
    let view = finish_new(View3d {
        win: Window::new(),
        stage: Cell::new(true),
        avoid: RefCell::new(Vec::new()),
        held: RefCell::new(Vec::new()),
        cleared: RefCell::new(Vec::new()),
    });
    view.init();
    view.set_area(area[0], area[1], area[2], area[3]);
    let r: WinRef = view.clone();
    parent.child_add(&r);
    view.show_window();
    view.set_id(VIEW3D_WIN_ID);
    view
}

fn as_win(v: &Rc<View3d>) -> WinRef {
    v.clone()
}

/// The city screen's shape: a 3D view the whole screen wide holding a panel (a plain container with a buffered
/// painter), plotted once.
fn view_child_scene() -> (Rc<crate::mgr::WindowManager>, Rc<TestGraphicSystem>, Rc<View3d>, WinRef, Rc<Painter>) {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let view = view3d(&main, [0, 0, 160, 80]);
    let c = container(&as_win(&view), [40, 10, 100, 60]);
    let p = painter(&c, RED, [5, 5, 45, 35], true);
    wm.invalidate_all_windows();
    wm.plot();
    (wm, gs, view, c, p)
}

/// A 3D view the whole screen wide and, in front of it under the main window, a panel (a plain container with a
/// buffered painter), plotted once.
fn sibling_scene() -> (Rc<crate::mgr::WindowManager>, Rc<View3d>, WinRef, Rc<Painter>) {
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let view = view3d(&main, [0, 0, 160, 80]);
    let c = container(&main, [40, 10, 100, 60]);
    let p = painter(&c, RED, [5, 5, 45, 35], true);
    wm.invalidate_all_windows();
    wm.plot();
    (wm, view, c, p)
}

fn covers(rects: &[Rect], r: Rect) -> bool {
    rects.iter().any(|h| h.left <= r.left && h.top <= r.top && h.right >= r.right && h.bottom >= r.bottom)
}

/// Behaviour (live play): a clean buffered window drawn straight on the screen, with nothing else written over it, is
/// skipped as a whole: its private buffer is not blitted to the screen again and the screen keeps the same pixels.
/// Why: a valid private buffer holds the same pixels every frame; blitting it again over its own pixels (four times
/// as many on a Retina screen) changes nothing.
#[test]
fn a_clean_buffered_window_on_the_screen_is_skipped_and_not_presented_again() {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let p = painter(&main, RED, [40, 10, 100, 60], true);
    wm.invalidate_all_windows();
    wm.plot();
    let before = gs.screen.to_rgba();
    let (n, presents) = (skips(), p.presents.get());
    for i in 1..=3 {
        wm.plot();
        assert_eq!(skips(), n + i, "frame {i}: the clean buffered window is skipped");
    }
    assert_eq!(p.presents.get(), presents, "its private buffer is not presented again");
    assert_eq!(p.paints.get(), 1);
    assert_eq!(gs.screen.to_rgba(), before);
    assert_eq!(pixel(&gs, 50, 20), [255, 0, 0]);
}

/// Behaviour: a skipped buffered window plots again, and its new pixels reach the screen, as soon as it is
/// invalidated, moved, shaded, hidden or shown. Why: each of these changes what a full plot would blit, or where.
#[test]
fn a_buffered_window_plots_again_when_its_look_or_place_changes() {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let p = painter(&main, RED, [40, 10, 100, 60], true);
    wm.invalidate_all_windows();
    wm.plot();
    wm.plot();
    let n = skips();
    p.color.set(BLUE);
    p.invalidate_self();
    wm.plot();
    assert_eq!(skips(), n, "invalidated: plotted");
    assert_eq!(p.paints.get(), 2);
    assert_eq!(pixel(&gs, 50, 20), [0, 0, 255]);
    wm.plot();
    assert_eq!(skips(), n + 1, "clean again: skipped");
    let presents = p.presents.get();
    p.set_area(50, 10, 110, 60);
    wm.plot();
    assert_eq!(skips(), n + 1, "moved: plotted");
    assert_eq!(p.presents.get(), presents + 1, "and presented at its new place");
    assert_eq!(pixel(&gs, 105, 20), [0, 0, 255]);
    wm.plot();
    assert_eq!(skips(), n + 2);
    p.set_shade_color(0xFF80_8080);
    p.set_flag(SHADE, true);
    wm.plot();
    assert_eq!(skips(), n + 2, "shaded: plotted");
    wm.plot();
    assert_eq!(skips(), n + 3);
    p.hide_window();
    wm.plot();
    p.show_window();
    let presents = p.presents.get();
    wm.plot();
    assert_eq!(p.presents.get(), presents + 1, "shown: presented again");
}

/// Behaviour (the city screen, GUI on a retained layer): a panel inside the 3D view (the city view holds its HUD
/// panels as children) is skipped from its second frame on and listed as held, exactly like a panel in front of the
/// view; without a layer, and in the deterministic kernel, it plots every frame. Why: with the layer the view's paint
/// writes nothing on the GUI layer, and the view's children are plotted after its paint, where the stage already ran.
#[test]
fn the_3d_views_children_are_skipped_while_the_ui_is_a_layer() {
    super::set_layered(true);
    let (wm, _gs, view, _c, p) = view_child_scene();
    let n = skips();
    for i in 1..=3 {
        wm.plot();
        assert_eq!(skips(), n + i, "frame {i}: the panel inside the view is skipped");
    }
    assert!(covers(&view.held.borrow(), Rect::new(45, 15, 85, 45)), "{:?}", view.held.borrow());
    assert_eq!(p.paints.get(), 1);
    p.color.set(BLUE);
    p.invalidate_self();
    let m = skips();
    wm.plot();
    assert_eq!(skips(), m, "invalidated: plotted");
    assert!(view.held.borrow().is_empty(), "{:?}", view.held.borrow());
    assert_eq!(p.paints.get(), 2);
    super::set_layered(false);

    let (wm, _gs, view, _c, _p) = view_child_scene();
    let n = skips();
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips(), n, "no layer: the view's paint covers its children every frame");
    assert!(view.held.borrow().is_empty());

    let _mode = framework::clock::deterministic_on_this_thread(true);
    super::set_layered(true);
    let (wm, _gs, view, c, _p) = view_child_scene();
    wm.plot();
    wm.plot();
    assert!(c.win().rd(|s| s.redraw.is_none()), "deterministic: nothing is recorded");
    assert!(view.held.borrow().is_empty());
    super::set_layered(false);
}

/// Counts the plot messages it is offered; consumes nothing.
struct PlotCounter(Cell<u32>);

impl WinMessageFilter for PlotCounter {
    fn do_message(&self, _win: Option<&WinRef>, msg: &mut Message) -> bool {
        if msg.msg_type == crate::message::msg::PLOT_FILTER {
            self.0.set(self.0.get() + 1);
        }
        false
    }
}

/// Behaviour: a window with a message filter (the city view puts its own filter on the main panel) is still skipped
/// when clean, and its filters are still offered the plot message every frame; a filter further down the subtree keeps
/// the subtree from being skipped. Why: the window's own filters run before the skip is decided, exactly as in a
/// full plot; a descendant's filters would only see the message in a full plot.
#[test]
fn a_filtered_window_is_skipped_and_its_filters_still_see_every_plot() {
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let c = container(&main, [40, 10, 100, 60]);
    let _p = painter(&c, RED, [5, 5, 45, 35], true);
    let f = Rc::new(PlotCounter(Cell::new(0)));
    c.add_message_filter(f.clone());
    wm.invalidate_all_windows();
    wm.plot();
    let (n, seen) = (skips(), f.0.get());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips(), n + 3, "the filtered container is skipped");
    assert_eq!(f.0.get(), seen + 3, "its filter is offered the plot message every frame");

    let inner = container(&c, [0, 40, 10, 50]);
    let g = Rc::new(PlotCounter(Cell::new(0)));
    inner.add_message_filter(g.clone());
    wm.plot();
    let n = skips_of(c.as_ref());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips_of(c.as_ref()), n, "a filter inside the subtree: always plotted");
    assert_eq!(g.0.get(), 4, "and the inner filter sees every plot");
}

/// Behaviour (GUI on a retained layer): in a frame where the stage ran, a window plotted over the 3D view is skipped
/// only when the stage held it (a panel brought in front of the view from behind it plots once, then is held); in a
/// frame without a stage (nothing cleared) a clean window is skipped as anywhere else. Why: the stage clears everything
/// painted over the view except the held windows, so a window it did not hold may have lost its pixels; without a
/// stage the pixels are all still there, and plotting a translucent panel over its own pixels would blend it twice.
#[test]
fn over_the_view_only_the_windows_the_stage_held_are_skipped() {
    super::set_layered(true);
    let (wm, view, c, _p) = sibling_scene();
    view.stage.set(false);
    let n = skips_of(c.as_ref());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips_of(c.as_ref()), n + 3, "no stage, nothing cleared: the clean panel is skipped");
    view.stage.set(true);
    c.send_to_back();
    wm.plot();
    wm.plot();
    c.pull_to_front();
    let n = skips_of(c.as_ref());
    wm.plot();
    assert_eq!(skips_of(c.as_ref()), n, "in front of the view now, not held by the stage: plotted");
    wm.plot();
    assert_eq!(skips_of(c.as_ref()), n + 1, "held from the next frame on");
    super::set_layered(false);
}

/// Behaviour (GUI on a retained layer): a panel held in the last frame keeps its old pixels on the layer (the stage
/// cut it out of the clear); when it has to plot again, the stage hands back its old area to be cleared before it
/// paints, so it paints over a clear hole exactly as a full plot does. A panel that was plotted last frame needs no
/// such clear (its paint is in the damage the stage clears anyway). Why: painting over its own old pixels would
/// leave what the new paint does not cover (a shorter text, a keyed hole) and blend translucent pixels twice.
#[test]
fn a_held_window_that_plots_again_has_its_old_pixels_cleared_first() {
    super::set_layered(true);
    let (wm, view, _c, p) = sibling_scene();
    wm.plot();
    wm.plot();
    assert!(!view.held.borrow().is_empty(), "held and skipped");
    assert!(view.cleared.borrow().is_empty());
    p.color.set(BLUE);
    p.invalidate_self();
    wm.plot();
    assert!(view.held.borrow().is_empty());
    assert!(
        covers(&view.cleared.borrow(), Rect::new(40, 10, 100, 60)),
        "the old pixels of the panel are cleared: {:?}",
        view.cleared.borrow()
    );
    p.invalidate_self();
    wm.plot();
    assert!(view.cleared.borrow().is_empty(), "plotted last frame: its paint is in the damage already");
    super::set_layered(false);
}

/// Behaviour (GUI on a retained layer): a window that starts painting this frame and is plotted before a held panel
/// (shown inside the 3D view, behind the panel) keeps the panel from being held, so the panel's area is cleared and
/// the panel paints over the new window as in a full plot. Why: holding it would keep its old pixels under the new
/// window's paint, which then lands on top of the panel.
#[test]
fn a_window_appearing_behind_a_held_window_keeps_it_from_being_held() {
    super::set_layered(true);
    let (wm, view, _c, p) = sibling_scene();
    wm.plot();
    wm.plot();
    assert!(!view.held.borrow().is_empty());
    let n = skips();
    let behind = painter(&as_win(&view), GREEN, [60, 20, 120, 50], false);
    wm.plot();
    assert!(view.held.borrow().is_empty(), "not held under a new window behind it: {:?}", view.held.borrow());
    assert_eq!(skips(), n, "the panel plots over the new window");
    assert_eq!(behind.paints.get(), 1);
    assert_eq!(p.paints.get(), 1, "a valid private buffer is only presented again");
    super::set_layered(false);
}

/// A window the whole screen wide whose paint only counts (like the game's application window, which counts frames)
/// and says it writes nothing on the screen.
struct Quiet {
    win: Window,
    paints: Cell<u32>,
}

impl WinInterface for Quiet {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.paints.set(self.paints.get() + 1);
        true
    }
    fn paint_screen_areas(&self, _out: &mut Vec<Rect>) -> bool {
        true
    }
}

/// Behaviour: a painting window that says its paint writes nothing on the screen (the application window, parent of
/// every screen) still paints every frame, and the clean panels inside it are skipped. Why: its plot used to count as
/// a write over its whole area, the whole screen, before any child plotted, so nothing in the game was ever skipped.
#[test]
fn a_window_whose_paint_writes_nothing_keeps_the_skip_of_what_it_holds() {
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let app = finish_new(Quiet { win: Window::new(), paints: Cell::new(0) });
    app.init();
    app.set_area(0, 0, 160, 80);
    let a: WinRef = app.clone();
    main.child_add(&a);
    app.show_window();
    let c = container(&a, [40, 10, 100, 60]);
    let _p = painter(&c, RED, [5, 5, 45, 35], true);
    wm.invalidate_all_windows();
    wm.plot();
    let (n, paints) = (skips(), app.paints.get());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips(), n + 3, "the panel inside the quiet window is skipped");
    assert_eq!(app.paints.get(), paints + 3, "the quiet window itself still paints every frame");
}

/// A window procedure that handles nothing.
struct NoProc;
impl WinProcInterface for NoProc {}

/// Behaviour: a generic window (`WinGen`, the class of most HUD panels) without a window procedure paints the same
/// pixels for the same state, so when clean it is skipped like a plain container; a change of its fill colour or
/// background bitmap plots it again; with a window procedure (which may draw anything in its paint messages) it is
/// never skipped. Why: the HUD panels have no private buffer and paint their background every frame.
#[test]
fn a_generic_window_without_a_procedure_is_skipped_until_its_look_changes() {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let g = WinGen::new();
    g.set_win_gen_flag(crate::controls::r#gen::gen_flag::NO_TITLE_BAR, true);
    g.init();
    g.set_area(40, 10, 100, 60);
    let gw: WinRef = g.clone();
    main.child_add(&gw);
    g.set_win_gen_flag(crate::controls::r#gen::gen_flag::NO_OUTLINE, true);
    g.set_fill_color_rgb(RED);
    g.show_window();
    let _p = painter(&gw, BLUE, [5, 5, 15, 15], true);
    wm.invalidate_all_windows();
    wm.plot();
    assert_eq!(pixel(&gs, 70, 40), [255, 0, 0]);
    let n = skips();
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips(), n + 3, "the clean generic window is skipped");
    g.set_fill_color_rgb(GREEN);
    wm.plot();
    assert_eq!(skips(), n + 3, "a new fill colour: plotted");
    assert_eq!(pixel(&gs, 70, 40), [0, 255, 0]);
    wm.plot();
    assert_eq!(skips(), n + 4);
    let mut h = DefaultHasher::new();
    assert!(g.paint_state(&mut h), "no procedure: a pure paint");
    7u8.hash(&mut h);
    g.set_win_proc(Some(Rc::new(NoProc) as Rc<dyn WinProcInterface>));
    let m = skips();
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips(), m, "with a procedure: plotted every frame");
}

/// A window procedure that leaves the paint messages to the default paint and declares it: what it would add to the
/// paint is `look` (hashed). Counts the `PAINT_BEGIN` messages it is offered.
struct PureProc {
    look: Cell<u32>,
    paint_begins: Cell<u32>,
}

impl PureProc {
    fn new() -> Rc<PureProc> {
        Rc::new(PureProc { look: Cell::new(0), paint_begins: Cell::new(0) })
    }
}

impl WinProcInterface for PureProc {
    fn do_win_proc_message(&self, _win: &dyn WinInterface, msg: &mut Message) -> bool {
        if msg.msg_type == crate::controls::r#gen::msg_type::PAINT_BEGIN {
            self.paint_begins.set(self.paint_begins.get() + 1);
        }
        false
    }
    fn paint_state(&self, h: &mut DefaultHasher) -> bool {
        self.look.get().hash(h);
        true
    }
}

/// Behaviour: a generic window whose procedure declares its paint pure (the compass, the side panels: procedures
/// that only handle commands and leave the paint messages alone) is skipped when clean like one without a procedure;
/// a change of what the procedure hashes, a new procedure or a new fill colour plots it again; a procedure that does
/// not declare it (the trait's default) keeps the window painting every frame. Why: most HUD panels carry a
/// procedure only for their buttons, and their pixels are still the default paint of their state.
#[test]
fn a_generic_window_whose_procedure_declares_a_pure_paint_is_skipped_until_its_look_changes() {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let g = WinGen::new();
    g.set_win_gen_flag(crate::controls::r#gen::gen_flag::NO_TITLE_BAR, true);
    g.init();
    g.set_area(40, 10, 100, 60);
    let gw: WinRef = g.clone();
    main.child_add(&gw);
    g.set_win_gen_flag(crate::controls::r#gen::gen_flag::NO_OUTLINE, true);
    g.set_fill_color_rgb(RED);
    g.show_window();
    let _p = painter(&gw, BLUE, [5, 5, 15, 15], true);
    let proc_a = PureProc::new();
    g.set_win_proc(Some(proc_a.clone() as Rc<dyn WinProcInterface>));
    wm.invalidate_all_windows();
    wm.plot();
    assert_eq!(pixel(&gs, 70, 40), [255, 0, 0]);
    let (n, begins) = (skips_of(g.as_ref()), proc_a.paint_begins.get());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips_of(g.as_ref()), n + 3, "the clean window with a pure procedure is skipped");
    assert_eq!(proc_a.paint_begins.get(), begins, "not painted while skipped");
    assert_eq!(pixel(&gs, 70, 40), [255, 0, 0]);

    proc_a.look.set(1);
    wm.plot();
    assert_eq!(skips_of(g.as_ref()), n + 3, "the procedure's look changed: plotted");
    assert_eq!(proc_a.paint_begins.get(), begins + 1);
    wm.plot();
    assert_eq!(skips_of(g.as_ref()), n + 4, "clean again: skipped");

    let proc_b = PureProc::new();
    g.set_win_proc(Some(proc_b.clone() as Rc<dyn WinProcInterface>));
    wm.plot();
    assert_eq!(skips_of(g.as_ref()), n + 4, "a new procedure: plotted");
    assert_eq!(proc_b.paint_begins.get(), 1);
    wm.plot();
    assert_eq!(skips_of(g.as_ref()), n + 5);

    g.set_fill_color_rgb(GREEN);
    wm.plot();
    assert_eq!(skips_of(g.as_ref()), n + 5, "a new fill colour: plotted");
    assert_eq!(pixel(&gs, 70, 40), [0, 255, 0]);

    g.set_win_proc(Some(Rc::new(NoProc) as Rc<dyn WinProcInterface>));
    let m = skips_of(g.as_ref());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips_of(g.as_ref()), m, "a procedure that declares nothing: plotted every frame");
}

/// Behaviour: the deterministic kernel never skips a generic window, with or without a pure procedure: every frame
/// paints it again. Why: deterministic runs must keep the original's plots exactly.
#[test]
fn the_deterministic_kernel_never_skips_a_generic_window() {
    let _det = framework::clock::deterministic_on_this_thread(true);
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let g = WinGen::new();
    g.set_win_gen_flag(crate::controls::r#gen::gen_flag::NO_TITLE_BAR, true);
    g.init();
    g.set_area(40, 10, 100, 60);
    let gw: WinRef = g.clone();
    main.child_add(&gw);
    g.set_fill_color_rgb(RED);
    g.show_window();
    let pure = PureProc::new();
    g.set_win_proc(Some(pure.clone() as Rc<dyn WinProcInterface>));
    wm.invalidate_all_windows();
    wm.plot();
    let (n, begins) = (skips(), pure.paint_begins.get());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips(), n, "nothing skipped");
    assert_eq!(pure.paint_begins.get(), begins + 3, "painted every frame");
}

/// Behaviour (GUI on a retained layer): two overlapping panels over the 3D view (each plot writes over the other's
/// area) are held and skipped together; when one plots again, the other is not held either, so both paint over a
/// clear hole. Why: the pixels the layer keeps where they overlap are both panels' paint of the last frame, right
/// only while neither paints again.
#[test]
fn overlapping_windows_over_the_view_are_held_together() {
    super::set_layered(true);
    let (wm, view, c, p) = sibling_scene();
    let main = wm.get_main_window().unwrap();
    let q = painter(&main, BLUE, [70, 30, 130, 70], true);
    wm.plot();
    for _ in 0..3 {
        wm.plot();
    }
    let (nc, nq) = (skips_of(c.as_ref()), skips_of(q.as_ref()));
    wm.plot();
    assert_eq!((skips_of(c.as_ref()), skips_of(q.as_ref())), (nc + 1, nq + 1), "both skipped");
    assert!(covers(&view.held.borrow(), Rect::new(40, 10, 100, 60)), "{:?}", view.held.borrow());
    assert!(covers(&view.held.borrow(), Rect::new(70, 30, 130, 70)), "{:?}", view.held.borrow());
    let presents = q.presents.get();
    p.invalidate_self();
    wm.plot();
    assert!(view.held.borrow().is_empty(), "{:?}", view.held.borrow());
    assert_eq!((skips_of(c.as_ref()), skips_of(q.as_ref())), (nc + 1, nq + 1), "both plot");
    assert!(covers(&view.cleared.borrow(), Rect::new(70, 30, 130, 70)), "{:?}", view.cleared.borrow());
    assert_eq!(q.presents.get(), presents + 1, "the front panel is presented again over the clear hole");
    super::set_layered(false);
}

/// A window drawing straight on the screen whose pure paint fills its area while `on`, else draws nothing.
struct Stamp {
    win: Window,
    on: Cell<bool>,
}

impl WinInterface for Stamp {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if self.on.get()
            && let Some(dc) = self.get_draw_context()
        {
            let a = self.get_area();
            dc.set_color(GREEN);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
    fn paint_screen_areas(&self, out: &mut Vec<Rect>) -> bool {
        if self.on.get() {
            out.push(self.get_area_absolute());
        }
        true
    }
    fn paint_state(&self, h: &mut DefaultHasher) -> bool {
        self.on.get().hash(h);
        true
    }
}

/// Behaviour (GUI on a retained layer): a window that painted over a panel in the last frame and paints nothing now
/// (without being hidden, moved or removed, so nothing reports its area exposed) keeps the panel from being held, so
/// the panel's area is cleared and the window's old pixels go. Why: a held panel's area is cut out of the clear, and
/// the last frame's paint over it no longer happens in a full plot.
#[test]
fn a_window_that_stops_painting_over_a_panel_keeps_it_from_being_held() {
    super::set_layered(true);
    let (wm, view, _c, _p) = sibling_scene();
    let main = wm.get_main_window().unwrap();
    let stamp = finish_new(Stamp { win: Window::new(), on: Cell::new(true) });
    stamp.init();
    stamp.set_area(50, 20, 70, 40);
    let s: WinRef = stamp.clone();
    main.child_add(&s);
    stamp.show_window();
    wm.plot();
    stamp.on.set(false);
    wm.plot();
    assert!(
        !covers(&view.held.borrow(), Rect::new(50, 20, 70, 40)),
        "the stamp's last paint is not kept: {:?}",
        view.held.borrow()
    );
    wm.plot();
    wm.plot();
    assert!(covers(&view.held.borrow(), Rect::new(40, 10, 100, 60)), "held again: {:?}", view.held.borrow());
    super::set_layered(false);
}
