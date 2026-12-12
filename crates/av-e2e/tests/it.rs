//! Every integration test of this crate in one binary (autotests = false in Cargo.toml); a new tests/<name>.rs
//! must be listed here (`every_test_file_is_listed` fails otherwise). `tests/common/` is a helper module that
//! each test file using it declares.

// Each test file declares the shared helper module it uses, so in this one-binary harness the helper is
// loaded once per test file that needs it.
#![allow(clippy::duplicate_mod)]

#[path = "areas_budget.rs"]
mod areas_budget;
#[path = "areas_city.rs"]
mod areas_city;
#[path = "areas_more.rs"]
mod areas_more;
#[path = "audio_mute_determinism.rs"]
mod audio_mute_determinism;
#[path = "avenue_giant_city_stress.rs"]
mod avenue_giant_city_stress;
#[path = "avenue_industrial_and_transit_empire.rs"]
mod avenue_industrial_and_transit_empire;
#[path = "avenue_save_roundtrip_parity.rs"]
mod avenue_save_roundtrip_parity;
#[path = "avenue_skyscrapers_and_services.rs"]
mod avenue_skyscrapers_and_services;
#[path = "big_city.rs"]
mod big_city;
#[path = "big_city_bulldoze_block.rs"]
mod big_city_bulldoze_block;
#[path = "big_city_neighbor_connections.rs"]
mod big_city_neighbor_connections;
#[path = "big_city_police_unfunded.rs"]
mod big_city_police_unfunded;
#[path = "big_city_policy_readback.rs"]
mod big_city_policy_readback;
#[path = "big_city_power_cut.rs"]
mod big_city_power_cut;
#[path = "big_city_reload_determinism.rs"]
mod big_city_reload_determinism;
#[path = "big_city_services_counts.rs"]
mod big_city_services_counts;
#[path = "big_city_summary_counts.rs"]
mod big_city_summary_counts;
#[path = "big_city_tax_hike.rs"]
mod big_city_tax_hike;
#[path = "big_city_utilities_numbers.rs"]
mod big_city_utilities_numbers;
#[path = "bond_consistency.rs"]
mod bond_consistency;
#[path = "bulldoze_lot.rs"]
mod bulldoze_lot;
#[path = "catalog_plop_all_menus.rs"]
mod catalog_plop_all_menus;
#[path = "crawl.rs"]
mod crawl;
#[path = "dept_funding_efficiency.rs"]
mod dept_funding_efficiency;
#[path = "edge_cases_advisors_html_and_offers.rs"]
mod edge_cases_advisors_html_and_offers;
#[path = "edge_cases_airports_and_highways.rs"]
mod edge_cases_airports_and_highways;
#[path = "edge_cases_budget_funding_and_bonds.rs"]
mod edge_cases_budget_funding_and_bonds;
#[path = "edge_cases_city_archetypes_utilities.rs"]
mod edge_cases_city_archetypes_utilities;
#[path = "edge_cases_complex_city_transitions.rs"]
mod edge_cases_complex_city_transitions;
#[path = "edge_cases_day_night_and_cheats.rs"]
mod edge_cases_day_night_and_cheats;
#[path = "edge_cases_disasters_and_recovery.rs"]
mod edge_cases_disasters_and_recovery;
#[path = "edge_cases_emergencies_dispatch_strikes.rs"]
mod edge_cases_emergencies_dispatch_strikes;
#[path = "edge_cases_highways_monorail_shortcuts.rs"]
mod edge_cases_highways_monorail_shortcuts;
#[path = "edge_cases_mysim_and_modes.rs"]
mod edge_cases_mysim_and_modes;
#[path = "edge_cases_neighbor_connections.rs"]
mod edge_cases_neighbor_connections;
#[path = "edge_cases_options_credits_and_modals.rs"]
mod edge_cases_options_credits_and_modals;
#[path = "edge_cases_region_management_and_ui.rs"]
mod edge_cases_region_management_and_ui;
#[path = "edge_cases_render_textures_and_zooms.rs"]
mod edge_cases_render_textures_and_zooms;
#[path = "edge_cases_terrain_bridges_and_tools.rs"]
mod edge_cases_terrain_bridges_and_tools;
#[path = "edge_cases_tunnels_and_elevation.rs"]
mod edge_cases_tunnels_and_elevation;
#[path = "edge_cases_two_year_city_stress.rs"]
mod edge_cases_two_year_city_stress;
#[path = "edge_cases_underground_and_views.rs"]
mod edge_cases_underground_and_views;
#[path = "edge_cases_water_ports_ferries_ships.rs"]
mod edge_cases_water_ports_ferries_ships;
#[path = "fire_disaster_burns.rs"]
mod fire_disaster_burns;
#[path = "flow.rs"]
mod flow;
#[path = "found_by_ui_then_save.rs"]
mod found_by_ui_then_save;
#[path = "growth_determinism.rs"]
mod growth_determinism;
#[path = "landfill_takes_garbage.rs"]
mod landfill_takes_garbage;
#[path = "lot_configuration_after_load.rs"]
mod lot_configuration_after_load;
#[path = "mayor_rating_services.rs"]
mod mayor_rating_services;
#[path = "mod_app_commands_e2e.rs"]
mod mod_app_commands_e2e;
#[path = "mod_input_e2e.rs"]
mod mod_input_e2e;
#[path = "mod_ops_city_e2e.rs"]
mod mod_ops_city_e2e;
#[path = "mods_perf_e2e.rs"]
mod mods_perf_e2e;
#[path = "mysim_and_vehicles_under_demolition.rs"]
mod mysim_and_vehicles_under_demolition;
#[path = "network_tool_cancel_states.rs"]
mod network_tool_cancel_states;
#[path = "networks_crossings_and_te.rs"]
mod networks_crossings_and_te;
#[path = "official_wasm_mods_e2e.rs"]
mod official_wasm_mods_e2e;
#[path = "official_wasm_public_e2e.rs"]
mod official_wasm_public_e2e;
#[path = "ordinance_cost_month.rs"]
mod ordinance_cost_month;
#[path = "park_raises_land_value.rs"]
mod park_raises_land_value;
#[path = "pipe_under_road.rs"]
mod pipe_under_road;
#[path = "place_lot_building.rs"]
mod place_lot_building;
#[path = "player_full_session.rs"]
mod player_full_session;
#[path = "plop_blocked.rs"]
mod plop_blocked;
#[path = "plop_cost_from_exemplar.rs"]
mod plop_cost_from_exemplar;
#[path = "plop_ploppable_kinds.rs"]
mod plop_ploppable_kinds;
#[path = "pollution_falls_after_plant.rs"]
mod pollution_falls_after_plant;
#[path = "power_line_build.rs"]
mod power_line_build;
#[path = "power_plant_removed.rs"]
mod power_plant_removed;
#[path = "puzzle_piece_te_hover.rs"]
mod puzzle_piece_te_hover;
#[path = "qa_record_smoke.rs"]
mod qa_record_smoke;
#[path = "region_exit_reenter.rs"]
mod region_exit_reenter;
#[path = "road_over_zone.rs"]
mod road_over_zone;
#[path = "roads.rs"]
mod roads;
#[path = "ruleset_scenario_e2e.rs"]
mod ruleset_scenario_e2e;
#[path = "save_compat_stamp.rs"]
mod save_compat_stamp;
#[path = "save_compat_stamp_hooks.rs"]
mod save_compat_stamp_hooks;
#[path = "second_author.rs"]
mod second_author;
#[path = "speed_keys.rs"]
mod speed_keys;
#[path = "station_queue_e2e.rs"]
mod station_queue_e2e;
#[path = "templates.rs"]
mod templates;
#[path = "terrain_lower_and_level.rs"]
mod terrain_lower_and_level;
#[path = "tie_order_kensington.rs"]
mod tie_order_kensington;
#[path = "time.rs"]
mod time;
#[path = "tool_cancel.rs"]
mod tool_cancel;
#[path = "traffic_congestion_on_roads.rs"]
mod traffic_congestion_on_roads;
#[path = "traffic_cut_road.rs"]
mod traffic_cut_road;
#[path = "traffic_worker.rs"]
mod traffic_worker;
#[path = "trees_brush.rs"]
mod trees_brush;
#[path = "ui_chaos_input_stress.rs"]
mod ui_chaos_input_stress;
#[path = "ui_graphs_dataviews_region_dialogs.rs"]
mod ui_graphs_dataviews_region_dialogs;
#[path = "vanilla_parity.rs"]
mod vanilla_parity;
#[path = "water_tower_removed.rs"]
mod water_tower_removed;
#[path = "zone_costs.rs"]
mod zone_costs;
#[path = "zone_dezone.rs"]
mod zone_dezone;

#[test]
fn every_test_file_is_listed() {
    let src = include_str!("it.rs");
    let manifest = include_str!("../Cargo.toml");
    for e in std::fs::read_dir("tests").unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        // A file Cargo.toml builds as its own `[[test]]` target is not a module of this one.
        if let Some(stem) = name.strip_suffix(".rs")
            && stem != "it"
            && !manifest.contains(&format!("path = \"tests/{name}\""))
        {
            assert!(src.contains(&format!("mod {stem};")), "tests/{name} is not listed in tests/it.rs");
        }
    }
}
#[path = "original_paused_round_trip.rs"]
mod original_paused_round_trip;
#[path = "original_save_records.rs"]
mod original_save_records;
#[path = "sim_budget_bonds_ordinances.rs"]
mod sim_budget_bonds_ordinances;
#[path = "sim_budget_taxes_departments.rs"]
mod sim_budget_taxes_departments;
#[path = "sim_demand_development.rs"]
mod sim_demand_development;
#[path = "sim_demand_rci.rs"]
mod sim_demand_rci;
#[path = "sim_disaster_fire.rs"]
mod sim_disaster_fire;
#[path = "sim_disaster_managers.rs"]
mod sim_disaster_managers;
#[path = "sim_growth_zones.rs"]
mod sim_growth_zones;
#[path = "sim_landfill_capacity.rs"]
mod sim_landfill_capacity;
#[path = "sim_long_run_budget.rs"]
mod sim_long_run_budget;
#[path = "sim_long_run_city.rs"]
mod sim_long_run_city;
#[path = "sim_pollution_land_value.rs"]
mod sim_pollution_land_value;
#[path = "sim_ports_zones.rs"]
mod sim_ports_zones;
#[path = "sim_power_grid.rs"]
mod sim_power_grid;
#[path = "sim_power_plants.rs"]
mod sim_power_plants;
#[path = "sim_services_coverage.rs"]
mod sim_services_coverage;
#[path = "sim_services_funding.rs"]
mod sim_services_funding;
#[path = "sim_terrain_edits.rs"]
mod sim_terrain_edits;
#[path = "sim_terrain_water.rs"]
mod sim_terrain_water;
#[path = "sim_traffic_maps.rs"]
mod sim_traffic_maps;
#[path = "sim_traffic_network.rs"]
mod sim_traffic_network;
#[path = "sim_water_empty_city.rs"]
mod sim_water_empty_city;
#[path = "sim_water_network.rs"]
mod sim_water_network;
#[path = "soak_and_corruption.rs"]
mod soak_and_corruption;
#[path = "wasm_only_profile_e2e.rs"]
mod wasm_only_profile_e2e;
