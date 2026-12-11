//! What the preview's HUD shows, and what the game would hold behind it.
//!
//! [`PreviewCityState`] wraps the exact schema the game fills each frame ([`UiStateSnapshot`]) and adds replicas of
//! the game's hidden state machines: the Establish City dialog, the abandon question, the mega city conversion, the
//! backup restore, the save-compatibility prompt and a city that runs by itself. Every call a template can make is
//! handled by [`PreviewCityState::apply`], one `match` with an arm per call and no catch-all, so a call added to the
//! UI layer stops the preview compiling until it has a handler. Each handler names the game function it mirrors in
//! its doc comment ("Game ref").

pub mod city;
pub mod options;
pub mod region;
pub mod sim;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use avenue_ui::{UiCall, UiInput, UiStateSnapshot};
use serde::Deserialize;

use crate::api::Locale;
use crate::mods::ModCatalog;

pub use sim::SimClock;

/// How long a dialog's job (a mega city conversion, a backup restore) runs in the preview, in seconds.
pub const JOB_SECONDS: f32 = 1.5;
/// How long the compatibility prompt's backup runs, in seconds.
pub const COMPAT_SECONDS: f32 = 1.0;
/// How long the region's "saved" note stays, in seconds.
pub const SAVED_SECONDS: f32 = 2.0;
/// How long a toast the preview raised stays, in seconds.
pub const TOAST_SECONDS: f32 = 4.0;
/// The id of the sample city on the sample region's map.
pub const SAMPLE_CITY: &str = "big-city";

/// What the preview's HUD shows and what the game would hold behind it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewCityState {
    /// Exactly the schema the game fills: what the templates read.
    pub snapshot: UiStateSnapshot,
    /// The game's hidden state that decides the snapshot, replicated.
    pub world: World,
}

/// The game's hidden state behind the snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    /// The city as it was when the player went to the region: put back when a city is played again.
    pub city_kept: Option<Box<UiStateSnapshot>>,
    pub locale: Locale,
    /// Night over the city: only the backdrop changes (the snapshot has no key for it).
    pub night: bool,
    /// The running city.
    pub sim: SimClock,
    /// The game's own question on screen, and what answering it does.
    pub pending: Option<PendingModal>,
    /// The mega city conversion's job, while it runs.
    pub mega: Job,
    /// The backup restore's job, while it runs.
    pub restore: Job,
    /// The compatibility prompt's backup, while it runs.
    pub compat: Job,
    /// The Giant City mod counts as running: the region offers the conversion.
    pub large_city_running: bool,
    /// The next job (conversion, restore, compatibility backup) fails.
    pub fail_next: bool,
    /// The radio's station, an index into [`city::STATIONS`].
    pub radio: usize,
    /// The Sim followed in MySim mode.
    pub followed: Option<String>,
    /// The tutorial's step, an index into [`city::TUTORIAL`].
    pub tutorial_step: usize,
    /// The toasts the preview raised, by id, with the seconds they have left.
    pub toasts: Vec<(String, f32)>,
    /// Numbers the next toast, region and backup ids.
    pub serial: u64,
    /// Seconds the region's "saved" note has left.
    pub saved_left: f32,
    /// Where on the region's map the city being played was founded, until it is on the map.
    pub plot: Option<(f32, f32)>,
    /// The region city being played (empty for a city founded since the region was last shown).
    pub playing: String,
    /// The regions not shown, by id, as they were left.
    pub regions: BTreeMap<String, avenue_ui::state::RegionState>,
    /// Each budget line's value and monthly amount as first seen: a stepped line's amount follows its value.
    pub budget_base: BTreeMap<String, (f32, i64)>,
}

/// A question of the game's own on screen (`modal`), and what its answer does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingModal {
    /// The Establish City dialog: answer 1 founds the city and enters Mayor mode.
    Establish,
    /// Abandoning a city of the region: answer 1 removes it.
    Abandon { city: String },
}

/// A dialog with a job that runs for a while in the preview (the game runs it on a thread of its own).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Job {
    /// The dialog is open.
    pub open: bool,
    /// Seconds left, while the job runs.
    pub left: Option<f32>,
    /// What it works on (the backup's id for a restore, the city to enter after the compatibility backup).
    pub target: String,
    /// Why the last job failed.
    pub error: String,
}

impl Job {
    #[must_use]
    pub fn running(&self) -> bool {
        self.left.is_some()
    }
}

/// What a call did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Whether the game runs the call (false: it logs it and does nothing).
    pub wired: bool,
    /// What changed, in a few words.
    pub effect: String,
    /// A built-in theme to switch to (`ui.setTheme`): the engine reloads the session with it, keeping the HUD's own
    /// state.
    pub reload_builtin: Option<String>,
}

impl Applied {
    /// A call the game runs, with what it did.
    pub fn done(effect: impl Into<String>) -> Applied {
        Applied { wired: true, effect: effect.into(), reload_builtin: None }
    }

    /// A call the game does not run.
    pub fn unwired(effect: impl Into<String>) -> Applied {
        Applied { wired: false, effect: effect.into(), reload_builtin: None }
    }
}

impl PreviewCityState {
    /// The sample city in full swing, and its region: the Console's sample state, with the region's backups and the
    /// HUD's own options added.
    ///
    /// # Panics
    /// Never in a released build: the fixture is part of the crate and a test reads it.
    #[must_use]
    pub fn sample() -> PreviewCityState {
        let snapshot = serde_json::from_str(include_str!("../../assets/sample_city.json")).expect("the sample reads");
        let world = World { playing: SAMPLE_CITY.to_owned(), ..World::default() };
        PreviewCityState { snapshot, world }
    }

    /// Runs one call of the HUD the way the game would.
    pub fn apply(&mut self, call: &UiCall, mods: &mut dyn ModCatalog) -> Applied {
        match call {
            UiCall::SimSetSpeed(speed) => city::set_speed(self, *speed),
            UiCall::CitySetMode(mode) => city::set_mode(self, *mode),
            UiCall::CameraZoom(steps) => city::zoom(self, *steps),
            UiCall::CameraRotate(turns) => city::rotate(self, *turns),
            UiCall::ToolSelect { kind, id } => city::tool_select(self, kind, id),
            UiCall::ToolCancel | UiCall::QueryClose => city::tool_cancel(self),
            UiCall::ModAction { mod_id, action, payload } => city::mod_action(self, mod_id, action, payload),
            UiCall::UiSetTheme(id) => city::set_theme(id),
            UiCall::GameCommand(command) => city::game_command(self, *command),
            UiCall::BudgetStep { kind, id, delta } => city::budget_step(self, *kind, id, *delta),
            UiCall::BudgetLoan { action, id } => city::budget_loan(self, *action, id),
            UiCall::MapDataView(id) => city::data_view(self, id),
            UiCall::AdvisorAct { id, action } => city::advisor_act(self, id, *action),
            UiCall::NeighborDeal { id, action } => city::neighbor_deal(self, id, *action),
            UiCall::ModalAnswer(index) => city::modal_answer(self, *index),
            UiCall::ModalCheck(on) => city::modal_check(self, *on),
            UiCall::TutorialAnswer(index) => city::tutorial_answer(self, *index),
            UiCall::RegionAct { action, id } => region::act(self, *action, id),
            UiCall::CompatAct(action) => region::compat_act(self, *action),
            UiCall::MySimAct { action, id } => city::mysim_act(self, *action, id),
            UiCall::SettingsSet { id, value } => options::settings_set(self, id, value, mods),
            UiCall::ModSetSetting { mod_id, key, value } => options::mod_set_setting(self, mod_id, key, value, mods),
            UiCall::ModResetSettings(mod_id) => options::mod_reset(self, mod_id, mods),
            UiCall::ModDisableSettings(mod_id) => options::mod_disable(self, mod_id, mods),
        }
    }

    /// Advances the preview's time by `dt` seconds: the dialogs' jobs, the toasts, the region's "saved" note and the
    /// running city. True when the snapshot changed.
    pub fn advance(&mut self, dt: f32) -> bool {
        let dt = dt.max(0.0);
        let mut changed = region::advance_jobs(self, dt);
        changed |= city::advance_toasts(self, dt);
        changed |= sim::advance(self, dt);
        changed
    }

    /// Turns the Giant City mod on or off: the region offers its conversion while it runs.
    pub fn set_large_city(&mut self, on: bool) {
        self.world.large_city_running = on;
        region::fill(self);
    }

    /// The call a key the HUD did not take stands for in the game, if any.
    #[must_use]
    pub fn game_key(&self, input: &UiInput) -> Option<UiCall> {
        city::game_key(self, input)
    }

    /// A press and release on the city or the region (nothing of the HUD was there), at a point in logical pixels.
    /// True when the snapshot changed.
    pub fn world_click(&mut self, x: f32, y: f32) -> bool {
        if self.snapshot.scene == "region" { region::world_click(self, x, y) } else { city::world_click(self, x, y) }
    }

    /// Switches the language of the data-driven strings: the date, the build menus' labels, the mods' names and
    /// labels, the preview's own dialog.
    pub fn set_locale(&mut self, locale: Locale, mods: &dyn ModCatalog) {
        self.world.locale = locale;
        sim::relabel_date(self);
        city::relabel(self);
        self.refresh_mods(mods);
    }

    /// Reads the Mods tab's entries again from `mods`, and the HUD options the default HUD's mod holds.
    pub fn refresh_mods(&mut self, mods: &dyn ModCatalog) {
        self.snapshot.mod_settings = mods.entries(self.world.locale);
        options::sync_console(self);
    }

    /// Raises a toast that goes away by itself after [`TOAST_SECONDS`].
    pub fn toast(&mut self, kind: &str, text: impl Into<String>) {
        self.world.serial += 1;
        let id = format!("preview-{}", self.world.serial);
        self.snapshot.toasts.push(avenue_ui::state::Toast { id: id.clone(), kind: kind.into(), text: text.into() });
        self.world.toasts.push((id, TOAST_SECONDS));
    }

    /// The preview's string `key` in its language, falling back to English (`{name}` placeholders kept).
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        strings(self.world.locale).text(key)
    }
}

/// The strings the preview's data carries in one language (`assets/locales/<tag>.toml`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Strings {
    /// The date's pattern: `{month}`, `{day}`, `{year}`.
    pub date: String,
    pub months: Vec<String>,
    pub menus: BTreeMap<String, String>,
    pub groups: BTreeMap<String, String>,
    pub text: BTreeMap<String, String>,
    pub mods: BTreeMap<String, ModStrings>,
    #[serde(skip)]
    english: Option<Box<Strings>>,
}

/// One sample mod's strings.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ModStrings {
    pub name: Option<String>,
    pub summary: Option<String>,
    /// Setting labels by key.
    pub settings: BTreeMap<String, String>,
}

impl Strings {
    fn parse(text: &str) -> Strings {
        toml::from_str(text).unwrap_or_default()
    }

    fn fallback(&self) -> Option<&Strings> {
        self.english.as_deref()
    }

    /// The month's short name (1..=12).
    #[must_use]
    pub fn month(&self, month: i32) -> String {
        let index = usize::try_from(month - 1).unwrap_or(0);
        self.months
            .get(index)
            .or_else(|| self.fallback().and_then(|en| en.months.get(index)))
            .cloned()
            .unwrap_or_else(|| month.to_string())
    }

    /// The date as the HUD shows it.
    #[must_use]
    pub fn date_label(&self, year: i32, month: i32, day: i32) -> String {
        let pattern = if self.date.is_empty() { self.fallback().map_or("", |en| en.date.as_str()) } else { &self.date };
        pattern
            .replace("{month}", &self.month(month))
            .replace("{day}", &day.to_string())
            .replace("{year}", &year.to_string())
    }

    fn lookup<'a>(&'a self, pick: impl Fn(&'a Strings) -> Option<&'a String>) -> Option<&'a String> {
        pick(self).or_else(|| self.fallback().and_then(pick))
    }

    /// A build menu's label by id.
    #[must_use]
    pub fn menu(&self, id: &str) -> Option<String> {
        self.lookup(|s| s.menus.get(id)).cloned()
    }

    /// A build group's label by id.
    #[must_use]
    pub fn group(&self, id: &str) -> Option<String> {
        self.lookup(|s| s.groups.get(id)).cloned()
    }

    /// One of the preview's own strings; the key itself when no language has it.
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        self.lookup(|s| s.text.get(key)).cloned().unwrap_or_else(|| key.to_owned())
    }

    /// A sample mod's name.
    #[must_use]
    pub fn mod_name(&self, id: &str) -> Option<String> {
        self.lookup(|s| s.mods.get(id).and_then(|m| m.name.as_ref())).cloned()
    }

    /// A sample mod's summary.
    #[must_use]
    pub fn mod_summary(&self, id: &str) -> Option<String> {
        self.lookup(|s| s.mods.get(id).and_then(|m| m.summary.as_ref())).cloned()
    }

    /// A sample mod's setting label.
    #[must_use]
    pub fn setting_label(&self, id: &str, key: &str) -> Option<String> {
        self.lookup(|s| s.mods.get(id).and_then(|m| m.settings.get(key))).cloned()
    }
}

/// The strings of `locale`, read once.
#[must_use]
pub fn strings(locale: Locale) -> &'static Strings {
    static TABLES: OnceLock<Vec<Strings>> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        let english = Strings::parse(include_str!("../../assets/locales/en.toml"));
        let text = |locale| match locale {
            Locale::En => include_str!("../../assets/locales/en.toml"),
            Locale::PtBr => include_str!("../../assets/locales/pt-BR.toml"),
            Locale::Es => include_str!("../../assets/locales/es.toml"),
            Locale::De => include_str!("../../assets/locales/de.toml"),
            Locale::Ru => include_str!("../../assets/locales/ru.toml"),
            Locale::ZhCn => include_str!("../../assets/locales/zh-CN.toml"),
        };
        Locale::ALL
            .iter()
            .map(|locale| Strings { english: Some(Box::new(english.clone())), ..Strings::parse(text(*locale)) })
            .collect()
    });
    let index = Locale::ALL.iter().position(|l| *l == locale).unwrap_or(0);
    &tables[index]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::SampleMods;
    use avenue_ui::UiCall;
    use avenue_ui::call::{
        AdvisorAction, BudgetKind, CityMode, CompatAction, DealAction, GameCommand, LoanAction, MySimAction,
        RegionAction,
    };
    use serde_json::json;

    /// The sample fixture uses only keys of the schema, and reads back to the same snapshot after a trip through
    /// JSON: a key the schema does not know would be silently dropped by the game's own reader.
    #[test]
    fn fixture_reads_with_known_keys_only() {
        let raw: serde_json::Value = serde_json::from_str(include_str!("../../assets/sample_city.json")).unwrap();
        for key in raw.as_object().unwrap().keys() {
            assert!(UiStateSnapshot::KEYS.contains(&key.as_str()), "unknown key {key}");
        }
        let state = PreviewCityState::sample();
        let back: UiStateSnapshot = serde_json::from_value(state.snapshot.to_value()).unwrap();
        assert_eq!(back, state.snapshot);
        assert!(state.snapshot.city.established && state.snapshot.city.mode == "mayor");
        assert!(state.snapshot.region.has_backups && state.snapshot.region.backups.len() == 2);
        assert!(state.snapshot.settings.iter().any(|s| s.id == "hudLayout"));
        assert!(state.snapshot.settings.iter().any(|s| s.id == "showFps"));
    }

    /// One call of every kind: `apply` takes each and says what it did. (The other half of the check is
    /// compile-time: `apply` has no catch-all arm.)
    #[test]
    fn every_ui_call_variant_has_a_handler() {
        let calls = [
            UiCall::SimSetSpeed(2),
            UiCall::CitySetMode(CityMode::God),
            UiCall::CameraZoom(1),
            UiCall::CameraRotate(-1),
            UiCall::ToolSelect { kind: "zone".into(), id: "low-density-residential".into() },
            UiCall::ToolCancel,
            UiCall::QueryClose,
            UiCall::ModAction { mod_id: "m".into(), action: "a".into(), payload: json!(null) },
            UiCall::UiSetTheme("modern-l".into()),
            UiCall::GameCommand(GameCommand::Save),
            UiCall::BudgetStep { kind: BudgetKind::Tax, id: "res".into(), delta: 1 },
            UiCall::BudgetLoan { action: LoanAction::Take, id: "loan-25000".into() },
            UiCall::MapDataView("none".into()),
            UiCall::AdvisorAct { id: "finance".into(), action: AdvisorAction::Show },
            UiCall::NeighborDeal { id: "oak-valley".into(), action: DealAction::Propose },
            UiCall::ModalAnswer(0),
            UiCall::ModalCheck(true),
            UiCall::TutorialAnswer(0),
            UiCall::RegionAct { action: RegionAction::ToggleNames, id: String::new() },
            UiCall::CompatAct(CompatAction::Dismiss),
            UiCall::MySimAct { action: MySimAction::Follow, id: "sim-1".into() },
            UiCall::SettingsSet { id: "music".into(), value: json!(0.5) },
            UiCall::ModSetSetting { mod_id: "sample_a".into(), key: "enabled".into(), value: json!(false) },
            UiCall::ModResetSettings("sample_a".into()),
            UiCall::ModDisableSettings("sample_a".into()),
        ];
        assert_eq!(calls.len(), UiCall::NAMES.len(), "one of each");
        let mut mods = SampleMods::new();
        let mut state = PreviewCityState::sample();
        for call in &calls {
            let applied = state.apply(call, &mut mods);
            assert!(!applied.effect.is_empty(), "{} says what it did", call.name());
        }
    }

    /// The string tables: every language has twelve months and a date pattern; what one leaves out comes from
    /// English.
    #[test]
    fn every_language_reads_and_falls_back_to_english() {
        for locale in Locale::ALL {
            let table = strings(locale);
            assert_eq!(table.months.len(), 12, "{}", locale.tag());
            assert!(table.date.contains("{day}"), "{}", locale.tag());
            assert!(table.menu("zones").is_some(), "{}", locale.tag());
            assert!(!table.text("establish_title").contains('_'), "{}", locale.tag());
        }
        assert_eq!(strings(Locale::En).date_label(2015, 9, 25), "Sep 25, 2015");
        assert_eq!(strings(Locale::PtBr).date_label(2015, 9, 25), "25 de set de 2015");
        assert_eq!(strings(Locale::Es).mod_name("traffic_tint").as_deref(), Some("Traffic Tint"), "falls back");
    }
}
