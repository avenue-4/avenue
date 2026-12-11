//! The frame staging step clears the UI layer under the 3D view only where screen damage says something was written.
//! These tests replay that frame path on the software screen to check that a menu closed over the view leaves nothing behind (the "ghost submenu": zone menus switched in city view).

use super::*;
use crate::flags::*;
use crate::win::{WinInterface, WinRef, Window, finish_new};
use std::cell::{Cell, RefCell};

/// The damage collected since the last hole clear, as `frame::Path::painted` keeps it (physical rectangles,
/// `None` for all).
type Painted = Rc<RefCell<Option<Vec<Rect>>>>;

fn take_into(gs: &GGraphicSystem, painted: &Painted) {
    let mut rects = Vec::new();
    let d = gs.take_damage_rects(&mut rects);
    let mut p = painted.borrow_mut();
    match d {
        Damage::None => {}
        Damage::All => *p = None,
        Damage::Rect(_) => {
            if let Some(v) = p.as_mut() {
                v.extend(rects);
            }
        }
    }
}

/// The 3D view: its `Paint` is the stage of the frame path (take the damage, clear what was painted inside its
/// area to zero, report the cleared rectangles), so its children paint over a hole.
struct View {
    win: Window,
    gs: Rc<GGraphicSystem>,
    painted: Painted,
}
impl WinInterface for View {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        take_into(&self.gs, &self.painted);
        let hole = self.get_area_absolute();
        let s = self.gs.scale.cast_signed();
        let hole = Rect::new(hole.left * s, hole.top * s, hole.right * s, hole.bottom * s);
        let rects = match self.painted.borrow_mut().replace(Vec::new()) {
            None => vec![hole],
            Some(v) => v,
        };
        let mut cleared = Vec::new();
        self.gs.with_screen_bits(|bits, stride, w, h| {
            for r in &rects {
                let c = Rect::new(
                    r.left.max(hole.left).max(0),
                    r.top.max(hole.top).max(0),
                    r.right.min(hole.right).min(w.cast_signed()),
                    r.bottom.min(hole.bottom).min(h.cast_signed()),
                );
                if c.left >= c.right || c.top >= c.bottom {
                    continue;
                }
                for y in c.top..c.bottom {
                    let row = y.cast_unsigned() as usize * stride;
                    bits[row + c.left.cast_unsigned() as usize * 4..row + c.right.cast_unsigned() as usize * 4].fill(0);
                }
                cleared.push(c);
            }
        });
        // The physical rectangles back to logical for the damage.
        for c in cleared {
            self.gs.mark_damage(&Rect::new(c.left / s, c.top / s, c.right / s, c.bottom / s));
        }
        true
    }
}

struct Painter {
    win: Window,
    color: u32,
}
impl WinInterface for Painter {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
}

fn pixel(gs: &GGraphicSystem, x: usize, y: usize) -> [u8; 3] {
    let rgba = gs.screen_rgba();
    let w = gs.physical_size().0 as usize;
    let i = (y * w + x) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

thread_local! {
    static NOW: Cell<u32> = const { Cell::new(1000) };
}

/// One frame: the plot (the stage runs inside the view's paint), then the commit's take.
fn frame(wm: &crate::mgr::WindowManager, gs: &GGraphicSystem, painted: &Painted) {
    NOW.with(|n| n.set(n.get() + 50));
    wm.plot();
    take_into(gs, painted);
}

fn menu(view: &WinRef, flags: u32, area: (i32, i32, i32, i32), color: u32) -> WinRef {
    let w: WinRef = finish_new(Painter { win: Window::new(), color });
    w.init();
    w.set_area(area.0, area.1, area.2, area.3);
    view.child_add(&w);
    for f in [DRAW_ROOT, FADE, PRIVATE_BUFFER] {
        if flags & f != 0 {
            w.set_flag(f, true);
        }
    }
    if flags & FADE != 0 {
        w.set_fade_effect_period(100, 200);
    }
    w.pull_to_front();
    w.show_window();
    w
}

/// Residential (tall) closed, Industrial (short, same bottom) opened: after a few frames the part of the
/// closed menu above the open one is the hole again (zero), for every combination of the menu flags.
#[test]
fn a_closed_menu_over_the_view_leaves_no_ghost() {
    crate::rz::set_clock(Some(Rc::new(|| NOW.with(Cell::get))));
    let all = [0, PRIVATE_BUFFER, PRIVATE_BUFFER | FADE, DRAW_ROOT | PRIVATE_BUFFER, DRAW_ROOT | PRIVATE_BUFFER | FADE];
    for (scale, flags) in [1u32, 2].into_iter().flat_map(|s| all.map(|f| (s, f))) {
        let (wm, gs) = setup_scaled(100, 80, scale).expect("graphic setup");
        let k = scale as usize;
        let main = wm.get_main_window().unwrap();
        let painted: Painted = Rc::new(RefCell::new(None));
        let view: WinRef = finish_new(View { win: Window::new(), gs: gs.clone(), painted: painted.clone() });
        view.init();
        view.set_area(0, 0, 100, 80);
        main.child_add(&view);
        view.show_window();
        wm.invalidate_all_windows();
        let res = menu(&view, flags, (10, 10, 40, 70), 0xFF00_FF00);
        for _ in 0..3 {
            frame(&wm, &gs, &painted);
        }
        assert_eq!(pixel(&gs, 20 * k, 20 * k), [0, 0xFF, 0], "scale {scale}, flags {flags:#x}: residential drawn");
        res.hide_window();
        view.child_remove(&res);
        drop(res);
        let ind = menu(&view, flags, (10, 50, 40, 70), 0xFFFF_0000);
        for _ in 0..12 {
            frame(&wm, &gs, &painted);
        }
        assert_eq!(pixel(&gs, 20 * k, 60 * k), [0xFF, 0, 0], "scale {scale}, flags {flags:#x}: industrial drawn");
        assert_eq!(
            pixel(&gs, 20 * k, 20 * k),
            [0, 0, 0],
            "scale {scale}, flags {flags:#x}: ghost of the residential menu"
        );
        drop(ind);
    }
    crate::rz::set_clock(None);
}
