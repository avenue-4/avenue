//! AdvisorUIImageWinProc (`Advisors`) as the lower crates use it.

use crate::*;
use av_win::win::WinProcInterface;
use std::rc::Rc;

/// Built by the advisors and UI crates. The automata situation window proc derives from it and calls the base paint, so here this type holds the `Rc` and calls `do_paint`.
/// The window-proc message slots come from the window-proc supertrait.
/// `do_paint` is slot 14 of this type's own vtable, not of the supertrait.
#[av_derive::fakeable]
pub trait AdvisorUIImageWinProcInterface: WinProcInterface {
    fn init(&self, win: Option<&Rc<dyn WinInterface>>) -> bool;
    /// Callers never read a leftover intermediate value that this routine leaves behind.
    fn do_paint(&self);
    /// The Enable flag.
    fn enabled(&self) -> bool;
    /// Writes the Enable flag.
    fn set_enabled(&self, on: bool);
    fn load_models(&self, on: bool);
    fn do_animation_tick(&self, dt: f32);
    fn force_mood(&self, mood: i32);
    /// Reports whether a model instance is currently on screen (not null). The situation dialog setup uses this same check.
    fn has_current_instance(&self) -> bool;
    /// When a derived class runs this message handler, it dispatches to its own overridden `do_paint` and to `enable` (reached through shutdown), so those overrides take effect.
    fn do_win_proc_message_with(
        &self,
        win: &dyn WinInterface,
        msg: &av_win::message::Message,
        do_paint: &dyn Fn(),
        enable: &dyn Fn(bool),
    ) -> bool;
}

/// Constructor used by the automata situation window proc when it builds its base. The app stores the advisors implementation in the context at boot.
pub trait AdvisorUIImageWinProcStaticsInterface {
    // A factory held in the context: `&self` selects the implementation, so `new` takes it.
    #[allow(clippy::wrong_self_convention, clippy::new_ret_no_self)]
    fn new(&self, advisor: i32) -> Rc<dyn AdvisorUIImageWinProcInterface>;
}
