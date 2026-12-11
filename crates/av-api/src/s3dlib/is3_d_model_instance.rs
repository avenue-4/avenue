//! ModelInstanceInterface: written by hand by the R0 sheet (tools/sc4skel.py --rust-iface could not cut it).
//! Conventions: docs/reference/av-iface.md.

use crate::*;
use std::ffi::c_void;
use std::rc::Rc;

/// Interface view of a model instance, embedded at a fixed offset inside the owning instance type. It has 19 vtable slots and no type information of its own. Its first slots match those of the animated model-instance interface.
/// IID 0x26a68449 (648447049), checked first when querying the owning instance for interfaces.
pub const IID_IS3_D_MODEL_INSTANCE: u32 = 0x26a68449;
#[av_derive::fakeable]
pub trait ModelInstanceInterface: Object {
    // Returns the stored owner without taking an extra reference.
    fn get_owner(&self) -> Option<Rc<dyn Object>>;
    /// Stores a new owner: takes a reference on the new one and releases the old one. Returns nothing.
    fn set_owner(&self, owner: Option<&Rc<dyn Object>>);
    /// Returns the client custom data pointer.
    fn get_custom_data(&self) -> *mut c_void;
    /// Stores a client-supplied void pointer as the custom data.
    fn set_custom_data(&self, data_ptr: *mut c_void);
    /// Writes the model's local bounding box into the output.
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox);
    /// Writes the bounding box in world space into the output.
    fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox);
    /// Writes the current transform into the output.
    fn get_transform(&self, out_transform: &mut Transform);
    /// Sets the model's transform.
    fn set_transform(&self, transform: &Transform);
    /// Picks against the model's meshes using the shared model-pick routine. Returns true if any mesh was picked.
    fn pick(&self, pick_context: &mut PickContext) -> bool;
    /// Draws the model and always reports success (returns 1 / true).
    fn draw(&self, draw_context: &DrawContext, force: bool) -> bool;
    /// Pass-aware draw variant that returns an integer answer. A value of 2 asks the render pass loops to draw this model again on the next pass, which they do while the context's pass counter is nonzero. Cell texture models answer 2 on pass 0 for their translucent and zone-tint textures.
    /// `draw` stays boolean for its many callers. Only models that can request a repeat pass override this; all others return `draw as i32` (1).
    fn draw_pass(&self, draw_context: &DrawContext, pass_zero: bool) -> i32 {
        i32::from(self.draw(draw_context, pass_zero))
    }
    /// Returns the stored 16-bit properties value, zero-extended to i32.
    fn get_properties(&self) -> i32;
    /// Stores the low 16 bits of the given value as the properties.
    fn set_properties(&self, properties: i32);
    /// Returns the 20-byte draw attributes by value.
    fn get_draw_attributes(&self) -> [u32; 5]; // by value, 20 B (av_scene3d model.rs); `dyn Any` made the trait unimplementable
    /// Copies the 20 bytes of draw attributes into the output.
    fn set_draw_attributes(&self, out_draw_attributes: &mut DrawAttributeWords);
    /// Writes the sort value into the output.
    fn get_sort_value(&self, out_sort_value: &mut u32);
    /// Returns the stored model without taking an extra reference.
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>>;
    /// The model's meshes and materials. Only a model that exposes its geometry answers; the default is None.
    fn as_mesh_and_material(&self) -> Option<Rc<dyn MeshAndMaterialInterface>> {
        None
    }
    /// The model as an animated model instance. Only an animated model answers; the default is None.
    fn as_animated(&self) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        None
    }
}
framework::interface_id!(dyn ModelInstanceInterface = IID_IS3_D_MODEL_INSTANCE);

/// Writes the typed `as_*` accessors of [`ModelInstanceInterface`] for a test double that answers by
/// interface ID (see [`occupant_accessors_by_interface_id!`](crate::occupant_accessors_by_interface_id)).
#[macro_export]
macro_rules! model_instance_accessors_by_interface_id {
    ($s:ident, $me:expr) => {
        fn as_mesh_and_material(&$s) -> Option<::std::rc::Rc<dyn $crate::MeshAndMaterialInterface>> {
            ::framework::object::role(&$me)
        }
        fn as_animated(&$s) -> Option<::std::rc::Rc<dyn $crate::ModelInstanceAnimatedInterface>> {
            ::framework::object::role(&$me)
        }
    };
}
