//! Exercises the parser constructor, then begins a parse against a stub render-properties source whose getter returns a stub object.
//! Parses six argument lists that together cover each branch of command parsing: a missing name with and without a previous rule, `partialRule`, a length-11 non-match, `-partial`, `-any`, and a switch appearing before the name.
//! Then ends the block twice, begins a second parse with the same render properties (reusing them without adding a reference), and ends the parse.
//! Static initializers run first. The rule and stack vectors get preallocated buffers so their elements can be read. Vector begin/end pairs are shown as counts, and in the constructor dump, bytes the constructor leaves unwritten are masked.
use super::*;
use av_iface::*;
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

/// A stub `SL::spSC4`: `GetRenderProperties` logs and answers `rp`; the rest is unreachable.
pub(crate) struct FakeApplicationInterface {
    pub(crate) rp: Option<Rc<dyn RenderPropertiesInterface>>,
    pub(crate) log: RefCell<Vec<String>>,
}
impl Object for FakeApplicationInterface {}
impl ApplicationInterface for FakeApplicationInterface {
    fn on_idle(&self, _sequence: u32) -> bool {
        unreachable!("on_idle")
    }
    fn run_message_server_pump(&self, _first_timeout: u32, _second_timeout: u32, _third_timeout: u32) {
        unreachable!("run_message_server_pump")
    }
    fn run_message_server2_pump(&self, _first_timeout: u32, _second_timeout: u32, _third_timeout: u32) {
        unreachable!("run_message_server2_pump")
    }
    fn request_new_city(&self, _out_regional_city: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool {
        unreachable!("request_new_city")
    }
    fn request_load_city(&self) -> bool {
        unreachable!("request_load_city")
    }
    fn request_close_city(&self, _close_flag: bool) -> bool {
        unreachable!("request_close_city")
    }
    fn request_save_city(&self, _notify: bool, _alt: bool) -> bool {
        unreachable!("request_save_city")
    }
    fn request_quit(&self, _notify: bool, _alt: bool) -> bool {
        unreachable!("request_quit")
    }
    fn request_quit_from_region(&self, _region_flag: bool) -> bool {
        unreachable!("request_quit_from_region")
    }
    fn request_go_to_region_view(&self, _region_view_flag: bool) -> bool {
        unreachable!("request_go_to_region_view")
    }
    fn load_city(
        &self,
        _city_name: &EngineString,
        _out_regional_city: &mut Option<Rc<dyn RegionalCityInterface>>,
    ) -> bool {
        unreachable!("load_city")
    }
    fn close_city(&self) -> bool {
        unreachable!("close_city")
    }
    fn save_city(&self, _save_flag: bool) -> bool {
        unreachable!("save_city")
    }
    fn save_city_with_name(&self, _city_name: &EngineString, _save_flag: bool) -> bool {
        unreachable!("save_city_with_name")
    }
    fn save_preferences(&self) {
        unreachable!("save_preferences")
    }
    fn enable_full_game_pause_on_app_focus_loss(&self, _pause_on_focus_loss: bool) {
        unreachable!("enable_full_game_pause_on_app_focus_loss")
    }
    fn apply_video_preferences(&self, _preferences: &VideoPreferences) {
        unreachable!("apply_video_preferences")
    }
    fn get_auto_video_preferences(&self, _out_video_preferences: &mut VideoPreferences) {
        unreachable!("get_auto_video_preferences")
    }
    fn get_debug_functionality_enabled(&self) -> bool {
        unreachable!("get_debug_functionality_enabled")
    }
    fn set_debug_functionality_enabled(&self, _enabled: bool) {
        unreachable!("set_debug_functionality_enabled")
    }
    fn get_popup_dialogs_enabled(&self) -> bool {
        unreachable!("get_popup_dialogs_enabled")
    }
    fn set_popup_dialogs_enabled(&self, _enabled: bool) {
        unreachable!("set_popup_dialogs_enabled")
    }
    fn get_app_state(&self) -> i32 {
        unreachable!("get_app_state")
    }
    fn get_main_window(&self) -> Option<Rc<dyn WinInterface>> {
        unreachable!("get_main_window")
    }
    fn get_app_name(&self, _out_string: &mut EngineString) {
        unreachable!("get_app_name")
    }
    fn get_app_ini_file_name(&self, _out_string: &mut EngineString) {
        unreachable!("get_app_ini_file_name")
    }
    fn get_app_ini_file_path(&self, _out_string: &mut EngineString) {
        unreachable!("get_app_ini_file_path")
    }
    fn get_app_preferences_file_name(&self, _out_string: &mut EngineString) {
        unreachable!("get_app_preferences_file_name")
    }
    fn get_app_preferences_file_path(&self, _out_string: &mut EngineString) {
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
        unreachable!("get_region")
    }
    fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        unreachable!("get_regional_city")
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
        self.log.borrow_mut().push("app.GetRenderProperties".into());
        self.rp.clone()
    }
    fn get_glyph_texture_manager(&self) -> Option<Rc<dyn GlyphTextureManagerInterface>> {
        unreachable!("get_glyph_texture_manager")
    }
    fn get_lua_interpreter(&self) -> Option<Rc<dyn LuaInterface>> {
        unreachable!("get_lua_interpreter")
    }
    fn get_tutorial_registry(&self) -> Rc<AppTutorialRegistry> {
        unreachable!("get_tutorial_registry")
    }
    fn is_run_first_time_after_install(&self) -> bool {
        unreachable!("is_run_first_time_after_install")
    }
    fn get_app_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_app_directory")
    }
    fn get_cd_app_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_cd_app_directory")
    }
    fn get_data_directory(&self, _out_string: &mut EngineString, _directory_kind: i32) {
        unreachable!("get_data_directory")
    }
    fn get_cd_data_directory(&self, _out_string: &mut EngineString, _dir_index: i32) {
        unreachable!("get_cd_data_directory")
    }
    fn get_plugin_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_plugin_directory")
    }
    fn get_cd_plugin_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_cd_plugin_directory")
    }
    fn get_sku_specific_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_sku_specific_directory")
    }
    fn get_user_data_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_user_data_directory")
    }
    fn get_user_plugin_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_user_plugin_directory")
    }
    fn get_regions_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_regions_directory")
    }
    fn get_my_sim_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_my_sim_directory")
    }
    fn get_album_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_album_directory")
    }
    fn get_http_cache_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_http_cache_directory")
    }
    fn get_temp_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_temp_directory")
    }
    fn get_exception_reports_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_exception_reports_directory")
    }
    fn get_test_script_directory(&self, _out_string: &mut EngineString) {
        unreachable!("get_test_script_directory")
    }
    fn add_dynamic_library_by_name(
        &self,
        _library_name: &EngineString,
        _out_string: Option<&mut EngineString>,
        _quiet: bool,
    ) -> bool {
        unreachable!("add_dynamic_library_by_name")
    }
    fn add_dynamic_library_by_path(&self, _library_path: &EngineString, _is_optional: bool) -> bool {
        unreachable!("add_dynamic_library_by_path")
    }
    fn register_shutdown_callback_function(
        &self,
        _callback: Option<fn(*mut c_void) -> bool>,
        _user_data: *mut c_void,
    ) -> bool {
        unreachable!("register_shutdown_callback_function")
    }
    fn unregister_shutdown_callback_function(
        &self,
        _callback: Option<fn(*mut c_void) -> bool>,
        _user_data: *mut c_void,
    ) {
        unreachable!("unregister_shutdown_callback_function")
    }
}

/// Registers the eight sub-command names: `property`, `option`, `has`, `hasNo`, `stringMatch`, `stringNotMatch`, `atLeast`, and `atMost`.
/// The map is kept in byte-wise (strcmp) name order.
#[test]
fn r6_o2_01_rule_command_register() {
    let cmd = RuleCommand::new();
    SimpleCommand::register_commands(&*cmd);
    let names: Vec<String> = cmd.block.commands.borrow().keys().cloned().collect();
    assert_eq!(names, ["atLeast", "atMost", "has", "hasNo", "option", "property", "stringMatch", "stringNotMatch"]);
}
