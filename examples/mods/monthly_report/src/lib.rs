//! Monthly Report: the example code mod of docs/MODDING.md.
//!
//! - a settings page, declared in [`Hooks::register`] (the keys also appear in `mod.toml`);
//! - one hook, [`Hooks::month`], that writes a line to the log each simulated month (or every N months).
//!
//! It changes nothing in the game: it only reads the date the simulator hands it.
//!
//! Not kept from the previous API: the "About" window with its "Log now" button (the current `mod_api` has no
//! windows) and the `mod.toml`-driven config listener (settings are read with `SimView::setting` at each call,
//! so an edit applies at once).

use std::sync::atomic::{AtomicU32, Ordering};

use avenue_mod_api::{
    Date, Hook, Hooks, MonthEvent, Registrar, SettingKind, SettingSpec, SettingValue, SimHost, SimView,
};

/// The settings, as the mod reads them for one month.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub every: i64,
    pub style: usize,
    pub prefix: String,
}

impl Settings {
    /// Reads every key from the host, falling back to the declared defaults.
    pub fn read(view: &dyn SimView) -> Settings {
        let int = |k: &str, d: i64| match view.setting(k) {
            Some(SettingValue::Int(v)) => v,
            _ => d,
        };
        Settings {
            enabled: !matches!(view.setting("enabled"), Some(SettingValue::Bool(false))),
            every: int("every", 1),
            style: int("style", 0) as usize,
            prefix: match view.setting("prefix") {
                Some(SettingValue::Text(t)) => t,
                _ => "Month".into(),
            },
        }
    }
}

/// The line for one month, from the settings (`style` 1 is "long").
pub fn month_line(s: &Settings, d: &Date) -> String {
    match s.style {
        1 => format!("{} {:02}/{} (day number {})", s.prefix, d.month, d.year, d.day_number),
        _ => format!("{} {}/{}", s.prefix, d.month, d.year),
    }
}

#[derive(Default)]
pub struct MonthlyReport {
    months: AtomicU32,
}

impl MonthlyReport {
    /// The months seen since the game started.
    pub fn months_seen(&self) -> u32 {
        self.months.load(Ordering::Relaxed)
    }
}

impl Hooks for MonthlyReport {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.setting(SettingSpec { key: "enabled", label: "Log each month", kind: SettingKind::Bool { default: true } });
        r.setting(SettingSpec {
            key: "every",
            label: "Every N months",
            kind: SettingKind::Int { default: 1, min: 1, max: 12 },
        });
        r.setting(SettingSpec {
            key: "style",
            label: "Line style",
            kind: SettingKind::Choice { default: 0, options: &["short", "long"] },
        });
        r.setting(SettingSpec { key: "prefix", label: "Line prefix", kind: SettingKind::Text { default: "Month" } });
    }

    fn month(&self, host: &mut dyn SimHost, e: &mut MonthEvent) {
        let n = self.months.fetch_add(1, Ordering::Relaxed) + 1;
        let s = Settings::read(host);
        if s.enabled && s.every > 0 && i64::from(n) % s.every == 0 {
            host.log(&month_line(&s, &e.date));
        }
    }
}

avenue_mod_api::export!(MonthlyReport);

#[cfg(test)]
mod tests;
