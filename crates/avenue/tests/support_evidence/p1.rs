//! Packets P1, P1b and P1c (audit A8 section 2): hooks, decision sites and provider close and cancel.

use super::{Gate, Row};

const SITES: &[&str] = &[
    "crates/avenue/src/mod_boot/tests_decision_sites.rs::a_booted_mod_moves_every_engine_decision_site_and_release_restores_the_game",
];

const fn row(op: &'static str, tests: &'static [&'static str]) -> Row {
    Row { op, tests, gate: Gate::Default }
}

pub const EVIDENCE: &[Row] = &[
    row("site:PortStageSwap", SITES),
    row("site:GrowthSideBonus", SITES),
    row("site:PriorRebuildCell", SITES),
    row("site:AccidentFirstCheck", SITES),
    row("site:AccidentProbability", SITES),
    row("site:GrowthReplaceOccupied", SITES),
    row("site:IntersectionTabStep", SITES),
    row("site:BridgeObstruction", SITES),
    row(
        "provider:provider.traffic.routes@1.close",
        &["crates/av-mods/tests/provider_close.rs::a_close_reaches_the_guest_and_the_next_open_starts_a_new_instance"],
    ),
    row(
        "provider:provider.traffic.routes@1.cancel",
        &["crates/av-mods/tests/provider_close.rs::a_cancel_reaches_the_guest_with_the_solves_sequence"],
    ),
    row("site:ThumbnailRowEnd", SITES),
    row(
        "hook:vehicle_despawn",
        &[
            "crates/av-automata/src/traffic_automata/tests_mod_traffic_hooks.rs::a_removed_vehicle_reaches_the_despawn_listener_once",
        ],
    ),
    row(
        "hook:vehicle_keep_alive",
        &[
            "crates/av-automata/src/traffic_automata/tests_mod_traffic_hooks.rs::a_keep_alive_answer_keeps_a_vehicle_the_lifespan_would_release",
        ],
    ),
    row(
        "hook:vehicle_path",
        &[
            "crates/av-automata/src/traffic_automata/tests_mod_traffic_hooks.rs::a_path_answer_is_the_path_the_vehicle_takes",
        ],
    ),
    row(
        "hook:traffic_network",
        &[
            "crates/av-automata/src/traffic_automata/tests_mod_traffic_hooks.rs::the_city_load_hands_the_road_network_with_each_tiles_kind",
        ],
    ),
    row(
        "hook:traffic_frame",
        &[
            "crates/av-automata/src/traffic_automata/tests_mod_traffic_hooks.rs::the_frame_and_draw_cars_of_a_mod_are_the_cars_drawn",
        ],
    ),
    row(
        "hook:traffic_draw",
        &[
            "crates/av-automata/src/traffic_automata/tests_mod_traffic_hooks.rs::the_frame_and_draw_cars_of_a_mod_are_the_cars_drawn",
        ],
    ),
    row(
        "hook:trip_goal_cost",
        &[
            "crates/av-sim/src/path_finder/mod_hooks/tests_goal_cost.rs::a_goal_cost_answer_is_the_trip_length_the_search_keeps",
        ],
    ),
    row(
        "hook:lot_developed",
        &[
            "crates/av-sim/src/tract_developer/tests_lot_developed.rs::a_redevelopment_tells_the_lot_developed_listener_once",
        ],
    ),
    row(
        "hook:key",
        &["crates/av-e2e/tests/mod_input_e2e.rs::a_key_the_mod_consumes_never_reaches_the_game_and_a_passed_key_does"],
    ),
    row(
        "hook:mouse_input",
        &[
            "crates/av-e2e/tests/mod_input_e2e.rs::a_wheel_turn_the_mod_consumes_never_zooms_the_view_and_a_passed_one_does",
        ],
    ),
    row(
        "hook:camera_input",
        &["crates/av-e2e/tests/mod_input_e2e.rs::the_camera_mods_frame_answer_moves_the_city_views_camera"],
    ),
];

pub const KNOWN_GAPS: &[&str] = &[];
