//! Tooling-only contract: mods must never reach an automated run. The test kernel boots the production `Application`, whose `PreFrameWorkInit` runs the mod boot (`avenue::mod_boot::boot`). Because avenue is a dependency, the boot's own `cfg!(test)` guard is off.
//! Before the kernel isolated its mod folders, every kernel test, the scenario bank, the crawler and the gate read the owner's ModSettings/choices.toml and ran his enabled mods.
//! The game runs in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=1`), as `tests/contract_screen_size.rs` does, with HOME (and the XDG folders) pointed at a temporary "user" whose settings enable a compiled-in code mod.

use std::io::Write;
use std::path::PathBuf;

/// The compiled-in code mod the fake user enables (an official mod of crates/mods: always in the build).
const MOD: &str = "sample_a";

/// Behaviour: a code mod enabled in the user's own `ModSettings` is listed but off in a kernel
/// run, and no hook is installed.
/// Why: port-only tooling (docs/ARCHITECTURE.md "Mods": every mod off unless enabled, and an
/// automated run is never the owner's session); the kernel must run the original's game.
#[test]
fn a_mod_enabled_in_the_users_settings_does_not_load_in_a_kernel_run() {
    let name = "a_mod_enabled_in_the_users_settings_does_not_load_in_a_kernel_run";
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let Some(gd) = av_test::game_data() else {
            eprintln!("skip: no GameData");
            return;
        };
        let home = std::env::temp_dir().join(format!("av-test-fake-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("fake home");
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .env("AVENUE_GAMEDATA", &gd)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("AVENUE_DOCUMENTS", home.join("Documents"))
            // The caller named no mod folder (the kit sets both for its own runs) and this is not
            // a background run of the game binary: only the kernel's own isolation is tested.
            .env_remove("AVENUE_MODS")
            .env_remove("AVENUE_MODS_SETTINGS")
            .env_remove("AVENUE_BACKGROUND")
            .env_remove("AVENUE_AUTOMATED")
            .status()
            .expect("child test process");
        let _ = std::fs::remove_dir_all(&home);
        assert!(st.success(), "the game child failed ({st})");
        return;
    }
    // The user's own folders, as the game binary reads them (av_mods::ModPaths, through HOME).
    let user = av_mods::ModPaths::from_env().expect("the user's mod folders");
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    if !user.settings_dir.starts_with(&home) {
        eprintln!("skip: this OS's settings folder does not follow HOME ({})", user.settings_dir.display());
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    }
    let mut choices = av_mods::Choices::default();
    choices.set_enabled(av_mods::ModId::new(MOD).expect("id"), true);
    av_mods::ChoiceStore::in_folder(&user.settings_dir).save(&choices).expect("the user's choices.toml");
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("TZ", "UTC") }
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::Kernel::boot(av_test::KernelConfig::default()).and_then(|_k| check());
            let code = match r {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{name}: {e}");
                    1
                }
            };
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors.
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    // SAFETY: as above; the game thread normally exits the process first.
    unsafe { libc::_exit(2) }
}

fn check() -> Result<(), String> {
    let loaded: Vec<String> = av_mods::site::with_mods(|m| m.load_order())
        .ok_or("no mod host after the boot")?
        .iter()
        .map(std::string::ToString::to_string)
        .collect();
    if !loaded.is_empty() {
        return Err(format!("the kernel loaded the user's mods: {loaded:?}"));
    }
    if av_mods::site::active() {
        return Err("a mod hook is installed in a kernel run".into());
    }
    let rows = av_mods::site::with_mods(|m| m.rows()).ok_or("no mod host after the boot")?;
    let row = rows.into_iter().find(|r| r.id.as_str() == MOD).ok_or(format!("{MOD} not listed"))?;
    if row.enabled {
        return Err(format!("{MOD} reads as enabled: the kernel read the user's choices.toml"));
    }
    Ok(())
}
