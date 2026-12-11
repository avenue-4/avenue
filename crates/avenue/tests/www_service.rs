//! The WWW system service is constructed directly, since no class factory provides it. It is registered as a system service and pointed at the HTTP cache directory, with both usages enabled. Its post-init step runs, and the UI HTML hook is installed as the handler for `sc4://` URLs. The HTML window's initialisation finds the service through the system service lookup.

use std::rc::Rc;

use av_base::Framework;
use avenue::app::Application;

#[test]
fn www_system_is_created_and_set_up() {
    av_iface::prelude::ctx().clear_services();
    av_win::services::clear_all();
    let fw = Framework::new();
    let app = Application::new("SimCity 4");
    let dir = std::env::temp_dir().join(format!("sc4app_http_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let dirs = format!("{}/", dir.display());
    app.set_http_cache_directory_for_test(&dirs);
    assert!(app.add_system_services());
    let svc = fw
        .services_ascending()
        .into_iter()
        .find(|s| s.service_id() == 0x449b1939)
        .expect("cGZWWWSystem is a system service");
    assert_eq!(svc.service_priority(), 0);
    // the HTTP cache directory exists and the cache was initialized in it
    assert!(dir.is_dir());
    // Looks up the system service that the HTML window's initialisation depends on, using its two service identifiers.
    let h = av_win::html::WinHTML::new();
    let w: av_win::win::WinRef = h.clone();
    assert!(w.init());
    assert!(h.www.borrow().is_some(), "cGZWinHTML::Init found the WWW system");
    let www = h.www.borrow().clone().unwrap();
    let sys =
        framework::object::RoleLookup::role::<dyn av_win::www::WWWSystemInterface>(&www).expect("cIGZWWWSystem face");
    // a network document fails offline as in the original
    assert_eq!(sys.load_document(&av_win::www::URL::from_str("http://example.invalid/x.htm"), None, 0, 0, false), 0);
    // the sc4:// handler is installed: it claims the URL (no resource manager here, so the load
    // fails, but the handler served it: a result went to the target and a job id came back)
    struct Count(std::cell::Cell<u32>);
    impl framework::message2::MessageTarget2Interface for Count {
        fn do_message(&self, m: &framework::message2::MessageRef) -> bool {
            if m.get_type() == av_win::www::system::MSG_JOB_RESULT {
                self.0.set(self.0.get() + 1);
            }
            true
        }
    }
    let c = Rc::new(Count(std::cell::Cell::default()));
    let id = sys.load_document(&av_win::www::URL::from_str("sc4://html/x"), Some(c.clone()), 0, 0, false);
    assert!(id >= 2);
    assert_eq!(c.0.get(), 1);
    drop(www);
    let _ = std::fs::remove_dir_all(&dir);
    av_iface::prelude::ctx().clear_services();
}
