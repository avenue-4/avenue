//! This exists only in Avenue: the live-play "no fade" mode of the traffic automata.
//!
//! The original tunes its culling for a 1024x768 screen of 2003: cars dissolve
//! in the middle of the road when a lookahead tile's best-ranked exit has no path, the density
//! recall removes cars the player is looking at, and every car that leaves the view frustum is
//! removed at once. On a modern screen that reads as cars popping in and out everywhere.
//!
//! In live play ([`port_no_fade_enabled`]) the port instead:
//! - keeps the original vehicle maximum ([`vehicle_cap`]) unless `AVENUE_VEHICLE_CAP_SCALE` asks
//!   for more;
//! - keeps a free-flowing car on the road while its lookahead tile has any connected exit
//!   ([`resolve_lookahead_exit`], [`keeps_driving`]);
//! - spares free-flowing cars on screen from the density recall ([`spared_from_recall`]);
//! - lets cars that leave the view drive on near it while the manager is under 3/4 of its maximum
//!   ([`offscreen_kept`], the same share mods get in [`crate::mod_hooks::offscreen_room`]).
//!
//! A queued car ([`is_queued`]) gets no protection from the recall or from ending its trip, so the
//! original's density control still breaks up bumper-to-bumper lines.
//!
//! The structural removals stay: dead ends and city edges, bulldozed roads, overlapping leaders,
//! special-route arrivals, the player-drive cleanup and Lua `fade_out`. In the test kernel's
//! deterministic mode, with `AVENUE_CLASSIC_FADE` set, and in unit tests unless a test forces it,
//! every function here answers what the original does.

use std::rc::Rc;

use av_iface::AutomatonInterface;
use av_iface::prelude::ctx;

/// The largest factor `AVENUE_VEHICLE_CAP_SCALE` accepts.
const CAP_SCALE_MAX: i32 = 6;
/// The largest vehicle maximum the factor reaches; the count setter clamps it at 5000.
const CAP_MAX: i32 = 2400;
/// A leader closer than this on the ground (one tile) makes its follower part of a queue.
const QUEUE_GAP: f32 = 16.0;
/// The automaton flag set while the last path step did not move.
const FLAG_STOPPED: u32 = 0x20;

/// True in live play: off in the test kernel's deterministic mode, in vanilla mode, with `AVENUE_CLASSIC_FADE` set,
/// and in this crate's unit tests unless a test forces it ([`force`]).
pub fn port_no_fade_enabled() -> bool {
    // `--vanilla`: always the original's fade, whatever a test or the environment asks.
    if framework::vanilla::vanilla() {
        return false;
    }
    #[cfg(test)]
    if let Some(forced) = FORCED.with(std::cell::Cell::get) {
        return forced;
    }
    static CLASSIC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let classic = *CLASSIC.get_or_init(|| std::env::var_os("AVENUE_CLASSIC_FADE").is_some());
    resolve_no_fade(cfg!(test), framework::clock::deterministic(), classic)
}

/// The rule of [`port_no_fade_enabled`]: on only outside unit tests, outside deterministic mode and
/// without the classic switch.
pub fn resolve_no_fade(unit_test: bool, deterministic: bool, classic: bool) -> bool {
    !unit_test && !deterministic && !classic
}

#[cfg(test)]
thread_local! {
    static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Forces [`port_no_fade_enabled`] on this thread until the guard drops (tests).
#[cfg(test)]
pub fn force(on: bool) -> ForceGuard {
    FORCED.with(|f| f.set(Some(on)));
    ForceGuard
}

/// See [`force`].
#[cfg(test)]
pub struct ForceGuard;

#[cfg(test)]
impl Drop for ForceGuard {
    fn drop(&mut self) {
        FORCED.with(|f| f.set(None));
    }
}

/// The vehicle maximum the runtime compares against: `n` as the original passes it, or in live play
/// `n` times the factor of `AVENUE_VEHICLE_CAP_SCALE` (1 when unset).
pub fn vehicle_cap(n: i32) -> i32 {
    if !port_no_fade_enabled() {
        return n;
    }
    static SCALE: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    let scale = *SCALE.get_or_init(|| parse_cap_scale(std::env::var("AVENUE_VEHICLE_CAP_SCALE").ok().as_deref()));
    scale_vehicle_cap(n, scale)
}

/// The factor named by `value`: a whole number held within 1..=6, or 1 when absent or unreadable.
pub fn parse_cap_scale(value: Option<&str>) -> i32 {
    value.and_then(|v| v.trim().parse::<i32>().ok()).map_or(1, |v| v.clamp(1, CAP_SCALE_MAX))
}

/// `n * scale`, at most 2400 and never below `n`. Zero or less stays as it is.
pub fn scale_vehicle_cap(n: i32, scale: i32) -> i32 {
    if n <= 0 {
        return n;
    }
    n.saturating_mul(scale).min(CAP_MAX).max(n)
}

/// True for a car at `p` that is part of a queue: it did not move on its last step (`stopped`), or
/// its leader is within one tile of it on the ground.
pub fn is_queued(stopped: bool, p: &[f32; 3], leader: Option<[f32; 3]>) -> bool {
    stopped || leader.is_some_and(|l| (l[0] - p[0]).hypot(l[2] - p[2]) < QUEUE_GAP)
}

/// [`is_queued`] read from the automaton `a` and its leader.
pub fn queued(a: &dyn AutomatonInterface, leader: Option<&Rc<dyn AutomatonInterface>>) -> bool {
    let mut p = [0.0f32; 3];
    a.get_position(&mut p);
    let leader = leader.map(|l| {
        let mut q = [0.0f32; 3];
        l.get_position(&mut q);
        q
    });
    is_queued(a.check_automata_flag(FLAG_STOPPED), &p, leader)
}

/// True when the lookahead may keep a vehicle on the road past the point where the original ends its
/// trip: in live play, for trains and for cars that are not queued.
pub fn keeps_driving(no_fade: bool, is_train: bool, queued: bool) -> bool {
    no_fade && (is_train || !queued)
}

/// What the density-based lookahead does with a lookahead tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookaheadExit {
    /// The car goes on through this exit edge.
    Continue(u8),
    /// The route ends on the tile: the car fades out.
    End,
    /// No exit: the lookahead fails.
    None,
}

/// The exit choice of the density-based lookahead over the edges ranked by the exit-edge ordering (`ranked` of them; a train never goes back out its entry edge `back`): the first with a path from the entry is the exit; a ranked one without a path ends the route unless the car is kept alive. With `no_fade`, the first edge with a path wins first, so a car only ends where no listed edge connects (a dead end or the city edge). The callbacks are read in this order: `is_train` once per edge, `connected` and `keep_alive` as needed.
pub fn resolve_lookahead_exit(
    edges: &[u8; 4],
    ranked: u8,
    back: u8,
    no_fade: bool,
    is_train: impl Fn() -> bool,
    connected: impl Fn(u8) -> bool,
    keep_alive: impl Fn() -> bool,
) -> LookaheadExit {
    if no_fade && let Some(e) = edges.iter().copied().find(|&e| (e != back || !is_train()) && connected(e)) {
        return LookaheadExit::Continue(e);
    }
    for (i, &e) in edges.iter().enumerate() {
        let train = is_train();
        if e != back || !train {
            if connected(e) {
                return LookaheadExit::Continue(e);
            }
            if i < usize::from(ranked) && !keep_alive() {
                return LookaheadExit::End;
            }
        }
    }
    LookaheadExit::None
}

/// True when the network recall must leave the candidate `a` alone: in live play, a free-flowing car the player can see is not recalled; queued cars and cars out of view are thinned out.
pub fn spared_from_recall(a: &dyn AutomatonInterface, leader: Option<&Rc<dyn AutomatonInterface>>) -> bool {
    if !port_no_fade_enabled() {
        return false;
    }
    let Some(view) = ctx().try_view_utility_statics() else { return false };
    let mut p = [0.0f32; 3];
    a.get_position(&mut p);
    spared_on_screen(true, queued(a, leader), &p, |p| view.is_point_in_view_frustum(p))
}

/// The rule of [`spared_from_recall`] for a car at `p`.
pub fn spared_on_screen(no_fade: bool, queued: bool, p: &[f32; 3], in_view: impl FnOnce(&[f32; 3]) -> bool) -> bool {
    no_fade && !queued && in_view(p)
}

/// True when the animation tick keeps an automaton that is off screen rather than removing it: in live play, a traffic car not already fading out, within one view span of the view ([`within_offscreen_margin`]), while the manager's `count` is under 3/4 of its `max`. Past either bound the car fades out, so the count stays bounded.
pub fn offscreen_kept(a: &Rc<dyn AutomatonInterface>, marked_for_remove: bool, count: i32, max: i32) -> bool {
    if !port_no_fade_enabled() || marked_for_remove || !crate::mod_hooks::offscreen_room(count, max) {
        return false;
    }
    if crate::automata::automaton_class_of(a).and_then(|c| c.as_traffic_automaton()).is_none() {
        return false;
    }
    let Some(view) = ctx().try_view_utility_statics() else { return false };
    let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
    view.get_view_frustum_bounding_box(&mut lo, &mut hi);
    let mut p = [0.0f32; 3];
    a.get_position(&mut p);
    keeps_offscreen(true, false, true, count, max, within_offscreen_margin(&p, &lo, &hi))
}

/// The rule of [`offscreen_kept`].
pub fn keeps_offscreen(
    no_fade: bool,
    marked_for_remove: bool,
    is_traffic: bool,
    count: i32,
    max: i32,
    near_view: bool,
) -> bool {
    no_fade && !marked_for_remove && is_traffic && near_view && crate::mod_hooks::offscreen_room(count, max)
}

/// True when `p` lies on the ground (x, z) within the view frustum's bounding box grown by half its
/// span on every side: a box twice the view's size around it.
pub fn within_offscreen_margin(p: &[f32; 3], lo: &[f32; 3], hi: &[f32; 3]) -> bool {
    let near = |v: f32, a: f32, b: f32| {
        let (a, b) = (a.min(b), a.max(b));
        let margin = (b - a) * 0.5;
        v >= a - margin && v <= b + margin
    };
    near(p[0], lo[0], hi[0]) && near(p[2], lo[2], hi[2])
}

#[cfg(test)]
mod tests;
