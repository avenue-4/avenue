//! WinTreeViewDrag: the window that carries the dragged rows during a
//! tree view drag.

use std::rc::{Rc, Weak};

use super::*;
use crate::controls::value_support as vs;
use crate::message::msg;
use crate::win::{self, WinInterface, WinRef, Window, base};

impl WinTreeViewDrag {
    /// Creates a new drag state as the mouse-move handler builds it: the base window,
    /// the tree view, a copy of the selection, the buffer with the rows and a zero offset.
    pub fn new(
        tree_view: Weak<WinTreeView>,
        dragged: Rc<Vec<i32>>,
        buffer: Option<Rc<dyn BufferInterface>>,
    ) -> Rc<WinTreeViewDrag> {
        win::finish_new(WinTreeViewDrag { win: Window::new(), tree_view, dragged, buffer, offset: (0, 0) })
    }

    /// The tree view that started the drag.
    pub fn tree_view(&self) -> Option<Rc<WinTreeView>> {
        self.tree_view.upgrade()
    }

    /// The dragged node IDs.
    pub fn dragged(&self) -> Rc<Vec<i32>> {
        self.dragged.clone()
    }
}

impl WinInterface for WinTreeViewDrag {
    crate::impl_win_plumbing!(win);

    /// Initialises the base window (returning false ends initialisation). The window takes the buffer's size at the cursor: the cursor's screen position, converted into the parent's coordinates and less the offset. It then captures the mouse.
    fn init(&self) -> bool {
        if !base::init(self) {
            return false;
        }
        let Some(b) = &self.buffer else {
            // The original has no null check on the buffer.
            vs::set_capture(self);
            return true;
        };
        let mut r = b.get_buffer_area();
        let (mut x, mut y) = match WinInterface::get_window_manager(self) {
            Some(m) => m.get_cursor_screen_position(),
            None => (0, 0),
        };
        if let Some(p) = WinInterface::get_parent_win(self) {
            p.screen_to_window_coordinates(&mut x, &mut y);
        }
        let (ox, oy) = self.offset;
        let l = x.wrapping_sub(ox);
        let t = y.wrapping_sub(oy);
        let dx = l.wrapping_sub(r.left);
        let dy = t.wrapping_sub(r.top);
        r.left = l;
        r.right = r.right.wrapping_add(dx);
        r.top = t;
        r.bottom = r.bottom.wrapping_add(dy);
        WinInterface::set_area_rect(self, &r);
        vs::set_capture(self);
        true
    }

    /// Releases mouse capture, then runs the base window's shutdown.
    fn shutdown(&self) -> bool {
        vs::release_capture(self);
        base::shutdown(self)
    }

    /// Paints by clipping to the area being drawn to, then blitting the whole buffer onto that area, positioned at the draw area's origin. There are no null checks on the draw context or the buffer.
    fn on_paint(&self) -> bool {
        let (Some(dc), Some(b)) = (self.win.draw_context_ref(), &self.buffer) else { return true };
        let src = b.get_buffer_area();
        let a = self.win.area_to_draw_to();
        let dx = a.left.wrapping_sub(src.left);
        let dy = a.top.wrapping_sub(src.top);
        let dst = framework::math::Rect::new(
            src.left.wrapping_add(dx),
            src.top.wrapping_add(dy),
            src.right.wrapping_add(dx),
            src.bottom.wrapping_add(dy),
        );
        dc.clip(&a);
        dc.blt(b, &src, &dst);
        true
    }

    /// On left mouse-up, posts message 15 to the window manager for this window, which ends the modal drag.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if let Some(m) = self.win.wm() {
            m.win_msg_post(msg::END_MODAL, self.win.handle(), 0);
        }
        true
    }

    /// On mouse move, the window follows the cursor: it moves to the parent coordinates less the offset, then shows itself. Its top-left corner, in tree view coordinates, is passed to `NotifyDrag`.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (mut px, mut py) = (x, y);
        let parent = WinInterface::get_parent_win(self);
        WinInterface::window_to_window_coordinates(self, parent.as_ref(), &mut px, &mut py);
        let (ox, oy) = self.offset;
        WinInterface::win_move_to(self, px.wrapping_sub(ox), py.wrapping_sub(oy));
        WinInterface::show_window(self);
        let a = self.win.area();
        let (mut tx, mut ty) = (a.left, a.top);
        let tree = self.tree_view.upgrade();
        let tree_win: Option<WinRef> = tree.clone().map(|t| t as WinRef);
        if let Some(p) = WinInterface::get_parent_win(self) {
            p.window_to_window_coordinates(tree_win.as_ref(), &mut tx, &mut ty);
        }
        if let Some(t) = tree {
            t.notify_drag(&self.dragged, tx, ty, false);
        }
        true
    }
}

// No Drop impl: the drag window is freed through the base window's release, and the last release destroys it without calling shutdown. Destruction is just the base window's drop, via the `Window` field.
