//! `Networks`: port of the original game module (sc4plan --prepare).
/// Host-registered seams of the network tools (far abutment, RUL2, slopes, puzzle pieces, network changes).
pub mod extension_hooks;
/// Recording test fakes (`FakeIFoo`): this crate's tests and, with the `fakes` feature, the tests of
/// av_sim, av_ui, av_view and avenue.
#[cfg(any(test, feature = "fakes"))]
pub mod fakes;
pub mod intersection_tool;
pub mod lot_configuration;
pub mod model_maker_utility;
pub mod network_bridge_occupant;
pub mod network_construction_crew;
pub mod network_intersections;
pub mod network_layout_view;
pub mod network_lot;
pub mod network_manager;
pub mod network_model;
pub mod network_occupant;
pub mod network_occupant_com;
pub mod network_occupant_prebuilt_com;
pub mod network_occupant_with_pre_built_model;
pub mod network_placement_utils;
pub mod network_preview;
pub mod network_rules;
pub mod network_tool;
pub mod network_tool_network_rules;
pub mod network_tool_placement;
pub mod network_tool_read_data;
pub mod network_tool_ui;
pub mod network_tunnel_occupant;
pub mod network_world_cache;
pub mod operator;
pub mod parser;
pub mod path_view;
pub mod pipe_connection_occupant;
pub mod pipe_occupant;
pub mod pipe_tool;
pub mod power_line_occupant;
pub mod power_line_tool;
pub mod subway_connection_occupant;
pub mod subway_occupant;
pub mod subway_tool;
pub mod underground_connection_occupant;
pub mod underground_connection_occupant_com;
pub mod underground_network_tool;
pub mod underground_occupant;
pub mod underground_occupant_com;
pub mod vertex_ht_constraint_satisfier;
pub mod view_input_control_network_intx_tool;
pub mod view_input_control_network_tool;

/// The classes this crate registers with COM, for the test facade (docs/CONTRACT-TESTS.md).
pub mod classes;
/// Hand-written test doubles shared by several modules' tests.
#[cfg(test)]
mod test_doubles;
mod thread_state;
pub use classes::CLASSES;
