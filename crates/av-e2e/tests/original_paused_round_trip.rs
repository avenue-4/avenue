//! The paused save -> reload -> save of the big city changes only what the original's own round trip changes.
//!
//! The original ran these steps on `scenarios/fixtures/E2E-Big-City-10y.sc4` (evidence in
//! `scenarios/evidence/original-roundtrip/`, two runs with the same list): load the city with popups off and no
//! settle frames, pause, save (A); quit; load the same city by name, pause, run 5 frames, save (B). Its A against B,
//! compared with `av_test::save_records` (object ids, references, CRCs and order masked), changes the records and
//! classes in [`ORIGINAL_CHANGES`]: idle-time work goes on while the simulator is paused (the 24-hour clock, the
//! demand simulator, advisors, automata, lot and prop developers), and the load itself re-rolls state (lot base
//! texture frames). Every other record and class keeps its own bytes, so a change there is the port's.

use std::path::{Path, PathBuf};

use av_e2e::{e2e_test, original};
use av_test::save_records::{BEFORE_AND_AFTER_RELOAD, differences, read_save};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// What the original's own paused round trip changes (`run3.A_vs_B.txt`, `run3.B_vs_C.txt`): the record or class
/// key as the comparison prints it, and its name.
const ORIGINAL_CHANGES: &[(&str, &str)] = &[
    ("record 499b23fe 299b2d1b 00000000", "class directory"),
    ("class 098f964d", "cSC4OccupantManager"),
    ("class 0a413481", "cSC4CivicBuildingSimulator"),
    ("class 0bf606a5", "cSC4MyStreetSim"),
    ("class 2990c1bc", "cSC4WeatherSimulator"),
    ("class 2a5f877d", "cSC4AdvisorCityPlanning"),
    ("class 4a1dbbbf", "cSC4MySim"),
    ("class 4a3ad3e1", "cSC4AdvisorTraffic"),
    ("class 4be372cd", "cSC4AdvisorCitySituations"),
    ("class 6990c1aa", "cSC4TrafficSimulator"),
    ("class 6a1628ba", "cSC4AutomataAttractor"),
    // The original changes it in some runs only: its reload idle phase is not deterministic, and a run whose
    // 24-hour clock idles on reload frame 1 (two clock passes, crossing 06:00) moves the automata generator too.
    ("class 4a1628c5", "cSC4AutomataGenerator"),
    ("class 6a5f8755", "cSC4AdvisorHQ"),
    ("class 8990c12d", "cSC4Demand"),
    ("class 89c48f47", "cSC4PropDeveloper"),
    ("class 8a09f5f4", "cSC4Advice"),
    ("class 8ba98eda", "cSC4Helicopter"),
    ("class 8be3753b", "cSC4CitySituationAdvice"),
    ("class a7e7f929", "cSC424HourClock"),
    ("class a98f9d28", "cSC4WatercraftManager"),
    ("class a98f9d3b", "cSC4VehicleManager"),
    ("class a990bfe0", "cSC4LotDeveloper"),
    ("class a9bc9ab6", "cSC4Occupant"),
    ("class a9bd882d", "cSC4BuildingOccupant"),
    ("class aa371c32", "cSC4RewardAdvice"),
    ("class aa5292d7", "cSC4AdvisorFinance"),
    ("class c97f987c", "cSC4LotBaseTextureOccupant"),
    ("class c98f9d17", "cSC4PedestrianManager"),
    ("class c98f9d4a", "cSC4AircraftManager"),
    ("class c990c034", "cSC4FloraSimulator"),
    ("class ca14ca03", "cSC4AutomataControllerManager"),
    ("class ca2c2a2f", "cSC4AdvisorUtility"),
    ("class e9a6cd3b", "cSC4NetworkLotManager"),
    ("class ea19e825", "cSC4AdvisorSafety"),
    ("class eac937b4", "cSC4Advisor"),
    ("class e9c622d8", "cSC43DRender"),
];

fn repo_root() -> Result<PathBuf, String> {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .and_then(|m| m.ancestors().nth(2).map(Path::to_path_buf))
        .ok_or_else(|| "CARGO_MANIFEST_DIR is not set".to_string())
}

/// The record or class key of a difference line (`record <type> <group> <instance>` or `class <clsid>`), when the
/// line says its own bytes differ; None for a line that only reaches a difference through references.
fn own_change(line: &str) -> Option<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let key = match words.first().copied() {
        Some("record") if words.len() > 3 => {
            if line.contains("own bytes equal") {
                return None;
            }
            format!("record {} {} {}", words[1], words[2], words[3])
        }
        Some("class") if words.len() > 1 => {
            let tail = line.split("own bytes differ in ").nth(1)?;
            let mut n = tail.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
            let (a, b) = (n.next()?, n.next()?);
            if a == "0" && b == "0" {
                return None;
            }
            format!("class {}", words[1])
        }
        _ => return None,
    };
    Some(key)
}

/// Copies the city's save to the test's output folder under `name`.
fn keep(written: &Path, name: &str) -> Result<PathBuf, String> {
    let kept = av_e2e::out_dir("saves").join(name);
    std::fs::copy(written, &kept).map_err(|e| format!("{}: {e}", kept.display()))?;
    Ok(kept)
}

e2e_test!(
    /// Behaviour: the big city loaded, paused and saved, then quit, loaded again, paused, run 5 frames and saved, changes only the records and classes the original's own run of these steps changes (ORIGINAL_CHANGES); every other record and class writes the bytes it wrote before.
    /// Why: the original's paused round trip of this city (scenarios/evidence/original-roundtrip, two runs) keeps every other simulator, occupant and manager byte for byte: Read restores what Write stored, and the idle work that runs while paused touches only those.
    fn paused_round_trip_changes_only_what_the_original_changes(g) {
        let save = original!("cSC4City::SaveCity", "each simulator writes the state its Read restored");
        let root = repo_root()?;
        let dst = g.k.user_dir.join("Regions").join("Timbuktu");
        std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        std::fs::copy(root.join(FIXTURE), dst.join(FILE)).map_err(|e| format!("{FIXTURE}: {e}"))?;
        g.to_region("Timbuktu")?;
        g.k.load_city(CITY)?;
        g.pause();
        let first = keep(&g.k.save_city_now()?, "paused_round_trip.A.sc4")?;
        let name = g.k.city_name().ok_or("no city name")?;
        g.k.quit_city()?;
        g.k.load_city(&name)?;
        g.pause();
        g.frames(5);
        let second = keep(&g.k.save_city_now()?, "paused_round_trip.B.sc4")?;
        g.note(format!("saves kept at {} and {}", first.display(), second.display()));
        let (a, b) = (read_save(&first)?, read_save(&second)?);
        let all = differences(&a, &b, BEFORE_AND_AFTER_RELOAD);
        let port_only: Vec<&String> = all
            .iter()
            .filter(|l| own_change(l).is_some_and(|k| !ORIGINAL_CHANGES.iter().any(|(o, _)| *o == k)))
            .collect();
        g.note(format!("{} differences, {} the original does not make", all.len(), port_only.len()));
        g.ensure(
            port_only.is_empty(),
            format!(
                "{save}: changed in the paused round trip, kept by the original:\n{}",
                port_only.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
            ),
        )?;
        Ok(())
    }
);
