//! This exists only in Avenue: `avenue_mod_api::Command::RequestAutoSave`.
//!
//! The host hands the request over while the mod is still running and the mod session is taken out, where a save
//! would write no mod record. The request is only noted here; [`drain`] saves once the call is over. Several
//! requests before then make one save, and a request within [`COOLDOWN`] of the last save is dropped. A
//! deterministic run never saves by itself.

use std::cell::Cell;
use std::time::{Duration, Instant};

use av_iface::prelude::ctx;

/// The shortest real time between the end of one save made for a mod and the start of the next.
const COOLDOWN: Duration = Duration::from_secs(10);

thread_local! {
    static WANTED: Cell<bool> = const { Cell::new(false) };
    static LAST_SAVE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Notes a request, unless the run is deterministic.
pub(super) fn request(deterministic: bool) {
    if !deterministic {
        WANTED.set(true);
    }
}

/// Saves the open city in place if a mod asked. Call outside any mod call.
pub(super) fn drain() {
    drain_with(Instant::now, save_open_city);
}

/// Saves the open city, and tells whether a save was attempted.
fn save_open_city() -> bool {
    let (Some(city), Some(app)) = (ctx().try_city(), ctx().try_sc4()) else {
        return false;
    };
    if city.is_save_disabled() {
        crate::log_line!("[mods] autosave skipped: saving is disabled for this city");
        return false;
    }
    if !app.save_city(false) {
        crate::log_line!("[mods] autosave failed");
    }
    true
}

/// [`drain`] with the clock and the save given.
fn drain_with(clock: impl Fn() -> Instant, save: impl FnOnce() -> bool) {
    if !WANTED.get() {
        return;
    }
    let cooling = LAST_SAVE.get().is_some_and(|last| clock().saturating_duration_since(last) < COOLDOWN);
    if !cooling && save() {
        LAST_SAVE.set(Some(clock()));
    }
    // Also drops a request a mod made from the save's own hooks, which would otherwise save every frame.
    discard();
}

/// Forgets a noted request.
pub(super) fn discard() {
    WANTED.set(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deterministic_run_notes_no_request() {
        request(true);
        assert!(!WANTED.get());
        request(false);
        assert!(WANTED.get());
        // With no city open the request is dropped.
        drain();
        assert!(!WANTED.get());
    }

    #[test]
    fn a_second_request_within_ten_seconds_is_not_saved() {
        let start = Instant::now();
        let saves = Cell::new(0);
        let ask_at = |millis: u64| {
            request(false);
            drain_with(
                || start + Duration::from_millis(millis),
                || {
                    saves.set(saves.get() + 1);
                    true
                },
            );
            assert!(!WANTED.get(), "a skipped request does not wait");
        };
        ask_at(0);
        ask_at(0);
        ask_at(9_999);
        assert_eq!(saves.get(), 1);
        ask_at(10_000);
        assert_eq!(saves.get(), 2);
        ask_at(10_001);
        assert_eq!(saves.get(), 2);
    }

    #[test]
    fn a_request_that_attempts_no_save_starts_no_cooldown() {
        let tried = Cell::new(0);
        for _ in 0..2 {
            request(false);
            drain_with(Instant::now, || {
                tried.set(tried.get() + 1);
                false
            });
        }
        assert_eq!(tried.get(), 2);
    }
}
