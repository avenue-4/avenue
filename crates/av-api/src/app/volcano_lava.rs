//! Typed handle to the volcano lava subsystem (`App`). The disaster volcano code builds one and calls its non-virtual methods.

use crate::*;

/// VolcanoLava as the disaster layer uses it. Update and Pick are slots of ViewObject3DInterface
/// (the supertrait); Init, Shutdown and the lava functions are the class's own (no interface of
/// the original carries them).
#[av_derive::fakeable]
pub trait VolcanoLavaInterface: ViewObject3DInterface {
    fn shutdown(&self) -> bool;
    fn init(&self) -> bool;
    fn set_lava_production_rate(&self, rate: f32);
    fn set_solidification_rate(&self, rate: f32);
    fn start_lava_flow(&self, x: f32, y: f32, z: f32, tick: bool);
    /// Returns the lava height at the given city cell as an `f32`.
    fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32;
}
