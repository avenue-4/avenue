//! Behaviour tests of what kept the classic city HUD's top panels (the main panel, the compass, the side panel, the
//! ticker's panel and the alert border, all children of the 3D view) from being held on the retained UI layer: every
//! one of them painted, and every buffered button inside them was blitted again, in every frame. Each test builds the
//! smallest scene that shows one cause and checks that a steady panel is skipped while a full plot would leave the
//! same pixels, and that it still plots whenever a full plot would change them.

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash};

use framework::math::Rect;

use super::super::tests::skips_of;
use super::{BLUE, RED, as_win, container, covers, painter, view_child_scene, view3d};
use crate::flags::{FADE, PRIVATE_BUFFER, VISIBLE};
use crate::testing;
use crate::win::{WinInterface, WinRef, Window, base, finish_new};

/// Turns the retained UI layer on for one test and off again when dropped (also on a failed assertion).
struct Layered;

impl Layered {
    fn on() -> Layered {
        super::super::set_layered(true);
        Layered
    }
}

impl Drop for Layered {
    fn drop(&mut self) {
        super::super::set_layered(false);
    }
}

/// Plots `n` frames and returns how many of them skipped `w`.
fn skipped_frames(wm: &crate::mgr::WindowManager, w: &dyn WinInterface, n: u32) -> u32 {
    let before = skips_of(w);
    for _ in 0..n {
        wm.plot();
    }
    skips_of(w) - before
}

/// Behaviour (GUI on a retained layer): a hidden window with the fade flag (and the private buffer flag, without a
/// buffer while hidden), whose fade has ended, is no write over a panel it overlaps: the panel is held and skipped
/// every frame, and the hidden window never paints. Once a fade is in progress on it, its plot may write (a hidden
/// window's plot goes on only while a fade is in progress), so the panel is not held in that frame. Why: the plot of
/// a hidden fade-capable window returns at once unless a fade is in progress, so it writes nothing; the city view
/// keeps six such hidden windows in its top-left corner, under the compass.
#[test]
fn a_hidden_fade_capable_window_that_is_not_fading_writes_nothing_over_a_panel() {
    let _layer = Layered::on();
    let (wm, _gs, view, c, p) = view_child_scene();
    let ghost = painter(&as_win(&view), RED, [30, 0, 70, 30], false);
    ghost.hide_window();
    ghost.win().set_flags_raw((ghost.win().flags() | FADE | PRIVATE_BUFFER) & !VISIBLE);
    assert!(ghost.get_private_buffer().is_none(), "hidden: no private buffer, as in the city view");
    assert!(!base::fade_in_progress(ghost.as_ref()));
    wm.plot();
    wm.plot();
    assert_eq!(skipped_frames(&wm, c.as_ref(), 3), 3, "the panel under the hidden window is skipped");
    assert!(covers(&view.held.borrow(), Rect::new(45, 15, 85, 45)), "{:?}", view.held.borrow());
    assert_eq!(ghost.paints.get(), 0, "the hidden window never paints");
    assert_eq!(p.paints.get(), 1);

    // A fade-out of a whole minute starts: the hidden window's plot may write over the panel in this frame.
    base::set_fade_state(ghost.as_ref(), 255, -60_000);
    assert!(base::fade_in_progress(ghost.as_ref()));
    assert_eq!(skipped_frames(&wm, c.as_ref(), 1), 0, "a fade in progress may write over the panel: plotted");
    base::set_fade_state(ghost.as_ref(), 255, 0);
    wm.plot();
    assert_eq!(skipped_frames(&wm, c.as_ref(), 3), 3, "the fade ended: the panel is skipped again");
}

/// Behaviour (GUI on a retained layer): a panel whose buffered child has the fade flag is held and skipped like any
/// other once the child's fade has ended; while a fade runs the panel plots every frame (the child's alpha changes),
/// and the frame after the fade ends it is skipped again. Why: the fade flag stays on a fade-capable window for good,
/// and its plot changes nothing while no fade runs (`fade_advance` does nothing for a zero duration).
#[test]
fn a_steady_fade_capable_window_is_skipped_and_plots_while_its_fade_runs() {
    let _layer = Layered::on();
    let (wm, _gs, view, c, p) = view_child_scene();
    p.set_flag(FADE, true);
    base::set_fade_state(p.as_ref(), 255, 0);
    wm.plot();
    wm.plot();
    assert_eq!(skipped_frames(&wm, c.as_ref(), 3), 3, "steady fade-capable child: the panel is skipped");
    assert!(covers(&view.held.borrow(), Rect::new(45, 15, 85, 45)), "{:?}", view.held.borrow());

    base::set_fade_state(p.as_ref(), 0, 60_000);
    assert_eq!(skipped_frames(&wm, c.as_ref(), 3), 0, "a running fade: plotted every frame");

    base::set_fade_state(p.as_ref(), 255, 0);
    wm.plot();
    assert_eq!(skipped_frames(&wm, c.as_ref(), 3), 3, "the fade ended: skipped again");
    assert_eq!(p.paints.get(), 1, "a valid private buffer is only presented, never painted again");
}

/// Behaviour (GUI on a retained layer): a window without a private buffer covers its own area on the screen only,
/// whatever its blit area says: a panel is held although another window paints every frame where the panel's stale
/// blit area lies, and a panel is held although a window painting every frame has a stale blit area over it. Why: a
/// window draws its private buffer at its blit area; without one it draws at its own area, and its blit area is never
/// computed again (the city view's main panel kept the area of its script, two screens away from where it is shown).
#[test]
fn a_window_without_a_private_buffer_covers_its_own_area_only() {
    let _layer = Layered::on();
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let view = view3d(&main, [0, 0, 160, 80]);
    let vw = as_win(&view);
    let a = container(&vw, [10, 50, 50, 78]);
    let _pa = painter(&a, RED, [2, 2, 30, 20], true);
    let b = container(&vw, [100, 2, 150, 30]);
    let _pb = painter(&b, RED, [2, 2, 30, 20], true);
    // Paints every frame (a painter declares no pure paint).
    let w = painter(&vw, RED, [12, 2, 30, 12], false);
    wm.invalidate_all_windows();
    wm.plot();
    a.win().upd(|s| s.blt_area = Rect::new(10, 0, 50, 20));
    w.win().upd(|s| s.blt_area = Rect::new(100, 2, 150, 30));
    wm.plot();
    wm.plot();
    let (na, nb, paints) = (skips_of(a.as_ref()), skips_of(b.as_ref()), w.paints.get());
    for _ in 0..3 {
        wm.plot();
    }
    assert_eq!(skips_of(a.as_ref()) - na, 3, "the panel whose stale blit area lies under the painter is skipped");
    assert_eq!(skips_of(b.as_ref()) - nb, 3, "the panel under the painter's stale blit area is skipped");
    assert_eq!(w.paints.get() - paints, 3, "the painter itself paints every frame");
}

/// A window over the whole view whose pure paint writes nothing while `on` is false (the alert border while the
/// game runs) and fills its area while `on` is true.
struct Border {
    win: Window,
    on: Cell<bool>,
    paints: Cell<u32>,
}

impl WinInterface for Border {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.paints.set(self.paints.get() + 1);
        if self.on.get()
            && let Some(dc) = self.get_draw_context()
        {
            let a = self.get_area();
            dc.set_color(RED);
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

/// Behaviour (GUI on a retained layer): a clean window over the view whose paint writes nothing (the alert border
/// while the game runs) is skipped like a held panel, and the panel under it stays skipped; when its look changes
/// it plots again (here it starts writing, so the panel under it plots too). Why: skipping a paint that writes
/// nothing leaves the same pixels; it used to be left out of the stage's held windows because it holds no area,
/// so it painted every frame.
#[test]
fn a_clean_window_over_the_view_that_writes_nothing_is_skipped() {
    let _layer = Layered::on();
    let (wm, _gs, view, c, _p) = view_child_scene();
    let border = finish_new(Border { win: Window::new(), on: Cell::new(false), paints: Cell::new(0) });
    border.init();
    border.set_area(0, 0, 160, 80);
    let bw: WinRef = border.clone();
    as_win(&view).child_add(&bw);
    border.show_window();
    wm.plot();
    wm.plot();
    let paints = border.paints.get();
    assert_eq!(skipped_frames(&wm, border.as_ref(), 3), 3, "the border that writes nothing is skipped");
    assert_eq!(border.paints.get(), paints, "and not painted");
    assert_eq!(skipped_frames(&wm, c.as_ref(), 3), 3, "the panel under it is still skipped");

    border.on.set(true);
    let (nc, paints) = (skips_of(c.as_ref()), border.paints.get());
    wm.plot();
    assert_eq!(border.paints.get(), paints + 1, "its look changed: painted");
    assert_eq!(skips_of(c.as_ref()), nc, "and the panel under its new paint plots too");
}

/// Behaviour (GUI on a retained layer): a generic window built from a UI script keeps the procedure every scripted
/// generic window is given, which answers only the init and shutdown messages, so the window paints its default look:
/// over the view it is held and skipped when clean, and plots again when its look changes. Why: the city view's map
/// panel (a scripted generic window over the view whose children are all hidden) kept that procedure and painted in
/// every frame, because the procedure did not declare its paint pure.
#[test]
fn a_scripted_generic_window_with_the_default_procedure_is_skipped_when_clean() {
    use crate::controls::r#gen::{DummyWinProc, WinGen, WinGenInterface, gen_flag, msg_type};
    use crate::message::Message;
    use crate::win::WinProcInterface;
    let _layer = Layered::on();
    let (wm, _gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let view = view3d(&main, [0, 0, 160, 80]);
    let g = WinGen::new();
    g.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
    g.init();
    g.set_area(40, 10, 100, 60);
    let gw: WinRef = g.clone();
    as_win(&view).child_add(&gw);
    g.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
    g.set_fill_color_rgb(RED);
    g.show_window();
    let proc_ = std::rc::Rc::new(DummyWinProc);
    for m in [msg_type::PAINT_BEGIN, msg_type::PAINT, msg_type::PAINT_END] {
        let mut msg = Message::new(m, 0, 0, 0);
        assert!(!proc_.do_win_proc_message(g.as_ref(), &mut msg), "{m:#x} is left unanswered");
        assert!(!proc_.do_win_msg(g.as_ref(), m, 0, 0, 0, None), "{m:#x} is left unanswered");
    }
    g.set_win_proc(Some(proc_ as std::rc::Rc<dyn WinProcInterface>));
    wm.invalidate_all_windows();
    wm.plot();
    wm.plot();
    assert_eq!(skipped_frames(&wm, g.as_ref(), 3), 3, "the clean scripted window is skipped");
    g.set_fill_color_rgb(BLUE);
    assert_eq!(skipped_frames(&wm, g.as_ref(), 1), 0, "a new fill colour: plotted");
    wm.plot();
    assert_eq!(skipped_frames(&wm, g.as_ref(), 3), 3, "clean again: skipped");
}
