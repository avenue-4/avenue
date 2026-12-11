//! This exists only in Avenue: the toasts on screen and how long each one stays.
//!
//! A mod's `ShowToast { text, seconds }` (the seconds already pulled into `avenue_mod_api::ui::TOAST_SECONDS` by the host)
//! is shown from the frame it arrives in until its seconds are over. At most [`MAX_SHOWN`] are on screen, oldest at
//! the top; one more pushes the oldest out. The same text again while it is the newest one only renews its time, so
//! a player clicking the same option several times sees one line, not a pile.

use std::time::{Duration, Instant};

/// The most toasts on screen at once.
pub(super) const MAX_SHOWN: usize = 4;

struct Shown {
    text: String,
    until: Instant,
}

/// The toasts on screen, oldest first.
#[derive(Default)]
pub(super) struct Toasts {
    shown: Vec<Shown>,
    /// The lines changed since [`Toasts::take_changed`] was last asked.
    changed: bool,
}

impl Toasts {
    /// Shows `text` from `now` for `seconds`.
    pub(super) fn push(&mut self, text: String, seconds: f32, now: Instant) {
        let until = now + Duration::try_from_secs_f32(seconds).unwrap_or(Duration::ZERO);
        if let Some(last) = self.shown.last_mut().filter(|last| last.text == text) {
            last.until = last.until.max(until);
            return;
        }
        if self.shown.len() >= MAX_SHOWN {
            self.shown.remove(0);
        }
        self.shown.push(Shown { text, until });
        self.changed = true;
    }

    /// Drops the toasts whose time is over at `now`.
    pub(super) fn expire(&mut self, now: Instant) {
        let before = self.shown.len();
        self.shown.retain(|toast| toast.until > now);
        self.changed |= self.shown.len() != before;
    }

    /// Drops every toast.
    pub(super) fn clear(&mut self) {
        self.changed |= !self.shown.is_empty();
        self.shown.clear();
    }

    /// The lines to draw, oldest first.
    pub(super) fn lines(&self) -> Vec<&str> {
        self.shown.iter().map(|toast| toast.text.as_str()).collect()
    }

    /// Whether the lines changed since the last call.
    pub(super) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, seconds: f32) -> Instant {
        start + Duration::from_secs_f32(seconds)
    }

    /// Behaviour: a toast is on screen from the frame it arrives in until its seconds are over, each one on its own
    /// clock. Why: port-only; `ShowToast { text, seconds }` says how long the mod wants the line read.
    #[test]
    fn a_toast_stays_for_its_seconds_and_then_goes() {
        let start = Instant::now();
        let mut toasts = Toasts::default();
        toasts.push("short".to_owned(), 1.0, start);
        toasts.push("long".to_owned(), 3.0, start);
        assert!(toasts.take_changed());
        toasts.expire(after(start, 0.9));
        assert_eq!(toasts.lines(), ["short", "long"]);
        assert!(!toasts.take_changed(), "nothing moved: nothing to redraw");
        toasts.expire(after(start, 1.0));
        assert_eq!(toasts.lines(), ["long"]);
        assert!(toasts.take_changed());
        toasts.expire(after(start, 3.5));
        assert!(toasts.lines().is_empty());
        assert!(toasts.take_changed());
        toasts.expire(after(start, 9.0));
        assert!(!toasts.take_changed());
    }

    /// Behaviour: one toast more than fit pushes the oldest out; the newest text again only renews its time.
    /// Why: port-only; the lines must stay a short banner, and a repeated click must not stack the same line.
    #[test]
    fn the_banner_is_bounded_and_a_repeated_line_is_renewed() {
        let start = Instant::now();
        let mut toasts = Toasts::default();
        for n in 0..=MAX_SHOWN {
            toasts.push(format!("t{n}"), 2.0, start);
        }
        assert_eq!(toasts.lines().len(), MAX_SHOWN);
        assert_eq!(toasts.lines()[0], "t1");
        assert!(toasts.take_changed());
        let last = format!("t{MAX_SHOWN}");
        toasts.push(last.clone(), 2.0, after(start, 1.5));
        assert_eq!(toasts.lines().len(), MAX_SHOWN, "the same line is not shown twice");
        assert!(!toasts.take_changed());
        toasts.expire(after(start, 2.5));
        assert_eq!(toasts.lines(), [last.as_str()], "renewed at 1.5 s for 2 s more");
        toasts.clear();
        assert!(toasts.lines().is_empty() && toasts.take_changed());
    }

    /// Behaviour: seconds that are no duration (the host drops those before they get here) show nothing for no
    /// time instead of stopping the game.
    #[test]
    fn seconds_that_are_no_duration_do_not_panic() {
        let start = Instant::now();
        let mut toasts = Toasts::default();
        toasts.push("nan".to_owned(), f32::NAN, start);
        toasts.push("negative".to_owned(), -1.0, start);
        toasts.expire(start);
        assert!(toasts.lines().is_empty());
    }
}
