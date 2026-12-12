//! The WASM-only mods profile (packet 7) in the real game: the four public official guests (autosave, community
//! fixes, giant city, visual clarity), packed `.citymod` archives, are installed beside a native package and a native
//! mod linked into the host, in an isolated temporary mods folder, with `AVENUE_MODS_PROFILE=wasm-only` set before the
//! game boots.
//!
//! Under WASM-only the native package and the linked native mod are refused before any of their code is built,
//! opened or called (the linked mod's entry point counts its calls; a trap toolchain on `PATH`, `CARGO` and `RUSTC`
//! records any compiler start), each with a diagnostic naming the profile and how to change it, and they get no row
//! of their own. The four guests load and run in a city, which is saved and reopened with the guests' state
//! (their rules, render hints and a changed setting) as before. The same save opens in a compatibility-profile run,
//! where the linked native mod is loaded again: the compatibility profile is kept.
//!
//! A package goes off or on only at the next start, so a restart swaps the mod host for one loaded again under the
//! named profile (as `save_compat_stamp.rs` does). The game boots deterministic; the restarts load the host in play
//! timing, so the two guests that skip deterministic runs (giant city, visual clarity) run as well.
//!
//! The archives come from the folder `AVENUE_OFFICIAL_WASM_DIST` names (`official_wasm_public_e2e.rs`); unnamed, the
//! test skips (fails under `AVENUE_NO_SKIP`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use av_e2e::{Game, child};
use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModError, ModId, ModKind, ModPaths, ModStatus, Mods, ModsProfile,
    PROFILE_ENV, Package, Refused, RunState, SkipReason, Timing, run_inline, with_profile,
};
use avenue_mod_api::{API, Hook, Hooks, NativeMod, Registrar, SettingValue};

use crate::official_wasm_public_e2e::{DIST_ENV, PUBLIC};

/// The native package of the mods folder (source only: a launcher would build it).
const NATIVE_PACKAGE: &str = "native_fixture";
/// The native mod linked into the host by the restarts.
const NATIVE_LINKED: &str = "native_linked";
/// The guests that skip deterministic runs (`[runtime] deterministic = "skip"`).
const SKIPS_DETERMINISTIC: [&str; 2] = ["giant_city", "visual_clarity"];
/// The trap toolchain's programs: each start of one leaves a file `called-<name>` in the trap folder.
const TOOLCHAIN: [&str; 4] = ["cargo", "rustc", "rustup", "cc"];
const CITY: &str = "Wasm Only City";
/// The autosave setting the test changes, and the value it is set to (the guest's default is 6).
const INTERVAL: &str = "interval_months";
const CHANGED_INTERVAL: i64 = 2;

/// The calls of the linked native mod's entry point: a call is the native loader running its code.
static NATIVE_ENTRIES: AtomicUsize = AtomicUsize::new(0);

struct NativeHooks;

impl Hooks for NativeHooks {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

fn native_entry() -> NativeMod {
    NATIVE_ENTRIES.fetch_add(1, Ordering::SeqCst);
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(NativeHooks) } }
}

/// The host build tag the restarts load with; the linked native mod is built for it.
const BUILD: &str = env!("CARGO_PKG_VERSION");

fn native_manifest(id: &str) -> String {
    format!(
        "id = \"{id}\"\nname = \"Native Fixture\"\nversion = \"1.0.0\"\nauthors = [\"Avenue\"]\napi = \"1.0\"\n\
         kind = \"native\"\ndescription = \"A native mod the WASM-only profile must refuse.\"\ncapabilities = []\n\
         [native]\nbuild = \"{BUILD}\"\n"
    )
}

fn linked_native() -> Linked {
    Linked { locales: &[], manifest: Box::leak(native_manifest(NATIVE_LINKED).into_boxed_str()), entry: native_entry }
}

fn root() -> PathBuf {
    std::env::temp_dir().join(format!("av-e2e-wasm-only-{}", std::process::id()))
}

fn paths() -> ModPaths {
    let root = root();
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

fn trap_dir() -> PathBuf {
    root().join("toolchain")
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

/// Writes a program `name` into the trap folder that records its start and fails.
#[cfg(unix)]
fn trap_program(dir: &std::path::Path, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join(name);
    let marker = dir.join(format!("called-{name}"));
    std::fs::write(&program, format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 1\n", marker.display())).expect("trap");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("trap mode");
}

/// The toolchain programs that were started since the boot.
fn toolchain_calls() -> Vec<String> {
    TOOLCHAIN
        .iter()
        .filter(|name| trap_dir().join(format!("called-{name}")).exists())
        .map(|n| (*n).to_owned())
        .collect()
}

/// Copies the four public archives and writes the native package into a fresh mods folder, enables and trusts them
/// all, puts the trap toolchain first on `PATH` and points the game at the folders under WASM-only (runs in the child
/// before the boot). Without the archives' folder the mods folder stays empty: the body then skips.
fn install() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(root());
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    std::fs::create_dir_all(trap_dir()).expect("trap folder");
    let mut choices = Choices::default();
    if let Some(dist) = std::env::var_os(DIST_ENV).map(PathBuf::from) {
        for id in PUBLIC {
            let archive = dist.join(format!("{id}.citymod"));
            let Ok(package) = Package::open(&archive) else { continue };
            std::fs::copy(&archive, paths.mods_dir.join(format!("{id}.citymod"))).expect("copy the archive");
            choices.set_enabled(ModId::new(id).expect("id"), true);
            choices.set_trusted(package.manifest().trust_key(), true);
        }
    }
    let manifest = native_manifest(NATIVE_PACKAGE);
    let cargo = format!("[package]\nname = \"{NATIVE_PACKAGE}\"\nversion = \"1.0.0\"\nedition = \"2024\"\n");
    let archive = zip_of(&[
        ("mod.toml", manifest.as_bytes()),
        ("Cargo.toml", cargo.as_bytes()),
        ("src/lib.rs", b"//! Never built under WASM-only.\n"),
    ]);
    std::fs::write(paths.mods_dir.join(format!("{NATIVE_PACKAGE}.citymod")), archive).expect("native package");
    for id in [NATIVE_PACKAGE, NATIVE_LINKED] {
        choices.set_enabled(ModId::new(id).expect("id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    #[cfg(unix)]
    for name in TOOLCHAIN {
        trap_program(&trap_dir(), name);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let trapped = std::env::join_paths(std::iter::once(trap_dir()).chain(std::env::split_paths(&path)))
        .expect("a PATH with the trap first");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
        std::env::set_var(PROFILE_ENV, ModsProfile::WasmOnly.name());
        std::env::set_var("PATH", trapped);
        std::env::set_var("CARGO", trap_dir().join("cargo"));
        std::env::set_var("RUSTC", trap_dir().join("rustc"));
    }
}

/// Replaces the mod host with one loaded again under `profile` in play timing, with the native mod linked, bound to
/// the game's systems and told it is enabled, as the boot does.
fn restart(profile: ModsProfile) -> Result<(), String> {
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    let mut mods = with_profile(profile, || {
        Mods::load(LoadOptions {
            paths: Some(paths()),
            linked: vec![linked_native()],
            build: BUILD.to_owned(),
            timing: Timing::Play,
            spawn: run_inline(),
        })
    });
    mods.bind_base_catalogue();
    session.mods = mods;
    av_mods::site::install(session);
    av_mods::site::with_session(|mods, world, out| mods.notify_enabled(world, out)).ok_or("no session")?;
    Ok(())
}

fn status(id: &str) -> Option<ModStatus> {
    av_mods::site::with_mods(|m| m.rows().into_iter().find(|row| row.id.as_str() == id).map(|row| row.status)).flatten()
}

fn running(id: &str) -> bool {
    status(id) == Some(ModStatus::Loaded(RunState::Running))
}

/// The ids of the packages the profile left out, in the order they were found, with why.
fn refused() -> Vec<(String, String)> {
    av_mods::site::with_mods(|m| {
        m.refused_packages().into_iter().map(|(manifest, why)| (manifest.id.as_str().to_owned(), why)).collect()
    })
    .unwrap_or_default()
}

/// The problem that refuses `id` under WASM-only: it names the mod, says it is native, names the profile and how to
/// load it anyway.
fn profile_refusal(id: &str) -> Option<String> {
    av_mods::site::with_mods(|m| {
        m.problems().iter().find_map(|problem| match problem {
            ModError::Declaration { id: got, message }
                if got.as_str() == id
                    && message.contains("native")
                    && message.contains(ModsProfile::WasmOnly.name())
                    && message.contains(PROFILE_ENV) =>
            {
                Some(problem.to_string())
            }
            _ => None,
        })
    })
    .flatten()
}

/// Checks that every native mod is refused with its diagnostic and has no row, and that no native index is beside the
/// mods (the launcher writes one only for built native mods).
fn ensure_natives_refused(g: &Game, ids: &[&str]) -> Result<(), String> {
    for id in ids {
        g.ensure(profile_refusal(id).is_some(), format!("{id} has no WASM-only refusal: {:?}", problems()))?;
        g.ensure(status(id).is_none(), format!("{id} is offered under WASM-only: {:?}", status(id)))?;
    }
    let listed: Vec<String> = refused().into_iter().map(|(id, _)| id).collect();
    g.ensure(listed == ids, format!("the refused packages are {listed:?}, not {ids:?}"))?;
    for (id, why) in refused() {
        g.ensure(why.contains(ModsProfile::WasmOnly.name()), format!("the reason for {id} names no profile: {why}"))?;
    }
    let native_rows =
        av_mods::site::with_mods(|m| m.rows().into_iter().filter(|row| row.kind == ModKind::Native).count());
    g.ensure(native_rows == Some(0), format!("{native_rows:?} native rows under WASM-only"))?;
    let index = paths().mods_dir.join(av_mods::native_abi::NATIVE_INDEX_FILE);
    g.ensure(!index.exists(), format!("a native index is beside the mods: {}", index.display()))
}

fn problems() -> Vec<String> {
    av_mods::site::with_mods(|m| m.problems().iter().map(ToString::to_string).collect()).unwrap_or_default()
}

/// What the guests hold that a reopen must give back: the merged rules (community fixes, giant city), the render
/// hints (visual clarity) and autosave's interval setting.
#[derive(Debug, PartialEq)]
struct GuestState {
    rules: avenue_mod_api::RuleSet,
    hints: av_mods::RenderHints,
    interval: Option<SettingValue>,
}

fn guest_state() -> Option<GuestState> {
    av_mods::site::with_mods(|m| {
        let interval = m
            .settings_page("autosave")
            .ok()
            .and_then(|page| page.controls.into_iter().find(|c| c.key == INTERVAL).map(|c| c.value));
        GuestState { rules: m.merged_rules().clone(), hints: m.render_hints().clone(), interval }
    })
}

fn calls(id: &str) -> u64 {
    av_mods::site::with_mods(|m| m.stats(id).map_or(0, |stats| stats.calls)).unwrap_or(0)
}

/// Behaviour: under `AVENUE_MODS_PROFILE=wasm-only` the native package and the linked native mod are refused with a
/// diagnostic naming the profile, get no row, never run (entry point never called) and start no compiler; the four
/// public guests load (the deterministic boot runs the two that run there and skips the two that skip), run in a
/// city in play timing, and after a save and a reopen give back their rules, render hints and changed setting. The
/// same save opens under the compatibility profile, where the linked native mod loads (its entry point runs once) and
/// the native package is listed as not built, and opens again under WASM-only.
/// Why: packet 7, the four public guests installed, played, saved and reopened with the native builder and loader
/// unavailable, a clear incompatible-package diagnostic, and the compatibility profile retained.
#[test]
fn the_public_guests_play_save_and_reopen_without_native_code() {
    child::before_boot(install);
    child::run(
        concat!(module_path!(), "::the_public_guests_play_save_and_reopen_without_native_code"),
        |g: &mut Game| -> Result<(), String> {
            let installed = PUBLIC.iter().all(|id| paths().mods_dir.join(format!("{id}.citymod")).exists());
            if !installed {
                return Err(child::skip(format!("{DIST_ENV} names no folder holding the four public archives")));
            }
            // The game's own boot, deterministic, under the profile its environment names.
            ensure_natives_refused(g, &[NATIVE_PACKAGE])?;
            for id in PUBLIC {
                let want = if SKIPS_DETERMINISTIC.contains(&id) {
                    ModStatus::Skipped(SkipReason::DeterministicSkip)
                } else {
                    ModStatus::Loaded(RunState::Running)
                };
                g.ensure(status(id) == Some(want.clone()), format!("{id}: {:?}, not {want:?}", status(id)))?;
            }

            restart(ModsProfile::WasmOnly)?;
            g.ensure(NATIVE_ENTRIES.load(Ordering::SeqCst) == 0, "the linked native mod's entry point ran")?;
            ensure_natives_refused(g, &[NATIVE_LINKED, NATIVE_PACKAGE])?;
            for id in PUBLIC {
                g.ensure(running(id), format!("{id} does not run under WASM-only: {:?} {:?}", status(id), problems()))?;
            }
            let edited = av_mods::site::with_session(|mods, world, out| {
                mods.edit_setting(world, "autosave", INTERVAL, SettingValue::Int(CHANGED_INTERVAL), out)
            });
            g.ensure(matches!(edited, Some(Ok(_))), format!("autosave's interval was not saved: {edited:?}"))?;

            g.enter_new_city_named(CITY)?;
            let name = g.k.city_name().ok_or("no city name")?;
            let heard = calls("autosave");
            g.run_months(1)?;
            g.pause();
            g.ensure(calls("autosave") > heard, "autosave heard nothing while the city ran")?;
            for id in PUBLIC {
                g.ensure(running(id), format!("{id} stopped in the city: {:?} {:?}", status(id), problems()))?;
            }
            let before = guest_state().ok_or("no mod session")?;
            g.ensure(
                before.interval == Some(SettingValue::Int(CHANGED_INTERVAL)),
                format!("autosave's interval is {:?}", before.interval),
            )?;
            g.ensure(!before.rules.is_empty(), "the guests set no rule")?;
            g.k.save_city()?;
            g.k.quit_city()?;

            // The same folders under the compatibility profile: native code loads again.
            restart(ModsProfile::Compatibility)?;
            g.ensure(
                NATIVE_ENTRIES.load(Ordering::SeqCst) == 1,
                format!("the linked native mod's entry point ran {} times", NATIVE_ENTRIES.load(Ordering::SeqCst)),
            )?;
            g.ensure(running(NATIVE_LINKED), format!("{NATIVE_LINKED}: {:?} {:?}", status(NATIVE_LINKED), problems()))?;
            g.ensure(
                status(NATIVE_PACKAGE) == Some(ModStatus::Refused(Refused::NotBuilt)),
                format!("{NATIVE_PACKAGE} is {:?}, not listed as not built", status(NATIVE_PACKAGE)),
            )?;
            g.ensure(refused().is_empty(), format!("the compatibility profile refused {:?}", refused()))?;
            g.ensure(profile_refusal(NATIVE_PACKAGE).is_none(), "a WASM-only refusal under compatibility")?;
            g.reload_city(&name)?;
            g.ensure(g.in_city(), "the city did not open under the compatibility profile")?;
            g.ensure(avenue::mod_save::load_refusal().is_none(), "the save was refused under compatibility")?;
            g.k.quit_city()?;

            // And back under WASM-only: the save reopens with the guests' state.
            restart(ModsProfile::WasmOnly)?;
            g.ensure(NATIVE_ENTRIES.load(Ordering::SeqCst) == 1, "the native entry point ran again under WASM-only")?;
            ensure_natives_refused(g, &[NATIVE_LINKED, NATIVE_PACKAGE])?;
            g.reload_city(&name)?;
            g.ensure(g.in_city(), "the city did not reopen under WASM-only")?;
            g.ensure(avenue::mod_save::load_refusal().is_none(), "a refusal is left over after a good open")?;
            g.ensure(g.k.city_name().as_deref() == Some(name.as_str()), "the reopened city is another one")?;
            for id in PUBLIC {
                g.ensure(running(id), format!("{id} does not run in the reopened city: {:?}", status(id)))?;
            }
            let after = guest_state().ok_or("no mod session")?;
            g.ensure(after == before, format!("the guests' state changed over the reopen: {before:?} -> {after:?}"))?;
            let heard = calls("autosave");
            g.run_months(1)?;
            g.pause();
            g.ensure(calls("autosave") > heard, "autosave heard nothing in the reopened city")?;
            let started = toolchain_calls();
            g.ensure(started.is_empty(), format!("a compiler was started: {started:?}"))?;
            Ok(())
        },
    );
}
