//! The HUD theme a running mod names (`Mods::active_ui_theme`), from a content mod fixture.
//! This exists only in Avenue, since the original game has no mods.

use std::io::Write;
use std::path::Path;

use zip::write::SimpleFileOptions;

use super::limits::{Timing, run_inline};
use super::mods::{LoadOptions, Mods};
use crate::choices::{ChoiceStore, Choices};
use crate::id::ModId;
use crate::manifest::{Capability, Manifest};
use crate::names::{MANIFEST_FILE, PACKAGE_EXTENSION};
use crate::paths::ModPaths;

/// The manifest of a content mod that names the `default` HUD theme and needs the `ui` capability.
fn console_text() -> String {
    "id = \"sample_ui\"\nname = \"Sample UI\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"content\"\n\
     capabilities = [\"ui\"]\n\n[ui]\ntheme = \"default\"\n"
        .to_owned()
}

/// Loads the mods folder with `text` packed as the content mod `sample_ui`, enabled or not.
fn start(dir: &Path, text: &str, enabled: bool) -> Mods {
    start_with(dir, text, enabled, &[])
}

/// [`start`] with more entries in the package.
fn start_with(dir: &Path, text: &str, enabled: bool, files: &[&str]) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let file = std::fs::File::create(paths.mods_dir.join(format!("sample_ui.{PACKAGE_EXTENSION}"))).expect("file");
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(MANIFEST_FILE, SimpleFileOptions::default()).expect("start");
    zip.write_all(text.as_bytes()).expect("write");
    for name in files {
        zip.start_file(*name, SimpleFileOptions::default()).expect("start");
        zip.write_all(b"x").expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("sample_ui").expect("a valid id"), enabled);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

#[test]
fn the_console_mod_manifest_names_the_default_theme_and_needs_the_ui_capability() {
    let manifest = Manifest::parse(&console_text()).expect("it parses");
    assert_eq!(manifest.capabilities.as_deref(), Some(&[Capability::Ui][..]));
    assert_eq!(manifest.ui.and_then(|ui| ui.theme).as_deref(), Some("default"));
    let without = console_text().replace("capabilities = [\"ui\"]\n", "");
    assert!(Manifest::parse(&without).is_err(), "[ui] needs the capability");
}

#[test]
fn an_enabled_ui_mod_names_its_theme_and_a_disabled_one_does_not() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let on = start(dir.path(), &console_text(), true);
    assert_eq!(on.active_ui_theme(), Some("default"));
    let dir = tempfile::tempdir().expect("a temp folder");
    let off = start(dir.path(), &console_text(), false);
    assert_eq!(off.active_ui_theme(), None);
}

#[test]
fn a_packaged_theme_is_found_in_the_unpacked_content() {
    for (files, expected) in [
        (&["ui/theme.toml", "ui/hud.html"][..], "ui"),
        (&["theme/theme.toml"][..], "theme"),
        (&["ui/theme.css"][..], "ui"),
        (&["ui/templates/hud.html"][..], "ui"),
        (&["ui/theme.toml", "ui/default/theme.toml"][..], "ui/default"),
    ] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mods = start_with(dir.path(), &console_text(), true, files);
        let root = dir.path().join("content");
        assert_eq!(mods.active_ui_theme_dir(&root), None, "nothing is unpacked yet");
        assert!(mods.extract_content(&root).1.is_empty());
        assert_eq!(mods.active_ui_theme_dir(&root), Some(root.join("sample_ui").join(expected)));
    }
}

#[test]
fn a_theme_with_no_files_or_a_path_for_a_name_has_no_folder() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = start(dir.path(), &console_text(), true);
    let root = dir.path().join("content");
    assert_eq!(mods.active_ui_theme_dir(&root), None, "the built-in theme");
    let dir = tempfile::tempdir().expect("a temp folder");
    let text = console_text().replace("theme = \"default\"", "theme = \"../..\"");
    let mods = start_with(dir.path(), &text, true, &["ui/zone-tools.html"]);
    let root = dir.path().join("content");
    assert!(mods.extract_content(&root).1.is_empty());
    assert_eq!(mods.active_ui_theme_dir(&root), None);
}
