//! `CheckForAccident` and the live-play normalization of its accident frequency to a 1024x768 viewport.
//! Each potential accident draws one `RandomDoubleRangeUniform(0, 1)` value, and the first visible one whose probability is greater triggers an accident. On a larger viewport more intersections are visible, so an accident would fire on almost every check. In live play each probability is scaled so the chance of an accident per check matches a 1024x768 screen. In deterministic mode no scaling is applied.
use super::*;
use framework::message2::MessageServer2;

/// The classic screen, a 2056x1329 Retina window and a 4K screen.
const VIEWPORTS: [(i32, i32); 3] = [(1024, 768), (2056, 1329), (3840, 2160)];

/// A simulator whose clock (`timer`, in milliseconds) reads `now`, checking every 60 units
/// (`check_interval`), with a seeded `seed` and the given potential accidents
/// (`potential_accidents`).
fn simulator(now: u64, accidents: Vec<PotentialAccident>) -> Rc<TrafficSimulator> {
    let s = TrafficSimulator::new();
    *s.timer.borrow_mut() = TimerSlot { units: 4, start: 0, elapsed: now };
    s.put_accident_check_interval(60.0);
    *s.random.borrow_mut() = Some(Box::new(RandomSuper::new(7)));
    *s.potential_accidents.borrow_mut() = accidents;
    s
}

fn set_now(s: &TrafficSimulator, now: u64) {
    s.timer.borrow_mut().elapsed = now;
}

/// 64 x 64 metres from the origin: cells 0..=4 (`/ 16`, floor and ceil).
fn small_view() -> [f32; 4] {
    [0.0, 0.0, 64.0, 64.0]
}

fn no_viewport() -> (i32, i32) {
    unreachable!("the viewport size is read only in live play")
}

fn accident(x: i32, z: i32, probability: f32) -> PotentialAccident {
    PotentialAccident { x, z, probability }
}

/// The candidates that pass one check (`trigger` answers false, so the walk goes on).
fn passes(s: &TrafficSimulator, live: bool, viewport: (i32, i32)) -> Vec<(i32, i32)> {
    let mut hits = Vec::new();
    s.check_for_accident_with(
        live,
        small_view,
        || viewport,
        |e| {
            hits.push((e.x, e.z));
            false
        },
    );
    hits
}

/// Behaviour: the scale is the viewport's pixel count over 1024x768, never below 1. Why: at a given
/// zoom a pixel covers the same ground, so the intersections `CheckForAccident` sees grow with it.
#[test]
fn viewport_scale_counts_classic_screens() {
    assert_eq!(port_viewport_accident_scale(1024, 768), 1.0);
    assert!((port_viewport_accident_scale(2056, 1329) - 3.474_457).abs() < 1e-4);
    assert_eq!(port_viewport_accident_scale(3840, 2160), 10.546_875);
    assert_eq!(port_viewport_accident_scale(800, 600), 1.0, "a smaller screen keeps the original's rate");
    assert_eq!(port_viewport_accident_scale(0, 768), 1.0);
    assert_eq!(port_viewport_accident_scale(1024, -1), 1.0);
}

/// Behaviour: the scaled probability keeps `1 - (1 - p)^N`, the chance of an accident among the N
/// intersections of a 1024x768 screen, for the `scale * N` intersections of a larger one.
#[test]
fn scaled_probability_keeps_the_classic_aggregate_frequency() {
    const CLASSIC_N: f64 = 40.0;
    for (w, h) in VIEWPORTS {
        let scale = port_viewport_accident_scale(w, h);
        for p in [0.001f32, 0.01, 0.05, 0.2, 0.5] {
            let scaled = port_scale_accident_probability(p, scale);
            let classic = 1.0 - (1.0 - f64::from(p)).powf(CLASSIC_N);
            let modern = 1.0 - (1.0 - f64::from(scaled)).powf(f64::from(scale) * CLASSIC_N);
            assert!(
                (classic - modern).abs() < 1e-4,
                "{w}x{h} p={p}: classic {classic}, modern {modern} (p' = {scaled})"
            );
            assert!(scaled <= p);
        }
    }
}

/// Behaviour: probabilities the scale cannot change come back as they are.
#[test]
fn scaled_probability_keeps_the_bounds() {
    assert_eq!(port_scale_accident_probability(0.3, 1.0), 0.3);
    assert_eq!(port_scale_accident_probability(0.3, 0.5), 0.3);
    assert_eq!(port_scale_accident_probability(0.0, 4.0), 0.0);
    assert_eq!(port_scale_accident_probability(-0.5, 4.0), -0.5);
    assert_eq!(port_scale_accident_probability(1.0, 4.0), 1.0);
    assert_eq!(port_scale_accident_probability(1.5, 4.0), 1.5);
}

/// Checks run at most once per interval. `CheckForAccident` returns early while the elapsed time has not passed the stored deadline, and otherwise sets the next deadline to now plus a fixed interval before doing any work.
#[test]
fn checks_wait_for_the_interval() {
    let s = simulator(100, vec![accident(1, 1, 1.0)]);
    assert_eq!(passes(&s, false, (1024, 768)), [(1, 1)], "+0x290 = 0: the first check runs");
    assert_eq!(s.next_accident_check_time.get(), 160);
    assert!(passes(&s, false, (1024, 768)).is_empty(), "same time: no check");
    set_now(&s, 160);
    assert!(passes(&s, false, (1024, 768)).is_empty(), "not above +0x290 yet");
    set_now(&s, 161);
    assert_eq!(passes(&s, false, (1024, 768)), [(1, 1)]);
    assert_eq!(s.next_accident_check_time.get(), 221);
}

/// In live play the first check after a load only arms the interval. The deadline starts at zero after initialisation, so without this guard a car would be crashed on the first tick in a city.
#[test]
fn live_play_arms_the_interval_on_the_first_check() {
    let s = simulator(100, vec![accident(1, 1, 1.0)]);
    assert!(passes(&s, true, (1024, 768)).is_empty(), "no accident on entering the city");
    assert_eq!(s.next_accident_check_time.get(), 160);
    set_now(&s, 161);
    assert_eq!(passes(&s, true, (1024, 768)), [(1, 1)]);
}

/// Behaviour: only intersections inside the view's cells take part. Why: the original drops the
/// candidates outside the view's cell range (floor/ceil) after their draw.
#[test]
fn only_visible_intersections_crash() {
    let s = simulator(100, vec![accident(1, 1, 1.0), accident(50, 50, 1.0), accident(4, 0, 1.0), accident(5, 2, 1.0)]);
    let mut hits = passes(&s, false, (1024, 768));
    hits.sort_unstable();
    assert_eq!(hits, [(1, 1), (4, 0)]);
}

/// Behaviour: the walk stops at the first accident created. Why: `CheckForAccident` breaks after
/// `CreateAccident`, and goes on past a candidate whose tile or occupant is null.
#[test]
fn the_first_created_accident_ends_the_check() {
    let s = simulator(100, (0..4).map(|x| accident(x, 0, 1.0)).collect());
    let mut tried = 0;
    s.check_for_accident_with(false, small_view, no_viewport, |_| {
        tried += 1;
        tried == 2
    });
    assert_eq!(tried, 2);
}

/// The accident message carries the cell. `CheckForAccident` posts the accident message with the cell's x in `SetData1` and z in `SetData2`.
#[test]
fn the_accident_message_carries_the_cell() {
    struct Listener(RefCell<Vec<(u32, u64, u64)>>);
    impl MessageTarget2Interface for Listener {
        fn do_message(&self, msg: &MessageRef) -> bool {
            self.0.borrow_mut().push((msg.get_type(), msg.get_data(1), msg.get_data(2)));
            true
        }
    }
    let server = MessageServer2::new();
    let listener = Rc::new(Listener(RefCell::new(Vec::new())));
    server.add_notification(&(listener.clone() as TargetRef), MSG_TRAFFIC_ACCIDENT);
    post_accident_message(&*server, 12, -3);
    assert_eq!(server.get_message_queue_size(), 1, "posted, not sent");
    server.on_tick(0);
    assert_eq!(*listener.0.borrow(), [(MSG_TRAFFIC_ACCIDENT, 12, (-3i64).cast_unsigned())]);
}

/// Behaviour: outside live play the probabilities are the original's, whatever the viewport, and
/// the viewport is not even read. Why: deterministic runs must match the original bit for bit.
#[test]
fn deterministic_mode_keeps_the_original_probabilities() {
    const N: usize = 200;
    let all = || (0..N).map(|i| accident((i % 4).trunc::<i32>(), (i / 4 % 4).trunc::<i32>(), 0.5)).collect::<Vec<_>>();
    // One draw per candidate, all with the same probability: the count of passes does not depend
    // on the iterator's order, only on the RNG stream.
    let mut rng = RandomSuper::new(7);
    let expected = (0..N).filter(|_| 0.5 > rng.random_double_range_uniform(0.0, 1.0).to_f32_lossy()).count();
    let classic = simulator(100, all());
    let mut count = 0;
    classic.check_for_accident_with(false, small_view, no_viewport, |_| {
        count += 1;
        false
    });
    assert_eq!(count, expected);

    // Live play on a 1024x768 screen draws the same stream and passes the same candidates.
    let live_classic = simulator(100, all());
    live_classic.next_accident_check_time.set(1);
    assert_eq!(passes(&live_classic, true, (1024, 768)).len(), expected);

    // Live play on a 4K screen: p' = 1 - 0.5^(1 / 10.55) ~ 0.064, about a seventh of the passes.
    let live_4k = simulator(100, all());
    live_4k.next_accident_check_time.set(1);
    let scaled = passes(&live_4k, true, (3840, 2160)).len();
    assert!(scaled * 3 < expected, "4K: {scaled} passes vs {expected} at 1024x768");
}

/// Behaviour: the scaled probability is computed with the `x86_64` libm's `powf` (`framework::x86_libm`), so it has
/// the same bits on every host for every probability and viewport scale. Why: the host's `powf` (Apple arm64, glibc,
/// the Microsoft runtime) can differ in the last place, and a player's accident rate must not depend on the OS the
/// port runs on.
#[test]
fn scaled_probability_has_the_same_bits_on_every_host() {
    let mut differ = Vec::new();
    for step in 1..4_000u32 {
        let p = step.to_f32_lossy() / 4_000.0;
        for scale in [1.25f32, 1.7, 2.0, 3.476_888, 4.0, 10.546_875, 37.5] {
            let want = 1.0 - framework::x86_libm::powf(1.0 - p, 1.0 / scale);
            let got = port_scale_accident_probability(p, scale);
            if got.to_bits() != want.to_bits() && differ.len() < 8 {
                differ.push(format!("p={p} scale={scale}: {got:e} != {want:e}"));
            }
        }
    }
    assert!(differ.is_empty(), "{differ:#?}");
}

/// B0576 driven by a mod's decision handler with the live-play switch off: the accident checks give exactly the
/// legacy switch's results.
mod extension_parity_tests {
    use super::*;
    use crate::extension::test_support;
    use crate::extension_parity_tests::{RULE_TEST_SITES, test_rule_decider};

    /// The count of candidates passing two checks (the first right after a load, the next one interval later) of
    /// 64 visible potential accidents of one probability, in a viewport of `viewport`, and the deadline the first
    /// check leaves. With one probability the count depends only on the simulator's seeded stream, not on the
    /// visiting order (which the process-wide `rand` shuffles).
    fn two_checks(live: bool, viewport: (i32, i32)) -> (usize, usize, i32) {
        let all = (0..64).map(|i| accident(i % 4, i / 4 % 4, 0.5)).collect();
        let s = simulator(100, all);
        let first = passes(&s, live, viewport).len();
        let armed = s.next_accident_check_time.get();
        set_now(&s, 161);
        (first, passes(&s, live, viewport).len(), armed)
    }

    /// Behaviour: a handler arming the first check and scaling the probabilities as B0576 does gives the live-play
    /// switch's checks, on every viewport; with the switch on too it is not read.
    #[test]
    fn b0576_decisions_match_the_legacy_switch() {
        for viewport in VIEWPORTS {
            let original = two_checks(false, viewport);
            let legacy = two_checks(true, viewport);
            assert_ne!(original, legacy, "viewport {viewport:?}");
            let _mod = test_support::decider(test_rule_decider, RULE_TEST_SITES);
            assert_eq!(two_checks(false, viewport), legacy, "viewport {viewport:?}");
            assert_eq!(two_checks(true, viewport), legacy, "viewport {viewport:?}, switch on");
        }
    }
}
