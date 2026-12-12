//! av_terrain: the terrain of `SimCity` 4, covering the terrain itself, its 3D view, surface water, the overlay manager, volcano lava, water ripples and waves, the selection view, the vertex-buffer extension, the triangle grid iterator, the slot array and the two terrain dialogs.
//! Carved out of `avenue`: it reaches the rest of the game only through `av_api` (interfaces, the context, the message catalog), and `avenue` installs its classes.

/// The drawn diagonal split of the terrain cells: the fixed split, or a registered chunk-diagonal provider's answer
/// (port-only, render only).
pub mod cell_diagonal;
pub mod change_terrain_ui;
pub mod edge_reconcilliation_ui;
/// Mod-painted shapes on the ground (Avenue only, render only).
pub mod ground_paint;
/// The region-horizon render rules (edge walls, backdrop, seam apron).
pub mod horizon_rules;
pub mod overlay_manager;
pub mod slot_array;
pub mod surface_water;
pub mod terrain;
pub mod terrain_selection_view;
pub mod terrain_view3_d;
pub mod triangle_grid_iterator;
pub mod vert_buf_extn;
pub mod volcano_lava;
pub mod water_ripple;
pub mod water_wave;

/// The message types only the terrain uses (the catalog is `av_api::msg`).
pub mod msgs;

/// The classes this crate registers with COM (the COMDirector's AddCls entries), for the
/// app's director and the test facade (docs/CONTRACT-TESTS.md).
pub mod classes;
mod thread_state;
pub use classes::CLASSES;
