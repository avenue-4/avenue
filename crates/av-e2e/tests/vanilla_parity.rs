//! `--vanilla` runs the game as the original does: whatever the player's choices file enables, no mod loads, no live-only enhancement is on, and the saved city carries no mod record.
//!
//! Only in Avenue: the original has no mods and no enhancements to switch off.

use av_e2e::{Game, child};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// The mods the choices file turns on and trusts, all at their shipped version.
const MODS: [&str; 4] = ["sample_a", "sample_b", "sample_c", "sample_d"];

/// A settings folder whose choices file enables and trusts every enhancement mod, and the vanilla switch on.
fn everything_enabled_but_vanilla() {
    let root = std::env::temp_dir().join(format!("av-e2e-vanilla-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let settings = root.join("ModSettings");
    std::fs::create_dir_all(&settings).expect("temp folder");
    let list = |suffix: &str| MODS.iter().map(|m| format!("\"{m}{suffix}\"")).collect::<Vec<_>>().join(", ");
    let choices = format!("enabled = [{}]\ntrusted = [{}]\n", list(""), list("@0.1.0"));
    std::fs::write(settings.join("choices.toml"), choices).expect("choices file");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", root.join("Mods"));
        std::env::set_var("AVENUE_MODS_SETTINGS", &settings);
        std::env::set_var("AVENUE_VANILLA", "1");
    }
    // The harness boots the game without the binary's `main`, which is what reads the variable.
    framework::vanilla::set_vanilla(framework::vanilla::parse_env_vanilla());
}

/// Behaviour: with the vanilla switch on, a choices file enabling and trusting every enhancement mod changes
/// nothing: no mod site, vehicles that fade,
/// and a save with no mod or compatibility record.
/// Why: port-only; `--vanilla` is the way to get the original's exact behaviour and saves.
#[test]
fn vanilla_mode_ignores_all_mods_and_enhancements() {
    child::before_boot(everything_enabled_but_vanilla);
    child::run(
        concat!(module_path!(), "::vanilla_mode_ignores_all_mods_and_enhancements"),
        |g: &mut Game| -> Result<(), String> {
            g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
            g.run_days(30)?;
            g.check_state()?;

            g.ensure(framework::vanilla::vanilla(), "the vanilla switch is off")?;
            g.ensure(!av_mods::site::active(), "a mod site is installed")?;
            g.ensure(!av_automata::no_fade::port_no_fade_enabled(), "no-fade vehicles are on")?;

            let path = g.k.save_city_now()?;
            let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            // The mod records sit in the save's index under their own type id (little endian).
            let tag = av_mods::RECORD_TYPE.to_le_bytes();
            g.ensure(
                !bytes.windows(4).any(|w| w == tag),
                format!("{} holds a mod or compatibility record", path.display()),
            )?;
            g.ensure(av_mods::site::city_saving().is_empty(), "the site would save mod records")
        },
    );
}
