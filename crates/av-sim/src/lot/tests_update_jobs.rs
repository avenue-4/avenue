//! Compares each wealth's rounded job count against the `$` maximum trip capacity, but the three `GetMaxTripCapacity` calls all pass wealth 0, while only the `SetMaxTripCapacity` calls pass 0, 1 and 2.
//! So a `$$` or `$$$` count within 10% of the `$` capacity never writes that wealth's capacity, and the traffic simulator never sets that wealth's commute bit (`0x80`) on the lot's cells.
//! Example: a lot at 7,7 finds a lot at 7,29 only through a `$$`/`$$$` capacity.
//! This quirk is intentionally preserved.
use super::*;
use crate::traffic_simulator::TrafficSimulator;
use av_iface::prelude::ctx;

fn caps_after(jobs: [f32; 3], before: Option<[u32; 3]>) -> [i32; 3] {
    let ts = TrafficSimulator::new();
    ctx().set_traffic_sim(Some(ts.clone() as Rc<dyn TrafficSimulatorInterface>));
    let lot = LotImpl::new_default();
    let holder: Rc<dyn PropertyHolderInterface> = lot.holder.clone();
    if let Some(b) = before {
        for (k, c) in b.into_iter().enumerate() {
            ts.set_max_trip_capacity(Some(&holder), k.trunc::<u32>(), c);
        }
    }
    lot.travel_jobs.set(jobs);
    lot.update_jobs();
    let got = [0, 1, 2].map(|k| ts.get_max_trip_capacity(Some(&holder), k));
    ctx().set_traffic_sim(None);
    got
}

#[test]
fn wealth_close_to_the_dollar_capacity_is_never_written() {
    // $ 100 is written (0 -> 100); $$ 105 and $$$ 95 are compared with the $ capacity as it is
    // after that write (100): 5% apart, so their capacities stay 0 in the original.
    assert_eq!(caps_after([100.0, 105.0, 95.0], None), [100, 0, 0]);
}

#[test]
fn wealth_far_from_the_dollar_capacity_is_written() {
    // $$ 150 is 33% away from the $ 100: written. $$$ 10 is 90% away: written.
    assert_eq!(caps_after([100.0, 150.0, 10.0], None), [100, 150, 10]);
}

#[test]
fn stale_wealth_capacity_is_kept_when_its_count_matches_the_dollar_one() {
    // An older lot with $$ capacity 300: its $$ job count drops to 100, equal to the $
    // capacity, so the original skips the write and keeps the stale 300.
    assert_eq!(caps_after([100.0, 100.0, 100.0], Some([100, 300, 300])), [100, 300, 300]);
}
