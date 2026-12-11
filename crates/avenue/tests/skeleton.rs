//! The implemented pieces of the skeleton are the app constructor, the plain getters and the directory getters. Everything else is `todo!()` until its card lands.
use avenue::Application;

/// The constructor sets `debugFunctionalityEnabled = 256`, with one flag byte set to 0 and the following byte set to 1, and sets `isRunFirstTimeAfterInstall = 1`, `appState` to 0, and the service to (102, -2000000).
/// As its last step it hands the embedded base field to `SL::OnAppCreate`.
#[test]
fn ctor_members_and_sl_app() {
    let app = Application::new("SimCity 4");
    assert!(std::rc::Rc::ptr_eq(&avenue::sl::sc4().unwrap(), &app));
    assert!(!app.get_debug_functionality_enabled());
    assert!(app.get_popup_dialogs_enabled());
    assert!(app.is_run_first_time_after_install());
    assert_eq!(app.get_app_state(), 0);
    assert_eq!(av_base::Service::service_id(&*app), 0x66);
    assert_eq!(av_base::Service::service_priority(&*app), -2_000_000);
    assert_eq!(av_base::FrameworkApp::module_name(&*app), "SimCity 4");
    avenue::sl::clear();
}

/// The ini and preferences filenames are fixed strings: "`SimCity` 4.ini" and, when the app name is empty, "`SimCity` 4.cfg".
/// The regions directory is built lazily by appending "Regions" and "/" to the user data directory.
#[test]
fn file_names_and_lazy_directories() {
    let app = Application::new("SimCity 4");
    assert_eq!(app.get_app_ini_file_name(), "SimCity 4.ini");
    assert_eq!(app.get_app_preferences_file_name(), "SimCity 4.cfg");
    assert_eq!(app.get_regions_directory(), "Regions/");
    avenue::sl::clear();
}
