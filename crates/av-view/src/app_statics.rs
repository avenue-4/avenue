//! The calls of the views into the app (`avenue::sl`, the app's dialog services, its key
//! accelerator loader and the platform's 3D compose), through the static-class slot
//! `ctx().app_statics()` that the avenue fills at boot ([`av_api::app::AppStaticsInterface`]).
//!
//! Unlike the original game, these were direct calls inside avenue before the split
//! (docs/ARCHITECTURE-TARGET.md 11.1, S3); the names and arguments are the same. With the slot
//! empty each answers what the app answers with the SL globals null (no compose hook: nothing); the
//! scripted modal dialog, which reads `SL::spSC4` unchecked, needs the app.

use av_api::iface::{PersistResourceManagerInterface, ResourceKey};
use av_api::services::ctx;
use std::rc::Rc;

/// `avenue::sl::sl_string_load`.
pub fn sl_string_load(group: u32, instance: u32, convert_tokens: bool) -> Option<String> {
    ctx().try_app_statics()?.sl_string_load(group, instance, convert_tokens)
}

/// `avenue::sl::sc4_load_string`.
pub fn load_string(group: u32, instance: u32) -> Option<String> {
    ctx().try_app_statics()?.load_string(group, instance)
}

/// `avenue::sl::sl_string`.
pub fn sl_string(group: u32, instance: u32) -> Option<String> {
    ctx().try_app_statics()?.sl_string(group, instance)
}

/// `avenue::sl::rm()`.
pub fn rm() -> Option<Rc<dyn PersistResourceManagerInterface>> {
    ctx().try_app_statics()?.rm()
}

/// `avenue::sl::gs()`.
pub fn gs() -> Option<Rc<dyn av_win::draw::GraphicSystemInterface>> {
    ctx().try_app_statics()?.gs()
}

/// `avenue::sl::preferences()`, as the bytes face of the same block.
pub fn preferences() -> Option<Rc<av_api::app::Preferences>> {
    ctx().try_app_statics()?.preferences()
}

/// `avenue::sl::sc4_create_window_from_script`.
pub fn create_window_from_script_key(key: &ResourceKey, parent: &av_win::WinRef, id: u32) -> Option<av_win::WinRef> {
    ctx().try_app_statics()?.create_window_from_script_key(key, parent, id)
}

/// `avenue::sl::sc4_create_window_from_script_opt`.
pub fn create_window_from_script_opt(
    key: &ResourceKey,
    parent: Option<&av_win::WinRef>,
    id: u32,
) -> Option<av_win::WinRef> {
    ctx().try_app_statics()?.create_window_from_script_opt(key, parent, id)
}

/// `avenue::sl::sc4_create_window_from_script_iid`.
pub fn create_window_from_script_iid(
    key: &ResourceKey,
    parent: &av_win::WinRef,
    id: u32,
    iid: u32,
) -> Option<av_win::WinRef> {
    ctx().try_app_statics()?.create_window_from_script_iid(key, parent, id, iid)
}

/// `avenue::sl::sc4_create_window_from_script_instance`.
pub fn create_window_from_script_instance(
    instance: u32,
    parent: &av_win::WinRef,
    id: u32,
    iid: u32,
) -> Option<av_win::WinRef> {
    ctx().try_app_statics()?.create_window_from_script_instance(instance, parent, id, iid)
}

/// `avenue::app::do_scripted_modal_dialog`.
pub fn do_scripted_modal_dialog(instance: u32, id: u32) -> u32 {
    ctx().app_statics().do_scripted_modal_dialog(instance, id)
}

/// `avenue::com::classes_misc::load_key_accelerator`.
pub fn load_key_accelerator(instance: u32) -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>> {
    ctx().try_app_statics()?.load_key_accelerator(instance)
}

/// `avenue::platform::compose_3d`.
pub fn compose_3d(area: framework::math::Rect) {
    if let Some(s) = ctx().try_app_statics() {
        s.compose_3d(area);
    }
}
