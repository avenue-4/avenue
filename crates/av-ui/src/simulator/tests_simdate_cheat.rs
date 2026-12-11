//! Handling `SimDate` sets the date and then runs a time-passage step whose day increment moves the date one day past the one typed.
//! A mod that registered the cheat code handles the line itself.

use std::cell::Cell;
use std::rc::Rc;

use super::*;
use av_iface::prelude::ctx;

/// spMS2 that records the interval messages the simulator posts: (interval, day number, data 3).
#[derive(Default)]
struct RecMs2 {
    posted: RefCell<Vec<(u32, u32, u32)>>,
}

impl MessageServer2Interface for RecMs2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        true
    }
    fn message_post(&self, m: &MessageRef, _: bool) -> bool {
        let t = m.get_type();
        if (MSG_INTERVAL_BASE..MSG_INTERVAL_BASE + 11).contains(&t) {
            self.posted.borrow_mut().push((
                t - MSG_INTERVAL_BASE,
                m.get_data(1).trunc::<u32>(),
                m.get_data(3).trunc::<u32>(),
            ));
        }
        true
    }
    fn add_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn remove_notification(&self, _: &TargetRef, _: u32) -> bool {
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        true
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        true
    }
    fn on_tick(&self, _: u32) -> bool {
        true
    }
    fn get_message_queue_size(&self) -> u32 {
        0
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {}
}

/// The date reached as (month, day, year) and the interval messages posted.
type CheatOutcome = ((u32, u32, u32), Vec<(u32, u32, u32)>);

/// Runs the cheat `text` on an empty simulator whose day step always runs (no agents, each clock
/// read a second after the last, past the day threshold). Returns
/// the date reached as (month, day, year) and the interval messages posted.
fn cheat(text: &str) -> CheatOutcome {
    run(|sim| sim.do_cheat_code(CHEAT_SIMULATOR_DATE, text))
}

/// The setup of [`cheat`], running `handle` on the simulator; it must answer true, as the game's handling does.
fn run(handle: impl FnOnce(&Simulator) -> bool) -> CheatOutcome {
    let _g = SIM_GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    ::av_lib::limit_timer::reset_limit_timer_coeffs();
    let now = Rc::new(Cell::new(1000u32));
    av_win::rz::set_clock(Some(Rc::new(move || {
        now.set(now.get() + 1000);
        now.get()
    })));
    let ms2 = Rc::new(RecMs2::default());
    ctx().set_ms2(Some(ms2.clone()));
    let sim = Simulator::new();
    // As Init/DoSetSimSpeed do: a stopped timer reads 0 and the day never passes in mode 4.
    sim.day_timer.restart();
    sim.set_message_server(Some(ms2.clone()));
    assert!(handle(&sim));
    let d = JulianDate::from_jday(sim.date.day_number());
    let out = ((d.month(), d.day_of_month(), d.year()), ms2.posted.borrow().clone());
    ctx().set_ms2(None);
    av_win::rz::set_clock(None);
    out
}

/// Behaviour: the cheat lands one day after the typed date, 1/2/2005 for `SimDate 1 1 2005`, with no month or year message.
/// Why: the date is set and then stepped forward one day.
#[test]
fn original_lands_one_day_after() {
    let (date, posted) = cheat("SimDate 1 1 2005");
    assert_eq!(date, (1, 2, 2005));
    assert!(posted.iter().all(|p| p.0 != 6 && p.0 != 7), "{posted:?}");
}

/// Behaviour: a `SimDate` line a mod takes is the mod's: the game's date stays and no interval message is posted,
/// and the mod gets the whole line; a line no mod takes is the game's own handling;
/// another cheat never reaches the mods.
/// Why: a mod that registered the code handles the cheat itself, and with no mod the
/// cheat is the original's.
#[test]
fn a_mod_that_takes_the_line_handles_it() {
    let start = JulianDate::from_jday(Simulator::new().date.day_number());
    let start = (start.month(), start.day_of_month(), start.year());
    let seen = RefCell::new(String::new());
    let took = |line: &str| {
        line.clone_into(&mut seen.borrow_mut());
        true
    };
    let (date, posted) = run(|sim| sim.do_cheat_code_with(CHEAT_SIMULATOR_DATE, "SimDate 7 4 2006", took));
    assert_eq!(date, start, "the mod's");
    assert!(posted.is_empty(), "{posted:?}");
    assert_eq!(*seen.borrow(), "SimDate 7 4 2006");
    let (date, _) = run(|sim| sim.do_cheat_code_with(CHEAT_SIMULATOR_DATE, "SimDate 7 4 2006", |_| false));
    assert_eq!(date, (7, 5, 2006), "no mod took it: the original lands one day after");
    let (date, _) = run(|sim| {
        sim.do_cheat_code_with(CHEAT_SET_TARGET_FRAME_RATE, "SetTargetFrameRate 30", |_| unreachable!("not a mod's"))
    });
    assert_eq!(date, start);
}
