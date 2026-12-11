//! The original's save, read and written back by the port, record by record. The big city in
//! `scenarios/fixtures/E2E-Big-City-10y.sc4` was saved by the retail game. The port loads it, pauses on the frame the
//! city view comes up and saves at once. Records are compared after decompression, so the compressor's choices do
//! not count, and without the bytes that depend on the writing process:
//! - each class stream (group 0x299b2d1b, one record per class) holds its objects as `size u32, CRC u32, id u64,
//!   body`. The id is the object's address in the writing process, and a stream lists its objects in ascending id
//!   order, so the id and the order are per-process. The CRC is the CRC-32 of the id and the body (at most 250000
//!   bytes): it is checked on its own, and comparing the bodies covers the rest;
//! - a reference to another object (`WriteSerializable`) is that object's id followed by its class id. The saves
//!   are compared as object graphs, so a reference counts as the object it reaches, not as its address.
//!
//! Everything else must be equal. The comparison is `av_test::save_records` (shared with the Lua save -> reload ->
//! save invariant).
//!
//! The expected save is the original's own load and immediate save of the fixture, made with the same steps
//! (`scenarios/fixtures/E2E-Big-City-10y.resaved.sc4`; two separate processes of the original write the same records
//! once ids are canonicalised). The fixture itself is no reference: the original does not write it back unchanged
//! (it sets the city's birth date on load, `Init` clears state such as the crime hotspot, the lot base textures
//! re-roll their frame, the weather maps are rebuilt), so every record the original keeps equal must come back
//! byte-equal from the port, and every record it changes must change the same way. A difference a filed bug explains
//! is listed in [`KNOWN`] with that bug until it is fixed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use av_e2e::{Game, e2e_test, original};
use av_test::save_records::{ORIGINAL_AND_PORT, differences, read_save};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// The original's own load and save of [`FIXTURE`], with the steps this test takes.
const GOLDEN: &str = "scenarios/fixtures/E2E-Big-City-10y.resaved.sc4";
/// Differences from the original's own load and save that a filed bug explains, by the start of the report line
/// (`class <class id>` or `record <type> <group> <instance>`), each with its bug. An entry goes when its bug is fixed:
/// the test fails when an entry matches nothing, so a fixed bug cannot leave its exception behind.
const KNOWN: &[(&str, &str)] = &[];

/// The report lines no entry of [`KNOWN`] explains, and the entries that matched. A line whose own bytes are equal
/// and that only reaches a difference through its references counts as explained when some line has its own
/// difference (it reaches that one); alone it is unexplained.
fn unexplained(diff: &[String]) -> (Vec<String>, BTreeSet<&'static str>) {
    let reach_only = |l: &str| {
        l.contains("own bytes equal, its references reach a difference") || l.contains("own bytes differ in 0 vs 0")
    };
    let own: Vec<&String> = diff.iter().filter(|l| !reach_only(l)).collect();
    let mut seen = BTreeSet::new();
    let mut left = Vec::new();
    for l in &own {
        match KNOWN.iter().find(|(prefix, _)| l.starts_with(prefix)) {
            Some((prefix, _)) => {
                seen.insert(*prefix);
            }
            None => left.push((*l).clone()),
        }
    }
    if own.is_empty() {
        left.extend(diff.iter().cloned());
    }
    (left, seen)
}

/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

fn repo_root() -> Result<PathBuf, String> {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .and_then(|m| m.ancestors().nth(2).map(Path::to_path_buf))
        .ok_or_else(|| "CARGO_MANIFEST_DIR is not set".to_string())
}

/// Stages the fixture in the Timbuktu region, opens the city by name and pauses on the frame its view comes up.
fn load_big_city(g: &Game, root: &Path) -> Result<(), String> {
    let dst = g.k.user_dir.join("Regions").join("Timbuktu");
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(root.join(FIXTURE), dst.join(FILE)).map_err(|e| format!("{FIXTURE}: {e}"))?;
    g.to_region("Timbuktu")?;
    g.k.load_city(CITY)?;
    g.pause();
    Ok(())
}

/// The `rand()` state after the original's one draw before its first city load: the draw from the
/// harness's seed 1 (scenarios/evidence/original-rand/, two runs, identical).
const ORIGINAL_RAND_STATE_BEFORE_LOAD: u64 = 33613;

e2e_test!(
    /// Behaviour: on the way to the big city's load, the game makes exactly one `rand()` draw before `LoadCity`, from the harness's seed: the region radio station's first song pick, which leaves the state at 33613.
    /// Why: the original's draw log of this load (scenarios/evidence/original-rand/) shows `DiskRadioStation::OnIdle` drawing once on the region screen, its gap timer having run out on the harness's real clock, then the weather's `Init` drawing second inside `LoadCity`; every iterator start of the load (the temperature one is the 4th draw) follows from that order.
    fn original_one_rand_draw_before_the_first_city_load(g) {
        let root = repo_root()?;
        let dst = g.k.user_dir.join("Regions").join("Timbuktu");
        std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        std::fs::copy(root.join(FIXTURE), dst.join(FILE)).map_err(|e| format!("{FIXTURE}: {e}"))?;
        g.to_region("Timbuktu")?;
        let (state, draws) = framework::libc_rand::e2e_trace_state();
        g.ensure(
            (state, draws) == (ORIGINAL_RAND_STATE_BEFORE_LOAD, 1),
            format!("rand() before LoadCity: state {state} after {draws} draws, the original: {ORIGINAL_RAND_STATE_BEFORE_LOAD} after 1"),
        )?;
        Ok(())
    }
);

e2e_test!(
    /// Behaviour: the big city the original saved, loaded by the port and saved again on the frame its view comes up, gives every record back as the original's own load and save of it does, apart from object ids, references and stream order (the writer's addresses), the thumbnails and the DBPF directory; the only differences allowed are those of [`KNOWN`], each a filed bug.
    /// Why: each simulator's Write stores the state its Read restored plus what the load itself changes; the original's load and immediate save of the same file (runner request R-OSR-1, two processes identical) is that state.
    fn original_save_written_back_byte_for_byte(g) {
        let save = original!("cSC4City::SaveCity", "each simulator writes the state its Read restored and the load changed");
        let root = repo_root()?;
        let expected_path = root.join(GOLDEN);
        g.note(format!("expected save: {}", expected_path.display()));
        load_big_city(g, &root)?;
        let written = g.k.save_city_now()?;
        let kept = av_e2e::out_dir("saves").join("original_save_written_back.sc4");
        std::fs::copy(&written, &kept).map_err(|e| format!("{}: {e}", kept.display()))?;
        g.note(format!("the port's save is kept at {}", kept.display()));
        let (expected, port) = (read_save(&expected_path)?, read_save(&written)?);
        g.ensure(expected.bad_crc.is_empty(), format!("CRC of the expected save: {}", expected.bad_crc.join(", ")))?;
        g.ensure(port.bad_crc.is_empty(), format!("{save}: object CRCs that do not match: {}", port.bad_crc.join(", ")))?;
        let diff = differences(&expected, &port, ORIGINAL_AND_PORT);
        g.note(format!("{} objects in the expected save, {} in the port's, {} differences", expected.objects.len(), port.objects.len(), diff.len()));
        let (left, seen) = unexplained(&diff);
        for (prefix, bug) in KNOWN.iter().filter(|(p, _)| seen.contains(p)) {
            g.note(format!("known difference {prefix}: {bug}"));
        }
        let stale: Vec<String> =
            KNOWN.iter().filter(|(p, _)| !seen.contains(p)).map(|(p, bug)| format!("{p} ({bug})")).collect();
        g.ensure(
            left.is_empty(),
            format!("{save}: differences from the original's save no filed bug explains:\n{}\nall:\n{}", left.join("\n"), diff.join("\n")),
        )?;
        g.ensure(stale.is_empty(), format!("KNOWN entries that no longer differ (bug fixed? remove them): {}", stale.join(", ")))?;
        Ok(())
    }
);
