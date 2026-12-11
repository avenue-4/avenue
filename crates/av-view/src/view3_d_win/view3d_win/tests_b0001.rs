//! The utility services the view hands to the popup-dialog checks.

use super::*;
use ::av_networks::fakes::FakeCityInterface;
use av_iface::prelude::ctx;

/// Behaviour: with a window manager and a city, no mouse button held, no modal window and an
/// unlocked city, the view's popup-safety check answers true (debt popup, deferred messages and the
/// `ProcessCommand` case all go through this wiring).
/// Why: the original's popup check reads the key state and asks the window manager and the city
/// without any null check, so the view must supply all of them; leaving the key state out panics.
#[test]
fn the_view_supplies_every_service_the_popup_check_reads() {
    let wm = av_win::mgr::WindowManager::new();
    wm.init();
    av_win::services::set_wm(Some(wm));
    let city = FakeCityInterface::new("city");
    ctx().set_city(Some(city as Rc<dyn av_iface::CityInterface>));

    let safe = with_utility_services(av_lib::utility::get_popup_modal_dialogs_safe);
    ctx().set_city(None);
    let without_city = with_utility_services(av_lib::utility::get_popup_modal_dialogs_safe);
    av_win::services::set_wm(None);

    assert!(safe, "window manager, key state and an unlocked city: popups are safe");
    assert!(!without_city, "no city: popups are not safe");
}
