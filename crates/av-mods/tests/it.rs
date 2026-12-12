//! Every integration test of this crate in one binary (autotests = false in Cargo.toml): one link instead of one per
//! file. A new tests/<name>.rs must be listed here, or it is not run.

/// Serialises the builds of `tests/fixtures/provider-guest`: two tests build it into the same `target/provider-guest`,
/// and two cargo runs writing one output folder at once can leave a test without its `.wasm`.
pub(crate) static PROVIDER_GUEST_BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[path = "attachments.rs"]
mod attachments;
#[path = "batch.rs"]
mod batch;
#[path = "behaviour.rs"]
mod behaviour;
#[path = "budget.rs"]
mod budget;
#[path = "combined_mod.rs"]
mod combined_mod;
#[path = "compat_stamp.rs"]
mod compat_stamp;
#[path = "dispatch.rs"]
mod dispatch;
#[path = "dispatch_paths.rs"]
mod dispatch_paths;
#[path = "district_heating.rs"]
mod district_heating;
#[path = "domain_hooks.rs"]
mod domain_hooks;
#[path = "economy_guests.rs"]
mod economy_guests;
#[path = "edge_table.rs"]
mod edge_table;
#[path = "founders_fund.rs"]
mod founders_fund;
#[path = "grid_pages.rs"]
mod grid_pages;
#[path = "interfaces.rs"]
mod interfaces;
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
#[path = "object_handlers.rs"]
mod object_handlers;
#[path = "package.rs"]
mod package;
#[path = "parts.rs"]
mod parts;
#[path = "pins.rs"]
mod pins;
#[path = "provider_close.rs"]
mod provider_close;
#[path = "provider_instance.rs"]
mod provider_instance;
#[path = "route_hooks.rs"]
mod route_hooks;
#[path = "route_port.rs"]
mod route_port;
#[path = "route_proof.rs"]
mod route_proof;
#[path = "ruleset.rs"]
mod ruleset;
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
#[path = "slot_call.rs"]
mod slot_call;
#[path = "subscribers.rs"]
mod subscribers;
#[path = "support.rs"]
mod support;
#[path = "support_matrix.rs"]
mod support_matrix;
#[path = "system_binding.rs"]
mod system_binding;
#[path = "system_cascade.rs"]
mod system_cascade;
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
#[path = "wasm_only_profile.rs"]
mod wasm_only_profile;
#[path = "wasm_real_guest.rs"]
mod wasm_real_guest;
#[path = "world_build.rs"]
mod world_build;
#[path = "world_view.rs"]
mod world_view;
