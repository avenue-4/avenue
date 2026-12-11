//! The Mods screen's model: one row per mod found, the toggles that are saved at once, and the settings pages.

use avenue_mod_api::{Hook, SettingValue};

use crate::choices::ChoiceStore;
use crate::error::{ModError, SettingError};
use crate::id::ModId;
use crate::manifest::ModKind;
use crate::order::{SkipReason, dependency_closure};
use crate::runtime::slots::ModKey;
use crate::runtime::state::{ModStats, Refused, RunState};
use crate::runtime::{Mods, ToggleMode, call_sim};
use crate::settings::{Schema, SettingsPage, Values};
use crate::world::{Order, WorldView};

/// A mod's state this run.
#[derive(Clone, Debug, PartialEq)]
pub enum ModStatus {
    /// Not enabled at the start.
    Off,
    Loaded(RunState),
    /// Enabled, but the load order left it out.
    Skipped(SkipReason),
    /// It was asked to load and was refused.
    Refused(Refused),
    /// It was built and failed: off for this run.
    Failed(String),
}

/// One row of the Mods screen.
#[derive(Clone, Debug, PartialEq)]
pub struct ModRow {
    pub id: ModId,
    pub name: String,
    /// `name` with the translations of the mod's `locales/<tag>.toml` files.
    pub name_text: avenue_mod_api::LocalizedText,
    pub version: String,
    pub authors: Vec<String>,
    pub description: String,
    /// `description` with the translations of the mod's `locales/<tag>.toml` files.
    pub summary: avenue_mod_api::LocalizedText,
    pub kind: ModKind,
    /// The saved choice; it may differ from this run's (see `needs_restart`).
    pub enabled: bool,
    pub trusted: bool,
    pub status: ModStatus,
    pub has_settings: bool,
    pub stats: ModStats,
    /// How a change of `enabled` takes effect for this kind of mod: live for code, at the next start for content.
    pub toggle: ToggleMode,
    /// Whether a city saved with this mod on may not open in the original game (`[compatibility]`).
    pub breaks_original_saves: bool,
    /// The mod's own words on why, when it gave any.
    pub breaks_original_saves_reason: Option<String>,
}

impl Mods {
    /// The screen's list: linked mods first (list order), then archives by file name.
    #[must_use]
    pub fn rows(&self) -> Vec<ModRow> {
        self.catalog
            .mods
            .iter()
            .map(|available| {
                let manifest = &available.manifest;
                let loaded = self.find(manifest.id.as_str()).map(|(_, loaded)| loaded);
                let status = match (loaded, self.plan.skipped.get(&manifest.id)) {
                    (Some(loaded), _) => loaded.status.clone(),
                    (None, Some(reason)) => ModStatus::Skipped(reason.clone()),
                    (None, None) => ModStatus::Off,
                };
                ModRow {
                    id: manifest.id.clone(),
                    name: manifest.name.clone(),
                    name_text: manifest.name_text.clone(),
                    version: manifest.version.to_string(),
                    authors: manifest.authors.clone(),
                    description: manifest.description.clone(),
                    summary: manifest.summary.clone(),
                    kind: manifest.kind,
                    enabled: self.choices.is_enabled(manifest.id.as_str()),
                    trusted: self.choices.is_trusted(&manifest.trust_key()),
                    status,
                    has_settings: loaded.is_some_and(|loaded| !loaded.schema.fields.is_empty()),
                    stats: loaded.map(|loaded| loaded.stats).unwrap_or_default(),
                    toggle: manifest.kind.toggle_mode(),
                    breaks_original_saves: manifest.compatibility.breaks_original_saves,
                    breaks_original_saves_reason: manifest.compatibility.reason.clone(),
                }
            })
            .collect()
    }

    fn store(&self) -> Result<ChoiceStore, ModError> {
        let paths = self.paths.as_ref().ok_or(ModError::NoUserFolder)?;
        Ok(ChoiceStore::in_folder(&paths.settings_dir))
    }

    /// The checkbox of a row: saved at once. A content mod applies at the next start; a code mod is applied live by
    /// `enable_live` / `disable_live` (or a `ModControl` through `drain_control`), else at the next start too.
    /// Turning a mod on turns on the dependencies it needs that are installed in a version it accepts
    /// ([`dependency_closure`]); turning a dependency off leaves its dependents' choice alone, and the load order
    /// shows them skipped for want of it.
    pub fn set_enabled(&mut self, id: &str, on: bool) -> Result<(), ModError> {
        let id = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.manifest.id.clone();
        let store = self.store()?;
        let mut next = self.choices.clone();
        if on {
            for dependency in dependency_closure(self.catalog.mods.iter().map(|a| &a.manifest), id.as_str()) {
                next.set_enabled(dependency, true);
            }
        }
        next.set_enabled(id, on);
        store.save(&next)?;
        self.choices = next;
        Ok(())
    }

    /// Trusts (or stops trusting) the version of the mod that was found; saved at once, applied at the next start.
    pub fn set_trusted(&mut self, id: &str, on: bool) -> Result<(), ModError> {
        let key = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.manifest.trust_key();
        let store = self.store()?;
        let mut next = self.choices.clone();
        next.set_trusted(key, on);
        store.save(&next)?;
        self.choices = next;
        Ok(())
    }

    /// Some saved choice is not applied to the running set ("restart to apply"). Per kind: a content mod's change
    /// always waits for a restart ([`Mods::needs_restart_for`]); a wasm or native mod's change stops counting once it
    /// is applied live (`enable_live` / `disable_live` update the applied choices), so only the ones still pending
    /// ([`Mods::pending_live`]) do.
    #[must_use]
    pub fn needs_restart(&self) -> bool {
        self.catalog
            .mods
            .iter()
            .any(|available| self.differs(&available.manifest) || self.waits_for_start(&available.manifest))
    }

    /// Whether the saved choice of `id` waits for a restart: its kind cannot be toggled live (content) and either the
    /// choice differs from the running set, or the load order now loads it but it has no load (a dependency it needs
    /// came on live). A wasm or native mod never does; see [`Mods::pending_live`].
    #[must_use]
    pub fn needs_restart_for(&self, id: &str) -> bool {
        self.catalog.get(id).is_some_and(|available| {
            available.manifest.kind.toggle_mode() == ToggleMode::Restart
                && (self.differs(&available.manifest) || self.waits_for_start(&available.manifest))
        })
    }

    /// A content mod the current load order loads that has no load this run: its files are mounted only at a start.
    fn waits_for_start(&self, manifest: &crate::manifest::Manifest) -> bool {
        manifest.kind.toggle_mode() == ToggleMode::Restart
            && self.plan.order.contains(&manifest.id)
            && self.find(manifest.id.as_str()).is_none()
    }

    /// The code mods whose saved choice differs from the running set: each can be applied live instead of asking for
    /// a restart (`ModControl::Enable` / `Disable`).
    #[must_use]
    pub fn pending_live(&self) -> Vec<ModId> {
        self.catalog
            .mods
            .iter()
            .map(|available| &available.manifest)
            .filter(|manifest| manifest.kind.toggle_mode() == ToggleMode::Live && self.differs(manifest))
            .map(|manifest| manifest.id.clone())
            .collect()
    }

    /// Whether the saved enable or trust choice of a mod differs from the applied one.
    fn differs(&self, manifest: &crate::manifest::Manifest) -> bool {
        let id = manifest.id.as_str();
        let trust = manifest.trust_key();
        self.choices.is_enabled(id) != self.applied.is_enabled(id)
            || self.choices.is_trusted(&trust) != self.applied.is_trusted(&trust)
    }

    fn loaded_key(&self, id: &str) -> Result<ModKey, ModError> {
        self.find(id)
            .filter(|(_, loaded)| matches!(loaded.status, ModStatus::Loaded(_)))
            .map(|(key, _)| key)
            .ok_or_else(|| ModError::UnknownMod(id.to_owned()))
    }

    /// The settings page of a mod, with the values it reads (a pinned setting shows its pin, see [`Mods::pins_of`]);
    /// empty for a mod that is not loaded.
    pub fn settings_page(&self, id: &str) -> Result<SettingsPage, ModError> {
        let available = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?;
        let title = &available.manifest.name;
        if let Some(loaded) = self.loaded_key(id).ok().and_then(|key| self.loaded.get(key)) {
            Ok(SettingsPage::build(title, &loaded.schema, &loaded.effective_values()))
        } else {
            let schema = Schema::default();
            Ok(SettingsPage::build(title, &schema, &Values::defaults(&schema)))
        }
    }

    /// The settings of a loaded mod as declared, with their translations, groups and steps (the page shows the
    /// English labels); `None` for a mod that is not loaded.
    pub fn setting_defs(&self, id: &str) -> Option<&[avenue_mod_api::SettingDef]> {
        let key = self.loaded_key(id).ok()?;
        self.loaded.get(key).map(|loaded| loaded.setting_defs.as_slice())
    }

    /// One edit on a settings page: checked, saved, then handed to the mod through `settings_changed`. A setting
    /// another loaded mod pins is refused ([`SettingError::Pinned`]).
    pub fn edit_setting(
        &mut self,
        world: &dyn WorldView,
        id: &str,
        key: &str,
        value: SettingValue,
        out: &mut Vec<Order>,
    ) -> Result<(), ModError> {
        let slot = self.loaded_key(id)?;
        let path = self.settings_path(slot)?;
        let loaded = self.loaded.get(slot).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?;
        if let Some(pin) = loaded.pins.get(key) {
            let source = SettingError::Pinned { key: key.to_owned(), by: pin.holders() };
            return Err(ModError::Setting { path, source });
        }
        let mut next = loaded.values.clone();
        next.set(&loaded.schema, key, value).map_err(|source| ModError::Setting { path: path.clone(), source })?;
        self.commit_values(world, slot, &path, next, out)
    }

    /// The "Defaults" button of a settings page.
    pub fn reset_settings(&mut self, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) -> Result<(), ModError> {
        let slot = self.loaded_key(id)?;
        let path = self.settings_path(slot)?;
        let schema = &self.loaded.get(slot).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.schema;
        let next = Values::defaults(schema);
        self.commit_values(world, slot, &path, next, out)
    }

    fn settings_path(&self, slot: ModKey) -> Result<std::path::PathBuf, ModError> {
        let paths = self.paths.as_ref().ok_or(ModError::NoUserFolder)?;
        let loaded = self.loaded.get(slot).ok_or(ModError::NoUserFolder)?;
        Ok(paths.settings_file(&loaded.id))
    }

    fn commit_values(
        &mut self,
        world: &dyn WorldView,
        slot: ModKey,
        path: &std::path::Path,
        next: Values,
        out: &mut Vec<Order>,
    ) -> Result<(), ModError> {
        let Some(loaded) = self.loaded.get_mut(slot) else { return Ok(()) };
        next.save(path, &loaded.schema)?;
        loaded.values = next;
        loaded.refresh_shown();
        self.session.revision += 1;
        self.notify_settings_changed(world, slot, out);
        Ok(())
    }

    /// Hands the mod its new values through `settings_changed`, when it listens.
    pub(crate) fn notify_settings_changed(&mut self, world: &dyn WorldView, slot: ModKey, out: &mut Vec<Order>) {
        let Some(loaded) = self.loaded.get_mut(slot) else { return };
        if loaded.registration.subscribed.contains(Hook::SettingsChanged) {
            call_sim(
                &mut self.session,
                slot,
                loaded,
                world,
                Some(Hook::SettingsChanged),
                &[],
                out,
                |hooks, host| hooks.settings_changed(host),
                |_| (),
            );
            self.refresh_if_dirty();
        }
    }
}
