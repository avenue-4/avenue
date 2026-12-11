//! `EstimateDesirability`: the base value plus the truncated output of each tuned curve.
use super::tests_support::*;
use super::*;
use av_testkit::World;
use av_testkit::api::{FakeCrimeSimulatorInterface, FakeLandValueSimulatorInterface, FakePollutionSimulatorInterface};

struct LandValue {
    total: Rc<dyn SimGridInterface<u8>>,
    intrinsic: Rc<dyn SimGridInterface<u8>>,
}
impl Object for LandValue {}
impl FakeLandValueSimulatorInterface for LandValue {
    fn get_total_land_value_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.total.clone())
    }
    fn get_intrinsic_land_value_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.intrinsic.clone())
    }
}

struct Crime(Rc<dyn SimGridInterface<u8>>);
impl Object for Crime {}
impl FakeCrimeSimulatorInterface for Crime {
    fn get_crime_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.0.clone())
    }
}

struct Pollution(Rc<dyn SimGridInterface<i16>>);
impl Object for Pollution {}
impl FakePollutionSimulatorInterface for Pollution {
    fn get_pollution_grid(
        &self,
        _pollution_type: PollutionSimulator_PollutionType,
    ) -> Option<Rc<dyn SimGridInterface<i16>>> {
        Some(self.0.clone())
    }
}

fn land_world() -> World {
    let total = grid::<u8>(1, 2);
    total.set_tract_value(0, 0, 100);
    let intrinsic = grid::<u8>(1, 2);
    intrinsic.set_tract_value(0, 0, 20);
    let crime = grid::<u8>(1, 2);
    crime.set_tract_value(0, 0, 10);
    World::builder().land_value_sim(Rc::new(LandValue { total, intrinsic })).crime_sim(Rc::new(Crime(crime))).build()
}

/// Behaviour: with no tuned curve a cell's desirability is the base value. Why: the original starts the sum at the base value and adds only the curves it has.
#[test]
fn no_curves_gives_the_base_value() {
    let d = developer(1, 2);
    d.base_desirability.set(63);
    assert_eq!(d.estimate_desirability(1, 1), 63);
}

/// Behaviour: each curve adds its own value at the cell, so land value and crime both count. Why: the original adds the truncated curve outputs to the base one after another.
#[test]
fn curves_add_up_over_the_base_value() {
    let _w = land_world();
    let d = developer(1, 2);
    *d.land_value_curve.borrow_mut() = Some(boxed(&[(0.0, 0.0), (200.0, 100.0)]));
    *d.crime_curve.borrow_mut() = Some(boxed(&[(0.0, 0.0), (20.0, -30.0)]));
    assert_eq!(d.estimate_desirability(0, 0), 80 + 50 - 15);
}

/// Behaviour: the tuning flag switches the land value curve to the intrinsic land value. Why: the original reads the total map when the flag is clear and the intrinsic one when set.
#[test]
fn the_flag_selects_the_intrinsic_land_value() {
    let _w = land_world();
    let d = developer(1, 2);
    d.use_intrinsic_land_value.set(1);
    *d.land_value_curve.borrow_mut() = Some(boxed(&[(0.0, 0.0), (200.0, 100.0)]));
    assert_eq!(d.estimate_desirability(0, 0), 80 + 10);
}

/// Behaviour: the result wraps to a signed 16-bit value. Why: the original returns the sum through a `short`.
#[test]
fn the_estimate_is_a_signed_sixteen_bit_value() {
    let _w = land_world();
    let d = developer(1, 2);
    d.base_desirability.set(32000);
    *d.land_value_curve.borrow_mut() = Some(boxed(&[(0.0, 1000.0)]));
    assert_eq!(d.estimate_desirability(0, 0), 33000 - 65536);
}

/// Behaviour: pollution is read as an unsigned 16-bit amount, so the top value counts as heavy pollution. Why: the original loads the pollution cell into an `unsigned short` before the curve.
#[test]
fn pollution_is_read_unsigned() {
    let g = grid::<i16>(1, 2);
    g.set_tract_value(0, 0, -1);
    let _w = World::builder().pollution_sim(Rc::new(Pollution(g))).build();
    let d = developer(1, 2);
    d.pollution_curves.borrow_mut()[0] = Some(boxed(&[(0.0, 0.0), (65535.0, -40.0)]));
    assert_eq!(d.estimate_desirability(0, 0), 40);
}

/// Behaviour: adding the trip-length curve to a large desirability grid gives the same cells on one thread and on eight as the per-tract walk. Why: every tract is independent, so the pool must not change a single value.
#[test]
fn trip_length_curve_is_identical_for_any_thread_count() {
    let c = curve(&[(0.0, 40.0), (50.0, -25.5), (150.0, 12.25), (255.0, -90.0)]);
    let n = 150usize; // 22500 tracts, above the pool threshold
    let mins: Vec<i32> = (0..n * n).map(|i| [255, 0, 1, 77, 130, 254][i % 6] + (i % 3) as i32).collect();
    let start: Vec<i16> = (0..n * n).map(|i| ((i * 37) % 600) as i16 - 300).collect();
    let expected: Vec<i16> = mins
        .iter()
        .zip(&start)
        .map(|(&m, &cell)| cvtt_i32(curve_output(&c, m.to_f32_lossy()) + f32::from(cell)).trunc::<i16>())
        .collect();
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("thread pool");
        let mut cells = start.clone();
        pool.install(|| add_curve_to_tracts(&c, &mins, &mut cells));
        assert_eq!(cells, expected, "{threads} threads");
    }
}
