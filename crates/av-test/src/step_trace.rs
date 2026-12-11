//! The per-step trace of the deterministic mode (`SC4TEST_TRACE_READS=<file>`): one `T` line right
//! before each simulation step, the line the original's test library logs before each step under
//! `SC4E2E_TRACE=1` (av_e2e.c `trace_step`), so the two traces show the first step where the runs
//! part: the clock reads so far, the date and the hour counters, the occupant count, the funds, a
//! hash of the demand map and of twelve simulation grids, then the two process-wide generators of
//! the C libraries, which no dump shows: `rand()` (its state and calls since the takeover) and
//! libc++'s `random_shuffle` engine (`__rs_g`, its outputs drawn since the process started).
//!
//! `T <step> reads=<n> day=<jday> min=<n> hour=<n> occ=<n> funds=<n> dem=<hex4> grids <hex4 x12>
//! rand=<state>/<calls> rsg=<draws>`
//!
//! The original's line has the same fields in the same order, with the hashes of its `Random`
//! statics (`rng ...`) between the grids and `rand=`.

use std::ffi::c_void;
use std::rc::Rc;

use av_iface::app::CityInterface;
use av_iface::lib_api::OccupantInterface;
use av_iface::prelude::ctx;
use av_iface::sim::PollutionSimulator_PollutionType;
use avenue::city_dump::{FNV_INIT, fnv, grid_hash};

/// The low 16 bits of a hash, as the original's trace writes them (`%04x`).
fn hex4(h: u64) -> String {
    format!("{:04x}", h & 0xffff)
}

fn count_occupant(_: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
    // SAFETY: ctx is the &mut i64 `line` passes to IterateOccupants, alive for the call.
    unsafe { *ctx.cast::<i64>() += 1 };
    true
}

/// The twelve grids of the original's trace, in its order: crime, pollution 0 to 2, intrinsic and
/// total land value, water, power, traffic (air, congestion, trip length) and zones.
fn grid_hashes(city: &dyn CityInterface) -> Vec<u64> {
    let mut h = Vec::with_capacity(12);
    h.push(city.get_crime_simulator().map_or(0, |c| grid_hash(c.get_crime_grid().as_ref())));
    let pol = city.get_pollution_simulator();
    for t in 0..3u32 {
        let g = pol.as_ref().and_then(|p| p.get_pollution_grid(PollutionSimulator_PollutionType(t)));
        h.push(grid_hash(g.as_ref()));
    }
    let lv = city.get_land_value_simulator();
    h.push(grid_hash(lv.as_ref().and_then(|l| l.get_intrinsic_land_value_map()).as_ref()));
    h.push(grid_hash(lv.as_ref().and_then(|l| l.get_total_land_value_map()).as_ref()));
    h.push(grid_hash(city.get_plumbing_simulator().and_then(|p| p.get_watered_grid()).as_ref()));
    h.push(grid_hash(city.get_power_simulator().and_then(|p| p.get_powered_grid()).as_ref()));
    let tr = city.get_traffic_simulator();
    h.push(grid_hash(tr.as_ref().and_then(|t| t.get_air_polluting_traffic_map()).as_ref()));
    h.push(grid_hash(tr.as_ref().and_then(|t| t.get_congestion_map()).as_ref()));
    h.push(grid_hash(tr.as_ref().and_then(|t| t.get_trip_length_map()).as_ref()));
    h.push(grid_hash(city.get_zone_manager().and_then(|z| z.get_zone_grid()).as_ref()));
    h
}

/// FNV of the supply and demand values of every demand, in map key order.
fn demand_hash(city: &dyn CityInterface) -> u64 {
    let mut h = FNV_INIT;
    if let Some(dem) = city.get_demand_simulator()
        && let Some(ds) = av_sim::demand_simulator::DemandSimulator::concrete(&dem)
    {
        for d in ds.demands.borrow().values() {
            h = fnv(h, &d.query_supply_value().to_le_bytes());
            h = fnv(h, &d.query_demand_value().to_le_bytes());
        }
    }
    h
}

/// The `T` line of step `step` (no trailing newline); None without a city.
pub fn line(step: u64) -> Option<String> {
    let city = ctx().try_city()?;
    let sim = city.get_simulator();
    let day = sim.as_ref().map_or(0, |s| s.get_sim_date_number());
    let (min, hour) = av_ui::simulator::Simulator::current().map_or((0, 0), |s| {
        let (data, _, _) = s.interval_state();
        (data[2], data[3])
    });
    let mut occ = 0i64;
    if let Some(om) = city.get_occupant_manager() {
        om.iterate_occupants(count_occupant, (&raw mut occ).cast::<c_void>(), None, None, 0);
    }
    let funds = city.get_budget_simulator().map_or(0, |b| b.get_total_funds());
    let grids: Vec<String> = grid_hashes(&*city).into_iter().map(hex4).collect();
    let (rand_state, rand_calls) = framework::libc_rand::e2e_trace_state();
    Some(format!(
        "T {step} reads={} day={day} min={min} hour={hour} occ={occ} funds={funds} dem={} grids {} rand={rand_state}/{rand_calls} rsg={}",
        framework::clock::step_reads(),
        hex4(demand_hash(&*city)),
        grids.join(" "),
        framework::libcxx::rs_default_draws()
    ))
}

/// Appends a `T` line to `path` before every step from now on (the kernel's boot, when
/// `SC4TEST_TRACE_READS` is set).
pub fn install(path: std::path::PathBuf) {
    av_ui::simulator::e2e::set_before_step(Some(Rc::new(move |step| {
        use std::io::Write;
        let Some(l) = line(step) else { return };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{l}");
        }
    })));
}

/// Stops the trace [`install`] started.
pub fn uninstall() {
    av_ui::simulator::e2e::set_before_step(None);
}

/// The leading fields of a `T` line both runs of the original agree on, so a run of the port must too: the step
/// number, the clock reads so far, the day, the minute and hour counters, the occupant count and the funds. (The
/// demand and grid hashes after them differ between two runs of the original.)
pub const COMPARED_FIELDS: [&str; 8] = ["T", "step", "reads", "day", "min", "hour", "occ", "funds"];

/// Compares the port's `T` lines with the original's, field by field over [`COMPARED_FIELDS`]: the number of
/// steps both made, or the first step and field that differ (a different number of steps, which a different
/// number of steps per game day gives, shows as the first line whose day or reads part).
pub fn compare_with_original(port: &str, original: &str) -> Result<usize, String> {
    let lines = |t: &str| -> Vec<String> { t.lines().filter(|l| l.starts_with("T ")).map(str::to_string).collect() };
    let (p, o) = (lines(port), lines(original));
    for (i, (a, b)) in p.iter().zip(&o).enumerate() {
        let (fa, fb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
        for (k, name) in COMPARED_FIELDS.iter().enumerate() {
            if fa.get(k) != fb.get(k) {
                return Err(format!(
                    "line {} ({name}): port `{}` vs original `{}`",
                    i + 1,
                    fa.get(..COMPARED_FIELDS.len().min(fa.len())).unwrap_or_default().join(" "),
                    fb.get(..COMPARED_FIELDS.len().min(fb.len())).unwrap_or_default().join(" ")
                ));
            }
        }
    }
    if p.len() != o.len() {
        return Err(format!("the port made {} steps, the original {}", p.len(), o.len()));
    }
    Ok(p.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = "T 0 reads=4163 day=2451547 min=0 hour=24 occ=659 funds=500000 dem=d9cc grids 7325\n\
                            T 1 reads=4254 day=2451547 min=0 hour=24 occ=659 funds=500000 dem=d9cc grids 7325\n\
                            T 2 reads=4397 day=2451548 min=0 hour=0 occ=660 funds=499990 dem=d9cc grids 7325\n";

    /// Behaviour: the port's trace passes when every step agrees with the original's on the compared fields, even
    /// with other demand and grid hashes and the port's extra `rand`/`rsg` columns. Why: two runs of the original
    /// (scenarios/evidence/original-steps) agree on step, reads, day, min, hour, occ and funds but not on `dem` and
    /// some grid hashes, and its trace has no `rand`/`rsg` columns.
    #[test]
    fn a_trace_equal_on_the_compared_fields_passes() {
        let port = ORIGINAL.replace("dem=d9cc", "dem=0000").replace("7325", "7325 rand=1/2 rsg=0");
        assert_eq!(compare_with_original(&port, ORIGINAL), Ok(3));
    }

    /// Behaviour: a different value of any compared field, or a different number of steps, fails and names the
    /// first line and field. Why: the original's harness logs one `T` line before each simulation step
    /// (av_e2e.c `trace_step`), so a step more or fewer per game day, one clock read more, or a day, hour,
    /// occupant or funds drift is a divergence from the original's run.
    #[test]
    fn any_drift_of_a_compared_field_or_the_step_count_fails() {
        for (from, to, field) in [
            ("reads=4254", "reads=4255", "reads"),
            ("day=2451548", "day=2451547", "day"),
            ("min=0 hour=0", "min=1 hour=0", "min"),
            ("hour=0 occ", "hour=24 occ", "hour"),
            ("occ=660", "occ=661", "occ"),
            ("funds=499990", "funds=499991", "funds"),
        ] {
            let port = ORIGINAL.replace(from, to);
            let err = compare_with_original(&port, ORIGINAL).expect_err(field);
            assert!(err.contains(&format!("({field})")), "{field}: {err}");
        }
        let fewer: String = ORIGINAL.lines().take(2).flat_map(|l| [l, "\n"]).collect();
        let err = compare_with_original(&fewer, ORIGINAL).expect_err("fewer steps");
        assert!(err.contains("2 steps, the original 3"), "{err}");
        let more = format!("{ORIGINAL}T 3 reads=4400 day=2451548 min=0 hour=0 occ=660 funds=499990\n");
        assert!(compare_with_original(&more, ORIGINAL).is_err());
    }

    /// Behaviour: the hash fields keep the low 16 bits in four lowercase hex digits. Why: the
    /// original's trace prints `(unsigned)(h & 0xffff)` with `%04x`.
    #[test]
    fn hashes_print_their_low_16_bits() {
        assert_eq!(hex4(0xcbf2_9ce4_8422_2325), "2325");
        assert_eq!(hex4(0xa), "000a");
        assert_eq!(hex4(u64::MAX), "ffff");
    }
}
