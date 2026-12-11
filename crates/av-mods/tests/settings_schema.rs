//! Settings declared from code (`Hooks::settings_schema`) through `Mods::load`: a native mod's are asked of its
//! instance, a wasm mod's are read in the sandbox; either is used instead of `[settings.*]` of `mod.toml`, which stays
//! the fallback when the code declares nothing or declares something the checks refuse.

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModStatus, Mods, RunState, Timing, run_inline,
};
use avenue_mod_api::{
    API, Hook, Hooks, LocalizedText, Registrar, SettingDef, SettingOption, SettingSchema, SettingType, SettingValue,
};
use zip::write::SimpleFileOptions;

use crate::support::{ALL_CAPABILITIES, entry, load, native, paths};

/// The `[settings.*]` the manifests below carry: what the code's declaration replaces.
const MANIFEST_SETTINGS: &str =
    "[settings.legacy_speed]\nkind = \"int\"\ndefault = 3\nmin = 1\nmax = 5\nlabel = \"Legacy speed\"\n";

fn localized(en: &str, pt: &str) -> LocalizedText {
    LocalizedText::new(en).with("pt-BR", pt)
}

fn declared() -> Vec<SettingDef> {
    vec![
        SettingDef::toggle("fade", localized("Fade", "Esmaecer"), true),
        SettingDef::new(
            "speed",
            localized("Speed", "Velocidade"),
            SettingType::Int { default: 2, min: 1, max: 9, step: 1 },
        ),
        SettingDef::choice(
            "style",
            localized("Style", "Estilo"),
            "long",
            vec![SettingOption::new("short", localized("Short", "Curto")), SettingOption::new("long", "Long")],
        ),
    ]
}

#[derive(Default)]
struct Declares;

impl Hooks for Declares {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn settings_schema(&self) -> Vec<SettingDef> {
        declared()
    }
}

#[derive(Default)]
struct DeclaresNothing;

impl Hooks for DeclaresNothing {
    fn register(&self, _r: &mut dyn Registrar) {}
}

#[derive(Default)]
struct DeclaresHidden;

impl Hooks for DeclaresHidden {
    fn register(&self, _r: &mut dyn Registrar) {}
    fn settings_schema(&self) -> Vec<SettingDef> {
        vec![SettingDef::toggle("k", "harmless\u{202e}txt.exe", true)]
    }
}

/// A text setting declared with a length and registered too, as the NAM's version setting is: `register()` gives a
/// text no length, so the two are the same setting.
#[derive(Default)]
struct DeclaresATitle;

impl Hooks for DeclaresATitle {
    fn register(&self, r: &mut dyn Registrar) {
        r.setting(avenue_mod_api::SettingSpec {
            key: "title",
            label: "Title",
            kind: avenue_mod_api::SettingKind::Text { default: "Mayor" },
        });
    }
    fn settings_schema(&self) -> Vec<SettingDef> {
        vec![SettingDef::text("title", "Title", "Mayor", 8)]
    }
}

fn linked(id: &str, entry: fn() -> avenue_mod_api::NativeMod) -> Linked {
    // `[settings.*]` goes after the `[native]` table the manifest of `native` ends with.
    let manifest = Box::leak(format!("{}{MANIFEST_SETTINGS}", native(id, ALL_CAPABILITIES, "")).into_boxed_str());
    Linked { locales: &[], manifest, entry }
}

fn keys(mods: &Mods, id: &str) -> Vec<String> {
    mods.setting_defs(id).expect("loaded").iter().map(|setting| setting.key.clone()).collect()
}

#[test]
fn a_native_mods_declared_settings_replace_its_manifests() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), vec![linked("declares", entry::<Declares>)], &["declares"], Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(mods.setting_defs("declares").expect("loaded"), declared().as_slice());
    let page = mods.settings_page("declares").expect("a page");
    let labels: Vec<_> = page.controls.iter().map(|control| control.label.as_str()).collect();
    assert_eq!(labels, ["Fade", "Speed", "Style"]);
    assert_eq!(page.controls[2].value, SettingValue::Int(1), "a choice reads as the index of its default");
}

#[test]
fn a_registered_text_is_the_declared_one_whatever_its_length() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), vec![linked("titled", entry::<DeclaresATitle>)], &["titled"], Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(keys(&mods, "titled"), ["title"]);
    assert_eq!(
        mods.setting_defs("titled").expect("loaded")[0].kind,
        SettingType::Text { default: "Mayor".into(), max_len: 8 }
    );
}

#[test]
fn without_a_declaration_the_manifests_settings_are_used() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), vec![linked("plain", entry::<DeclaresNothing>)], &["plain"], Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(keys(&mods, "plain"), ["legacy_speed"]);
    let legacy = &mods.setting_defs("plain").expect("loaded")[0];
    assert_eq!(legacy.label.default, "Legacy speed");
    assert_eq!(legacy.kind, SettingType::Int { default: 3, min: 1, max: 5, step: 1 });
}

#[test]
fn a_refused_declaration_falls_back_to_the_manifest_and_is_reported() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), vec![linked("hidden", entry::<DeclaresHidden>)], &["hidden"], Timing::Deterministic);
    assert_eq!(keys(&mods, "hidden"), ["legacy_speed"]);
    assert!(
        mods.problems().iter().any(|problem| matches!(problem, ModError::Declaration { message, .. }
            if message.contains("settings_schema() was refused") && message.contains("hidden or control"))),
        "{:?}",
        mods.problems()
    );
}

/// A guest with the whole ABI that declares nothing to the host and answers `describe` from its
/// `avenue_describe_settings` export, with `imports` in front.
fn guest(imports: &str, describe: &str, json: &[u8]) -> Vec<u8> {
    let data = json.iter().fold(String::new(), |mut data, byte| {
        let _ = write!(data, "\\{byte:02x}");
        data
    });
    let text = format!(
        "(module {imports} (memory (export \"memory\") 1) \
         (func (export \"mod_alloc\") (param i32) (result i32) (i32.const 8192)) \
         (func (export \"mod_free\") (param i32 i32)) \
         (func (export \"mod_api\") (result i32) (i32.const {api})) \
         (func (export \"mod_register\")) \
         (func (export \"mod_call\") (param i32 i32 i32) (result i64) (i64.const 0)) \
         (func (export \"mod_job\") (param i32 i32 i32)) \
         (data (i32.const 2048) \"{data}\") \
         (func (export \"avenue_describe_settings\") (result i64) {describe}))",
        api = API.packed()
    );
    wat::parse_str(text).expect("valid text")
}

/// Packs `code` as the wasm mod `id` (with the manifest's settings) in a fresh mods folder and loads it, enabled.
fn load_wasm(dir: &Path, id: &str, code: &[u8]) -> Mods {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
         capabilities = {ALL_CAPABILITIES}\n{MANIFEST_SETTINGS}"
    );
    let file = std::fs::File::create(paths.mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(id).expect("a valid id"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn status(mods: &Mods) -> ModStatus {
    mods.rows().into_iter().next().expect("one row").status
}

#[test]
fn a_wasm_mods_declared_settings_are_read_in_the_sandbox() {
    let json = SettingSchema::new(declared()).to_json();
    let describe = format!("(i64.const {})", (2048u64 << 32) | json.len() as u64);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load_wasm(dir.path(), "wasm_declares", &guest("", &describe, json.as_bytes()));
    assert_eq!(status(&mods), ModStatus::Loaded(RunState::Running));
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(mods.setting_defs("wasm_declares").expect("loaded"), declared().as_slice());
    assert_eq!(mods.setting_defs("wasm_declares").expect("loaded")[1].label.get("pt-BR"), "Velocidade");
}

#[test]
fn a_wasm_mod_that_calls_the_host_while_describing_keeps_its_manifests_settings() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let code = guest(
        "(import \"host\" \"log\" (func $log (param i32 i32)))",
        "(call $log (i32.const 2048) (i32.const 1)) (i64.const 0)",
        b"x",
    );
    let mods = load_wasm(dir.path(), "wasm_calls", &code);
    assert_eq!(status(&mods), ModStatus::Loaded(RunState::Running), "the mod itself still loads");
    assert_eq!(keys(&mods, "wasm_calls"), ["legacy_speed"]);
    assert!(
        mods.problems().iter().any(|problem| matches!(problem, ModError::Declaration { message, .. }
            if message.contains("host function `host.log`"))),
        "{:?}",
        mods.problems()
    );
}
