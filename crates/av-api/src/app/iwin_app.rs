//! `App`, the main window. Other modules reach it through `SL::spWinApp`, and they call these functions directly. It has no interface of its own beyond its window base traits.

use crate::*;
use std::rc::Rc;

/// cWinApp through `SL::spWinApp` and the pointers that come from it. None of these
/// functions is a slot of WinInterface.
#[av_derive::fakeable]
pub trait WinAppInterface {
    fn get_frame_rate(&self) -> f32;
    fn get_frame_count(&self) -> i32;
    /// The 3D view window, or `None` when no city is loaded.
    fn view_3d(&self) -> Option<Rc<dyn View3DWinInterface>>;
    fn create_region_screen(&self) -> bool;
    fn destroy_current_screen(&self) -> bool;
}
