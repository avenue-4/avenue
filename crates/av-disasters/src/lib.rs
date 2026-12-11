//! `Disasters`: port of the original game module (sc4plan --prepare).
pub mod disaster_earthquake;
pub mod disaster_effect;
pub mod disaster_layer;
pub mod disaster_manager_fire;
pub mod disaster_pipe_burst;
pub mod disaster_riot;
pub mod disaster_toxic;
pub mod disaster_volcano;
pub mod fire_occupant;
pub mod flame;
pub mod singleton_t;
pub mod toxic_occupant;
pub mod triangle_rec;
pub mod view_input_control_effect;
pub mod view_input_control_effect_disaster;
pub mod view_input_control_torch;

/// The classes this crate registers with COM, for the test facade (docs/CONTRACT-TESTS.md).
pub mod classes;
mod thread_state;
pub use classes::CLASSES;
