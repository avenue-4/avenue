//! The template of a code mod (docs/MODDING.md): copy this folder to start one.
//!
//! - one hook, [`Hooks::tick`], run on each pass of the simulator;
//! - one setting, `report_every`, declared only in `mod.toml`: the game serves its value, the code only reads it;
//! - its texts in `locales/en.toml`: the setting's label for the settings page, and the `passes` string the code
//!   reads with `SimView::text` so the log line follows the player's language.
//!
//! Build it with `cargo build --release --target wasm32-unknown-unknown` and ship the `.wasm` as `mod.wasm` next
//! to `mod.toml` and `locales/`.

use std::sync::atomic::{AtomicU64, Ordering};

use avenue_mod_api::{Hook, Hooks, Registrar, SettingValue, SimHost, TickEvent};

/// The `passes` text of `locales/en.toml`, for a game that has no text for it (one before API 1.1).
const PASSES: &str = "simulation passes";
/// The default of `report_every` in `mod.toml`, for a game that has no value for it.
const REPORT_EVERY: u64 = 1000;

/// The mod. Hooks take `&self` and the mod is `Send + Sync`, so state lives in atomics.
#[derive(Default)]
pub struct Template {
    passes: AtomicU64,
}

impl Hooks for Template {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
    }

    fn tick(&self, host: &mut dyn SimHost, e: &mut TickEvent) {
        let n = self.passes.fetch_add(1, Ordering::Relaxed) + 1;
        let every = match host.setting("report_every") {
            Some(SettingValue::Int(every)) => u64::try_from(every).ok().filter(|&every| every > 0),
            _ => None,
        };
        if n.is_multiple_of(every.unwrap_or(REPORT_EVERY)) {
            let passes = host.text("passes").unwrap_or_else(|| PASSES.to_owned());
            host.log(&format!("{n} {passes}, day number {}", e.date.day_number));
        }
    }
}

// The one line that makes it a mod.
avenue_mod_api::export!(Template);

#[cfg(test)]
mod tests;
