//! `CheckForAccident` and its two decision sites (`AccidentFirstCheck`, `AccidentProbability`).
//! Each potential accident draws one `RandomDoubleRangeUniform(0, 1)` value, and the first visible one whose probability is greater triggers an accident. With no mod answering the sites the probabilities are the original's and the viewport is never read; a mod may arm the first check after a load and fold each probability with the viewport's size.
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
    unreachable!("the viewport size is read only when a mod answers an accident site")
}

fn accident(x: i32, z: i32, probability: f32) -> PotentialAccident {
    PotentialAccident { x, z, probability }
}

/// The candidates that pass one check (`trigger` answers false, so the walk goes on).
fn passes(s: &TrafficSimulator, viewport: (i32, i32)) -> Vec<(i32, i32)> {
    let mut hits = Vec::new();
    s.check_for_accident_with(
        small_view,
        || viewport,
        |e| {
            hits.push((e.x, e.z));
            false
        },
    );
    hits
}

/// Checks run at most once per interval. `CheckForAccident` returns early while the elapsed time has not passed the stored deadline, and otherwise sets the next deadline to now plus a fixed interval before doing any work.
#[test]
fn checks_wait_for_the_interval() {
    let s = simulator(100, vec![accident(1, 1, 1.0)]);
    assert_eq!(passes(&s, (1024, 768)), [(1, 1)], "+0x290 = 0: the first check runs");
    assert_eq!(s.next_accident_check_time.get(), 160);
    assert!(passes(&s, (1024, 768)).is_empty(), "same time: no check");
    set_now(&s, 160);
    assert!(passes(&s, (1024, 768)).is_empty(), "not above +0x290 yet");
    set_now(&s, 161);
    assert_eq!(passes(&s, (1024, 768)), [(1, 1)]);
    assert_eq!(s.next_accident_check_time.get(), 221);
}

/// Behaviour: only intersections inside the view's cells take part. Why: the original drops the
/// candidates outside the view's cell range (floor/ceil) after their draw.
#[test]
fn only_visible_intersections_crash() {
    let s = simulator(100, vec![accident(1, 1, 1.0), accident(50, 50, 1.0), accident(4, 0, 1.0), accident(5, 2, 1.0)]);
    let mut hits = passes(&s, (1024, 768));
    hits.sort_unstable();
    assert_eq!(hits, [(1, 1), (4, 0)]);
}

/// Behaviour: the walk stops at the first accident created. Why: `CheckForAccident` breaks after
/// `CreateAccident`, and goes on past a candidate whose tile or occupant is null.
#[test]
fn the_first_created_accident_ends_the_check() {
    let s = simulator(100, (0..4).map(|x| accident(x, 0, 1.0)).collect());
    let mut tried = 0;
    s.check_for_accident_with(small_view, no_viewport, |_| {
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

/// Behaviour: with no mod answering the accident sites the probabilities are the original's, and the viewport is
/// not even read. Why: the original game, bit for bit.
#[test]
fn without_a_mod_the_probabilities_are_the_original() {
    const N: usize = 200;
    let all = || (0..N).map(|i| accident((i % 4).trunc::<i32>(), (i / 4 % 4).trunc::<i32>(), 0.5)).collect::<Vec<_>>();
    // One draw per candidate, all with the same probability: the count of passes does not depend
    // on the iterator's order, only on the RNG stream.
    let mut rng = RandomSuper::new(7);
    let expected = (0..N).filter(|_| 0.5 > rng.random_double_range_uniform(0.0, 1.0).to_f32_lossy()).count();
    let classic = simulator(100, all());
    let mut count = 0;
    classic.check_for_accident_with(small_view, no_viewport, |_| {
        count += 1;
        false
    });
    assert_eq!(count, expected);
}

/// Behaviour: with no mod the first check after a load fires (vanilla: it is not swallowed), and the viewport is
/// never read. Why: only a mod answering `AccidentFirstCheck` arms the cooldown instead.
#[test]
fn first_check_after_a_load_fires_without_a_mod() {
    let s = simulator(100, vec![accident(1, 1, 1.0)]);
    assert_eq!(s.next_accident_check_time.get(), 0, "the deadline a load leaves");
    let mut hits = Vec::new();
    s.check_for_accident_with(small_view, no_viewport, |e| {
        hits.push((e.x, e.z));
        false
    });
    assert_eq!(hits, [(1, 1)]);
    assert_eq!(s.next_accident_check_time.get(), 160);
}

/// The accident sites answered by a mod's decision handler.
mod extension_parity_tests {
    use super::*;
    use crate::extension::test_support;
    use crate::extension_parity_tests::{RULE_TEST_SITES, test_rule_decider};

    /// The count of candidates passing two checks (the first right after a load, the next one interval later) of
    /// 64 visible potential accidents of one probability, in a viewport of `viewport`, and the deadline the first
    /// check leaves. With one probability the count depends only on the simulator's seeded stream, not on the
    /// visiting order (which the process-wide `rand` shuffles).
    fn two_checks(viewport: (i32, i32)) -> (usize, usize, i32) {
        let all = (0..64).map(|i| accident(i % 4, i / 4 % 4, 0.5)).collect();
        let s = simulator(100, all);
        let first = passes(&s, viewport).len();
        let armed = s.next_accident_check_time.get();
        set_now(&s, 161);
        (first, passes(&s, viewport).len(), armed)
    }

    /// Behaviour: a handler arming the first check and normalising the probabilities to a 1024x768 viewport gives
    /// its pinned counts on every viewport (no pass on the first check; fewer passes on a larger viewport); with no
    /// handler every viewport gives the original's counts. Why: the two sites drive the check; the engine holds no
    /// normalisation of its own.
    #[test]
    fn a_mod_arming_and_scaling_matches_pinned_counts() {
        let pinned = [(0, 34, 160), (0, 13, 160), (0, 3, 160)];
        for (viewport, want) in VIEWPORTS.into_iter().zip(pinned) {
            assert_eq!(two_checks(viewport), (34, 30, 160), "no mod, viewport {viewport:?}");
            let _mod = test_support::decider(test_rule_decider, RULE_TEST_SITES);
            assert_eq!(two_checks(viewport), want, "viewport {viewport:?}");
        }
    }
}
