//! av_view: the city view of `SimCity` 4 and its tools:
//! View3DWin, the ViewInputControl* tools (city scroll, city situations, demolish,
//! dispatch, flora, game of life, label, level terrain, place lot, query, sign/label demolish,
//! sign, terrain scrubber, toll booth, zone), the lot configuration editor and the network lot
//! editor. Carved out of `avenue` (docs/ARCHITECTURE-TARGET.md §1.2, §11.1 S3): the module paths
//! are the ones it had there, and `avenue` re-exports them.
//!
//! The calls it made into the app (`sl`, the dialog services, the key accelerator loader, the
//! platform's compose) go through the static-class slot `ctx().app_statics()`
//! ([`app_statics`]); `rz`, `ids` and `iface` moved to `av_api`, and what it shares with the city
//! (COM macros, query helpers, message voids) to `av_city`.

#[macro_use]
mod plain_state;
pub mod app_statics;
mod com_macros;

/// Host-registered seams of the city view (key configs besides the game's own).
pub mod extension_seams;
pub mod lot_configuration_editor;
pub mod network_lot_editor;
mod thread_state;
pub mod view3_d_win;
pub mod view_input_control_city_scroll;
pub mod view_input_control_city_situations;
pub mod view_input_control_demolish;
pub mod view_input_control_dispatch;
pub mod view_input_control_flora;
pub mod view_input_control_game_of_life;
pub mod view_input_control_label_tool;
pub mod view_input_control_level_terrain;
pub mod view_input_control_place_lot;
pub mod view_input_control_query;
pub mod view_input_control_sign_label_demolish;
pub mod view_input_control_sign_tool;
pub mod view_input_control_terrain_scrubber;
pub mod view_input_control_toll_booth;
pub mod view_input_control_zone;
