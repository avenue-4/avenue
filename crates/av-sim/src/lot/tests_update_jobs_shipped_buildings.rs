//! `UpdateJobs` with the job splits the shipped buildings really have (property 0x27812841, `$`/`$$`/`$$$` entries
//! 0x2010/0x2020/0x2030 of `SimCity_1.dat`): the three buildings whose split puts a high-wealth count within 10% of the
//! `$` count lose that bracket under the original rule, and keep it under the rule `trip_capacity_wealth_source` `[0, 1, 2]` (each wealth reads its own).
use super::*;
use crate::traffic_simulator::TrafficSimulator;
use av_iface::prelude::ctx;
use av_testkit::{Dat, World};

/// Building exemplar type.
const EXEMPLAR: u32 = 0x6534_284a;
/// `CV12x14_urgentcareclinic_0311`: the Medical Clinic.
const CLINIC: (u32, u32) = (0x07bd_df1c, 0x0311_0000);
/// `Up94x94_SolarPowerPlant_1F44`.
const SOLAR: (u32, u32) = (0xc8db_ccba, 0x1f44_0000);
/// `Up64x80_NuclearPowerPlant_1F3F`.
const NUCLEAR: (u32, u32) = (0xc8db_ccba, 0x1f3f_0000);

/// The `$`, `$$` and `$$$` job counts `SimCity_1.dat` gives each building.
const CLINIC_JOBS: [f32; 3] = [1.0, 6.0, 1.0];
const SOLAR_JOBS: [f32; 3] = [10.0, 12.0, 10.0];
const NUCLEAR_JOBS: [f32; 3] = [20.0, 20.0, 8.0];

/// The three trip capacities of a fresh lot after `UpdateJobs` with `jobs`.
fn caps_after(jobs: [f32; 3]) -> [i32; 3] {
    let ts = TrafficSimulator::new();
    ctx().set_traffic_sim(Some(ts.clone() as Rc<dyn TrafficSimulatorInterface>));
    let lot = LotImpl::new_default();
    let holder: Rc<dyn PropertyHolderInterface> = lot.holder.clone();
    lot.travel_jobs.set(jobs);
    lot.update_jobs();
    let got = [0, 1, 2].map(|k| ts.get_max_trip_capacity(Some(&holder), k));
    ctx().set_traffic_sim(None);
    got
}

/// The (`$`, `$$`, `$$$`) entries of the building's 0x27812841 property in `SimCity_1.dat`, as `GetJobs` reads them
/// (pairs of key and count; other keys ignored), and whether the building has the float values property.
fn shipped_jobs(w: &World, (group, instance): (u32, u32)) -> ([f32; 3], bool) {
    let h = w.get_resource::<dyn PropertyHolderInterface>(EXEMPLAR, group, instance).expect("the building exemplar");
    let keys = h.get_property(PROP_JOBS_KEYS).expect("the jobs property");
    let v = keys.get_property_value_mut();
    let pairs = v.uint32_values();
    let mut jobs = [0.0f32; 3];
    for [key, count] in pairs.as_chunks::<2>().0 {
        match key {
            0x2010 => jobs[0] = count.to_f32_lossy(),
            0x2020 => jobs[1] = count.to_f32_lossy(),
            0x2030 => jobs[2] = count.to_f32_lossy(),
            _ => {}
        }
    }
    (jobs, h.get_property(PROP_JOBS_VALUES).is_some())
}

/// Behaviour: the Medical Clinic, the Solar and the Nuclear Power Plant ship the splits 1/6/1, 10/12/10 and 20/20/8,
/// read from the pair list (no float values property overrides them).
/// Why: `LotImpl::GetJobs` takes a civic or utility building's jobs from the 0x2010/0x2020/0x2030 pairs of property
/// 0x27812841 when the building has no 0x27812843 floats; these are the original's data the tests below use.
#[test]
fn the_shipped_buildings_have_these_job_splits() {
    if !Dat::File("SimCity_1.dat").installed() {
        eprintln!("skip: no game data");
        return;
    }
    let w = World::builder().resources(Dat::File("SimCity_1.dat")).dat_readers().build();
    assert_eq!(shipped_jobs(&w, CLINIC), (CLINIC_JOBS, false), "Medical Clinic");
    assert_eq!(shipped_jobs(&w, SOLAR), (SOLAR_JOBS, false), "Solar Power Plant");
    assert_eq!(shipped_jobs(&w, NUCLEAR), (NUCLEAR_JOBS, false), "Nuclear Power Plant");
}

/// Behaviour: under the original rule the Medical Clinic's `$$$` capacity (1) is never written: its lot offers no
/// `$$$` jobs.
/// Why: `LotImpl::UpdateJobs` compares every wealth's count with the `$` capacity (all three
/// `GetMaxTripCapacity` calls pass wealth 0) and writes only when they differ by more than 10%; `$$$` 1 equals the
/// `$` 1 just written.
#[test]
fn original_clinic_loses_its_high_wealth_jobs() {
    assert_eq!(caps_after(CLINIC_JOBS), [1, 6, 0]);
}

/// Behaviour: under the original rule the Solar Power Plant's `$$$` capacity (10) is never written.
/// Why: `$$$` 10 equals the `$` capacity 10, so the 10% test skips it; `$$` 12 is 16.7% away and is written.
#[test]
fn original_solar_plant_loses_its_high_wealth_jobs() {
    assert_eq!(caps_after(SOLAR_JOBS), [10, 12, 0]);
}

/// Behaviour: under the original rule the Nuclear Power Plant's `$$` capacity (20) is never written.
/// Why: `$$` 20 equals the `$` capacity 20 and is skipped; `$$$` 8 is 60% away and is written.
#[test]
fn original_nuclear_plant_loses_its_medium_wealth_jobs() {
    assert_eq!(caps_after(NUCLEAR_JOBS), [20, 0, 8]);
}
