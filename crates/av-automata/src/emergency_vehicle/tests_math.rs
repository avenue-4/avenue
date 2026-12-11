//! Pure arithmetic of the emergency vehicle: the teleport fade tween, the teleport distance test and the default speed.
use super::*;

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

/// Behaviour: with a zero duration the tween answers its end value. Why: the original only interpolates when the duration is above zero; otherwise it returns the end value directly.
#[test]
fn opacity_zero_duration_returns_end() {
    assert_eq!(teleport_opacity([0.2, 0.9, 0.0, 5.0]), 0.9);
}

/// Behaviour: a negative duration also answers the end value. Why: the original's test is `duration > 0`, so anything else takes the end-value branch.
#[test]
fn opacity_negative_duration_returns_end() {
    assert_eq!(teleport_opacity([0.2, 0.9, -1.0, 0.5]), 0.9);
}

/// Behaviour: at zero elapsed time the tween is at its start value. Why: the fraction is 0, so start + 0 * (end - start).
#[test]
fn opacity_at_start() {
    assert_eq!(teleport_opacity([0.25, 1.0, 2.0, 0.0]), 0.25);
}

/// Behaviour: when the elapsed time equals the duration the tween reaches its end. Why: the fraction is exactly 1.
#[test]
fn opacity_at_end() {
    assert_eq!(teleport_opacity([0.0, 1.0, 2.0, 2.0]), 1.0);
}

/// Behaviour: halfway through the tween is halfway between the values. Why: the original interpolates linearly with the elapsed fraction.
#[test]
fn opacity_halfway() {
    assert_eq!(teleport_opacity([0.0, 1.0, 2.0, 1.0]), 0.5);
}

/// Behaviour: the fraction never goes above 1. Why: the original clamps it to 1 before interpolating, so a long-overdue fade stays at the end value.
#[test]
fn opacity_clamps_fraction_above_one() {
    assert_eq!(teleport_opacity([0.0, 0.5, 1.0, 100.0]), 0.5);
}

/// Behaviour: a negative elapsed time acts as zero. Why: the original maps a negative fraction to 0, so the value stays at the start.
#[test]
fn opacity_clamps_negative_elapsed_to_zero() {
    assert_eq!(teleport_opacity([0.3, 1.0, 1.0, -4.0]), 0.3);
}

/// Behaviour: a fade-out (start above end) falls as time passes. Why: the interpolation is start + fraction * (end - start), and end - start is negative.
#[test]
fn opacity_fade_out_decreases() {
    assert_eq!(teleport_opacity([1.0, 0.0, 4.0, 1.0]), 0.75);
    assert_eq!(teleport_opacity([1.0, 0.0, 4.0, 3.0]), 0.25);
}

/// Behaviour: the fade is monotonic over time for a fade-in. Why: a linear tween with a clamped fraction never decreases when the end is above the start.
#[test]
fn opacity_fade_in_is_monotonic() {
    let mut last = -1.0f32;
    for i in 0..=12u8 {
        let v = teleport_opacity([0.0, 1.0, 10.0, f32::from(i)]);
        assert!(v >= last);
        last = v;
    }
    assert_eq!(last, 1.0);
}

/// Behaviour: the vehicle is removed once the opacity is at or below 0.6, so a mid-fade value just above it keeps going. Why: the original compares the tween with 0.6 using less-or-equal.
#[test]
fn opacity_threshold_constant_is_point_six() {
    assert_eq!(TELEPORT_OPACITY, 0.6);
    assert!(teleport_opacity([1.0, 0.0, 10.0, 3.0]) > TELEPORT_OPACITY);
    assert!(teleport_opacity([1.0, 0.0, 10.0, 5.0]) <= TELEPORT_OPACITY);
}

/// Behaviour: a point exactly at the limit distance counts as far enough. Why: the original compares the distance with `>=` against the limit scaled by 16.
#[test]
fn far_enough_at_exact_limit() {
    // limit 2 -> 32 units
    assert!(teleport_far_enough(&[32.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 2));
}

/// Behaviour: a point just inside the limit is not far enough. Why: the distance is below the scaled limit.
#[test]
fn far_enough_just_inside() {
    assert!(!teleport_far_enough(&[31.9, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 2));
}

/// Behaviour: the limit is the tuning value times 16. Why: the original shifts the byte left by 4 before comparing.
#[test]
fn far_enough_scales_limit_by_sixteen() {
    assert!(!teleport_far_enough(&[15.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 1));
    assert!(teleport_far_enough(&[16.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 1));
}

/// Behaviour: the distance is Euclidean in three dimensions, including height. Why: the original sums the squares of all three offsets before the square root.
#[test]
fn far_enough_uses_all_three_axes() {
    // 3-4-12 triple: sqrt(9 + 16 + 144) = 13
    assert!(teleport_far_enough(&[3.0, 4.0, 12.0], &v3(0.0, 0.0, 0.0), 0));
    // limit 1 -> 16: 13 is short of it
    assert!(!teleport_far_enough(&[3.0, 4.0, 12.0], &v3(0.0, 0.0, 0.0), 1));
    // pure height difference counts
    assert!(teleport_far_enough(&[0.0, 16.0, 0.0], &v3(0.0, 0.0, 0.0), 1));
}

/// Behaviour: the direction does not matter. Why: offsets are squared, so negative differences give the same distance.
#[test]
fn far_enough_is_symmetric() {
    assert!(teleport_far_enough(&[-20.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 1));
    assert!(teleport_far_enough(&[0.0, 0.0, -16.0], &v3(0.0, 0.0, 0.0), 1));
}

/// Behaviour: the distance is measured from the source point, not from the origin. Why: the original subtracts the source position from the vehicle's position.
#[test]
fn far_enough_measures_from_source() {
    assert!(!teleport_far_enough(&[101.0, 50.0, 100.0], &v3(100.0, 50.0, 100.0), 1));
    assert!(teleport_far_enough(&[117.0, 50.0, 100.0], &v3(100.0, 50.0, 100.0), 1));
}

/// Behaviour: a limit of zero is always satisfied. Why: any distance is at least zero.
#[test]
fn far_enough_zero_limit_always_true() {
    assert!(teleport_far_enough(&[0.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 0));
}

/// Behaviour: the largest limit byte scales to 255 * 16 = 4080 units. Why: the byte is shifted, not clamped.
#[test]
fn far_enough_max_limit() {
    assert!(!teleport_far_enough(&[4079.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 255));
    assert!(teleport_far_enough(&[4080.0, 0.0, 0.0], &v3(0.0, 0.0, 0.0), 255));
}

/// Behaviour: a tuning speed of zero gives a standing vehicle. Why: the original multiplies the tuning value by 1/3600.
#[test]
fn init_speed_zero() {
    assert_eq!(init_speed(0), 0.0);
}

/// Behaviour: a tuning value of 3600 gives a speed just above one, 1.0000001.
/// Why: the original converts the value to float and multiplies by its literal 0.0002777778f (bits 0x3991a2b5), which is slightly above 1/3600, in single precision.
#[test]
fn init_speed_3600_is_just_above_one() {
    assert_eq!(init_speed(3600).to_bits(), 0x3f80_0001);
}

/// Behaviour: the speed is the tuning value times the scale, rounded to single precision: 7200 gives 2.0000002, 1800 gives 0.50000006 and 36 gives 0.010000002.
/// Why: it is a single `mulss` of the converted value by 0.0002777778f.
#[test]
fn init_speed_is_one_single_precision_multiply() {
    assert_eq!(init_speed(7200).to_bits(), 0x4000_0001);
    assert_eq!(init_speed(1800).to_bits(), 0x3f00_0001);
    assert_eq!(init_speed(36).to_bits(), 0x3c23_d70c);
}

/// Behaviour: the scale is the original's literal, bit for bit, so a tuning value of 1 gives the scale itself.
/// Why: the original's constant is the float with bits 0x3991a2b5 (0.0002777778).
#[test]
fn speed_scale_matches_original_literal() {
    assert_eq!(SPEED_SCALE.to_bits(), 0x3991_a2b5);
    assert_eq!(init_speed(1).to_bits(), 0x3991_a2b5);
}

/// Behaviour: large tuning values still convert as unsigned: 0x80000000 gives 596523.3125.
/// Why: the original zero-extends the 32-bit value and converts it from 64 bits (`cvtsi2ss %rax`), so 2^31 stays positive; 2^31 times the scale is exact in single precision.
#[test]
fn init_speed_large_value_stays_positive() {
    assert_eq!(init_speed(0x8000_0000).to_bits(), 0x4911_a2b5);
}

/// One event posted to the sound system: event id, source, then the three position words.
type SirenEvent = (u32, u32, i64, i64, i64);

/// The siren events posted to the sound system, in order.
#[derive(Default)]
struct Sirens(RefCell<Vec<SirenEvent>>);
impl SseSlots for Sirens {
    fn post(&self, event: u32, a: u32, b: i64, c: i64, d: i64) {
        self.0.borrow_mut().push((event, a, b, c, d));
    }
}

/// Behaviour: shutting a vehicle down posts the siren-stop event 0x6a451908 with the vehicle as the source and no position.
/// Why: the original's `EmergencyVehicle::Shutdown` posts event 1782913288 (0x6a451908) to the sound system with `this` and three zeros, when the sound system exists, before the base vehicle shutdown.
#[test]
fn shutdown_posts_the_siren_stop() {
    let sirens = Rc::new(Sirens::default());
    set_sp_sse(Some(sirens.clone()));
    let truck = crate::automata_leaves::SC4FireTruckCom::new();
    let source = (std::ptr::from_ref::<EmergencyVehicle>(truck.emergency()) as usize).trunc::<u32>();
    EmergencyVehicle::shutdown(&*truck);
    set_sp_sse(None);
    assert_eq!(*sirens.0.borrow(), vec![(0x6a45_1908, source, 0, 0, 0)]);
}
