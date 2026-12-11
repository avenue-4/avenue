//! The background trip worker inside the whole live game: a populated city runs for months on the wall clock with
//! the worker on and with its kill switch (`AVENUE_TRAFFIC_WORKER=0`, trips searched in the game thread), and a
//! city whose network is bulldozed and saved while the worker has trips in flight stays healthy.
//!
//! Only in Avenue: the original has no trip worker. Boots its own games in child processes and skips without
//! game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, child};
use common::bulldoze;

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// The variants of the kill-switch test: the worker on (the default) and off.
const VARIANTS: [&str; 2] = ["worker", "synchronous"];

/// Runs the game on the wall clock (live mode, where the worker may run) with the worker switch set by the variant
/// the child plays (`worker` when none: the second test).
fn live_with_worker_switch() {
    let off = std::env::var(child::VARIANT_ENV).is_ok_and(|v| v == "synchronous");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("SC4TEST_WALLCLOCK", "1");
        std::env::set_var("AVENUE_TRAFFIC_WORKER", if off { "0" } else { "1" });
    }
}

/// The invariants that hold on the wall clock: `check_invariants` also demands two consecutive saves be
/// byte-identical, which only holds in deterministic mode (live automata and timer subfiles advance between saves).
/// The state checks and a save -> reload round trip hold in both. The round trip is not compared field by field
/// (`check_save_reload` does): the land value total ticks on the wall clock between the save and the reload, so
/// here the reloaded city only has to be sane: finite figures and people living in it.
fn check_wallclock_invariants(g: &Game) -> Result<(), String> {
    g.check_state()?;
    g.pause();
    let name = g.k.city_name().ok_or("no city name")?;
    g.k.save_city_now()?;
    g.k.quit_city()?;
    g.reload_city(&name)?;
    g.check_state()?;
    let s = g.snapshot()?;
    let text = format!("{s:?}");
    for bad in ["NaN", "inf"] {
        g.ensure(!text.contains(bad), format!("after the save -> reload: the city snapshot reads {bad}"))?;
    }
    g.ensure(s.lots.population > 0, "after the save -> reload: nobody lives in the city")
}

/// Popups on for a few paused frames after a load, as a player's game has them, then off again.
fn settle_after_load(g: &Game) -> Result<(), String> {
    g.k.exec("SetPopupModalDialogsEnabled true");
    g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
    g.frames(60);
    g.k.exec("SetPopupModalDialogsEnabled false");
    g.pause();
    Ok(())
}

/// The city is alive: people live in it, the traffic simulator has networks and congestion, and no number is
/// NaN or infinite. Returns a text of the figures checked.
fn healthy(g: &Game, when: &str) -> Result<String, String> {
    g.check_state()?;
    let s = g.snapshot()?;
    let text = format!("{s:?}");
    for bad in ["NaN", "inf"] {
        g.ensure(!text.contains(bad), format!("{when}: the city snapshot reads {bad}"))?;
    }
    g.ensure(s.lots.population > 0, format!("{when}: nobody lives in the city"))?;
    g.ensure(!s.traffic.networks.is_empty(), format!("{when}: the traffic simulator has no network rows"))?;
    g.ensure(s.traffic.congestion.nonzero > 0, format!("{when}: no cell shows congestion"))?;
    Ok(format!(
        "population={} buildings={} networks={} congested_cells={}",
        s.lots.population,
        s.lots.building_count,
        s.traffic.networks.len(),
        s.traffic.congestion.nonzero
    ))
}

/// Plays the city live for two months at the fastest speed, saves it and returns the figures read after each month.
fn play_two_months(g: &Game, variant: &str) -> Result<String, String> {
    let worker_wanted = variant == "worker";
    g.ensure(!framework::clock::deterministic(), "the run is deterministic: the worker could not run")?;
    g.ensure(
        av_sim::traffic_simulator::traffic_worker_switch(std::env::var("AVENUE_TRAFFIC_WORKER").ok().as_deref())
            == worker_wanted,
        format!("the worker switch does not match the {variant} variant"),
    )?;
    g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
    settle_after_load(g)?;
    let start = healthy(g, "after the load")?;
    let mut lines = vec![start];
    let date0 = g.date()?.day_number;
    for month in 1..=2 {
        g.run_months(1)?;
        lines.push(healthy(g, &format!("month {month}"))?);
    }
    g.ensure(g.date()?.day_number > date0 + 40, "the simulation clock barely moved")?;
    let path = g.k.save_city_now()?;
    g.ensure(path.exists(), format!("the save {} is missing", path.display()))?;
    lines.push(healthy(g, "after the save")?);
    check_wallclock_invariants(g)?;
    Ok(lines.join("\n"))
}

/// Behaviour: a populated city plays two live months and saves with the trip worker on, and the same city does the
/// same with the kill switch off (trips searched in the game thread); both end with people, traffic networks and
/// congestion, finite numbers and a clean shutdown (the child exits, so a worker thread that never joined would
/// hang or abort the run).
/// Why: port-only; the worker must be an invisible speed-up, and its kill switch a safe way back.
#[test]
fn traffic_worker_runs_multi_month_city_and_matches_kill_switch_cleanly() {
    child::before_boot(live_with_worker_switch);
    let Some(texts) = child::variant_texts(
        concat!(module_path!(), "::traffic_worker_runs_multi_month_city_and_matches_kill_switch_cleanly"),
        &VARIANTS,
        |g: &mut Game, variant: &str| play_two_months(g, variant),
    ) else {
        return;
    };
    // Both runs start from the same city, so their first line (the freshly loaded figures) is the same: the worker
    // changes nothing before the first trip is searched.
    let first = |t: &String| t.lines().next().unwrap_or_default().to_string();
    assert_eq!(first(&texts[0]), first(&texts[1]), "the loaded city differs between the worker and the switch off");
    for (variant, text) in VARIANTS.iter().zip(&texts) {
        assert_eq!(text.lines().count(), 4, "{variant}: expected 4 figure lines, got:\n{text}");
    }
}

/// The road row of the Timbuktu fixture the bulldozer cuts (as in the demolition test).
const ROAD_ROW: Area = Area { x1: 17, z1: 24, x2: 47, z2: 24 };

/// Behaviour: with the worker on and trips in flight, a road row and a built shop are bulldozed with the simulation
/// running (each bump of the world epoch lands while chunks gathered before it wait to be applied), the city runs
/// on, is saved (which finishes the chunk being applied) and quits; the city stays healthy throughout and the
/// process ends without a hang or a panic.
/// Why: port-only; a network change or a save while the worker holds results must neither lose trips nor wedge.
#[test]
fn traffic_worker_survives_bulldoze_and_save_mid_simulation() {
    child::before_boot(live_with_worker_switch);
    child::run(
        concat!(module_path!(), "::traffic_worker_survives_bulldoze_and_save_mid_simulation"),
        |g: &mut Game| -> Result<(), String> {
            g.ensure(!framework::clock::deterministic(), "the run is deterministic: the worker could not run")?;
            g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
            settle_after_load(g)?;
            healthy(g, "after the load")?;

            // Fast speed with frames drawn: trip passes start, the worker gathers and searches in the background.
            g.k.exec("SimSpeedFast");
            g.resume();
            g.frames(120);

            let shop = g
                .city()
                .lots()?
                .into_iter()
                .filter(|l| l.building.is_some() && matches!(l.zone, Zone::ComLow | Zone::ComMedium | Zone::ComHigh))
                .filter(|l| l.rect.0 >= 10 && l.rect.2 <= 100 && l.rect.1 >= 10 && l.rect.3 <= 100)
                .min_by_key(|l| (l.rect.1, l.rect.0));
            let mut targets = vec![("road row", ROAD_ROW)];
            if let Some(l) = shop {
                targets.push(("shop", Area::new(l.rect.0, l.rect.1, l.rect.2, l.rect.3)));
            }
            for (what, area) in targets {
                g.note(format!("demolishing the {what} at {area:?} while trips are in flight"));
                g.show_cells(area.x1 - 3, area.z1 - 3, area.x2 + 3, area.z2 + 3)?;
                bulldoze(g, area)?;
                // Still running: the worker's results gathered before the change reach the apply step after it.
                g.frames(60);
                g.pause();
                g.check_state()?;
                g.resume();
            }
            // run_while only sets the speed (SimSpeedPause is a toggle), so the clock must be running.
            g.k.exec("SimSpeedFast");
            // Settle in the paused state first; run_months unpauses cleanly from there.
            g.pause();
            g.frames(1);
            g.run_months(1)?;
            healthy(g, "a month after the demolitions")?;

            // A save while the simulation runs: the worker's chunk is finished first.
            g.k.exec("SimSpeedFast");
            g.resume();
            g.frames(30);
            let path = g.k.save_city_now()?;
            g.ensure(path.exists(), format!("the save {} is missing", path.display()))?;
            g.pause();
            g.frames(1);
            g.run_days(5)?;
            healthy(g, "after the save")?;

            // Leaving the city cancels and joins the worker; the next city loads and runs.
            let name = g.k.city_name().ok_or("no city name")?;
            g.k.quit_city()?;
            g.reload_city(&name)?;
            settle_after_load(g)?;
            g.run_days(10)?;
            healthy(g, "after the reload")?;
            check_wallclock_invariants(g)
        },
    );
}
