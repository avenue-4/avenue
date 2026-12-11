//! The counts the ORIGINAL wrote into the big city file, read back by the port without running a
//! day (`SUMMARY final` in scenarios/fixtures/E2E-Big-City-10y.result.txt, the same keys
//! `B.summary` reads in scenarios/fixtures/big_city.lua). Only the fields the file stores are
//! compared here; the sim-derived ones (power, water, population flow) are not.

use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// The fixture's regional record puts it on the tile staged as this file name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// The `network <type> <count>` record of the dump.
fn net_count(b: &avenue::city_dump::Block, t: u32) -> Result<i64, String> {
    let line = b.get(&format!("network {t}")).ok_or(format!("no `network {t}` record in the dump"))?;
    line.split(' ').nth(2).and_then(|s| s.parse().ok()).ok_or(format!("bad record {line:?}"))
}

e2e_test!(
    /// Network occupant counts per type, lots per zone class and funds after loading the file equal
    /// the original's own summary at the save: the zone, network and lot managers read back what
    /// they wrote, so nothing is dropped or doubled by the port's Read.
    fn big_city_summary_counts_match_the_original(g) {
        let zone = original!("cSC4ZoneManager::Read", "the zones and lots of the city come from the file");
        let budget = original!("cSC4BudgetSimulator::GetTotalFunds", "the funds are stored in the city file");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        let b = g.dump()?;

        // NETNAME order of big_city.lua: 0 road, 1 rail, 2 highway, 3 street, 4 pipe, 6 avenue,
        // 7 subway, 10 oneway.
        for (t, name, want) in [
            (0, "road", 1910),
            (1, "rail", 42),
            (2, "highway", 98),
            (3, "street", 927),
            (4, "pipe", 2383),
            (6, "avenue", 456),
            (7, "subway", 139),
            (10, "oneway", 14),
        ] {
            let n = net_count(&b, t)?;
            g.ensure(n == want, format!("{zone}: the original counted {want} {name} cells; the port reads {n}"))?;
        }

        // Lots per class from the `lot` records: zone 1-3 residential, 4-6 commercial, 7-9 industrial.
        let (mut r, mut c, mut i) = (0, 0, 0);
        for (k, line) in &b.records {
            if !k.starts_with("lot ") {
                continue;
            }
            let z: i32 = line
                .split(' ')
                .find_map(|f| f.strip_prefix("zone="))
                .and_then(|s| s.parse().ok())
                .ok_or(format!("lot record without zone: {line:?}"))?;
            match z {
                1..=3 => r += 1,
                4..=6 => c += 1,
                7..=9 => i += 1,
                _ => {}
            }
        }
        g.ensure(r == 908, format!("{zone}: the original saved 908 residential lots; the port reads {r}"))?;
        g.ensure(c == 508, format!("{zone}: the original saved 508 commercial lots; the port reads {c}"))?;
        g.ensure(i == 834, format!("{zone}: the original saved 834 industrial lots; the port reads {i}"))?;

        let f = b.funds().ok_or("no funds record")?;
        g.ensure(f == 99_842_321, format!("{budget}: the original saved funds 99842321; the port reads {f}"))
    }
);
