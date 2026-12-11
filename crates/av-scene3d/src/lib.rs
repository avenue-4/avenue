//! 3D resources of `SimCity` 4 and how the game uses them.
//! - [`res_model`]: the 3D (`3DMD`) model resource, parsed chunk by chunk (`HEAD VERT INDX PRIM MATS ANIM PROP REGP`), with `GetModelFrame` and `GetModelBounds`.
//! - [`material`]: materials and their creation through the material manager.
//! - [`fsh_texture`]: FSH textures and their factory; the shape-file reader and read layout live in `av_image::fsh`.
//! - [`texture_binding`]: texture bindings and their pool, a system service built on the `SimGL` driver in the `graphic` crate.
//! - [`camera`]: the 3D camera.
//! - [`model`]: model instances, covering frame data, transform, bounds and sort value.
//! - [`animated_model`]: frameset info; the animated instance itself is not yet implemented.
//! - [`sprite_anim`]: sprite animations and their table.
//! - [`triangle_iterator`]: triangle iteration.
//! - [`model_processor`]: mesh sorting.
//! - [`utilities`]: triangle normals, `Align*` frames and random directions.
//! - [`texture_utilities`]: rounding up to a power of two (`CeilPow2`).

pub mod animated_model;
pub mod camera;
pub mod com;
pub mod fsh_texture;
pub mod material;
pub mod model;
pub mod model_processor;
pub mod res_com;
pub mod res_model;
pub mod sprite_anim;
pub mod texture_binding;
pub mod texture_utilities;
pub mod triangle_iterator;
pub mod utilities;

pub mod draw_context;
mod libcxx_sort;
pub mod material_manager;
pub mod mesh_builder;
pub mod packed_render_state;
pub mod res_sprite_anim;
mod thread_state;

pub use res_model::ResModel;
