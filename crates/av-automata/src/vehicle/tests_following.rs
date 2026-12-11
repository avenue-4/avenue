//! Car following in the same lane: moves a car by `minss(speed * modifier * dt, safe distance)`, where the safe distance limits the step by the leader's back point (`position - orientation * radius`) less 1, less half this car's length. A non-positive step does not move the car, and it sets the stopped flag (`0x20`). These tests drive the arithmetic tick by tick and check the follower never reaches the leader.
use super::*;

/// One step on a straight +x lane: `want = speed * dt` (modifier 1), clamped by the safe distance (`minss`); the car moves only when the result is positive.
fn tick(front: &mut Vector3, speed: f32, dt: f32, leader: ([f32; 3], [f32; 3], f32), length: f32) -> f32 {
    let safe = Vehicle::safe_distance_from(front, None, Some(leader), length);
    let want = speed * dt;
    let step = if want < safe { want } else { safe };
    if step > 0.0 {
        front.x += step;
    }
    step
}

/// Behaviour: a car driving at full speed behind a stopped car in the same lane slows and stops short of its back, and never drives into it. Why: the safe distance is `(back - 1) + length * -0.5`, and the step is `minss(step, safe)`.
#[test]
fn a_follower_stops_behind_a_stopped_leader() {
    // Leader stopped at x = 30 heading +x, radius 2.5: its back is at x = 27.5.
    let leader = ([30.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.5);
    let back = 30.0 - 2.5;
    let length = 3.0;
    let mut front = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    for _ in 0..2000 {
        tick(&mut front, 15.0, 0.033, leader, length);
        assert!(front.x < back, "the follower's front ({}) went past the leader's back ({back})", front.x);
    }
    // It comes to rest one unit plus half its length before the back.
    let rest = back - 1.0 - length * 0.5;
    assert!((front.x - rest).abs() < 1e-3, "rest {} != {rest}", front.x);
    // Once there, the step is not positive: the car stays put.
    assert!(tick(&mut front, 15.0, 0.033, leader, length) <= 0.0);
}

/// Behaviour: behind a slower car in the same lane the follower closes the gap but never overtakes or overlaps it. Why: same clamp as above, re-evaluated every tick from the leader's current position.
#[test]
fn a_follower_never_overlaps_a_slower_leader() {
    let radius = 2.0;
    let length = 4.0;
    let mut leader_x = 12.0f32;
    let mut front = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    for _ in 0..3000 {
        leader_x += 4.0 * 0.033;
        tick(&mut front, 15.0, 0.033, ([leader_x, 0.0, 0.0], [1.0, 0.0, 0.0], radius), length);
        assert!(front.x < leader_x - radius, "overlap: front {} leader back {}", front.x, leader_x - radius);
    }
    // It caught up (it is following, not lagging behind at the start distance).
    assert!(leader_x - radius - front.x < 4.0);
}

/// Behaviour: a car already overlapping its leader gets a negative safe distance and does not move forward. Why: the safe distance uses `center - 3` when the leader's back is farther than its center (the follower is past the back), and only positive steps move the car.
#[test]
fn a_follower_overlapping_its_leader_does_not_advance() {
    let leader = ([10.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.5);
    let mut front = Vector3 { x: 9.0, y: 0.0, z: 0.0 };
    let step = tick(&mut front, 15.0, 0.033, leader, 3.0);
    assert!(step <= 0.0);
    assert_eq!(front.x, 9.0);
}

/// Behaviour: without a leader (or with collisions off) the car keeps its full step up to 16. Why: the safe distance is `minss(d, 16.0)` in that case.
#[test]
fn without_a_leader_the_step_is_only_capped_at_16() {
    let p = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    assert_eq!(Vehicle::safe_distance_from(&p, None, None, 3.0), 16.0);
}

/// Behaviour: the generic traffic automaton (trains, non-vehicle traffic) keeps 3 units plus its radius from the leader's collide position. Why: the safe distance is `(|collide - pos| - radius) + -3.0`.
#[test]
fn traffic_safe_distance_keeps_three_units_from_the_collide_position() {
    let pos = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    let c = Vector3 { x: 10.0, y: 0.0, z: 0.0 };
    let d = crate::traffic_automata::safe_distance_to_leader(&pos, &c, 2.0);
    assert_eq!(d, 5.0);
    let c = Vector3 { x: 4.0, y: 0.0, z: 0.0 };
    assert!(crate::traffic_automata::safe_distance_to_leader(&pos, &c, 2.0) < 0.0);
}
