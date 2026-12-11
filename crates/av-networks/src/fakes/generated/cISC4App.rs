// Fake of `av_iface::ApplicationInterface` that records calls and returns canned values.
// Use: `let f = FakeApplicationInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_app; struct FakeApplicationInterface: dyn av_iface::ApplicationInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use std::cell::{Ref, RefCell, RefMut}; use std::collections::BTreeMap; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "OnIdle", "RunMessageServerPump", "RunMessageServer2Pump", "RequestNewCity", "RequestLoadCity", "RequestCloseCity", "RequestSaveCity", "RequestQuit", "RequestQuitFromRegion", "RequestGoToRegionView", "LoadCity", "CloseCity", "SaveCity", "SaveCity_2", "SavePreferences", "EnableFullGamePauseOnAppFocusLoss", "ApplyVideoPreferences", "GetAutoVideoPreferences", "GetDebugFunctionalityEnabled", "SetDebugFunctionalityEnabled", "GetPopupDialogsEnabled", "SetPopupDialogsEnabled", "GetAppState", "GetMainWindow", "GetAppName", "GetAppIniFileName", "GetAppIniFilePath", "GetAppPreferencesFileName", "GetAppPreferencesFilePath", "GetFeatureManager", "GetCheatCodeManager", "GetNation", "GetRegion", "GetRegionalCity", "GetCity", "GetPreferences", "GetNewCitySpecification", "GetDebugConsole", "GetGimexFactory", "GetStringDetokenizer", "GetWinLocationSaver", "GetRenderProperties", "GetGlyphTextureManager", "GetLuaInterpreter", "GetTutorialRegistry", "IsRunFirstTimeAfterInstall", "GetAppDirectory", "GetCDAppDirectory", "GetDataDirectory", "GetCDDataDirectory", "GetPluginDirectory", "GetCDPluginDirectory", "GetSkuSpecificDirectory", "GetUserDataDirectory", "GetUserPluginDirectory", "GetRegionsDirectory", "GetMySimDirectory", "GetAlbumDirectory", "GetHTTPCacheDirectory", "GetTempDirectory", "GetExceptionReportsDirectory", "GetTestScriptDirectory", "AddDynamicLibraryByName", "AddDynamicLibraryByPath", "RegisterShutdownCallbackFunction", "UnregisterShutdownCallbackFunction"];
    iid Some(0x26ce01c0);
    impl av_iface::ApplicationInterface {
        3 fn on_idle(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        4 fn run_message_server_pump(p0: u32, p1: u32, p2: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 4)];
        5 fn run_message_server2_pump(p0: u32, p1: u32, p2: u32) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 4)];
        6 fn request_new_city(p0: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
        7 fn request_load_city() -> bool [] |v| v.int() as u8 != 0;
        8 fn request_close_city(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        9 fn request_save_city(p0: bool, p1: bool) -> bool [Arg::Bool(p0), Arg::Bool(p1)] |v| v.int() as u8 != 0;
        10 fn request_quit(p0: bool, p1: bool) -> bool [Arg::Bool(p0), Arg::Bool(p1)] |v| v.int() as u8 != 0;
        11 fn request_quit_from_region(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        12 fn request_go_to_region_view(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        13 fn load_city(p0: &EngineString, p1: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        14 fn close_city() -> bool [] |v| v.int() as u8 != 0;
        15 fn save_city(p0: bool) -> bool [Arg::Bool(p0)] |v| v.int() as u8 != 0;
        16 fn save_city_with_name(p0: &EngineString, p1: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Bool(p1)] |v| v.int() as u8 != 0;
        17 fn save_preferences() [];
        18 fn enable_full_game_pause_on_app_focus_loss(p0: bool) [Arg::Bool(p0)];
        19 fn apply_video_preferences(p0: &VideoPreferences) [Arg::Ref(crate::fakes::addr(p0), p0)];
        20 fn get_auto_video_preferences(p0: &mut VideoPreferences) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        21 fn get_debug_functionality_enabled() -> bool [] |v| v.int() as u8 != 0;
        22 fn set_debug_functionality_enabled(p0: bool) [Arg::Bool(p0)];
        23 fn get_popup_dialogs_enabled() -> bool [] |v| v.int() as u8 != 0;
        24 fn set_popup_dialogs_enabled(p0: bool) [Arg::Bool(p0)];
        25 fn get_app_state() -> i32 [] |v| v.int() as i32;
        26 fn get_main_window() -> Option<Rc<dyn WinInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn WinInterface>>::new(v)).value();
        27 fn get_app_name(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        28 fn get_app_ini_file_name(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        29 fn get_app_ini_file_path(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        30 fn get_app_preferences_file_name(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        31 fn get_app_preferences_file_path(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        32 fn get_feature_manager() -> Option<Rc<dyn FeatureManagerInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn FeatureManagerInterface>>::new(v)).value();
        33 fn get_cheat_code_manager() -> Option<Rc<CheatCodeManager>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<CheatCodeManager>>::new(v)).value();
        34 fn get_nation() -> Option<Rc<dyn NationInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NationInterface>>::new(v)).value();
        35 fn get_region() -> Option<Rc<dyn RegionInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn RegionInterface>>::new(v)).value();
        36 fn get_regional_city() -> Option<Rc<dyn RegionalCityInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn RegionalCityInterface>>::new(v)).value();
        37 fn get_city() -> Option<Rc<dyn CityInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn CityInterface>>::new(v)).value();
        38 fn get_preferences() -> Rc<Preferences> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<Preferences>>::new(v, "cISC4App::GetPreferences")).value();
        39 fn get_new_city_specification() -> Rc<NewCitySpec> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<NewCitySpec>>::new(v, "cISC4App::GetNewCitySpecification")).value();
        40 fn get_debug_console() -> Option<Rc<DebugConsole>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<DebugConsole>>::new(v)).value();
        41 fn get_gimex_factory() -> Option<Rc<GimexFactory>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<GimexFactory>>::new(v)).value();
        42 fn get_string_detokenizer() -> Option<Rc<dyn StringDetokenizerInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn StringDetokenizerInterface>>::new(v)).value();
        43 fn get_win_location_saver() -> Option<Rc<dyn ISLWinLocationSaver>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn ISLWinLocationSaver>>::new(v)).value();
        44 fn get_render_properties() -> Option<Rc<dyn RenderPropertiesInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn RenderPropertiesInterface>>::new(v)).value();
        45 fn get_glyph_texture_manager() -> Option<Rc<dyn GlyphTextureManagerInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn GlyphTextureManagerInterface>>::new(v)).value();
        46 fn get_lua_interpreter() -> Option<Rc<dyn LuaInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LuaInterface>>::new(v)).value();
        47 fn get_tutorial_registry() -> Rc<AppTutorialRegistry> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<AppTutorialRegistry>>::new(v, "cISC4App::GetTutorialRegistry")).value();
        48 fn is_run_first_time_after_install() -> bool [] |v| v.int() as u8 != 0;
        49 fn get_app_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        50 fn get_cd_app_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        51 fn get_data_directory(p0: &mut EngineString, p1: i32) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(p1 as u64, 4)];
        52 fn get_cd_data_directory(p0: &mut EngineString, p1: i32) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(p1 as u64, 4)];
        53 fn get_plugin_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        54 fn get_cd_plugin_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        55 fn get_sku_specific_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        56 fn get_user_data_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        57 fn get_user_plugin_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        58 fn get_regions_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        59 fn get_my_sim_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        60 fn get_album_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        61 fn get_http_cache_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        62 fn get_temp_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        63 fn get_exception_reports_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        64 fn get_test_script_directory(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        65 fn add_dynamic_library_by_name(p0: &EngineString, p1: Option<&mut EngineString>, p2: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), match p1 { Some(x) => Arg::Mut(crate::fakes::addr(&*x), x), None => Arg::Ptr(0) }, Arg::Bool(p2)] |v| v.int() as u8 != 0;
        66 fn add_dynamic_library_by_path(p0: &EngineString, p1: bool) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Bool(p1)] |v| v.int() as u8 != 0;
        67 fn register_shutdown_callback_function(p0: Option<fn(*mut c_void) -> bool>, p1: *mut c_void) -> bool [match p0 { Some(x) => Arg::Ptr(x as usize), None => Arg::Ptr(0) }, Arg::Ptr(p1 as *const () as usize)] |v| v.int() as u8 != 0;
        68 fn unregister_shutdown_callback_function(p0: Option<fn(*mut c_void) -> bool>, p1: *mut c_void) [match p0 { Some(x) => Arg::Ptr(x as usize), None => Arg::Ptr(0) }, Arg::Ptr(p1 as *const () as usize)];
    }
}
