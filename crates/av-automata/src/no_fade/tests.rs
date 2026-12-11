//! The live-play no-fade mode against the original's behaviour it replaces (see the module docs).
use super::*;
use av_iface::*;

/// An automaton that no-fade must not read outside live play.
struct Car;
impl Object for Car {}
impl FakeAutomatonInterface for Car {}

/// No-fade applies only to live play. Deterministic runs (differential tests, golden captures) always fade, so their output can be compared against fading reference captures.
#[test]
fn no_fade_only_in_live_play() {
    assert!(resolve_no_fade(false, false, false), "live play");
    assert!(!resolve_no_fade(false, true, false), "deterministic mode");
    assert!(!resolve_no_fade(false, false, true), "AVENUE_CLASSIC_FADE");
    assert!(!resolve_no_fade(true, false, false), "unit tests");
    assert!(!port_no_fade_enabled(), "unit tests run the original unless they force it");
    {
        let _on = force(true);
        assert!(port_no_fade_enabled());
    }
    assert!(!port_no_fade_enabled(), "the guard restores the default");
}

/// Live play keeps the tuning's vehicle maximum: a raised one floods a quiet town with cars. `AVENUE_VEHICLE_CAP_SCALE` multiplies it on request, up to 2400 and never below the tuning's value.
#[test]
fn live_play_keeps_the_original_vehicle_cap() {
    let _on = force(true);
    for n in [-5, 0, 30, 40, 150, 300, 3000] {
        assert_eq!(vehicle_cap(n), n);
    }
}

/// Behaviour: the override factor scales positive maximums only, is bounded by 2400 and has no floor.
#[test]
fn the_cap_scale_override_has_no_floor() {
    assert_eq!(scale_vehicle_cap(40, 2), 80);
    assert_eq!(scale_vehicle_cap(300, 6), 1800);
    assert_eq!(scale_vehicle_cap(1000, 6), 2400);
    assert_eq!(scale_vehicle_cap(3000, 6), 3000, "never below the tuning");
    assert_eq!(scale_vehicle_cap(0, 6), 0);
    assert_eq!(scale_vehicle_cap(-5, 6), -5);
}

/// Behaviour: the override reads a whole factor from 1 to 6; anything else leaves the original maximum.
#[test]
fn the_cap_scale_override_is_parsed_defensively() {
    assert_eq!(parse_cap_scale(None), 1);
    assert_eq!(parse_cap_scale(Some("3")), 3);
    assert_eq!(parse_cap_scale(Some(" 2 ")), 2);
    assert_eq!(parse_cap_scale(Some("0")), 1);
    assert_eq!(parse_cap_scale(Some("99")), 6);
    assert_eq!(parse_cap_scale(Some("-2")), 1);
    assert_eq!(parse_cap_scale(Some("x")), 1);
}

/// A car is queued when it did not move on its last step or its leader is within one tile.
#[test]
fn a_stopped_or_tailgating_car_is_queued() {
    let p = [100.0, 0.0, 100.0];
    assert!(is_queued(true, &p, None), "stopped");
    assert!(is_queued(false, &p, Some([106.0, 0.0, 100.0])), "bumper to bumper");
    assert!(is_queued(false, &p, Some([100.0, 50.0, 115.0])), "height ignored");
    assert!(!is_queued(false, &p, Some([116.0, 0.0, 100.0])), "a tile apart");
    assert!(!is_queued(false, &p, None), "open road");
}

/// The reads of one lookahead tile: the connected exit edges and the car's kind.
struct Tile {
    connected: &'static [u8],
    train: bool,
    keep_alive: bool,
}

impl Tile {
    fn resolve(&self, edges: [u8; 4], ranked: u8, back: u8, no_fade: bool) -> LookaheadExit {
        resolve_lookahead_exit(
            &edges,
            ranked,
            back,
            no_fade,
            || self.train,
            |e| self.connected.contains(&e),
            || self.keep_alive,
        )
    }
}

/// A car's route ends on the first ranked edge with no path, even when a later edge connects. Lookahead tile choice picks a wildcard path there and sets the route end, unless keep-alive applies.
#[test]
fn the_original_ends_the_route_on_an_unconnected_ranked_edge() {
    let tile = Tile { connected: &[2], train: false, keep_alive: false };
    assert_eq!(tile.resolve([1, 2, 0, 3], 2, 0, false), LookaheadExit::End);
    let kept = Tile { keep_alive: true, ..tile };
    assert_eq!(kept.resolve([1, 2, 0, 3], 2, 0, false), LookaheadExit::Continue(2), "a kept car goes on");
}

/// Behaviour: in live play the car takes the connected secondary exit instead of fading out in
/// the middle of the road.
#[test]
fn no_fade_takes_a_connected_secondary_exit() {
    let tile = Tile { connected: &[2], train: false, keep_alive: false };
    assert_eq!(tile.resolve([1, 2, 0, 3], 2, 0, true), LookaheadExit::Continue(2));
    // Past the ranked edges too: any listed edge that connects.
    assert_eq!(tile.resolve([1, 3, 0, 2], 1, 0, true), LookaheadExit::Continue(2));
    // The first connected edge in rank order wins, as in the original.
    let fork = Tile { connected: &[3, 0], ..tile };
    assert_eq!(fork.resolve([1, 3, 0, 2], 2, 2, true), LookaheadExit::Continue(3));
}

/// Behaviour: a true dead end still ends the route in live play, so cars never pile up there.
#[test]
fn no_fade_still_ends_at_a_dead_end() {
    let dead_end = Tile { connected: &[], train: false, keep_alive: false };
    assert_eq!(dead_end.resolve([1, 2, 0, 3], 2, 0, true), LookaheadExit::End);
    // Nothing ranked and nothing connected: the lookahead fails, as in the original.
    assert_eq!(dead_end.resolve([1, 2, 0, 3], 0, 0, true), LookaheadExit::None);
    assert_eq!(dead_end.resolve([1, 2, 0, 3], 0, 0, false), LookaheadExit::None);
}

/// A train never leaves through its entry edge, with or without no-fade. Only trains are barred from the entry edge; other vehicles may take it.
#[test]
fn a_train_never_turns_back() {
    let only_back = Tile { connected: &[1], train: true, keep_alive: false };
    assert_eq!(only_back.resolve([1, 2, 0, 3], 2, 1, true), LookaheadExit::End);
    let car = Tile { train: false, ..only_back };
    assert_eq!(car.resolve([1, 2, 0, 3], 2, 1, true), LookaheadExit::Continue(1));
}

/// Behaviour: the original's choice in every case where its first ranked edge connects or the
/// car is kept alive; no-fade only differs where the original would fade out mid-road.
#[test]
fn no_fade_differs_only_where_the_original_fades() {
    let edge_sets: [[u8; 4]; 3] = [[0, 1, 2, 3], [3, 1, 0, 2], [2, 2, 1, 0]];
    let connections: [&'static [u8]; 5] = [&[], &[0], &[2], &[1, 3], &[0, 1, 2, 3]];
    for edges in edge_sets {
        for connected in connections {
            for ranked in 0..=4 {
                for (train, keep_alive) in [(false, false), (true, false), (false, true)] {
                    let tile = Tile { connected, train, keep_alive };
                    let original = tile.resolve(edges, ranked, 1, false);
                    let live = tile.resolve(edges, ranked, 1, true);
                    if original == LookaheadExit::End {
                        assert!(
                            live == LookaheadExit::End || matches!(live, LookaheadExit::Continue(_)),
                            "{edges:?} {connected:?} ranked {ranked}: {live:?}"
                        );
                    } else {
                        assert_eq!(live, original, "{edges:?} {connected:?} ranked {ranked}");
                    }
                }
            }
        }
    }
}

/// In live play, density recall spares only free-flowing cars on screen. Queued cars and cars out of view stay candidates, so a jam thins as in the original. Outside live play, every candidate is recalled.
#[test]
fn recall_spares_only_free_flowing_cars_on_screen() {
    let in_view = |p: &[f32; 3]| p[0] < 100.0;
    let candidates = [[10.0, 0.0, 10.0], [500.0, 0.0, 10.0], [99.0, 0.0, 400.0], [100.0, 0.0, 0.0]];
    let recalled = |no_fade: bool, queued: bool| {
        candidates.iter().filter(|p| !spared_on_screen(no_fade, queued, p, in_view)).map(|p| p[0]).collect::<Vec<_>>()
    };
    assert_eq!(recalled(true, false), [500.0, 100.0]);
    assert_eq!(recalled(true, true), [10.0, 500.0, 99.0, 100.0], "a queue is thinned on screen too");
    assert_eq!(recalled(false, false), [10.0, 500.0, 99.0, 100.0]);
    // Outside live play the view is not even read.
    assert!(!spared_on_screen(false, false, &[0.0; 3], |_| unreachable!("no view read")));
}

/// Behaviour: a queued road vehicle ends its trip as in the original; a free-flowing one drives on. Trains keep driving on: their cars always follow closely.
#[test]
fn a_queued_car_completes_its_trip() {
    assert!(keeps_driving(true, false, false));
    assert!(!keeps_driving(true, false, true), "queued car");
    assert!(keeps_driving(true, true, true), "train");
    assert!(!keeps_driving(false, false, false), "outside live play");
}

/// Behaviour: outside live play `spared_from_recall` and `offscreen_kept` answer the original's
/// false without reading the view or the automaton.
#[test]
fn outside_live_play_the_original_culls() {
    let a: Rc<dyn AutomatonInterface> = Rc::new(Car);
    assert!(!spared_from_recall(&*a, None));
    assert!(!offscreen_kept(&a, false, 0, 250));
}

/// Behaviour: the margin is the view frustum's ground box grown by half its span on every side.
#[test]
fn the_offscreen_margin_is_twice_the_view() {
    let (lo, hi) = ([100.0, 0.0, 200.0], [300.0, 50.0, 400.0]);
    assert!(within_offscreen_margin(&[200.0, 0.0, 300.0], &lo, &hi), "inside the view");
    assert!(within_offscreen_margin(&[0.0, 999.0, 100.0], &lo, &hi), "on the margin's corner; y ignored");
    assert!(within_offscreen_margin(&[400.0, 0.0, 500.0], &lo, &hi));
    assert!(!within_offscreen_margin(&[-1.0, 0.0, 300.0], &lo, &hi), "west of the margin");
    assert!(!within_offscreen_margin(&[200.0, 0.0, 501.0], &lo, &hi), "south of the margin");
    // A box given with its corners swapped is the same box.
    assert!(within_offscreen_margin(&[0.0, 0.0, 100.0], &hi, &lo));
}

/// In live play, a car that leaves the view keeps driving while the manager is under 3/4 of its maximum and the car is near the view. Over capacity or far away, it fades out. Outside live play, a frustum cull removes it. Every car rejected by the on-screen check is removed this way. The 3/4 share leaves room for spawning cars in view.
#[test]
fn offscreen_cars_drive_on_below_three_quarters_of_the_cap() {
    let max = 1500;
    assert!(keeps_offscreen(true, false, true, 0, max, true));
    assert!(keeps_offscreen(true, false, true, 1124, max, true), "just under 3/4");
    assert!(!keeps_offscreen(true, false, true, 1125, max, true), "at 3/4: evicted");
    assert!(!keeps_offscreen(true, false, true, 1600, max, true), "over the cap: evicted");
    assert!(!keeps_offscreen(true, false, true, 10, max, false), "far from the view: evicted");
    assert!(!keeps_offscreen(true, true, true, 10, max, true), "already fading out");
    assert!(!keeps_offscreen(true, false, false, 10, max, true), "not a car (aircraft, ships...)");
    assert!(!keeps_offscreen(false, false, true, 0, max, true), "outside live play: the original's cull");
}

/// Behaviour: in vanilla mode no-fade is off even when a test forces it on, and the vehicle maximum is the original's.
/// Why: `--vanilla` must run the original's fade exactly.
#[test]
fn vanilla_always_fades_classically() {
    let _on = force(true);
    assert!(port_no_fade_enabled());
    let _v = framework::vanilla::force_vanilla(true);
    assert!(!port_no_fade_enabled());
    assert_eq!(vehicle_cap(100), 100);
}

/// `--vanilla` is the original's fade and vehicle maximum, even when a test (or live play) forces no-fade on.
#[test]
fn vanilla_overrides_no_fade() {
    let _on = force(true);
    assert!(port_no_fade_enabled());
    let _vanilla = framework::vanilla::force_vanilla(true);
    assert!(!port_no_fade_enabled());
    assert_eq!(vehicle_cap(1000), 1000);
}
