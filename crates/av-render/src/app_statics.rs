//! The calls of the renderer into the app (`sl`, the command line), through the static-class slot
//! `ctx().app_statics()` that the app fills at boot ([`av_api::app::AppStaticsInterface`]).
//!
//! Unlike the original game, these were direct calls inside the app before the split
//! (docs/ARCHITECTURE-TARGET.md 11.1, S3); the names and arguments are the same. With the slot
//! empty (this crate's own tests) each answers what the app answers with the SL globals null; the
//! command line is then read as having no switch.

use av_api::services::ctx;
use std::rc::Rc;

/// `avenue::sl::sl_buffer_load`.
pub fn sl_buffer_load(type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    ctx().try_app_statics()?.sl_buffer_load(type_id, group, instance)
}

/// `avenue::app::prefs::CmdLine { args }.is_switch_present(name, value, quotes)`.
pub fn cmd_line_is_switch_present(args: &[String], name: &str, value: &mut Vec<u8>, quotes: bool) -> bool {
    ctx().try_app_statics().is_some_and(|s| s.cmd_line_is_switch_present(args, name, value, quotes))
}
