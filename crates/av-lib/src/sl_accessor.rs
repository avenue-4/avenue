//! Functions that hand out and reset the globals held in `av_iface::sl`.
//! The app lifecycle hooks (`OnAppCreate`, `OnAppInit1`, `OnAppInit2`) need the app's services, so they live in `avenue::sl`.
//! `spTerrainView` is the one global that `av_iface::sl` does not yet have. Nothing here can store it through SL, so there is nothing to reset.
//! `ATM` and `AEMS` are system services, read through the context's typed accessors.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::sl;
use av_iface::{CityInterface, EngineString, NetworkManagerInterface, TerrainViewInterface};

/// Fills `s` with the application directory via the game interface. `s` is left unchanged when that interface is absent.
pub fn app_directory(s: &mut EngineString) {
    if let Some(app) = ctx().try_sc4() {
        app.get_app_directory(s);
    }
}

/// Fills `s` with the data directory (looked up with level -1) via the game interface. Does nothing without it.
pub fn data_directory(s: &mut EngineString) {
    if let Some(app) = ctx().try_sc4() {
        app.get_data_directory(s, -1);
    }
}

/// Fills `s` with the plugin directory via the game interface. Does nothing without it.
pub fn plugin_directory(s: &mut EngineString) {
    if let Some(app) = ctx().try_sc4() {
        app.get_plugin_directory(s);
    }
}

/// Fills `s` with the user data directory via the game interface. Does nothing without it.
pub fn user_data_directory(s: &mut EngineString) {
    if let Some(app) = ctx().try_sc4() {
        app.get_user_data_directory(s);
    }
}

/// The city and 3D view lifecycle hooks (`OnCityCreate`, `OnCityInit`, `OnCityShutdown`, `OnCityDestroy`, `OnView3DCreate`, `OnView3DInit`, `OnView3DShutdown`) now live beside the services table they write, in `av_iface::services::sl_accessor`. The re-export below keeps the old path working.
pub use av_iface::services::sl_accessor::{
    on_city_create, on_city_destroy, on_city_init, on_city_shutdown, on_view3d_create, on_view3d_init,
    on_view3d_shutdown,
};

/// Returns the terrain's view, or `None` when no terrain is set.
pub fn terrain_view() -> Option<Rc<dyn TerrainViewInterface>> {
    ctx().try_terrain()?.get_view()
}

/// Returns the 3D view's view manager. There is no null check on the 3D view itself.
pub fn view_manager() -> Option<Rc<dyn av_iface::ViewManager>> {
    ctx().view3d().get_view_manager()
}

/// Service ID of the animation tick manager, looked up through the framework. Its interface ID is `0x86ad_10ed`.
pub const SID_ANIMATION_TICK_MANAGER: u32 = 0x86ad_10ec;
pub const IID_ANIMATION_TICK_MANAGER: u32 = 0x86ad_10ed;
/// Service ID of the AEMS events interface, looked up through the framework. Its interface ID is `0x8c1f_aeb7`.
pub const SID_AEMS_EVENTS: u32 = 0xac1f_ae31;
pub const IID_AEMS_EVENTS: u32 = 0x8c1f_aeb7;

/// Looks up the animation tick manager (interface `0x86ad_10ed`, service `0x86ad_10ec`) through the framework's system-service lookup. Returns `None` without a framework. The lookup's reference is released on drop, so the caller gets the bare pointer.
pub fn atm_typed() -> Option<Rc<dyn av_iface::AnimationTickManagerInterface>> {
    av_iface::services::ctx().try_animation_tick_manager()
}

/// Looks up the AEMS events interface (interface `0x8c1f_aeb7`, service `0xac1f_ae31`) through the framework's system-service lookup. Returns `None` without a framework.
pub fn aems() -> Option<Rc<dyn av_iface::AEMSEvents>> {
    av_iface::services::ctx().try_aems_events()
}

/// Returns the network manager of the current city, or `None` when no city is set.
pub fn network_manager() -> Option<Rc<dyn NetworkManagerInterface>> {
    ctx().try_city()?.get_network_manager()
}

/// Returns the stored occupant manager, or `None` if unset.
pub fn occupant_manager() -> Option<Rc<dyn av_iface::OccupantManagerInterface>> {
    ctx().try_occupant_manager()
}

/// Returns the stored view utilities as-is, which may be `None`.
pub fn view_utilities() -> Option<Rc<dyn av_iface::ViewUtilitiesInterface>> {
    ctx().try_view_utilities()
}

/// Returns the stored city, or `None` if unset.
pub fn city() -> Option<Rc<dyn CityInterface>> {
    ctx().try_city()
}

/// Returns the stored terrain, or `None` if unset.
pub fn terrain() -> Option<Rc<dyn av_iface::TerrainInterface>> {
    ctx().try_terrain()
}

/// Returns the stored sound system, or `None` if unset.
pub fn ss() -> Option<Rc<dyn sl::SndSysInterface>> {
    ctx().try_ss()
}

/// Returns the stored resource manager, or `None` if unset.
pub fn rm() -> Option<Rc<dyn av_iface::PersistResourceManagerInterface>> {
    ctx().try_rm()
}
