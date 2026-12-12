//! Evidence that predates the item-4 packets (audit A8 section 1, grades E and acceptable R).

use super::{Gate, Row};

const fn row(op: &'static str, tests: &'static [&'static str]) -> Row {
    Row { op, tests, gate: Gate::Default }
}

const fn gated(op: &'static str, gate: Gate, tests: &'static [&'static str]) -> Row {
    Row { op, tests, gate }
}

const LIVE_ONLY_REFUSED: &[&str] = &[
    "crates/avenue/src/mod_world/domain.rs::a_deterministic_run_takes_no_command_that_changes_how_it_is_played",
    "crates/av-mods/src/runtime/commands/tests_routing.rs::live_only_commands_are_refused_with_the_matrix_reason_in_a_deterministic_run",
];
const NEEDS_CITY_REFUSED: &[&str] = &["crates/avenue/src/mod_world/domain.rs::city_commands_need_an_open_city"];

pub const EVIDENCE: &[Row] = &[
    // Hooks.
    row(
        "hook:tick",
        &["crates/av-ui/src/simulator/tests_mod_hooks.rs::on_tick_runs_after_each_unpaused_pass_in_load_order"],
    ),
    row(
        "hook:day_ready",
        &[
            "crates/av-e2e/tests/station_queue_e2e.rs::a_bus_stop_queue_survives_save_and_reload_and_leaves_when_bulldozed",
        ],
    ),
    row(
        "hook:month",
        &[
            "crates/av-ui/src/simulator/tests_mod_hooks.rs::the_example_mod_logs_each_month_of_a_headless_run",
            "crates/avenue/src/mod_boot.rs::an_enabled_code_mod_gets_the_month",
        ],
    ),
    row(
        "hook:commute_trip",
        &[
            "crates/av-sim/src/path_finder/tests_find_path_and_route.rs::commute_trip_hook_watches_without_changing_the_searches",
        ],
    ),
    row(
        "hook:vehicle_spawn",
        &["crates/av-automata/src/traffic_automata/tests_vehicle_objects.rs::a_cancelled_spawn_reports_nothing"],
    ),
    row(
        "hook:edge_density",
        &[
            "crates/av-sim/src/path_finder/mod_hooks/tests.rs::declined_tables_fall_back_to_pairs_with_partial_overrides",
        ],
    ),
    row(
        "hook:edge_table",
        &[
            "crates/av-sim/src/path_finder/mod_hooks/tests.rs::an_asymmetric_table_answers_forward_and_its_transpose_reverse",
            "crates/av-mods/tests/edge_table.rs::edge_table_reaches_a_wasm_guest_and_a_zero_length_reply_declines",
        ],
    ),
    row(
        "hook:budget_recalculating",
        &[
            "crates/av-sim/src/budget_simulator/tests_mod_recalc.rs::the_monthly_budget_asks_the_mods_before_recalculating",
        ],
    ),
    row(
        "hook:ordinance_monthly",
        &["crates/av-sim/src/ordinance_simulator.rs::a_mod_gates_prices_and_hears_ordinances"],
    ),
    row(
        "hook:ordinance_available",
        &["crates/av-sim/src/ordinance_simulator.rs::a_mod_gates_prices_and_hears_ordinances"],
    ),
    row(
        "hook:ordinance_changed",
        &["crates/av-sim/src/ordinance_simulator.rs::a_mod_gates_prices_and_hears_ordinances"],
    ),
    row(
        "hook:growth_candidate",
        &["crates/av-sim/src/tract_developer.rs::a_growth_veto_blocks_the_candidate_and_no_subscriber_changes_nothing"],
    ),
    row("hook:city_save_begin", &["crates/av-sim/src/tract_developer.rs::the_save_notice_ends_on_an_early_return"]),
    row("hook:city_save_end", &["crates/av-sim/src/tract_developer.rs::the_save_notice_ends_on_an_early_return"]),
    row("hook:city_opened", &["crates/avenue/src/mod_world/objects.rs::saved_id_survives_save_and_reload"]),
    row(
        "hook:city_closed",
        &["crates/avenue/src/mod_world/objects.rs::identities_open_at_read_and_the_restore_pass_waits_for_the_init"],
    ),
    row("hook:city_saving", &["crates/avenue/src/mod_save.rs::a_mod_record_round_trips_through_the_segment"]),
    row(
        "hook:city_ready",
        &["crates/avenue/src/mod_boot.rs::the_city_hooks_and_the_bridge_seam_follow_the_listening_mods"],
    ),
    row(
        "hook:city_saved",
        &["crates/avenue/src/mod_boot.rs::the_city_hooks_and_the_bridge_seam_follow_the_listening_mods"],
    ),
    row(
        "hook:bridge_far_abutment",
        &[
            "crates/avenue/src/mod_world/bridge.rs::an_answer_the_drag_cannot_hold_places_no_bridge",
            "crates/avenue/src/mod_world/bridge.rs::a_declining_mod_leaves_the_game_walk",
        ],
    ),
    row(
        "hook:ui_action",
        &[
            "crates/avenue/src/mod_world/ui/tests.rs::clicks_on_the_strip_and_the_panel_reach_the_owner_and_the_windows_follow",
        ],
    ),
    row(
        "hook:cheat_code",
        &[
            "crates/av-ui/src/win_cheat_code_entry.rs::a_mod_cheat_is_consumed_and_other_lines_reach_the_game",
            "crates/av-ui/src/simulator/tests_simdate_cheat.rs::a_mod_that_takes_the_line_handles_it",
        ],
    ),
    row(
        "hook:region_button_pressed",
        &["crates/avenue/src/ui_bridge/region.rs::a_mod_button_press_reaches_its_owner_once"],
    ),
    row("hook:confirm_answered", &["crates/avenue/src/ui_bridge/region.rs::a_confirm_answer_clears_the_question"]),
    row(
        "hook:region_opened",
        &["crates/avenue/src/mod_cli.rs::a_region_job_ends_before_the_exit_code_and_its_failure_is_the_code"],
    ),
    row(
        "hook:region_closed",
        &["crates/avenue/src/mod_cli.rs::a_region_job_ends_before_the_exit_code_and_its_failure_is_the_code"],
    ),
    row(
        "hook:cli_command",
        &["crates/avenue/src/mod_cli.rs::a_mod_command_runs_its_job_to_the_end_before_the_exit_code"],
    ),
    row("hook:job_done", &["crates/avenue/src/mod_cli.rs::a_mod_command_runs_its_job_to_the_end_before_the_exit_code"]),
    row("hook:enabled", &["crates/avenue/src/mod_boot.rs::boot_binds_systems_before_enabled"]),
    row(
        "hook:object_changed",
        &[
            "crates/av-sim/src/lot_developer/tests_object_events.rs::start_construction_reports_one_lot_and_one_building",
            "crates/av-sim/src/zone_developer/tests_object_events.rs::delete_lot_reports_removal_once_and_not_while_highlighting",
        ],
    ),
    row("hook:command_receipt", &["crates/avenue/src/mod_world/save.rs::a_refused_autosave_tells_its_requester"]),
    gated(
        "hook:route_cost_transform",
        Gate::Wasm32,
        &["crates/avenue/tests/route_proof.rs::the_pricer_moves_the_time_router_to_b"],
    ),
    gated(
        "hook:route_committed",
        Gate::Wasm32,
        &["crates/avenue/tests/route_proof.rs::the_dashboard_receives_one_notice_for_the_committed_trip"],
    ),
    row(
        "hook:transport_map_palette",
        &[
            "crates/av-mods/tests/transport_map_palette.rs::the_palette_answers_stay_apart_per_mod_in_load_order",
            "crates/avenue/src/mod_world/map_palette.rs::overrides_merge_per_network_in_load_order",
        ],
    ),
    row(
        "hook:system_step",
        &["crates/av-mods/tests/system_binding.rs::an_added_system_steps_once_and_a_replacement_is_never_stepped"],
    ),
    row(
        "hook:interface_messages",
        &["crates/av-mods/tests/interfaces.rs::a_message_sent_in_tick_n_arrives_at_tick_n_plus_1_in_producer_order"],
    ),
    row(
        "hook:grid_pages_changed",
        &["crates/av-mods/tests/grid_pages.rs::grid_pages_changed_lists_only_touched_pages"],
    ),
    row(
        "hook:settings_changed",
        &["crates/av-mods/tests/screen.rs::an_edit_is_saved_read_by_the_mod_and_announced_to_it"],
    ),
    row(
        "hook:disabling",
        &[
            "crates/av-mods/tests/live_paths.rs::with_a_city_the_lifecycle_commands_of_a_toggle_reach_the_queue_in_order",
        ],
    ),
    // Decision sites.
    row("site:CursorType", &["crates/avenue/src/mod_boot.rs::a_booted_mod_answers_the_engine_decision_sites"]),
    // Rule kinds read back through the engine's own policy: a running mod's table (packet P2's test).
    row(
        "rule:PathPriorGroups",
        &[
            "crates/avenue/src/mod_world/tests_rule_effects.rs::a_mods_rule_moves_the_games_reader_and_its_reset_brings_the_original_back",
        ],
    ),
    row(
        "rule:PathPriorCheckTravelTypes",
        &[
            "crates/avenue/src/mod_world/tests_rule_effects.rs::a_mods_rule_moves_the_games_reader_and_its_reset_brings_the_original_back",
        ],
    ),
    // Queries.
    row(
        "query:LedgerLines",
        &["crates/avenue/src/mod_world/domain.rs::a_ledger_transaction_reaches_the_city_budget_under_its_mod"],
    ),
    row(
        "query:TrafficTable",
        &["crates/avenue/src/mod_world/query.rs::the_traffic_tables_read_the_rules_in_force_and_nothing_else"],
    ),
    row(
        "query:BudgetHistory",
        &["crates/avenue/src/mod_world/query.rs::a_budget_history_line_keeps_its_last_twelve_months"],
    ),
    row("query:GridRect", &["crates/avenue/src/mod_world/grids.rs::grid_rect_returns_exactly_the_subrect"]),
    row("query:Grid", &["crates/avenue/src/mod_world/grids.rs::a_map_is_read_once_per_simulation_step"]),
    row(
        "query:ReadModel",
        &["crates/av-mods/tests/interfaces.rs::the_read_model_query_answers_the_latest_revision_from_the_next_tick"],
    ),
    // Commands.
    row(
        "command:Economy::SetLineItemFullExpenses",
        &[
            "crates/av-sim/src/budget_simulator/tests_mod_recalc.rs::a_department_edit_asks_the_mods_once_before_its_lines_are_recalculated",
        ],
    ),
    row(
        "command:Economy::RemoveLineItem",
        &["crates/avenue/src/mod_world.rs::a_mod_removes_a_building_type_line_but_not_a_simulators_line"],
    ),
    row(
        "command:Economy::SetYearToDate",
        &["crates/avenue/src/mod_world/domain.rs::set_year_to_date_sets_the_budget_line"],
    ),
    row("command:Economy::SetYearToDate#refused", NEEDS_CITY_REFUSED),
    row(
        "command:Economy::PostLedger",
        &["crates/avenue/src/mod_world/domain.rs::a_ledger_transaction_reaches_the_city_budget_under_its_mod"],
    ),
    row("command:Economy::PostLedger#refused", NEEDS_CITY_REFUSED),
    row(
        "command:Economy::SetTransientCapRelief",
        &["crates/avenue/src/mod_world/domain.rs::cap_relief_moves_the_iht_cap_supply_until_the_city_closes"],
    ),
    row("command:Economy::SetTransientCapRelief#refused", NEEDS_CITY_REFUSED),
    row(
        "command:Economy::SetDemandCapRelief",
        &["crates/avenue/src/mod_world/domain.rs::demand_cap_relief_moves_only_the_named_demand"],
    ),
    row("command:Economy::SetDemandCapRelief#refused", NEEDS_CITY_REFUSED),
    row(
        "command:WorldEdit::FoundCity",
        &["crates/avenue/src/mod_world/domain.rs::found_city_founds_the_open_tile_once"],
    ),
    row("command:WorldEdit::FoundCity#refused", NEEDS_CITY_REFUSED),
    row(
        "command:WorldEdit::BeginBulk",
        &[
            "crates/avenue/src/mod_world/domain.rs::a_bracket_founds_before_it_builds",
            "crates/avenue/src/mod_world/bulk.rs::a_bracket_holds_its_owners_commands_until_its_end",
        ],
    ),
    row(
        "command:WorldEdit::EndBulk",
        &[
            "crates/avenue/src/mod_world/domain.rs::a_bracket_founds_before_it_builds",
            "crates/avenue/src/mod_world/bulk.rs::a_bracket_holds_its_owners_commands_until_its_end",
        ],
    ),
    row(
        "command:Lots::PlaceZoneCells",
        &["crates/avenue/src/mod_world/domain.rs::a_replay_bracket_places_its_lots_in_the_city_it_founds"],
    ),
    row(
        "command:Storage::SetAttachment",
        &["crates/avenue/src/mod_world/objects.rs::a_lot_attachment_set_inside_a_mod_call_survives_save_and_reload"],
    ),
    row(
        "command:Storage::ClearAttachment",
        &[
            "crates/av-mods/src/runtime/commands/tests_routing.rs::attachments_are_capped_declared_and_cleared_through_storage",
        ],
    ),
    row(
        "command:Storage::RequestAutoSave",
        &["crates/avenue/src/mod_world/save.rs::a_second_request_within_ten_seconds_is_not_saved"],
    ),
    row("command:Storage::RequestAutoSave#refused", LIVE_ONLY_REFUSED),
    row(
        "command:Region::SpawnRegionJob",
        &["crates/avenue/src/mod_cli.rs::a_region_job_ends_before_the_exit_code_and_its_failure_is_the_code"],
    ),
    row("command:Region::SpawnRegionJob#refused", LIVE_ONLY_REFUSED),
    row(
        "command:Camera::SetRenderHint",
        &[
            "crates/avenue/src/mod_world.rs::a_cas_strength_hint_reaches_the_sharpening",
            "crates/avenue/src/mod_world.rs::an_anisotropy_hint_reaches_the_sampler_level",
        ],
    ),
    row(
        "command:Camera::SetMode",
        &[
            "crates/avenue/src/mod_world/visuals.rs::the_free_camera_sets_the_renderers_view_limits_and_classic_clears_them",
        ],
    ),
    row(
        "command:Camera::SetLens",
        &[
            "crates/avenue/src/mod_world/visuals.rs::the_free_camera_sets_the_renderers_view_limits_and_classic_clears_them",
        ],
    ),
    row(
        "command:Camera::SetSunPath",
        &["crates/avenue/src/mod_world/visuals.rs::a_mod_sun_path_replaces_the_games_sun_by_the_hour"],
    ),
    row(
        "command:Ui::RegisterPanel",
        &[
            "crates/avenue/src/mod_world/ui/tests.rs::clicks_on_the_strip_and_the_panel_reach_the_owner_and_the_windows_follow",
        ],
    ),
    row(
        "command:Ui::RegisterToolbarButton",
        &[
            "crates/avenue/src/mod_world/ui/tests.rs::clicks_on_the_strip_and_the_panel_reach_the_owner_and_the_windows_follow",
        ],
    ),
    row(
        "command:Ui::SetPanelOpen",
        &[
            "crates/avenue/src/mod_world/ui/tests.rs::clicks_on_the_strip_and_the_panel_reach_the_owner_and_the_windows_follow",
        ],
    ),
    row(
        "command:Ui::ShowToast",
        &["crates/avenue/src/mod_world/ui/tests.rs::the_banner_shows_each_toast_for_its_seconds"],
    ),
    row(
        "command:Ui::RegisterRegionButton",
        &["crates/avenue/src/ui_bridge/region.rs::a_mod_button_press_reaches_its_owner_once"],
    ),
    row("command:Ui::ShowConfirm", &["crates/avenue/src/ui_bridge/region.rs::a_confirm_answer_clears_the_question"]),
    row(
        "command:Rules::Set",
        &["crates/avenue/src/mod_world/rules.rs::the_later_owner_wins_per_kind_and_resets_fall_back"],
    ),
    row(
        "command:Rules::Reset",
        &["crates/avenue/src/mod_world/rules.rs::the_later_owner_wins_per_kind_and_resets_fall_back"],
    ),
    row(
        "command:Rules::ResetAll",
        &["crates/avenue/src/mod_world/rules.rs::the_later_owner_wins_per_kind_and_resets_fall_back"],
    ),
    // Runtime-owned state (grade R): the runtime is the call site.
    row("command:Ui::SetSetting", &["crates/av-mods/tests/v2.rs::revision_changes_on_setting_write"]),
    row(
        "command:Interface::Send",
        &["crates/av-mods/tests/interfaces.rs::a_message_sent_in_tick_n_arrives_at_tick_n_plus_1_in_producer_order"],
    ),
    row(
        "command:Interface::Publish",
        &["crates/av-mods/tests/interfaces.rs::a_read_model_is_visible_only_from_the_next_tick"],
    ),
    row("command:Export::WriteFile", &["crates/av-mods/tests/v2.rs::an_export_lands_in_the_mods_own_folder"]),
    row("command:Export::WriteFile#refused", LIVE_ONLY_REFUSED),
    row(
        "command:Log::Info",
        &[
            "crates/av-mods/src/runtime/commands/tests_routing.rs::a_log_line_needs_no_capability_and_stays_in_the_mods_log",
        ],
    ),
    row(
        "command:Log::Warn",
        &[
            "crates/av-mods/src/runtime/commands/tests_routing.rs::a_log_line_needs_no_capability_and_stays_in_the_mods_log",
        ],
    ),
    row("command:Batch", &["crates/av-mods/tests/v2.rs::a_batch_applies_in_order_within_its_caps"]),
    row(
        "command:Cheat::Register",
        &["crates/av-ui/src/win_cheat_code_entry.rs::a_mod_cheat_is_consumed_and_other_lines_reach_the_game"],
    ),
    // The refusal side of the live-only commands whose effect is packet P2's.
    row("command:Env::SetSimSpeed#refused", LIVE_ONLY_REFUSED),
    row("command:Env::SetPaused#refused", LIVE_ONLY_REFUSED),
    row("command:Env::SetTimeOfDay#refused", LIVE_ONLY_REFUSED),
    row("command:Env::SetDate#refused", LIVE_ONLY_REFUSED),
    row("command:Env::StepTimePassage#refused", LIVE_ONLY_REFUSED),
    row("command:Tool::Arm#refused", LIVE_ONLY_REFUSED),
    row("command:Tool::Disarm#refused", LIVE_ONLY_REFUSED),
    row("command:Region::OpenCity#refused", LIVE_ONLY_REFUSED),
    // Provider operations and slots.
    row(
        "provider:provider.traffic.routes@1.open",
        &["crates/av-mods/tests/provider_instance.rs::one_instantiation_serves_many_passes"],
    ),
    row(
        "provider:provider.traffic.routes@1.publish",
        &["crates/av-mods/tests/provider_instance.rs::one_instantiation_serves_many_passes"],
    ),
    row(
        "provider:provider.traffic.routes@1.solve",
        &["crates/av-mods/tests/provider_instance.rs::one_instantiation_serves_many_passes"],
    ),
    row(
        "provider:provider.traffic.routes@1.continue",
        &["crates/av-mods/tests/provider_instance.rs::a_pending_solve_waits_with_its_cursor"],
    ),
    row(
        "provider:provider.economy.demand@1.modifiers",
        &["crates/av-mods/tests/slot_call.rs::economy_slot_reaches_only_its_owner"],
    ),
    row(
        "slot:economy.demand@1",
        &["crates/av-sim/src/demand_simulator/tests_demand_slot.rs::an_owned_slot_sets_the_answered_modifiers"],
    ),
    gated(
        "slot:traffic.routes@1",
        Gate::Wasm32,
        &["crates/avenue/tests/route_proof.rs::the_time_router_commits_a_and_again_after_a_reload"],
    ),
];

/// Operations whose only evidence above is gated: a plain `cargo test` never shows their effect. None is left: packet
/// P3 closed the region query (`p3.rs`).
pub const KNOWN_GAPS: &[&str] = &[];
