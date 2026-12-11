//! Transparent window group used by region screen layouts for their panels. Registered under class id 0x89e1567c (-1981720964) with the scripted-window COM director.
//! It overrides only the window-coordinate hit test: its own area is transparent to the mouse, so only its visible children can be hit. Construction adds nothing beyond the base window, and dropping it adds no extra cleanup.

use std::rc::Rc;

use av_win::WinRef;
use av_win::controls::r#gen::{self as wgen, WinGen, WinGenInterface};
use av_win::flags::IGNORE_MOUSE;
use av_win::message::Message;
use av_win::rz::Cursor;
use av_win::win::{self, WinInterface};

pub const CLSID_WINGENTRANSPARENT: u32 = 0x89e1567c;

/// A window group with its own hit test.
/// Dropping it runs the base window's teardown, which drops the wrapped `r#gen`.
pub struct WinGenTransparent {
    pub r#gen: WinGen,
}

impl WinGenTransparent {
    pub fn new_data() -> WinGenTransparent {
        WinGenTransparent { r#gen: WinGen::new_data() }
    }

    /// `new WinGenTransparent()`.
    pub fn new() -> Rc<WinGenTransparent> {
        win::finish_new(Self::new_data())
    }
}

impl WinInterface for WinGenTransparent {
    av_win::win_interface_ids! { WinGenTransparent { dyn WinGenInterface } }
    fn as_gen_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinGenInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(r#gen.win);

    fn query_interface(&self, iid: u32) -> bool {
        wgen::base::query_interface(iid)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        wgen::base::do_message(self, m)
    }
    fn init(&self) -> bool {
        wgen::base::init(self)
    }
    fn shutdown(&self) -> bool {
        wgen::base::shutdown(self)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        wgen::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        wgen::base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        wgen::base::set_cursor(self, cursor, update)
    }
    fn on_paint(&self) -> bool {
        wgen::base::on_paint(self)
    }
    /// Only in Avenue (live play, [`win::redraw_skip`]): the paint is the generic window's own, so the generic
    /// window's inputs (flags, fill colour, background bitmap and blit type, a procedure's declared purity) are
    /// all it reads besides the window state.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        wgen::base::paint_state(self, h)
    }
    /// Hit test in window coordinates. Points that are negative or beyond the window's width or height miss.
    /// Otherwise the point is converted to screen coordinates and tested against each child in list order: it hits if any visible child without the ignore-mouse flag (0x200000) reports a hit there.
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        let a = self.get_area();
        if (y | x) < 0 || a.right.wrapping_sub(a.left) <= x || a.bottom.wrapping_sub(a.top) <= y {
            return false;
        }
        let (mut sx, mut sy) = (x, y);
        self.window_to_screen_coordinates(&mut sx, &mut sy);
        // lock_child_list_read: the snapshot of the list stands for the lock.
        let children = self.win().children();
        children
            .iter()
            .any(|c| c.is_visible() && !c.get_flag(IGNORE_MOUSE) && c.is_point_in_window_screen_coordinates(sx, sy))
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        wgen::base::on_mouse_move(self, x, y, flags)
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        wgen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for WinGenTransparent {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

/// Factory used by the scripted-window director to create a new transparent window group.
pub fn create() -> Option<WinRef> {
    let w: WinRef = WinGenTransparent::new();
    Some(w)
}

#[cfg(test)]
mod tests;
