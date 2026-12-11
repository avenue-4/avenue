//! A small `ViewUtilities` (`av_iface::ViewUtilitiesInterface`) for the tests of the occupants that read the view utilities: the zoom, the pitch, the view direction and `ViewportUnitsToWorldUnits`, which scales units by `k`.
//! The fields no test reads are `unreachable!`.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::{GridRect, ViewUtilitiesInterface};

pub(crate) struct FakeViewUtilities {
    pub zoom: i32,
    pub pitch: f32,
    pub view_dir: [f32; 3],
    pub k: f32,
}

impl av_iface::Object for FakeViewUtilities {}
impl ViewUtilitiesInterface for FakeViewUtilities {
    fn project_point_to_view_coordinates(&self, _point: &mut [f32; 3]) {
        unreachable!("ProjectPointToViewCoordinates")
    }
    fn transform_bounding_box(&self, _transform: &av_iface::Transform, _bbox: &mut av_iface::BoundingBox) {
        unreachable!("TransformBoundingBox")
    }
    fn zoom(&self) -> i32 {
        self.zoom
    }
    fn rotation(&self) -> i32 {
        unreachable!("+0x18")
    }
    fn pitch(&self) -> f32 {
        self.pitch
    }
    fn yaw(&self) -> f32 {
        unreachable!("+0x24")
    }
    fn view_size(&self) -> (i32, i32) {
        unreachable!("+0x30")
    }
    fn eye(&self) -> [f32; 3] {
        unreachable!("+0x44")
    }
    fn look_at(&self) -> [f32; 3] {
        unreachable!("+0x50")
    }
    fn view_dir(&self) -> [f32; 3] {
        self.view_dir
    }
    fn right(&self) -> [f32; 3] {
        unreachable!("+0x68")
    }
    fn up(&self) -> [f32; 3] {
        unreachable!("+0x74")
    }
    fn view_scale(&self) -> f32 {
        unreachable!("+0x15c")
    }
    fn view_rect(&self) -> GridRect<f32> {
        unreachable!("+0x3f4")
    }
    fn viewport_units_to_world_units(&self, units: f32) -> f32 {
        units * self.k
    }
    fn is_point_in_view_frustum(&self, _p: &[f32; 3]) -> bool {
        unreachable!()
    }
    fn view_frustum_box(&self) -> ([f32; 3], [f32; 3]) {
        unreachable!("+0x98")
    }
    fn draw_frustum_box(&self) -> ([f32; 3], [f32; 3]) {
        unreachable!("+0x25c")
    }
    fn view_frustum_edges(&self) -> av_iface::FrustumEdges2D {
        unreachable!("+0x210")
    }
    fn draw_frustum_edges(&self) -> av_iface::FrustumEdges2D {
        unreachable!("+0x3c4")
    }
    fn visible_edges(&self) -> (i32, i32) {
        unreachable!()
    }
    fn is_bounding_box_in_view_frustum(&self, _min: &[f32; 3], _max: &[f32; 3]) -> bool {
        unreachable!()
    }
    fn viewport_position_to_ray(&self, _x: i32, _y: i32, _origin: &mut [f32; 3], _direction: &mut [f32; 3]) -> bool {
        unreachable!()
    }
    fn visible_terrain_center(&self) -> [f32; 3] {
        unreachable!("+0x3e4")
    }
    fn project_point_to_viewport_coordinates_2d(&self, _point: &mut [f32; 3]) {
        unreachable!("ProjectPointToViewportCoordinates2D")
    }
}

/// Installs it as `SL::spViewUtilities` (this thread).
pub(crate) fn install(zoom: i32, k: f32, pitch: f32, dx: f32, dz: f32) {
    ctx().set_view_utilities(Some(Rc::new(FakeViewUtilities { zoom, pitch, view_dir: [dx, 0.0, dz], k })));
}

/// Clears `SL::spViewUtilities`.
pub(crate) fn clear() {
    ctx().set_view_utilities(None);
}
