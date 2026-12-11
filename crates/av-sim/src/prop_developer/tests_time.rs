//! Time of day, clock mode and lighting notifications.
use super::tests_support::*;
use super::*;
use av_testkit::api::{FakeLightingManagerInterface, FakeTwentyFourHourClockInterface};
use av_testkit::{Msg, World};
use std::cell::Cell;

struct Clock {
    time: Cell<(u32, u32)>,
    mode: u32,
}

impl Clock {
    fn at(hour: u32, minute: u32, mode: u32) -> Rc<Clock> {
        Rc::new(Clock { time: Cell::new((hour, minute)), mode })
    }
}

impl Object for Clock {}
impl FakeTwentyFourHourClockInterface for Clock {
    fn get_hour(&self) -> u32 {
        self.time.get().0
    }
    fn get_minute(&self) -> u32 {
        self.time.get().1
    }
    fn get_visual_time_mode(&self) -> VisualTimeMode {
        VisualTimeMode(self.mode)
    }
}

fn tick(d: &PropDeveloper) {
    d.do_message(&Msg::new().message(0x4477_8231));
}

fn ranged(d: &PropDeveloper, start: f32, end: f32) -> Rc<Prop> {
    let p = Prop::new();
    p.time_range.set(Some((start, end)));
    d.time_of_day_props.borrow_mut().push(p.face());
    p
}

/// Behaviour: a timed prop is on inside its daily window, bounds included. Why: the original compares hour plus minute/60 with the range.
#[test]
fn timed_props_are_on_inside_their_window() {
    let _w = World::builder().hour_clock_24(Clock::at(18, 0, 0)).build();
    let d = developer();
    let day = ranged(&d, 8.0, 18.0);
    let evening = ranged(&d, 18.5, 22.0);
    tick(&d);
    assert_eq!(*day.timers.borrow(), vec![(1, true)]);
    assert_eq!(*evening.timers.borrow(), vec![(1, false)]);
}

/// Behaviour: a window that crosses midnight is on late at night and early in the morning. Why: with end before start the original accepts times after the start or before the end.
#[test]
fn windows_may_cross_midnight() {
    for (hour, on) in [(23, true), (3, true), (12, false)] {
        let _w = World::builder().hour_clock_24(Clock::at(hour, 0, 0)).build();
        let d = developer();
        let p = ranged(&d, 20.0, 6.0);
        tick(&d);
        assert_eq!(*p.timers.borrow(), vec![(1, on)], "hour {hour}");
    }
}

/// Behaviour: timed props are re-evaluated only after the clock moved at least 0.4 hours. Why: the original compares the difference to its threshold.
#[test]
fn small_time_steps_are_ignored() {
    let clock = Clock::at(12, 30, 0);
    let _w = World::builder().hour_clock_24(clock.clone()).build();
    let d = developer();
    let p = ranged(&d, 8.0, 18.0);
    tick(&d);
    clock.time.set((12, 45));
    tick(&d);
    assert_eq!(p.timers.borrow().len(), 1);
    clock.time.set((13, 0));
    tick(&d);
    assert_eq!(p.timers.borrow().len(), 2);
    assert_eq!(d.last_time_of_day(), 13.0);
}

fn mode_change(data: u64, mode: u32) -> u32 {
    let _w = World::builder().hour_clock_24(Clock::at(0, 0, mode)).city(City::of(64)).build();
    let d = developer();
    let p = Prop::new();
    p.state.set(7);
    d.night_light_props.borrow_mut().push(Some(p.face()));
    *d.power_sim.borrow_mut() = Some(Power::of(&[(0, 0)]));
    d.do_message(&Msg::new().data(2, data).message(0x4477_8234));
    p.state.get()
}

/// Behaviour: a forced night view lights the lamps and a forced day view darkens them. Why: the original switches only for (day, mode 2) and (night, mode 1).
#[test]
fn clock_mode_changes_switch_the_lights() {
    assert_eq!(mode_change(0, 2), 1);
    assert_eq!(mode_change(1, 1), 0);
}

/// Behaviour: other clock combinations leave the lamps alone. Why: the original returns without switching.
#[test]
fn other_clock_modes_are_ignored() {
    assert_eq!(mode_change(0, 1), 7);
    assert_eq!(mode_change(1, 2), 7);
    assert_eq!(mode_change(2, 2), 7);
}

struct Lighting(bool);
impl Object for Lighting {}
impl FakeLightingManagerInterface for Lighting {
    fn is_night(&self) -> bool {
        self.0
    }
}

/// Behaviour: after a city loads, the lamps match the current lighting. Why: the original reads the lighting manager's night flag and switches the lights.
#[test]
fn city_post_init_matches_the_lighting() {
    let _w = World::builder().lighting_manager(Rc::new(Lighting(true))).city(City::of(64)).build();
    let d = developer();
    let p = Prop::new();
    d.night_light_props.borrow_mut().push(Some(p.face()));
    *d.power_sim.borrow_mut() = Some(Power::of(&[(0, 0)]));
    d.do_message(&Msg::new().message(0x26d3_1ec1));
    assert!(d.is_night());
    assert_eq!(p.state.get(), 1);
}
