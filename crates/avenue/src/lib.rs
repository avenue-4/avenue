//! The `SimCity` 4 application crate: start-up, the core app object and its system services, resources, INI and preferences, messages and idle handling, the COM directors, the main window app, and the UI and library pieces needed before a city exists.
//! It began as the skeleton of the boot plan, with types and signatures first and bodies filled in card by card, one card per group of files. What remains is what `tools/sc4done.py` reports.
//! Rules every card follows:
//! - each function records the reference behaviour it implements;
//! - cross-card calls go through the signatures defined here, and a card does not edit another card's files (ask the orchestrator instead);
//! - services are reached through `av_iface::prelude::ctx().service_any::<T>(SID, IID)`, the `sl::*` getters for the shared globals, `av_base::Framework::current()` for the framework, and its `com()` for COM access;
//! - a class the boot creates that has no port yet is created as [`not_ported`] (documented, logged), never silently skipped.
//!   Module map:
//! - app core: `app::{core, pre_init, dirs, services, init, prefs, ctrl_font}`
//! - app registration (`app::reg`), and the resource manager stand-in with the DB segments it registers (`Persist` is not ported yet): `res`
//! - start-up: `start`
//! - COM directors: `com_director`, `com_director2`
//! - main window app: `win_app`
//! - regions, nations and thumbnails: `region` (the `av_region` crate, re-exported here)
//! - UI: `ui::{splash, win_text, win_gen_transparent}` (the region screen is `av_ui::win_region_screen`)
//! - library accessors, strings and utilities: `sl`; font styling: `font_style`
//! - game data registry, feature manager, tutorial registry, render properties and missing plugin data reporter: one module each.

// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::cheat_code_manager;
pub mod gimex_factory;
pub mod gimex_rw;
pub mod persist_serializer;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::glyph_texture_manager;
pub mod db_sdf_record;
pub mod db_sdf_segment;
pub mod db_segment;
pub mod db_segment_write;
pub mod sl_token;
pub mod win_spy;
pub mod win_spy_panels;
// moved to av_api (step 3a); callers move in step 6
pub use av_iface::ids;
// moved to av_api (step 3a); callers move in step 6
pub use av_iface::iface;
pub mod canvas_mode;
/// Exists only in Avenue: deterministic-mode city loads and takeover (test kernel, K8).
pub mod determinism;
pub mod headless;
pub mod intro_movie;
pub mod mac_display;
pub mod mac_display_modes;
pub mod not_ported;
/// Exists only in Avenue: what the app asks of the OS (display modes, video memory, alert), one
/// file per OS.
pub mod os;
pub mod platform;
/// Exists only in Avenue: the opt-in hook of the game binary's test build (av_test's sc4game).
pub mod shot_hook;
pub mod test_hooks;
// moved to av_api (step 3a); callers move in step 6
/// Exists only in Avenue: the mod system's boot (docs/ARCHITECTURE.md, "Mods").
pub mod mod_boot;
pub mod mod_save;
pub mod mod_world;
/// Exists only in Avenue: region backups before mods that break original saves.
pub mod region_backup;
pub mod sl;

pub mod app;
pub mod com;
pub mod com_director;
pub mod com_director2;
// moved to av_region (step 3a); callers move in step 6
pub use ::av_region::region;
pub mod res;
pub mod start;
pub mod ui;
pub mod win_app;

// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::feature_manager;
pub mod font_style;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::game_data_registry;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::missing_plugin;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::render_properties;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::tutorial_registry;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::animation_coordinator;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::animation_tick_manager;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::model_sort;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::city;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::city_detail_manager;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::config_rule_manager;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::demolition;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::fire_occupant;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::history_warehouse;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::lighting_manager;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::lot_configuration_editor;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::lot_configuration_manager;
pub mod misc;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::missing_plugin_data_reporter;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::model_maker_utils;
// moved to av_region (step 3a); callers move in step 6
pub use ::av_region::nation;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::obliterate_city;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::occupant_manager;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::prop_manager;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::rule_parser;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::twenty_four_hour_clock;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::render_3d;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::traffic_network_map;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view3_d_win;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_city_scroll;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_demolish;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_dispatch;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_game_of_life;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_label_tool;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_level_terrain;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_place_lot;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_query;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_sign_label_demolish;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_sign_tool;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_toll_booth;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::zone_manager;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::building_occupant;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::dispatch_vehicle_view;
/// `MarkedCellView` lives in av_ui (its WinMapView builds one); the app's paths keep working.
pub use ::av_ui::marked_cell_view;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::model_background_loader;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_flora;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_terrain_scrubber;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_city_situations;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::view_input_control_zone;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::city2;
// moved to av_city (step 3a); callers move in step 6
pub use ::av_city::dispatch_manager;
// moved to av_view (step 3a); callers move in step 6
pub use ::av_view::network_lot_editor;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::camera_control;
/// Mac trackpad gestures on the city view (platform input divergence).
pub mod trackpad;
/// Exists only in Avenue: the HTML HUD's host side, enabled by the `blitz-ui` feature and the
/// `AVENUE_HTML_UI` setting.
#[cfg(feature = "blitz-ui")]
pub mod ui_bridge;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::model_maker;
// moved to av_render (step 3a); callers move in step 6
pub use ::av_render::view_utilities;
/// Test kernel: city state dump in the e2e format and its invariants (not a port of the original).
pub mod city_dump;
/// Exists only in Avenue: the city read cell by cell for maps (used by the QA tools' `city_map` and
/// the HTML HUD's minimap).
pub mod map_data;
/// Exists only in Avenue: connects the neighbour-tile region backdrop (`av_render::region_scene`) to the live city.
pub(crate) mod region_backdrop;

/// Writes one line to the standard error stream, as `eprintln!` does, except that a failed write is dropped instead
/// of panicking. The launcher reads the game's output through a pipe; once the launcher is closed that pipe is gone,
/// and a log line must never take the running city down with it.
#[macro_export]
macro_rules! log_line {
    ($($arg:tt)*) => {
        $crate::write_line(&mut ::std::io::stderr(), ::std::format_args!($($arg)*))
    };
}

/// Writes `args` and a line break to `out`, ignoring a failure to write (see [`log_line!`]).
pub fn write_line(out: &mut impl std::io::Write, args: std::fmt::Arguments<'_>) {
    let _ = writeln!(out, "{args}");
}

/// The build of this release shown in the window title: raised by one with each round of fixes and improvements,
/// so a report names the exact build the player runs.
pub const BUILD_NUMBER: u32 = 5;

/// The title of the game window: the product name, the `avenue` package version and the [`BUILD_NUMBER`].
pub fn window_title() -> String {
    format!("Avenue 4 Rust Edition v{} (build {})", env!("CARGO_PKG_VERSION"), BUILD_NUMBER)
}

/// Tests of carved-out code that need the app (step 3a).
#[cfg(test)]
mod carved_tests;
#[cfg(test)]
mod log_line_tests;
mod thread_state;
#[cfg(test)]
mod window_title_tests;

// The COM macros of the filters and view input controls moved to av_city (step 3a).
pub use ::av_city::{sc4app_view_input_control_faces, sc4app_view_input_control_into_rc};

pub use app::Application;
pub use win_app::WinApp;
