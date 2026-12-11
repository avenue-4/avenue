//! Behaviour tests of the region map's scrolling: the right-button scroll window's ease-out after a release, its speed
//! at any frame rate in live play, the original's whole-millisecond timer in deterministic runs, and the trackpad
//! swipe that pans the map.
//!
//! The scroll window posts its steps to its notification target; here that is a recorder window, and the posted queue
//! is run after each paint as the window manager runs it once a frame. Time comes from the thread's virtual clock, so
//! the millisecond timer and the live nanosecond reads see the same time.
use super::*;
use av_win::controls::r#gen::WinGen;
use av_win::message::Message;
use av_win::mgr::WindowManager;

/// The preference bytes, all zero: edge scrolling off.
struct Prefs(RefCell<Vec<u8>>);
impl av_iface::app::PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
        std::cell::RefMut::map(self.0.borrow_mut(), |v| &mut v[..])
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |v| &v[..])
    }
}

/// Records the messages it is sent as (type, p1, p2), with the steps read as the region screen reads them.
struct Recorder {
    base: Window,
    got: RefCell<Vec<(u32, i32, i32)>>,
}
impl WinInterface for Recorder {
    av_win::impl_win_plumbing!(base);
    fn do_message(&self, m: &mut Message) -> bool {
        self.got.borrow_mut().push((m.msg_type, m.p1.trunc::<i32>(), m.p2.trunc::<i32>()));
        true
    }
}

/// The right-button press point of every drag here.
const PRESS: (i32, i32) = (400, 300);

/// A scroll window wired to a window manager and a recorder, with the game data's tunables (dead zone 10, full speed
/// at 64 pixels from the press point, speed divisor 0.1: 1 to 540 pixels a second), on the virtual clock.
struct Rig {
    wm: Rc<WindowManager>,
    scroll: Rc<WinRegionScroll>,
    rec: Rc<Recorder>,
    _mode: framework::clock::ThreadDeterministic,
}

impl Rig {
    fn new(deterministic: bool) -> Rig {
        let mode = framework::clock::deterministic_on_this_thread(deterministic);
        framework::clock::install_virtual(1000);
        let prefs: Rc<av_iface::app::Preferences> = Rc::new(Prefs(RefCell::new(vec![0; 0x1000])));
        ctx().set_preferences(Some(prefs));
        let wm = WindowManager::new();
        let scroll = WinRegionScroll::new();
        scroll.set_window_manager(Some(&wm));
        scroll.put_dead_radius(10);
        scroll.put_max_radius(64);
        scroll.put_speed_divisor(0.1);
        let rec = av_win::win::finish_new(Recorder { base: Window::new(), got: RefCell::default() });
        let target: WinRef = rec.clone();
        wm.add_window_to_valid_list(&target);
        scroll.set_notification_target(Some(&target));
        // The first paint only starts the timer.
        scroll.on_paint();
        Rig { wm, scroll, rec, _mode: mode }
    }

    /// Holds the right button down with the mouse `dx` pixels right of the press point.
    fn hold(&self, dx: i32) {
        self.scroll.put_mouse_down(PRESS);
        self.scroll.put_mouse_scroll(true);
        self.scroll.mouse_move_vector(PRESS.0 + dx, PRESS.1);
    }

    /// Releases the right button.
    fn release(&self) {
        self.scroll.on_mouse_up_r(PRESS.0, PRESS.1, 0);
    }

    /// One frame `ns` nanoseconds after the last: the scroll window's paint, then the posted queue.
    fn frame(&self, ns: u64) -> Vec<(u32, i32, i32)> {
        framework::clock::advance_units(ns);
        self.scroll.on_paint();
        self.wm.process_posted_messages();
        self.rec.got.take()
    }

    /// `frames` frames of `ns` nanoseconds each; every message they posted, in order.
    fn frames(&self, frames: u32, ns: u64) -> Vec<(u32, i32, i32)> {
        (0..frames).flat_map(|_| self.frame(ns)).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        ctx().set_preferences(None);
        framework::clock::uninstall_virtual();
    }
}

/// The steps (x, in 1/256 pixel) of the scroll messages among `msgs`.
fn steps(msgs: &[(u32, i32, i32)]) -> Vec<i32> {
    msgs.iter().filter(|m| m.0 == MSG_REGION_SCROLL).map(|m| m.1).collect()
}

/// How many messages of type `t` are among `msgs`.
fn count(msgs: &[(u32, i32, i32)], t: u32) -> usize {
    msgs.iter().filter(|m| m.0 == t).count()
}

/// The original builds the scroll window with a velocity factor of 5.0 next to the 3.0 speed divisor (the game data's
/// unread tunable 0.2 says the same), and the factor is what times the ease-out after a release: the speed drops
/// linearly by five times itself each second, so at 1 ms frames the stop message comes 200 frames after the release
/// and the map slides a tenth of a second's worth of the release speed, in deterministic runs and in live play.
/// The port had 0.0, and the map never stopped.
#[test]
fn the_velocity_factor_is_the_originals_five() {
    let s = WinRegionScroll::new_unattached();
    assert_eq!((s.velocity_scale(), s.speed_divisor()), (5.0, 3.0));
    assert_eq!((s.dead_radius(), s.max_radius()), (10, 32));
    for deterministic in [true, false] {
        let rig = Rig::new(deterministic);
        rig.hold(40);
        let speed = f64::from(rig.scroll.mouse_vector()[0]);
        rig.frames(30, 16_000_000);
        rig.release();
        let after = rig.frames(300, 1_000_000);
        let stop = after.iter().position(|m| m.0 == MSG_REGION_SCROLL_STOP).expect("the stop message");
        let eased = steps(&after[..stop]);
        assert!((199..=201).contains(&eased.len()), "{} frames (deterministic: {deterministic})", eased.len());
        let slid = eased.iter().map(|&s| f64::from(s)).sum::<f64>() / 256.0;
        // Deterministic steps truncate to 1/256 pixel each, losing under a pixel over the 200 steps.
        let lost = if deterministic { 200.0 / 256.0 } else { 0.01 };
        assert!(slid <= speed / 10.0 + 0.01 && slid >= speed / 10.0 - lost, "{slid} of {} px", speed / 10.0);
    }
}

/// A released right-button drag eases out in a fifth of a second and posts the stop message, after which nothing more
/// is posted. With a velocity factor of zero the last speed was kept forever: the map kept sliding after the release
/// until it hit the region's edge, and the stop message never came.
#[test]
fn a_released_drag_eases_out_and_stops() {
    for deterministic in [true, false] {
        let rig = Rig::new(deterministic);
        rig.hold(40);
        let held = rig.frames(30, 16_000_000);
        assert_eq!(count(&held, MSG_REGION_SCROLL_START), 1);
        assert!(steps(&held).iter().all(|&s| s > 0));
        rig.release();
        let after = rig.frames(16, 16_000_000);
        let stop = after.iter().position(|m| m.0 == MSG_REGION_SCROLL_STOP);
        let stop = stop.unwrap_or_else(|| panic!("no stop message after the release (deterministic: {deterministic})"));
        assert_eq!(count(&after, MSG_REGION_SCROLL_STOP), 1);
        assert_eq!(count(&after, MSG_REGION_SCROLL_START), 0);
        let eased = steps(&after[..stop]);
        // 0.2 s at 16 ms a frame: the step shrinks every frame until it is gone.
        assert!((12..=14).contains(&eased.len()), "{eased:?}");
        assert!(eased.windows(2).all(|w| w[1] < w[0]), "{eased:?}");
        assert_eq!(rig.frames(10, 16_000_000), vec![], "nothing after the stop");
        assert_eq!(rig.scroll.scroll(), [0.0, 0.0]);
    }
}

/// In deterministic runs the paint keeps the original's timer: whole milliseconds, read once a paint, each step the
/// speed times those milliseconds, truncated to 1/256 pixel. At 2000 frames a second the timer reads 0 and 1
/// millisecond in turn, and the steps follow it exactly.
#[test]
fn deterministic_paints_keep_the_whole_millisecond_timer() {
    let rig = Rig::new(true);
    rig.hold(40);
    let speed = rig.scroll.mouse_vector()[0];
    let msgs = rig.frames(8, 500_000);
    let one_ms = cvttss2si(speed * (1.0 / 1000.0) * 256.0);
    assert_eq!(steps(&msgs), [0, one_ms, 0, one_ms, 0, one_ms, 0, one_ms]);
}

/// The total distance a drag covers: `held_s` seconds at `dx` pixels from the press point, then the release and its
/// ease-out, at `fps` frames a second of live play. Returns (the distance in pixels, the stop message's time after the
/// release in seconds).
fn live_drag(dx: i32, held_s: f64, fps: f64) -> (f64, f64) {
    let rig = Rig::new(false);
    let ns = (1e9 / fps).round() as u64;
    rig.hold(dx);
    let held = rig.frames((held_s * fps).round() as u32, ns);
    rig.release();
    let mut after = Vec::new();
    let mut stop_s = None;
    for i in 1..=(fps as u32) {
        let m = rig.frame(ns);
        if stop_s.is_none() && count(&m, MSG_REGION_SCROLL_STOP) == 1 {
            stop_s = Some(f64::from(i) / fps);
        }
        after.extend(m);
    }
    let total: i64 = steps(&held).iter().chain(steps(&after).iter()).map(|&s| i64::from(s)).sum();
    (total as f64 / 256.0, stop_s.expect("the ease-out stops"))
}

/// In live play the map moves the same distance at 60, 144, 700 and 2000 frames a second: the paint measures its
/// frame time to the nanosecond, carries the step's fraction of 1/256 pixel to the next frame, and integrates the
/// ease-out exactly. A whole-millisecond timer made each frame at 2000 fps 0 or 1 ms long, and the truncation dropped
/// every step under 1/256 pixel: a slow drag (2 pixels a second) did not move at all.
#[test]
fn live_scrolling_covers_the_same_distance_at_any_frame_rate() {
    for dx in [12, 40, 70] {
        let speed = {
            let rig = Rig::new(false);
            rig.hold(dx);
            f64::from(rig.scroll.mouse_vector()[0])
        };
        // Half a second held, then the ease-out: a linear fall to zero in 0.2 s covers speed * 0.1.
        let expected = speed * 0.5 + speed * 0.1;
        for fps in [60.0f64, 144.0, 700.0, 2000.0] {
            let (dist, stop_s) = live_drag(dx, 0.5, fps);
            assert!(
                (dist - expected).abs() <= expected * 0.01 + 1.0 / 256.0,
                "dx {dx} at {fps} fps: {dist} px, expected {expected}"
            );
            assert!(stop_s <= 0.2 + 2.0 / fps + 1e-9, "dx {dx} at {fps} fps: stopped after {stop_s} s");
        }
    }
}

/// While the button is held still, every live frame posts a step that moves the map, at any frame rate: a frame that
/// moved nothing (a 0 ms timer read, or a step truncated to zero) left the map still for that frame between frames
/// that moved it. A continuous drag posts the start message once and the stop message never.
#[test]
fn a_held_live_drag_moves_the_map_on_every_frame() {
    for fps in [144.0f64, 700.0, 2000.0] {
        let rig = Rig::new(false);
        let ns = (1e9 / fps).round() as u64;
        rig.hold(70);
        let msgs = rig.frames(200, ns);
        assert_eq!(count(&msgs, MSG_REGION_SCROLL_START), 1);
        assert_eq!(count(&msgs, MSG_REGION_SCROLL_STOP), 0);
        let s = steps(&msgs);
        assert_eq!(s.len(), 200);
        assert!(s.iter().all(|&v| v > 0), "{fps} fps: {s:?}");
        let (lo, hi) = (s.iter().min().copied().unwrap_or(0), s.iter().max().copied().unwrap_or(0));
        assert!(hi - lo <= 1, "{fps} fps: steps vary from {lo} to {hi}");
    }
}

/// A region screen with a view position and base limits, for the trackpad swipe.
fn screen_with_limits(limits: [i32; 4]) -> Rc<WinRegionScreen> {
    let s = WinRegionScreen::new();
    s.put_base_limits(limits);
    s.put_view_pos([0.0, 0.0]);
    s
}

/// A two-finger swipe moves the map with the fingers (the view position goes the other way), and the position stays
/// inside the region's base limits as the paint's clamp keeps it, for a standard region and a giant city's.
#[test]
fn a_swipe_pans_the_region_inside_its_limits() {
    for rect in [[0, 0, 15, 15], [0, 0, 63, 63]] {
        let (limits, _) = compute_base_limits_math(rect, [150, 150], 1280, 800);
        let s = screen_with_limits(limits);
        let mid = [((limits[0] + limits[2]) / 2) as f32, ((limits[1] + limits[3]) / 2) as f32];
        s.put_view_pos(mid);
        assert!(s.pan_by_swipe(10.0, -4.0));
        assert_eq!(s.view_pos(), [mid[0] - 10.0, mid[1] + 4.0]);
        assert!(s.pan_by_swipe(1.0e7, -1.0e7));
        assert_eq!(s.view_pos(), [limits[0] as f32, limits[3] as f32]);
        assert!(s.pan_by_swipe(-1.0e7, 1.0e7));
        assert_eq!(s.view_pos(), [limits[2] as f32, limits[1] as f32]);
    }
}

/// A swipe that does not move (zero, or not a number) is not taken, and leaves the position alone.
#[test]
fn a_swipe_without_movement_is_not_taken() {
    let s = screen_with_limits([-100, -50, 100, 50]);
    s.put_view_pos([3.0, 4.0]);
    for (dx, dy) in [(0.0, 0.0), (f64::NAN, 1.0), (1.0, f64::INFINITY)] {
        assert!(!s.pan_by_swipe(dx, dy));
        assert_eq!(s.view_pos(), [3.0, 4.0]);
    }
}

/// The swipe belongs to the map where the cursor is over the map: the screen itself, a window of the region view (a
/// city's signpost) or one of the map's layers. Over a panel or anything else (the HTML HUD, a dialog) the swipe goes
/// to that window, and with nothing under the cursor nobody takes it.
#[test]
fn only_the_map_takes_the_swipe() {
    let s = screen_with_limits([-100, -50, 100, 50]);
    let me: WinRef = s.clone();
    // The parent links are all the walk reads (a child add would also run each window's Init, and the region view's
    // loads the game's art).
    let attach = |child: &WinRef, parent: &WinRef| assert!(child.set_parent_win(Some(parent)));
    let view = crate::win_region_view::WinRegionView::new();
    let view_ref: WinRef = view.clone();
    attach(&view_ref, &me);
    s.region_view.replace(Some(view));
    let scroll = WinRegionScroll::new();
    let scroll_ref: WinRef = scroll.clone();
    attach(&scroll_ref, &me);
    s.scroll.replace(Some(scroll));
    let signpost: WinRef = WinGen::new();
    attach(&signpost, &view_ref);
    let panel: WinRef = WinGen::new();
    attach(&panel, &me);
    let button: WinRef = WinGen::new();
    attach(&button, &panel);
    let elsewhere: WinRef = WinGen::new();

    for (w, takes) in [
        (&me, true),
        (&view_ref, true),
        (&signpost, true),
        (&scroll_ref, true),
        (&panel, false),
        (&button, false),
        (&elsewhere, false),
    ] {
        assert_eq!(s.takes_map_gesture(Some(w)), takes, "window {}", w.win().handle());
    }
    assert!(!s.takes_map_gesture(None));
}

/// Many small swipes add up to the fingers' path: a thousand 0.3-pixel swipes one way and a thousand back leave the
/// map within 1/256 pixel of where it started, on a giant city's region far from the origin, and a swipe of a
/// hundredth of a pixel still moves the map.
/// Why: the trackpad reports fractional pixels many times a second; a pan that rounded each swipe, or lost the part
/// under the position's precision, made a slow swipe stand still and the map creep away from the fingers.
#[test]
fn small_swipes_add_up_without_drift() {
    let (limits, _) = compute_base_limits_math([0, 0, 63, 63], [150, 150], 1280, 800);
    let s = screen_with_limits(limits);
    let start = [(limits[2] - 400) as f32 + 0.5, (limits[1] + 400) as f32 + 0.25];
    s.put_view_pos(start);
    let off = |s: &WinRegionScreen| [f64::from(s.view_pos()[0] - start[0]), f64::from(s.view_pos()[1] - start[1])];
    for _ in 0..1000 {
        assert!(s.pan_by_swipe(0.3, -0.3));
    }
    let [x, y] = off(&s);
    assert!((x + 300.0).abs() < 1.0 / 256.0 && (y - 300.0).abs() < 1.0 / 256.0, "there: {x} {y}");
    for _ in 0..1000 {
        assert!(s.pan_by_swipe(-0.3, 0.3));
    }
    let [x, y] = off(&s);
    assert!(x.abs() < 1.0 / 256.0 && y.abs() < 1.0 / 256.0, "back: {x} {y}");
    let before = s.view_pos();
    assert!(s.pan_by_swipe(0.01, -0.01));
    assert!(s.view_pos()[0] < before[0] && s.view_pos()[1] > before[1], "{before:?} {:?}", s.view_pos());

    // The map moved by something else (a drag, a slide): the next swipe starts from there.
    s.put_view_pos([10.0, 20.0]);
    assert!(s.pan_by_swipe(1.0, 1.0));
    assert_eq!(s.view_pos(), [9.0, 19.0]);
    // Past the edge the map stops at the limit, and a swipe back moves it from the limit, not from beyond it.
    assert!(s.pan_by_swipe(1.0e7, 0.0));
    assert_eq!(s.view_pos()[0], limits[0] as f32);
    assert!(s.pan_by_swipe(-10.0, 0.0));
    assert_eq!(s.view_pos()[0], (limits[0] + 10) as f32);
}

/// A swipe ends the slide toward a picked city: the fingers take the map over and the slide does not pull it back on
/// the next paint.
/// Why: a slide still running after the swipe moved the map back toward its target frame after frame, a jump
/// between the fingers' position and the slide's.
#[test]
fn a_swipe_ends_a_slide() {
    let s = screen_with_limits([-1000, -1000, 1000, 1000]);
    s.put_sliding(1);
    assert!(s.pan_by_swipe(5.0, 5.0));
    assert_eq!(s.sliding(), 0);
    assert_eq!(s.view_pos(), [-5.0, -5.0]);
}
