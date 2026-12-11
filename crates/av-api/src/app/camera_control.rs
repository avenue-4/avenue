//! The camera control answers queries for its own class ID, serializable, and unknown interfaces by returning itself, so other modules can obtain it through the component registry and call its non-virtual methods on the result.

use crate::*;
use std::rc::Rc;

/// Component class ID of the camera control, which is also the interface ID for which its query returns the object itself.
pub const CLSID_CAMERA_CONTROL: u32 = 0xc9c6_28ec;

/// CameraControlImpl through the face its interface lookup hands out for 0xc9c628ec. None of these
/// functions is a slot of an interface: the class's own vtable only has Serializable's slots.
#[av_derive::fakeable]
pub trait CameraControlInterface: Serializable {
    /// Initialises the camera control with a target point and an optional camera. The control keeps the camera, so it is passed as a shared handle.
    fn init(&self, target: &Vector3, camera: Option<&Rc<std::cell::RefCell<Camera>>>) -> bool;
    fn shutdown(&self);
    /// Sets the zoom level. Returns false on an early path that makes no change; otherwise the camera position update determines the result.
    fn set_zoom(&self, zoom: f32) -> bool;
    fn get_custom_magnification(&self) -> f32;
    fn set_custom_magnification(&self, magnification: f32);
    fn set_rotation(&self, rotation: i32) -> bool;
    fn set_view_target_position(&self, position: &Vector3) -> bool;
    fn set_view_target_velocity(&self, velocity: &Vector3) -> bool;
    fn get_viewport_size(&self, width: &mut i32, height: &mut i32);
    fn set_viewport_size(&self, width: i32, height: i32);
    fn set_city_size(&self, width: f32, depth: f32);
    fn send_view_change_message(&self);
    /// The current rotation, read directly by the mini map, map view, and compass.
    fn get_rotation(&self) -> i32;
    /// The current zoom level, read directly by the camera effect code.
    fn get_zoom(&self) -> i32;
    /// The view target in screen pixels. This field is written when the camera position parameters are updated.
    fn screen_target_position(&self) -> (f32, f32);
    /// The view target in world coordinates, read by the tool command system's message handler.
    fn view_target_position(&self) -> Vector3;
}
framework::interface_id!(dyn CameraControlInterface = CLSID_CAMERA_CONTROL);
