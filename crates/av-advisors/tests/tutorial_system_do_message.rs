//! Checks the tutorial system's message handling through both message entry points, including the "Tutorial" cheat parser, without a UI, using a fake the game service handle, region and regional city.
//! The expected output is a recorded fixture, and the test compares the produced output with it line by line.
#![allow(clippy::all)]

use ::av_advisors::tutorial_system::TutorialSystem;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use av_iface::*;
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

thread_local! {
    static LOG: RefCell<String> = RefCell::new(String::new());
    static REG: Rc<AppTutorialRegistry> = Rc::new(AppTutorialRegistry::new());
}

fn log(s: &str) {
    LOG.with(|l| {
        let mut l = l.borrow_mut();
        l.push_str(s);
        l.push('\n');
    });
}

struct App;
struct Region;
struct RegionalCity;
macro_rules! unk {
    ($t:ty) => {
        impl Object for $t {}
    };
}
unk!(App);
unk!(Region);
unk!(RegionalCity);

impl ApplicationInterface for App {
    fn on_idle(&self, _a0: u32) -> bool {
        unreachable!("on_idle")
    }
    fn run_message_server_pump(&self, _a0: u32, _a1: u32, _a2: u32) {
        unreachable!("run_message_server_pump")
    }
    fn run_message_server2_pump(&self, _a0: u32, _a1: u32, _a2: u32) {
        unreachable!("run_message_server2_pump")
    }
    fn request_new_city(&self, _a0: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool {
        unreachable!("request_new_city")
    }
    fn request_load_city(&self) -> bool {
        unreachable!("request_load_city")
    }
    fn request_close_city(&self, _a0: bool) -> bool {
        unreachable!("request_close_city")
    }
    fn request_save_city(&self, notify: bool, alt_flag: bool) -> bool {
        log(&format!("SC4.RequestSaveCity {} {}", u8::from(notify), u8::from(alt_flag)));
        true
    }
    fn request_quit(&self, _a0: bool, _a1: bool) -> bool {
        unreachable!("request_quit")
    }
    fn request_quit_from_region(&self, _a0: bool) -> bool {
        unreachable!("request_quit_from_region")
    }
    fn request_go_to_region_view(&self, _a0: bool) -> bool {
        unreachable!("request_go_to_region_view")
    }
    fn load_city(&self, _a0: &EngineString, _a1: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool {
        unreachable!("load_city")
    }
    fn close_city(&self) -> bool {
        unreachable!("close_city")
    }
    fn save_city(&self, _a0: bool) -> bool {
        unreachable!("save_city")
    }
    fn save_city_with_name(&self, _a0: &EngineString, _a1: bool) -> bool {
        unreachable!("save_city_with_name")
    }
    fn save_preferences(&self) {
        unreachable!("save_preferences")
    }
    fn enable_full_game_pause_on_app_focus_loss(&self, _a0: bool) {
        unreachable!("enable_full_game_pause_on_app_focus_loss")
    }
    fn apply_video_preferences(&self, _a0: &VideoPreferences) {
        unreachable!("apply_video_preferences")
    }
    fn get_auto_video_preferences(&self, _a0: &mut VideoPreferences) {
        unreachable!("get_auto_video_preferences")
    }
    fn get_debug_functionality_enabled(&self) -> bool {
        unreachable!("get_debug_functionality_enabled")
    }
    fn set_debug_functionality_enabled(&self, _a0: bool) {
        unreachable!("set_debug_functionality_enabled")
    }
    fn get_popup_dialogs_enabled(&self) -> bool {
        unreachable!("get_popup_dialogs_enabled")
    }
    fn set_popup_dialogs_enabled(&self, _a0: bool) {
        unreachable!("set_popup_dialogs_enabled")
    }
    fn get_app_state(&self) -> i32 {
        unreachable!("get_app_state")
    }
    fn get_main_window(&self) -> Option<Rc<dyn WinInterface>> {
        unreachable!("get_main_window")
    }
    fn get_app_name(&self, _a0: &mut EngineString) {
        unreachable!("get_app_name")
    }
    fn get_app_ini_file_name(&self, _a0: &mut EngineString) {
        unreachable!("get_app_ini_file_name")
    }
    fn get_app_ini_file_path(&self, _a0: &mut EngineString) {
        unreachable!("get_app_ini_file_path")
    }
    fn get_app_preferences_file_name(&self, _a0: &mut EngineString) {
        unreachable!("get_app_preferences_file_name")
    }
    fn get_app_preferences_file_path(&self, _a0: &mut EngineString) {
        unreachable!("get_app_preferences_file_path")
    }
    fn get_feature_manager(&self) -> Option<Rc<dyn FeatureManagerInterface>> {
        unreachable!("get_feature_manager")
    }
    fn get_cheat_code_manager(&self) -> Option<Rc<CheatCodeManager>> {
        unreachable!("get_cheat_code_manager")
    }
    fn get_nation(&self) -> Option<Rc<dyn NationInterface>> {
        unreachable!("get_nation")
    }
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        log("SC4.GetRegion");
        Some(Rc::new(Region))
    }
    fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        log("SC4.GetRegionalCity");
        Some(Rc::new(RegionalCity))
    }
    fn get_city(&self) -> Option<Rc<dyn CityInterface>> {
        unreachable!("get_city")
    }
    fn get_preferences(&self) -> Rc<Preferences> {
        unreachable!("get_preferences")
    }
    fn get_new_city_specification(&self) -> Rc<NewCitySpec> {
        unreachable!("get_new_city_specification")
    }
    fn get_debug_console(&self) -> Option<Rc<DebugConsole>> {
        unreachable!("get_debug_console")
    }
    fn get_gimex_factory(&self) -> Option<Rc<GimexFactory>> {
        unreachable!("get_gimex_factory")
    }
    fn get_string_detokenizer(&self) -> Option<Rc<dyn StringDetokenizerInterface>> {
        unreachable!("get_string_detokenizer")
    }
    fn get_win_location_saver(&self) -> Option<Rc<dyn ISLWinLocationSaver>> {
        unreachable!("get_win_location_saver")
    }
    fn get_render_properties(&self) -> Option<Rc<dyn RenderPropertiesInterface>> {
        unreachable!("get_render_properties")
    }
    fn get_glyph_texture_manager(&self) -> Option<Rc<dyn GlyphTextureManagerInterface>> {
        unreachable!("get_glyph_texture_manager")
    }
    fn get_lua_interpreter(&self) -> Option<Rc<dyn LuaInterface>> {
        unreachable!("get_lua_interpreter")
    }
    fn get_tutorial_registry(&self) -> Rc<AppTutorialRegistry> {
        log("SC4.GetTutorialRegistry");
        REG.with(std::clone::Clone::clone)
    }
    fn is_run_first_time_after_install(&self) -> bool {
        unreachable!("is_run_first_time_after_install")
    }
    fn get_app_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_app_directory")
    }
    fn get_cd_app_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_cd_app_directory")
    }
    fn get_data_directory(&self, _a0: &mut EngineString, _a1: i32) {
        unreachable!("get_data_directory")
    }
    fn get_cd_data_directory(&self, _a0: &mut EngineString, _a1: i32) {
        unreachable!("get_cd_data_directory")
    }
    fn get_plugin_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_plugin_directory")
    }
    fn get_cd_plugin_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_cd_plugin_directory")
    }
    fn get_sku_specific_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_sku_specific_directory")
    }
    fn get_user_data_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_user_data_directory")
    }
    fn get_user_plugin_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_user_plugin_directory")
    }
    fn get_regions_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_regions_directory")
    }
    fn get_my_sim_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_my_sim_directory")
    }
    fn get_album_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_album_directory")
    }
    fn get_http_cache_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_http_cache_directory")
    }
    fn get_temp_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_temp_directory")
    }
    fn get_exception_reports_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_exception_reports_directory")
    }
    fn get_test_script_directory(&self, _a0: &mut EngineString) {
        unreachable!("get_test_script_directory")
    }
    fn add_dynamic_library_by_name(&self, _a0: &EngineString, _a1: Option<&mut EngineString>, _a2: bool) -> bool {
        unreachable!("add_dynamic_library_by_name")
    }
    fn add_dynamic_library_by_path(&self, _a0: &EngineString, _a1: bool) -> bool {
        unreachable!("add_dynamic_library_by_path")
    }
    fn register_shutdown_callback_function(&self, _a0: Option<fn(*mut c_void) -> bool>, _a1: *mut c_void) -> bool {
        unreachable!("register_shutdown_callback_function")
    }
    fn unregister_shutdown_callback_function(&self, _a0: Option<fn(*mut c_void) -> bool>, _a1: *mut c_void) {
        unreachable!("unregister_shutdown_callback_function")
    }
}
impl RegionInterface for Region {
    fn get_name(&self) -> EngineString {
        unreachable!("get_name")
    }
    fn set_name(&self, _a0: &EngineString) {
        unreachable!("set_name")
    }
    fn get_directory_name(&self) -> EngineString {
        unreachable!("get_directory_name")
    }
    fn set_directory_name(&self, _a0: &EngineString) {
        unreachable!("set_directory_name")
    }
    fn load_config(&self) {
        unreachable!("load_config")
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn delete(&self) {
        unreachable!("delete")
    }
    fn get_city(&self, _a0: i32, _a1: i32) -> Option<Rc<dyn RegionalCityInterface>> {
        unreachable!("get_city")
    }
    fn insert_city(&self, _a0: Option<&Rc<dyn RegionalCityInterface>>) {
        unreachable!("insert_city")
    }
    fn remove_city(&self, _a0: &mut Option<Rc<dyn RegionalCityInterface>>) {
        unreachable!("remove_city")
    }
    fn delete_city(&self, _a0: &mut Option<Rc<dyn RegionalCityInterface>>) {
        unreachable!("delete_city")
    }
    fn reload_city(&self, _a0: &mut Option<Rc<dyn RegionalCityInterface>>) {
        unreachable!("reload_city")
    }
    fn move_city(
        &self,
        _a0: Option<&Rc<dyn RegionInterface>>,
        _a1: Option<&Rc<dyn RegionalCityInterface>>,
        _a2: i32,
        _a3: i32,
    ) -> bool {
        unreachable!("move_city")
    }
    fn get_all_cities(&self, _a0: &mut Vec<Rc<dyn RegionalCityInterface>>) {
        unreachable!("get_all_cities")
    }
    fn get_base_terrain_type(&self) -> i32 {
        unreachable!("get_base_terrain_type")
    }
    fn set_base_terrain_type(&self, _a0: Region_eBaseTerrainType) {
        unreachable!("set_base_terrain_type")
    }
    fn get_base_terrain_height(&self) -> i32 {
        unreachable!("get_base_terrain_height")
    }
    fn get_water_prefs(&self, _a0: &mut u8, _a1: &mut u8) {
        unreachable!("get_water_prefs")
    }
    fn reset_tutorial_city(&self, tutorial_id: i32) -> bool {
        log(&format!("REGION.ResetTutorialCity {tutorial_id}"));
        true
    }
    fn get_city_locations(&self, _a0: &mut Vec<Region_cLocation>) {
        unreachable!("get_city_locations")
    }
    fn get_bounding_rect(&self, _a0: &mut GridRect<i32>) {
        unreachable!("get_bounding_rect")
    }
}
impl RegionalCityInterface for RegionalCity {
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn get_position(&self, _a0: &mut i32, _a1: &mut i32) {
        unreachable!("get_position")
    }
    fn set_position(&self, _a0: i32, _a1: i32, _a2: bool) {
        unreachable!("set_position")
    }
    fn get_city_size(&self, _a0: &mut i32, _a1: &mut i32) {
        unreachable!("get_city_size")
    }
    fn set_city_size(&self, _a0: i32, _a1: i32) {
        unreachable!("set_city_size")
    }
    fn get_population(&self) -> i32 {
        unreachable!("get_population")
    }
    fn get_commercial_jobs(&self) -> i32 {
        unreachable!("get_commercial_jobs")
    }
    fn get_industrial_jobs(&self) -> i32 {
        unreachable!("get_industrial_jobs")
    }
    fn get_workforce_percentage(&self) -> Percentage {
        unreachable!("get_workforce_percentage")
    }
    fn get_mayor_rating(&self) -> i32 {
        unreachable!("get_mayor_rating")
    }
    fn get_difficulty_level(&self) -> i32 {
        unreachable!("get_difficulty_level")
    }
    fn get_tax_rate(&self, _a0: u32) -> f32 {
        unreachable!("get_tax_rate")
    }
    fn get_population_by_type(&self, _a0: u32) -> i32 {
        unreachable!("get_population_by_type")
    }
    fn get_extrapolated_population(&self, _a0: u32) -> i32 {
        unreachable!("get_extrapolated_population")
    }
    fn get_allowable_extrapolation(&self, _a0: u32) -> i32 {
        unreachable!("get_allowable_extrapolation")
    }
    fn extrapolate_growth(&self, _a0: u32, _a1: f32) {
        unreachable!("extrapolate_growth")
    }
    fn find_connection(&self, _a0: i32, _a1: i32, _a2: i32) -> Option<Rc<dyn NeighborConnectionInterface>> {
        unreachable!("find_connection")
    }
    fn get_all_connections(&self, _a0: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {
        unreachable!("get_all_connections")
    }
    fn change_symmetric_connection(&self, _a0: Option<&Rc<dyn NeighborConnectionInterface>>, _a1: bool) {
        unreachable!("change_symmetric_connection")
    }
    fn setup_preferences(&self, _a0: &mut NewCityPrefs) {
        unreachable!("setup_preferences")
    }
    fn update_city_cache_from_preferences(&self, _a0: &mut NewCityPrefs) {
        unreachable!("update_city_cache_from_preferences")
    }
    fn setup_city(&self, _a0: Option<&Rc<dyn CityInterface>>) {
        unreachable!("setup_city")
    }
    fn update_city_cache_from_city(&self, _a0: Option<&Rc<dyn CityInterface>>) {
        unreachable!("update_city_cache_from_city")
    }
    fn get_city_serial_number(&self) -> i32 {
        unreachable!("get_city_serial_number")
    }
    fn set_city_serial_number(&self, _a0: u32) {
        unreachable!("set_city_serial_number")
    }
    fn get_original_language_and_country(&self, _a0: &mut i32, _a1: &mut i32) -> bool {
        unreachable!("get_original_language_and_country")
    }
    fn get_last_language_and_country(&self, _a0: &mut i32, _a1: &mut i32) -> bool {
        unreachable!("get_last_language_and_country")
    }
    fn get_city_save_file_path(&self, _a0: &mut EngineString) {
        unreachable!("get_city_save_file_path")
    }
    fn set_city_save_file_path(&self, _a0: &EngineString) {
        unreachable!("set_city_save_file_path")
    }
    fn get_city_name(&self, _a0: &mut EngineString) {
        unreachable!("get_city_name")
    }
    fn set_city_name(&self, _a0: &EngineString) {
        unreachable!("set_city_name")
    }
    fn get_mayor_name(&self, _a0: &mut EngineString) {
        unreachable!("get_mayor_name")
    }
    fn set_mayor_name(&self, _a0: &EngineString) {
        unreachable!("set_mayor_name")
    }
    fn get_utility_advisor_name(&self, _a0: &mut EngineString) {
        unreachable!("get_utility_advisor_name")
    }
    fn set_utility_advisor_name(&self, _a0: &EngineString) {
        unreachable!("set_utility_advisor_name")
    }
    fn get_city_description(&self, _a0: &mut EngineString) {
        unreachable!("get_city_description")
    }
    fn set_city_description(&self, _a0: &EngineString) {
        unreachable!("set_city_description")
    }
    fn get_birth_date(&self) -> i32 {
        unreachable!("get_birth_date")
    }
    fn set_birth_date(&self, _a0: u32) {
        unreachable!("set_birth_date")
    }
    fn get_established(&self) -> bool {
        unreachable!("get_established")
    }
    fn set_established(&self, _a0: bool) {
        unreachable!("set_established")
    }
    fn get_world_position(&self, _a0: &mut f32, _a1: &mut f32) {
        unreachable!("get_world_position")
    }
    fn set_world_position(&self, _a0: f32, _a1: f32) {
        unreachable!("set_world_position")
    }
    fn get_world_base_elevation(&self) -> f32 {
        unreachable!("get_world_base_elevation")
    }
    fn set_world_base_elevation(&self, _a0: f32) {
        unreachable!("set_world_base_elevation")
    }
    fn get_world_hemisphere(&self) -> i32 {
        unreachable!("get_world_hemisphere")
    }
    fn get_budget(&self) -> f64 {
        unreachable!("get_budget")
    }
    fn set_budget(&self, _a0: f64) {
        unreachable!("set_budget")
    }
    fn get_income(&self) -> f64 {
        unreachable!("get_income")
    }
    fn set_income(&self, _a0: f64) {
        unreachable!("set_income")
    }
    fn get_exported(&self, _a0: i32) -> f64 {
        unreachable!("get_exported")
    }
    fn set_exported(&self, _a0: i32, _a1: f64) {
        unreachable!("set_exported")
    }
    fn get_imported(&self, _a0: i32) -> f64 {
        unreachable!("get_imported")
    }
    fn set_imported(&self, _a0: i32, _a1: f64) {
        unreachable!("set_imported")
    }
    fn get_produced(&self, _a0: i32) -> f64 {
        unreachable!("get_produced")
    }
    fn set_produced(&self, _a0: i32, _a1: f64) {
        unreachable!("set_produced")
    }
    fn get_demanded(&self, _a0: i32) -> f64 {
        unreachable!("get_demanded")
    }
    fn set_demanded(&self, _a0: i32, _a1: f64) {
        unreachable!("set_demanded")
    }
    fn get_cost_per_unit(&self, _a0: i32) -> f64 {
        unreachable!("get_cost_per_unit")
    }
    fn set_cost_per_unit(&self, _a0: i32, _a1: f64) {
        unreachable!("set_cost_per_unit")
    }
    fn get_commodity_balance(&self, _a0: i32) -> f64 {
        unreachable!("get_commodity_balance")
    }
    fn get_tutorial_guid(&self) -> i32 {
        unreachable!("get_tutorial_guid")
    }
    fn set_tutorial_guid(&self, tutorial_guid: i32) {
        log(&format!("RC.SetTutorialGUID {tutorial_guid}"));
    }
    fn is_tutorial(&self) -> bool {
        unreachable!("is_tutorial")
    }
    fn update_local_deals(&self) -> bool {
        unreachable!("update_local_deals")
    }
    fn set_local_deals(&self, _a0: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        unreachable!("set_local_deals")
    }
    fn get_local_deals(&self, _a0: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        unreachable!("get_local_deals")
    }
    fn update_import_export(&self) -> bool {
        unreachable!("update_import_export")
    }
    fn get_points_of_interest(
        &self,
        _a0: RegionalCity_PointOfInterestType,
        _a1: &mut Vec<RegionalCity_PointOfInterest>,
    ) {
        unreachable!("get_points_of_interest")
    }
}

fn new_sys(t: u8, n: i32, g: i32, c: bool, d: bool) -> Rc<TutorialSystem> {
    let o = TutorialSystem::new();
    o.is_tutorial.set(t);
    o.task_number.set(n);
    o.guid.set(g);
    o.ended_without_deactivate.set(c);
    o.city_start_handled.set(d);
    o
}

fn set_app(on: bool) {
    ctx().set_app(if on { Some(Rc::new(App) as Rc<dyn ApplicationInterface>) } else { None });
}

/// This case is covered only by this Rust test, not by the recorded fixture.
/// An inactive registry item for the GUID does not start the tutorial: the check requires the item to be present and active. The associated flag is still set in that case.
#[test]
fn r_o2_02_start_message_inactive_item() {
    set_app(true);
    REG.with(|r| {
        r.items.borrow_mut().entry("x".into()).or_default().push(TutorialRegistry_cItem {
            id: 77,
            active: false,
            ..Default::default()
        });
    });
    let o = new_sys(1, 3, 77, false, false);
    let m = framework::message2::StandardMessage::with_type(<msg::CityInitC as MessageId>::ID);
    let m: framework::message2::MessageRef = m;
    assert!(o.do_message2(&m));
    assert!(o.city_start_handled.get());
    assert!(o.ui.borrow().is_none());
    REG.with(|r| r.items.borrow_mut().clear());
    set_app(false);
}
