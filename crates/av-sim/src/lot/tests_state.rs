//! Lot state, flags, population bookkeeping and save round trip, with no services installed.
use super::*;
use crate::traffic_simulator::TrafficSimulator;
use av_testkit::ram::RamSegment;

type Pops = Vec<BTreeMap<u32, u16>>;

fn dev(t: u32) -> BuildingDevelopmentSimulator_DeveloperType {
    BuildingDevelopmentSimulator_DeveloperType(t)
}

fn lot_with_pops(maps: &[&[(u32, u16)]]) -> Rc<LotImpl> {
    let lot = LotImpl::new_default();
    let pops: Pops = maps.iter().map(|m| m.iter().copied().collect()).collect();
    *lot.populations_mut() = pops;
    lot
}

/// Behaviour: a default lot is all zeros except the traffic random, which waits at 255. Why: the original constructor zeroes every field and marks the random as not drawn yet.
#[test]
fn default_lot_is_zeroed_with_random_unset() {
    let lot = LotImpl::new_default();
    assert_eq!(lot.get_flags(), 0);
    assert_eq!(lot.get_facing(), 0);
    assert_eq!(lot.get_zone_type(), 0);
    assert_eq!(lot.get_state(), Lot_HabitationState(0));
    assert_eq!(lot.get_condition(), Lot_BuildingCondition(0));
    assert_eq!(lot.traffic_random(), 255);
    assert!(!lot.is_initialized());
    assert!(lot.get_unit().is_none());
    assert!(lot.get_lot_configuration().is_none());
    assert!(lot.get_travel_designate().is_none());
}

/// Behaviour: the flags byte is kept as given and only its low byte survives. Why: the original stores a single byte.
#[test]
fn flags_keep_only_the_low_byte() {
    let lot = LotImpl::new_default();
    lot.set_flags(0x138);
    assert_eq!(lot.get_flags(), 0x38);
}

/// Behaviour: marking a lot historical sets bit 5 and keeps the other bits; clearing removes only that bit. Why: the original ORs 0x20 in or ANDs 0xdf.
#[test]
fn historical_toggles_only_bit_five() {
    let lot = LotImpl::new_default();
    lot.set_flags(0x1a);
    assert!(!lot.is_historical());
    lot.set_historical(true);
    assert!(lot.is_historical());
    assert_eq!(lot.get_flags(), 0x3a);
    lot.set_historical(false);
    assert!(!lot.is_historical());
    assert_eq!(lot.get_flags(), 0x1a);
}

/// Behaviour: the power-needed question reads bit 3 and the has-power question reads bit 4. Why: the original masks 0x08 and 0x10 of the flags byte.
#[test]
fn power_questions_read_their_own_bits() {
    let lot = LotImpl::new_default();
    lot.set_flags(0x08);
    assert!(lot.get_needs_power());
    assert!(!lot.get_has_power());
    lot.set_flags(0x10);
    assert!(!lot.get_needs_power());
    assert!(lot.get_has_power());
}

/// Behaviour: `set_has_power` sets and clears bit 4 and leaves the rest alone. Why: the original ORs 0x10 or ANDs 0xef.
#[test]
fn has_power_set_and_clear_keep_other_bits() {
    let lot = LotImpl::new_default();
    lot.set_flags(0x48);
    lot.set_has_power(true);
    assert_eq!(lot.get_flags(), 0x58);
    lot.set_has_power(false);
    assert_eq!(lot.get_flags(), 0x48);
}

/// Behaviour: the vertices-locked flag is bit 6, set and cleared on its own. Why: the original ORs 0x40 or ANDs 0xbf.
#[test]
fn vertices_locked_set_and_clear_keep_other_bits() {
    let lot = LotImpl::new_default();
    lot.set_flags(0x38);
    assert!(!lot.get_vertices_are_locked());
    lot.set_vertices_are_locked(true);
    assert!(lot.get_vertices_are_locked());
    assert_eq!(lot.get_flags(), 0x78);
    lot.set_vertices_are_locked(false);
    assert_eq!(lot.get_flags(), 0x38);
}

/// Behaviour: setting a flag that is already set changes nothing. Why: the original ORs the bit in, so repeating it is harmless.
#[test]
fn setting_a_set_flag_twice_is_idempotent() {
    let lot = LotImpl::new_default();
    lot.set_has_power(true);
    lot.set_has_power(true);
    lot.set_historical(true);
    lot.set_historical(true);
    assert_eq!(lot.get_flags(), 0x30);
}

/// Behaviour: only habitation state 3 counts as livable. Why: the original compares the state byte with 3.
#[test]
fn livable_only_in_state_three() {
    let lot = LotImpl::new_default();
    for s in 0..=8u8 {
        lot.put_state(s);
        assert_eq!(lot.is_in_livable_state(), s == 3, "state {s}");
    }
}

/// Behaviour: a lot has capacity in states 2 and 3 only. Why: the original tests the state with the low bit masked off against 2.
#[test]
fn capacity_in_states_two_and_three() {
    let lot = LotImpl::new_default();
    for s in 0..=8u8 {
        lot.put_state(s);
        assert_eq!(lot.has_capacity(), s == 2 || s == 3, "state {s}");
    }
}

/// Behaviour: a lot can be demolished in states 2, 3, 4 and 6. Why: the original accepts the three states from 2 up, plus 6.
#[test]
fn demolishable_states() {
    let lot = LotImpl::new_default();
    for s in 0..=8u8 {
        lot.put_state(s);
        assert_eq!(lot.is_in_demolishable_state(), matches!(s, 2..=4 | 6), "state {s}");
    }
}

/// Behaviour: state 255 and 0 are not demolishable even though the arithmetic wraps. Why: the original subtracts 2 in a byte and compares below 3.
#[test]
fn extreme_states_are_not_demolishable() {
    let lot = LotImpl::new_default();
    lot.put_state(0);
    assert!(!lot.is_in_demolishable_state());
    lot.put_state(1);
    assert!(!lot.is_in_demolishable_state());
    lot.put_state(255);
    assert!(!lot.is_in_demolishable_state());
}

/// Behaviour: state, condition, wealth and vacate reason read back what is stored. Why: the original returns the stored bytes unchanged.
#[test]
fn simple_accessors_read_stored_bytes() {
    let lot = LotImpl::new_default();
    lot.put_state(4);
    lot.put_condition(2);
    lot.put_wealth(3);
    lot.put_vacate_reason(5);
    assert_eq!(lot.get_state(), Lot_HabitationState(4));
    assert_eq!(lot.get_condition(), Lot_BuildingCondition(2));
    assert_eq!(lot.get_occupant_wealth(), BuildingOccupant_WealthType(3));
    assert_eq!(lot.get_vacate_reason().0, 5);
}

/// Behaviour: the facing keeps only its low byte. Why: the original stores one byte.
#[test]
fn facing_keeps_low_byte() {
    let lot = LotImpl::new_default();
    lot.set_facing(0x103);
    assert_eq!(lot.get_facing(), 3);
}

/// Behaviour: setting the building type clears the primary occupant's wealth. Why: the original writes the type and zeroes the wealth byte next to it.
#[test]
fn set_building_type_clears_wealth() {
    let lot = LotImpl::new_default();
    lot.put_wealth(2);
    lot.set_building_type(0x1234);
    assert_eq!(lot.get_building_type(false), 0x1234);
    assert_eq!(lot.get_occupant_wealth(), BuildingOccupant_WealthType(0));
}

/// Behaviour: with a stored type the configuration is not consulted, and with neither a type nor a configuration the answer is 0. Why: the original only falls back to the configuration when the type is 0 and the caller asked for it.
#[test]
fn building_type_without_configuration_is_zero() {
    let lot = LotImpl::new_default();
    assert_eq!(lot.get_building_type(true), 0);
    assert_eq!(lot.get_building_type(false), 0);
    lot.set_building_type(77);
    assert_eq!(lot.get_building_type(true), 77);
}

/// Behaviour: the bounding rect reports the stored cells inclusively. Why: the original widens the four bytes into the rect.
#[test]
fn bounding_rect_reports_stored_cells() {
    let lot = LotImpl::new_default();
    lot.put_rect([3, 4, 200, 255]);
    let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
    lot.get_bounding_rect(&mut r);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (3, 4, 200, 255));
}

/// Behaviour: the lot centre is the midpoint between the near edge and the far edge of the cells, 16 metres per cell, with the altitude as height. Why: the original averages x1*16 and x2*16+16.
#[test]
fn center_is_midpoint_of_edges() {
    let lot = LotImpl::new_default();
    lot.put_rect([2, 4, 5, 5]);
    lot.put_altitude(12.5);
    let mut c = [0.0f32; 3];
    lot.get_center(&mut c);
    assert_eq!(c, [(32.0 + 96.0) / 2.0, 12.5, (64.0 + 96.0) / 2.0]);
}

/// Behaviour: a one-cell lot at the map's far corner has its centre inside that cell. Why: the original computes 255*16+16 as an int, so there is no byte overflow.
#[test]
fn center_of_last_cell_does_not_overflow() {
    let lot = LotImpl::new_default();
    lot.put_rect([255, 255, 255, 255]);
    let mut c = [0.0f32; 3];
    lot.get_center(&mut c);
    assert_eq!(c[0], 4088.0);
    assert_eq!(c[2], 4088.0);
}

/// Behaviour: location and size are reported as stored. Why: the original widens the stored bytes.
#[test]
fn location_and_size_report_stored_values() {
    let lot = LotImpl::new_default();
    lot.put_location([250, 7]);
    lot.put_size([4, 6]);
    let (mut x, mut z) = (0, 0);
    lot.get_location(&mut x, &mut z);
    assert_eq!((x, z), (250, 7));
    let (mut w, mut d) = (0u8, 0u8);
    lot.get_size(&mut w, &mut d);
    assert_eq!((w, d), (4, 6));
}

/// Behaviour: the population of a developer type sums its value over every population map. Why: the original walks all maps and adds the entry when present.
#[test]
fn population_sums_over_maps() {
    let lot = lot_with_pops(&[&[(0x1000, 10), (0x2000, 3)], &[(0x1000, 5)], &[]]);
    assert_eq!(lot.get_population(dev(0x1000)), 15);
    assert_eq!(lot.get_population(dev(0x2000)), 3);
}

/// Behaviour: an unknown developer type has population 0. Why: the original only adds entries it finds.
#[test]
fn population_of_unknown_type_is_zero() {
    let lot = lot_with_pops(&[&[(0x1000, 10)]]);
    assert_eq!(lot.get_population(dev(0x9999)), 0);
}

/// Behaviour: a lot without maps has population 0 for every type. Why: the original loop does not run.
#[test]
fn population_of_empty_lot_is_zero() {
    let lot = LotImpl::new_default();
    assert_eq!(lot.get_population(dev(0x1000)), 0);
}

/// Behaviour: the population sum wraps at 16 bits. Why: the original accumulates in an unsigned short.
#[test]
fn population_sum_wraps_at_sixteen_bits() {
    let lot = lot_with_pops(&[&[(1, 60000)], &[(1, 10000)]]);
    assert_eq!(lot.get_population(dev(1)), 4464);
}

/// Behaviour: `get_populations` returns a copy of the maps in order. Why: the original hands out the list of maps.
#[test]
fn populations_come_back_in_order() {
    let lot = lot_with_pops(&[&[(1, 2)], &[(3, 4)]]);
    let got = lot.get_populations();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0][&1], 2);
    assert_eq!(got[1][&3], 4);
}

/// Behaviour: travel population is read from its own map and is 0 for a missing type. Why: the original looks the key up in the travel map and returns 0 when absent.
#[test]
fn travel_population_lookup() {
    let lot = LotImpl::new_default();
    lot.travel_populations_mut().insert(0x1000, 42);
    assert_eq!(lot.get_travel_population(dev(0x1000)), 42);
    assert_eq!(lot.get_travel_population(dev(0x2000)), 0);
}

/// Behaviour: travel jobs are read for wealth 1 to 3 and any other wealth gives 0. Why: the original switches on the wealth and returns 0 by default.
#[test]
fn travel_jobs_by_wealth() {
    let lot = LotImpl::new_default();
    lot.travel_jobs.set([10.0, 20.0, 30.0]);
    let w = BuildingOccupant_WealthType;
    assert_eq!(lot.get_travel_jobs(w(0)), 0.0);
    assert_eq!(lot.get_travel_jobs(w(1)), 10.0);
    assert_eq!(lot.get_travel_jobs(w(2)), 20.0);
    assert_eq!(lot.get_travel_jobs(w(3)), 30.0);
    assert_eq!(lot.get_travel_jobs(w(4)), 0.0);
}

/// Behaviour: resetting the travel population empties the map and the travel jobs. Why: the original clears both, then recomputes the job capacity.
#[test]
fn reset_travel_population_clears_travel_state() {
    let ts = TrafficSimulator::new();
    ctx().set_traffic_sim(Some(ts as Rc<dyn TrafficSimulatorInterface>));
    let lot = LotImpl::new_default();
    lot.travel_populations_mut().insert(1, 9);
    lot.travel_jobs.set([5.0, 6.0, 7.0]);
    lot.reset_travel_population();
    ctx().set_traffic_sim(None);
    assert!(lot.travel_populations().is_empty());
    assert_eq!(lot.travel_jobs.get(), [0.0; 3]);
}

/// Behaviour: the travel designate can be set, read back and cleared. Why: the original stores the pointer and swaps references.
#[test]
fn travel_designate_set_and_clear() {
    let lot = LotImpl::new_default();
    let other: Rc<dyn LotInterface> = LotImpl::new_default();
    lot.set_travel_designate(Some(&other));
    assert!(Rc::ptr_eq(&lot.get_travel_designate().unwrap(), &other));
    lot.set_travel_designate(Some(&other));
    assert!(Rc::ptr_eq(&lot.get_travel_designate().unwrap(), &other));
    lot.set_travel_designate(None);
    assert!(lot.get_travel_designate().is_none());
}

/// Behaviour: shutting down a lot that was never initialised does nothing and succeeds. Why: the original returns early when the initialised byte is 0.
#[test]
fn shutdown_of_uninitialised_lot_keeps_populations() {
    let lot = lot_with_pops(&[&[(1, 2)]]);
    assert!(lot.shutdown());
    assert_eq!(lot.get_population(dev(1)), 2);
}

/// Behaviour: shutting down an initialised lot clears the populations, the travel map and the designate, and marks it uninitialised. Why: the original resets all of them in Shutdown.
#[test]
fn shutdown_clears_populations_and_travel_state() {
    let lot = lot_with_pops(&[&[(1, 2)]]);
    lot.put_initialized(1);
    lot.travel_populations_mut().insert(1, 1);
    let other: Rc<dyn LotInterface> = LotImpl::new_default();
    lot.set_travel_designate(Some(&other));
    assert!(lot.shutdown());
    assert!(!lot.is_initialized());
    assert!(lot.get_populations().is_empty());
    assert!(lot.travel_populations().is_empty());
    assert!(lot.get_travel_designate().is_none());
}

/// Behaviour: a copy carries the lot's plain state but not its unit, designate or trips. Why: the original copy constructor copies the fields and leaves those links empty.
#[test]
fn copy_carries_state_but_not_links() {
    let lot = LotImpl::new_default();
    lot.put_rect([1, 2, 3, 4]);
    lot.put_flags(0x38);
    lot.put_state(3);
    lot.put_wealth(2);
    lot.put_building_type(99);
    lot.put_traffic_random(17);
    lot.travel_jobs.set([1.0, 2.0, 3.0]);
    *lot.populations_mut() = vec![[(1u32, 5u16)].into_iter().collect()];
    let other: Rc<dyn LotInterface> = LotImpl::new_default();
    lot.set_travel_designate(Some(&other));
    let c = LotImpl::new_copy(&lot);
    assert_eq!(c.rect(), [1, 2, 3, 4]);
    assert_eq!(c.get_flags(), 0x38);
    assert_eq!(c.get_state(), Lot_HabitationState(3));
    assert_eq!(c.get_building_type(false), 99);
    assert_eq!(c.traffic_random(), 17);
    assert_eq!(c.travel_jobs.get(), [1.0, 2.0, 3.0]);
    assert_eq!(c.get_population(dev(1)), 5);
    assert!(c.get_travel_designate().is_none());
    assert!(c.get_unit().is_none());
}

fn filled_lot() -> Rc<LotImpl> {
    let lot = lot_with_pops(&[&[(0x1000, 7), (0x2000, 9)], &[(0x3000, 1)]]);
    lot.put_rect([10, 20, 12, 21]);
    lot.put_location([12, 20]);
    lot.put_size([3, 2]);
    lot.put_facing(2);
    lot.put_flags(0x38);
    lot.put_altitude(41.5);
    lot.put_slope(1.5);
    lot.put_slope_at_construction(2.5);
    lot.put_state(3);
    lot.put_condition(1);
    lot.put_zone_type(5);
    lot.put_wealth(2);
    lot.put_state_change_day(123_456);
    lot.put_building_type(0xabcd);
    lot.put_vacate_reason(4);
    lot.travel_populations_mut().insert(0x1000, 3);
    lot.travel_jobs.set([1.0, 2.0, 3.0]);
    lot.put_traffic_random(42);
    lot
}

/// Behaviour: a lot read from a save counts as initialised and keeps its configuration id for Init. Why: the original read sets the initialised byte first.
#[test]
fn read_marks_lot_initialised() {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled_lot(), 1, 2, 3));
    let back = LotImpl::new_default();
    assert!(!back.is_initialized());
    assert!(seg.read(&*back, 1, 2, 3));
    assert!(back.is_initialized());
    assert_eq!(back.lot_configuration_id(), 0);
}

/// Behaviour: a record with a version above the newest is refused. Why: the original rejects versions above 8.
#[test]
fn newer_version_is_rejected() {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, vec![9, 0, 0, 0, 0, 0]);
    let lot = LotImpl::new_default();
    assert!(!seg.read(&*lot, 1, 2, 3));
}

/// Behaviour: the saved record starts with version 8. Why: the original writes version 8 first, as a 16-bit value.
#[test]
fn record_starts_with_version_eight() {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled_lot(), 1, 2, 3));
    let rec = seg.record(1, 2, 3).unwrap();
    assert_eq!(&rec[..2], &[8, 0]);
}

/// The bytes the original's lot Write produces for `filled_lot()`, field by field (little endian).
fn golden_lot_record() -> Vec<u8> {
    let mut e = Vec::new();
    e.extend_from_slice(&8u16.to_le_bytes()); // version
    e.extend_from_slice(&0u32.to_le_bytes()); // lot configuration id (no configuration)
    e.push(0x38); // flags byte
    e.extend_from_slice(&[10, 20, 12, 21]); // rect, one byte per coordinate
    e.extend_from_slice(&[12, 20]); // location x, z
    e.extend_from_slice(&41.5f32.to_le_bytes()); // altitude
    e.extend_from_slice(&2.5f32.to_le_bytes()); // slope at construction (written before the slope)
    e.extend_from_slice(&1.5f32.to_le_bytes()); // slope
    e.extend_from_slice(&[3, 2]); // size x, z
    e.push(2); // facing
    e.push(3); // state
    e.push(1); // condition
    e.push(5); // zone type
    e.push(2); // wealth
    e.extend_from_slice(&123_456u32.to_le_bytes()); // state change day (low half of the packed qword)
    e.extend_from_slice(&0xabcdu32.to_le_bytes()); // building type (high half of the same qword)
    e.push(4); // vacate reason (the eighth byte of the packed array, written after the two halves)
    e.extend_from_slice(&0u32.to_le_bytes()); // business unit: null object
    e.extend_from_slice(&0u32.to_le_bytes()); // travel designate: null object
    e.push(2); // number of population maps
    e.push(2); // first map: entry count
    e.extend_from_slice(&0x1000u32.to_le_bytes());
    e.extend_from_slice(&7u16.to_le_bytes());
    e.extend_from_slice(&0x2000u32.to_le_bytes());
    e.extend_from_slice(&9u16.to_le_bytes());
    e.push(1); // second map: entry count
    e.extend_from_slice(&0x3000u32.to_le_bytes());
    e.extend_from_slice(&1u16.to_le_bytes());
    e.push(1); // travel population map: entry count
    e.extend_from_slice(&0x1000u32.to_le_bytes());
    e.extend_from_slice(&3u16.to_le_bytes());
    for j in [1.0f32, 2.0, 3.0] {
        e.extend_from_slice(&j.to_le_bytes()); // travel jobs
    }
    e.extend_from_slice(&2u16.to_le_bytes()); // property holder version
    e.extend_from_slice(&0u32.to_le_bytes()); // property holder: no properties
    e.extend_from_slice(&0u32.to_le_bytes()); // trip count
    e.push(42); // traffic random
    e
}

/// Behaviour: a lot saves its fields in the original's order, with the slope at construction before the slope and the vacate reason after the day and type words.
/// Why: the original Write emits those fields in exactly this order, which differs from the order they sit in memory.
#[test]
fn write_matches_original_byte_layout() {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled_lot(), 1, 2, 3));
    assert_eq!(seg.record(1, 2, 3).unwrap(), golden_lot_record());
}

/// Behaviour: a record laid out like the original's Write fills every lot field from its own position.
/// Why: the original Read consumes the bytes in the order its Write produced them.
#[test]
fn read_of_original_byte_layout_fills_fields() {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, golden_lot_record());
    let back = LotImpl::new_default();
    assert!(seg.read(&*back, 1, 2, 3));
    assert_eq!(back.rect(), [10, 20, 12, 21]);
    assert_eq!(back.location(), [12, 20]);
    assert_eq!(back.size(), [3, 2]);
    assert_eq!(back.facing(), 2);
    assert_eq!(back.get_flags(), 0x38);
    assert_eq!(back.altitude(), 41.5);
    assert_eq!(back.slope_at_construction(), 2.5);
    assert_eq!(back.slope(), 1.5);
    assert_eq!(back.state(), 3);
    assert_eq!(back.condition(), 1);
    assert_eq!(back.zone_type(), 5);
    assert_eq!(back.wealth(), 2);
    assert_eq!(back.state_change_day(), 123_456);
    assert_eq!(back.get_building_type(false), 0xabcd);
    assert_eq!(back.vacate_reason(), 4);
    assert_eq!(back.travel_jobs.get(), [1.0, 2.0, 3.0]);
    assert_eq!(back.traffic_random(), 42);
    assert_eq!(back.get_population(dev(0x1000)), 7);
    assert_eq!(back.get_population(dev(0x2000)), 9);
    assert_eq!(back.get_population(dev(0x3000)), 1);
    assert_eq!(back.get_travel_population(dev(0x1000)), 3);
}

mod profile_mismatch {
    use super::*;
    use av_iface::prelude::ctx;
    use av_testkit::api::FakeBuildingDevelopmentSimulatorInterface;
    use framework::Object;

    struct Bds(Vec<BTreeMap<u32, u16>>);
    impl Object for Bds {}
    impl FakeBuildingDevelopmentSimulatorInterface for Bds {
        fn get_building_profile(&self, _t: u32) -> Rc<BuildingOccupant_BuildingProfile> {
            Rc::new(BuildingOccupant_BuildingProfile {
                purpose: 1,
                wealth: 0,
                word_8: 0,
                density: 0,
                lookup_maps: self.0.clone(),
            })
        }
    }

    /// Behaviour: occupancy queries on a lot saved with fewer population maps than the current profile, or with an empty profile map, neither panic nor divide by zero. Why: swapping plugins between saves changes the profile's map count.
    #[test]
    fn occupancy_survives_profile_with_more_maps_than_the_lot() {
        let full: BTreeMap<u32, u16> = [(0x1010, 10)].into_iter().collect();
        let bds: Rc<dyn BuildingDevelopmentSimulatorInterface> =
            Rc::new(Bds(vec![full.clone(), full, BTreeMap::new()]));
        ctx().set_building_development_sim(Some(bds));
        let lot = lot_with_pops(&[&[(0x1010, 5)]]);
        lot.put_building_type(7);
        let _ = lot.get_occupancy();
        let mut out = BTreeMap::new();
        lot.get_occupancy_by_type(&mut out);
        assert!(lot.populations().len() >= 3);
        ctx().set_building_development_sim(None);
    }
}
