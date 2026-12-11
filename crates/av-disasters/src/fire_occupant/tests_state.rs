//! Fire occupant bookkeeping a player sees: the hosed count, the extinguish timer, the stage, the bounding box and the save record.
use super::*;
use av_testkit::{FakeOccupant, RamSegment};

type Tgi = (u32, u32, u32);
const KEY: Tgi = (1, 2, 3);

fn target_at(x: i32, z: i32) -> Rc<dyn OccupantInterface> {
    FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, x, z)
}

/// Behaviour: a new fire has no stage yet. Why: the constructor sets the stage to all ones so the first `SetStage` always counts as a change.
#[test]
fn new_fire_has_stage_minus_one() {
    let f = FireOccupant::new();
    assert_eq!(f.get_stage(), -1);
}

/// Behaviour: a new fire starts with zero counter, max stage, hosed count and family, and no target. Why: the constructor zeroes every counter.
#[test]
fn new_fire_counters_are_zero() {
    let f = FireOccupant::new();
    assert_eq!((f.get_counter(), f.get_max_stage(), f.get_hosed(), f.get_family()), (0, 0, 0, 0));
    assert!(f.get_target().is_none());
    assert!(f.flames().is_empty());
}

/// Behaviour: a new fire reports the fire occupant type. Why: the constructor sets the occupant type to the fire type.
#[test]
fn new_fire_has_fire_type() {
    let f = FireOccupant::new();
    assert_eq!(f.occ.get_type(), OCCUPANT_TYPE_FIRE);
}

/// Behaviour: setting the stage to the value it already has changes nothing and builds no flames. Why: `SetStage` returns at once when the stage is unchanged.
#[test]
fn set_stage_same_value_is_noop() {
    let f = FireOccupant::new();
    f.set_stage(0xffff_ffff);
    assert_eq!(f.get_stage(), -1);
    assert!(f.flames().is_empty());
}

/// Behaviour: the counter is stored as given. Why: `SetCounter` is a plain store.
#[test]
fn counter_round_trips() {
    let f = FireOccupant::new();
    f.set_counter(42);
    assert_eq!(f.get_counter(), 42);
}

/// Behaviour: the family is stored as given. Why: `SetFamily` is a plain store.
#[test]
fn family_round_trips() {
    let f = FireOccupant::new();
    f.set_family(7);
    assert_eq!(f.get_family(), 7);
}

/// Behaviour: hosing adds to the hosed count. Why: `SetHosed` with a positive amount adds it to the count.
#[test]
fn hosed_adds_positive_amounts() {
    let f = FireOccupant::new();
    f.set_hosed(3);
    f.set_hosed(4);
    assert_eq!(f.get_hosed(), 7);
}

/// Behaviour: a negative amount smaller than the count lowers it. Why: `SetHosed` adds a negative amount when the count is larger than its magnitude.
#[test]
fn hosed_subtracts_smaller_negative() {
    let f = FireOccupant::new();
    f.set_hosed(10);
    f.set_hosed(-4);
    assert_eq!(f.get_hosed(), 6);
}

/// Behaviour: a negative amount equal to the count clears it to zero. Why: `SetHosed` only subtracts when the count is strictly larger than the magnitude, otherwise it stores zero.
#[test]
fn hosed_negative_equal_clears() {
    let f = FireOccupant::new();
    f.set_hosed(5);
    f.set_hosed(-5);
    assert_eq!(f.get_hosed(), 0);
}

/// Behaviour: a negative amount larger than the count clamps to zero. Why: `SetHosed` stores zero instead of wrapping below zero.
#[test]
fn hosed_negative_larger_clamps_to_zero() {
    let f = FireOccupant::new();
    f.set_hosed(2);
    f.set_hosed(-9);
    assert_eq!(f.get_hosed(), 0);
}

/// Behaviour: hosing a dry fire negatively keeps it at zero. Why: zero is not larger than any magnitude, so `SetHosed` stores zero.
#[test]
fn hosed_negative_on_zero_stays_zero() {
    let f = FireOccupant::new();
    f.set_hosed(-1);
    assert_eq!(f.get_hosed(), 0);
}

/// Behaviour: hosing by zero changes nothing. Why: the non-negative branch adds the amount to the count.
#[test]
fn hosed_zero_is_noop() {
    let f = FireOccupant::new();
    f.set_hosed(6);
    f.set_hosed(0);
    assert_eq!(f.get_hosed(), 6);
}

/// Behaviour: the first extinguish call stores the time given. Why: Extinguish stores its argument when nothing is scheduled yet.
#[test]
fn extinguish_stores_first_time() {
    let f = FireOccupant::new();
    assert_eq!(f.extinguish_impl(900), 900);
    assert_eq!(f.extinguishing(), 900);
}

/// Behaviour: a later extinguish with a smaller or equal time keeps the earlier one. Why: Extinguish returns the stored time when it is at least the new argument.
#[test]
fn extinguish_keeps_larger_stored_time() {
    let f = FireOccupant::new();
    f.extinguish_impl(900);
    assert_eq!(f.extinguish_impl(500), 900);
    assert_eq!(f.extinguish_impl(900), 900);
    assert_eq!(f.extinguishing(), 900);
}

/// Behaviour: a later extinguish with a larger time resets the schedule to zero. Why: Extinguish replaces the argument with zero when the stored time is smaller, and stores that.
#[test]
fn extinguish_with_larger_time_resets_to_zero() {
    let f = FireOccupant::new();
    f.extinguish_impl(900);
    assert_eq!(f.extinguish_impl(1200), 0);
    assert_eq!(f.extinguishing(), 0);
}

/// Behaviour: extinguish at time zero leaves the fire not going out. Why: zero is the "no extinguish scheduled" value, so Extinguish(0) stores zero.
#[test]
fn extinguish_zero_stays_unscheduled() {
    let f = FireOccupant::new();
    assert_eq!(f.extinguish_impl(0), 0);
    assert_eq!(f.extinguishing(), 0);
}

/// Behaviour: the fire's bounding box is the target's box. Why: `GetBoundingBox` forwards to the target when there is one.
#[test]
fn bounding_box_follows_target() {
    let f = FireOccupant::new();
    f.test_put_target(Some(target_at(3, 4)));
    let (mut lo, mut hi) = ([9.0f32; 3], [9.0f32; 3]);
    f.get_bounding_box_impl(&mut lo, &mut hi);
    assert_eq!((lo, hi), ([48.0, 0.0, 64.0], [64.0, 16.0, 80.0]));
}

/// Behaviour: with no target the box is the base occupant's, which is all zero in x and z. Why: `GetBoundingBox` falls back to the base occupant, which zeroes min and max x/z.
#[test]
fn bounding_box_without_target_is_zero_footprint() {
    let f = FireOccupant::new();
    let (mut lo, mut hi) = ([9.0f32; 3], [9.0f32; 3]);
    f.get_bounding_box_impl(&mut lo, &mut hi);
    assert_eq!((lo, [hi[0], hi[2]]), ([0.0; 3], [0.0, 0.0]));
}

/// Behaviour: the fire stands where its target stands. Why: `GetPosition` forwards to the target when there is one.
#[test]
fn position_follows_target() {
    let f = FireOccupant::new();
    f.test_put_target(Some(target_at(3, 4)));
    let mut p = [0.0f32; 3];
    OccupantInterface::get_position(&*f, &mut p);
    assert_eq!(p, [56.0, 0.0, 72.0]);
}

/// Behaviour: moving the fire does nothing. Why: `SetPosition` is empty for fire occupants.
#[test]
fn set_position_is_ignored() {
    let f = FireOccupant::new();
    f.test_put_target(Some(target_at(3, 4)));
    OccupantInterface::set_position(&*f, &[1.0, 2.0, 3.0]);
    let mut p = [0.0f32; 3];
    OccupantInterface::get_position(&*f, &mut p);
    assert_eq!(p, [56.0, 0.0, 72.0]);
}

/// Behaviour: the bounding cells of a fire are the cells of its target. Why: the base computes city cells from the box `GetBoundingBox` returns, which is the target's.
#[test]
fn bounding_city_cells_are_the_target_cell() {
    let f = FireOccupant::new();
    f.test_put_target(Some(target_at(3, 4)));
    let mut r = GridRect::<i32>::default();
    OccupantInterface::get_bounding_city_cells(&*f, &mut r);
    assert_eq!((r.x1, r.y1, r.x2, r.y2), (3, 4, 3, 4));
}

/// Behaviour: the same target is reported back. Why: `GetTarget` returns the stored target.
#[test]
fn get_target_returns_the_target() {
    let f = FireOccupant::new();
    let t = target_at(1, 1);
    f.test_put_target(Some(t.clone()));
    assert!(same_occupant(f.get_target().as_ref(), Some(&t)));
}

/// Behaviour: the same-occupant check compares identity, not content. Why: `SetTarget` compares the occupant pointers.
#[test]
fn same_occupant_compares_identity() {
    let a = target_at(1, 1);
    let b = target_at(1, 1);
    assert!(same_occupant(Some(&a), Some(&a.clone())));
    assert!(!same_occupant(Some(&a), Some(&b)));
    assert!(same_occupant(None, None));
    assert!(!same_occupant(Some(&a), None));
}

/// Behaviour: flame counts round to the nearest whole number, halves going to the even one. Why: the original adds and subtracts 1.5 * 2^23, which rounds in the hardware's nearest-even mode.
#[test]
fn magic_round_is_nearest_even() {
    assert_eq!(magic_round(0.4), 0);
    assert_eq!(magic_round(0.6), 1);
    assert_eq!(magic_round(2.5), 2);
    assert_eq!(magic_round(3.5), 4);
    assert_eq!(magic_round(7.0), 7);
}

/// Behaviour: the fire's save record starts with version 3. Why: Write puts the version first, and Read refuses anything else.
#[test]
fn write_starts_with_version_three() {
    let f = FireOccupant::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*f, KEY.0, KEY.1, KEY.2));
    assert_eq!(&seg.record(KEY.0, KEY.1, KEY.2).unwrap()[..2], &3u16.to_le_bytes());
}

/// Behaviour: the counter and the "no stage yet" value survive save and load. Why: Write stores the counter, the stage and the max stage, and Read restores them in the same order.
#[test]
fn save_round_trip_keeps_counter_and_stage() {
    let f = FireOccupant::new();
    f.set_counter(11);
    let seg = RamSegment::new();
    assert!(seg.write(&*f, KEY.0, KEY.1, KEY.2));
    let g = FireOccupant::new();
    g.set_counter(99);
    assert!(seg.read(&*g, KEY.0, KEY.1, KEY.2));
    assert_eq!((g.get_counter(), g.get_stage(), g.get_max_stage()), (11, -1, 0));
    assert!(g.get_target().is_none());
    assert!(g.flames().is_empty());
}

/// Behaviour: the family and the hosed count are not saved. Why: Write stores only the version, base occupant, counter, stage, max stage, target and flames, so a loaded fire starts with the constructor's values for the rest.
#[test]
fn save_does_not_keep_family_or_hosed() {
    let f = FireOccupant::new();
    f.set_family(7);
    f.set_hosed(5);
    let seg = RamSegment::new();
    assert!(seg.write(&*f, KEY.0, KEY.1, KEY.2));
    let g = FireOccupant::new();
    assert!(seg.read(&*g, KEY.0, KEY.1, KEY.2));
    assert_eq!((g.get_family(), g.get_hosed()), (0, 0));
}

/// Behaviour: a save record of another version is refused. Why: Read returns false at once unless the version is 3.
#[test]
fn read_rejects_other_versions() {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, vec![2, 0, 0, 0, 0, 0]);
    let g = FireOccupant::new();
    g.set_counter(5);
    assert!(!seg.read(&*g, KEY.0, KEY.1, KEY.2));
    assert_eq!(g.get_counter(), 5);
}

/// Behaviour: an empty record is refused. Why: with no bytes the version reads as zero, which is not 3.
#[test]
fn read_rejects_empty_record() {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, Vec::new());
    let g = FireOccupant::new();
    assert!(!seg.read(&*g, KEY.0, KEY.1, KEY.2));
}

/// Behaviour: the shared random generator can be replaced and then gives a repeatable sequence. Why: it is clock-seeded in the game, so tests seed it explicitly.
#[test]
fn shared_random_is_repeatable_when_seeded() {
    set_s_random(Random::new(12345));
    let a: Vec<u32> = (0..4).map(|_| with_s_random(|r| r.random_uint32_uniform(1000))).collect();
    set_s_random(Random::new(12345));
    let b: Vec<u32> = (0..4).map(|_| with_s_random(|r| r.random_uint32_uniform(1000))).collect();
    assert_eq!(a, b);
    assert!(a.iter().all(|v| *v < 1000));
}
