use super::*;

fn parse(v: &str) -> Option<(String, String, bool)> {
    parse_gz_log_switch(v).map(|(f, g, k)| (f.as_str().to_string(), g.as_str().to_string(), k))
}

/// Parses the `-Log:` switch: the file name, then the groups joined with ", ". A trailing empty token is dropped, and the first dropped empty token sets the fourth argument.
#[test]
fn log_switch_split() {
    assert_eq!(parse(""), None);
    assert_eq!(parse("log.txt"), Some(("log.txt".into(), String::new(), false)));
    assert_eq!(parse("log.txt,all"), Some(("log.txt".into(), "all".into(), false)));
    assert_eq!(parse("log.txt, 3 sim ,ui"), Some(("log.txt".into(), "3 sim, ui".into(), false)));
    // ParseDelimitedText keeps the empty token between two commas at the end.
    assert_eq!(parse("log.txt,all,,"), Some(("log.txt".into(), "all".into(), true)));
    assert_eq!(parse("log.txt,,,"), Some(("log.txt".into(), String::new(), true)));
}

/// The `CreateLog` call reaches the `Log` service set up by system-services registration: the file is opened and the back end receives the levels.
#[test]
fn log_reaches_the_service() {
    use std::cell::RefCell;
    let svc = Rc::new(RefCell::new(tools::log::service::LogService::new()));
    av_iface::prelude::ctx().add_service_face_any(
        tools::ids::SID_LOG_SERVICE,
        tools::ids::IID_LOG_SERVICE,
        svc.clone(),
    );
    av_lib::command_support::set_gz_log_service_source(Some(crate::app::services::log::service_source));
    let dir = std::env::temp_dir().join(format!("wr5_gzlog_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("gz.log").to_string_lossy().into_owned();
    let (f, g, keep) = parse_gz_log_switch(&format!("{file},5 sim")).unwrap();
    assert!(av_lib::command_support::create_log(&f, &g, true, keep));
    assert!(std::path::Path::new(&file).exists());
    let be = svc.borrow().get_output_back_end("5 sim").expect("back end named by the groups");
    assert_eq!(be.get_output_level(Some("sim")), 5);
    assert_eq!(be.get_output_level(Some("other")), 0);
    av_lib::command_support::set_gz_log_service_source(None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Shutdown: `CloseCity` with no city open closes nothing, then `ShutdownWinCtrlMgr` and `SavePreferences` run; returns true.
#[test]
fn pre_framework_shutdown_runs_close_city_first() {
    let app = Application::new("SimCity 4");
    let dir = std::env::temp_dir().join(format!("wr5_shut_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    *app.dirs.user_data.borrow_mut() = format!("{}/", dir.to_string_lossy());
    assert!(app.get_city().is_none());
    assert!(app.pre_framework_shutdown());
    assert!(app.get_city().is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `SetupFPU` and `DisableOSMessageBoxAlerts` are empty on macOS: calling them changes nothing.
#[test]
fn fpu_and_alerts_are_empty() {
    crate::app::setup_fpu();
    crate::app::disable_os_message_box_alerts();
}
