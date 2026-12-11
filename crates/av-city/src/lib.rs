//! av_city: the city of `SimCity` 4 and its managers:
//! City, the occupant, prop, zone and lot configuration managers, the history warehouse, the
//! dispatch manager and the dispatch vehicle view, demolition, ObliterateCity, the traffic
//! network map, TwentyFourHourClock, the city detail manager, BuildingOccupant, the feature
//! manager, the game data registry, the cheat code manager, the missing plugin dialog and data
//! reporter, the fire occupant and the tutorial registry. Carved out of `avenue`
//! (docs/ARCHITECTURE-TARGET.md §1.2, §11.1 S3): the module paths are the ones it had there, and
//! `avenue` re-exports them.
//!
//! The calls it made into the app (`sl`, the av_image factory) go through the static-class slot
//! `ctx().app_statics()` ([`app_statics`]) or the context's SL slots; `rz`, `ids` and `iface`
//! moved to `av_api`. What the city shares with the view input controls above it came along:
//! the occupant filter and view input control COM macros ([`com_macros`]), the query filters'
//! types and helpers ([`query_helpers`]) and the load/save message voids ([`message_voids`]).

pub mod app_statics;
pub mod com_macros;
pub mod message_voids;
pub mod query_helpers;

pub mod building_occupant;
pub mod cheat_code_manager;
pub mod city;
pub mod city2;
pub mod city_detail_manager;
pub mod demolition;
pub mod dispatch_manager;
pub mod dispatch_vehicle_view;
pub mod feature_manager;
pub mod fire_occupant;
pub mod game_data_registry;
pub mod history_warehouse;
pub mod lot_configuration_manager;
pub mod missing_plugin;
pub mod missing_plugin_data_reporter;
pub mod obliterate_city;
pub mod occupant_manager;
pub mod prop_manager;
mod thread_state;
pub mod traffic_network_map;
pub mod tutorial_registry;
pub mod twenty_four_hour_clock;
pub mod zone_manager;
