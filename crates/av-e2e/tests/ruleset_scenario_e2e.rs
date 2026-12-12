//! The island scenario (packet 6.6b) in the real game, under the WASM-only mods profile: no native code is built or
//! loaded. `crates/av-mods/tests/fixtures/island-scenario` (a ruleset package pinning `economy.demand@1` to
//! `flat-demand`) and `crates/av-mods/tests/fixtures/flat-demand` are built for wasm32 and packed into a temporary mods
//! folder before the game boots.
//!
//! The scenario's guest founds a new tile itself (`FoundCity` on `CityOpened`, from the `[ruleset] initial` values),
//! keeps its calendar in a city record and shows it in its goal panel. The save names the ruleset: without the
//! scenario the city is refused with a message naming the ruleset, and with it the city opens into the same progress.
//! A package goes off only at the next start, so "turning it off" swaps the mod host for one started without it, as a
//! restart does (`save_compat_stamp.rs` does the same).
//!
//! The guests need the `wasm32-unknown-unknown` target; without it the test skips (fails under `AVENUE_NO_SKIP`).

use std::path::PathBuf;

use av_e2e::{Game, child};
use av_mods::{ChoiceStore, Choices, LoadOptions, ModId, ModPaths, Mods, PROFILE_ENV, Timing, run_inline};
use avenue_mod_api::UiWidget;

const SCENARIO: &str = "island-scenario";
const PROVIDER: &str = "flat-demand";
/// The ruleset id of the scenario's `mod.toml`.
const RULESET: &str = "island_economy";
/// The scenario's `[ruleset] initial` name and funds.
const CITY: &str = "Isle";
const FUNDS: i64 = 50_000;

fn fixtures() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../av-mods/tests/fixtures")
}

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-ruleset-{}", std::process::id()));
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

/// The CRC-32 of `bytes` (the zip format's checksum).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zip archive of stored (uncompressed) files: what a `.citymod` is.
fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let (crc, size) = (crc32(data), u32::try_from(data.len()).expect("small"));
        let name_len = u16::try_from(name.len()).expect("short").to_le_bytes();
        let at = u32::try_from(out.len()).expect("small");
        out.extend_from_slice(&[0x50, 0x4b, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        central.extend_from_slice(&[0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len);
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&at.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_at = u32::try_from(out.len()).expect("small");
    let central_len = u32::try_from(central.len()).expect("small");
    let count = u16::try_from(files.len()).expect("few").to_le_bytes();
    out.extend_from_slice(&central);
    out.extend_from_slice(&[0x50, 0x4b, 5, 6, 0, 0, 0, 0]);
    out.extend_from_slice(&count);
    out.extend_from_slice(&count);
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&central_at.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

/// Builds the guest crate `name` for wasm32 (debug) and answers its module; `None` when the build fails (no wasm32
/// target here).
fn build(name: &str) -> Option<Vec<u8>> {
    let target = std::env::temp_dir().join("av-e2e-ruleset-guests");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(fixtures().join(name).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    std::fs::read(target.join(format!("wasm32-unknown-unknown/debug/{}.wasm", name.replace('-', "_")))).ok()
}

/// Writes the choices file: the provider on, the scenario on or off.
fn choose(paths: &ModPaths, scenario: bool) {
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(PROVIDER).expect("id"), true);
    choices.set_enabled(ModId::new(SCENARIO).expect("id"), scenario);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
}

/// Builds and packs both guests, enables them and points the game at the folders, WASM-only (runs in the child before
/// the boot). A guest that does not build leaves the mods folder empty: the body then skips.
fn install_guests() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(paths.mods_dir.parent().expect("a root"));
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    if let (Some(scenario), Some(provider)) = (build(SCENARIO), build(PROVIDER)) {
        let scenario_manifest = std::fs::read(fixtures().join(SCENARIO).join("mod.toml")).expect("manifest");
        let fragment = std::fs::read_to_string(fixtures().join(PROVIDER).join("mod.toml")).expect("manifest");
        let provider_manifest = format!("id = \"{PROVIDER}\"\nname = \"{PROVIDER}\"\nversion = \"1.0.0\"\n{fragment}");
        for (id, manifest, wasm) in
            [(SCENARIO, scenario_manifest.as_slice(), &scenario), (PROVIDER, provider_manifest.as_bytes(), &provider)]
        {
            let archive = zip_of(&[("mod.toml", manifest), ("mod.wasm", wasm)]);
            std::fs::write(paths.mods_dir.join(format!("{id}.citymod")), archive).expect("package");
        }
    }
    choose(&paths, true);
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
        std::env::set_var(PROFILE_ENV, "wasm-only");
    }
}

/// Replaces the mod host with one started with the scenario on or off, bound to the game's systems as the boot does.
fn restart_with(scenario: bool) -> Result<(), String> {
    let paths = paths();
    choose(&paths, scenario);
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: env!("CARGO_PKG_VERSION").to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    mods.bind_base_catalogue();
    session.mods = mods;
    av_mods::site::install(session);
    Ok(())
}

/// Frames at most `max` until `done` holds, each preceded by the mod steps the game window's main loop runs every tick
/// (the `avenue` binary's `on_tick`): the mods' frame and the frame services, which carry out the commands the mods
/// queued in their calls (a guest's `FoundCity` among them). The kernel's own frame is the framework's alone and
/// carries out none of them, so a guest's founding would wait forever.
fn frames_with_mods_until(g: &Game, what: &str, max: u32, done: impl Fn(&Game) -> bool) -> Result<(), String> {
    for _ in 0..max {
        if done(g) {
            return Ok(());
        }
        av_mods::site::frame(0.033);
        avenue::mod_world::frame_services();
        g.frames(1);
    }
    if done(g) { Ok(()) } else { g.err(format!("timed out after {max} frames waiting for {what}")) }
}

/// The session's ruleset package, if one runs.
fn ruleset_owner() -> Option<String> {
    av_mods::site::with_mods(|m| m.active_ruleset().map(|(owner, _)| owner.as_str().to_owned())).flatten()
}

/// The text of the scenario panel's calendar label.
fn calendar() -> Option<String> {
    av_mods::site::with_mods(|m| {
        let panel = m.ui_state().panels().iter().find(|panel| panel.owner.as_str() == SCENARIO)?;
        panel.spec.tabs.iter().flat_map(|tab| &tab.widgets).find_map(|widget| match widget {
            UiWidget::Label { id, text } if id == "calendar" => Some(text.clone()),
            _ => None,
        })
    })
    .flatten()
}

/// Behaviour: under the WASM-only profile the scenario runs with its pinned provider; a new tile is founded by the
/// guest as Isle with 50,000; after three months the panel shows the calendar; the save refuses to open without the
/// scenario (the message names the ruleset and the package, the region screen stays) and opens with it into the same
/// calendar. Why: A6 6.6b, a complete scenario playable without native plugins.
#[test]
fn island_scenario_founds_runs_and_reopens() {
    child::before_boot(install_guests);
    child::run(
        concat!(module_path!(), "::island_scenario_founds_runs_and_reopens"),
        |g: &mut Game| -> Result<(), String> {
            let packed = paths().mods_dir.join(format!("{SCENARIO}.citymod"));
            if !packed.exists() {
                return Err(child::skip("the guests did not build for wasm32-unknown-unknown"));
            }
            g.ensure(ruleset_owner().as_deref() == Some(SCENARIO), "the scenario's ruleset does not run")?;
            let owner = av_mods::site::with_mods(|m| m.system_owner("economy.demand@1").map(|o| o.as_str().to_owned()));
            g.ensure(owner.flatten().as_deref() == Some(PROVIDER), "flat-demand does not own economy.demand@1")?;

            g.to_region("Timbuktu")?;
            g.k.launch_city("", 0, true)?;
            g.wait_until("the city view", 300, |g| g.in_city())?;
            frames_with_mods_until(g, "the guest founded the city", 300, |g| g.established().unwrap_or(false))?;
            g.ensure(g.k.city_name().as_deref() == Some(CITY), format!("the city is {:?}", g.k.city_name()))?;
            g.ensure(g.funds()? == FUNDS, format!("the funds are {:?}", g.funds()))?;
            // The founding also names the tile's region record, which the save writes and the reopen below finds.
            let record = av_iface::ApplicationInterface::get_regional_city(&*g.k.app).ok_or("no region record")?;
            let mut recorded = framework::string::EngineString::new();
            record.get_city_name(&mut recorded);
            g.ensure(
                recorded.as_str() == CITY && record.get_established(),
                format!("the region record is {:?}, founded {}", recorded.as_str(), record.get_established()),
            )?;
            g.pause();
            g.save_new_city()?;
            g.run_months(3)?;
            g.pause();
            let progress = calendar().ok_or("the scenario shows no calendar")?;
            g.ensure(progress != "Month 0 of 120", format!("the calendar did not move: {progress}"))?;
            g.k.save_city()?;
            g.k.quit_city()?;

            restart_with(false)?;
            g.ensure(ruleset_owner().is_none(), "the ruleset still runs after the restart without it")?;
            let launched = g.k.launch_city(CITY, 3, false);
            g.frames(30);
            g.ensure(launched.is_err(), "the scenario's city was launched without its ruleset")?;
            g.ensure(g.on_region_screen() && !g.in_city(), "the region screen is gone after the refused open")?;
            let why = avenue::mod_save::load_refusal().ok_or("no refusal message was recorded")?;
            g.ensure(
                why.contains(&format!("'{RULESET}'")) && why.contains(&format!("'{SCENARIO}'")),
                format!("the message does not name the ruleset and its package: {why}"),
            )?;

            restart_with(true)?;
            g.ensure(ruleset_owner().as_deref() == Some(SCENARIO), "the ruleset does not run after the restart")?;
            g.reload_city(CITY)?;
            g.ensure(g.in_city(), "the city did not open with its ruleset")?;
            g.ensure(avenue::mod_save::load_refusal().is_none(), "a refusal is left over after a good open")?;
            g.ensure(g.k.city_name().as_deref() == Some(CITY), "the reopened city is not Isle")?;
            g.ensure(calendar().as_deref() == Some(progress.as_str()), format!("the calendar is {:?}", calendar()))?;
            Ok(())
        },
    );
}
