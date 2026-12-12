//! Every integration test of this crate in one binary (autotests = false in Cargo.toml): one link instead of one per
//! file. A new tests/<name>.rs must be listed here, or it is not run.

#[path = "attachments.rs"]
mod attachments;
#[path = "batch.rs"]
mod batch;
#[path = "behaviour.rs"]
mod behaviour;
#[path = "budget.rs"]
mod budget;
#[path = "compat_stamp.rs"]
mod compat_stamp;
#[path = "dispatch.rs"]
mod dispatch;
#[path = "dispatch_paths.rs"]
mod dispatch_paths;
#[path = "edge_table.rs"]
mod edge_table;
#[path = "founders_fund.rs"]
mod founders_fund;
#[path = "jobs.rs"]
mod jobs;
#[path = "live.rs"]
mod live;
#[path = "live_paths.rs"]
mod live_paths;
#[path = "load.rs"]
mod load;
#[path = "locales.rs"]
mod locales;
#[path = "manifest_rules.rs"]
mod manifest_rules;
#[path = "native_abi.rs"]
mod native_abi;
#[path = "no_mod.rs"]
mod no_mod;
#[path = "package.rs"]
mod package;
#[path = "parts.rs"]
mod parts;
#[path = "pins.rs"]
mod pins;
#[path = "screen.rs"]
mod screen;
#[path = "settings_schema.rs"]
mod settings_schema;
#[path = "sim_access.rs"]
mod sim_access;
#[path = "site.rs"]
mod site;
#[path = "site_hooks.rs"]
mod site_hooks;
#[path = "subscribers.rs"]
mod subscribers;
#[path = "support.rs"]
mod support;
#[path = "support_matrix.rs"]
mod support_matrix;
#[path = "system_binding.rs"]
mod system_binding;
#[path = "systems.rs"]
mod systems;
#[path = "transport_map_palette.rs"]
mod transport_map_palette;
#[path = "ui_input.rs"]
mod ui_input;
#[path = "v2.rs"]
mod v2;
#[path = "visuals.rs"]
mod visuals;
#[path = "wasm_guide.rs"]
mod wasm_guide;
#[path = "wasm_mods.rs"]
mod wasm_mods;
#[path = "wasm_real_guest.rs"]
mod wasm_real_guest;
#[path = "world_build.rs"]
mod world_build;
#[path = "world_view.rs"]
mod world_view;
