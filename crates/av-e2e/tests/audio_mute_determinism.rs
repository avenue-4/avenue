//! The audio path must never leak into the simulation: the same city run with the audio mixer
//! idle ("muted", the kernel's default) and with the mixer pulled after every frame
//! ("mixer_on", `SC4TEST_PCM=1`: radio, ambience and effect voices render as a sound device
//! would pull them) reaches a bit-identical state.
//!
//! Boots its own game in a child process per variant and skips without game data.

use av_e2e::child::{VARIANT_ENV, before_boot, run_variants};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// Turns the mixer pull on for the "mixer_on" variant, before the game boots.
fn prepare() {
    if std::env::var(VARIANT_ENV).is_ok_and(|v| v == "mixer_on") {
        // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
        unsafe { std::env::set_var("SC4TEST_PCM", "1") };
    }
}

#[test]
/// A grown city run three months with the audio idle and with the mixer rendering gives the same
/// typed snapshot line for line: date, population, funds, demand, traffic, power and water.
/// Why: sounds, the radio and the ambience layers are driven by the simulation and must never
/// feed anything back (no random draw, no timing) into it.
fn audio_state_never_changes_the_simulation() {
    before_boot(prepare);
    run_variants(
        concat!(module_path!(), "::", "audio_state_never_changes_the_simulation"),
        &["muted", "mixer_on"],
        |g, v| {
            g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
            g.k.exec("SetPopupModalDialogsEnabled true");
            g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
            g.frames(60);
            g.k.exec("SetPopupModalDialogsEnabled false");
            g.pause();
            g.run_months(3)?;
            let s = g.snapshot()?;
            g.ensure(s.lots.population > 0, format!("{v}: the city is empty"))?;
            g.ensure(g.city().powered_cell_count()? > 0, format!("{v}: no powered cell"))?;
            g.ensure(g.city().watered_cell_count()? > 0, format!("{v}: no watered cell"))?;
            g.check_state()?;
            Ok(format!(
                "date {:?}\nfunds {}\npopulation {}\ndemand {:?}\ntraffic {:#?}\npower {:#?}\nwater {:#?}\nfull {s:#?}",
                s.sim.date, s.budget.funds, s.lots.population, s.lots.demand, s.traffic, s.power, s.water
            ))
        },
    );
}
