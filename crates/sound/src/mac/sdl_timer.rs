//! Periodic 20 ms timers used for volume fades. Each timer calls its callback (which runs the fade update) once per 20 ms period, whatever the main loop is doing.
//! A fade is a count of these callbacks (`step = (to − from) / (ms / 20)`), so each elapsed period fires the callback once here too. The timers are pumped with the sound clock, each one catching up period by period, and [`crate::gzsound::sys::SndSys::pump`] interleaves them with the sound system's 20 ms timer by due time.

use std::cell::RefCell;
use std::rc::Weak;

use crate::clock;
use crate::thread_state::THREAD_STATE;

/// Callback invoked by an SDL timer.
pub trait SdlTimerCallback {
    /// Returns the next interval (`TimerProc` returns its interval argument);
    /// 0 cancels the timer, as with SDL.
    fn on_timer(&self, interval: u32) -> u32;
}

struct Timer {
    id: i32,
    interval: u32,
    next_due: u64,
    target: Weak<dyn SdlTimerCallback>,
}

thread_local! {
    static TIMERS: RefCell<Vec<Timer>> = const { RefCell::new(Vec::new()) };
}

/// Most callbacks one pump fires per timer before dropping the backlog.
pub const MAX_CATCH_UP: u32 = 250;

/// `SDL_AddTimer(interval`, callback, param): returns the timer id (> 0).
pub fn add_timer(interval: u32, target: Weak<dyn SdlTimerCallback>) -> i32 {
    let id = THREAD_STATE.with(|tls| {
        let n = &tls.next_id;
        let id = n.get();
        n.set(id + 1);
        id
    });
    let next_due = clock::now_ms() + u64::from(interval);
    TIMERS.with(|t| t.borrow_mut().push(Timer { id, interval, next_due, target }));
    id
}

/// `SDL_RemoveTimer(id)`.
pub fn remove_timer(id: i32) -> bool {
    TIMERS.with(|t| {
        let mut v = t.borrow_mut();
        match v.iter().position(|x| x.id == id) {
            Some(i) => {
                v.remove(i);
                true
            }
            None => false,
        }
    })
}

/// Earliest due time of the active timers.
pub fn next_due() -> Option<u64> {
    TIMERS.with(|t| t.borrow().iter().map(|x| x.next_due).min())
}

/// Fires the timer that is due first (if it is due by `now`): one callback,
/// then its next due time advances by one period.
pub fn fire_earliest(now: u64) -> bool {
    let next = TIMERS.with(|t| {
        t.borrow()
            .iter()
            .filter(|x| x.next_due <= now)
            .min_by_key(|x| (x.next_due, x.id))
            .map(|x| (x.id, x.interval, x.next_due, x.target.clone()))
    });
    let Some((id, interval, due, target)) = next else { return false };
    let next = match target.upgrade() {
        Some(cb) => cb.on_timer(interval),
        None => 0,
    };
    TIMERS.with(|t| {
        let mut v = t.borrow_mut();
        if let Some(i) = v.iter().position(|x| x.id == id) {
            if next == 0 {
                v.remove(i);
            } else {
                v[i].interval = next;
                v[i].next_due = due + u64::from(next);
            }
        }
    });
    true
}

/// Fires every callback that came due by now, in due-time order.
pub fn pump() {
    let now = clock::now_ms();
    let mut n = 0;
    while fire_earliest(now) {
        n += 1;
        if n >= MAX_CATCH_UP * 8 {
            skip_backlog(now);
            break;
        }
    }
}

/// Moves every overdue timer to one period after `now` (a stalled host).
pub fn skip_backlog(now: u64) {
    TIMERS.with(|t| {
        for x in t.borrow_mut().iter_mut() {
            if x.next_due <= now {
                x.next_due = now + u64::from(x.interval);
            }
        }
    });
}

/// Number of active timers (tests).
pub fn active_timers() -> usize {
    TIMERS.with(|t| t.borrow().len())
}
