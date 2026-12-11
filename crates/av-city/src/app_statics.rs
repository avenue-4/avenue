//! The calls of the city into the app (`avenue::sl`, the app's av_image factory), through the
//! static-class slot `ctx().app_statics()` that the avenue fills at boot
//! ([`av_api::app::AppStaticsInterface`]).
//!
//! Unlike the original game, these were direct calls inside avenue before the split
//! (docs/ARCHITECTURE-TARGET.md 11.1, S3); the names and arguments are the same. With the slot
//! empty (this crate's own tests) each answers what the app answers with the SL globals null; the
//! av_image factory, which the app builds on the stack, needs the app.

use av_api::services::ctx;
use std::rc::Rc;

/// `avenue::sl::rm()`.
pub fn rm() -> Option<Rc<dyn av_api::iface::PersistResourceManagerInterface>> {
    ctx().try_app_statics()?.rm()
}

/// `avenue::sl::sc4_create_window_from_script`.
pub fn create_window_from_script_key(
    key: &av_api::iface::ResourceKey,
    parent: &av_win::WinRef,
    id: u32,
) -> Option<av_win::WinRef> {
    ctx().try_app_statics()?.create_window_from_script_key(key, parent, id)
}

/// `avenue::gz_gimex_factory::GimexFactory::new()`.
pub fn new_gimex_factory() -> Rc<dyn av_api::gz::GimexFactoryInterface> {
    ctx().app_statics().new_gimex_factory()
}
