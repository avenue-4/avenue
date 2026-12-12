//! The capability matrix (`avenue_mod_api::support::hook_support`) against the game's sources: a hook the matrix says
//! the game runs must have a production call site, and a hook it says is declared only must have none, so wiring a
//! hook (or unwiring one) does not compile into a green build until its row is changed too.
//!
//! The check is a text scan of `crates/*/src`, without test files, inline `#[cfg(test)]` items, comments, the mod
//! runtime and SDK themselves (`av-mods`, `mod-api`), and the harnesses that raise hooks synthetically (bench, e2e,
//! QA and test drivers). A call site is a call of the hook's entry point from game code: `site::<name>(`,
//! `mods.<name>(` or `mods.notify_<name>(`, where `<name>` is `Hook::name`. The few hooks whose entry point has another
//! name, or that the runtime raises on its own while the game drives another entry point, are listed in
//! [`ENTRY_EXCEPTIONS`] with the reason.

use std::fs;
use std::path::{Path, PathBuf};

use avenue_mod_api::Hook;
use avenue_mod_api::support::{Support, hook_support};

/// Crates whose sources are not game call sites: the runtime and SDK that dispatch the hooks, and the harnesses
/// that raise them synthetically.
const NOT_GAME: &[&str] = &["av-mods", "mod-api", "av-bench", "av-e2e", "av-qa", "av-test", "av-testkit"];

/// Hooks whose game entry point is not named after the hook: each with the calls that count as its call site.
const ENTRY_EXCEPTIONS: &[(Hook, &[&str], &str)] = &[
    (Hook::UiAction, &["mods.ui_action_to("], "a UI action goes to the one mod that owns the widget or binding"),
    (Hook::CameraInput, &["site::frame("], "the runtime raises it in every drawn frame the app hands it"),
    (Hook::JobDone, &["site::tick("], "the runtime raises it for the jobs that are due, from the simulator tick"),
    (Hook::SystemStep, &["site::tick("], "the runtime steps each bound system from the simulator tick"),
    (
        Hook::CommandReceipt,
        &["site::tick("],
        "the runtime delivers refused-command receipts at the end of each simulator tick",
    ),
    (
        Hook::InterfaceMessages,
        &["site::tick("],
        "the runtime delivers the messages between mods' interfaces at the start of each simulator tick",
    ),
    (
        Hook::GridPagesChanged,
        &["site::tick("],
        "the runtime compares the maps the mods read and delivers the changed pages at the start of each simulator tick",
    ),
    (
        Hook::SettingsChanged,
        &["mods.edit_setting(", "mods.reset_settings("],
        "the runtime raises it after a settings page edit or reset is saved",
    ),
    (
        Hook::ObjectChanged,
        &["site_objects::object_changed("],
        "the game's object sites live in `av_mods::site_objects`, apart from the hook sites of `av_mods::site`",
    ),
    (
        Hook::Disabling,
        &["site::frame("],
        "the runtime raises it when a live disable or reload request from the mod folder watcher is applied, in \
         the drawn frame",
    ),
];

/// The calls that count as a game call site of `hook`.
fn needles(hook: Hook) -> Vec<String> {
    if let Some((_, calls, _)) = ENTRY_EXCEPTIONS.iter().find(|(h, ..)| *h == hook) {
        return calls.iter().map(|call| (*call).to_owned()).collect();
    }
    let name = hook.name();
    vec![format!("site::{name}("), format!("mods.{name}("), format!("mods.notify_{name}(")]
}

fn crates_dir() -> PathBuf {
    // cargo test runs from the package directory, so its parent is `crates/`.
    PathBuf::from("..")
}

/// A test file or folder by its name: `tests`, `tests_*`, `*_tests`, `*_tests.rs`, `tests.rs`, `test_support*`.
fn is_test_path(name: &str) -> bool {
    let stem = name.strip_suffix(".rs").unwrap_or(name);
    stem.starts_with("tests") || stem.ends_with("_tests") || stem.starts_with("test_support")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_test_path(&name) {
            continue;
        }
        if path.is_dir() {
            rust_files(&path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// The source without comments and without the items under `#[cfg(test)]` (a one-line item, or a braced block
/// counted to its closing brace).
fn production_text(source: &str) -> String {
    let mut text = String::with_capacity(source.len());
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let code = line.split("//").next().unwrap_or("");
        if code.trim() != "#[cfg(test)]" {
            text.push_str(code);
            text.push('\n');
            continue;
        }
        let mut depth = 0i64;
        let mut opened = false;
        for item in lines.by_ref() {
            let code = item.split("//").next().unwrap_or("");
            let trimmed = code.trim();
            if !opened && (trimmed.is_empty() || trimmed.starts_with("#[")) {
                continue;
            }
            for c in code.chars() {
                match c {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            if (opened && depth <= 0) || (!opened && trimmed.ends_with(';')) {
                break;
            }
        }
    }
    text
}

/// Every production source of a game crate, as `(path relative to crates/, text)`.
fn game_sources() -> Vec<(String, String)> {
    let root = crates_dir();
    let mut crates: Vec<PathBuf> = fs::read_dir(&root).expect("crates/").flatten().map(|e| e.path()).collect();
    crates.sort();
    let mut sources = Vec::new();
    for krate in crates {
        let name = krate.file_name().expect("a crate folder").to_string_lossy().into_owned();
        if NOT_GAME.contains(&name.as_str()) {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&krate.join("src"), &mut files);
        files.sort();
        for file in files {
            let source = fs::read_to_string(&file).expect("a readable source");
            let shown = file.strip_prefix(&root).expect("under crates/").display().to_string();
            sources.push((shown, production_text(&source)));
        }
    }
    sources
}

/// The places (`file: needle`) where the game calls `hook`.
fn call_sites(hook: Hook, sources: &[(String, String)]) -> Vec<String> {
    let needles = needles(hook);
    let mut found = Vec::new();
    for (file, text) in sources {
        for needle in &needles {
            if text.contains(needle.as_str()) {
                found.push(format!("{file}: {needle}"));
            }
        }
    }
    found
}

/// Behaviour: the scan sees game calls and nothing else: a call in production code counts; the same call in a
/// comment, in a `#[cfg(test)]` module or function, or in a test file does not.
#[test]
fn the_scan_counts_production_calls_only() {
    let source = "fn a() {\n    av_mods::site::month(|| e());\n}\n// site::tick(\n#[cfg(test)]\nmod tests {\n    \
                  fn b() { if x { site::city_opened(Vec::new()); } }\n}\n#[cfg(test)]\n#[allow(dead_code)]\nfn c() \
                  {\n    mods.key(w, e, o);\n}\nfn d() { mods.day_ready(w, e, o); }\n";
    let text = production_text(source);
    assert!(text.contains("site::month("), "{text}");
    assert!(text.contains("mods.day_ready("), "the code after a test item is kept: {text}");
    for gone in ["site::tick(", "site::city_opened(", "mods.key("] {
        assert!(!text.contains(gone), "{gone} survived: {text}");
    }
    assert!(is_test_path("tests_routing.rs") && is_test_path("extension_parity_tests.rs") && is_test_path("tests"));
    assert!(!is_test_path("simulator.rs") && !is_test_path("contest.rs"));
}

/// Behaviour: each hook the matrix says the game runs (supported, partial or mode-gated) has a call site in game
/// code; each hook it says is declared only has none. Changing either side alone fails here.
#[test]
fn every_running_hook_has_a_game_call_site_and_no_declared_only_hook_has_one() {
    let sources = game_sources();
    assert!(sources.len() > 500, "the scan found the game sources ({} files)", sources.len());
    let mut unwired = Vec::new();
    let mut undeclared = Vec::new();
    for hook in Hook::ALL {
        let sites = call_sites(hook, &sources);
        match hook_support(hook) {
            Support::Supported | Support::Partial(_) | Support::Mode { .. } => {
                if sites.is_empty() {
                    unwired.push(format!("{} (looked for {:?})", hook.name(), needles(hook)));
                }
            }
            Support::DeclaredOnly(_) | Support::Rejected(_) => {
                if !sites.is_empty() {
                    undeclared.push(format!("{} called at {sites:?}", hook.name()));
                }
            }
        }
    }
    assert!(unwired.is_empty(), "classified as running with no game call site: {unwired:#?}");
    assert!(undeclared.is_empty(), "classified as declared only but the game calls them: {undeclared:#?}");
}

/// Behaviour: every exception names a hook the game runs, once; an exception for a declared-only hook would hide a
/// missing classification.
#[test]
fn entry_exceptions_name_running_hooks_once() {
    for (index, (hook, calls, why)) in ENTRY_EXCEPTIONS.iter().enumerate() {
        assert!(hook_support(*hook).runs(), "{} is excepted but not classified as running", hook.name());
        assert!(!calls.is_empty() && !why.is_empty(), "{} needs calls and a reason", hook.name());
        assert!(ENTRY_EXCEPTIONS[..index].iter().all(|(other, ..)| other != hook), "{} is listed twice", hook.name());
    }
}
