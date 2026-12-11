//! The window gate: while a front end draws its own interface over the game (the HTML HUD), only the windows the
//! gate lets through reach the screen and the input.
//!
//! A gated window keeps running: it exists, gets messages, posts and timers, and its state can be read. It is never
//! painted and never gets a mouse or keyboard event. Its whole subtree is gated with it, so a window only draws when
//! every window from the main window down to it is let through. The overlay window ([`WindowManager::set_overlay`])
//! always keeps the mouse where it claims the point.
//!
//! With the gate on, [`WindowManager::plot`] runs the pass here instead of the window tree's own plot: each window let
//! through paints itself alone (the same draw-context setup as a window's own plot), then the children the gate lets
//! through, then its private buffer is presented. Without a gate nothing here runs and every window draws and takes
//! input exactly as before.

use std::rc::Rc;

use framework::cast::*;

use super::WindowManager;
use crate::flags::*;
use crate::message::{Message, msg};
use crate::types::Point;
use crate::win::{WinRef, base, redraw_skip};

/// Asked, window by window below the main window, whether a window may draw and take input. The main window is
/// always let through; a window under a gated one is gated whatever the gate answers for it.
pub type WindowGate = dyn Fn(&WinRef) -> bool;

impl WindowManager {
    /// Installs (or removes, with `None`) the gate. Off by default.
    pub fn set_window_gate(&self, gate: Option<Rc<WindowGate>>) {
        *self.gate.borrow_mut() = gate;
    }

    /// The gate, while one is installed.
    pub fn window_gate(&self) -> Option<Rc<WindowGate>> {
        self.gate.borrow().clone()
    }

    /// Whether `w` may draw and take input: always without a gate; with one, when `w` is the overlay or inside it,
    /// or when the gate lets through `w` and every ancestor of it below the main window.
    pub fn lets_through(&self, w: &WinRef) -> bool {
        let Some(gate) = self.window_gate() else { return true };
        if self.in_overlay(w) {
            return true;
        }
        let main = self.get_main_window();
        let mut cur = Some(w.clone());
        while let Some(c) = cur {
            if main.as_ref().is_some_and(|m| Rc::ptr_eq(m, &c)) {
                return true;
            }
            if !gate(&c) {
                return false;
            }
            cur = c.get_parent_win();
        }
        // A window outside the main window's tree never reaches the screen.
        false
    }

    /// The window under a screen point that would get a click while no window is modal, as the mouse dispatch finds
    /// it: with a gate on, the overlay where it claims the point, else the topmost window the gate lets through.
    /// Without a gate it is the main window's own hit test.
    pub fn window_at(&self, x: i32, y: i32) -> Option<WinRef> {
        let main = self.get_main_window()?;
        let Some(gate) = self.window_gate() else { return main.get_child_window_from_cursor_point(x, y) };
        if let Some(overlay) = self.overlay_at(x, y) {
            return Some(overlay);
        }
        let mut cur = main;
        'down: loop {
            for c in cur.win().children().iter() {
                if self.gated_child_takes(c, &*gate, msg::MOUSE_DOWN_L, x, y) {
                    cur = c.clone();
                    continue 'down;
                }
            }
            return Some(cur);
        }
    }

    fn in_overlay(&self, w: &WinRef) -> bool {
        let Some(overlay) = self.get_overlay() else { return false };
        let mut cur = Some(w.clone());
        while let Some(c) = cur {
            if Rc::ptr_eq(&c, &overlay) {
                return true;
            }
            cur = c.get_parent_win();
        }
        false
    }

    /// The overlay, when it is shown and claims the screen point.
    fn overlay_at(&self, x: i32, y: i32) -> Option<WinRef> {
        self.get_overlay().filter(|o| o.is_visible() && o.is_point_in_window_screen_coordinates(x, y))
    }

    /// Whether a child takes a mouse event at a screen point in the gated hit test: let through (and not the overlay,
    /// which is asked first), shown, not ignoring the mouse, holding the point, and enabled unless it is a move.
    fn gated_child_takes(&self, c: &WinRef, gate: &WindowGate, t: u32, x: i32, y: i32) -> bool {
        !self.get_overlay().is_some_and(|o| Rc::ptr_eq(&o, c))
            && gate(c)
            && c.is_visible()
            && !c.get_flag(IGNORE_MOUSE)
            && c.is_point_in_window_screen_coordinates(x, y)
            && (t == msg::MOUSE_MOVE || c.is_enabled())
    }

    // ---- Drawing ------------------------------------------------------------------------------------------------

    /// The gated draw pass: the main window and, depth first, every window the gate lets through.
    pub(super) fn plot_gated(&self, gate: &WindowGate) -> bool {
        let _perf = framework::perf::span(framework::perf::Phase::UiPaint);
        if redraw_skip::active() {
            // Keeps the redraw skip's record of screen writes to the current frame (the presents below add to it).
            redraw_skip::new_frame();
        }
        let Some(main) = self.get_main_window() else { return false };
        plot_window(&main, gate);
        true
    }

    // ---- Input --------------------------------------------------------------------------------------------------

    /// The mouse with a gate on and no capture let through: a modal window the gate holds back, or a question a
    /// front end hosts, leaves only the overlay; otherwise the overlay where it claims the point, else the gated hit
    /// test from the main window.
    pub(super) fn mouse_gated(&self, gate: &WindowGate, modal: Option<WinRef>, m: &mut Message) -> bool {
        let x = m.p1.trunc::<i32>();
        let y = m.p2.trunc::<i32>();
        if let Some(overlay) = self.overlay_at(x, y) {
            return overlay.process_cursor_message(m);
        }
        if modal.is_some() || crate::question::is_open() {
            return false;
        }
        let Some(main) = self.get_main_window() else { return false };
        self.cursor_gated(&main, gate, m)
    }

    /// A window's cursor handling with the gated children only: the first child (front to back) that takes the
    /// event gets it, otherwise the window handles it itself, as a window's own cursor handling does.
    fn cursor_gated(&self, w: &WinRef, gate: &WindowGate, m: &mut Message) -> bool {
        let t = m.msg_type;
        let x = m.p1.trunc::<i32>();
        let y = m.p2.trunc::<i32>();
        let hit = w.win().children().iter().find(|c| self.gated_child_takes(c, gate, t, x, y)).cloned();
        if let Some(c) = hit {
            return self.cursor_gated(&c, gate, m);
        }
        if w.get_flag(IGNORE_MOUSE) || !w.is_visible() {
            return false;
        }
        let (mut px, mut py) = (x, y);
        if !w.is_enabled() {
            if t != msg::MOUSE_MOVE {
                return false;
            }
            w.screen_to_window_coordinates(&mut px, &mut py);
        } else {
            if t.wrapping_sub(msg::MOUSE_DOWN_L) <= 2 {
                w.pull_to_front();
                self.set_focus(Some(w));
            }
            w.screen_to_window_coordinates(&mut px, &mut py);
            if t == msg::MOUSE_MOVE {
                w.update_cursor();
            }
        }
        base::set_low32(&mut m.p1, px);
        base::set_low32(&mut m.p2, py);
        self.set_current_mouse_win(Some(w));
        w.do_message(m)
    }

    /// The window a key goes to with a gate on: none while a question a front end hosts is open, as a modal dialog
    /// holds the keys (the key filters still see them); the target itself when it is let through; else, with a
    /// modal window up, none; else its nearest ancestor the gate lets through.
    pub(super) fn key_target_gated(&self, target: WinRef) -> Option<WinRef> {
        if crate::question::is_open() {
            return None;
        }
        if self.lets_through(&target) {
            return Some(target);
        }
        if self.get_modal_win().is_some() {
            return None;
        }
        let mut cur = target.get_parent_win();
        while let Some(c) = cur {
            if self.lets_through(&c) {
                return Some(c);
            }
            cur = c.get_parent_win();
        }
        None
    }
}

/// Plots one window let through: its own paint, then its children the gate lets through (back to front, draw roots
/// after the rest), then its private buffer onto its parent or the screen.
fn plot_window(w: &WinRef, gate: &WindowGate) {
    let win = w.win();
    if win.flags() & VISIBLE == 0 {
        return;
    }
    if win.is_invalid() {
        paint_alone(w);
    }
    let mut roots = Vec::new();
    for c in win.children().iter().rev() {
        if c.win().flags() & VISIBLE == 0 || !gate(c) {
            continue;
        }
        if c.get_flag(DRAW_ROOT) {
            roots.push(c.clone());
        } else {
            plot_window(c, gate);
        }
    }
    w.plot_present();
    for root in roots {
        // A draw root is presented at its absolute area on the screen, as when the window tree queues it.
        root.set_flag(PLOT_QUEUED, true);
        plot_window(&root, gate);
    }
}

/// A window's paint without its children: the draw context set up as a window's own plot sets it up (origin, clip,
/// default state, blend and shade), then its paint.
fn paint_alone(w: &WinRef) {
    let win = w.win();
    if win.private_buffer_ref().is_some() {
        if win.parent().is_some() {
            win.set_invalid_raw(false);
        }
        if win.flags() & (PRIVATE_BUFFER_TRANSPARENT | PRIVATE_BUFFER_ERASE)
            == PRIVATE_BUFFER_TRANSPARENT | PRIVATE_BUFFER_ERASE
        {
            base::fill_private_buffer_with_transparent_color(&**w);
        }
    }
    let dc = win.draw_context_ref();
    if let Some(dc) = dc.as_ref() {
        let da = win.draw_area();
        dc.push_transform();
        dc.offset_absolute(Point::new(da.left, da.top));
        dc.clip_absolute(&da);
        dc.clip_reset();
        dc.push_state();
        dc.reset_to_default_state();
        let blend = w.get_flag(ALPHA_BLEND) && !w.get_flag(PRIVATE_BUFFER);
        dc.set_alpha_blend(i32::from(blend));
        dc.set_blt_modulate(blend);
        if w.get_flag(SHADE) && !w.get_flag(PRIVATE_BUFFER) {
            dc.set_color(win.shade_color_raw());
        } else {
            dc.set_color(u32::MAX);
        }
        dc.resume();
    }
    if framework::perf::enabled() {
        let a = win.abs_area();
        framework::perf::note_paint(w.get_id(), [a.left, a.top, a.right, a.bottom]);
    }
    w.on_paint();
    if win.private_buffer_ref().is_some() {
        win.set_flags_raw(win.flags() | PRIVATE_BUFFER_DIRTY);
    }
    if let Some(dc) = dc.as_ref() {
        dc.suspend();
        dc.pop_state();
        dc.pop_transform();
    }
}
