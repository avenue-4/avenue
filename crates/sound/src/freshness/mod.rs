//! Ambient soundscape engine. A score is a grid (up to 64x64) of cells, each naming one sample with volume/pan/pitch randomisation, a probability (0..20) and a list of exclusion cells. A [`player::FreshPlayer`] walks a beat clock (score tempo / beats per bar) and, on the beats BPB−1 and BPB−6 of each bar (twice per bar only when BPB ≥ 7: 10 of the 71 shipped scores), may retire one cell and start another. It chooses cells inside a selection area using the probabilities in the multiplier table and the C library `rand()`.
//! Files:
//! - [`score`]: cells and scores, including parsing of the version 7 text format and the version 5/6 branch.
//! - [`cell_player`]: per-cell playback (start, stop, update, auto-pan) and the external sound system hook.
//! - [`player`]: the beat engine, cell selection, divisions and fades.
//! - [`dimension`]: several scores at once, picking by probability sum; not used by the game itself.
//! - [`director`]: the COM-style director object.
//! - [`tables`]: the two data tables and the float constants; [`libc_rand`]: the libc `rand()` used on Mac; [`scan`]: the string and `sscanf`-style scanning the parser relies on; [`callback_timer`]: the timer used by volume fades (backed by SDL timers on Mac).
//!   How the game drives Freshness: the game's ambience layer (outside this crate) creates a player through the component factory and talks to it through sound events posted to the sound system ([`game_events`]). The ambience manager's event handler calls `Init(key)`, `SetMinMaxDistance`, `SetHeadRelative` + `Play`, `SetVolume`, `SetPlayPercent`, `FadeVolume(3000, 0, true)` and `Stop` + `Shutdown`; the layer itself calls `SetDivision3DPosition` / `SetDivisionEnabled`. The game never calls SetXPos/SetYPos/SetZoom, so the selection area stays where `Play()` puts it (SetXPos(0)/SetYPos(0), see [`player::FreshPlayer::set_x_pos`]). Once playing, the player is a 250 ms update target of the sound system, which drives the beat engine.
//!   Behaviour of the Mac build worth knowing (kept deliberately, not fixed): the probability test is `rand() < multiplier[p] / cellsInArea` with the macOS system `rand()` (0..2^31-2), while the table was made for the 15-bit Windows `rand()` (its index 10 is 32767). No shipped cell has probability 20 (the only certain value) and the group-hint path needs 'pri' (0 everywhere), so each score starts on average well under one sound per hour: Freshness is close to silent on the Mac. The three farm scores (4A5E7BE3:*) can never start anything: their cells sit outside the selection area `Play()` leaves them with.

pub mod callback_timer;
pub mod cell_player;
pub mod dimension;
pub mod director;
pub mod libc_rand;
pub mod player;
pub mod scan;
pub mod score;
pub mod tables;

use std::cell::Cell;
use std::rc::Rc;

use crate::com::DynObj;

pub use cell_player::{ExternalSoundSystem, FreshCellPlayer};
pub use dimension::FreshDimensionPlayer;
pub use player::{FreshPlayer, FreshPlayerInterface};
pub use score::{CellPoint, FreshCell, FreshScore, ScoreHeader};

/// cIFreshCell: `cFreshCell::interface` answers 1 and 500812254.
pub const IID_IFRESHCELL: u32 = 500812254; // 0x1DD9C9DE
/// cIFreshCellPlayer: `cFreshCellPlayer::interface` answers 1 and 1574557575.
pub const IID_IFRESHCELLPLAYER: u32 = 1574557575; // 0x5DD9D787
/// cIFreshPlayer: `cFreshPlayer::interface` answers ONLY this IID (not 1);
/// the game asks COM for it (`GetClassObject(1008530846, -602081899)`).
pub const IID_IFRESHPLAYER: u32 = 0xDC1C_F595; // -602081899
/// cIFreshDimensionPlayer: the interface lookup case 3722081009.
pub const IID_IFRESHDIMENSIONPLAYER: u32 = 0xDDDA_72F1;

/// Sound events the game (AudioAmbienceLayer / AudioAmbienceManager)
/// posts to drive a cFreshPlayer; the event's Object is the player.
/// They are handled by the game's event handler, not by Freshness; listed
/// here for whoever ports `Audio`.
pub mod game_events {
    /// `Init(key)` with the key in the event data (type, group, instance).
    pub const INIT_SCORE: u32 = 0x2A2C_0384; // 707527556
    /// `FadeVolume(3000, 0, true)` (fade out and stop).
    pub const FADE_OUT: u32 = 0x2A2C_0393; // 707527571
    /// `SetPlayPercent(data)`.
    pub const SET_PLAY_PERCENT: u32 = 0x0A41_4C5C; // 172051548
    /// `SetVolume(data)`.
    pub const SET_VOLUME: u32 = 0x4A3D_A208; // 1245553160
    /// `SetHeadRelative(data != 0)` then `Play()`.
    pub const PLAY: u32 = 0xEA2C_0390; // -366214256
    /// `Stop()` then `Shutdown()`.
    pub const REMOVE: u32 = 0x4A2C_0389; // 1244398473
    /// `SetMinMaxDistance(data1, data2)`.
    pub const SET_MIN_MAX_DISTANCE: u32 = 0xEA2D_827C; // -366116228
}

/// The cIFreshPlayer face of an interface result (cFreshPlayer, or the
/// cIFreshPlayer base of cFreshDimensionPlayer).
// Callers pass this function by path to `Option::and_then` with an owned object.
#[allow(clippy::needless_pass_by_value, reason = "passed as a value to and_then and used by another crate")]
pub fn as_ifresh_player(i: DynObj) -> Option<Rc<dyn FreshPlayerInterface>> {
    crate::com::RoleLookup::role::<dyn FreshPlayerInterface>(&i)
}

// ---------------------------------------------------------------------------
// g_FreshSection and the file statics
// ---------------------------------------------------------------------------

thread_local! {
    /// Critical section locked by every player. The engine is single-threaded here; only the lock depth is kept, for the is-locked test of the fade timer callback.
    static FRESH_SECTION: Cell<u32> = const { Cell::new(0) };
    /// Count of sounds successfully loaded; incremented on every start that got a sound.
    static NUM_SNDS_LOADED: Cell<i32> = const { Cell::new(0) };
    /// `_ZL12g_lNumStarts`: ++ before each Start in cFreshPlayer::Update.
    static NUM_STARTS: Cell<i32> = const { Cell::new(0) };
    /// Counter state for the player's update routine.
    static NUM_UPDATES: Cell<i32> = const { Cell::new(0) };
    static NUM_BEAT_UPDATES: Cell<i32> = const { Cell::new(0) };
    static NUM_GET_CELL_TO_ADDS: Cell<i32> = const { Cell::new(0) };
    /// lLastReportTime and its guard variable.
    static LAST_REPORT_TIME: Cell<Option<i32>> = const { Cell::new(None) };
}

/// `g_FreshSection`, as the code uses it (Lock/Unlock/IsLocked).
pub(crate) mod section {
    use super::FRESH_SECTION;

    pub fn lock() {
        FRESH_SECTION.with(|s| s.set(s.get() + 1));
    }
    pub fn unlock() {
        FRESH_SECTION.with(|s| s.set(s.get().saturating_sub(1)));
    }
    pub fn is_locked() -> bool {
        FRESH_SECTION.with(|s| s.get() > 0)
    }
}

/// Diagnostic counters of the original (they never influence playback).
pub mod stats {
    use super::*;

    pub fn num_snds_loaded() -> i32 {
        NUM_SNDS_LOADED.with(std::cell::Cell::get)
    }
    pub fn num_starts() -> i32 {
        NUM_STARTS.with(std::cell::Cell::get)
    }
    pub fn num_updates() -> i32 {
        NUM_UPDATES.with(std::cell::Cell::get)
    }
    pub fn num_beat_updates() -> i32 {
        NUM_BEAT_UPDATES.with(std::cell::Cell::get)
    }
    pub fn num_get_cell_to_adds() -> i32 {
        NUM_GET_CELL_TO_ADDS.with(std::cell::Cell::get)
    }
    /// Clears every counter and the lLastReportTime guard (tests).
    pub fn reset() {
        for c in [&NUM_SNDS_LOADED, &NUM_STARTS, &NUM_UPDATES, &NUM_BEAT_UPDATES, &NUM_GET_CELL_TO_ADDS] {
            c.with(|c| c.set(0));
        }
        LAST_REPORT_TIME.with(|c| c.set(None));
    }

    pub(crate) fn inc(c: &'static std::thread::LocalKey<Cell<i32>>) {
        c.with(|c| c.set(c.get().wrapping_add(1)));
    }
    pub(crate) fn snds_loaded() -> &'static std::thread::LocalKey<Cell<i32>> {
        &NUM_SNDS_LOADED
    }
    pub(crate) fn starts() -> &'static std::thread::LocalKey<Cell<i32>> {
        &NUM_STARTS
    }
    pub(crate) fn updates() -> &'static std::thread::LocalKey<Cell<i32>> {
        &NUM_UPDATES
    }
    pub(crate) fn beat_updates() -> &'static std::thread::LocalKey<Cell<i32>> {
        &NUM_BEAT_UPDATES
    }
    pub(crate) fn get_cell_to_adds() -> &'static std::thread::LocalKey<Cell<i32>> {
        &NUM_GET_CELL_TO_ADDS
    }
    /// The every-10-s reset of `cFreshPlayer::Update`: `elapsed` is the
    /// player's timer; the static is initialised once (guard variable).
    pub(crate) fn report_tick(elapsed: impl Fn() -> i32) {
        let last = if let Some(t) = LAST_REPORT_TIME.with(std::cell::Cell::get) {
            t
        } else {
            let t = elapsed();
            LAST_REPORT_TIME.with(|c| c.set(Some(t)));
            t
        };
        // `cmpl $0x2711; jl`: signed difference >= 10001.
        if elapsed().wrapping_sub(last) >= 10001 {
            for c in [&NUM_UPDATES, &NUM_BEAT_UPDATES, &NUM_GET_CELL_TO_ADDS, &NUM_STARTS] {
                c.with(|c| c.set(0));
            }
            let t = elapsed();
            LAST_REPORT_TIME.with(|c| c.set(Some(t)));
        }
    }
}
