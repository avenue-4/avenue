//! `Automata`: port of the original game module (sc4plan --prepare).
#[macro_use]
mod plain_state;
pub mod active_fire_occupant_filter;
pub mod active_toxic_occupant_filter;
pub mod aircraft;
pub mod airplane;
pub mod ambulance;
pub mod automata;
pub mod automata_com_director;
pub mod automata_controller;
pub mod automata_leaves;
pub mod automata_scripts;
pub mod blimp;
pub mod bus;
pub mod carjacked_vehicle;
pub mod city_situation_manager;
pub mod compressed_route_reader;
pub mod emergency_vehicle;
pub mod fire_truck;
pub mod getaway_van;
pub mod helicopter;
pub mod html_link_handler;
pub mod manager_leaves;
pub mod mass_transit_train;
pub mod mayor_limo;
pub mod mod_cars_view;
pub mod mod_hooks;
pub mod no_fade;
pub mod operator;
pub mod path_info;
pub mod path_info_view;
pub mod patrol_car;
pub mod pedestrian;
pub mod riot_police;
pub mod sim_fire_crew;
pub mod situation_ui_image_win_proc;
pub mod tank;
mod thread_state;
pub mod traffic_automata;
pub mod trailer_vehicle;
pub mod train;
pub mod vehicle;
pub mod view_input_control_automata_debug;
pub mod view_input_control_player_drive;
pub mod watercraft;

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
