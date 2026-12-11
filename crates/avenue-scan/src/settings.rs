//! The settings a package declares, as the registry shows them: read from a wasm module's
//! `avenue_describe_settings` in the engine's settings sandbox (`av_mods::describe_wasm_settings`: no host function,
//! a fuel, memory and output cap), else from the `[settings.*]` tables of `mod.toml`, and held to the engine's
//! settings rules either way.
//!
//! Only a wasm module that passed every static check is run, and only that one export of it. Native code is never
//! run: a native mod's settings come from its manifest alone.

use av_mods::{Manifest, SettingsExtractError, SettingsSource, describe_wasm_settings, validate_settings_schema};
use avenue_mod_api::SettingDef;
use serde::Serialize;

use crate::MANIFEST_FILE;
use crate::WASM_FILE;
use crate::report::{Findings, ModKind, Severity};

/// What the report says about the package's settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SettingsSummary {
    /// `programmatic` (the module's own schema), `manifest` (`[settings.*]`) or `none`.
    pub source: &'static str,
    /// Whether code of the package ran to read them: only a wasm module's `avenue_describe_settings`, in the
    /// sandbox. Always false for a native or content mod.
    pub executed: bool,
    /// The fuel the sandbox used, when code ran.
    pub fuel_used: Option<u64>,
    /// The checked settings, in page order, with their translations.
    pub settings: Vec<SettingDef>,
    /// Why the module's own schema or the manifest's tables were not used.
    pub error: Option<String>,
    /// Why no code was run, when the package has code.
    pub note: Option<String>,
}

impl SettingsSummary {
    fn none() -> SettingsSummary {
        SettingsSummary {
            source: SettingsSource::None.as_str(),
            executed: false,
            fuel_used: None,
            settings: Vec::new(),
            error: None,
            note: None,
        }
    }
}

/// What the scan knows when it reads the settings.
pub(crate) struct SettingsInput<'a> {
    pub kind: Option<ModKind>,
    pub manifest: Option<&'a [u8]>,
    /// Whether the manifest has `[settings.*]` tables at all.
    pub manifest_has_settings: bool,
    /// `mod.wasm` of a wasm mod, when it passed every static check.
    pub checked_wasm: Option<&'a [u8]>,
    /// Why `mod.wasm` was not run, when the mod is a wasm mod that has one.
    pub wasm_held_back: Option<&'static str>,
}

/// Reads the settings: the module's own schema first, then the manifest's tables.
pub(crate) fn describe(input: &SettingsInput<'_>, findings: &mut Findings) -> SettingsSummary {
    let mut summary = SettingsSummary::none();
    match input.kind {
        Some(ModKind::Wasm) => match (input.checked_wasm, input.wasm_held_back) {
            (Some(bytes), _) => match describe_wasm_settings(bytes) {
                Ok(extract) => {
                    summary.executed = extract.executed;
                    summary.fuel_used = extract.executed.then_some(extract.fuel_used);
                    if !extract.settings.is_empty() {
                        summary.source = SettingsSource::Programmatic.as_str();
                        summary.settings = extract.settings;
                        return summary;
                    }
                }
                Err(error) => {
                    summary.executed = ran(&error);
                    report(&error, findings);
                    summary.error = Some(error.to_string());
                }
            },
            (None, Some(reason)) => summary.note = Some(reason.to_owned()),
            (None, None) => {}
        },
        Some(ModKind::Native) => {
            summary.note = Some("native code is never run by the scanner: the settings come from mod.toml".to_owned());
        }
        Some(ModKind::Content) | None => {}
    }
    if input.manifest_has_settings {
        from_manifest(input.manifest.unwrap_or_default(), &mut summary, findings);
    }
    summary
}

/// The manifest's `[settings.*]`, read as the engine reads them and held to the declared-settings rules.
fn from_manifest(bytes: &[u8], summary: &mut SettingsSummary, findings: &mut Findings) {
    let parsed = std::str::from_utf8(bytes)
        .map_err(|error| error.to_string())
        .and_then(|text| Manifest::parse(text).map_err(|error| error.to_string()));
    let manifest = match parsed {
        Ok(manifest) => manifest,
        Err(error) => {
            let message = format!("`{MANIFEST_FILE}` does not read as the engine reads it: {error}");
            summary.error.get_or_insert(message);
            return;
        }
    };
    let settings = manifest.setting_defs();
    if let Err(error) = validate_settings_schema(&settings) {
        findings.add(
            "S011",
            Severity::Warn,
            MANIFEST_FILE,
            format!("the `[settings.*]` tables are not shown: {error}"),
        );
        summary.error.get_or_insert(error.to_string());
        return;
    }
    if !settings.is_empty() {
        summary.source = SettingsSource::Manifest.as_str();
        summary.settings = settings;
    }
}

/// Whether code of the module ran before the failure.
fn ran(error: &SettingsExtractError) -> bool {
    !matches!(
        error,
        SettingsExtractError::Compile(_)
            | SettingsExtractError::BadExport
            | SettingsExtractError::ForbiddenImport { .. }
    )
}

/// A schema the rules refuse is the author's mistake; a module that calls the host, loops, grows its memory or
/// answers outside it while it only had to describe its settings is for the owner to look at.
fn report(error: &SettingsExtractError, findings: &mut Findings) {
    match error {
        SettingsExtractError::Schema(refused) => findings.add(
            "S011",
            Severity::Warn,
            WASM_FILE,
            format!("the settings the module declares are not shown: {refused}"),
        ),
        other => findings.add(
            "S010",
            Severity::Review,
            WASM_FILE,
            format!("`avenue_describe_settings` misbehaved in the settings sandbox: {other}"),
        ),
    }
}
