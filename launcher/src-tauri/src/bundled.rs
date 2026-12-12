//! What ships inside the launcher's bundle, installed at start so a fresh install plays offline:
//!
//! - the engine program, built for the same target by the release workflow and bundled as a Tauri sidecar (next to
//!   the launcher's own program), described by the resource `bundled/engine.json`. It is installed into
//!   `Engine/<version>` and made the active engine when none is installed, the active one is damaged, or it is
//!   older than the bundled one. The online engine updates carry on from there. (On macOS the sidecar is signed
//!   again by the bundler, so its digest is not recorded: the app's own signature seals it.)
//! - the official configurable mods (`launcher/bundled-mods.json` pins their registry version and SHA-256; the
//!   release workflow downloads exactly those packages into `bundled/mods/`). Each is installed once, as the
//!   registry install does (digest checked, the manifest must be the pinned mod and version, its origin recorded,
//!   confirmed in the active profile), and only when that mod is not installed already: a mod the player removed
//!   later is not put back, and a newer one is never replaced.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{LauncherConfig, Paths};
use crate::{auto_update, install_flow, mods, registry, updates};

/// The bundle's resource folder that holds `engine.json` and `mods/`.
pub const RESOURCE_FOLDER: &str = "bundled";
/// `bundled/engine.json`.
pub const ENGINE_FILE: &str = "engine.json";
/// `bundled/mods/`, with a copy of the pins file next to the packages.
pub const MODS_FOLDER: &str = "mods";
pub const PINS_FILE: &str = "bundled-mods.json";
/// In the launcher's data folder: the pinned packages already installed once (`id@version`).
pub const INSTALLED_RECORD: &str = "bundled-mods-installed.json";

/// `bundled/engine.json`: the engine program shipped with this launcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledEngine {
    pub version: String,
    /// `updates::target()` of the build it was made for.
    pub target: String,
    /// The program's SHA-256 (hex), checked before the copy is installed. Absent on macOS: Tauri signs the sidecar
    /// again when it bundles it, which changes its bytes, and the app's own signature seals it instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// `launcher/bundled-mods.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pins {
    pub format: u32,
    /// Where the release workflow downloads the packages from.
    pub registry: String,
    pub mods: Vec<Pin>,
}

/// One pinned registry package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub id: String,
    pub slug: String,
    pub version: String,
    pub sha256: String,
    /// What the registry said of this version when it was pinned: recorded as the package's origin.
    #[serde(default)]
    pub verified: bool,
}

impl Pin {
    /// `bundled/mods/<slug>-<version>.citymod`.
    pub fn file_name(&self) -> String {
        format!("{}-{}.{}", self.slug, self.version, mods::PACKAGE_EXTENSION)
    }

    fn key(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }
}

/// Reads and checks a pins file: a known format, an https registry, and for each mod a valid id, a slug, a version
/// and a SHA-256, no id twice.
pub fn parse_pins(text: &str) -> Result<Pins, String> {
    let pins: Pins = serde_json::from_str(text).map_err(|e| format!("{PINS_FILE}: {e}"))?;
    if pins.format != 1 {
        return Err(format!("{PINS_FILE}: unknown format {}", pins.format));
    }
    if !pins.registry.starts_with("https://") {
        return Err(format!("{PINS_FILE}: the registry must be an https address"));
    }
    let mut seen = BTreeSet::new();
    for p in &pins.mods {
        if !mods::valid_id(&p.id) || !seen.insert(p.id.clone()) {
            return Err(format!("{PINS_FILE}: bad or repeated mod id {:?}", p.id));
        }
        if p.slug.is_empty() || !p.slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(format!("{PINS_FILE}: bad slug {:?}", p.slug));
        }
        semver::Version::parse(&p.version).map_err(|_| format!("{PINS_FILE}: {} has no version", p.id))?;
        registry::normalize_sha256(&p.sha256).map_err(|e| format!("{PINS_FILE}: {}: {e}", p.id))?;
    }
    Ok(pins)
}

/// The engine program the bundle carries next to the launcher's own program (`avenue`, `avenue.exe`).
pub fn sidecar_program(exe_dir: &Path) -> PathBuf {
    exe_dir.join(if cfg!(windows) { "avenue.exe" } else { "avenue" })
}

/// Installs the bundled engine into `root` when it is needed: no engine there, a damaged active one, or an older
/// one. `Ok(None)`: nothing to do (no bundled engine in this build, or the installed one is as new). An error says
/// what went wrong; the engine then still runs from the bundle itself (`launch::binary_candidates`).
pub fn install_engine(resources: &Path, exe_dir: &Path, root: &Path) -> Result<Option<String>, String> {
    let info_path = resources.join(RESOURCE_FOLDER).join(ENGINE_FILE);
    let Ok(text) = std::fs::read_to_string(&info_path) else { return Ok(None) };
    let info: BundledEngine = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", info_path.display()))?;
    install_engine_from(&info, &sidecar_program(exe_dir), root)
}

/// [`install_engine`] with the description read.
pub fn install_engine_from(info: &BundledEngine, program: &Path, root: &Path) -> Result<Option<String>, String> {
    if info.target != updates::target() {
        return Err(format!("the bundled engine is for {}, this computer is {}", info.target, updates::target()));
    }
    let bundled =
        semver::Version::parse(info.version.trim()).map_err(|_| format!("{:?} is not a version", info.version))?;
    let active = updates::current_version(root).and_then(|v| semver::Version::parse(&v).ok());
    let floor = match active {
        Some(v) if updates::active_engine_intact(root) => Some(v),
        // A damaged active engine of the same version (or an older one) is put back from the bundle.
        Some(v) if v > bundled => Some(v),
        Some(_) => None,
        None => updates::newest_installed_version(root),
    };
    if floor.is_some_and(|have| have >= bundled) {
        return Ok(None);
    }
    updates::install_program(root, &bundled.to_string(), program, info.sha256.as_deref())?;
    Ok(Some(bundled.to_string()))
}

/// What [`install_mods`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ModsOutcome {
    /// `id@version` installed now.
    pub installed: Vec<String>,
    /// `id: error` for the packages that could not be installed (tried again at the next start).
    pub failed: Vec<String>,
}

/// Installs each pinned package of `bundled/mods/` that was never installed before and whose mod is not installed,
/// as the registry install does. `record` lists what was installed once.
pub fn install_mods(
    resources: &Path,
    cfg: &LauncherConfig,
    paths: &Paths,
    repo: Option<&Path>,
    record: &Path,
) -> ModsOutcome {
    let dir = resources.join(RESOURCE_FOLDER).join(MODS_FOLDER);
    let Ok(text) = std::fs::read_to_string(dir.join(PINS_FILE)) else { return ModsOutcome::default() };
    let pins = match parse_pins(&text) {
        Ok(p) => p,
        Err(e) => return ModsOutcome { installed: Vec::new(), failed: vec![e] },
    };
    install_pinned(&pins, &dir, cfg, paths, repo, record)
}

/// [`install_mods`] with the pins read; the packages are `<dir>/<slug>-<version>.citymod`.
pub fn install_pinned(
    pins: &Pins,
    dir: &Path,
    cfg: &LauncherConfig,
    paths: &Paths,
    repo: Option<&Path>,
    record: &Path,
) -> ModsOutcome {
    let mut done: BTreeSet<String> =
        std::fs::read(record).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let settings = paths.settings_dir(cfg.active());
    let present: BTreeSet<String> =
        auto_update::installed_mods(repo, &paths.mods_dir, &settings).into_iter().map(|m| m.id).collect();
    let mut out = ModsOutcome::default();
    for pin in &pins.mods {
        if done.contains(&pin.key()) {
            continue;
        }
        if present.contains(&pin.id) {
            // Already there (installed from the registry, linked, or a newer one): never replaced, never again.
            done.insert(pin.key());
            continue;
        }
        match install_one(pin, dir, cfg, paths, repo) {
            Ok(()) => {
                done.insert(pin.key());
                out.installed.push(pin.key());
            }
            Err(e) => out.failed.push(format!("{}: {e}", pin.id)),
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&done) {
        let _ = crate::config::write_atomic(record, &text);
    }
    out
}

fn install_one(pin: &Pin, dir: &Path, cfg: &LauncherConfig, paths: &Paths, repo: Option<&Path>) -> Result<(), String> {
    let file = dir.join(pin.file_name());
    let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sha256 = registry::normalize_sha256(&pin.sha256)?;
    let listing = registry::Listing { id: &pin.id, version: &pin.version };
    let (manifest, installed) = registry::verify_and_install(&bytes, &sha256, None, listing, &paths.mods_dir)?;
    let _ = mods::record_origin(&paths.mods_dir, &manifest, &installed.sha256, installed.size_bytes, pin.verified);
    // As an install from Discover: confirmed in the active profile and turned on unless it needs a question of its
    // own; the original game's profile keeps its mods off.
    let _ = install_flow::confirm_installed(cfg, paths, repo, &manifest);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: the repository's pins parse: format 1, an https registry, three official mods with versions and
    /// digests, and Giant City is not among them.
    /// Why: the release workflow downloads exactly these packages; a broken pin would ship a launcher without them.
    #[test]
    fn the_repository_pins_parse() {
        let pins = parse_pins(include_str!("../../bundled-mods.json")).unwrap();
        let ids: Vec<&str> = pins.mods.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["community_fixes", "autosave", "visual_clarity"]);
        assert!(!ids.contains(&"giant_city"), "Giant City is not bundled");
        assert_eq!(pins.registry, "https://mods.avenue4.dev");
        for p in &pins.mods {
            assert_eq!(p.sha256.len(), 64, "{}", p.id);
            assert!(p.file_name().ends_with(".citymod"));
        }
    }

    fn sandbox(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-bundled-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The bundle's engine program (`bytes`) and its description, in `dir`.
    fn bundle(dir: &Path, version: &str, bytes: &[u8]) -> (BundledEngine, PathBuf) {
        let program = dir.join("bundle").join("avenue");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, bytes).unwrap();
        let info = BundledEngine {
            version: version.into(),
            target: updates::target(),
            sha256: Some(registry::sha256_hex(bytes)),
        };
        (info, program)
    }

    fn active(root: &Path) -> Option<Vec<u8>> {
        updates::current_binary(root).map(|p| std::fs::read(p).unwrap())
    }

    /// Behaviour: with an empty Engine folder the bundled engine becomes the active one, offline; started again,
    /// nothing changes; a newer bundle (a launcher update) replaces it and keeps the old one as `previous`; an older
    /// bundle never replaces a newer engine (one an online update installed).
    /// Why: a fresh install must play without the network; the online updates carry on from the bundled version.
    #[test]
    fn the_bundled_engine_is_installed_when_missing_or_older_and_never_downgrades() {
        let dir = sandbox("engine");
        let root = dir.join("Engine");
        let (info, program) = bundle(&dir, "0.0.2", b"engine 0.0.2");
        assert_eq!(install_engine_from(&info, &program, &root), Ok(Some("0.0.2".into())));
        assert_eq!(updates::current_version(&root).as_deref(), Some("0.0.2"));
        assert_eq!(active(&root).as_deref(), Some(&b"engine 0.0.2"[..]));
        assert!(updates::active_engine_intact(&root));
        assert_eq!(install_engine_from(&info, &program, &root), Ok(None), "the same version: nothing to do");

        let (newer, program3) = bundle(&dir, "0.0.3", b"engine 0.0.3");
        assert_eq!(install_engine_from(&newer, &program3, &root), Ok(Some("0.0.3".into())));
        assert_eq!(updates::engine_status(&root).previous_version.as_deref(), Some("0.0.2"));

        let (older, program1) = bundle(&dir, "0.0.1", b"engine 0.0.1");
        assert_eq!(install_engine_from(&older, &program1, &root), Ok(None));
        assert_eq!(updates::current_version(&root).as_deref(), Some("0.0.3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Behaviour: a damaged active engine of the bundled version is put back from the bundle; a bundle whose program
    /// does not match its recorded SHA-256, or made for another computer, installs nothing and says why.
    #[test]
    fn a_damaged_engine_is_repaired_and_a_damaged_bundle_is_refused() {
        let dir = sandbox("engine-damaged");
        let root = dir.join("Engine");
        let (info, program) = bundle(&dir, "0.0.2", b"engine 0.0.2");
        install_engine_from(&info, &program, &root).unwrap();
        std::fs::write(updates::current_binary(&root).unwrap(), b"truncated").unwrap();
        assert!(!updates::active_engine_intact(&root));
        assert_eq!(install_engine_from(&info, &program, &root), Ok(Some("0.0.2".into())));
        assert_eq!(active(&root).as_deref(), Some(&b"engine 0.0.2"[..]));

        let other = sandbox("engine-bad-bundle");
        let root = other.join("Engine");
        let (mut info, program) = bundle(&other, "0.0.2", b"engine 0.0.2");
        info.sha256 = Some(registry::sha256_hex(b"something else"));
        let err = install_engine_from(&info, &program, &root).unwrap_err();
        assert!(err.contains("SHA-256"), "{err}");
        assert_eq!(updates::current_version(&root), None);
        info.target = "plan9-mips".into();
        assert!(install_engine_from(&info, &program, &root).unwrap_err().contains("plan9-mips"));
        // Without a recorded digest (a macOS bundle), the copy is installed as it is.
        info.target = updates::target();
        info.sha256 = None;
        assert_eq!(install_engine_from(&info, &program, &root), Ok(Some("0.0.2".into())));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    /// A `.citymod` with only its manifest.
    fn package(id: &str, version: &str) -> Vec<u8> {
        use std::io::Write;
        let toml =
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"content\"\n");
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mod.toml", opts).unwrap();
            zip.write_all(toml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    /// Behaviour: each pinned package is installed once into the mods folder with its origin recorded; one already
    /// installed is left alone, a package that is not the pinned bytes is refused, and a mod the player removed
    /// after its first install is not put back.
    /// Why: the official mods come with the launcher as if installed from the registry, without overriding the
    /// player's own choices later.
    #[test]
    fn the_pinned_mods_are_installed_once_and_only_when_missing() {
        let dir = sandbox("mods");
        let bundle_dir = dir.join("bundle");
        std::fs::create_dir_all(&bundle_dir).unwrap();
        let paths = Paths {
            mods_dir: dir.join("Mods"),
            engine_settings_dir: dir.join("ModSettings"),
            profiles_dir: dir.join("Profiles"),
        };
        let cfg = LauncherConfig::default();
        let record = dir.join(INSTALLED_RECORD);
        let mut pins = Pins { format: 1, registry: "https://mods.example".into(), mods: Vec::new() };
        for (id, slug) in [("alpha_fix", "alpha-fix"), ("beta_save", "beta-save"), ("gamma", "gamma")] {
            let bytes = package(id, "0.1.0");
            let pin = Pin {
                id: id.into(),
                slug: slug.into(),
                version: "0.1.0".into(),
                sha256: registry::sha256_hex(&bytes),
                verified: false,
            };
            let shipped = if id == "gamma" { package(id, "0.1.1") } else { bytes };
            std::fs::write(bundle_dir.join(pin.file_name()), shipped).unwrap();
            pins.mods.push(pin);
        }
        // beta_save is already installed (a newer one, from the registry).
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::write(paths.mods_dir.join("beta_save.citymod"), package("beta_save", "0.2.0")).unwrap();

        let out = install_pinned(&pins, &bundle_dir, &cfg, &paths, None, &record);
        assert_eq!(out.installed, ["alpha_fix@0.1.0"]);
        assert_eq!(out.failed.len(), 1, "{:?}", out.failed);
        assert!(out.failed[0].starts_with("gamma:"), "{:?}", out.failed);
        assert_eq!(mods::read_package_manifest(&paths.mods_dir.join("alpha_fix.citymod")).unwrap().version, "0.1.0");
        assert_eq!(mods::read_package_manifest(&paths.mods_dir.join("beta_save.citymod")).unwrap().version, "0.2.0");
        assert!(!paths.mods_dir.join("gamma.citymod").exists());

        // Removed by the player: not put back at the next start.
        std::fs::remove_file(paths.mods_dir.join("alpha_fix.citymod")).unwrap();
        let again = install_pinned(&pins, &bundle_dir, &cfg, &paths, None, &record);
        assert_eq!(again.installed, Vec::<String>::new());
        assert!(!paths.mods_dir.join("alpha_fix.citymod").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_pins_are_refused() {
        let good = include_str!("../../bundled-mods.json");
        assert!(parse_pins(&good.replace("\"format\": 1", "\"format\": 2")).is_err());
        assert!(parse_pins(&good.replace("https://mods", "http://mods")).is_err());
        assert!(parse_pins(&good.replace("\"0.0.1\"", "\"latest\"")).is_err());
        assert!(parse_pins(&good.replace("89ae8445", "zz")).is_err());
        assert!(
            parse_pins(&good.replace("\"autosave\",\n      \"slug\"", "\"community_fixes\",\n      \"slug\"")).is_err()
        );
    }
}
