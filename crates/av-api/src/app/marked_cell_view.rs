//! The typed face of the marked-cell view. Lower crates hold one and call its non-virtual functions. The automata marked-cell views build on it.

use crate::*;
use std::rc::Rc;

/// Update and Pick come from the 3D view object supertrait. Init and Shutdown are not part of that supertrait, which has only five slots, so they are declared here with the other functions.
#[av_derive::fakeable]
pub trait MarkedCellViewInterface: ViewObject3DInterface {
    fn add_marked_cells(&self, cells: &[GridPoint<i32>]);
    fn init(&self) -> bool;
    fn shutdown(&self);
    fn set_should_ignore_depth_buffer(&self, value: bool);
    fn set_should_use_water_altitude(&self, value: bool);
    fn set_should_use_network_altitude(&self, value: bool);
    fn set_cell_colors(&self, colors: &[u32]);
    fn set_cell_size(&self, width: f32, depth: f32);
    fn clear_marked_cells(&self);
}

/// Instances are created through the statics slot, which the app fills in at boot, rather than by constructing the type directly.
pub trait MarkedCellViewStatics {
    fn new_marked_cell_view(&self) -> Rc<dyn MarkedCellViewInterface>;
}

/// The constructor as a plain function (what the `avenue` stores).
impl MarkedCellViewStatics for fn() -> Rc<dyn MarkedCellViewInterface> {
    fn new_marked_cell_view(&self) -> Rc<dyn MarkedCellViewInterface> {
        self()
    }
}
