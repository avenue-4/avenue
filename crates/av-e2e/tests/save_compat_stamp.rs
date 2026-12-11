//! This contract runs only in Avenue: a city saved with a mod that declares `breaks_original_saves` is stamped with
//! that mod, and a city so stamped is refused (cleanly, nothing half loaded) while the mod is not running.
//!
//! `examples/mods/save_stamp_demo` is a content mod: it changes nothing in the game and only declares the flag. It
//! is packed into a temporary mods folder before the game boots. A content mod goes off only at the next start, so "turning it
//! off" swaps the mod host for one that started with the mod off, as a restart does.
//! The mod system exists only in Avenue; the original game has no mods, so there is no original address to compare.

use av_e2e::{Game, child};
use av_mods::{ChoiceStore, Choices, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};

const ID: &str = "save_stamp_demo";
const MANIFEST: &str = include_str!("../../../examples/mods/save_stamp_demo/mod.toml");
/// The mod's version in its manifest; the trust key is `<id>@<version>`.
const VERSION: &str = "0.1.0";
const CITY: &str = "Stamp City";

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-stamp-{}", std::process::id()));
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

/// A zip archive holding one stored (uncompressed) file: what a `.citymod` with only a manifest is.
fn zip_of(name: &str, data: &[u8]) -> Vec<u8> {
    let (crc, size) = (crc32(data), u32::try_from(data.len()).expect("small"));
    let name_len = u16::try_from(name.len()).expect("short").to_le_bytes();
    let mut out = Vec::new();
    // Local file header.
    out.extend_from_slice(&[0x50, 0x4b, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&name_len);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(data);
    let central_at = u32::try_from(out.len()).expect("small");
    // Central directory entry.
    out.extend_from_slice(&[0x50, 0x4b, 1, 2, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&name_len);
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    let central_len = u32::try_from(out.len()).expect("small") - central_at;
    // End of central directory.
    out.extend_from_slice(&[0x50, 0x4b, 5, 6, 0, 0, 0, 0, 1, 0, 1, 0]);
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&central_at.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

/// Writes the choices file with the demo mod on or off.
fn choose(paths: &ModPaths, enabled: bool) {
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(ID).expect("id"), enabled);
    choices.set_trusted(format!("{ID}@{VERSION}"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
}

/// Packs the demo mod, enables it and points the game at the folders (runs in the child before the boot).
fn enable_demo() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(paths.mods_dir.parent().expect("a root"));
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    std::fs::write(paths.mods_dir.join(format!("{ID}.citymod")), zip_of("mod.toml", MANIFEST.as_bytes()))
        .expect("package");
    choose(&paths, true);
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
    }
}

/// Replaces the mod host with one that starts with the demo mod `enabled`, as a restart with that choice would.
fn restart_with(enabled: bool) -> Result<(), String> {
    let paths = paths();
    choose(&paths, enabled);
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    session.mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: env!("CARGO_PKG_VERSION").to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    av_mods::site::install(session);
    Ok(())
}

fn running() -> bool {
    av_mods::site::with_mods(|m| m.is_running(ID)).unwrap_or(false)
}

/// Behaviour: a city saved while `save_stamp_demo` runs refuses to open once the mod is off (a message names the mod
/// and its reason, no city is loaded and the region screen stays), and opens again when the mod runs.
/// Why: port-only (docs/MODDING.md, `[compatibility]`); a save made with a mod that changes it must not load half
/// broken without that mod.
#[test]
fn a_stamped_city_opens_only_with_its_mod() {
    child::before_boot(enable_demo);
    child::run(
        concat!(module_path!(), "::a_stamped_city_opens_only_with_its_mod"),
        |g: &mut Game| -> Result<(), String> {
            g.ensure(running(), "the demo mod is not running after the boot")?;
            g.enter_new_city_named(CITY)?;
            let name = g.k.city_name().ok_or("no city name")?;
            g.pause();
            g.k.save_city()?;
            g.k.quit_city()?;

            restart_with(false)?;
            g.ensure(!running(), "the demo mod still runs after the restart without it")?;
            let launched = g.k.launch_city(&name, 3, false);
            g.frames(30);
            g.ensure(launched.is_err(), "the stamped city was launched without its mod")?;
            g.ensure(g.on_region_screen() && !g.in_city(), "the region screen is gone after the refused open")?;
            g.ensure(g.k.city_name().is_none(), "a city (an empty one in its place?) is up after the refused open")?;
            let why = avenue::mod_save::load_refusal().ok_or("no refusal message was recorded")?;
            g.ensure(why.contains(&format!("'{ID}'")), format!("the message does not name the mod: {why}"))?;
            g.ensure(
                why.contains("save-compatibility stamp"),
                format!("the message does not carry the reason: {why}"),
            )?;

            restart_with(true)?;
            g.ensure(running(), "the demo mod is not running after the restart with it")?;
            g.reload_city(&name)?;
            g.ensure(g.in_city(), "the city did not open with its mod")?;
            g.ensure(avenue::mod_save::load_refusal().is_none(), "a refusal is left over after a good open")?;
            Ok(())
        },
    );
}
