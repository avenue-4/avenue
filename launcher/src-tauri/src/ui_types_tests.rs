//! What the window receives: the shape of one value of each type the commands and events send, serialized as
//! Tauri sends it, kept in `tests/fixtures/ui_types.json`. The frontend tests (`launcher/tests/types.test.ts`)
//! check `src/types.ts` against that file, so a field renamed or added on one side only fails a test.

use std::io::Write;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::auto_update::{EngineInstallProgress, ModUpdatePlan, StartupUpdateSummary};
use crate::config::{EnvVar, LauncherConfig};
use crate::deep_link::InstallLink;
use crate::launch::{GameState, LogLine};
use crate::mods::{LegacyPlugin, UiTheme};
use crate::registry::{InstalledPackage, RegistryListing, RegistryMod, WireMod};
use crate::updates::EngineStatus;

const FIXTURE: &str = "tests/fixtures/ui_types.json";

/// Set to rewrite the fixture after a deliberate change of what the window receives.
const WRITE_ENV: &str = "AVENUE_WRITE_UI_TYPES";

fn value(v: impl Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}

/// The shape of a value: objects keep their keys, arrays the shape of their first element, and the rest becomes
/// its JSON type, so the fixture does not change with paths, digests or the mods installed on this machine.
fn shape(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), shape(v))).collect()),
        Value::Array(a) => Value::Array(a.first().map(shape).into_iter().collect()),
        Value::String(_) => "string".into(),
        Value::Number(_) => "number".into(),
        Value::Bool(_) => "boolean".into(),
        Value::Null => "null".into(),
    }
}

fn first(v: &Value, field: &str) -> Value {
    v[field].as_array().and_then(|a| a.first()).cloned().unwrap_or_else(|| panic!("no {field} in {v}"))
}

/// The list of a mods folder with one package that has settings, a translation and a dependency that is not
/// installed, with only that package and one theme in it (the built-in mods and themes vary).
fn mod_list() -> Value {
    let dir = std::env::temp_dir().join(format!("avenue-ui-types-{}", uuid::Uuid::new_v4().simple()));
    let mods_dir = dir.join("mods");
    std::fs::create_dir_all(&mods_dir).unwrap();
    let manifest = "id = \"tuned\"\nname = \"Tuned\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n\
                    [dependencies]\nmissing_mod = \">=1.0\"\n\
                    [settings.speed]\nkind = \"int\"\ndefault = 3\nmin = 1\nmax = 10\n";
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mod.toml", opts).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        // A translation, with one key the manifest does not have, so the locale fields and issues are sent too.
        zip.start_file("locales/pt-BR.toml", opts).unwrap();
        zip.write_all(
            "[mod]\nname = \"Afinado\"\nsummary = \"Ajustado.\"\n[settings.nope]\nlabel = \"x\"\n".as_bytes(),
        )
        .unwrap();
        zip.finish().unwrap();
    }
    std::fs::write(mods_dir.join("tuned.citymod"), buf.into_inner()).unwrap();
    let mut list = value(crate::mods::list(None, &mods_dir, &dir.join("settings"), true));
    let _ = std::fs::remove_dir_all(&dir);
    let tuned = list["mods"].as_array().unwrap().iter().find(|m| m["id"] == "tuned").cloned().expect("listed");
    list["mods"] = Value::Array(vec![tuned]);
    let theme = UiTheme { id: "slate".into(), name: "Slate".into(), base: "default".into(), dir: Some("/t".into()) };
    list["uiThemes"] = Value::Array(vec![value(theme)]);
    list
}

/// One value of each type, by the name of its interface in `src/types.ts`.
fn ui_types() -> Value {
    let mut out = Map::new();
    let mut put = |name: &str, v: Value| {
        assert!(v.is_object(), "{name}: {v}");
        out.insert(name.to_owned(), shape(&v));
    };

    let mut cfg = LauncherConfig::default();
    cfg.extra_env.push(EnvVar { key: "RUST_LOG".into(), value: "info".into() });
    let cfg = value(&cfg);
    put("Profile", first(&cfg, "profiles"));
    put("Display", cfg["display"].clone());
    put("EnvVar", first(&cfg, "extraEnv"));
    put("LauncherConfig", cfg);

    let list = mod_list();
    let info = first(&list, "mods");
    put("MissingDependency", first(&info, "missingDependencies"));
    put("ModInfo", info);
    put("UiTheme", first(&list, "uiThemes"));
    put("ModList", list);
    put(
        "LegacyPlugin",
        value(LegacyPlugin {
            name: "network.dat".into(),
            path: "/p/network.dat".into(),
            is_dir: false,
            files: 1,
            size: 10,
            enabled: true,
        }),
    );

    let fixture: Value = serde_json::from_str(include_str!("../tests/fixtures/website_contract.json")).unwrap();
    let wire: WireMod = serde_json::from_value(fixture["mod_summary"].clone()).unwrap();
    let registry_mod = value(RegistryMod::from_wire(wire, Some("0.0.1".into()), "https://mods.example"));
    put("ModDependency", first(&registry_mod, "dependencies"));
    put("RegistryMod", registry_mod.clone());
    let listing = RegistryListing { registry_url: "https://mods.example".into(), count: 1, mods: Vec::new() };
    let mut listing = value(listing);
    listing["mods"] = Value::Array(vec![registry_mod]);
    put("RegistryListing", listing);
    put(
        "InstalledPackage",
        value(InstalledPackage {
            id: "tuned".into(),
            name: "Tuned".into(),
            version: "1.0.0".into(),
            kind: "content".into(),
            path: "/m/tuned.citymod".into(),
            sha256: "00".repeat(32),
            size_bytes: 1,
            replaced: Vec::new(),
        }),
    );

    put("InstallLink", value(InstallLink { slug: "tuned".into(), version: Some("1.0.0".into()) }));
    put(
        "GameState",
        value(GameState {
            running: true,
            pid: Some(1),
            exit_code: None,
            profile_id: Some("default".into()),
            started_at: Some(0),
            command: Some("avenue".into()),
        }),
    );
    let line = "[2026-01-01T00:00:00Z WARN av_mods] slow".to_owned();
    let c = crate::logs::classify("stderr", &line);
    put(
        "LogLine",
        value(LogLine { stream: "stderr", line, ts: 0, level: c.level, target: c.target, message: c.message }),
    );
    put("EngineStatus", value(EngineStatus::default()));
    put("ModUpdatePlan", value(ModUpdatePlan::default()));
    put("StartupUpdateSummary", value(StartupUpdateSummary::default()));
    put("EngineInstallProgress", value(EngineInstallProgress::Downloading { received: 1, total: 2 }));
    Value::Object(out)
}

/// Behaviour: `tests/fixtures/ui_types.json` is exactly what the commands send now (rewrite it with
/// `AVENUE_WRITE_UI_TYPES=1` after a deliberate change, then update `src/types.ts` until the frontend tests pass).
/// Why: the frontend reads these objects by field name; a field renamed in Rust and not in TypeScript reaches the
/// window as `undefined` with no error anywhere.
#[test]
fn the_ui_types_fixture_is_what_the_commands_send() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    let now = serde_json::to_string_pretty(&ui_types()).unwrap() + "\n";
    if std::env::var_os(WRITE_ENV).is_some() {
        std::fs::write(&path, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(kept == now, "{FIXTURE} is stale: run this test with {WRITE_ENV}=1 and check src/types.ts");
}
