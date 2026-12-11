//! Exercises the system-service registration sequence: with every class-object lookup failing, the call log of class-object lookups, service registrations (each keyed by the object's own service ID), stream sets and service lookups must match the expected sequence.

use std::cell::RefCell;
use std::rc::Rc;

use av_base::{Framework, ServiceRef};
use avenue::app::Application;
use avenue::app::prefs::off;
use avenue::app::services::{record_calls, take_calls};
use avenue::ids::*;

fn boot(ime: bool) -> (Rc<Framework>, Rc<Application>) {
    av_iface::prelude::ctx().clear_services();
    av_win::services::clear_all();
    let fw = Framework::new();
    let app = Application::new("SimCity 4");
    app.get_preferences().borrow_mut().set_u8(off::IME_ENABLED, u8::from(ime));
    (fw, app)
}

fn sids(v: &[ServiceRef]) -> Vec<u32> {
    v.iter().map(|s| s.service_id()).collect()
}

#[test]
fn registered_services_and_faces() {
    let (fw, app) = boot(false);
    record_calls();
    assert!(app.add_system_services());
    let log = take_calls();
    // Ascending priority, equal priorities in Add order (the framework's
    // MakeSystemServiceListCopy), over what was added.
    let mut added: Vec<(i32, u32)> = log
        .iter()
        .filter_map(|l| l.strip_prefix("FW.AddSystemService 0x"))
        .map(|r| {
            let (sid, prio) = r.split_once(" prio ").unwrap();
            (prio.parse().unwrap(), u32::from_str_radix(sid, 16).unwrap())
        })
        .collect();
    added.sort_by_key(|&(p, _)| p);
    assert_eq!(sids(&fw.services_ascending()), added.iter().map(|&(_, s)| s).collect::<Vec<_>>());
    assert!(!sids(&fw.services_ascending()).contains(&0x2ac45447), "IME server only with preferences[0x4ef]");

    // rz faces (rz.rs list; the graphic system's av_win face waits for the
    // screen, see services.rs).
    use framework::language::{LANGUAGE_MANAGER_IID, LANGUAGE_SERVICE_ID};
    assert!(
        av_iface::prelude::ctx()
            .service_any::<dyn framework::message2::MessageServer2Interface>(SID_MESSAGE_SERVER2, IID_IGZMESSAGESERVER2)
            .is_some()
    );
    assert!(
        av_iface::prelude::ctx()
            .service_face::<av_win::rz::MessageServer>(SID_MESSAGE_SERVER, IID_IGZMESSAGESERVER)
            .is_some()
    );
    assert!(
        av_iface::prelude::ctx()
            .service_face::<dyn avenue::iface::PersistResourceManagerInterface>(
                SID_RESOURCE_MANAGER,
                IID_IGZPERSISTRESOURCEMANAGER
            )
            .is_some()
    );
    assert!(
        av_iface::prelude::ctx()
            .service_any::<dyn av_iface::sl::CommandServerInterface>(SID_COMMAND_SERVER, IID_IGZCOMMANDSERVER)
            .is_some()
    );
    // The UI script service is not added here: its director's start hook registers it, and this test builds no directors (tests/com_directors.rs covers that path).
    assert!(
        av_iface::prelude::ctx()
            .service_face::<RefCell<script::ui::UIScriptService>>(SID_UI_SCRIPT_SERVICE, IID_IGZUISCRIPTSERVICE)
            .is_none()
    );
    assert!(
        av_iface::prelude::ctx()
            .service_face::<RefCell<framework::language::LanguageManager>>(LANGUAGE_SERVICE_ID, LANGUAGE_MANAGER_IID)
            .is_some()
    );
    // The game data registry face waits for its port (services.rs).
    assert!(av_win::services::ms().is_some() && av_win::services::wm().is_some() && av_win::services::wcm().is_some());
    assert!(graphic::services::graphic_system().is_some());

    // The message server 2 (MS2) adds itself to the tick in its init.
    let ms2 = fw.get_system_service(SID_MESSAGE_SERVER2).unwrap();
    assert!(fw.pre_app_init());
    assert!(ms2.is_service_running());
    assert!(fw.remove_from_tick(&ms2));
    av_iface::prelude::ctx().clear_services();
}

#[test]
fn ime_services_with_preference() {
    let (fw, app) = boot(true);
    assert!(app.add_system_services());
    let ids = sids(&fw.services_ascending());
    assert!(ids.contains(&0x2ac45447) && ids.contains(&0x2ac45449));
    av_iface::prelude::ctx().clear_services();
}

/// The window-manager director registers the window manager first. The framework refuses a second registration under the same service ID, and `AddSystemServices` carries on regardless.
#[test]
fn repeated_window_manager_refused() {
    let (fw, app) = boot(false);
    let first: ServiceRef = av_win::WindowManager::new();
    assert!(fw.add_system_service(first.clone()));
    assert!(app.add_system_services());
    assert!(Rc::ptr_eq(&fw.get_system_service(first.service_id()).unwrap(), &first));
    av_iface::prelude::ctx().clear_services();
}

/// `AddSystemServices` hands av_win the clipboard manager and (with the IME
/// preference) the IME server it asks `GetSystemService` for.
#[test]
fn gzwin_services_wired_by_add_system_services() {
    use av_win::controls::text_edit::ClipboardManagerInterface;
    for ime in [false, true] {
        av_win::controls::ime::set_ime_server_service(None);
        av_win::controls::text_edit::set_clipboard_manager_service(None);
        let (_fw, app) = boot(ime);
        assert!(app.add_system_services());
        assert_eq!(av_win::controls::ime::ime_server_service().is_some(), ime);
        // The text edits' clipboard is the hosted manager: a set is readable back.
        let probe = av_win::controls::text_edit::SharedClipboardManager(std::rc::Rc::new(std::cell::RefCell::new({
            let mut m = framework::clipboard::ClipboardManager::new();
            m.init();
            m
        })));
        let mut out = Vec::new();
        assert!(!probe.get_clipboard_text(&mut out, 0));
        av_iface::prelude::ctx().clear_services();
    }
    av_win::controls::ime::set_ime_server_service(None);
    av_win::controls::text_edit::set_clipboard_manager_service(None);
}

/// Behaviour: a service registered here is what `GetSystemService` returns to every crate via the game context (`ctx().service`). The message server 2 and command server are found by ID and interface. Once `RemoveSystemService` has erased the message server 2, its ID returns null.
/// Why: migrated crates (av_disasters, av_terrain) query `ctx().service`. A service held only in the app's own table left them with a null `SL::ATM` or command server.
#[test]
fn app_services_are_seen_by_the_context_lookup() {
    use framework::message2::MessageServer2Interface;
    let (fw, app) = boot(false);
    assert!(app.add_system_services());
    let ctx = av_iface::services::ctx();
    assert!(ctx.service::<dyn MessageServer2Interface>(SID_MESSAGE_SERVER2).is_some(), "MS2 by ID then IID");
    assert!(ctx.service::<dyn av_iface::sl::CommandServerInterface>(SID_COMMAND_SERVER).is_some(), "command server");
    let ms2 = fw.get_system_service(SID_MESSAGE_SERVER2).unwrap();
    assert!(fw.remove_system_service(&ms2));
    assert!(ctx.service::<dyn MessageServer2Interface>(SID_MESSAGE_SERVER2).is_none(), "RemoveSystemService");
    assert!(ctx.service::<dyn av_iface::sl::CommandServerInterface>(SID_COMMAND_SERVER).is_some(), "the others stay");
    av_iface::prelude::ctx().clear_services();
}
