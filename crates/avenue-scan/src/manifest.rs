//! The manifest (`mod.toml`): read leniently, so a field the scanner does not know never hides the ones it checks,
//! and checked for what matters to safety: the kind, an id that is safe as a folder name, the code hash, paths
//! that stay inside the package, and text that could spoof the interface.

use serde::Serialize;
use toml::{Table, Value};

use crate::archive::path_problem;
use crate::report::{Findings, ModKind, Severity};
use crate::{Limits, MANIFEST_FILE};

/// The largest manifest the engine reads.
pub const MANIFEST_LIMIT: usize = 64 << 10;
/// The longest description the report repeats.
const DESCRIPTION_CHARS: usize = 500;

/// The capabilities the engine knows (`av_mods::manifest`).
const CAPABILITIES: &[&str] = &[
    "funds",
    "traffic",
    "render-hints",
    "persistence",
    "camera",
    "shaders",
    "sim-read",
    "sim-write",
    "terrain",
    "lots",
    "networks",
    "disasters",
    "audio",
    "ui",
    "input",
    "cheats",
    "world-write",
    "world_write",
    "resources",
    "export",
    "rules",
    "world-edit-bulk",
    "world_edit_bulk",
];

/// What the manifest says, as the report shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ManifestSummary {
    pub id: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub api: Option<String>,
    pub kind: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub capabilities: Vec<String>,
    pub dependencies: Vec<String>,
    pub wasm_sha256: Option<String>,
    pub ui_theme: Option<String>,
    pub breaks_original_saves: bool,
    pub settings: usize,
}

/// Reads and checks `mod.toml`. Returns `None` (with a rejection) when it is not a TOML table.
pub(crate) fn parse(bytes: &[u8], limits: &Limits, findings: &mut Findings) -> Option<ManifestSummary> {
    let path = MANIFEST_FILE;
    if bytes.len() > MANIFEST_LIMIT {
        findings.add(
            "S002",
            Severity::Reject,
            path,
            format!("larger than the {MANIFEST_LIMIT} bytes the engine reads"),
        );
        return None;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        findings.add("S002", Severity::Reject, path, "not valid UTF-8");
        return None;
    };
    let table: Table = match text.parse() {
        Ok(table) => table,
        Err(error) => {
            let first_line = error.to_string().lines().next().unwrap_or_default().to_owned();
            findings.add("S002", Severity::Reject, path, format!("not valid TOML: {first_line}"));
            return None;
        }
    };
    let text_field = |key: &str| table.get(key).and_then(Value::as_str).map(str::to_owned);
    let strings = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
    };
    let mut summary = ManifestSummary {
        id: text_field("id"),
        name: text_field("name"),
        version: text_field("version"),
        api: text_field("api"),
        kind: text_field("kind"),
        authors: strings(table.get("authors")),
        description: text_field("description").map(|d| d.chars().take(DESCRIPTION_CHARS).collect()),
        capabilities: strings(table.get("capabilities")),
        dependencies: table
            .get("dependencies")
            .and_then(Value::as_table)
            .map_or_else(Vec::new, |deps| deps.keys().cloned().collect()),
        wasm_sha256: table.get("wasm").and_then(|w| w.get("sha256")).and_then(Value::as_str).map(str::to_owned),
        ui_theme: table.get("ui").and_then(|ui| ui.get("theme")).and_then(Value::as_str).map(str::to_owned),
        breaks_original_saves: table
            .get("compatibility")
            .and_then(|c| c.get("breaks_original_saves"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        settings: table.get("settings").and_then(Value::as_table).map_or(0, Table::len),
    };

    match summary.id.as_deref() {
        None => findings.add("S004", Severity::Reject, path, "no `id`"),
        Some(id) if !is_valid_id(id) => findings.add(
            "S004",
            Severity::Reject,
            path,
            format!("id `{}` is not lowercase letters, digits, `_`, `-` and `.`", escape(id)),
        ),
        Some(_) => {}
    }
    for key in ["name", "version", "api"] {
        if text_field(key).is_none() {
            findings.add("S004", Severity::Reject, path, format!("no `{key}` text field"));
        }
    }
    let kind = match summary.kind.as_deref() {
        None => {
            findings.add("S003", Severity::Reject, path, "no `kind`: it must be content, wasm or native");
            None
        }
        Some(text) => {
            let kind = ModKind::parse(text);
            if kind.is_none() {
                findings.add(
                    "S003",
                    Severity::Reject,
                    path,
                    format!("kind `{}` is not content, wasm or native", escape(text)),
                );
            }
            kind
        }
    };
    for (section, owner) in [("wasm", ModKind::Wasm), ("native", ModKind::Native)] {
        if table.contains_key(section) && kind.is_some_and(|k| k != owner) {
            findings.add("S005", Severity::Reject, path, format!("a `[{section}]` section in a non-{section} mod"));
        }
    }
    if let Some(hash) = &summary.wasm_sha256
        && (hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        findings.add("S005", Severity::Reject, path, "`[wasm] sha256` is not 64 lowercase hex digits");
        summary.wasm_sha256 = None;
    }
    for capability in &summary.capabilities {
        if !CAPABILITIES.contains(&capability.as_str()) {
            findings.add("S006", Severity::Warn, path, format!("unknown capability `{}`", escape(capability)));
        }
    }
    check_package_paths(&table, limits, findings);
    for (field, value) in [("name", &summary.name), ("description", &summary.description)] {
        if value.as_deref().is_some_and(spoofs_text) {
            findings.add(
                "S007",
                Severity::Review,
                path,
                format!("`{field}` holds text-direction or invisible characters that can spoof the interface"),
            );
        }
    }
    Some(summary)
}

/// The id rules of the engine (`av_mods::id::ModId`): lowercase ASCII letters and digits first, then also `_`, `-`
/// and `.`; at most 64 bytes, not ending with a dot, not a reserved name and not a Windows device name. The id
/// names the mod's content folder, so anything else could leave it or collide with the host's own files.
fn is_valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    let stem = id.split('.').next().unwrap_or(id);
    let device = matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'))
        && id.len() <= 64
        && !id.ends_with('.')
        && !matches!(id, "choices" | "avenue.compat")
        && !device
}

/// Paths the manifest names inside the package (shader files, UI fragments) must stay inside it.
fn check_package_paths(table: &Table, limits: &Limits, findings: &mut Findings) {
    let mut paths = Vec::new();
    if let Some(shaders) = table.get("shader").and_then(Value::as_array) {
        paths.extend(shaders.iter().filter_map(|s| s.get("file")).filter_map(Value::as_str));
    }
    if let Some(ui) = table.get("ui") {
        if let Some(theme) = ui.get("theme").and_then(Value::as_str) {
            paths.push(theme);
        }
        if let Some(fragments) = ui.get("fragment").and_then(Value::as_array) {
            paths.extend(fragments.iter().filter_map(|f| f.get("entry")).filter_map(Value::as_str));
        }
    }
    for path in paths {
        if let Some(problem) = path_problem(path, limits) {
            findings.add(
                "S008",
                Severity::Reject,
                MANIFEST_FILE,
                format!("path `{}` leaves the package: {problem}", escape(path)),
            );
        }
    }
}

/// Whether text holds characters that reorder or hide what the player reads.
fn spoofs_text(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}')
    })
}

/// Text from the package, made safe to put in a report line: control characters escaped, length capped.
pub(crate) fn escape(text: &str) -> String {
    text.chars().take(200).flat_map(char::escape_default).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_follow_the_engine_rules() {
        for id in ["sample_a", "ui_examples", "sample_b", "a-b.c", "0x"] {
            assert!(is_valid_id(id), "{id}");
        }
        for id in ["", "Upper", "../evil", "a/b", "_lead", "trail.", "spa ce", "choices", "avenue.compat", "com1.x"] {
            assert!(!is_valid_id(id), "{id}");
        }
    }

    #[test]
    fn a_wasm_hash_must_be_lowercase_hex() {
        let mut findings = Findings::default();
        let toml =
            "id = \"m\"\nname = \"m\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n[wasm]\nsha256 = \"XYZ\"\n";
        let summary = parse(toml.as_bytes(), &Limits::default(), &mut findings).expect("parses");
        assert!(summary.wasm_sha256.is_none());
        assert!(findings.any(Severity::Reject));
    }
}
