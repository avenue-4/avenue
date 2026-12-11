use super::*;
struct Bare;
impl ViewUtilityStatics for Bare {
    fn viewport_units_to_world_units(&self, u: f32) -> f32 {
        u
    }
    fn get_zoom_and_rotation(&self, _: &mut i32, _: &mut i32) {}
    fn get_visible_edges(&self, _: &mut i32, _: &mut i32) {}
    fn get_camera_view_angles(&self, _: &mut f32, _: &mut f32, _: &mut f32) {}
    fn project_point_to_view_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_from_view_coordinates_to_viewport_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_to_viewport_coordinates(&self, _: &mut [f32; 3]) {}
    fn project_point_to_viewport_coordinates_2d(&self, _: &mut [f32; 3]) {}
    fn unproject_point_from_viewport_coordinates_to_world_coordinates(&self, _: &mut [f32; 3]) {}
    fn get_view_frustum_bounding_box(&self, _: &mut [f32; 3], _: &mut [f32; 3]) {}
    fn is_bounding_box_in_view_frustum(&self, _: &[f32; 3], _: &[f32; 3]) -> bool {
        false
    }
    fn is_point_in_view_frustum(&self, _: &[f32; 3]) -> bool {
        false
    }
    fn viewport_position_to_ray(&self, _: i32, _: i32, _: &mut [f32; 3], _: &mut [f32; 3]) -> bool {
        false
    }
    fn get_viewport_point_intersection_with_ground_plane(&self, _: i32, _: i32, _: &mut [f32; 3]) -> bool {
        false
    }
    fn triangle_pick(&self, _: &mut PickContext, _: &[f32; 3], _: &[f32; 3], _: &[f32; 3]) -> bool {
        false
    }
    fn model_pick(
        &self,
        _: &mut PickContext,
        _: Option<&Rc<dyn ModelInstanceInterface>>,
        _: Option<&Rc<dyn MeshAndMaterialInterface>>,
    ) -> bool {
        false
    }
    fn transform_bounding_box(&self, _: &Transform, _: &mut BoundingBox) {}
    fn get_object_y_rotation_angle(&self, _: i32) -> f32 {
        0.0
    }
    fn get_yaw_angle_2d(&self, _: f32, _: f32) -> f32 {
        0.0
    }
    fn get_vector_for_edge(&self, _: &mut [f32; 3], _: i32) {}
}

#[test]
fn unset_static_state_reads_as_zero() {
    let v = Bare;
    assert_eq!(v.view_direction(), [0.0; 3]);
    assert_eq!(v.rotation_angle_f24(), 0.0);
    assert_eq!(v.viewport_size(), (0, 0));
}
