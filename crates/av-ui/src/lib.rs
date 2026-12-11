//! UI: port of the original game module (sc4plan --prepare).
pub mod budget_ui_expense_win_proc;
pub mod budget_ui_income_win_proc;
pub mod budget_ui_win_proc;
pub mod building_select_win_proc;
pub mod classes;
#[cfg(test)]
mod hud_paint_state_tests;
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
pub mod marked_cell_view;
mod plain_state;
pub mod safe_list_iterator;
pub mod simulator;
pub use classes::CLASSES;
pub mod advisor_popup;
pub mod compass_win_proc;
pub mod credits;
pub mod ctabfilter;
pub mod establish_city_win_proc;
pub mod game_preferences;
pub mod graphs_view_win_proc;
pub mod misc;
pub mod mods_screen;
pub mod my_sim_win_proc;
pub mod news_ticker_win_proc;
pub mod panel_ui_win_proc;
pub mod pick_sim_win_proc;
pub mod progress_screen;
pub mod region_dialogs;
pub mod region_view;
pub mod sub_budget_window;
mod thread_state;
pub mod time_display_mini_window_win_proc;
pub mod tip_of_the_day_win_proc;
pub mod uihtml_hook;
pub mod video_preferences;
pub mod win_advice_list;
pub mod win_alert_border;
pub mod win_animation_recorder;
pub mod win_aura_bar;
pub mod win_bmp_view;
pub mod win_catalog_view;
pub mod win_cheat_code_entry;
pub mod win_ime;
pub mod win_intro_video_screen;
pub mod win_knob;
pub mod win_load_height_field;
pub mod win_map_view;
pub mod win_mini_map;
pub mod win_rci;
pub mod win_region_clouds;
pub mod win_region_screen;
pub mod win_region_view;
pub mod win_snapshot;
pub mod win_splash_screen;
pub mod win_trend_bar;
