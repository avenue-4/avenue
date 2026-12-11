//! Behaviour of the 24-hour clock: time-of-day setters and their wrap rules, the magnification
//! clamp, day and night windows, user pause versus hidden pause, idle-driven progression with the
//! magnification as a speed multiplier, the visual time modes and their messages, the cheat
//! commands, the save format and the service lifecycle.

use super::*;
use av_base::Service;
use av_testkit::{FakePropertyHolder, FakeValue, Msg, World};

const NOON: u32 = 43200;

/// A World with a recording message bus, so the clock's posts can be read back.
fn bus() -> World {
    World::builder().bus().build()
}

/// `(type, data2, data3)` of every message posted so far.
fn posted(w: &World) -> Vec<(u32, u64, u64)> {
    w.sent().iter().map(|s| (s.id, s.data(2), s.data(3))).collect()
}

fn hms(c: &TwentyFourHourClock) -> (u32, u32, i32) {
    (
        TwentyFourHourClockInterface::get_hour(c),
        TwentyFourHourClockInterface::get_minute(c),
        TwentyFourHourClockInterface::get_seconds(c),
    )
}

fn magnification(c: &TwentyFourHourClock) -> f32 {
    let mut m = 0.0;
    TwentyFourHourClockInterface::get_time_magnification(c, &mut m);
    m
}

/// A clock whose timer was restarted at tick 1000 (a zero start would read as "stopped").
fn running_clock() -> Rc<TwentyFourHourClock> {
    set_fake_ticks(Some(1000));
    let c = TwentyFourHourClock::new();
    c.e2e_restart_timer();
    c
}

/// Advances the fake tick source to `ms` and runs one idle pass.
fn idle_at(c: &TwentyFourHourClock, ms: u32) {
    set_fake_ticks(Some(ms));
    assert!(c.on_idle(0));
}

fn cheat(id: u32, text: &str) -> MessageRef {
    Msg::new().data(1, u64::from(id)).string(text).message(MSG_CHEAT)
}

/// Behaviour: a new clock reads 12:00:00, magnification 100 in [0.05, 2000], night from 20h to 4h, unpaused, visual mode 0.
/// Why: these are the boot values of the original constructor.
#[test]
fn defaults_are_noon_and_magnification_100() {
    let c = TwentyFourHourClock::new();
    assert_eq!(hms(&c), (12, 0, 0));
    assert_eq!(TwentyFourHourClockInterface::get_visual_hour(&*c), 12);
    assert_eq!(
        (TwentyFourHourClockInterface::get_visual_minute(&*c), TwentyFourHourClockInterface::get_visual_seconds(&*c)),
        (0, 0)
    );
    assert_eq!(TwentyFourHourClockInterface::get_time_percentage(&*c), 0.5);
    assert_eq!(TwentyFourHourClockInterface::get_visual_time_percentage(&*c), 0.5);
    assert_eq!(magnification(&c), 100.0);
    let (mut lo, mut hi) = (0.0, 0.0);
    TwentyFourHourClockInterface::get_time_magnification_min_max(&*c, &mut lo, &mut hi);
    assert_eq!((lo, hi), (0.05, 2000.0));
    assert_eq!(
        (TwentyFourHourClockInterface::get_event_hour(&*c, 0), TwentyFourHourClockInterface::get_event_hour(&*c, 1)),
        (20, 4)
    );
    assert!(!TwentyFourHourClockInterface::is_paused(&*c) && !TwentyFourHourClockInterface::is_hidden_paused(&*c));
    assert!(!TwentyFourHourClockInterface::is_night(&*c));
    assert_eq!(TwentyFourHourClockInterface::get_visual_time_mode(&*c).0, 0);
}

/// Behaviour: the hour, minute and second getters split the seconds-of-day value.
/// Why: every reader of the clock derives its fields from that single value.
#[test]
fn getters_split_seconds_of_day() {
    let c = TwentyFourHourClock::new();
    for (t, want) in [(0, (0, 0, 0)), (3661, (1, 1, 1)), (86399, (23, 59, 59)), (45296, (12, 34, 56))] {
        c.set_s_time_percentage(t);
        assert_eq!(hms(&c), want, "seconds {t}");
    }
    c.change_visual_time(86399);
    assert_eq!(TwentyFourHourClockInterface::get_visual_hour(&*c), 23);
    assert_eq!(
        (TwentyFourHourClockInterface::get_visual_minute(&*c), TwentyFourHourClockInterface::get_visual_seconds(&*c)),
        (59, 59)
    );
}

/// Behaviour: `set_hour` wraps modulo 24, puts the time at the top of that hour and posts hour then minute changed (both carrying the hour).
/// Why: the cheat and the UI may pass any hour; listeners resync on both messages.
#[test]
fn set_hour_wraps_and_posts_hour_then_minute() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    c.set_s_time_percentage(NOON + 754);
    TwentyFourHourClockInterface::set_hour(&*c, 31);
    assert_eq!(hms(&c), (7, 0, 0));
    assert_eq!(posted(&w), vec![(MSG_HOUR_CHANGED, 7, 0), (MSG_MINUTE_CHANGED, 7, 0)]);
    w.clear_sent();
    TwentyFourHourClockInterface::set_hour(&*c, 24);
    assert_eq!(hms(&c), (0, 0, 0));
    TwentyFourHourClockInterface::set_hour(&*c, 47);
    assert_eq!(hms(&c), (23, 0, 0));
    assert_eq!(posted(&w).len(), 4);
}

/// Behaviour: setting the hour the clock already shows (directly or after the wrap) changes nothing, minutes included, and posts nothing.
/// Why: the setter compares the wrapped hour with the current one before writing.
#[test]
fn set_same_hour_is_silent_and_keeps_minutes() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    c.set_s_time_percentage(NOON + 754);
    TwentyFourHourClockInterface::set_hour(&*c, 12);
    TwentyFourHourClockInterface::set_hour(&*c, 36);
    assert_eq!(hms(&c), (12, 12, 34));
    assert!(posted(&w).is_empty());
}

/// Behaviour: `set_minute` wraps modulo 60, keeps the hour and zeroes the seconds; `set_seconds` wraps modulo 60 and keeps hour and minute.
/// Why: both rebuild the time from the current hour (and minute) plus the clamped field.
#[test]
fn set_minute_and_seconds_wrap_and_keep_the_rest() {
    let c = TwentyFourHourClock::new();
    c.set_s_time_percentage(13 * 3600 + 20 * 60 + 45);
    TwentyFourHourClockInterface::set_minute(&*c, 75);
    assert_eq!(hms(&c), (13, 15, 0));
    TwentyFourHourClockInterface::set_minute(&*c, 59);
    assert_eq!(hms(&c), (13, 59, 0));
    TwentyFourHourClockInterface::set_seconds(&*c, 125);
    assert_eq!(hms(&c), (13, 59, 5));
    TwentyFourHourClockInterface::set_seconds(&*c, 59);
    assert_eq!(hms(&c), (13, 59, 59));
    TwentyFourHourClockInterface::set_minute(&*c, 60);
    assert_eq!(hms(&c), (13, 0, 0));
}

/// Behaviour: the fraction setter multiplies by 86400, truncates and wraps within one day; 1.0 reads back as midnight and a negative fraction wraps through the u32 value.
/// Why: the original truncates to 64 bits and keeps the low 32 before the modulo.
#[test]
fn time_percentage_wraps_within_a_day() {
    let c = TwentyFourHourClock::new();
    for (p, want) in [(0.0, 0), (0.25, 21600), (0.5, 43200), (1.0, 0), (1.25, 21600), (-0.25, 1696)] {
        TwentyFourHourClockInterface::set_time_percentage(&*c, &Percentage(p));
        assert_eq!(c.s_time_percentage(), want, "fraction {p}");
    }
    TwentyFourHourClockInterface::set_time_percentage(&*c, &Percentage(0.75));
    assert_eq!(TwentyFourHourClockInterface::get_time_percentage(&*c), 0.75);
    assert_eq!(hms(&c), (18, 0, 0));
}

/// Behaviour: the magnification is clamped to [min, max]; NaN is stored unchanged; the setter always reports true.
/// Why: the speed multiplier is user-controllable through a cheat and must stay in range.
#[test]
fn magnification_is_clamped_to_its_range() {
    let c = TwentyFourHourClock::new();
    assert!(TwentyFourHourClockInterface::set_time_magnification(&*c, 5000.0));
    assert_eq!(magnification(&c), 2000.0);
    assert!(TwentyFourHourClockInterface::set_time_magnification(&*c, 0.0));
    assert_eq!(magnification(&c), 0.05);
    assert!(TwentyFourHourClockInterface::set_time_magnification(&*c, -10.0));
    assert_eq!(magnification(&c), 0.05);
    assert!(TwentyFourHourClockInterface::set_time_magnification(&*c, 250.0));
    assert_eq!(magnification(&c), 250.0);
    assert!(TwentyFourHourClockInterface::set_time_magnification(&*c, f32::NAN));
    assert!(magnification(&c).is_nan());
}

/// Behaviour: the range setter stores the minimum as given and takes the larger argument as the maximum, so an inverted pair collapses to the minimum.
/// Why: the original keeps the maximum at least as large as the minimum.
#[test]
fn range_setter_keeps_max_at_least_min() {
    let c = TwentyFourHourClock::new();
    let read = |c: &TwentyFourHourClock| {
        let (mut lo, mut hi) = (0.0, 0.0);
        TwentyFourHourClockInterface::get_time_magnification_min_max(c, &mut lo, &mut hi);
        (lo, hi)
    };
    assert!(TwentyFourHourClockInterface::set_time_magnification_min_max(&*c, 1.0, 10.0));
    assert_eq!(read(&c), (1.0, 10.0));
    assert!(TwentyFourHourClockInterface::set_time_magnification_min_max(&*c, 10.0, 5.0));
    assert_eq!(read(&c), (10.0, 10.0));
    assert_eq!(magnification(&c), 100.0, "changing the range does not re-clamp the stored value");
    TwentyFourHourClockInterface::set_time_magnification(&*c, 3.0);
    assert_eq!(magnification(&c), 10.0);
}

/// Behaviour: event hour indices other than 0 and 1 read 0.
/// Why: there are only two event hours (night start and day start).
#[test]
fn event_hour_index_bounds() {
    let c = TwentyFourHourClock::new();
    c.set_s_event_hours([21, 6]);
    assert_eq!(TwentyFourHourClockInterface::get_event_hour(&*c, 0), 21);
    assert_eq!(TwentyFourHourClockInterface::get_event_hour(&*c, 1), 6);
    for i in [-1, 2, i32::MAX, i32::MIN] {
        assert_eq!(TwentyFourHourClockInterface::get_event_hour(&*c, i), 0);
    }
}

/// Behaviour: with the default window, hours 20..=23 and 0..=3 are night and 4..=19 are day.
/// Why: night starts at event hour 0 and ends at event hour 1, wrapping through midnight.
#[test]
fn default_night_window_wraps_through_midnight() {
    for h in 0..24 {
        let want = h >= 20 || h < 4;
        assert_eq!(is_night_hour(h, 20, 4), want, "hour {h}");
    }
}

/// Behaviour: a window that does not cross midnight, an empty window and hours past 23 follow the modular rule.
/// Why: the original compares offsets modulo 24, so any start and end pair is valid.
#[test]
fn custom_night_windows() {
    let night: Vec<u32> = (0..24).filter(|&h| is_night_hour(h, 1, 5)).collect();
    assert_eq!(night, [1, 2, 3, 4]);
    assert!((0..24).all(|h| !is_night_hour(h, 7, 7)), "equal start and end is never night");
    assert_eq!(is_night_hour(25, 20, 4), is_night_hour(1, 20, 4));
    assert!(is_night_hour(22, 22, 6) && !is_night_hour(6, 22, 6) && is_night_hour(5, 22, 6));
}

/// Behaviour: `is_night` follows the visual hour, not the simulated hour.
/// Why: lighting and headlights follow what the player sees, which the visual time modes may freeze.
#[test]
fn is_night_reads_the_visual_hour() {
    let c = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::set_hour(&*c, 22);
    assert!(!TwentyFourHourClockInterface::is_night(&*c), "the visual hour is still noon");
    c.change_visual_time(22 * 3600);
    assert!(TwentyFourHourClockInterface::is_night(&*c));
    c.change_visual_time(4 * 3600);
    assert!(!TwentyFourHourClockInterface::is_night(&*c));
    c.set_s_event_hours([3, 5]);
    assert!(TwentyFourHourClockInterface::is_night(&*c), "the event hours decide");
}

/// Behaviour: user pauses nest; only the first pause and the last resume post `ClockPause` (1, then 0).
/// Why: several UI pieces pause the clock independently; listeners see one edge each way.
#[test]
fn user_pause_nests_and_posts_only_on_edges() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    assert!(TwentyFourHourClockInterface::pause(&*c, true));
    assert!(TwentyFourHourClockInterface::pause(&*c, true));
    assert!(TwentyFourHourClockInterface::is_paused(&*c));
    assert!(TwentyFourHourClockInterface::pause(&*c, false));
    assert!(TwentyFourHourClockInterface::is_paused(&*c), "one pause is still held");
    assert!(TwentyFourHourClockInterface::pause(&*c, false));
    assert!(!TwentyFourHourClockInterface::is_paused(&*c));
    assert_eq!(posted(&w), vec![(MSG_PAUSE, 1, 0), (MSG_PAUSE, 0, 0)]);
}

/// Behaviour: resuming a clock that is not paused is ignored: the count stays 0 and nothing is posted.
/// Why: an unbalanced resume must not leave the count negative.
#[test]
fn unbalanced_resume_is_ignored() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    assert!(TwentyFourHourClockInterface::pause(&*c, false));
    assert!(TwentyFourHourClockInterface::hidden_pause(&*c, false));
    assert_eq!((c.s_pause_count(), c.s_hidden_pause_count()), (0, 0));
    assert!(posted(&w).is_empty());
    TwentyFourHourClockInterface::pause(&*c, true);
    assert!(TwentyFourHourClockInterface::is_paused(&*c), "a later pause still takes effect at once");
}

/// Behaviour: the hidden pause has its own count and message, and does not report as a user pause.
/// Why: the game hides pauses it imposes (e.g. modal tools) from the pause UI.
#[test]
fn hidden_pause_is_separate_from_user_pause() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::hidden_pause(&*c, true);
    TwentyFourHourClockInterface::hidden_pause(&*c, true);
    assert!(TwentyFourHourClockInterface::is_hidden_paused(&*c) && !TwentyFourHourClockInterface::is_paused(&*c));
    TwentyFourHourClockInterface::pause(&*c, true);
    TwentyFourHourClockInterface::hidden_pause(&*c, false);
    TwentyFourHourClockInterface::hidden_pause(&*c, false);
    assert!(!TwentyFourHourClockInterface::is_hidden_paused(&*c) && TwentyFourHourClockInterface::is_paused(&*c));
    assert_eq!(posted(&w), vec![(MSG_HIDDEN_PAUSE, 1, 0), (MSG_PAUSE, 1, 0), (MSG_HIDDEN_PAUSE, 0, 0)]);
}

/// Behaviour: the timer stops at the first pause of either kind and restarts only when both counts are back to zero.
/// Why: the two pause kinds share one timer.
#[test]
fn timer_runs_only_when_both_pause_counts_are_zero() {
    let c = running_clock();
    let running = |c: &TwentyFourHourClock| c.timer.borrow().start != 0;
    assert!(running(&c));
    set_fake_ticks(Some(2000));
    TwentyFourHourClockInterface::pause(&*c, true);
    assert!(!running(&c));
    TwentyFourHourClockInterface::hidden_pause(&*c, true);
    TwentyFourHourClockInterface::pause(&*c, false);
    assert!(!running(&c), "the hidden pause still holds the timer");
    set_fake_ticks(Some(3000));
    TwentyFourHourClockInterface::hidden_pause(&*c, false);
    assert!(running(&c));
    assert_eq!(c.timer.borrow().start, 3000);
    assert_eq!(c.timer.borrow().elapsed, 1000, "only the time before the pause was kept");
}

/// Behaviour: an idle pass adds the elapsed real time times the magnification to the time of day, then restarts the timer.
/// Why: the magnification is the clock's speed multiplier (100 = 100 game seconds per real second).
#[test]
fn idle_advances_by_elapsed_times_magnification() {
    let _w = bus();
    let c = running_clock();
    idle_at(&c, 2000);
    assert_eq!(c.s_time_percentage(), NOON + 100);
    assert_eq!(c.timer.borrow().start, 2000, "restarted");
    TwentyFourHourClockInterface::set_time_magnification(&*c, 250.0);
    idle_at(&c, 2400);
    assert_eq!(c.s_time_percentage(), NOON + 200);
    TwentyFourHourClockInterface::set_time_magnification(&*c, 1.0);
    idle_at(&c, 2400 + 70_000);
    assert_eq!(c.s_time_percentage(), NOON + 270);
}

/// Behaviour: a step under 61 game seconds is skipped without restarting the timer, so short idle intervals add up.
/// Why: the clock only moves in steps of at least one minute.
#[test]
fn short_idle_steps_accumulate() {
    let _w = bus();
    let c = running_clock();
    idle_at(&c, 1300);
    idle_at(&c, 1600);
    assert_eq!(c.s_time_percentage(), NOON);
    assert_eq!(c.timer.borrow().start, 1000, "not restarted");
    idle_at(&c, 1610);
    assert_eq!(c.s_time_percentage(), NOON + 61);
}

/// Behaviour: one idle step is capped at 1200 game seconds however long the gap.
/// Why: a long stall (e.g. a loading screen) must not skip hours of game time.
#[test]
fn idle_step_is_capped_at_1200_seconds() {
    let _w = bus();
    let c = running_clock();
    idle_at(&c, 1000 + 3_600_000);
    assert_eq!(c.s_time_percentage(), NOON + 1200);
}

/// Behaviour: time wraps past midnight, posting hour 0 and minute 0 messages.
/// Why: the clock is a 24-hour cycle with no day counter.
#[test]
fn idle_wraps_past_midnight() {
    let w = bus();
    let c = running_clock();
    c.set_s_time_percentage(86000);
    idle_at(&c, 1000 + 12_000);
    assert_eq!(c.s_time_percentage(), 800);
    assert_eq!(hms(&c), (0, 13, 20));
    let sim: Vec<_> = posted(&w).into_iter().filter(|m| m.0 == MSG_HOUR_CHANGED || m.0 == MSG_MINUTE_CHANGED).collect();
    assert_eq!(sim, vec![(MSG_HOUR_CHANGED, 0, 0), (MSG_MINUTE_CHANGED, 0, 0)]);
}

/// Behaviour: while paused or hidden-paused, idle passes leave the time alone.
/// Why: both pause kinds stop game time.
#[test]
fn idle_does_nothing_while_paused() {
    let _w = bus();
    let c = running_clock();
    TwentyFourHourClockInterface::pause(&*c, true);
    idle_at(&c, 500_000);
    assert_eq!(c.s_time_percentage(), NOON);
    TwentyFourHourClockInterface::pause(&*c, false);
    TwentyFourHourClockInterface::hidden_pause(&*c, true);
    idle_at(&c, 900_000);
    assert_eq!(c.s_time_percentage(), NOON);
}

/// Behaviour: real time spent paused does not count once the clock resumes; time before the pause still does.
/// Why: the timer is stopped, not restarted, by the pause.
#[test]
fn paused_real_time_is_not_counted() {
    let _w = bus();
    let c = running_clock();
    set_fake_ticks(Some(1300));
    TwentyFourHourClockInterface::pause(&*c, true);
    set_fake_ticks(Some(50_000));
    TwentyFourHourClockInterface::pause(&*c, false);
    idle_at(&c, 50_400);
    assert_eq!(c.s_time_percentage(), NOON + 70, "300 ms before and 400 ms after the pause");
}

/// Behaviour: within one hour, idle posts minute changed (and visual minute changed) only when the 5-minute bucket changes.
/// Why: listeners update the clock display every five game minutes.
#[test]
fn idle_posts_minute_messages_per_five_minute_bucket() {
    let w = bus();
    let c = running_clock();
    idle_at(&c, 2000);
    assert!(posted(&w).is_empty(), "12:01:40 is still in the first bucket");
    idle_at(&c, 4000);
    assert_eq!(hms(&c), (12, 5, 0));
    assert_eq!(posted(&w), vec![(MSG_MINUTE_CHANGED, 12, 5), (MSG_VISUAL_MINUTE_CHANGED, 12, 5)]);
}

/// Behaviour: crossing into the night hour posts hour, minute, visual hour, visual minute, then `DayNight` with 0 (night).
/// Why: data 1 means day and 0 means night, which is what the lot developer and the vehicles switch on.
#[test]
fn idle_crossing_into_night_posts_day_night() {
    let w = bus();
    let c = running_clock();
    let t = 19 * 3600 + 59 * 60;
    c.set_s_time_percentage(t);
    c.change_visual_time(t);
    w.clear_sent();
    idle_at(&c, 2200);
    assert_eq!(hms(&c), (20, 1, 0));
    assert_eq!(
        posted(&w),
        vec![
            (MSG_HOUR_CHANGED, 20, 0),
            (MSG_MINUTE_CHANGED, 20, 0),
            (MSG_VISUAL_HOUR_CHANGED, 20, 0),
            (MSG_VISUAL_MINUTE_CHANGED, 20, 0),
            (MSG_DAY_NIGHT, 0, 0),
        ]
    );
    assert!(TwentyFourHourClockInterface::is_night(&*c));
}

/// Behaviour: crossing from night into day posts `DayNight` with 1; a crossing inside the night posts no `DayNight`.
/// Why: only transitions of the day/night state are announced.
#[test]
fn visual_change_posts_day_night_only_on_transitions() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    c.change_visual_time(2 * 3600);
    w.clear_sent();
    c.change_visual_time(3 * 3600);
    assert_eq!(posted(&w), vec![(MSG_VISUAL_HOUR_CHANGED, 3, 0), (MSG_VISUAL_MINUTE_CHANGED, 3, 0)]);
    w.clear_sent();
    c.change_visual_time(4 * 3600);
    assert_eq!(posted(&w).last(), Some(&(MSG_DAY_NIGHT, 1, 0)));
    w.clear_sent();
    c.change_visual_time(4 * 3600);
    c.change_visual_time(4 * 3600 + 120);
    assert!(posted(&w).is_empty(), "same value, then same 5-minute bucket");
}

/// Behaviour: with day/night notifications off, an hour crossing posts the visual hour and minute but no `DayNight`.
/// Why: the notifications can be switched off independently of the visual clock.
#[test]
fn disabled_day_night_notifications_suppress_only_day_night() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::enable_day_night_transition_notifications(&*c, false);
    assert!(posted(&w).is_empty(), "disabling posts nothing");
    c.change_visual_time(21 * 3600);
    assert_eq!(posted(&w), vec![(MSG_VISUAL_HOUR_CHANGED, 21, 0), (MSG_VISUAL_MINUTE_CHANGED, 21, 0)]);
}

/// Behaviour: enabling notifications posts the current state (1 by day, 0 by night); enabling again is silent.
/// Why: a listener that turns notifications on needs the current state at once.
#[test]
fn enabling_day_night_notifications_posts_current_state() {
    let w = bus();
    let c = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::enable_day_night_transition_notifications(&*c, true);
    assert!(posted(&w).is_empty(), "already enabled");
    TwentyFourHourClockInterface::enable_day_night_transition_notifications(&*c, false);
    TwentyFourHourClockInterface::enable_day_night_transition_notifications(&*c, true);
    assert_eq!(posted(&w), vec![(MSG_DAY_NIGHT, 1, 0)]);
    TwentyFourHourClockInterface::enable_day_night_transition_notifications(&*c, false);
    c.change_visual_time(23 * 3600);
    w.clear_sent();
    TwentyFourHourClockInterface::enable_day_night_transition_notifications(&*c, true);
    assert_eq!(posted(&w), vec![(MSG_DAY_NIGHT, 0, 0)]);
}

/// Behaviour: visual mode 1 pins the visual time to noon and mode 2 to midnight while the simulated time keeps moving; mode 0 resyncs the visual time.
/// Why: the "always day" and "always night" options freeze only what is drawn.
#[test]
fn visual_modes_pin_or_follow_the_simulated_time() {
    let _w = bus();
    let c = running_clock();
    c.set_s_time_percentage(9 * 3600);
    TwentyFourHourClockInterface::set_visual_time_mode(&*c, VisualTimeMode(2));
    assert_eq!(c.s_visual_time_percentage(), 0);
    assert!(TwentyFourHourClockInterface::is_night(&*c));
    idle_at(&c, 4000);
    assert_eq!(c.s_time_percentage(), 9 * 3600 + 300);
    assert_eq!(c.s_visual_time_percentage(), 0, "the visual time stays pinned");
    TwentyFourHourClockInterface::set_visual_time_mode(&*c, VisualTimeMode(1));
    assert_eq!(c.s_visual_time_percentage(), NOON);
    TwentyFourHourClockInterface::set_visual_time_mode(&*c, VisualTimeMode(0));
    assert_eq!(c.s_visual_time_percentage(), 9 * 3600 + 300);
    TwentyFourHourClockInterface::set_visual_time_mode(&*c, VisualTimeMode(7));
    assert_eq!(TwentyFourHourClockInterface::get_visual_time_mode(&*c).0, 7, "an unknown mode is stored");
    assert_eq!(c.s_visual_time_percentage(), 9 * 3600 + 300, "and moves nothing");
}

/// Behaviour: `atoi` skips leading blanks, takes one sign, reads digits until the first non-digit and wraps on overflow.
/// Why: the cheat arguments are converted with the C library's `atoi`.
#[test]
fn atoi_matches_the_c_rules() {
    for (s, want) in [
        ("12", 12),
        ("  7", 7),
        ("-5", -5),
        ("+9", 9),
        ("3pm", 3),
        ("abc", 0),
        ("", 0),
        ("--1", 0),
        ("2147483648", i32::MIN),
    ] {
        assert_eq!(atoi(s), want, "{s:?}");
    }
}

/// Behaviour: "`WhatTimeIzIt` <hour>" sets the hour (modulo 24); without an argument nothing happens; a non-number reads as hour 0.
/// Why: the cheat passes its text through `atoi` to the hour setter.
#[test]
fn set_time_cheat_sets_the_hour() {
    let _w = bus();
    let c = TwentyFourHourClock::new();
    assert!(c.do_message(&cheat(CHEAT_SET_24_HOUR_CLOCK_TIME, "WhatTimeIzIt 7")));
    assert_eq!(hms(&c), (7, 0, 0));
    assert!(c.do_message(&cheat(CHEAT_SET_24_HOUR_CLOCK_TIME, "WhatTimeIzIt   31  extra")));
    assert_eq!(hms(&c), (7, 0, 0), "31 wraps to the hour already shown");
    assert!(c.do_message(&cheat(CHEAT_SET_24_HOUR_CLOCK_TIME, "WhatTimeIzIt")));
    assert_eq!(hms(&c), (7, 0, 0));
    assert!(c.do_message(&cheat(CHEAT_SET_24_HOUR_CLOCK_TIME, "WhatTimeIzIt dusk")));
    assert_eq!(hms(&c), (0, 0, 0));
}

/// Behaviour: "Stopwatch pause|resume|magnify <n>" pauses, resumes or sets the magnification, case-insensitively; unknown words and a missing number do nothing.
/// Why: the stopwatch cheat drives the user pause and the speed multiplier.
#[test]
fn stopwatch_cheat_pauses_resumes_and_magnifies() {
    let _w = bus();
    let c = TwentyFourHourClock::new();
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch PAUSE"));
    assert!(TwentyFourHourClockInterface::is_paused(&*c));
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch Resume"));
    assert!(!TwentyFourHourClockInterface::is_paused(&*c));
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch magnify 500"));
    assert_eq!(magnification(&c), 500.0);
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch magnify 99999"));
    assert_eq!(magnification(&c), 2000.0, "clamped");
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch magnify"));
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch rewind"));
    c.do_message(&cheat(CHEAT_PAUSE_24_HOUR_CLOCK, "Stopwatch"));
    assert_eq!(magnification(&c), 2000.0);
    assert!(!TwentyFourHourClockInterface::is_paused(&*c));
}

/// Behaviour: other cheat ids and other message types are ignored and answered true.
/// Why: the clock subscribes to the shared cheat message and must leave other cheats alone.
#[test]
fn foreign_cheats_and_messages_are_ignored() {
    let _w = bus();
    let c = TwentyFourHourClock::new();
    assert!(c.do_message(&cheat(0x1234_5678, "WhatTimeIzIt 3")));
    assert!(c.do_message(&cheat(0x1234_5678, "Stopwatch pause")));
    assert!(c.do_message(&Msg::new().data(2, 3).message(MSG_HOUR_CHANGED)));
    assert_eq!(hms(&c), (12, 0, 0));
    assert!(!TwentyFourHourClockInterface::is_paused(&*c));
}

/// In-memory little-endian streams for the save tests.
struct Out(RefCell<Vec<u8>>);
impl Object for Out {}
impl av_iface::FakeOStream for Out {
    fn set_uint16(&self, v: u16) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn set_float32(&self, v: f32) -> bool {
        self.0.borrow_mut().extend_from_slice(&v.to_le_bytes());
        true
    }
    fn get_error(&self) -> bool {
        false
    }
}

/// Reads past the end yield zero and set the error flag, as a short record does.
struct In(Vec<u8>, std::cell::Cell<usize>, std::cell::Cell<bool>);
impl In {
    fn new(b: Vec<u8>) -> In {
        In(b, std::cell::Cell::new(0), std::cell::Cell::new(false))
    }
    fn take<const N: usize>(&self) -> [u8; N] {
        let p = self.1.get();
        self.1.set(p + N);
        match self.0.get(p..p + N) {
            Some(s) => s.try_into().unwrap(),
            None => {
                self.2.set(true);
                [0; N]
            }
        }
    }
}
impl Object for In {}
impl av_iface::FakeIStream for In {
    fn get_uint16(&self, v: &mut u16) -> bool {
        *v = u16::from_le_bytes(self.take());
        true
    }
    fn get_sint32(&self, v: &mut i32) -> bool {
        *v = i32::from_le_bytes(self.take());
        true
    }
    fn get_uint32(&self, v: &mut u32) -> bool {
        *v = u32::from_le_bytes(self.take());
        true
    }
    fn get_float32(&self, v: &mut f32) -> bool {
        *v = f32::from_le_bytes(self.take());
        true
    }
    fn get_error(&self) -> bool {
        self.2.get() || self.1.get() != self.0.len()
    }
}

fn save(c: &TwentyFourHourClock) -> Vec<u8> {
    let s = Out(RefCell::new(Vec::new()));
    assert!(Serializable::write(c, &s));
    s.0.into_inner()
}

/// Behaviour: the save is 26 bytes: version 2, pause count, magnification, maximum, seconds of day and both event hours; hidden pauses and the minimum are not saved.
/// Why: the record layout must stay byte-identical to the original's for `.sc4` compatibility.
#[test]
fn save_layout_omits_hidden_pause_and_minimum() {
    let c = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::hidden_pause(&*c, true);
    TwentyFourHourClockInterface::set_time_magnification_min_max(&*c, 0.5, 2000.0);
    let bytes = save(&c);
    assert_eq!(bytes.len(), 26);
    assert_eq!(&bytes[..2], &2u16.to_le_bytes());
    assert_eq!(&bytes[2..6], &0i32.to_le_bytes(), "the hidden pause is not saved");
    assert_eq!(&bytes[6..10], &100f32.to_le_bytes());
    assert_eq!(&bytes[10..14], &2000f32.to_le_bytes());
    assert_eq!(&bytes[14..18], &NOON.to_le_bytes());
    assert_eq!(&bytes[18..], [20u32.to_le_bytes(), 4u32.to_le_bytes()].concat());
}

/// Behaviour: a save and load round trip restores the user pause, magnification, maximum, time and event hours, leaving the minimum and the hidden pause as they were.
/// Why: a city reopens at the time and speed it was saved with.
#[test]
fn save_load_round_trip_restores_pause_and_time() {
    let a = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::pause(&*a, true);
    TwentyFourHourClockInterface::set_time_magnification(&*a, 750.0);
    a.set_s_time_percentage(80_000);
    a.set_s_event_hours([18, 7]);
    let bytes = save(&a);
    let b = TwentyFourHourClock::new();
    TwentyFourHourClockInterface::set_time_magnification_min_max(&*b, 1.5, 3000.0);
    TwentyFourHourClockInterface::hidden_pause(&*b, true);
    assert!(Serializable::read(&*b, &In::new(bytes)));
    assert!(TwentyFourHourClockInterface::is_paused(&*b));
    assert!(TwentyFourHourClockInterface::is_hidden_paused(&*b), "the hidden pause is runtime-only");
    assert_eq!(magnification(&b), 750.0);
    let (mut lo, mut hi) = (0.0, 0.0);
    TwentyFourHourClockInterface::get_time_magnification_min_max(&*b, &mut lo, &mut hi);
    assert_eq!((lo, hi), (1.5, 2000.0));
    assert_eq!(hms(&b), (22, 13, 20));
    assert_eq!(
        (TwentyFourHourClockInterface::get_event_hour(&*b, 0), TwentyFourHourClockInterface::get_event_hour(&*b, 1)),
        (18, 7)
    );
}

/// Behaviour: a record with trailing bytes or one that is too short makes the read report failure.
/// Why: the read returns the stream's error state, so a corrupt record is rejected.
#[test]
fn load_reports_short_or_long_records() {
    let bytes = save(&TwentyFourHourClock::new());
    let mut long = bytes.clone();
    long.push(0);
    assert!(!Serializable::read(&*TwentyFourHourClock::new(), &In::new(long)));
    let short = bytes[..20].to_vec();
    assert!(!Serializable::read(&*TwentyFourHourClock::new(), &In::new(short)));
    assert!(Serializable::read(&*TwentyFourHourClock::new(), &In::new(bytes)));
}

/// Behaviour: the clock reports its class id and answers its interfaces through the object lookup.
/// Why: the save game finds the clock by class id and the services by interface id.
#[test]
fn class_id_and_interfaces() {
    let c = TwentyFourHourClock::new();
    assert_eq!(Serializable::get_gzclsid(&*c), CLSID_24_HOUR_CLOCK);
    let face = framework::object::role::<dyn TwentyFourHourClockInterface, _>(&c).expect("clock face");
    assert_eq!(face.get_hour(), 12);
    assert!(framework::object::role::<dyn Serializable, _>(&c).is_some());
}

/// Behaviour: the service reports its id and priorities; init without services marks it initialised and starts the timer; a second init is a no-op.
/// Why: the framework orders services by priority, and the clock must tick right after init.
#[test]
fn service_init_starts_the_timer_once() {
    let _w = World::builder().build();
    set_fake_ticks(Some(500));
    let c = TwentyFourHourClock::new();
    assert_eq!(c.service_id(), SERVICE_24_HOUR_CLOCK);
    assert_eq!((c.service_priority(), c.service_tick_priority()), (SERVICE_PRIORITY, SERVICE_PRIORITY));
    assert!(!c.is_service_running());
    c.set_service_running(true);
    assert!(c.is_service_running());
    assert!(Service::init(&*c));
    assert!(c.s_initialized());
    assert_eq!(c.timer.borrow().start, 500);
    set_fake_ticks(Some(900));
    assert!(Service::init(&*c));
    assert_eq!(c.timer.borrow().start, 500, "the second init did not restart the timer");
    assert!(c.on_tick(0));
}

/// Behaviour: init while paused leaves the timer stopped.
/// Why: a loaded save may already carry a user pause.
#[test]
fn init_while_paused_keeps_the_timer_stopped() {
    let _w = World::builder().build();
    set_fake_ticks(Some(500));
    let c = TwentyFourHourClock::new();
    c.set_s_pause_count(1);
    assert!(Service::init(&*c));
    assert_eq!(c.timer.borrow().start, 0);
}

/// Behaviour: shutdown of an initialised clock resets the timer and the time of day to 0; shutdown of a clock never initialised changes nothing.
/// Why: the original zeroes the time on shutdown so a stale city time does not leak into the next city.
#[test]
fn shutdown_zeroes_time_only_when_initialised() {
    let _w = World::builder().build();
    set_fake_ticks(Some(500));
    let idle = TwentyFourHourClock::new();
    assert!(Service::shutdown(&*idle));
    assert_eq!(idle.s_time_percentage(), NOON);
    let c = TwentyFourHourClock::new();
    Service::init(&*c);
    assert!(Service::shutdown(&*c));
    assert!(!c.s_initialized());
    assert_eq!(c.s_time_percentage(), 0);
    assert_eq!(*c.timer.borrow(), Timer { units: 3, start: 0, elapsed: 0 });
}

/// Behaviour: tunables apply the magnification through the clamping setter and store both event hours; absent properties keep the current values.
/// Why: the simulator tunables exemplar may override any subset of these.
#[test]
fn tunables_apply_through_the_clamp() {
    let c = TwentyFourHourClock::new();
    let h = FakePropertyHolder::default();
    h.set(PROP_TIME_MAGNIFICATION, FakeValue::Float32(5000.0));
    h.set(PROP_EVENT_HOUR_0, FakeValue::Uint32(21));
    h.set(PROP_EVENT_HOUR_1, FakeValue::Uint32(5));
    c.apply_tunables(&h);
    assert_eq!(magnification(&c), 2000.0);
    assert_eq!(
        (TwentyFourHourClockInterface::get_event_hour(&*c, 0), TwentyFourHourClockInterface::get_event_hour(&*c, 1)),
        (21, 5)
    );
    let d = TwentyFourHourClock::new();
    d.apply_tunables(&FakePropertyHolder::default());
    assert_eq!(magnification(&d), 100.0);
    assert_eq!(
        (TwentyFourHourClockInterface::get_event_hour(&*d, 0), TwentyFourHourClockInterface::get_event_hour(&*d, 1)),
        (20, 4)
    );
}

/// Behaviour: without a resource manager, reading the tunables returns 0 and leaves the defaults.
/// Why: the port guards the null resource manager instead of crashing.
#[test]
fn tunables_without_resource_manager_keep_defaults() {
    let _w = World::builder().build();
    let c = TwentyFourHourClock::new();
    assert_eq!(c.read_simulator_tunable_values(), 0);
    assert_eq!(magnification(&c), 100.0);
}

/// Behaviour: `current()` returns the clock created last on this thread, and None once it is dropped.
/// Why: the deterministic test kernel takes over the open city's clock through it.
#[test]
fn current_tracks_the_latest_clock() {
    let a = TwentyFourHourClock::new();
    assert!(Rc::ptr_eq(&TwentyFourHourClock::current().unwrap(), &a));
    let b = TwentyFourHourClock::new();
    assert!(Rc::ptr_eq(&TwentyFourHourClock::current().unwrap(), &b));
    drop(b);
    assert!(TwentyFourHourClock::current().is_none());
    drop(a);
}
