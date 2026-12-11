use super::*;

/// The constructor's table: the RTD in the director (a `ComService` answering SystemServiceInterface),
/// DebugDisplayWindow in `Window`'s registry, the test service window nowhere.
#[test]
fn ctor_registers_the_classes() {
    let d = new_tools_com_director();
    let obj = d.get_class_object_rc(CLSID_REALTIME_DEBUG_DISPLAY, IID_SYSTEM_SERVICE).expect("RTD class");
    let svc = crate::com::com_service(&obj).expect("ComService").take_service().expect("service");
    assert_eq!(svc.service_id(), tools::ids::SID_REALTIME_DEBUG_DISPLAY);
    assert_eq!(svc.service_priority(), tools::ids::RTD_PRIORITY);
    assert!(d.get_class_object(CLSID_REALTIME_DEBUG_DISPLAY, IID_REALTIME_DEBUG_DISPLAY).is_some());
    assert!(d.get_class_object(CLSID_REALTIME_DEBUG_DISPLAY, 0x1234_5678).is_none());
    assert!(d.get_class_object(tools::ids::CLSID_WIN_TEST_SERVICE, framework::object::IID_OBJECT).is_none());
    assert!(av_win::com::registered_clsids().contains(&CLSID_WIN_DEBUG_DISPLAY));
    let win = av_win::com::create_window(CLSID_WIN_DEBUG_DISPLAY).expect("cGZWinDebugDisplay");
    assert_eq!(win.get_id(), tools::debug_display::WinDebugDisplay::window_id());
}

/// `Get()` is one director per thread, made once.
#[test]
fn get_is_a_singleton() {
    assert!(Rc::ptr_eq(&get(), &get()));
}

/// `PostAppInit` installs the spy hot key only with `-Spy`.
#[test]
fn post_app_init_spy_only_with_option() {
    let tools = tools::ToolsCOMDirector::new();
    assert!(!post_app_init(&tools, &CmdLine::new(vec!["sc4".into(), "-w".into()])));
    let wm = av_win::mgr::WindowManager::new();
    av_win::services::set_wm(Some(wm.clone()));
    let key = || {
        let inner = Rc::new(std::cell::RefCell::new(av_win::message::Message::new(5, 0x13, 1, 0)));
        av_win::message::Message::new(26, 0, 5, 0).with_payload(av_win::message::WinPayload::Envelope(inner))
    };
    assert!(!wm.run_key_filters(&mut key()), "no filter before");
    assert!(post_app_init(&tools, &CmdLine::new(vec!["sc4".into(), "-GZSpy".into()])));
    assert!(wm.run_key_filters(&mut key()), "the spy filter is on the key filters");
    av_win::services::set_wm(None);
}

/// `OnStart` on a framework whose root has the director: the hook goes in and the RTD becomes
/// the system service 0x8414a2c2; without the class it is still true and adds nothing.
#[test]
fn on_start_adds_hook_and_service() {
    let fw = av_base::Framework::new();
    assert!(on_start(&fw));
    assert!(fw.get_system_service(tools::ids::SID_REALTIME_DEBUG_DISPLAY).is_none());
    fw.com().root_director_mut().add_shared_director(get());
    assert!(on_start(&fw));
    let s = fw.get_system_service(tools::ids::SID_REALTIME_DEBUG_DISPLAY).expect("RTD service");
    assert_eq!(s.service_priority(), tools::ids::RTD_PRIORITY);
}
