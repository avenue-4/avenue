//! The IME proxy service is registered when the original registers it: with the default preferences and the window library's COM director present, the system services hold WinIMEProxy (service 0x2ac45449).
//! The default preference byte at 0x4ef is 1 (the preferences constructor stores 0x01000101 at 0x4ec), so no preference or platform check turns the IME services off by default.
//! Before the fix the window library's director answered the proxy class with its own non-service object, and `AddSystemServices` added nothing.

use av_base::Framework;
use avenue::app::Application;
use avenue::app::prefs::off;

#[test]
fn default_preferences_enable_ime() {
    let app = Application::new("SimCity 4");
    assert_eq!(app.get_preferences().borrow().u8_at(off::IME_ENABLED), 1);
}

#[test]
fn default_preferences_register_the_ime_proxy() {
    av_iface::prelude::ctx().clear_services();
    av_win::services::clear_all();
    let fw = Framework::new();
    let app = Application::new("SimCity 4");
    assert!(app.add_com_directors());
    assert!(app.add_system_services());
    let ids: Vec<u32> = fw.services_ascending().iter().map(|s| s.service_id()).collect();
    assert!(ids.contains(&0x2ac45449), "cGZWinIMEProxy missing from {ids:x?}");
    av_iface::prelude::ctx().clear_services();
}
