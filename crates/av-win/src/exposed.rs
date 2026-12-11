//! Port plumbing: the screen areas that windows stopped covering, for a front end that keeps the GUI as a retained layer. Nothing here changes the window tree's behaviour, paint order or pixels.
//! The 3D view redraws the whole back buffer, GUI included, every frame. A window that is hidden, removed or moved is therefore not drawn again, and its old pixels disappear with the next 3D frame.
//! Here the GUI is a separate layer that is cleared only where it is told to (`avenue::platform::frame::stage_3d` clears what was painted since its last clear). These are the rectangles a window left: its absolute area when it was on screen and then got hidden (`SetFlag(1, false)`, `HideWindow`), removed from its parent (`ChildRemove`, `DestroyWindow`), or moved/resized (`SetArea`, the old area). Adding them to the frame path's cleared set makes the vacated pixels go away even when nothing reported them as painted in the last frame.
//! Off until the first [`take`]: nothing is recorded for a front end (or a test) that does not ask, so the deterministic paths do not even pay the bookkeeping.

use std::cell::{Cell, RefCell};

use crate::types::Rect;
use crate::win::WinInterface;

/// The most rectangles kept between two takes; one more merges the pair whose union grows the least (as
/// `graphic_bind::add_damage_rect` does for the screen damage).
pub const MAX_EXPOSED_RECTS: usize = 32;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static RECTS: RefCell<Vec<Rect>> = const { RefCell::new(Vec::new()) };
}

/// True once a front end has taken the exposed rectangles (recording is on from then on).
pub fn enabled() -> bool {
    ON.try_with(Cell::get).unwrap_or(false)
}

/// Turns recording on or off explicitly (off also drops what was recorded).
pub fn set_enabled(on: bool) {
    let _ = ON.try_with(|c| c.set(on));
    if !on {
        let _ = RECTS.try_with(|r| r.borrow_mut().clear());
    }
}

/// Moves the rectangles recorded since the last call (logical screen pixels, absolute, each non-empty) into `out`
/// (cleared first) and turns recording on.
pub fn take(out: &mut Vec<Rect>) {
    out.clear();
    let _ = ON.try_with(|c| c.set(true));
    let _ = RECTS.try_with(|r| out.append(&mut r.borrow_mut()));
}

/// Records `r` (absolute logical pixels) as exposed. Ignored when off or empty.
pub fn record(r: Rect) {
    if !enabled() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let _ = RECTS.try_with(|v| {
        let mut v = v.borrow_mut();
        if v.iter().any(|o| o.left <= r.left && o.top <= r.top && o.right >= r.right && o.bottom >= r.bottom) {
            return;
        }
        v.push(r);
        while v.len() > MAX_EXPOSED_RECTS {
            let area = |a: &Rect| i64::from(a.right - a.left) * i64::from(a.bottom - a.top);
            let union = |a: &Rect, b: &Rect| {
                Rect::new(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom))
            };
            let mut best = (i64::MAX, 0, 1);
            for i in 0..v.len() {
                for j in i + 1..v.len() {
                    let grow = area(&union(&v[i], &v[j])) - area(&v[i]) - area(&v[j]);
                    if grow < best.0 {
                        best = (grow, i, j);
                    }
                }
            }
            let (_, i, j) = best;
            let b = v.swap_remove(j);
            let a = v.swap_remove(i);
            v.push(union(&a, &b));
        }
    });
}

/// True when `w` and every ancestor are visible: the window was drawn on the last plot.
pub fn on_screen(w: &dyn WinInterface) -> bool {
    if !w.is_visible() {
        return false;
    }
    let mut p = w.get_parent_win();
    while let Some(pw) = p {
        if !pw.is_visible() {
            return false;
        }
        p = pw.get_parent_win();
    }
    true
}

/// Records `w`'s absolute area when it is on screen ([`on_screen`]); `w` is about to stop covering it.
pub fn record_window(w: &dyn WinInterface) {
    if enabled() && on_screen(w) {
        record(w.win().abs_area());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::{WinRef, Window, finish_new};
    use framework::cast::*;

    fn win(parent: &WinRef, area: (i32, i32, i32, i32)) -> WinRef {
        let w: WinRef = finish_new(Window::new());
        w.init();
        w.set_area(area.0, area.1, area.2, area.3);
        parent.child_add(&w);
        w.show_window();
        w
    }

    fn taken() -> Vec<Rect> {
        let mut v = Vec::new();
        take(&mut v);
        v
    }

    /// Port plumbing: nothing is recorded before the first take; after it, hiding, moving and removing a window
    /// that was on screen each give its old absolute area, and a window that was not on screen gives nothing.
    #[test]
    fn hidden_moved_and_removed_windows_expose_their_old_area() {
        set_enabled(false);
        let (wm, _gs) = crate::testing::setup(200, 100);
        let root = wm.get_main_window().expect("main window");
        let a = win(&root, (10, 20, 50, 60));
        a.hide_window();
        assert!(taken().is_empty(), "off before the first take");
        a.show_window();
        a.hide_window();
        assert_eq!(taken(), vec![Rect::new(10, 20, 50, 60)], "hidden");
        a.hide_window();
        assert!(taken().is_empty(), "hiding a hidden window exposes nothing");
        a.show_window();
        a.set_area(30, 20, 70, 60);
        assert_eq!(taken(), vec![Rect::new(10, 20, 50, 60)], "moved: the old area");
        a.set_area(30, 20, 70, 60);
        assert!(taken().is_empty(), "same area: nothing");
        let child = win(&a, (5, 5, 15, 15));
        assert!(root.child_remove(&a));
        assert_eq!(taken(), vec![Rect::new(30, 20, 70, 60)], "removed (its child is inside it)");
        drop(child);
        set_enabled(false);
    }

    /// Past [`MAX_EXPOSED_RECTS`] the closest pair merges, so the list stays bounded and still covers every area.
    #[test]
    fn the_list_stays_bounded() {
        set_enabled(true);
        for i in 0..(MAX_EXPOSED_RECTS.trunc::<i32>() + 5) {
            record(Rect::new(i * 10, 0, i * 10 + 5, 5));
        }
        let v = taken();
        assert_eq!(v.len(), MAX_EXPOSED_RECTS);
        for i in 0..(MAX_EXPOSED_RECTS.trunc::<i32>() + 5) {
            let (x, y) = (i * 10 + 2, 2);
            assert!(v.iter().any(|r| r.left <= x && x < r.right && r.top <= y && y < r.bottom), "rect {i} covered");
        }
        set_enabled(false);
    }
}
