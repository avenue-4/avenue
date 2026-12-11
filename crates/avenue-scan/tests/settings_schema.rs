//! The settings a package declares, as the scan report shows them: a wasm module's own schema read in the settings
//! sandbox, the manifest's `[settings.*]` otherwise, and native code never run. Hostile modules end in a finding and
//! a clean report, never in a hang, a crash or a host call.

use std::fmt::Write as _;
use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

use avenue_mod_api::{LocalizedText, SettingDef, SettingOption, SettingSchema};
use avenue_scan::{
    ScanOptions, ScanReport, SettingsExtractError, SettingsSummary, Severity, Verdict, extract_wasm_settings,
};
use sha2::{Digest, Sha256};
use zip::write::{SimpleFileOptions, ZipWriter};

const LEGACY_SETTINGS: &str =
    "[settings.legacy]\nkind = \"bool\"\ndefault = true\nlabel = \"Legacy toggle\"\ndescription = \"From mod.toml\"\n";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn localized_settings() -> Vec<SettingDef> {
    let text = |en: &str, pt: &str| LocalizedText::new(en).with("pt-BR", pt);
    vec![
        SettingDef::toggle("fade", text("Fade vehicles", "Esmaecer veículos"), true),
        SettingDef::float("speed", text("Speed", "Velocidade"), 1.0, 0.25, 4.0),
        SettingDef::choice(
            "style",
            text("Style", "Estilo"),
            "short",
            vec![
                SettingOption::new("short", text("Short", "Curto")),
                SettingOption::new("long", text("Long", "Longo")),
            ],
        ),
    ]
}

/// A module with the whole host ABI, `json` at 4096 and an `avenue_describe_settings` export running `describe`;
/// `extra` goes in front (imports, a start function).
fn module(extra: &str, describe: &str, json: &[u8]) -> Vec<u8> {
    let data = json.iter().fold(String::new(), |mut data, byte| {
        let _ = write!(data, "\\{byte:02x}");
        data
    });
    let text = format!(
        r#"(module
            {extra}
            (memory (export "memory") 17)
            (data (i32.const 4096) "{data}")
            (func (export "mod_api") (result i32) i32.const 1)
            (func (export "mod_alloc") (param i32) (result i32) local.get 0)
            (func (export "mod_free") (param i32 i32))
            (func (export "mod_register"))
            (func (export "mod_call") (param i32 i32 i32) (result i64) i64.const 0)
            (func (export "mod_job") (param i32 i32 i32))
            (func (export "avenue_describe_settings") (result i64) {describe}))"#
    );
    wat::parse_str(text).expect("valid text format")
}

/// A module answering `json` the way `avenue_mod_api::export!` does.
fn answering(json: &[u8]) -> Vec<u8> {
    module("", &format!("(i64.const {})", (4096u64 << 32) | json.len() as u64), json)
}

fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer.start_file(*name, SimpleFileOptions::default()).expect("entry starts");
        writer.write_all(bytes).expect("entry written");
    }
    writer.finish().expect("zip finishes").into_inner()
}

fn manifest(kind: &str, extra: &str) -> String {
    format!("id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"{kind}\"\n{extra}")
}

fn wasm_package(module: &[u8], settings: &str) -> Vec<u8> {
    let manifest = manifest("wasm", &format!("[wasm]\nsha256 = \"{}\"\n{settings}", hex(&Sha256::digest(module))));
    package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", module)])
}

fn scan(bytes: &[u8]) -> ScanReport {
    avenue_scan::scan_package(bytes, &ScanOptions::default())
}

fn settings(report: &ScanReport) -> &SettingsSummary {
    report.settings_schema.as_ref().expect("a settings section")
}

/// Asserts the module misbehaved in the sandbox: a finding for the owner, the error named, and the manifest's
/// settings shown instead.
fn assert_misbehaved(report: &ScanReport, wanted: &str) {
    assert!(report.with_code("S010").any(|f| f.severity == Severity::Review), "{:#?}", report.findings);
    assert_eq!(report.verdict, Verdict::ManualReviewRequired, "{:#?}", report.findings);
    let summary = settings(report);
    assert!(summary.executed);
    assert!(summary.error.as_deref().is_some_and(|error| error.contains(wanted)), "{summary:#?}");
    assert_eq!(summary.source, "manifest");
    assert_eq!(summary.settings[0].key, "legacy");
}

#[test]
fn a_localized_schema_is_read_and_the_package_stays_clean() {
    let json = SettingSchema::new(localized_settings()).to_json();
    let report = scan(&wasm_package(&answering(json.as_bytes()), LEGACY_SETTINGS));
    assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    let summary = settings(&report);
    assert_eq!(summary.source, "programmatic");
    assert!(summary.executed);
    assert!(summary.fuel_used.is_some_and(|fuel| fuel > 0));
    assert_eq!(summary.settings, localized_settings());
    assert_eq!(summary.settings[2].kind, localized_settings()[2].kind);

    // The JSON the registry receives carries the translations.
    let report_json = serde_json::to_value(&report).expect("serializes");
    let label = &report_json["settings_schema"]["settings"][1]["label"];
    assert_eq!(label["default"], "Speed");
    assert_eq!(label["translations"]["pt-BR"], "Velocidade");
    assert_eq!(report_json["settings_schema"]["settings"][2]["kind"]["type"], "choice");
}

#[test]
fn an_endless_loop_is_cut_by_fuel_quickly() {
    // The engine is made on the first call; time a call after it.
    assert_eq!(extract_wasm_settings(&module("", "(i64.const 0)", b"")), Ok(Vec::new()));
    let looping = module("", "(loop (br 0)) (i64.const 0)", b"");
    let started = Instant::now();
    let error = extract_wasm_settings(&looping).expect_err("cut");
    let took = started.elapsed();
    assert_eq!(error, SettingsExtractError::OutOfFuel);
    assert!(took < Duration::from_millis(50), "compiling and cutting took {took:?}");
    assert_misbehaved(&scan(&wasm_package(&looping, LEGACY_SETTINGS)), "fuel");
}

#[test]
fn a_memory_bomb_is_refused() {
    let bomb = module("", "(drop (memory.grow (i32.const 65535))) (i64.const 0)", b"");
    assert_eq!(extract_wasm_settings(&bomb), Err(SettingsExtractError::OverLimit));
    assert_misbehaved(&scan(&wasm_package(&bomb, LEGACY_SETTINGS)), "memory");
}

#[test]
fn an_answer_outside_the_memory_is_refused() {
    let wild = module("", &format!("(i64.const {})", (0xFFFF_0000u64 << 32) | 4096), b"");
    assert!(matches!(extract_wasm_settings(&wild), Err(SettingsExtractError::OutOfBounds { .. })));
    assert_misbehaved(&scan(&wasm_package(&wild, LEGACY_SETTINGS)), "outside");
}

#[test]
fn a_host_call_while_describing_traps() {
    let calls = module(
        r#"(import "host" "command" (func $command (param i32 i32)))"#,
        "(call $command (i32.const 4096) (i32.const 8)) (i64.const 0)",
        b"",
    );
    assert_eq!(
        extract_wasm_settings(&calls),
        Err(SettingsExtractError::HostCall { module: "host".to_owned(), name: "command".to_owned() })
    );
    assert_misbehaved(&scan(&wasm_package(&calls, LEGACY_SETTINGS)), "host.command");
}

#[test]
fn a_hostile_schema_is_not_shown() {
    let hundred: Vec<_> = (0..100).map(|i| SettingDef::toggle(format!("k{i}"), "K", true)).collect();
    let bidi = vec![SettingDef::toggle("k", "invoice\u{202e}fdp.exe", true)];
    let wide = vec![SettingDef::toggle("k", LocalizedText::new("K").with("pt-BR", "x".repeat(500)), true)];
    for declared in [hundred, bidi, wide] {
        let json = SettingSchema::new(declared).to_json();
        let report = scan(&wasm_package(&answering(json.as_bytes()), ""));
        assert!(report.with_code("S011").any(|f| f.severity == Severity::Warn), "{:#?}", report.findings);
        assert!(!report.has("S010"));
        let summary = settings(&report);
        assert_eq!(summary.source, "none");
        assert!(summary.settings.is_empty() && summary.error.is_some());
    }
    // Over the output cap: refused before a byte is read.
    let oversized = module("", &format!("(i64.const {})", (4096u64 << 32) | (64 * 1024 + 1)), b"");
    assert!(matches!(extract_wasm_settings(&oversized), Err(SettingsExtractError::TooLarge { .. })));
}

#[test]
fn a_module_the_policy_refuses_is_never_run() {
    // A start function is refused by the static check; were it run, it would loop.
    let refused = module("(func $spin (loop (br 0))) (start $spin)", "(i64.const 0)", b"");
    let report = scan(&wasm_package(&refused, LEGACY_SETTINGS));
    assert_eq!(report.verdict, Verdict::Blocked);
    let summary = settings(&report);
    assert!(!summary.executed);
    assert!(summary.note.as_deref().is_some_and(|note| note.contains("not run")), "{summary:#?}");
    assert!(!report.has("S010"));
    assert_eq!(summary.source, "manifest");
}

#[test]
fn a_describe_export_of_the_wrong_type_is_reported() {
    let text = r#"(module
        (memory (export "memory") 17)
        (func (export "mod_api") (result i32) i32.const 1)
        (func (export "mod_alloc") (param i32) (result i32) local.get 0)
        (func (export "mod_free") (param i32 i32))
        (func (export "mod_register"))
        (func (export "mod_call") (param i32 i32 i32) (result i64) i64.const 0)
        (func (export "mod_job") (param i32 i32 i32))
        (func (export "avenue_describe_settings") (result i32) i32.const 0))"#;
    let report = scan(&wasm_package(&wat::parse_str(text).expect("valid"), ""));
    assert!(report.with_code("W019").any(|f| f.severity == Severity::Warn), "{:#?}", report.findings);
    assert!(report.has("S010"), "the sandbox refuses it too: {:#?}", report.findings);
    assert!(!settings(&report).executed);
}

#[test]
fn a_wasm_mod_without_the_export_shows_its_manifests_settings() {
    let plain = wat::parse_str(
        r#"(module
            (memory (export "memory") 17)
            (func (export "mod_api") (result i32) i32.const 1)
            (func (export "mod_alloc") (param i32) (result i32) local.get 0)
            (func (export "mod_free") (param i32 i32))
            (func (export "mod_register"))
            (func (export "mod_call") (param i32 i32 i32) (result i64) i64.const 0)
            (func (export "mod_job") (param i32 i32 i32)))"#,
    )
    .expect("valid");
    let report = scan(&wasm_package(&plain, LEGACY_SETTINGS));
    assert_eq!(report.verdict, Verdict::Clean, "{:#?}", report.findings);
    let summary = settings(&report);
    assert!(!summary.executed);
    assert_eq!(summary.source, "manifest");
    assert_eq!(summary.settings[0].label.default, "Legacy toggle");
    assert_eq!(summary.settings[0].description.as_ref().map(|d| d.default.as_str()), Some("From mod.toml"));
}

#[test]
fn native_code_is_never_run() {
    // A native package that also carries a wasm module with the export: neither is run.
    let json = SettingSchema::new(localized_settings()).to_json();
    let looping = module("", "(loop (br 0)) (i64.const 0)", json.as_bytes());
    let manifest = manifest("native", "[native]\nbuild = \"0.1.0\"\n") + LEGACY_SETTINGS;
    let elf = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0avenue_describe_settings";
    let report = scan(&package(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", &looping), ("lib/libdemo.so", elf)]));
    assert!(report.requires_owner_review);
    assert!(!report.has("S010"));
    let summary = settings(&report);
    assert!(!summary.executed);
    assert!(summary.fuel_used.is_none());
    assert!(summary.note.as_deref().is_some_and(|note| note.contains("never run")), "{summary:#?}");
    assert_eq!(summary.source, "manifest");
    assert_eq!(summary.settings[0].key, "legacy");
}

#[test]
fn a_content_mod_shows_its_manifests_settings() {
    let manifest = manifest("content", LEGACY_SETTINGS);
    let report = scan(&package(&[("mod.toml", manifest.as_bytes())]));
    let summary = settings(&report);
    assert!(!summary.executed && summary.note.is_none());
    assert_eq!(summary.source, "manifest");
}

#[test]
fn hidden_characters_in_manifest_settings_are_not_shown() {
    let tables = "[settings.legacy]\nkind = \"bool\"\ndefault = true\nlabel = \"Legacy\u{202e}toggle\"\n";
    let report = scan(&package(&[("mod.toml", manifest("content", tables).as_bytes())]));
    assert!(report.has("S011"), "{:#?}", report.findings);
    assert!(settings(&report).settings.is_empty());
}

#[test]
fn the_command_line_prints_the_settings_section() {
    let json = SettingSchema::new(localized_settings()).to_json();
    let bytes = wasm_package(&answering(json.as_bytes()), "");
    let dir = std::env::temp_dir().join(format!("avenue-scan-settings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let path = dir.join("demo.citymod");
    std::fs::write(&path, bytes).expect("written");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_avenue-scan"))
        .arg("--describe-settings")
        .arg(&path)
        .output()
        .expect("runs");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let printed: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    assert_eq!(printed["source"], "programmatic");
    assert_eq!(printed["executed"], true);
    assert_eq!(printed["settings"][0]["label"]["translations"]["pt-BR"], "Esmaecer veículos");
}
