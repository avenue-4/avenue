//! `Effects`: port of the original game module (sc4plan --prepare).
pub mod attractor_effect;
pub mod brush_effect;
pub mod camera_effect;
pub mod decal_effect;
pub mod destroy_building_filter;
pub mod dynamic_particle_description;
pub mod dynamic_particle_effect;
pub mod effect_maps;
pub mod effects_collection;
pub mod effects_manager;
pub mod effects_parser;
pub mod effects_resource;
pub mod geometry_sourced_particles_effect;
pub mod misc_effect_definitions;
pub mod model_based_particles_effect;
pub mod ns_game_data_registry;
pub mod particle_system;
pub mod particles_description;
pub mod particles_effect;
pub mod rigid_body_simulator2_d;
pub mod scrubber_effect;
pub mod scrubber_filter;
pub mod sequence_effect;
pub mod sound_effect;
pub mod visual_effect;

/// The classes this crate registers with COM, for the test facade (docs/CONTRACT-TESTS.md).
pub mod classes;
mod thread_state;
pub use classes::CLASSES;
