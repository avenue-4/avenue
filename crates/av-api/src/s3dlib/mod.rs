//! Interfaces implemented in av_scene3d (the lowest implementing module in the plan order).

mod is3_d_mesh_and_material;
pub use is3_d_mesh_and_material::*;
mod is3_d_model_instance_animated;
pub use is3_d_model_instance_animated::*;
mod is3_d_material_manager;
pub use is3_d_material_manager::*;
mod is3_d_res_model;
pub use is3_d_res_model::*;
mod is3_d_res_sprite_anim;
pub use is3_d_res_sprite_anim::*;
mod is3_d_res_sprite_anim_table;
pub use is3_d_res_sprite_anim_table::*;
mod is3_d_res_texture;
pub use is3_d_res_texture::*;
mod is3_d_texture_binding_factory;
pub use is3_d_texture_binding_factory::*;
mod is3_d_texture_factory_debug_display;
pub use is3_d_texture_factory_debug_display::*;
mod is3_d_model_instance;
pub use is3_d_model_instance::*;

// Concrete 3D classes the interfaces take by type (moved from av_scene3d, which re-exports them).
pub mod scene_camera;
pub use scene_camera::{Camera, IID_S3D_CAMERA, Xform};
pub mod texture_binding;
pub use texture_binding::{BindingObj, TextureBindingOwner, TextureBindingRef, TextureBufferInfo, TextureIds};
pub mod material;
pub use material::{Material, MaterialLayer};
pub mod model_data;
pub use model_data::ModelData;
pub mod packed_render_state;
pub use packed_render_state::PackedRenderStateBits;
pub mod draw_context;
