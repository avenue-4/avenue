//! Tests that the landfill zone follows the landfill developer's tuned values: the decay rate,
//! the monthly decay cap and the monthly take cap per tile.
use super::tests_support::{region, zone_with_heaps};
use super::*;
use crate::landfill_developer as developer;
use av_testkit::World;
use av_testkit::api::{FakePollutionSimulatorInterface, FakeTrafficSimulatorInterface};

/// Sets the developer's tuned values for one test and puts the previous ones back when dropped.
struct Tuned {
    rate: f32,
    take_per_tile: u32,
    decay_cap: u32,
}

impl Tuned {
    fn set(rate: f32, take_per_tile: u32, decay_cap: u32) -> Self {
        let previous = Self {
            rate: developer::landfill_decay_rate(),
            take_per_tile: developer::max_garbage_to_take_per_month_per_tile(),
            decay_cap: developer::max_garbage_to_decay_per_month_per_zone(),
        };
        Self::apply(rate, take_per_tile, decay_cap);
        previous
    }

    fn apply(rate: f32, take_per_tile: u32, decay_cap: u32) {
        developer::set_landfill_decay_rate(rate);
        developer::set_max_garbage_to_take_per_month_per_tile(take_per_tile);
        developer::set_max_garbage_to_decay_per_month_per_zone(decay_cap);
    }
}

impl Drop for Tuned {
    fn drop(&mut self) {
        Self::apply(self.rate, self.take_per_tile, self.decay_cap);
    }
}

/// A traffic simulator that reports one subnetwork holding occupants, so the zone is connected.
struct Connected;
impl framework::Object for Connected {}
impl FakeTrafficSimulatorInterface for Connected {
    fn get_subnetworks_in_region(&self, _cell_region: &CellRegion<i32>, out: &mut Vec<u32>) {
        out.push(0);
    }
    fn get_occupant_count_for_all_subnetworks(&self, _value: u32, out: &mut Vec<u32>) {
        out.clear();
        out.push(1);
    }
}

/// A pollution simulator that accepts the zone's garbage reports.
struct Pollution;
impl framework::Object for Pollution {}
impl FakePollutionSimulatorInterface for Pollution {
    fn add_to_garbage_supply(&self, _value: i32) {}
    fn garbage_put_in_landfill(&self, _value: i32) {}
}

/// Behaviour: a heap decays at the developer's tuned rate. Why: the original's heap decay reads the decay rate the landfill developer takes from its tuning exemplar (0.07 in the shipped data).
#[test]
fn decay_follows_the_tuned_rate() {
    let _t = Tuned::set(0.07, 5000, 3000);
    let mut h = GarbageHeap { garbage: 1000, ..Default::default() };
    assert_eq!(h.decay_garbage(), 70);
    assert_eq!(h.garbage, 930);
}

/// Behaviour: the monthly decay stops at the developer's tuned cap. Why: the original clamps the decay to the cap read from the landfill developer's tuning exemplar (1500 in the shipped data).
#[test]
fn decay_follows_the_tuned_cap() {
    let _t = Tuned::set(0.07, 5000, 1500);
    let mut h = GarbageHeap { garbage: 100_000, ..Default::default() };
    assert_eq!(h.decay_garbage(), 1500);
    assert_eq!(h.garbage, 98_500);
}

/// Behaviour: a connected zone takes at most the tuned amount per tile in a month. Why: the original multiplies the zone's cell count by the per-tile maximum the landfill developer reads from its tuning exemplar.
#[test]
fn monthly_take_follows_the_tuned_per_tile_cap() {
    let _t = Tuned::set(0.1, 100, 3000);
    let _w = World::builder().traffic_sim(Rc::new(Connected)).build();
    let mut z = zone_with_heaps(&region(0, 0, 1, 1, &[(0, 0), (0, 1)]), &[(100_000, 0)]);
    z.pollution = Some(Rc::new(Pollution));
    z.cell_count = 2;
    z.cell_count_dirty = false;
    // The heap goes from empty to holding garbage; marking it full beforehand keeps its tiles untouched.
    z.heaps[0].full = true;
    let mut garbage = 10_000;
    z.update_zone(&mut garbage);
    assert_eq!(z.heaps[0].garbage, 200);
    assert_eq!(garbage, 9_800);
}
