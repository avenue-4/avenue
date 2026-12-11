//! The calls of the region code into the app's `sl` module, through the static-class slot
//! `ctx().app_statics()` that the avenue fills at boot ([`av_api::app::AppStaticsInterface`]).
//!
//! Unlike the original game, these were `crate::sl::*` calls inside avenue before the split
//! (docs/ARCHITECTURE-TARGET.md 11.1, S3); the names and arguments are the same. With the slot
//! empty (this crate's own tests) each answers what `avenue::sl` answers with the SL globals null.

use av_api::services::ctx;
use std::rc::Rc;

/// `avenue::sl::sl_string_load`.
pub fn sl_string_load(group: u32, instance: u32, convert_tokens: bool) -> Option<String> {
    ctx().try_app_statics()?.sl_string_load(group, instance, convert_tokens)
}

/// `avenue::sl::sl_buffer_load_path`.
pub fn sl_buffer_load_path(path: &str) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    ctx().try_app_statics()?.sl_buffer_load_path(path)
}

/// `avenue::sl::sl_buffer_load_key`.
pub fn sl_buffer_load_key(type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    ctx().try_app_statics()?.sl_buffer_load_key(type_id, group, instance)
}

/// `avenue::sl::rm()`.
pub fn rm() -> Option<Rc<dyn av_api::iface::PersistResourceManagerInterface>> {
    ctx().try_app_statics()?.rm()
}

/// `avenue::sl::sc4()` -> `get_regions_directory()`.
pub fn regions_directory() -> Option<String> {
    ctx().try_app_statics()?.regions_directory()
}

/// `avenue::sl::win_sc4_app()`.
pub fn win_app() -> Option<Rc<dyn av_api::WinAppInterface>> {
    ctx().try_app_statics()?.win_app()
}

/// `avenue::sl::win_sc4_app()` -> `current_screen`.
pub fn win_app_current_screen() -> Option<av_win::WinRef> {
    ctx().try_app_statics()?.win_app_current_screen()
}
