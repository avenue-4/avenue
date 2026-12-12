//! Packet P2 (audit A8 section 2): rule kinds and presentation or live commands at host level. Move an id from
//! `KNOWN_GAPS` to `EVIDENCE` when its effect test lands.

use super::{Gate, Row};

/// A running mod's `Rules::Set` read back through the game's own reader, then `Reset` and `ResetAll`.
const RULES: &[&str] = &[
    "crates/avenue/src/mod_world/tests_rule_effects.rs::a_mods_rule_moves_the_games_reader_and_its_reset_brings_the_original_back",
];

/// The native table, and the same kind sent by a wasm guest packed as a `.citymod`.
const WASM_RULE: &[&str] = &[
    "crates/avenue/src/mod_world/tests_rule_effects.rs::a_mods_rule_moves_the_games_reader_and_its_reset_brings_the_original_back",
    "crates/avenue/src/mod_world/tests_rule_effects.rs::a_wasm_guests_rule_widens_the_city_and_its_reset_narrows_it_again",
];

/// The live and presentation commands, each read where the game keeps its effect (`tests_live_commands.rs`).
const CAMERA: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_camera_commands_move_the_city_views_camera"];
const CAPTURE: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_cursor_capture_reaches_the_window_and_is_released"];
const TOOL: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_tool_is_put_in_the_city_views_hand_and_taken_back"];
const ENV: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_env_commands_reach_the_citys_simulator_and_clock"];
const GROUND: &[&str] = &[
    "crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_ground_shapes_reach_the_ground_paint_and_are_taken_away",
];
const OVERLAY: &[&str] = &[
    "crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_grid_overlays_reach_the_overlay_layer_and_are_taken_away",
];
const SET_VALUE: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_set_value_changes_what_its_panel_shows"];
const CHEAT: &[&str] = &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_cheat_line_runs_the_games_cheat"];
const SHADER_PARAM: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_shader_parameter_reaches_the_frame_its_shader_draws"];
const HUD: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_hud_element_reaches_the_huds_snapshot"];
const REGION_PROGRESS: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_region_progress_reaches_the_region_slot"];
const KEYBINDING: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_key_binding_fires_from_the_key_press"];
/// A city saved and left, opened again by a mod on the real game (av-e2e, the app's own region and `load_city`).
const OPEN_CITY: &[&str] =
    &["crates/av-e2e/tests/mod_app_commands_e2e.rs::a_mods_open_city_opens_the_saved_city_of_its_tile"];
const TAB_WIDGETS: &[&str] =
    &["crates/avenue/src/mod_world/tests_live_commands.rs::a_mods_tab_widgets_are_shown_in_its_panel_and_taken_away"];

const fn row(op: &'static str, tests: &'static [&'static str]) -> Row {
    Row { op, tests, gate: Gate::Default }
}

pub const EVIDENCE: &[Row] = &[
    row("rule:NeighborCommuteEdges", RULES),
    row("rule:TripCapacityWealthSource", RULES),
    row("rule:PluginScan", RULES),
    row("rule:OrdinanceTravelStrategyFallback", RULES),
    row("rule:OrdinanceCarVolumeCut", RULES),
    row("rule:PropertyReadOverrides", RULES),
    row("rule:SeaportTripFactorOrder", RULES),
    row("rule:BuildingStyleCheck", RULES),
    row("rule:MissingMenuIcon", RULES),
    row("rule:OpaqueOverlayMarksCovered", RULES),
    row("rule:ExemplarPatching", RULES),
    row("rule:ClaimRul2Overrides", RULES),
    row("rule:StraightOnlyNetworks", RULES),
    row("rule:AutoConnectStubNetworks", RULES),
    row("rule:TunnelRoutedNetworkTypes", RULES),
    row("rule:FerryMinClearance", RULES),
    row("rule:TransportMenuExtraGroups", RULES),
    row("rule:LotRoadAccessNetworks", RULES),
    row("rule:LotFacingNetworks", RULES),
    row("rule:TransitNetworkTypes", RULES),
    row("rule:TravelTypeNetworkFlags", RULES),
    row("rule:BridgeStepLateralPadding", RULES),
    row("rule:MaxCitySide", WASM_RULE),
    row("rule:MaxRegionUnits", RULES),
    row("rule:RegionEdgeWalls", RULES),
    row("rule:CityBackdrop", RULES),
    row("rule:SeamApron", RULES),
    row("rule:LeftHandMirroredPathTypes", RULES),
    row("rule:NightTextureLookup", RULES),
    row("rule:TransportMapExtraNetworks", RULES),
    row("command:Env::SetPaused", ENV),
    row("command:Env::SetSimSpeed", ENV),
    row("command:Env::SetTimeOfDay", ENV),
    row("command:Env::SetDate", ENV),
    row("command:Env::StepTimePassage", ENV),
    row("command:Tool::Arm", TOOL),
    row("command:Tool::Disarm", TOOL),
    row("command:Camera::SetPose", CAMERA),
    row("command:Camera::SetLimits", CAMERA),
    row("command:Camera::AnimateTo", CAMERA),
    row("command:Camera::SetCursorCapture", CAPTURE),
    row("command:Ui::SetValue", SET_VALUE),
    row("command:Ground::SetShape", GROUND),
    row("command:Ground::ClearShape", GROUND),
    row("command:Ground::ClearShapes", GROUND),
    row("command:Overlay::SetGridOverlay", OVERLAY),
    row("command:Overlay::ClearGridOverlay", OVERLAY),
    row("command:Overlay::ClearGridOverlays", OVERLAY),
    row("command:Region::OpenCity", OPEN_CITY),
    row("command:Cheat::Execute", CHEAT),
    row("command:Camera::SetShaderParam", SHADER_PARAM),
    row("command:Ui::RegisterHud", HUD),
    row("command:Ui::SetRegionProgress", REGION_PROGRESS),
    row("command:Ui::RegisterKeybinding", KEYBINDING),
    row("command:Ui::SetWidgets", TAB_WIDGETS),
    row("command:Ui::UpdateWidget", TAB_WIDGETS),
    row("command:Ui::ClearWidgets", TAB_WIDGETS),
    row(
        "command:Audio::SuppressSounds",
        &["crates/av-ui/src/simulator/tests_mod_sounds.rs::a_mods_suppressed_sound_is_silenced_until_it_gives_it_back"],
    ),
];

/// None left: every live and presentation command of this packet has its effect test.
pub const KNOWN_GAPS: &[&str] = &[];
