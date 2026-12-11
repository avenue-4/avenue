pub mod active_fire_occupant_filter;
pub mod cell_key;
pub mod classes;
pub mod command;
pub mod command_support;
pub mod construction_occupant;
pub mod db_segment_packed_file;
pub mod demand;
pub mod exemplar_reader;
pub mod file_change_notification;
pub mod foundation_model;
pub mod foundation_occupant;
pub mod geometry_utilities;
pub mod glyph_texture_manager;
pub mod interpret_entry;
pub mod limit_timer;
pub mod linear_random_iterator;
pub mod load_save;
pub mod load_save_help;
pub mod load_save_help_extra;
pub mod load_save_region_view_thumbnail;
pub mod lot_base_texture_occupant;
pub mod lot_retaining_wall_model;
pub mod lot_retaining_wall_occupant;
pub mod lua_help;
pub mod mac_cursor;
pub mod map_utilities;
pub mod model_reg_effects;
pub mod occupant;
pub mod occupant_filter;
pub mod placeable_object;
pub mod placement_scene;
pub mod primitive_pool;
pub mod prop_occupant;
pub mod property;
pub mod pylon_occupant;
pub mod pylon_occupant_com;
pub mod quad_grid;
pub mod quad_tree;
pub mod remove_unnecessary_floating_point_digits;
pub mod response_curve;
pub mod sc_res_exemplar;
pub mod sc_res_exemplar_factory;
pub mod script_service_resource_factory;
pub mod send_message_a;
pub mod signpost_occupant;
pub mod sim_grid;
pub mod sl_accessor;
pub mod sl_buffer;
pub mod sl_cursor;
pub mod sl_rand_gen;
pub mod sl_string;
pub mod sl_win_location_saver;
pub mod spiral_iterator;
pub mod string_detokenizer;
pub mod su_bitmaps;
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static RULES: Mutex<()> = Mutex::new(());

    /// Rule values published for one test: the published snapshot is one per process, so the tests that publish (or
    /// pin the original) take turns, and the original comes back when the guard drops.
    pub(crate) struct PublishedRules {
        _turn: MutexGuard<'static, ()>,
    }

    impl Drop for PublishedRules {
        fn drop(&mut self) {
            framework::extension::rules::reset();
        }
    }

    /// Publishes `rules` until the guard drops.
    pub(crate) fn publish_rules(rules: framework::extension::RuleSet) -> PublishedRules {
        let turn = RULES.lock().unwrap_or_else(PoisonError::into_inner);
        framework::extension::rules::publish(rules);
        PublishedRules { _turn: turn }
    }
}
#[cfg(test)]
mod test_view_utilities;
pub mod text_decal_occupant;
pub mod texture_util;
mod thread_state;
pub mod transplant_serializer;
pub mod utility;
pub mod view_input_control;
pub mod write_entry;

pub use classes::CLASSES;
pub use response_curve::ResponseCurve;
pub use sim_grid::{SimGrid, SimGridValue};
