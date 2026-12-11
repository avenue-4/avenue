//! When a fading window loses its private buffer while hiding, this temporary window takes the buffer over, sits where the window was and fades it out, then destroys itself.

use std::rc::Rc;

use crate::flags::*;
use crate::ids;
use crate::win::{WinInterface, WinRef, Window, base, finish_new};

pub struct FadeTmpWin {
    win: Window,
}

impl FadeTmpWin {
    /// Constructed as a window carrying the marker parameter `-420898562`.
    pub fn new() -> Rc<FadeTmpWin> {
        let w = finish_new(FadeTmpWin { win: Window::new() });
        w.set_param(ids::PARAM_FADE_TMP_WIN, Some(crate::rz::variant(framework::variant::VariantValue::None)));
        w
    }

    /// Takes the buffer from the given window.
    pub fn steal_buffer(&self, from: &WinRef) -> bool {
        let Some(me) = self.win.this() else { return false };
        match from.get_parent_win() {
            None => {
                if let Some(main) = self.get_main_window() {
                    main.child_add(&me);
                }
                self.set_area_rect(&from.get_area_absolute());
            }
            Some(p) => {
                p.child_add(&me);
                self.set_area_rect(&from.get_area());
                self.move_relative_to(from, false);
            }
        }
        let f = self.win.flags();
        self.win.set_flags_raw(f & 0xFFD8_FFDE | 0x0023_0021);
        let pb = from.get_private_buffer();
        *crate::fade::private_buffer_slot(&self.win).borrow_mut() = pb;
        self.set_buffer_to_draw_to();
        let (_fade_in, fade_out) = from.get_fade_effect_period();
        base::set_fade_state(self, 255, fade_out.wrapping_neg());
        true
    }
}

impl WinInterface for FadeTmpWin {
    crate::impl_win_plumbing!(win);

    /// Destroys itself once the fade has finished; otherwise plots the frame and stays invalid so it is painted again next frame too.
    fn plot(&self) -> bool {
        if !base::fade_in_progress(self) {
            if let (Some(m), Some(me)) = (self.win.wm(), self.win.this()) {
                m.destroy_window(&me);
            }
            return true;
        }
        let r = base::plot(self);
        self.invalidate_self_and_parents();
        r
    }
}

/// PrivateBuffer(false) on a fading window: `new FadeTmpWin`,
/// SetFlag(4 /*alpha blend*/, true), StealBuffer(win).
pub fn spawn_fade_tmp_win(from: &WinRef) {
    let tmp = FadeTmpWin::new();
    tmp.set_flag(ALPHA_BLEND, true);
    tmp.steal_buffer(from);
}

/// Access to the private-buffer slot for `StealBuffer` (it assigns the field
/// directly, without `PrivateBuffer()`).
pub(crate) fn private_buffer_slot(w: &Window) -> &std::cell::RefCell<Option<Rc<dyn crate::draw::BufferInterface>>> {
    w.private_buffer_cell()
}
