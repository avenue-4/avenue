//! Avenue Launcher: the Tauri commands the window calls (`src/api.ts` names each one).

#[cfg(test)]
mod adversarial_tests;
pub mod auto_update;
pub mod bundled;
pub mod config;
#[cfg(test)]
mod consent_tests;
pub mod deep_link;
mod error_reports;
pub mod held;
pub mod install_flow;
pub mod instance;
pub mod launch;
pub mod logs;
pub mod mods;
pub mod mods_profile;
pub mod native_build;
pub mod registry;
#[cfg(test)]
mod release_urls;
pub mod revocation;
#[cfg(test)]
mod revocation_tests;
#[cfg(test)]
mod ui_types_tests;
pub mod updates;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use config::{LauncherConfig, Paths, Resolution, WhilePlaying};
use error_reports::{ConsentKind, ConsentState, GrantedConsent};
use launch::{GameState, Runner, UpdateKind};
use mods::{JsonValues, ModList};
use mods_profile::ModsProfile;
use native_build::job::Emit;
use native_build::toolchain::{Probe, SystemProbe, Toolchain, ToolchainProgress, ToolchainStatus};
use native_build::verify::{KeyRing, SourceListing, Trust};
use native_build::{BuildEvent, BuildTicket, NativeBuilds};

/// The config the commands share; saved on every change.
struct AppState {
    config: Mutex<LauncherConfig>,
    runner: Runner,
    /// The last update checks, for the matching install command.
    engine_offer: Mutex<Option<updates::EngineOffer>>,
    /// An `avenue://install/...` link the launcher was started with, until the window takes it.
    pending_link: Mutex<Option<Result<deep_link::InstallLink, String>>>,
    /// The launcher update the last check found, held until an install succeeds.
    launcher_update: held::HeldLauncherUpdate<tauri_plugin_updater::Update>,
    /// The packages the player is being asked about, so allowing one installs exactly what was shown, once.
    staged: Mutex<registry::StagedStore>,
    /// The last startup update check, for the dialog's "Update now": only updates it offered can be applied.
    last_check: Mutex<Option<LastCheck>>,
    /// The registry versions the registry itself listed as verified, so an install records the right origin.
    verified: Mutex<registry::VerifiedListings>,
    /// The player closed the launcher while the game ran: it stays hidden, reading the game's output, and quits when
    /// the game exits.
    quit_after_game: AtomicBool,
    /// The native mod builder, once `setup` opened its folders under the launcher's data folder.
    native: OnceLock<NativeHost>,
    /// The managed Rust install is running: a second one is refused.
    installing_toolchain: AtomicBool,
}

/// What the last `check_all_updates` offered.
struct LastCheck {
    summary: auto_update::StartupUpdateSummary,
    revoked: Vec<revocation::Revoked>,
}

fn cfg(state: &State<'_, AppState>) -> LauncherConfig {
    state.config.lock().unwrap().clone()
}

/// `profile`, or the active one when `None`.
fn pick_profile<'a>(cfg: &'a LauncherConfig, profile: Option<&str>) -> Result<&'a config::Profile, String> {
    match profile {
        Some(id) => cfg.profile(id).ok_or_else(|| format!("no profile {id:?}")),
        None => Ok(cfg.active()),
    }
}

/// The settings folder of `profile` (the active one when `None`), and whether its mods are on.
fn profile_settings(cfg: &LauncherConfig, profile: Option<&str>) -> Result<(Paths, PathBuf, bool), String> {
    let paths = Paths::resolve(cfg)?;
    let profile = pick_profile(cfg, profile)?;
    Ok((paths.clone(), paths.settings_dir(profile), profile.mods_enabled))
}

fn active_settings(cfg: &LauncherConfig) -> Result<(Paths, PathBuf, bool), String> {
    profile_settings(cfg, None)
}

/// The Mods page of `profile`, after its settings folder got its preset and lost any half-on mod
/// (`mods::prepare_profile`).
fn current_list(
    cfg: &LauncherConfig,
    profile: Option<&str>,
    native: Option<&NativeHost>,
) -> Result<(ModList, PathBuf), String> {
    let p = pick_profile(cfg, profile)?;
    let paths = Paths::resolve(cfg)?;
    let settings = paths.settings_dir(p);
    let repo = launch::repo_root();
    if p.mods_enabled {
        // A folder the launcher cannot write still lists, as it is; the launch reports the failure.
        let _ = mods::prepare_profile(repo.as_deref(), &paths.mods_dir, &settings, p.mod_preset());
    }
    let list = mods::list(repo.as_deref(), &paths.mods_dir, &settings, p.mods_enabled)
        .with_legacy_plugins(config::plugins_dir(cfg.real_user_dir).as_deref());
    // A WASM-only profile reads no build: its native mods are incompatible, not waiting for one.
    let list = if p.mods_profile.builds_native() { with_native_builds(list, native) } else { list };
    Ok((list.with_mods_profile(p.mods_profile), settings))
}

fn ensure_profile_mods(cfg: &LauncherConfig, profile: Option<&str>) -> Result<(), String> {
    let p = pick_profile(cfg, profile)?;
    if p.mods_enabled { Ok(()) } else { Err(format!("\"{}\" is the original game: its mods stay off.", p.name)) }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BinaryInfo {
    path: Option<String>,
    source: Option<String>,
    candidates: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GameDataInfo {
    path: Option<String>,
    /// `SimCity_1.dat` is there.
    valid: bool,
    /// The `.dat` files found (SimCity_1..5, EP1, Sound, Intro).
    dat_files: Vec<String>,
    candidates: Vec<String>,
    from_env: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Environment {
    os: &'static str,
    arch: &'static str,
    repo_root: Option<String>,
    binary: BinaryInfo,
    game_data: GameDataInfo,
    mods_dir: String,
    settings_dir: String,
    engine_settings_dir: String,
    regions_dir: Option<String>,
    plugins_dir: Option<String>,
    config_path: Option<String>,
    engine_version: Option<String>,
    launcher_version: &'static str,
}

const DAT_FILES: &[&str] = &[
    "SimCity_1.dat",
    "SimCity_2.dat",
    "SimCity_3.dat",
    "SimCity_4.dat",
    "SimCity_5.dat",
    "EP1.dat",
    "Sound.dat",
    "Intro.dat",
];

#[tauri::command]
fn detect_environment(state: State<'_, AppState>) -> Result<Environment, String> {
    let cfg = cfg(&state);
    let repo = launch::repo_root();
    let (paths, settings, _) = active_settings(&cfg)?;
    let bin = launch::find_binary(&cfg, repo.as_deref());
    let gd = launch::game_data(&cfg);
    let dat_files: Vec<String> = gd
        .as_ref()
        .map(|d| DAT_FILES.iter().filter(|f| d.join(f).is_file()).map(|f| (*f).to_owned()).collect())
        .unwrap_or_default();
    let show = |p: &Path| p.display().to_string();
    Ok(Environment {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        repo_root: repo.as_deref().map(show),
        binary: BinaryInfo {
            path: bin.as_ref().map(|(p, _)| show(p)),
            source: bin.as_ref().map(|(_, s)| (*s).to_owned()),
            candidates: launch::binary_candidates(&cfg, repo.as_deref()).iter().map(|(p, _)| show(p)).collect(),
        },
        game_data: GameDataInfo {
            valid: dat_files.iter().any(|f| f == "SimCity_1.dat"),
            path: gd.as_deref().map(show),
            dat_files,
            candidates: config::game_data_candidates().iter().map(|p| show(p)).collect(),
            from_env: cfg.game_data_dir.is_none() && std::env::var_os(config::GAMEDATA_ENV).is_some(),
        },
        mods_dir: show(&paths.mods_dir),
        settings_dir: show(&settings),
        engine_settings_dir: show(&paths.engine_settings_dir),
        regions_dir: config::regions_dir(cfg.real_user_dir).as_deref().map(show),
        plugins_dir: config::plugins_dir(cfg.real_user_dir).as_deref().map(show),
        config_path: LauncherConfig::path().as_deref().map(show),
        engine_version: engine_version(repo.as_deref()),
        launcher_version: env!("CARGO_PKG_VERSION"),
    })
}

/// The engine that launches: the version installed by an update, else the repository's.
fn engine_version(repo: Option<&Path>) -> Option<String> {
    updates::engine_root().as_deref().and_then(updates::current_version).or_else(|| mods::engine_build(repo))
}

/// Runs `work` on a blocking thread. The mod commands read and write files and hash packages; as plain commands
/// they ran on the window's main thread, which froze the whole window while they worked.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

/// The mods of `profile` (the active one when `None`): the Mods page edits any profile.
#[tauri::command]
async fn list_mods(state: State<'_, AppState>, profile: Option<String>) -> Result<ModList, String> {
    let cfg = cfg(&state);
    let native = natives(&state);
    blocking(move || Ok(current_list(&cfg, profile.as_deref(), native.as_ref())?.0)).await
}

/// The Mods page's switch: on or off in one step (`mods::set_enabled`). A curated native mod is trusted as it turns
/// on; a mod that needs the player's answer (`ModInfo::needs_confirmation`) turns on only with `confirmed`, which the
/// window sends after its confirmation dialog.
#[tauri::command]
async fn set_mod_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
    confirmed: Option<bool>,
    profile: Option<String>,
) -> Result<ModList, String> {
    let cfg = cfg(&state);
    let native = natives(&state);
    blocking(move || {
        let profile = profile.as_deref();
        ensure_profile_mods(&cfg, profile)?;
        let (list, settings) = current_list(&cfg, profile, native.as_ref())?;
        mods::set_enabled(&list, &settings, &id, enabled, confirmed.unwrap_or(false))?;
        Ok(current_list(&cfg, profile, native.as_ref())?.0)
    })
    .await
}

#[tauri::command]
async fn save_mod_settings(
    state: State<'_, AppState>,
    id: String,
    values: JsonValues,
    profile: Option<String>,
) -> Result<JsonValues, String> {
    let cfg = cfg(&state);
    let native = natives(&state);
    blocking(move || {
        let profile = profile.as_deref();
        ensure_profile_mods(&cfg, profile)?;
        let (list, settings) = current_list(&cfg, profile, native.as_ref())?;
        mods::save_values(&settings, mods::find(&list, &id)?, &values)
    })
    .await
}

#[tauri::command]
async fn reset_mod_settings(
    state: State<'_, AppState>,
    id: String,
    profile: Option<String>,
) -> Result<JsonValues, String> {
    let cfg = cfg(&state);
    let native = natives(&state);
    blocking(move || {
        let profile = profile.as_deref();
        ensure_profile_mods(&cfg, profile)?;
        let (list, settings) = current_list(&cfg, profile, native.as_ref())?;
        mods::reset_values(&settings, mods::find(&list, &id)?)
    })
    .await
}

/// Turns a classic plugin placed by hand on or off by moving it between `Plugins/` and `PluginsDisabled/`
/// (`mods::set_legacy_plugin_enabled`). The folder is shared by every profile; refused while the game runs (as
/// asked of its process), and no launch starts while the plugin moves.
#[tauri::command]
async fn set_legacy_plugin_enabled(
    state: State<'_, AppState>,
    name: String,
    enabled: bool,
    profile: Option<String>,
) -> Result<ModList, String> {
    let gate = state.runner.gate();
    let claim = gate
        .begin_mod_install()
        .map_err(|e| if gate.game_running() { "quit the game before turning plugins on or off".into() } else { e })?;
    let cfg = cfg(&state);
    let native = natives(&state);
    blocking(move || {
        let _claim = claim;
        let plugins = config::plugins_dir(cfg.real_user_dir).ok_or("no documents folder")?;
        mods::set_legacy_plugin_enabled(&plugins, &name, enabled)?;
        Ok(current_list(&cfg, profile.as_deref(), native.as_ref())?.0)
    })
    .await
}

/// Shows a legacy plugin selected in Finder, Explorer or the file manager.
#[tauri::command]
fn reveal_legacy_plugin(state: State<'_, AppState>, name: String, enabled: bool) -> Result<(), String> {
    let cfg = cfg(&state);
    let plugins = config::plugins_dir(cfg.real_user_dir).ok_or("no documents folder")?;
    launch::reveal_path(&mods::legacy_plugin_path(&plugins, &name, enabled)?)
}

/// Reads the manifest of a package the player picked, for the permissions confirmation. Installs nothing.
#[tauri::command]
fn inspect_local_mod(path: String) -> Result<mods::Manifest, String> {
    mods::read_package_manifest(Path::new(&path))
}

/// Installs a package from outside the store (picked or dropped on the window), after the player confirmed
/// `consent_key` (from [`inspect_local_mod`]). It counts as a local file whatever it holds (`mods::Origin::Local`),
/// so native code in it asks again before it turns on. The mod is not turned on, and a mod id that is already on is
/// turned off until it is confirmed again. Refused while the game runs (its packages are open); no launch starts
/// during the install.
#[tauri::command]
async fn install_mod(
    state: State<'_, AppState>,
    path: String,
    consent_key: String,
    profile: Option<String>,
) -> Result<ModList, String> {
    let claim = state.runner.gate().begin_mod_install()?;
    let cfg = cfg(&state);
    let native = natives(&state);
    blocking(move || {
        let _claim = claim;
        let profile = profile.as_deref();
        ensure_profile_mods(&cfg, profile)?;
        let (paths, settings, _) = profile_settings(&cfg, profile)?;
        refuse_revoked_file(&paths, Path::new(&path))?;
        mods::install_local(Path::new(&path), &paths.mods_dir, &settings, &consent_key)?;
        Ok(current_list(&cfg, profile, native.as_ref())?.0)
    })
    .await
}

/// Refuses a package file the cached revocation list withdraws (by release or by digest).
fn refuse_revoked_file(paths: &Paths, file: &Path) -> Result<(), String> {
    let list = revocation::load_cached(&paths.engine_settings_dir);
    if list.is_empty() {
        return Ok(());
    }
    let meta = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if meta.len() > mods::LOCAL_PACKAGE_LIMIT {
        return Ok(());
    }
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let m = mods::read_manifest_from(std::io::Cursor::new(&bytes))?;
    revocation::refuse_if_revoked(&list, &m.id, &m.version, Some(&registry::sha256_hex(&bytes)))
}

/// Applies `list` to the active profile's mods.
fn enforce_active(cfg: &LauncherConfig, list: &[revocation::Revoked]) -> Vec<revocation::Quarantined> {
    match active_settings(cfg) {
        Ok((paths, settings, true)) => revocation::enforce_revocations(&paths.mods_dir, &settings, list),
        _ => Vec::new(),
    }
}

/// The installed version of each mod id (packages and linked mods), for the Discover page's badges.
fn installed_versions(cfg: &LauncherConfig) -> std::collections::BTreeMap<String, String> {
    current_list(cfg, None, None)
        .map(|(list, _)| list.mods.into_iter().map(|m| (m.manifest.id, m.manifest.version)).collect())
        .unwrap_or_default()
}

/// The audited mods of the registry (`GET {registry}/api/v1/mods`), with what this machine already has.
#[tauri::command]
async fn fetch_registry_mods(
    state: State<'_, AppState>,
    query: Option<String>,
) -> Result<registry::RegistryListing, String> {
    let cfg = cfg(&state);
    let base = registry::registry_url()?;
    let wire = registry::fetch_mods(&base, query.as_deref()).await?;
    {
        let mut seen = state.verified.lock().unwrap();
        for w in &wire {
            seen.remember(w);
        }
    }
    if let Ok(paths) = Paths::resolve(&cfg) {
        let list = revocation::refresh(&base, &paths.engine_settings_dir).await;
        for q in enforce_active(&cfg, &list) {
            eprintln!("{} {}: quarantined ({})", q.mod_id, q.version, q.reason);
        }
    }
    let have = installed_versions(&cfg);
    let mods: Vec<_> = wire
        .into_iter()
        .map(|w| {
            let installed = have.get(&w.id).cloned();
            registry::RegistryMod::from_wire(w, installed, &base)
        })
        .collect();
    Ok(registry::RegistryListing { registry_url: base, count: mods.len(), mods })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RegistryInstall {
    installed: registry::InstalledPackage,
    /// The Mods page after the install.
    list: ModList,
    /// The mod was also turned on in the active profile (a profile with mods on only).
    enabled: bool,
}

/// The phase of a registry install, sent as `avenue://install` so Discover can show each row's progress
/// (several installs can run at once).
#[derive(Clone, serde::Serialize)]
struct InstallPhase<'a> {
    slug: &'a str,
    phase: &'static str,
}

const INSTALL_EVENT: &str = "avenue://install";

/// Downloads one version, checks it and returns its manifest for the permissions confirmation. Nothing is
/// installed: the package waits in memory for [`download_registry_mod`] (`install_flow::inspect`).
#[tauri::command]
async fn inspect_registry_mod(
    state: State<'_, AppState>,
    slug: String,
    id: String,
    version: String,
    expected_sha256: String,
) -> Result<InspectedMod, String> {
    let base = registry::registry_url()?;
    let cache = Paths::resolve(&cfg(&state)).ok().map(|p| p.engine_settings_dir);
    let req = install_flow::Request { slug: &slug, id: &id, version: &version, expected_sha256: &expected_sha256 };
    let inspected = install_flow::inspect(&base, cache.as_deref(), &state.staged, req).await?;
    Ok(InspectedMod { manifest: inspected.manifest, inspect_token: inspected.inspect_token })
}

/// The manifest the player is asked about, and the one-time token [`download_registry_mod`] needs.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InspectedMod {
    #[serde(flatten)]
    manifest: mods::Manifest,
    inspect_token: String,
}

/// Installs the package [`inspect_registry_mod`] staged, once, with the token it returned
/// (`install_flow::install_inspected`): without a valid token nothing is downloaded or installed. Refused while
/// the game runs (its packages are open); no launch starts during the install.
#[tauri::command]
async fn download_registry_mod(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    slug: String,
    id: String,
    version: String,
    expected_sha256: String,
    inspect_token: String,
) -> Result<RegistryInstall, String> {
    let _claim = state.runner.gate().begin_mod_install()?;
    let cfg = cfg(&state);
    let native = natives(&state);
    let paths = Paths::resolve(&cfg)?;
    let repo = launch::repo_root();
    let req = install_flow::Request { slug: &slug, id: &id, version: &version, expected_sha256: &expected_sha256 };
    let done = install_flow::install_inspected(
        &cfg,
        &paths,
        repo.as_deref(),
        &state.staged,
        &state.verified,
        req,
        &inspect_token,
        |phase| {
            let _ = app.emit(INSTALL_EVENT, InstallPhase { slug: &slug, phase });
        },
    )?;
    Ok(RegistryInstall {
        installed: done.installed,
        list: current_list(&cfg, None, native.as_ref())?.0,
        enabled: done.enabled,
    })
}

/// The install link the launcher was started with, once (the window asks at start).
#[tauri::command]
fn take_pending_install_link(state: State<'_, AppState>) -> Result<Option<deep_link::InstallLink>, String> {
    state.pending_link.lock().unwrap().take().transpose()
}

/// Checks an install link against the registry and returns the registry's own entry for the mod
/// (`install_flow::resolve_link`): its audited version and SHA-256 come from there, never from the link.
#[tauri::command]
async fn resolve_install_link(state: State<'_, AppState>, url: String) -> Result<registry::RegistryMod, String> {
    let cfg = cfg(&state);
    let base = registry::registry_url()?;
    let found = install_flow::resolve_link(&base, &url, &state.verified).await?;
    let installed = installed_versions(&cfg).get(&found.id).cloned();
    Ok(registry::RegistryMod::from_wire(found, installed, &base))
}

/// What one mod's registry page adds to the listing (`GET {registry}/api/v1/mods/{slug}`): its declared settings,
/// licence and compatibility, for the launcher's mod page. Read only; nothing is installed or remembered.
#[tauri::command]
async fn fetch_registry_mod_detail(slug: String) -> Result<registry::WireModDetail, String> {
    let base = registry::registry_url()?;
    registry::fetch_mod_detail(&base, &slug).await
}

#[tauri::command]
fn get_launcher_config(state: State<'_, AppState>) -> LauncherConfig {
    cfg(&state)
}

/// Saves the settings the window sends. The error reports consents are never taken from the window: the values
/// already held (and on disk) are kept, under the same lock as the write, so only `set_error_reports_consent`
/// can change them.
#[tauri::command]
fn save_launcher_config(
    app: AppHandle,
    state: State<'_, AppState>,
    cfg: LauncherConfig,
) -> Result<LauncherConfig, String> {
    let mut cfg = cfg;
    let mut held = state.config.lock().unwrap();
    cfg.keep_consent_of(&held);
    cfg.keep_update_preferences_of(&held);
    cfg.normalize();
    if let Err(e) = cfg.save() {
        drop(held);
        report_launcher_error(&app, &format!("could not save the launcher settings: {e}"));
        return Err(e);
    }
    *held = cfg.clone();
    Ok(cfg)
}

/// The size Auto launches at, from the primary monitor (where the engine's window opens).
fn auto_resolution(app: &AppHandle) -> Option<(u32, u32)> {
    let m = app.primary_monitor().ok().flatten()?;
    let size = m.size();
    launch::auto_size((size.width, size.height), m.scale_factor())
}

fn auto_for(app: &AppHandle, cfg: &LauncherConfig) -> Option<(u32, u32)> {
    (cfg.display.resolution_mode() == Resolution::Auto).then(|| auto_resolution(app)).flatten()
}

// --- Native mods built on this computer (`native_build`) -------------------------------------------------------

/// The folder of the native builds under the launcher's data folder.
const NATIVE_DIR: &str = "native_builds";

/// The native mod builder of this launcher.
#[derive(Clone)]
struct NativeHost {
    builds: Arc<NativeBuilds>,
    /// The keys source signatures are checked against (the ones `builds` trusts).
    keys: KeyRing,
    /// The launcher's data folder: the managed Rust toolchain lives in it.
    data: PathBuf,
    /// The inspected sources waiting for the player's yes.
    sources: Arc<Mutex<registry::NativeSourceStore>>,
}

impl NativeHost {
    /// The builder under `<data>/native_builds`, trusting `keys`; leftovers of an interrupted build are removed.
    fn open(data: &Path, keys: KeyRing) -> std::io::Result<Self> {
        let builds = NativeBuilds::new(&data.join(NATIVE_DIR), keys.clone())?;
        let _ = builds.cache().clean_staging();
        Ok(Self { builds: Arc::new(builds), keys, data: data.to_path_buf(), sources: Arc::default() })
    }
}

fn natives(state: &AppState) -> Option<NativeHost> {
    state.native.get().cloned()
}

fn native_host(state: &AppState) -> Result<NativeHost, String> {
    natives(state).ok_or_else(|| "native mods cannot be built: the launcher has no data folder".into())
}

/// `list` with the build state of its native mods published as source, read from the build cache.
fn with_native_builds(list: ModList, native: Option<&NativeHost>) -> ModList {
    let Some(native) = native.filter(|_| list.mods.iter().any(|m| m.build_state.is_some())) else { return list };
    let records: Vec<_> = native.builds.cache().entries().into_iter().map(|b| b.record).collect();
    list.with_native_builds(&records, &mods::NativeTarget::current())
}

/// `inspect_native_source`: the checked source, what the consent shows about it, and the token that builds it.
#[derive(Debug, Clone, Serialize)]
struct NativeSourceInspection {
    token: String,
    sha256: String,
    trust: Trust,
    commit: String,
    repo_url: String,
    dependencies: u32,
    build_scripts: u32,
    proc_macros: u32,
    size: u64,
    cached: bool,
}

/// One entry of `list_native_builds`: the cache record of a built library.
#[derive(Debug, Clone, Serialize)]
struct NativeBuildSummary {
    digest: String,
    mod_id: String,
    version: String,
    target: String,
    api_line: String,
    toolchain: String,
    built_at: u64,
}

/// Writes the downloaded source `bytes` to the sources folder, checks its signature against `listing` and unpacks
/// it into a throwaway folder (nothing is built), then stages it for one build. A refused source is not kept.
fn inspect_source(
    host: &NativeHost,
    listing: SourceListing,
    bytes: &[u8],
    target: &mods::NativeTarget,
) -> Result<NativeSourceInspection, String> {
    use native_build::extract::{Limits, extract_package};
    if listing.abi != target.abi {
        return Err(format!(
            "{} {} is built for native ABI {}, this game loads ABI {}",
            listing.id, listing.version, listing.abi, target.abi
        ));
    }
    let cache = host.builds.cache();
    let dir = cache.sources_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let digest = registry::sha256_hex(bytes);
    let path = dir.join(format!("{digest}.tar.gz"));
    let tmp = dir.join(format!(".{digest}.{}.part", uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })?;
    let checked = (|| {
        native_build::verify::verify_source(&path, &listing, &host.keys)
            .map_err(|e| format!("the source does not match its signature: {e}"))?;
        let staging = cache.stage().map_err(|e| e.to_string())?;
        extract_package(&path, staging.dir(), &listing, &Limits::default())
            .map_err(|e| format!("the source package is refused: {e}"))?;
        Ok::<(), String>(())
    })();
    if let Err(e) = checked {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    let key = native_build::cache::BuildKey {
        source_sha256: listing.sha256.clone(),
        api_line: target.api_line.clone(),
        abi: target.abi,
        target: target.target.clone(),
    };
    let cached = cache.lookup(&key).is_some();
    let shown = NativeSourceInspection {
        token: String::new(),
        sha256: listing.sha256.clone(),
        trust: listing.trust,
        commit: listing.commit.clone(),
        repo_url: listing.repo_url.clone(),
        dependencies: listing.dependencies,
        build_scripts: listing.build_scripts,
        proc_macros: listing.proc_macros,
        size: bytes.len() as u64,
        cached,
    };
    let token = host.sources.lock().unwrap().stage(std::time::Instant::now(), path, listing);
    Ok(NativeSourceInspection { token, ..shown })
}

/// Starts the build of the source staged under `token` (spending it): the cached library, or a build in the
/// background whose events go to `emit`.
fn start_source_build(
    host: &NativeHost,
    token: &str,
    toolchain: Option<Toolchain>,
    target: &mods::NativeTarget,
    emit: Emit,
) -> Result<BuildTicket, String> {
    let (package, listing) = host.sources.lock().unwrap().take(std::time::Instant::now(), token)?;
    let req = native_build::BuildRequest {
        package,
        listing,
        api_line: target.api_line.clone(),
        native_abi: target.abi,
        target: target.target.clone(),
    };
    host.builds.start_build(req, toolchain, emit).map_err(|e| e.message)
}

/// The mods profile of the active profile: the native build commands follow it.
fn active_mods_profile(state: &State<'_, AppState>) -> ModsProfile {
    cfg(state).active().mods_profile
}

/// The compiler and linker found through `probe`, unless `profile` never builds native code: then nothing is
/// looked for and the window is told why.
fn toolchain_status_under(profile: ModsProfile, data: &Path, probe: &dyn Probe) -> Result<ToolchainStatus, String> {
    profile.allow_native_work("Looking for a Rust compiler")?;
    Ok(ToolchainStatus::of(&native_build::toolchain::detect(data, probe), probe))
}

/// [`start_source_build`] with the compiler found through `probe`, unless `profile` never builds native code: then
/// no compiler is looked for, nothing is built and the staged source keeps its token.
fn build_under(
    profile: ModsProfile,
    host: &NativeHost,
    token: &str,
    probe: &dyn Probe,
    target: &mods::NativeTarget,
    emit: Emit,
) -> Result<BuildTicket, String> {
    profile.allow_native_work("Building native code")?;
    let toolchain = native_build::toolchain::detect(&host.data, probe).ok();
    start_source_build(host, token, toolchain, target, emit)
}

/// The end of the log of a build, by its id or its cache digest; a build without a log has an empty one.
fn read_build_log(host: &NativeHost, build_id: Option<u64>, digest: Option<String>) -> Result<String, String> {
    let read = match (build_id, digest) {
        (Some(id), _) => host.builds.read_log(id),
        (None, Some(digest)) => host.builds.read_log_digest(&digest),
        (None, None) => return Err("which build's log? Give a build id or a digest".into()),
    };
    match read {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && build_id.is_none() => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// The cached builds, for `list_native_builds`.
fn build_summaries(host: &NativeHost) -> Vec<NativeBuildSummary> {
    host.builds
        .cache()
        .entries()
        .into_iter()
        .map(|b| NativeBuildSummary {
            digest: b.digest,
            mod_id: b.record.mod_id,
            version: b.record.version,
            target: b.record.key.target,
            api_line: b.record.key.api_line,
            toolchain: b.record.toolchain,
            built_at: b.record.built_at,
        })
        .collect()
}

fn toolchain_status(data: &Path) -> ToolchainStatus {
    let probe = SystemProbe::default();
    ToolchainStatus::of(&native_build::toolchain::detect(data, &probe), &probe)
}

/// The Rust compiler and system linker native mods are built with.
#[tauri::command]
async fn native_toolchain_status(state: State<'_, AppState>) -> Result<ToolchainStatus, String> {
    let profile = active_mods_profile(&state);
    let host = native_host(&state)?;
    blocking(move || toolchain_status_under(profile, &host.data, &SystemProbe::default())).await
}

/// Holds the "a managed install runs" flag for one install.
struct ToolchainClaim<'a>(&'a AtomicBool);

impl Drop for ToolchainClaim<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Installs Rust for Avenue under the launcher's data folder, after the player asked for it: `rustup-init` is
/// downloaded over HTTPS from rustup's own site, checked against its published SHA-256 and run; its output goes
/// out as `avenue://toolchain`. The system linker is never installed (it is the platform's own).
#[tauri::command]
async fn install_managed_toolchain(app: AppHandle, state: State<'_, AppState>) -> Result<ToolchainStatus, String> {
    active_mods_profile(&state).allow_native_work("Installing Rust")?;
    let host = native_host(&state)?;
    if state.installing_toolchain.swap(true, Ordering::SeqCst) {
        return Err("Rust is already being installed".into());
    }
    let _claim = ToolchainClaim(&state.installing_toolchain);
    let url = native_build::toolchain::rustup_init_url(native_build::toolchain::launcher_host());
    let published = registry::fetch_https(&format!("{url}.sha256"), 4096).await?;
    let expected = String::from_utf8_lossy(&published).split_whitespace().next().unwrap_or_default().to_owned();
    let expected = registry::normalize_sha256(&expected).map_err(|e| format!("{url}.sha256: {e}"))?;
    let installer = registry::fetch_https(&url, 64 << 20).await?;
    blocking(move || {
        let (rustup_home, _) = native_build::toolchain::managed_homes(&host.data);
        let dir = rustup_home.parent().unwrap_or(&host.data).to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let file = dir.join(format!("rustup-init-{}{}", uuid::Uuid::new_v4().simple(), std::env::consts::EXE_SUFFIX));
        std::fs::write(&file, &installer).map_err(|e| format!("{}: {e}", file.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755));
        }
        let mut on = |p: ToolchainProgress| {
            let _ = app.emit(native_build::TOOLCHAIN_EVENT, &p);
        };
        let installed = native_build::toolchain::check_installer(&file, &expected).and_then(|()| {
            let probe = SystemProbe::default();
            native_build::toolchain::install_managed(&host.data, &file, &probe, &mut on, &Default::default())
        });
        let _ = std::fs::remove_file(&file);
        if let Err(e) = installed {
            on(ToolchainProgress { line: e.to_string(), done: true });
            return Err(e.to_string());
        }
        Ok(toolchain_status(&host.data))
    })
    .await
}

/// Downloads the signed source of a native mod version, checks its signature and unpacks it, without building
/// anything; answers with what the player is asked about and the one-time token `start_native_build` takes.
#[tauri::command]
async fn inspect_native_source(
    state: State<'_, AppState>,
    id: String,
    version: String,
) -> Result<NativeSourceInspection, String> {
    active_mods_profile(&state).allow_native_work("Preparing a native build")?;
    let host = native_host(&state)?;
    let base = registry::registry_url()?;
    let listing = registry::fetch_source_listing(&base, &id, &version).await?;
    let bytes = registry::download_source(&listing).await?;
    blocking(move || inspect_source(&host, listing, &bytes, &mods::NativeTarget::current())).await
}

/// Builds the source inspected under `token`, after the player said yes to its native code. Answers at once: a
/// cached build is `cached`, otherwise the build's progress arrives as `avenue://native-build`.
#[tauri::command]
async fn start_native_build(app: AppHandle, state: State<'_, AppState>, token: String) -> Result<BuildTicket, String> {
    let profile = active_mods_profile(&state);
    let host = native_host(&state)?;
    blocking(move || {
        let emit: Emit = Arc::new(move |e: BuildEvent| {
            let _ = app.emit(native_build::BUILD_EVENT, &e);
        });
        build_under(profile, &host, &token, &SystemProbe::default(), &mods::NativeTarget::current(), emit)
    })
    .await
}

/// Stops a running build with every process it started; `false` when it had already ended.
#[tauri::command]
fn cancel_native_build(state: State<'_, AppState>, build_id: u64) -> Result<bool, String> {
    Ok(native_host(&state)?.builds.cancel_build(build_id))
}

/// The end of a build's log (at most 64 KiB), by build id or cache digest.
#[tauri::command]
async fn native_build_log(
    state: State<'_, AppState>,
    build_id: Option<u64>,
    digest: Option<String>,
) -> Result<String, String> {
    let host = native_host(&state)?;
    blocking(move || read_build_log(&host, build_id, digest)).await
}

/// The built libraries in the cache.
#[tauri::command]
async fn list_native_builds(state: State<'_, AppState>) -> Result<Vec<NativeBuildSummary>, String> {
    let host = native_host(&state)?;
    blocking(move || Ok(build_summaries(&host))).await
}

/// Removes one built library from the cache (refused while the game runs: it may have the library loaded).
#[tauri::command]
async fn remove_native_build(state: State<'_, AppState>, digest: String) -> Result<(), String> {
    if state.runner.gate().game_running() {
        return Err("quit the game before removing a built mod".into());
    }
    let host = native_host(&state)?;
    blocking(move || host.builds.cache().remove_digest(&digest).map(drop).map_err(|e| e.to_string())).await
}

#[tauri::command]
fn launch_game(app: AppHandle, state: State<'_, AppState>, profile_id: Option<String>) -> Result<GameState, String> {
    let cfg = cfg(&state);
    let id = profile_id.unwrap_or_else(|| cfg.active_profile.clone());
    // Nothing is collected for a crash report unless that consent is granted now.
    let ctx = consent_token(&app, ConsentKind::Crash).map(|_| report_context(&cfg, &id));
    let capture = ctx.is_some();
    let handle = app.clone();
    let while_playing = cfg.while_playing;
    // A just-updated engine is proven by this launch, or rolled back if it fails to start.
    let updated_engine =
        launch::find_binary(&cfg, launch::repo_root().as_deref()).is_some_and(|(_, source)| source == "updated");
    let started = std::time::Instant::now();
    let native = state.native.get().map(|n| n.builds.cache());
    let result = state.runner.launch(&app, &cfg, &id, capture, native, move |exit| {
        if updated_engine {
            on_updated_engine_exit(&handle, started.elapsed(), &exit);
        }
        if let Some(ctx) = ctx {
            on_engine_exit(&handle, &ctx, &exit);
        }
        if handle.state::<AppState>().quit_after_game.load(Ordering::SeqCst) {
            // The player closed the launcher while the game ran; the game's output has been read to the end.
            handle.exit(0);
        } else if while_playing != WhilePlaying::Keep {
            restore_window(&handle);
        }
    });
    if result.is_ok()
        && let Some(w) = app.get_webview_window("main")
    {
        let _ = match while_playing {
            WhilePlaying::Keep => Ok(()),
            WhilePlaying::Minimize => w.minimize(),
            WhilePlaying::Hide => w.hide(),
        };
    }
    result.map_err(|f| {
        if f.reportable {
            report_launcher_error(&app, &f.message);
        }
        f.message
    })
}

/// Sent when a just-updated engine failed to start and the previous version is active again.
const ENGINE_ROLLBACK_EVENT: &str = "avenue://engine-rollback";

/// The launcher side of [`updates::on_updated_engine_exit`]: the skip goes to `launcher.toml`, the rollback to the
/// log and the window.
struct LauncherHost<'a>(&'a AppHandle);

impl updates::UpdatedEngineHost for LauncherHost<'_> {
    fn remember_skipped_engine(&self, version: &str) -> Result<(), String> {
        let version = version.to_owned();
        update_prefs(&self.0.state::<AppState>(), move |u| u.skipped_engine_version = Some(version)).map(drop)
    }

    fn announce_rollback(&self, rb: &updates::Rollback, skip_error: Option<&str>) {
        let mut line = format!("Avenue {} failed to start: back to {} (the update is skipped)", rb.from, rb.to);
        if let Some(why) = skip_error {
            line.push_str(&format!("; the skip was not saved: {why}"));
        }
        launch::emit_launcher(self.0, logs::LogLevel::Error, line);
        if let Err(e) = self.0.emit(ENGINE_ROLLBACK_EVENT, rb) {
            launch::emit_launcher(self.0, logs::LogLevel::Warn, format!("the window missed the rollback: {e}"));
        }
    }
}

/// After a run of the engine an update installed: [`updates::on_updated_engine_exit`] on the engine folder.
fn on_updated_engine_exit(app: &AppHandle, ran_for: std::time::Duration, exit: &error_reports::EngineExit) {
    let Some(root) = updates::engine_root() else { return };
    let run = updates::EngineRun {
        ran_for,
        exit_code: exit.exit_code,
        signal: exit.signal,
        panicked: exit.panic.is_some(),
        stopped_by_user: exit.stopped_by_user,
    };
    updates::on_updated_engine_exit(&root, &run, &LauncherHost(app));
}

/// Brings the window back after the game, whether it was minimized or hidden.
fn restore_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AutoPreview {
    /// `None`: no monitor was found, so the size saved by the game is used.
    size: Option<(u32, u32)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchPreview {
    binary: Option<String>,
    args: Vec<String>,
    env: Vec<(String, String)>,
    /// Set when the resolution is Auto: the size it resolves to now.
    auto: Option<AutoPreview>,
}

/// What `launch_game` would run, for the command preview.
#[tauri::command]
fn preview_launch(
    app: AppHandle,
    state: State<'_, AppState>,
    profile_id: Option<String>,
) -> Result<LaunchPreview, String> {
    let cfg = cfg(&state);
    let id = profile_id.unwrap_or_else(|| cfg.active_profile.clone());
    let repo = launch::repo_root();
    let paths = Paths::resolve(&cfg)?;
    let auto_on = cfg.display.resolution_mode() == Resolution::Auto;
    let auto = auto_for(&app, &cfg);
    let (args, env) = launch::command_line(&cfg, &paths, &id, repo.as_deref())?;
    let binary = launch::find_binary(&cfg, repo.as_deref()).map(|(p, _)| p.display().to_string());
    Ok(LaunchPreview { binary, args, env, auto: auto_on.then_some(AutoPreview { size: auto }) })
}

// --- Error reports (`error_reports.rs` has the rules) ----------------------------------------------------------

/// A consent token for `kind`, only when both the launcher's own copy of the config and the file on disk, read
/// now, hold the same grant of that kind.
fn consent_token(app: &AppHandle, kind: ConsentKind) -> Option<GrantedConsent> {
    let held = kind.of(&app.state::<AppState>().config.lock().unwrap()).cloned();
    if error_reports::state_of(held.as_ref()) != ConsentState::Granted {
        return None;
    }
    let token = error_reports::granted_now(&LauncherConfig::path()?, kind)?;
    (held?.install_id == token.install_id()).then_some(token)
}

/// The engine version and the mods enabled for this launch. Read only while the crash consent is granted.
fn report_context(cfg: &LauncherConfig, profile_id: &str) -> error_reports::Context {
    let repo = launch::repo_root();
    let mods = (|| {
        let paths = Paths::resolve(cfg).ok()?;
        let profile = cfg.profile(profile_id)?;
        let list = mods::list(repo.as_deref(), &paths.mods_dir, &paths.settings_dir(profile), profile.mods_enabled);
        Some(
            list.mods
                .into_iter()
                .filter(|m| m.enabled)
                .map(|m| error_reports::ModRef { id: m.manifest.id, version: m.manifest.version })
                .collect(),
        )
    })()
    .unwrap_or_default();
    error_reports::Context { engine_version: engine_version(repo.as_deref()), mods }
}

fn on_engine_exit(app: &AppHandle, ctx: &error_reports::Context, exit: &error_reports::EngineExit) {
    let Some(token) = consent_token(app, ConsentKind::Crash) else { return };
    let Some(report) = error_reports::engine_report(&token, ctx, exit) else { return };
    let Some(store) = error_reports::store_path() else { return };
    if error_reports::enqueue(&store, &token, report).is_ok() {
        spawn_flush(app.clone());
    }
}

/// A real launcher failure (never a cancel or a setup problem the player can fix).
fn report_launcher_error(app: &AppHandle, message: &str) {
    let Some(token) = consent_token(app, ConsentKind::Launcher) else { return };
    let Some(store) = error_reports::store_path() else { return };
    let ctx =
        error_reports::Context { engine_version: engine_version(launch::repo_root().as_deref()), mods: Vec::new() };
    let Some(report) = error_reports::launcher_report(&token, &ctx, message) else { return };
    if error_reports::enqueue(&store, &token, report).is_ok() {
        spawn_flush(app.clone());
    }
}

static FLUSHING: AtomicBool = AtomicBool::new(false);

/// Sends the queue in the background (one run at a time; a running one picks up new reports).
fn spawn_flush(app: AppHandle) {
    if FLUSHING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        if let (Ok(base), Some(store)) = (registry::registry_url(), error_reports::store_path()) {
            let sent =
                error_reports::flush(&error_reports::HttpTransport, &base, &store, |k| consent_token(&app, k)).await;
            for entry in sent {
                let _ = app.emit(error_reports::SENT_EVENT, entry);
            }
        }
        FLUSHING.store(false, Ordering::SeqCst);
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConsentStatus {
    state: ConsentState,
    answered_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ErrorReportsStatus {
    crash: ConsentStatus,
    launcher: ConsentStatus,
    /// The notice this launcher shows; the window sends it back with a grant.
    notice_version: u32,
    /// The install id of the current grants (both share one).
    install_id: Option<String>,
    /// Unsent reports waiting for the next try.
    queued: usize,
    /// Sent so far, newest last.
    sent: Vec<error_reports::SentEntry>,
    /// Install ids whose reports the registry still has to delete (a "Delete my data" that could not reach it).
    pending_deletes: usize,
    /// What a report looks like, field for field.
    example: error_reports::Report,
    /// Where reports go.
    endpoint: String,
}

fn error_status(cfg: &LauncherConfig) -> ErrorReportsStatus {
    let status = |kind: ConsentKind| {
        let rec = kind.of(cfg);
        let state = error_reports::state_of(rec);
        ConsentStatus {
            state,
            answered_at: rec.filter(|_| state != ConsentState::Unanswered).map(|r| r.answered_at.clone()),
        }
    };
    let install_id = ConsentKind::ALL
        .iter()
        .filter_map(|k| k.of(cfg))
        .find(|r| error_reports::state_of(Some(r)) == ConsentState::Granted)
        .map(|r| r.install_id.clone());
    let store = error_reports::store_path().map(|p| error_reports::load_store(&p)).unwrap_or_default();
    let pending_deletes = store.keys.keys().filter(|k| Some(*k) != install_id.as_ref()).count();
    ErrorReportsStatus {
        crash: status(ConsentKind::Crash),
        launcher: status(ConsentKind::Launcher),
        notice_version: error_reports::NOTICE_VERSION,
        install_id,
        queued: store.queue.len(),
        sent: store.sent,
        pending_deletes,
        example: error_reports::example_report(),
        endpoint: registry::registry_url().map(|b| format!("{b}{}", error_reports::ENDPOINT)).unwrap_or_default(),
    }
}

#[tauri::command]
fn error_reports_status(state: State<'_, AppState>) -> ErrorReportsStatus {
    error_status(&cfg(&state))
}

/// The only way consent changes: `kind` is `crash`, `launcher` or `both` (the first-start dialog); `granted`
/// with the notice version the window showed, or not. Turning a kind off deletes its unsent reports first.
#[tauri::command]
fn set_error_reports_consent(
    state: State<'_, AppState>,
    kind: Option<String>,
    granted: bool,
    notice_version: u32,
) -> Result<ErrorReportsStatus, String> {
    let kinds: &[ConsentKind] = match kind.as_deref().unwrap_or("both") {
        "crash" => &[ConsentKind::Crash],
        "launcher" => &[ConsentKind::Launcher],
        "both" => &ConsentKind::ALL,
        other => return Err(format!("unknown kind of report {other:?}")),
    };
    let mut held = state.config.lock().unwrap();
    let mut next = held.clone();
    for &kind in kinds {
        let rec = if granted {
            error_reports::grant(kind, notice_version, kind.other().of(&next))?
        } else {
            if kind == ConsentKind::Crash {
                state.runner.forget_output();
            }
            match error_reports::store_path() {
                Some(p) => error_reports::revoke(&p, kind)?,
                None => error_reports::deny(),
            }
        };
        *kind.slot(&mut next) = Some(rec);
    }
    next.save()?;
    *held = next;
    Ok(error_status(&held))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteResult {
    outcome: error_reports::DeleteOutcome,
    status: ErrorReportsStatus,
}

/// "Delete my data": the local queue and history go, the registry is asked to delete this install's reports
/// (with each install id's secret), then every grant gets a new install id. The consents stay as they are.
#[tauri::command]
async fn delete_error_report_data(app: AppHandle) -> Result<DeleteResult, String> {
    let store = error_reports::store_path().ok_or("no data folder")?;
    error_reports::clear_queue(&store)?;
    // Let a flush that is sending one report now finish, so nothing lands on the registry after the delete.
    for _ in 0..100 {
        if !FLUSHING.load(Ordering::SeqCst) {
            break;
        }
        let _ =
            tauri::async_runtime::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_millis(100))).await;
    }
    let base = registry::registry_url()?;
    let outcome = error_reports::delete_my_data(&error_reports::HttpTransport, &base, &store).await;
    let state = app.state::<AppState>();
    let mut held = state.config.lock().unwrap();
    let mut next = held.clone();
    let id = error_reports::new_install_id();
    for kind in ConsentKind::ALL {
        if let Some(rec) = kind.of(&next).cloned() {
            *kind.slot(&mut next) = Some(error_reports::rotate(&rec, &id));
        }
    }
    state.runner.forget_output();
    next.save()?;
    *held = next;
    Ok(DeleteResult { outcome, status: error_status(&held) })
}

/// At start: send what an earlier run queued, for the kinds still allowed; drop the rest.
fn start_error_reports(app: &AppHandle) {
    let Some(store) = error_reports::store_path() else { return };
    let allowed: Vec<ConsentKind> = ConsentKind::ALL.into_iter().filter(|&k| consent_token(app, k).is_some()).collect();
    let _ = error_reports::retain_queue(&store, |r| allowed.contains(&r.kind.consent()));
    if !allowed.is_empty() {
        spawn_flush(app.clone());
    }
}

/// A panic in the launcher is queued (sent at the next start) only if the config on disk holds a launcher
/// grant now.
fn install_panic_reporter() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let Some(token) = LauncherConfig::path().and_then(|p| error_reports::granted_now(&p, ConsentKind::Launcher))
        else {
            return;
        };
        let Some(store) = error_reports::store_path() else { return };
        let ctx = error_reports::Context::default();
        let Some(report) = error_reports::launcher_report(&token, &ctx, &format!("launcher {info}")) else { return };
        let _ = error_reports::enqueue(&store, &token, report);
    }));
}

// --- Updates (`updates.rs`) -----------------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateSide {
    current: Option<String>,
    /// This build has the keys and the address to update this part; else updates are off.
    configured: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdatesInfo {
    engine: UpdateSide,
    launcher: UpdateSide,
}

/// What is installed and whether updates are set up, without going online.
#[tauri::command]
fn updates_info() -> UpdatesInfo {
    UpdatesInfo {
        engine: UpdateSide {
            current: engine_version(launch::repo_root().as_deref()),
            configured: updates::engine_source().is_ok(),
        },
        launcher: UpdateSide {
            current: Some(env!("CARGO_PKG_VERSION").into()),
            configured: updates::launcher_source().is_ok(),
        },
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateOffer {
    version: String,
    notes: String,
    /// Why the engine release needs the player's explicit yes (breaking changes, another mod API line, new
    /// capabilities); always empty for the launcher.
    breaking: Vec<updates::EngineBreak>,
    /// Set when this launcher cannot install the release ("Update the Launcher first").
    blocked: Option<String>,
}

/// A newer, signed engine for this machine, or `None` when up to date. Settings > Updates asks by hand, so a
/// skipped version is offered here too.
#[tauri::command]
async fn check_engine_update(state: State<'_, AppState>) -> Result<Option<UpdateOffer>, String> {
    let (url, key) = updates::engine_source()?;
    let manifest = updates::fetch_manifest(url).await?;
    let root = updates::engine_root().ok_or("no data folder")?;
    let current = updates::version_to_update_from(&root, mods::engine_build(launch::repo_root().as_deref()));
    let offer = updates::pick(&manifest, &updates::target(), current.as_deref(), key)?;
    let out = offer.as_ref().map(|o| {
        let gate = updates::engine_gate(&o.gate, updates::LAUNCHER_VERSION, mods::SERVED_API);
        UpdateOffer {
            version: o.version.clone(),
            notes: o.notes.clone(),
            breaking: gate.reasons,
            blocked: gate.blocked,
        }
    });
    *state.engine_offer.lock().unwrap() = offer;
    Ok(out)
}

/// Installs the engine offer of the last check. Refused while the game runs, asked of the process before the
/// download and again right before the swap; no launch starts during the swap.
async fn install_held_engine(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<auto_update::EngineInstalled, String> {
    let (_, key) = updates::engine_source()?;
    let offer = state.engine_offer.lock().unwrap().clone().ok_or("check for updates first")?;
    let root = updates::engine_root().ok_or("no data folder")?;
    let keep_two = cfg(state).updates.keep_two_engines;
    let emit = |p: auto_update::EngineInstallProgress| {
        let _ = app.emit(ENGINE_INSTALL_EVENT, p);
    };
    let done =
        auto_update::install_engine_offer_reporting(&root, &offer, key, keep_two, state.runner.gate(), emit).await?;
    *state.engine_offer.lock().unwrap() = None;
    Ok(done)
}

/// Downloads the engine the last check offered, checks it and makes it the active one; the version it replaces
/// stays as `Engine/previous` for a rollback.
/// Its progress arrives as `avenue://engine-install`, as the first install's does.
#[tauri::command]
async fn install_engine_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<auto_update::EngineInstalled, String> {
    install_held_engine(&app, &state).await
}

/// Where the first engine install is: [`auto_update::EngineInstallProgress`].
const ENGINE_INSTALL_EVENT: &str = "avenue://engine-install";

/// The first-run install, for a launcher with no engine: downloads the newest signed engine for this machine,
/// checks it and makes it the active one, sending its progress as `avenue://engine-install`. Ignores automatic
/// updates being off and a skipped version (nothing can be played without it); refused while the game runs.
#[tauri::command]
async fn install_engine(app: AppHandle, state: State<'_, AppState>) -> Result<auto_update::EngineInstalled, String> {
    // The engine shipped in the bundle first: no network.
    if let Some((resources, exe_dir)) = bundle_dirs(&app)
        && let Some(root) = updates::engine_root()
    {
        let _ = app.emit(ENGINE_INSTALL_EVENT, auto_update::EngineInstallProgress::Installing);
        let turn = state.runner.gate().begin_update(UpdateKind::Engine)?;
        let done = blocking(move || {
            let _turn = turn;
            bundled::install_engine(&resources, &exe_dir, &root)
        })
        .await;
        match done {
            Ok(Some(version)) => {
                return Ok(auto_update::EngineInstalled { version, removed: Vec::new(), notes: String::new() });
            }
            Ok(None) => {}
            // Without a way online the bundle's error is the one to show.
            Err(e) if updates::engine_source().is_err() => return Err(e),
            Err(e) => eprintln!("the bundled engine could not be installed, downloading it instead: {e}"),
        }
    }
    let (url, key) = updates::engine_source()?;
    let root = updates::engine_root().ok_or("no data folder")?;
    let manifest = updates::fetch_manifest(url).await?;
    let current = auto_update::first_install_current(&root);
    let offer = auto_update::first_install_offer(&manifest, &updates::target(), current.as_deref(), key)?;
    let keep_two = cfg(&state).updates.keep_two_engines;
    let emit = |p: auto_update::EngineInstallProgress| {
        let _ = app.emit(ENGINE_INSTALL_EVENT, p);
    };
    let done =
        auto_update::install_engine_offer_reporting(&root, &offer, key, keep_two, state.runner.gate(), emit).await?;
    *state.engine_offer.lock().unwrap() = None;
    Ok(done)
}

fn launcher_updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    let (url, key) = updates::launcher_source()?;
    let url = url.parse().map_err(|e| format!("{url}: {e}"))?;
    app.updater_builder().pubkey(key).endpoints(vec![url]).and_then(|b| b.build()).map_err(|e| e.to_string())
}

/// Installs the launcher update the last check found; it stays held for a retry when the install fails.
async fn install_held_launcher(state: &AppState) -> Result<String, String> {
    state.launcher_update.install(|u| async move { u.download_and_install(|_, _| {}, || {}).await }).await
}

/// A newer, signed launcher, or `None` when up to date.
#[tauri::command]
async fn check_launcher_update(app: AppHandle, state: State<'_, AppState>) -> Result<Option<UpdateOffer>, String> {
    let update = launcher_updater(&app)?.check().await.map_err(|e| e.to_string())?;
    // A version installed during this session (it runs from the next start) is not offered again.
    let update = state.launcher_update.offer(update);
    Ok(update.as_ref().map(|u| UpdateOffer {
        version: u.version.clone(),
        notes: u.body.clone().unwrap_or_default(),
        breaking: Vec::new(),
        blocked: None,
    }))
}

/// Downloads and installs the launcher the last check offered (the plugin checks its signature), then
/// restarts into it when `restart` is set (else it starts next time). Refused while the game runs, before anything
/// is downloaded: on Windows the installer ends the launcher, and a restart does too, which would cut the game's
/// output pipes and stop it. No launch starts while the update installs. A failed install keeps the update for
/// a retry.
#[tauri::command]
async fn install_launcher_update(app: AppHandle, state: State<'_, AppState>, restart: bool) -> Result<(), String> {
    let _turn = state.runner.gate().begin_update(UpdateKind::Launcher)?;
    install_held_launcher(&state).await?;
    if restart {
        app.restart();
    }
    Ok(())
}

// --- Automatic updates and the startup update dialog (`auto_update.rs`) ---------------------------------------

/// Changes the update preferences under the config lock and saves them.
fn update_prefs(state: &State<'_, AppState>, f: impl FnOnce(&mut config::Updates)) -> Result<config::Updates, String> {
    let mut held = state.config.lock().unwrap();
    let mut next = held.clone();
    f(&mut next.updates);
    next.normalize();
    next.save()?;
    *held = next;
    Ok(held.updates.clone())
}

#[tauri::command]
fn get_update_preferences(state: State<'_, AppState>) -> config::Updates {
    cfg(&state).updates
}

#[tauri::command]
fn set_update_preferences(state: State<'_, AppState>, prefs: config::Updates) -> Result<config::Updates, String> {
    update_prefs(&state, move |u| *u = prefs)
}

/// Pins (or unpins) a mod's version: a pinned mod never updates on its own and is not offered at start.
#[tauri::command]
fn toggle_pin_mod(state: State<'_, AppState>, id: String, pinned: Option<bool>) -> Result<config::Updates, String> {
    if !mods::valid_id(&id) {
        return Err(format!("invalid mod id {id:?}"));
    }
    update_prefs(&state, move |u| {
        let pin = pinned.unwrap_or(!u.pinned_mods.contains(&id));
        if pin {
            u.pinned_mods.insert(id);
        } else {
            u.pinned_mods.remove(&id);
        }
    })
}

/// The inputs of the startup check for this launcher: the build's registry and engine source, the folders of
/// every profile with mods (the active one first).
fn check_inputs(cfg: &LauncherConfig, game_running: bool) -> auto_update::CheckInputs {
    let repo = launch::repo_root();
    let paths = Paths::resolve(cfg).ok();
    let mut settings_dirs = Vec::new();
    if let Some(p) = &paths {
        let active = std::iter::once(cfg.active());
        for profile in active.chain(cfg.profiles.iter()).filter(|p| p.mods_enabled) {
            let dir = p.settings_dir(profile);
            if !settings_dirs.contains(&dir) {
                settings_dirs.push(dir);
            }
        }
    }
    let engine_missing = launch::find_binary(cfg, repo.as_deref()).is_none();
    auto_update::CheckInputs {
        prefs: cfg.updates.clone(),
        registry_base: paths.as_ref().and_then(|_| registry::registry_url().ok()),
        engine_source: updates::engine_source().ok().map(|(u, k)| (u.to_owned(), k.to_owned())),
        engine_root: updates::engine_root(),
        current_engine: engine_version(repo.as_deref()),
        mods_dir: paths.as_ref().map(|p| p.mods_dir.clone()).unwrap_or_default(),
        settings_dirs,
        revocation_dir: paths.as_ref().map(|p| p.engine_settings_dir.clone()),
        repo,
        game_running,
        launcher_version: updates::LAUNCHER_VERSION.to_owned(),
        engine_missing,
        defer_engine_install: true,
    }
}

/// The startup check: engine, launcher and mods. Installs what the player allowed to install on its own (and is
/// safe to), and returns what waits for the startup dialog.
#[tauri::command]
async fn check_all_updates(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<auto_update::StartupUpdateSummary, String> {
    let cfg = cfg(&state);
    let running = state.runner.gate().game_running();
    let (mut summary, check) = auto_update::check_all(&check_inputs(&cfg, running), state.runner.gate()).await;
    *state.engine_offer.lock().unwrap() = check.engine_offer;

    // The launcher (tauri-plugin-updater checks the minisign signature).
    if let Ok(updater) = launcher_updater(&app) {
        // A version installed during this session (it runs from the next start) is not offered again.
        match updater.check().await.map(|u| u.filter(|u| !state.launcher_update.already_installed(&u.version))) {
            Ok(Some(update)) => {
                let skipped =
                    cfg.updates.skipped_launcher_version.as_deref().is_some_and(|v| {
                        semver::Version::parse(v).ok() == semver::Version::parse(&update.version).ok()
                    });
                let info = auto_update::LauncherUpdateInfo {
                    version: update.version.clone(),
                    current_version: update.current_version.clone(),
                    notes: update.body.clone().unwrap_or_default(),
                };
                if skipped {
                    // The player chose to skip this version: not offered at start (Settings still offers it).
                } else if cfg.updates.auto_update_launcher
                    && let Ok(_turn) = state.runner.gate().begin_update(UpdateKind::Launcher)
                {
                    // Takes effect at the next start (on Windows the installer restarts the launcher). Only while
                    // the game is not running, as asked of its process now; else it is offered. Held first, so a
                    // failed install stays offered for a retry.
                    state.launcher_update.offer(Some(update));
                    match install_held_launcher(&state).await {
                        Ok(version) => summary.auto_applied_launcher = Some(version),
                        Err(error) => {
                            summary.failures.push(auto_update::UpdateFailure {
                                part: "launcher".into(),
                                id: None,
                                error,
                            });
                            summary.launcher_offer = Some(info);
                        }
                    }
                } else {
                    summary.launcher_offer = Some(info);
                    state.launcher_update.offer(Some(update));
                }
            }
            Ok(None) => {}
            Err(e) => summary.failures.push(auto_update::UpdateFailure {
                part: "launcher".into(),
                id: None,
                error: e.to_string(),
            }),
        }
    }
    summary.update_should_show_modal();
    *state.last_check.lock().unwrap() = Some(LastCheck { summary: summary.clone(), revoked: check.revoked });
    Ok(summary)
}

/// What the startup dialog's "Update now" chose: the engine, the launcher, and mod ids.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateSelection {
    #[serde(default)]
    engine: bool,
    #[serde(default)]
    launcher: bool,
    #[serde(default)]
    mods: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppliedUpdates {
    engine: Option<auto_update::EngineInstalled>,
    /// The launcher version installed; it starts at the next start.
    launcher: Option<String>,
    mods: Vec<auto_update::AppliedMod>,
    failures: Vec<auto_update::UpdateFailure>,
    /// The Mods page after the mod updates.
    list: Option<ModList>,
}

/// Applies the updates the player approved in the startup dialog. Only what the last check offered can be
/// applied, with the versions and digests it found (never values from the window). Nothing is updated while the
/// game runs.
#[tauri::command]
async fn apply_selected_updates(
    app: AppHandle,
    state: State<'_, AppState>,
    selection: UpdateSelection,
) -> Result<AppliedUpdates, String> {
    if state.runner.state().running {
        return Err("quit the game before updating".into());
    }
    let cfg = cfg(&state);
    let native = natives(&state);
    let mut out = AppliedUpdates { engine: None, launcher: None, mods: Vec::new(), failures: Vec::new(), list: None };
    let failure = |part: &str, id: Option<&str>, error: String| auto_update::UpdateFailure {
        part: part.into(),
        id: id.map(str::to_owned),
        error,
    };

    if !selection.mods.is_empty() {
        let (chosen, revoked) = {
            let last = state.last_check.lock().unwrap();
            let Some(last) = last.as_ref() else { return Err("check for updates first".into()) };
            let mut chosen = Vec::new();
            for id in &selection.mods {
                match last.summary.mod_plan.offered(id) {
                    Some(u) => chosen.push(u.clone()),
                    None => out.failures.push(failure("mod", Some(id), "no update of this mod was offered".into())),
                }
            }
            (chosen, last.revoked.clone())
        };
        let inputs = check_inputs(&cfg, false);
        let base = inputs.registry_base.clone().ok_or("the registry is not reachable from this build")?;
        // Asked of the game's process, and held for the whole apply: no launch starts while packages change.
        let _claim = state.runner.gate().begin_mod_install()?;
        let primary = inputs.settings_dirs.first().cloned().unwrap_or_else(|| inputs.mods_dir.clone());
        let installed = auto_update::installed_mods(inputs.repo.as_deref(), &inputs.mods_dir, &primary);
        let report = auto_update::apply_mod_updates(
            &base,
            &chosen,
            &installed,
            &inputs.mods_dir,
            &inputs.settings_dirs,
            &revoked,
            auto_update::ApplyMode::Confirmed,
        )
        .await;
        if let Some(last) = state.last_check.lock().unwrap().as_mut() {
            let plan = &mut last.summary.mod_plan;
            for a in &report.applied {
                plan.auto_eligible.retain(|u| u.id != a.id);
                plan.needs_confirmation.retain(|u| u.id != a.id);
            }
        }
        out.mods = report.applied;
        out.failures.extend(report.failed);
        out.list = current_list(&cfg, None, native.as_ref()).ok().map(|(l, _)| l);
    }

    if selection.engine {
        let gate = state
            .engine_offer
            .lock()
            .unwrap()
            .as_ref()
            .map(|o| updates::launcher_requirement(&o.gate, updates::LAUNCHER_VERSION));
        match gate {
            None => out.failures.push(failure("engine", None, "check for updates first".into())),
            Some(Some(blocked)) => out.failures.push(failure("engine", None, blocked)),
            Some(None) => match install_held_engine(&app, &state).await {
                Ok(done) => out.engine = Some(done),
                Err(e) => out.failures.push(failure("engine", None, e)),
            },
        }
    }

    if selection.launcher {
        // Asked of the game's process again: it may have started while the mods and the engine updated.
        match state.runner.gate().begin_update(UpdateKind::Launcher) {
            Err(e) => out.failures.push(failure("launcher", None, e)),
            Ok(_turn) => match install_held_launcher(&state).await {
                Ok(version) => out.launcher = Some(version),
                Err(e) => out.failures.push(failure("launcher", None, e)),
            },
        }
    }
    Ok(out)
}

/// "Skip this version": `kind` is `engine`, `launcher` or `mod` (with the mod's `id`). The startup check does not
/// offer that version again; a newer one is offered as usual.
#[tauri::command]
fn skip_update_version(
    state: State<'_, AppState>,
    kind: String,
    version: String,
    id: Option<String>,
) -> Result<config::Updates, String> {
    let version =
        semver::Version::parse(version.trim()).map_err(|_| format!("{version:?} is not a version"))?.to_string();
    match kind.as_str() {
        "engine" => update_prefs(&state, move |u| u.skipped_engine_version = Some(version)),
        "launcher" => update_prefs(&state, move |u| u.skipped_launcher_version = Some(version)),
        "mod" => {
            let id = id.filter(|i| mods::valid_id(i)).ok_or("a mod id is needed")?;
            update_prefs(&state, move |u| {
                u.skipped_mod_versions.insert(id, version);
            })
        }
        other => Err(format!("unknown kind of update {other:?}")),
    }
}

/// The installed engines: active, previous, whether a rollback is possible.
#[tauri::command]
fn engine_status() -> updates::EngineStatus {
    updates::engine_root().as_deref().map(updates::engine_status).unwrap_or_default()
}

/// Makes the previous engine version active again; the version left is skipped by the next startup checks.
#[tauri::command]
fn rollback_engine_version(state: State<'_, AppState>) -> Result<updates::EngineStatus, String> {
    let _turn = state.runner.gate().begin_update(UpdateKind::Engine).map_err(|e| {
        if state.runner.gate().game_running() { "Close the game before rolling the engine back".into() } else { e }
    })?;
    let root = updates::engine_root().ok_or("no data folder")?;
    let rb = updates::rollback_engine(&root)?;
    update_prefs(&state, |u| u.skipped_engine_version = Some(rb.from.clone()))?;
    if cfg(&state).updates.keep_two_engines {
        updates::prune_inactive(&root);
    }
    Ok(updates::engine_status(&root))
}

#[tauri::command]
fn stop_game(state: State<'_, AppState>) -> Result<(), String> {
    state.runner.stop()
}

#[tauri::command]
fn game_state(state: State<'_, AppState>) -> GameState {
    state.runner.state()
}

/// `mods`, `plugins`, `settings`, `regions`, `gamedata`, `config` or `engine`.
#[tauri::command]
fn open_folder(state: State<'_, AppState>, kind: String) -> Result<(), String> {
    let cfg = cfg(&state);
    let (paths, settings, _) = active_settings(&cfg)?;
    let (path, create) = match kind.as_str() {
        "mods" => (paths.mods_dir, true),
        "settings" => (settings, true),
        // The classic DBPF plugins (`.dat`, `.dll`, `.sc4*`) of the profile's documents folder.
        "plugins" => (config::plugins_dir(cfg.real_user_dir).ok_or("no documents folder")?, true),
        "regions" => (config::regions_dir(cfg.real_user_dir).ok_or("no documents folder")?, false),
        "gamedata" => (launch::game_data(&cfg).ok_or("no game data folder found")?, false),
        "config" => {
            (LauncherConfig::path().and_then(|p| p.parent().map(Path::to_path_buf)).ok_or("no config folder")?, true)
        }
        "engine" => {
            let repo = launch::repo_root();
            let (bin, _) = launch::find_binary(&cfg, repo.as_deref()).ok_or("no engine binary found")?;
            (bin.parent().ok_or("no folder")?.to_path_buf(), false)
        }
        other => return Err(format!("unknown folder {other:?}")),
    };
    launch::open_path(&path, create)
}

/// Opens a registry page (a mod or its creator) in the default browser; `http(s)` only.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    launch::open_url(&url)
}

/// At start: the cached revocation list is enforced at once (offline too), then refreshed from the registry and
/// enforced again. Both run off the main thread (checking packages hashes them, which held the window back); the
/// cached list is enforced under a mod-install claim, so no launch starts before it is done.
fn start_revocations(app: &AppHandle) {
    let state = app.state::<AppState>();
    let cfg = cfg(&state);
    let Ok(paths) = Paths::resolve(&cfg) else { return };
    let claim = state.runner.gate().begin_mod_install().ok();
    let base = registry::registry_url().ok();
    let enforce = |cfg: LauncherConfig, list: Vec<revocation::Revoked>| {
        tauri::async_runtime::spawn_blocking(move || {
            for q in enforce_active(&cfg, &list) {
                eprintln!("{} {}: quarantined ({})", q.mod_id, q.version, q.reason);
            }
        })
    };
    tauri::async_runtime::spawn(async move {
        let cached = revocation::load_cached(&paths.engine_settings_dir);
        let _ = enforce(cfg.clone(), cached).await;
        drop(claim);
        let Some(base) = base else { return };
        let list = revocation::refresh(&base, &paths.engine_settings_dir).await;
        let _ = enforce(cfg, list).await;
    });
}

/// The bundle's resource folder and the launcher program's own folder (where the engine sidecar is).
fn bundle_dirs(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    let resources = app.path().resource_dir().ok()?;
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    Some((resources, exe_dir))
}

/// Installs what the bundle carries (`bundled.rs`): the engine into `Engine/`, then the official mods once.
fn install_bundled(app: &AppHandle, data_dir: Option<&Path>) {
    let Some((resources, exe_dir)) = bundle_dirs(app) else { return };
    let state = app.state::<AppState>();
    if let Some(root) = updates::engine_root() {
        match state.runner.gate().begin_update(UpdateKind::Engine) {
            Ok(_turn) => match bundled::install_engine(&resources, &exe_dir, &root) {
                Ok(Some(v)) => eprintln!("installed the bundled engine {v}"),
                Ok(None) => {}
                Err(e) => eprintln!("the bundled engine could not be installed: {e}"),
            },
            Err(e) => eprintln!("the bundled engine waits: {e}"),
        }
    }
    let cfg = cfg(&state);
    let (Ok(paths), Some(dir)) = (Paths::resolve(&cfg), data_dir) else { return };
    let Ok(_claim) = state.runner.gate().begin_mod_install() else { return };
    let repo = launch::repo_root();
    let out = bundled::install_mods(&resources, &cfg, &paths, repo.as_deref(), &dir.join(bundled::INSTALLED_RECORD));
    for m in &out.installed {
        eprintln!("installed the bundled mod {m}");
    }
    for f in &out.failed {
        eprintln!("a bundled mod could not be installed: {f}");
    }
}

/// The launcher's data folder (where `launcher.json` lives): the single-instance lock and the hand-overs.
fn data_dir() -> Option<PathBuf> {
    LauncherConfig::path()?.parent().map(Path::to_path_buf)
}

/// How often the first launcher looks for a second launcher's hand-over.
const HANDOVER_POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// Picks up what second launchers handed over (`instance::hand_over`): the window comes back, and an install link
/// among the arguments waits in `take_pending_install_link` as if this launcher had been started with it.
fn watch_handovers(app: AppHandle, dir: PathBuf) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(HANDOVER_POLL);
            for args in instance::take_handovers(&dir) {
                let state = app.state::<AppState>();
                state.quit_after_game.store(false, Ordering::SeqCst);
                let link = deep_link::from_urls(args);
                let has_link = link.is_some();
                if has_link {
                    *state.pending_link.lock().unwrap() = link;
                }
                restore_window(&app);
                if has_link {
                    let _ = app.emit(deep_link::INSTALL_LINK_EVENT, ());
                }
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    install_panic_reporter();
    // One launcher at a time: a second one hands its arguments (an install link) to the first and exits. Without
    // a data folder, or when the lock cannot be taken at all, the launcher runs unguarded as before.
    let data_dir = data_dir();
    let _instance = match data_dir.as_deref().map(instance::claim) {
        Some(Ok(instance::Instance::Second)) => {
            let args: Vec<String> = std::env::args().skip(1).collect();
            if let Some(Err(e)) = data_dir.as_deref().map(|dir| instance::hand_over(dir, &args)) {
                eprintln!("Avenue Launcher is already running, and the link could not be handed to it: {e}");
            }
            return;
        }
        Some(Ok(instance::Instance::First(lock))) => Some(lock),
        Some(Err(e)) => {
            eprintln!("the single-instance lock could not be taken: {e}");
            None
        }
        None => None,
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        // The public key is compiled in; without an update endpoint (`AVENUE_LAUNCHER_UPDATE_URL` unset at build
        // time) no update is checked or installed (`updates::launcher_source`).
        .plugin(tauri_plugin_updater::Builder::new().pubkey(updates::updater_pubkey()).build())
        .manage(AppState {
            config: Mutex::new(LauncherConfig::load()),
            runner: Runner::default(),
            engine_offer: Mutex::new(None),
            pending_link: Mutex::new(deep_link::from_args(std::env::args())),
            launcher_update: held::HeldLauncherUpdate::default(),
            staged: Mutex::default(),
            last_check: Mutex::new(None),
            verified: Mutex::default(),
            quit_after_game: AtomicBool::new(false),
            native: OnceLock::new(),
            installing_toolchain: AtomicBool::new(false),
        })
        .setup(move |app| {
            // Before the window asks anything: the engine and the official mods shipped in the bundle, so a fresh
            // install plays offline. A failure here is not fatal: the window offers the engine install again.
            install_bundled(app.handle(), data_dir.as_deref());
            if let Some(dir) = data_dir.as_deref() {
                match NativeHost::open(dir, KeyRing::baked()) {
                    Ok(host) => {
                        let _ = app.state::<AppState>().native.set(host);
                    }
                    Err(e) => eprintln!("native mods cannot be built: {}: {e}", dir.join(NATIVE_DIR).display()),
                }
            }
            start_error_reports(app.handle());
            start_revocations(app.handle());
            if let Some(dir) = data_dir.clone() {
                watch_handovers(app.handle().clone(), dir);
            }
            #[cfg(windows)]
            std::thread::spawn(deep_link::register_this_program);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                if launch::close_action(state.runner.gate().game_running()) == launch::CloseAction::HideUntilGameExits {
                    api.prevent_close();
                    state.quit_after_game.store(true, Ordering::SeqCst);
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            detect_environment,
            list_mods,
            set_mod_enabled,
            set_legacy_plugin_enabled,
            reveal_legacy_plugin,
            save_mod_settings,
            reset_mod_settings,
            install_mod,
            get_launcher_config,
            save_launcher_config,
            launch_game,
            preview_launch,
            stop_game,
            game_state,
            open_folder,
            open_url,
            fetch_registry_mods,
            fetch_registry_mod_detail,
            inspect_registry_mod,
            inspect_local_mod,
            download_registry_mod,
            take_pending_install_link,
            resolve_install_link,
            error_reports_status,
            set_error_reports_consent,
            delete_error_report_data,
            updates_info,
            check_engine_update,
            install_engine_update,
            install_engine,
            check_launcher_update,
            install_launcher_update,
            get_update_preferences,
            set_update_preferences,
            toggle_pin_mod,
            check_all_updates,
            apply_selected_updates,
            skip_update_version,
            engine_status,
            rollback_engine_version,
            native_toolchain_status,
            install_managed_toolchain,
            inspect_native_source,
            start_native_build,
            cancel_native_build,
            native_build_log,
            list_native_builds,
            remove_native_build,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Avenue Launcher")
        .run(on_run_event);
}

fn on_run_event(app: &AppHandle, event: tauri::RunEvent) {
    match event {
        // Quit asked by the system (Cmd+Q, the last window gone) while the game runs: the launcher hides and keeps
        // reading the game's output until it exits. An exit the launcher asks for itself carries a code.
        tauri::RunEvent::ExitRequested { api, code: None, .. } => {
            let state = app.state::<AppState>();
            if launch::close_action(state.runner.gate().game_running()) == launch::CloseAction::HideUntilGameExits {
                api.prevent_exit();
                state.quit_after_game.store(true, Ordering::SeqCst);
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
        }
        // The Dock icon: the hidden window comes back, and the launcher no longer quits with the game.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => {
            app.state::<AppState>().quit_after_game.store(false, Ordering::SeqCst);
            restore_window(app);
        }
        // `avenue://` links: macOS hands them to the app (running or just started) instead of its arguments.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } => {
            let urls = urls.iter().map(|u| u.as_str().to_owned());
            if let Some(link) = deep_link::from_urls(urls) {
                *app.state::<AppState>().pending_link.lock().unwrap() = Some(link);
                app.state::<AppState>().quit_after_game.store(false, Ordering::SeqCst);
                restore_window(app);
                let _ = app.emit(deep_link::INSTALL_LINK_EVENT, ());
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod command_thread_tests {
    /// Behaviour: the Mods page's commands that read and write files or hash packages are `async` and do their work
    /// on a blocking thread (`blocking`).
    /// Why: as plain commands they ran on the window's main thread, so listing many packages or installing a large
    /// one froze the whole window until it was done.
    #[test]
    fn the_mod_commands_work_off_the_main_thread() {
        let src = include_str!("lib.rs");
        let commands = [
            "list_mods",
            "set_mod_enabled",
            "save_mod_settings",
            "reset_mod_settings",
            "install_mod",
            "set_legacy_plugin_enabled",
        ];
        for name in commands {
            let at = src.find(&format!("async fn {name}(")).unwrap_or_else(|| panic!("{name} is not async"));
            let body = &src[at..];
            let body = &body[..body.find("\n}\n").expect("the command's end")];
            assert!(body.contains("blocking(move ||"), "{name} works on the async runtime's own thread");
        }
    }
}

#[cfg(test)]
mod native_command_tests {
    use super::*;
    use crate::native_build::cache::{BuildKey, BuildRecord};
    use crate::native_build::verify::{SourceListing, Trust, key_id, source_message};
    use crate::native_build::{BuildEvent, FailReason, Progress};
    use ed25519_dalek::{Signer, SigningKey};
    use std::io::Write;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    fn sha256(bytes: &[u8]) -> String {
        registry::sha256_hex(bytes)
    }

    fn tar(entries: &[(&str, Option<&[u8]>)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_mtime(0);
            match data {
                Some(bytes) => {
                    header.set_entry_type(tar::EntryType::Regular);
                    header.set_mode(0o644);
                    header.set_size(bytes.len() as u64);
                    builder.append_data(&mut header, name, *bytes).unwrap();
                }
                None => {
                    header.set_entry_type(tar::EntryType::Directory);
                    header.set_mode(0o755);
                    header.set_size(0);
                    builder.append_data(&mut header, name, &[][..]).unwrap();
                }
            }
        }
        builder.into_inner().unwrap()
    }

    /// A signed source package of a tiny `hello_native` crate, as the registry publishes it, and the key ring
    /// that trusts its (test) signing key.
    fn signed_source() -> (Vec<u8>, SourceListing, KeyRing) {
        let src = tar(&[
            ("Cargo.toml", Some(b"[package]\nname = \"hello_native\"\nversion = \"0.1.0\"\n")),
            ("src/", None),
            ("src/lib.rs", Some(b"pub fn f() {}\n")),
        ]);
        let tree = sha256(&src);
        let manifest = format!(
            "format = 1\nid = \"hello_native\"\nversion = \"0.1.0\"\ncommit = \"{COMMIT}\"\nrepo_path = \"\"\n\
             tree_sha256 = \"{tree}\"\nlock_sha256 = \"{}\"\nabi = 1\npackage = \"hello_native\"\n\
             lib = \"hello_native\"\ntoolchain_min = \"1.85.0\"\n",
            "00".repeat(32)
        );
        let mod_toml = b"id = \"hello_native\"\nname = \"Hello\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"source\"\n";
        let outer = tar(&[
            ("avenue-source.toml", Some(manifest.as_bytes())),
            ("mod.toml", Some(mod_toml)),
            ("src.tar", Some(&src)),
            ("deps/", None),
        ]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&outer).unwrap();
        let bytes = gz.finish().unwrap();
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let public = key.verifying_key().to_bytes();
        let mut listing = SourceListing {
            id: "hello_native".into(),
            version: "0.1.0".into(),
            url: "https://mods.example/s".into(),
            sha256: sha256(&bytes),
            size: bytes.len() as u64,
            signature: String::new(),
            signing_key_id: key_id(&public),
            commit: COMMIT.into(),
            repo_url: "https://example.com/hello".into(),
            repo_path: String::new(),
            tree_sha256: tree,
            abi: 1,
            toolchain_min: "1.85.0".into(),
            trust: Trust::Reviewed,
            dependencies: 3,
            build_scripts: 1,
            proc_macros: 0,
        };
        listing.signature = hex::encode(key.sign(&source_message(&listing).unwrap()).to_bytes());
        let keys = KeyRing::parse(&format!("{}:{}", key_id(&public), hex::encode(public))).unwrap();
        (bytes, listing, keys)
    }

    fn target() -> mods::NativeTarget {
        mods::NativeTarget { api_line: "1.0".into(), abi: 1, target: "aarch64-apple-darwin".into() }
    }

    struct Host {
        dir: PathBuf,
        host: NativeHost,
    }

    impl Host {
        fn new(keys: KeyRing) -> Host {
            let dir = std::env::temp_dir().join(format!("avenue-native-cmd-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).unwrap();
            let host = NativeHost::open(&dir, keys).unwrap();
            Host { dir, host }
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Every event a build sends, in order.
    fn sink() -> (native_build::job::Emit, Arc<Mutex<Vec<BuildEvent>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let into = seen.clone();
        (Arc::new(move |e| into.lock().unwrap().push(e)), seen)
    }

    /// Behaviour: inspecting a native source checks its signature and unpacks it (nothing is built) and answers
    /// with what the consent shows: the source digest, trust, commit, repository, dependency and build-script
    /// counts, size and whether a build is cached, with the exact keys `NativeSourceInspection` has; its token
    /// then starts one build of that exact source, and a second start with it starts nothing.
    /// Why: the window's consent is about this source; the shape is `src/types.ts`'s, so a renamed field would
    /// be an empty line in the consent dialog.
    #[test]
    fn an_inspected_source_is_checked_and_its_token_starts_one_build() {
        let (bytes, listing, keys) = signed_source();
        let h = Host::new(keys);
        let shown = inspect_source(&h.host, listing.clone(), &bytes, &target()).unwrap();
        assert_eq!(shown.sha256, listing.sha256);
        assert_eq!((shown.trust, shown.commit.as_str(), shown.cached), (Trust::Reviewed, COMMIT, false));
        assert_eq!(
            (shown.dependencies, shown.build_scripts, shown.proc_macros, shown.size),
            (3, 1, 0, bytes.len() as u64)
        );
        let json = serde_json::to_value(&shown).unwrap();
        let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "build_scripts",
                "cached",
                "commit",
                "dependencies",
                "proc_macros",
                "repo_url",
                "sha256",
                "size",
                "token",
                "trust"
            ]
        );
        assert_eq!(json["trust"], "reviewed");
        assert_eq!(
            std::fs::read_dir(h.host.builds.cache().staging_dir()).unwrap().count(),
            0,
            "unpacked, then dropped"
        );

        // No compiler here: the build fails as a toolchain problem, after the signature check, and says so.
        let (emit, seen) = sink();
        let err = start_source_build(&h.host, &shown.token, None, &target(), emit).unwrap_err();
        assert!(err.contains("Rust compiler"), "{err}");
        let phases: Vec<Progress> = seen.lock().unwrap().iter().map(|e| e.progress.clone()).collect();
        assert_eq!(phases[0], Progress::Verifying);
        assert!(matches!(phases.last(), Some(Progress::Failed { reason: FailReason::Toolchain, .. })), "{phases:?}");
        assert!(seen.lock().unwrap().iter().all(|e| e.mod_id == "hello_native" && e.version == "0.1.0"));

        let (emit, seen) = sink();
        let err = start_source_build(&h.host, &shown.token, None, &target(), emit).unwrap_err();
        assert!(err.contains("not inspected"), "a token starts one build: {err}");
        assert!(seen.lock().unwrap().is_empty());
    }

    /// Behaviour: with a build of this source for this game already cached, the inspection says so and the
    /// token's build answers at once as cached, without a compiler.
    /// Why: the dialog skips the compiler step for a cached build; asking for Rust there would be a lie.
    #[test]
    fn a_cached_build_is_reported_and_reused_without_a_compiler() {
        let (bytes, listing, keys) = signed_source();
        let h = Host::new(keys);
        let t = target();
        let key = BuildKey {
            source_sha256: listing.sha256.clone(),
            api_line: t.api_line.clone(),
            abi: t.abi,
            target: t.target.clone(),
        };
        let cache = h.host.builds.cache();
        let staging = cache.stage().unwrap();
        let lib = staging.dir().join("libhello_native.dylib");
        std::fs::write(&lib, b"lib").unwrap();
        let record = BuildRecord {
            format: 1,
            key: key.clone(),
            mod_id: "hello_native".into(),
            version: "0.1.0".into(),
            toolchain: "rustc 1.99.1".into(),
            built_at: 1,
            library: "libhello_native.dylib".into(),
            library_sha256: sha256(b"lib"),
            last_used: 1,
        };
        cache.promote(staging, &key, record, &lib).unwrap();

        let shown = inspect_source(&h.host, listing, &bytes, &t).unwrap();
        assert!(shown.cached);
        let (emit, seen) = sink();
        let ticket = start_source_build(&h.host, &shown.token, None, &t, emit).unwrap();
        assert!(ticket.cached);
        assert!(matches!(seen.lock().unwrap().last().map(|e| &e.progress), Some(Progress::Done { cached: true, .. })));

        let listed = build_summaries(&h.host);
        assert_eq!(listed.len(), 1);
        let json = serde_json::to_value(&listed[0]).unwrap();
        let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["api_line", "built_at", "digest", "mod_id", "target", "toolchain", "version"]);
        assert_eq!(json["digest"], key.digest());
    }

    /// Behaviour: a source whose bytes or signature do not match, or that no trusted key signed, is refused at
    /// inspection: no token, nothing staged, the package file removed; so is a source for another native ABI.
    /// Why: nothing may reach the consent question, let alone the compiler, unless the registry's key signed
    /// exactly those bytes.
    #[test]
    fn a_source_that_does_not_match_its_signature_gets_no_token() {
        let (bytes, listing, keys) = signed_source();
        let h = Host::new(keys.clone());
        let mut tampered = bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        let err = inspect_source(&h.host, listing.clone(), &tampered, &target()).unwrap_err();
        assert!(err.contains("signature") || err.contains("SHA-256"), "{err}");

        let mut forged = listing.clone();
        forged.commit = "f".repeat(40);
        let err = inspect_source(&h.host, forged, &bytes, &target()).unwrap_err();
        assert!(err.contains("signature"), "{err}");

        let untrusted = Host::new(KeyRing::empty());
        assert!(inspect_source(&untrusted.host, listing.clone(), &bytes, &target()).is_err(), "no key, no build");

        let other_abi = mods::NativeTarget { abi: 2, ..target() };
        let err = inspect_source(&h.host, listing, &bytes, &other_abi).unwrap_err();
        assert!(err.contains("ABI"), "{err}");

        assert!(h.host.sources.lock().unwrap().is_empty(), "no token was handed out");
        let kept = std::fs::read_dir(h.host.builds.cache().sources_dir()).map(|d| d.count()).unwrap_or(0);
        assert_eq!(kept, 0, "a refused package is not kept");
    }

    /// Behaviour: the log of a build is read by its id or its cache digest; asking for neither, an unknown build
    /// or a malformed digest is an error, and a build without a log (a cached one) is an empty log.
    /// Why: "Show the full log" must not fail on a cached build, and must never read a path the window made up.
    #[test]
    fn the_build_log_is_read_by_id_or_digest() {
        let h = Host::new(KeyRing::empty());
        assert!(read_build_log(&h.host, None, None).unwrap_err().contains("which build"));
        assert!(read_build_log(&h.host, Some(99), None).is_err());
        assert!(read_build_log(&h.host, None, Some("../../etc/passwd".into())).is_err());
        assert_eq!(read_build_log(&h.host, None, Some("ab".repeat(32))), Ok(String::new()));
    }

    /// Counts every question detection asks of the system; it has no compiler, no home and no linker.
    #[derive(Default)]
    struct CountingProbe(std::sync::atomic::AtomicU32);

    impl CountingProbe {
        fn asked(&self) -> u32 {
            self.0.load(Ordering::SeqCst)
        }
        fn ask(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Probe for CountingProbe {
        fn run(
            &self,
            _program: &Path,
            _args: &[&str],
            _env: &[(std::ffi::OsString, std::ffi::OsString)],
        ) -> std::io::Result<std::process::Output> {
            self.ask();
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no such program"))
        }
        fn home_dir(&self) -> Option<PathBuf> {
            self.ask();
            None
        }
        fn find_on_path(&self, _name: &str) -> Option<PathBuf> {
            self.ask();
            None
        }
        fn linker(&self, _host: &str) -> native_build::toolchain::LinkerStatus {
            self.ask();
            native_build::toolchain::LinkerStatus::MissingCc
        }
    }

    /// Behaviour: under WASM-only, asking for the compiler's status or starting the build of an inspected source
    /// is refused with a message naming WASM-only: the system is never asked about a compiler (0 probes), cargo is
    /// never started (0 spawns), no build event is sent and the token is not spent. The same token under
    /// compatibility goes on as before: the compiler is looked for and its absence is the toolchain failure.
    /// Why: a WASM-only profile must never run or prompt for a compiler, while the compatibility profile keeps
    /// building native mods exactly as before.
    #[test]
    fn wasm_only_never_looks_for_a_compiler_nor_builds() {
        let (bytes, listing, keys) = signed_source();
        let h = Host::new(keys);
        let shown = inspect_source(&h.host, listing, &bytes, &target()).unwrap();
        let probe = CountingProbe::default();

        let err = toolchain_status_under(ModsProfile::WasmOnly, &h.host.data, &probe).unwrap_err();
        assert!(err.contains("WASM"), "{err}");
        let (emit, seen) = sink();
        let err = build_under(ModsProfile::WasmOnly, &h.host, &shown.token, &probe, &target(), emit).unwrap_err();
        assert!(err.contains("WASM") && err.contains("compatibility"), "{err}");
        assert_eq!(probe.asked(), 0, "no compiler was looked for");
        assert_eq!(h.host.builds.spawn_count(), 0, "cargo never started");
        assert!(seen.lock().unwrap().is_empty(), "no build began");

        let status = toolchain_status_under(ModsProfile::Compatibility, &h.host.data, &probe).unwrap();
        assert!(status.source.is_none(), "no compiler here: {status:?}");
        assert!(probe.asked() > 0, "compatibility looks for the compiler");
        let (emit, seen) = sink();
        let err = build_under(ModsProfile::Compatibility, &h.host, &shown.token, &probe, &target(), emit).unwrap_err();
        assert!(err.contains("Rust compiler"), "the token was kept for it: {err}");
        assert_eq!(seen.lock().unwrap().first().map(|e| e.progress.clone()), Some(Progress::Verifying));
    }

    /// Behaviour: the commands that download a native source or install Rust ask the active profile's mods profile
    /// first, before any download; the status and build commands go through the gated `toolchain_status_under`
    /// and `build_under`, never through the compiler detection directly.
    /// Why: under WASM-only nothing may be downloaded, installed or probed for native code.
    #[test]
    fn every_native_command_asks_the_mods_profile_first() {
        let src = include_str!("lib.rs");
        let body = |name: &str| {
            let at = src.find(&format!("async fn {name}(")).unwrap_or_else(|| panic!("{name}"));
            let body = &src[at..];
            body[..body.find("\n}\n").unwrap()].to_owned()
        };
        for name in ["install_managed_toolchain", "inspect_native_source"] {
            let b = body(name);
            let gate = b.find("allow_native_work(").unwrap_or_else(|| panic!("{name} is not gated"));
            for first in ["native_host(", "fetch", "download"] {
                assert!(b.find(first).is_none_or(|at| gate < at), "{name}: {first} before the gate");
            }
        }
        assert!(body("native_toolchain_status").contains("toolchain_status_under("));
        assert!(body("start_native_build").contains("build_under("));
        for name in ["native_toolchain_status", "start_native_build"] {
            assert!(!body(name).contains("toolchain::detect("), "{name} probes outside the gate");
        }
    }

    /// Behaviour: the six native build commands and the two cache commands are registered, and every one of them
    /// that touches files, processes or the network does its work on a blocking thread.
    /// Why: an unregistered command is an error at run time only; a compile or a download on the window's thread
    /// would freeze the whole launcher.
    #[test]
    fn the_native_commands_are_registered_and_work_off_the_main_thread() {
        let src = include_str!("lib.rs");
        let at = src.find("generate_handler![").unwrap();
        let handler = &src[at..at + src[at..].find(']').unwrap()];
        for name in [
            "native_toolchain_status",
            "install_managed_toolchain",
            "inspect_native_source",
            "start_native_build",
            "cancel_native_build",
            "native_build_log",
            "list_native_builds",
            "remove_native_build",
        ] {
            assert!(handler.contains(&format!("{name},")), "{name} is not registered");
        }
        for name in [
            "native_toolchain_status",
            "install_managed_toolchain",
            "inspect_native_source",
            "start_native_build",
            "native_build_log",
            "list_native_builds",
            "remove_native_build",
        ] {
            let at = src.find(&format!("async fn {name}(")).unwrap_or_else(|| panic!("{name} is not async"));
            let body = &src[at..];
            let body = &body[..body.find("\n}\n").expect("the command's end")];
            assert!(body.contains("blocking(move ||"), "{name} works on the async runtime's own thread");
        }
    }
}
