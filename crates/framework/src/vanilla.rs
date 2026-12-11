//! This exists only in Avenue: the `--vanilla` switch. With it on, the game runs as the original does: every
//! live-only enhancement (time-sliced passes, no-fade cars, caches) answers what the original answers.
//!
//! The binary stores the switch once at start ([`set_vanilla`], [`parse_env_vanilla`]). Enhancement sites ask
//! [`enhancements`], which is false in a deterministic run and in vanilla mode. Unit tests see vanilla off unless a
//! test forces it on its thread ([`force_vanilla`]).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

static VANILLA: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// A test's forced value of the switch on this thread.
    static FORCED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Turns vanilla mode on or off for the process.
pub fn set_vanilla(on: bool) {
    VANILLA.store(on, Ordering::Relaxed);
}

/// True when the game runs as the original (`--vanilla`).
#[must_use]
pub fn vanilla() -> bool {
    FORCED.with(Cell::get).unwrap_or_else(|| VANILLA.load(Ordering::Relaxed))
}

/// True when live-only enhancements may run: not in a deterministic run and not in vanilla mode.
#[must_use]
pub fn enhancements() -> bool {
    !crate::clock::deterministic() && !vanilla()
}

/// Whether `AVENUE_VANILLA` asks for vanilla mode (`1`, `true` or `yes`, in any case).
#[must_use]
pub fn parse_env_vanilla() -> bool {
    std::env::var("AVENUE_VANILLA").is_ok_and(|v| parse_flag(&v))
}

fn parse_flag(v: &str) -> bool {
    let v = v.trim();
    ["1", "true", "yes"].iter().any(|t| v.eq_ignore_ascii_case(t))
}

/// Forces [`vanilla`] on this thread until the guard drops (tests).
pub fn force_vanilla(on: bool) -> VanillaGuard {
    VanillaGuard { prev: FORCED.with(|f| f.replace(Some(on))) }
}

/// Restores the previous forced value when dropped.
#[must_use = "the value is forced only while the guard is alive"]
pub struct VanillaGuard {
    prev: Option<bool>,
}

impl Drop for VanillaGuard {
    fn drop(&mut self) {
        FORCED.with(|f| f.set(self.prev));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_off_then_set_vanilla_round_trip() {
        // One test owns the process-wide flag so parallel tests never see it flip.
        assert!(!vanilla());
        set_vanilla(true);
        assert!(vanilla());
        set_vanilla(false);
        assert!(!vanilla());
    }

    #[test]
    fn force_restores_previous_value() {
        let outer = force_vanilla(true);
        assert!(vanilla());
        {
            let _inner = force_vanilla(false);
            assert!(!vanilla());
        }
        assert!(vanilla());
        drop(outer);
        assert!(FORCED.with(Cell::get).is_none());
    }

    #[test]
    fn enhancements_off_in_vanilla() {
        let _g = force_vanilla(true);
        assert!(!enhancements());
    }

    #[test]
    fn enhancements_follow_deterministic_when_not_vanilla() {
        let _g = force_vanilla(false);
        assert_eq!(enhancements(), !crate::clock::deterministic());
    }

    #[test]
    fn env_flag_parsing() {
        for on in ["1", "true", "TRUE", "Yes", " yes "] {
            assert!(parse_flag(on), "{on}");
        }
        for off in ["", "0", "no", "false", "2"] {
            assert!(!parse_flag(off), "{off}");
        }
    }
}
