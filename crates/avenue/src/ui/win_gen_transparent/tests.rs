//! Behaviour tests of the redraw skip (live play only) for the transparent window group, the class of the city HUD's
//! biggest panels (the main panel and the data panel). A probe window inside the panel counts its paints: when the
//! panel's subtree is skipped as a whole the probe is not painted. Each test checks that the skip leaves the screen
//! as a full plot of every frame would.

use std::cell::{Cell, RefCell};
use std::hash::{DefaultHasher, Hash};
use std::rc::Rc;

use av_win::controls::r#gen::{WinGenInterface, gen_flag};
use av_win::message::Message;
use av_win::testing::{self, MemBuffer, TestGraphicSystem};
use av_win::win::{WinInterface, WinProcInterface, WinRef, Window, finish_new, redraw_skip};
use framework::math::Rect;

use super::WinGenTransparent;

const RED: u32 = 0xFFFF_0000;
const GREEN: u32 = 0xFF00_FF00;
const BLUE: u32 = 0xFF00_00FF;

/// A window drawing straight on the screen whose pure paint fills its area with one colour; counts its paints.
struct Probe {
    win: Window,
    color: Cell<u32>,
    paints: Cell<u32>,
}

impl WinInterface for Probe {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.paints.set(self.paints.get() + 1);
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color.get());
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
    fn paint_state(&self, h: &mut DefaultHasher) -> bool {
        self.color.get().hash(h);
        true
    }
}

fn probe(parent: &WinRef, color: u32, area: [i32; 4]) -> Rc<Probe> {
    let p = finish_new(Probe { win: Window::new(), color: Cell::new(color), paints: Cell::new(0) });
    p.init();
    p.set_area(area[0], area[1], area[2], area[3]);
    let r: WinRef = p.clone();
    parent.child_add(&r);
    p.show_window();
    p
}

/// A transparent panel at `area` under `parent`, filled with `fill` and no outline, holding a blue probe at
/// (5, 5)-(15, 15) of the panel.
fn panel(parent: &WinRef, area: [i32; 4], fill: u32) -> (Rc<WinGenTransparent>, Rc<Probe>) {
    let g = WinGenTransparent::new();
    g.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
    g.init();
    g.set_area(area[0], area[1], area[2], area[3]);
    let gw: WinRef = g.clone();
    parent.child_add(&gw);
    g.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
    g.set_fill_color_rgb(fill);
    g.show_window();
    let p = probe(&gw, BLUE, [5, 5, 15, 15]);
    (g, p)
}

fn pixel(gs: &TestGraphicSystem, x: usize, y: usize) -> [u8; 3] {
    let px = gs.screen.to_rgba();
    let i = (y * 160 + x) * 4;
    [px[i], px[i + 1], px[i + 2]]
}

/// Plots `n` frames and returns how many times the probe was painted in them.
fn paints_over(wm: &av_win::mgr::WindowManager, p: &Probe, n: u32) -> u32 {
    let before = p.paints.get();
    for _ in 0..n {
        wm.plot();
    }
    p.paints.get() - before
}

/// A window procedure that leaves the paint messages alone but does not declare it.
struct SilentProc;
impl WinProcInterface for SilentProc {}

/// A window procedure that leaves the paint messages alone and declares it.
struct PureProc;
impl WinProcInterface for PureProc {
    fn do_win_proc_message(&self, _win: &dyn WinInterface, _msg: &mut Message) -> bool {
        false
    }
    fn paint_state(&self, _h: &mut DefaultHasher) -> bool {
        true
    }
}

/// Behaviour: the transparent panel's paint is the generic window's default paint, so its `paint_state` hashes the
/// same inputs: it is pure without a procedure, its hash follows the fill colour, the generic flags, the background
/// bitmap and its blit type, and with a procedure it is pure only when the procedure declares it. Why: the skip may
/// only drop a paint whose every input is in the signature.
#[test]
fn the_transparent_panel_hashes_every_input_of_its_paint() {
    let (_wm, _gs) = testing::setup(160, 80);
    let g = WinGenTransparent::new();
    g.init();
    let hash = || {
        let mut h = DefaultHasher::new();
        let pure = g.paint_state(&mut h);
        (pure, std::hash::Hasher::finish(&h))
    };
    let (pure, base) = hash();
    assert!(pure, "no procedure: the default paint is pure");
    assert_eq!(hash().1, base, "nothing changed: same hash");
    g.set_fill_color_rgb(GREEN);
    let (_, fill) = hash();
    assert_ne!(fill, base, "the fill colour is hashed");
    g.set_win_gen_flag(gen_flag::NO_FILL, true);
    let (_, flags) = hash();
    assert_ne!(flags, fill, "the generic flags are hashed");
    let bmp: Rc<dyn av_win::draw::BufferInterface> = MemBuffer::new(9, 9);
    g.set_background_bitmap(Some(bmp));
    let (_, bitmap) = hash();
    assert_ne!(bitmap, flags, "the background bitmap is hashed");
    g.set_background_blit_type(av_win::controls::r#gen::blt_type::STRETCH);
    let (_, blt) = hash();
    assert_ne!(blt, bitmap, "the blit type is hashed");
    g.set_win_proc(Some(Rc::new(SilentProc) as Rc<dyn WinProcInterface>));
    assert!(!hash().0, "a procedure that does not declare a pure paint: not pure");
    g.set_win_proc(Some(Rc::new(PureProc) as Rc<dyn WinProcInterface>));
    let (pure, with_proc) = hash();
    assert!(pure, "a procedure that declares a pure paint: pure");
    assert_ne!(with_proc, blt, "the procedure is hashed");
}

/// Behaviour: a clean transparent panel (the main HUD panel has no procedure) is skipped with everything inside it
/// on steady frames, and plots again at once, with the new pixels, when its fill colour, its generic flags, its
/// background bitmap, a child's look or its place changes. Why: the HUD panels have no private buffer, so without
/// the skip they and all their controls paint every frame.
#[test]
fn a_clean_transparent_panel_is_skipped_until_it_or_a_child_changes() {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let (g, p) = panel(&main, [40, 10, 100, 60], RED);
    wm.invalidate_all_windows();
    wm.plot();
    assert_eq!(pixel(&gs, 70, 40), [255, 0, 0]);
    assert_eq!(pixel(&gs, 50, 20), [0, 0, 255]);
    assert_eq!(paints_over(&wm, &p, 3), 0, "steady frames: the panel's subtree is skipped");
    assert_eq!(pixel(&gs, 70, 40), [255, 0, 0]);
    assert_eq!(pixel(&gs, 50, 20), [0, 0, 255]);

    g.set_fill_color_rgb(GREEN);
    assert_eq!(paints_over(&wm, &p, 1), 1, "a new fill colour: plotted");
    assert_eq!(pixel(&gs, 70, 40), [0, 255, 0]);
    assert_eq!(paints_over(&wm, &p, 3), 0, "clean again: skipped");

    g.set_win_gen_flag(gen_flag::NO_OUTLINE, false);
    assert_eq!(paints_over(&wm, &p, 1), 1, "new generic flags: plotted");
    assert_eq!(paints_over(&wm, &p, 3), 0);

    let bmp: Rc<dyn av_win::draw::BufferInterface> = MemBuffer::new(9, 9);
    g.set_background_bitmap(Some(bmp));
    assert_eq!(paints_over(&wm, &p, 1), 1, "a new background bitmap: plotted");
    assert_eq!(paints_over(&wm, &p, 3), 0);

    p.color.set(RED);
    assert_eq!(paints_over(&wm, &p, 1), 1, "a child's look changed: plotted");
    assert_eq!(pixel(&gs, 50, 20), [255, 0, 0]);
    assert_eq!(paints_over(&wm, &p, 3), 0);

    g.win_move_to(30, 10);
    assert_eq!(paints_over(&wm, &p, 1), 1, "moved: plotted");
    assert_eq!(paints_over(&wm, &p, 3), 0);
}

/// Behaviour: a transparent panel with a procedure that does not declare its paint pure paints every frame, and the
/// deterministic kernel never skips a transparent panel. Why: such a procedure may draw anything in its paint
/// messages, and deterministic runs keep the original's plots exactly.
#[test]
fn a_transparent_panel_with_an_undeclared_procedure_or_in_deterministic_mode_paints_every_frame() {
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let (g, p) = panel(&main, [40, 10, 100, 60], RED);
    g.set_win_proc(Some(Rc::new(SilentProc) as Rc<dyn WinProcInterface>));
    wm.invalidate_all_windows();
    wm.plot();
    assert_eq!(paints_over(&wm, &p, 3), 3, "an undeclared procedure: plotted every frame");

    g.set_win_proc(None);
    wm.plot();
    assert_eq!(paints_over(&wm, &p, 3), 0, "no procedure: skipped");
    {
        let _det = framework::clock::deterministic_on_this_thread(true);
        assert_eq!(paints_over(&wm, &p, 3), 3, "deterministic: plotted every frame");
    }
}

/// A stand-in 3D view: like the front end's stage, its paint asks which windows over it are held, handing in the
/// areas it clears anyway.
struct View3d {
    win: Window,
    held: RefCell<Vec<Rect>>,
}

impl WinInterface for View3d {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        let mut clear = Vec::new();
        redraw_skip::held_areas(&mut clear, &mut self.held.borrow_mut());
        true
    }
}

/// Behaviour (GUI on a retained layer, live play): a clean transparent panel inside the 3D view is held on the UI
/// layer and skipped on steady frames, and plots again at once when its fill colour changes. Why: on the city
/// screen the HUD panels are children of the 3D view, whose paint runs every frame; with the GUI on its own layer
/// the view's paint writes nothing the panels could lose, so their pixels can stay.
#[test]
fn a_transparent_panel_over_the_3d_view_is_held_on_the_ui_layer() {
    redraw_skip::set_layered(true);
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let view = finish_new(View3d { win: Window::new(), held: RefCell::new(Vec::new()) });
    view.init();
    view.set_area(0, 0, 160, 80);
    let vw: WinRef = view.clone();
    main.child_add(&vw);
    view.show_window();
    view.set_id(redraw_skip::VIEW3D_WIN_ID);
    let (g, p) = panel(&vw, [40, 10, 100, 60], RED);
    wm.invalidate_all_windows();
    wm.plot();
    wm.plot();
    assert_eq!(paints_over(&wm, &p, 3), 0, "steady frames: held and skipped");
    let covers = |a: &Rect| {
        view.held
            .borrow()
            .iter()
            .any(|r| r.left <= a.left && r.top <= a.top && r.right >= a.right && r.bottom >= a.bottom)
    };
    assert!(covers(&Rect::new(40, 10, 100, 60)), "the panel is held: {:?}", view.held.borrow());
    assert_eq!(pixel(&gs, 70, 40), [255, 0, 0]);

    g.set_fill_color_rgb(GREEN);
    assert_eq!(paints_over(&wm, &p, 1), 1, "a new fill colour: plotted");
    assert_eq!(pixel(&gs, 70, 40), [0, 255, 0]);
    assert!(view.held.borrow().is_empty(), "not held while it changes: {:?}", view.held.borrow());
    wm.plot();
    assert_eq!(paints_over(&wm, &p, 3), 0, "clean again: held and skipped");
    redraw_skip::set_layered(false);
}
