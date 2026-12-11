//! The app's interface object (IID 0x26ce01c0) as the `av_iface::ApplicationInterface` the other
//! crates reach through `SL::spSC4` (`ctx().try_sc4`).
//!
//! The methods are the inherent methods of [`Application`] (each is documented there); this impl only
//! adapts the shapes: out-parameter strings (a string), the concrete members the app keeps as `dyn
//! Any`, and the nation, which the app keeps as the `region::nation::NationImpl` type.
//!
//! A slot whose av_iface type has no port behind it yet (the tutorial registry as the av_iface
//! struct, the `VideoPreferences` argument, the new-city specification as an object, the render
//! properties as the render properties interface) stays a `todo!` with the address of the original
//! getter.

use std::ffi::c_void;
use std::rc::Rc;

use av_iface::*;
use framework::Object;

use super::Application;

/// The interface ID for the `ApplicationInterface` face, which `query_interface` answers.
pub const IID_APP: u32 = 0x26ce01c0;

fn put(out: &mut EngineString, s: &str) {
    *out = EngineString::from_str(s);
}

impl Object for Application {
    // Answers the ApplicationInterface face and the height-field window message filter.
    // Other IIDs handled here resolve framework subobjects, which have no face in this port.
    // The legacy `query_interface` is the trait default.
    framework::interfaces! { Application {
        dyn ApplicationInterface => |o| o.rc() as Rc<dyn ApplicationInterface>,
        dyn av_win::win::WinMessageFilter => |o| o.as_win_message_filter(),
    } }
}

impl ApplicationInterface for Application {
    fn on_idle(&self, message_id: u32) -> bool {
        Application::on_idle(self, message_id)
    }
    fn run_message_server_pump(&self, update_ticks: u32, render_ticks: u32, timeout_ms: u32) {
        Application::run_message_server_pump(self, update_ticks, render_ticks, timeout_ms);
    }
    fn run_message_server2_pump(&self, update_ticks: u32, render_ticks: u32, timeout_ms: u32) {
        Application::run_message_server2_pump(self, update_ticks, render_ticks, timeout_ms);
    }
    fn request_new_city(&self, out_regional_city: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool {
        // Deterministic mode only (test kernel): the load on the virtual clock and the takeover,
        // as the e2e dylib hooks this slot (sc4e2e_scenario.c my_new_city0 522).
        let g = crate::determinism::load_begin();
        let r = Application::request_new_city(self, out_regional_city.clone());
        crate::determinism::load_end(self, g);
        r
    }
    fn request_load_city(&self) -> bool {
        Application::request_load_city(self)
    }
    fn request_close_city(&self, close_flag: bool) -> bool {
        Application::request_close_city(self, close_flag)
    }
    fn request_save_city(&self, notify: bool, alt: bool) -> bool {
        Application::request_save_city(self, notify, alt)
    }
    fn request_quit(&self, confirm: bool, alt: bool) -> bool {
        Application::request_quit(self, confirm, alt)
    }
    fn request_quit_from_region(&self, confirm: bool) -> bool {
        Application::request_quit_from_region(self, confirm)
    }
    fn request_go_to_region_view(&self, enable: bool) -> bool {
        Application::request_go_to_region_view(self, enable)
    }
    fn load_city(
        &self,
        city_name: &EngineString,
        out_regional_city: &mut Option<Rc<dyn RegionalCityInterface>>,
    ) -> bool {
        // Deterministic mode only (test kernel): as sc4e2e_scenario.c my_load_city0 (510).
        let g = crate::determinism::load_begin();
        let r = Application::load_city(self, city_name, out_regional_city.clone());
        crate::determinism::load_end(self, g);
        // `a1` is the caller's pointer; the city read stored through it also belongs to the caller (the city-launch path's GetCityName reads it).
        if let Some(slot) = self.regional_city_slot() {
            *out_regional_city = slot.borrow().clone();
        }
        r
    }
    fn close_city(&self) -> bool {
        Application::close_city(self)
    }
    fn save_city(&self, notify: bool) -> bool {
        Application::save_city(self, notify)
    }
    fn save_city_with_name(&self, save_name: &EngineString, alt: bool) -> bool {
        Application::save_city_with_name(self, save_name, alt)
    }
    fn save_preferences(&self) {
        Application::save_preferences(self);
    }
    fn enable_full_game_pause_on_app_focus_loss(&self, pause_on_focus_loss: bool) {
        Application::enable_full_game_pause_on_app_focus_loss(self, pause_on_focus_loss);
    }
    /// The video preferences record supplied by the caller.
    fn apply_video_preferences(&self, video_preferences: &VideoPreferences) {
        Application::apply_video_preferences(self, video_preferences);
    }
    /// The video preferences record supplied by the caller.
    fn get_auto_video_preferences(&self, out_video_preferences: &mut VideoPreferences) {
        Application::get_auto_video_preferences(self, out_video_preferences);
    }
    fn get_debug_functionality_enabled(&self) -> bool {
        Application::get_debug_functionality_enabled(self)
    }
    fn set_debug_functionality_enabled(&self, enabled: bool) {
        Application::set_debug_functionality_enabled(self, enabled);
    }
    fn get_popup_dialogs_enabled(&self) -> bool {
        Application::get_popup_dialogs_enabled(self)
    }
    fn set_popup_dialogs_enabled(&self, enabled: bool) {
        Application::set_popup_dialogs_enabled(self, enabled);
    }
    fn get_app_state(&self) -> i32 {
        Application::get_app_state(self)
    }
    fn get_main_window(&self) -> Option<Rc<dyn WinInterface>> {
        Application::get_main_window(self)
    }
    fn get_app_name(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_app_name(self));
    }
    fn get_app_ini_file_name(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_app_ini_file_name(self));
    }
    fn get_app_ini_file_path(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_app_ini_file_path(self));
    }
    fn get_app_preferences_file_name(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_app_preferences_file_name(self));
    }
    fn get_app_preferences_file_path(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_app_preferences_file_path(self));
    }
    fn get_feature_manager(&self) -> Option<Rc<dyn FeatureManagerInterface>> {
        Application::get_feature_manager(self).map(|f| f as Rc<dyn FeatureManagerInterface>)
    }
    fn get_cheat_code_manager(&self) -> Option<Rc<CheatCodeManager>> {
        Application::get_cheat_code_manager(self).map(|c| c as Rc<CheatCodeManager>)
    }
    fn get_nation(&self) -> Option<Rc<dyn NationInterface>> {
        self.nation.borrow().clone().map(|n| n as Rc<dyn NationInterface>)
    }
    /// Returns the active region of the nation; the nation is not checked.
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        ApplicationInterface::get_nation(self)
            .expect("GetRegion: no nation (the original dereferences null)")
            .get_active_region()
    }
    fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        Application::get_regional_city(self)
    }
    fn get_city(&self) -> Option<Rc<dyn CityInterface>> {
        self.city_iface()
    }
    /// Returns the preferences block, as a shared handle.
    fn get_preferences(&self) -> Rc<Preferences> {
        Rc::new(crate::sl::PrefsBytes(Application::get_preferences(self)))
    }
    fn get_new_city_specification(&self) -> Rc<NewCitySpec> {
        Application::get_new_city_specification(self)
    }
    fn get_debug_console(&self) -> Option<Rc<DebugConsole>> {
        Application::get_debug_console(self)
    }
    /// The av_image factory, obtained from COM during initialization.
    fn get_gimex_factory(&self) -> Option<Rc<GimexFactory>> {
        self.gimex_factory.borrow().clone()
    }
    fn get_string_detokenizer(&self) -> Option<Rc<dyn StringDetokenizerInterface>> {
        Application::get_string_detokenizer(self)
    }
    fn get_win_location_saver(&self) -> Option<Rc<dyn ISLWinLocationSaver>> {
        // The window-location saver, filled in during initialization.
        Application::get_win_location_saver(self)
    }
    fn get_render_properties(&self) -> Option<Rc<dyn RenderPropertiesInterface>> {
        Application::get_render_properties(self).map(|r| r as Rc<dyn RenderPropertiesInterface>)
    }
    fn get_glyph_texture_manager(&self) -> Option<Rc<dyn GlyphTextureManagerInterface>> {
        Application::get_glyph_texture_manager(self)
    }
    /// The Lua interpreter face, obtained from COM during initialization.
    fn get_lua_interpreter(&self) -> Option<Rc<dyn LuaInterface>> {
        Application::get_lua_interpreter(self)
    }
    fn get_tutorial_registry(&self) -> Rc<AppTutorialRegistry> {
        self.tutorial_registry.clone()
    }
    fn is_run_first_time_after_install(&self) -> bool {
        Application::is_run_first_time_after_install(self)
    }
    fn get_app_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_app_directory(self));
    }
    fn get_cd_app_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_cd_app_directory(self));
    }
    fn get_data_directory(&self, out_string: &mut EngineString, index: i32) {
        put(out_string, &Application::get_data_directory(self, index));
    }
    fn get_cd_data_directory(&self, out_string: &mut EngineString, index: i32) {
        put(out_string, &Application::get_cd_data_directory(self, index));
    }
    fn get_plugin_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_plugin_directory(self));
    }
    fn get_cd_plugin_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_cd_plugin_directory(self));
    }
    fn get_sku_specific_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_sku_specific_directory(self));
    }
    fn get_user_data_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_user_data_directory(self));
    }
    fn get_user_plugin_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_user_plugin_directory(self));
    }
    fn get_regions_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_regions_directory(self));
    }
    fn get_my_sim_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_my_sim_directory(self));
    }
    fn get_album_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_album_directory(self));
    }
    fn get_http_cache_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_http_cache_directory(self));
    }
    fn get_temp_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_temp_directory(self));
    }
    fn get_exception_reports_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_exception_reports_directory(self));
    }
    fn get_test_script_directory(&self, out_string: &mut EngineString) {
        put(out_string, &Application::get_test_script_directory(self));
    }
    fn add_dynamic_library_by_name(
        &self,
        name: &EngineString,
        out_name: Option<&mut EngineString>,
        enabled: bool,
    ) -> bool {
        let dir = out_name.map(|s| s.as_str().to_string());
        Application::add_dynamic_library_by_name(self, name.as_str(), dir.as_deref(), enabled)
    }
    fn add_dynamic_library_by_path(&self, path: &EngineString, enabled: bool) -> bool {
        Application::add_dynamic_library_by_path(self, path.as_str(), enabled)
    }
    /// `RegisterShutdownCallbackFunction` (slot 89): the raw (fn, data) pair the
    /// interface carries becomes the port's closure; the data pointer rides along.
    fn register_shutdown_callback_function(
        &self,
        callback: Option<fn(*mut c_void) -> bool>,
        callback_data: *mut c_void,
    ) -> bool {
        let Some(f) = callback else { return false };
        let data = callback_data as usize;
        Application::register_shutdown_callback_function(
            self,
            super::ShutdownCallback {
                callback: Rc::new(move || {
                    f(data as *mut c_void);
                }),
                key: Some(super::ShutdownCallbackKey(f as usize, data)),
            },
        )
    }
    /// Removes the first registered shutdown callback whose function and data pointers both match the given ones (see [`super::ShutdownCallbackKey`]).
    fn unregister_shutdown_callback_function(
        &self,
        callback: Option<fn(*mut c_void) -> bool>,
        callback_data: *mut c_void,
    ) {
        let key = super::ShutdownCallbackKey(callback.map_or(0, |f| f as usize), callback_data as usize);
        Application::unregister_shutdown_callback_function(self, key);
    }
}
