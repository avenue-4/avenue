//! Plays one score. The sound system runs this every 250 ms once playing.
//! Beat engine: beat n is due at `(n - base) * 60000 / tempo` ms of the player's timer; every due beat is processed in one call (catch-up), and on each:
//! - at the decision beats (beat-in-bar == BPB - 1 or BPB - 6) and when the score's "pri" is set, a playing cell may be marked dying (`GetCellToSubtract`); then, if fewer than max cells are busy (minus the dying ones), the play percent is not 0 and the player is neither fading nor manual, `GetCellToAdd` picks a cell (retried for a dying cell of probability 19 with a group, and when below the minimum), it gets a 3D position from the divisions grid and is started;
//! - every cell player gets `Update()` (loop counting, end detection);
//! - beat-in-bar advances, wrapping from BPB to 1.
//!   Quirks:
//! - `(n - base) * 60000` is a 32-bit product: after 35792 beats it wraps negative, the unsigned compare then stalls the engine (until Stop/Play, `SetTempo` or Reseed; the 24 h reset at 86400001 ms is never reached first at tempos above 24).
//! - `SetTempo` sets the beat counter to base + beat-in-bar, delaying the next beat by beat-in-bar beats.
//! - `SetVolume` applies the volume both as the player volume and as every cell player's `SetVol` factor (squared), and Init sets the player volume to the score volume, which is a cell volume factor too.
//! - The game never calls SetXPos/SetYPos, so the selection area is the one Play gives (SetXPos(0) / SetYPos(0) clamped to the area half-sizes).
//! - The C library `rand()` decides probabilistic cells ([`libc_rand`]).
//!   Where a null pointer would be dereferenced on paths the shipped data never reaches (exclusion cells naming an empty slot, `GetCellToSubtract` on empty slots, a score loaded over an initialised player), a missing cell player is treated as idle instead.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use framework::random::Random;
use persist::ResourceKey;

use crate::clock::Timer;
use crate::com::{self, Object};
use crate::interfaces::SndUpdateTarget;
use crate::resources;

use super::callback_timer::CallbackTimer;
use super::cell_player::{ExternalSoundSystem, FreshCellPlayer};
use super::libc_rand;
use super::score::{self, FreshCell, FreshScore, GRID, ScoreHeader};
use super::tables::{self, AL_CELL_PROB_MULTIPLIER};
use super::{section, stats};
use framework::cast::*;

/// cIFreshPlayer, in vtable order (slots f18..f120 of cFreshPlayer and of
/// the cIFreshPlayer base of cFreshDimensionPlayer). This is the interface
/// the game uses.
pub trait FreshPlayerInterface: Object {
    /// f18 `Init()`
    fn init(&self) -> bool;
    /// f20 Init(PersistResourceKey const&)
    fn init_key(&self, key: &ResourceKey) -> bool;
    /// f28 LoadScore(StringInterface const&, unsigned)
    fn load_score(&self, name: &str, index: u32) -> bool;
    /// f30 GetScore(unsigned)
    fn get_score(&self, index: u32) -> Option<Rc<FreshScore>>;
    /// f38
    fn shutdown(&self) -> bool;
    /// f40
    fn play(&self) -> bool;
    /// f48
    fn is_playing(&self) -> bool;
    /// f50
    fn stop(&self) -> bool;
    /// f58
    fn set_volume(&self, v: i32) -> bool;
    /// f60 FadeVolume(ms, target, stop when done)
    fn fade_volume(&self, ms: i32, target: i32, stop: bool) -> bool;
    /// f68
    fn set_y_pos(&self, v: i32) -> bool;
    /// f70
    fn set_x_pos(&self, v: i32) -> bool;
    /// f78
    fn set_zoom(&self, v: i32) -> bool;
    /// f80
    fn set_play_percent(&self, v: i32) -> bool;
    /// f88
    fn set_tempo(&self, v: i32) -> bool;
    /// f90
    fn get_y_pos(&self) -> i32;
    /// f98
    fn get_x_pos(&self) -> i32;
    /// fa0
    fn get_zoom(&self) -> i32;
    /// fa8
    fn set_manual(&self, b: bool) -> bool;
    /// fb0
    fn get_first_selectable_row(&self) -> i32;
    /// fb8
    fn get_last_selectable_row(&self) -> i32;
    /// fc0
    fn get_first_selectable_column(&self) -> i32;
    /// fc8
    fn get_last_selectable_column(&self) -> i32;
    /// fd0 GetCellPlayer(row, col, unused)
    fn get_cell_player(&self, row: u32, col: u32, u: u32) -> Option<Rc<FreshCellPlayer>>;
    /// fd8
    fn reseed(&self, seed: u32) -> bool;
    /// fe0
    fn set_head_relative(&self, b: bool) -> bool;
    /// fe8
    fn set_min_max_distance(&self, min: u32, max: u32) -> bool;
    /// ff0
    fn set_num_divisions_x(&self, n: u32) -> bool;
    /// ff8
    fn set_num_divisions_z(&self, n: u32) -> bool;
    /// f100
    fn set_division_enabled(&self, x: u32, z: u32, enabled: bool) -> bool;
    /// f108
    fn set_division_3d_position(&self, x: u32, z: u32, px: i32, py: i32, pz: i32) -> bool;
    /// f110
    fn set_key(&self, key: &ResourceKey);
    /// f118
    fn get_key(&self) -> ResourceKey;
    /// f120
    fn set_external_sound_system_interface(&self, ext: Option<Rc<dyn ExternalSoundSystem>>);
}
framework::interface_id!(dyn FreshPlayerInterface = crate::freshness::IID_IFRESHPLAYER);

/// One division of the 3x3 grid of 3D positions (X, Y and Z, each `[x][z]`).
type DivisionPositions = [[(i32, i32, i32); 3]; 3];

/// Plain-data state of [`FreshPlayer`]: the scalar, flag, timer and position fields that are not shared handles.
struct FreshPlayerState {
    init: bool,
    /// Random number generator, seeded with -1 meaning the time, in the constructor.
    rng: Random,
    /// The player's level (1024).
    volume: i32,
    /// Timer (created by Play, deleted by Stop).
    timer: Option<Timer>,
    playing: bool,
    manual: bool,
    /// Speed copied from the score by Play.
    tempo: i32,
    /// Position on x, y and z (1).
    x_pos: i32,
    y_pos: i32,
    z_pos: i32,
    zoom: i32,
    /// Count of selection-area cells (15): Init counts slots,
    /// `UpdatePlayerInfo` counts present cells; the divisor of the
    /// probability table.
    cells_in_area: i32,
    /// Beat within the bar (0).
    beat_in_bar: i32,
    /// Beat counter (1).
    beat: i32,
    /// Base for the beat counter (0).
    beat_base: i32,
    /// Copies of the score's min/max (0 / 4), never read.
    min_cells: i32,
    max_cells: i32,
    /// Cells/groups in the area (each group counts once), the cap of `GetMinCellsPlaying`.
    groups_in_area: i32,
    /// Column half-size of the selection area (3).
    sel_x: i32,
    /// Row half-size of the selection area (3).
    sel_y: i32,
    /// Last subtracted cell (row, col).
    last_subtracted: (i32, i32),
    /// Last started cell (row, col).
    last_started: (i32, i32),
    /// `UpdateListener` values (1, 1), never read.
    listener: (i32, i32),
    /// Data directory, as a string.
    data_dir: String,
    /// Percentage (100).
    play_percent: i32,
    /// Set by `SetStressLevel` (0), never read.
    stress_level: i32,
    paused: bool,
    fading: bool,
    /// (100) / (0) / (not initialised; false).
    fade_step: i32,
    fade_target: i32,
    fade_stop: bool,
    /// (100) / (1000)
    min_distance: u32,
    max_distance: u32,
    /// Last division used (x, z).
    last_division: (u32, u32),
    /// Highest division index in x / z (2 / 2).
    num_divisions_x: u32,
    num_divisions_z: u32,
    /// (true)
    head_relative: bool,
    /// Enabled flags, byte `x * 3 + z`.
    division_enabled: [bool; 9],
    division_pos: DivisionPositions,
    key: ResourceKey,
}

impl FreshPlayerState {
    fn new() -> Self {
        Self {
            init: false,
            rng: Random::new(u32::MAX),
            volume: 1024,
            timer: None,
            playing: false,
            manual: false,
            tempo: 0,
            x_pos: 1,
            y_pos: 1,
            z_pos: 1,
            zoom: 1,
            cells_in_area: 15,
            beat_in_bar: 0,
            beat: 1,
            beat_base: 0,
            min_cells: 0,
            max_cells: 4,
            groups_in_area: 0,
            sel_x: 3,
            sel_y: 3,
            last_subtracted: (0, 0),
            last_started: (0, 0),
            listener: (1, 1),
            data_dir: String::new(),
            play_percent: 100,
            stress_level: 0,
            paused: false,
            fading: false,
            fade_step: 100,
            fade_target: 0,
            fade_stop: false,
            min_distance: 100,
            max_distance: 1000,
            last_division: (0, 0),
            num_divisions_x: 2,
            num_divisions_z: 2,
            head_relative: true,
            division_enabled: [false, true, false, true, false, true, false, true, false],
            division_pos: [[(0, 0, 0); 3]; 3],
            key: ResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
        }
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<FreshPlayerState>;
};

pub struct FreshPlayer {
    /// Plain-data state (scalars, flags, timers, positions).
    st: RefCell<FreshPlayerState>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): Init, Play, Stop and
    /// `FadeVolume`, cIFreshPlayer methods the game calls through `&dyn`, hand
    /// the player to the sound system (`RegisterTarget`) and its fade timer.
    me: Weak<FreshPlayer>,
    /// The score this player plays.
    score: RefCell<Option<Rc<FreshScore>>>,
    /// 64x64 grid of `FreshCellPlayer`.
    cell_players: RefCell<Vec<Option<Rc<FreshCellPlayer>>>>,
    /// Callback timer (`CallbackTimer`).
    fade_timer: RefCell<Option<Rc<CallbackTimer>>>,
    /// External sound system (`ExternalSoundSystem`).
    ext: RefCell<Option<Rc<dyn ExternalSoundSystem>>>,
}

impl FreshPlayer {
    /// Creates a new player.
    pub fn new() -> Rc<Self> {
        let p = Rc::new_cyclic(|me| FreshPlayer {
            me: me.clone(),
            st: RefCell::new(FreshPlayerState::new()),
            // new Random(-1); Seed(-1): time-based.
            score: RefCell::new(None),
            cell_players: RefCell::new(vec![None; GRID * GRID]),
            fade_timer: RefCell::new(None),
            // [0][1], [1][0], [1][2], [2][1]: the four sides, not the
            // corners nor the centre.
            ext: RefCell::new(None),
        });
        // X = dist * (x - 1), Y = 0, Z = dist * (1 - z) over the divisions.
        {
            let mut st = p.st.borrow_mut();
            let d = st.min_distance.cast_signed();
            if st.num_divisions_x != u32::MAX {
                let mut x = 0u32;
                while x < st.num_divisions_x.wrapping_add(1) {
                    if st.num_divisions_z != u32::MAX {
                        let mut z = 0u32;
                        while z < st.num_divisions_z.wrapping_add(1) {
                            if (x as usize) < 3 && (z as usize) < 3 {
                                st.division_pos[x as usize][z as usize] =
                                    (d.wrapping_mul(x.cast_signed() - 1), 0, d.wrapping_mul(1 - z.cast_signed()));
                            }
                            z += 1;
                        }
                    }
                    x += 1;
                }
            }
        }
        p
    }

    pub fn me(&self) -> Rc<FreshPlayer> {
        self.me.upgrade().expect("FreshPlayer alive")
    }

    fn as_target(&self) -> Option<Rc<dyn SndUpdateTarget>> {
        self.me.upgrade().map(|p| p as Rc<dyn SndUpdateTarget>)
    }

    // -- what the cell players read ---------------------------------------

    /// `f18->RandomUint32Uniform()`.
    pub fn random_uint32(&self) -> u32 {
        self.st.borrow_mut().rng.random_uint32_uniform_raw()
    }
    /// The player volume.
    pub fn master_volume(&self) -> i32 {
        self.st.borrow().volume
    }
    /// `f30->fc`, the score volume (0 without a score: a null dereference in
    /// the original).
    pub fn score_volume(&self) -> i32 {
        self.score.borrow().as_ref().map_or(0, |s| s.header().volume)
    }

    fn score_rc(&self) -> Option<Rc<FreshScore>> {
        self.score.borrow().clone()
    }
    fn hdr(&self) -> Option<ScoreHeader> {
        self.score.borrow().as_ref().map(|s| s.header())
    }
    fn timer_elapsed(&self) -> u32 {
        self.st.borrow().timer.as_ref().map_or(0, super::super::clock::Timer::elapsed_ms)
    }
    /// The cell player at `this + 0x90 + row * 512 + col * 8`.
    fn cp(&self, row: i32, col: i32) -> Option<Rc<FreshCellPlayer>> {
        let i = score::grid_index(i64::from(row), i64::from(col))?;
        self.cell_players.borrow()[i].clone()
    }
    /// The score cell at `f30 + 0x50 + row * 512 + col * 8`.
    fn score_cell(&self, row: i32, col: i32) -> Option<Rc<FreshCell>> {
        let s = self.score_rc()?;
        if row < 0 || col < 0 {
            return None;
        }
        s.get_cell(row.cast_unsigned(), col.cast_unsigned(), 0)
    }

    // -- Init ----------------------------------------------------------------

    /// Loads from a file path: splits it into a directory (always starting and ending with '/') and a file name, then initialises from those. The path is not resolved against the file system's current directory.
    pub fn init_path(&self, path: &str) -> bool {
        let (dir, name) = match path.rfind('/') {
            Some(i) => (&path[..i], &path[i + 1..]),
            None => ("", path),
        };
        let mut d = dir.to_string();
        if !d.is_empty() {
            if !d.starts_with('/') {
                d.insert(0, '/');
            }
            if !d.ends_with('/') {
                d.push('/');
            }
        }
        self.init_dir_name(&d, name)
    }

    /// Loads a new score from `dir + name`; a missing file gives the default empty score (the load result is ignored), then initialises with that score and dir.
    pub fn init_dir_name(&self, dir: &str, name: &str) -> bool {
        let s = FreshScore::new();
        *self.score.borrow_mut() = Some(s.clone());
        let full = format!("{dir}{name}");
        let _ = s.load_score_file(&full);
        self.init_score(s, dir)
    }

    /// Initialises from a resource key: sets the key, reads the record from the resource manager, stores a new score (even if the record turns out empty), loads the score, then initialises.
    pub fn init_key(&self, key: &ResourceKey) -> bool {
        self.set_key(key);
        if resources::manager().is_none() {
            return false;
        }
        let Some(data) = resources::read_record(key) else { return false };
        let s = FreshScore::new();
        *self.score.borrow_mut() = Some(s.clone());
        if !s.load_score_data(&data) {
            return false;
        }
        self.init()
    }

    /// Initialises with the given score and directory.
    pub fn init_score(&self, s: Rc<FreshScore>, dir: &str) -> bool {
        section::lock();
        *self.score.borrow_mut() = Some(s);
        self.st.borrow_mut().data_dir = dir.to_string();
        let r = self.init();
        section::unlock();
        r
    }

    /// Initialises once: takes the score's volume, min/max and selection half-sizes, creates a cell player for every cell, and counts the slots inside the selection area.
    pub fn init(&self) -> bool {
        section::lock();
        if !self.st.borrow().init
            && let Some(s) = self.score_rc()
        {
            let h = s.header();
            self.st.borrow_mut().last_subtracted = (-1, -1);
            self.st.borrow_mut().last_started = (-1, -1);
            self.st.borrow_mut().volume = h.volume;
            self.st.borrow_mut().x_pos = 1;
            self.st.borrow_mut().y_pos = 1;
            self.st.borrow_mut().z_pos = 1;
            self.st.borrow_mut().min_cells = h.min_cells;
            self.st.borrow_mut().max_cells = h.max_cells;
            self.st.borrow_mut().sel_x = h.sel_x;
            self.st.borrow_mut().sel_y = h.sel_y;
            let me = self.me();
            let mut r = 0;
            while r < s.header().rows {
                let mut c = 0;
                while c < s.header().cols {
                    if let Some(cell) = s.get_cell(r.cast_unsigned(), c.cast_unsigned(), 0) {
                        let cp = FreshCellPlayer::with_player(&me);
                        cp.set_cell(Some(cell));
                        if let Some(i) = score::grid_index(i64::from(r), i64::from(c)) {
                            self.cell_players.borrow_mut()[i] = Some(cp);
                        }
                    }
                    c += 1;
                }
                r += 1;
            }
            self.st.borrow_mut().cells_in_area = 0;
            let mut r = 0;
            while r < s.header().rows {
                let mut c = 0;
                while c < s.header().cols {
                    if self.cell_is_in_selection_area(r, c) {
                        self.st.borrow_mut().cells_in_area += 1;
                    }
                    c += 1;
                }
                r += 1;
            }
            self.st.borrow_mut().init = true;
        }
        // Without a score the original dereferences null.
        section::unlock();
        true
    }

    /// Shuts down: stops playback, deletes the score and every cell player, and releases the external sound system.
    pub fn shutdown(&self) -> bool {
        self.stop_fade();
        section::lock();
        if self.st.borrow().init {
            self.stop();
            let s = self.score.borrow_mut().take();
            drop(s);
            let cps = std::mem::replace(&mut *self.cell_players.borrow_mut(), vec![None; GRID * GRID]);
            drop(cps);
        }
        self.st.borrow_mut().playing = false;
        self.st.borrow_mut().init = false;
        let e = self.ext.borrow_mut().take();
        drop(e);
        section::unlock();
        true
    }

    // -- Play / Stop -----------------------------------------------------------

    /// Sets the volume, then plays.
    pub fn play_with_volume(&self, v: i32) -> bool {
        self.set_volume(v);
        self.play()
    }

    /// Plays.
    pub fn play(&self) -> bool {
        section::lock();
        if self.st.borrow().init {
            if self.st.borrow().fading {
                self.stop_fade();
            }
            if !self.st.borrow().playing
                && let Some(h) = self.hdr()
            {
                self.st.borrow_mut().manual = false;
                self.st.borrow_mut().tempo = h.tempo;
                self.st.borrow_mut().beat_base = h.beats_per_bar;
                let mut b = h.beats_per_bar;
                if b >= 3 {
                    b -= 1;
                    self.st.borrow_mut().beat_base = b;
                }
                self.st.borrow_mut().beat_in_bar = b;
                self.st.borrow_mut().beat = b;
                self.update_player_info();
                let mut t = Timer::new();
                t.start();
                self.st.borrow_mut().timer = Some(t);
                self.set_x_pos(h.start_x);
                self.set_y_pos(h.start_y);
                self.st.borrow_mut().playing = true;
                if let (Some(sys), Some(t)) = (com::snd_sys(), self.as_target()) {
                    sys.register_target(t, 250);
                }
            }
        }
        section::unlock();
        true
    }

    /// Counts the present cells in the selection area, and the cells and groups (a group counts once).
    pub fn update_player_info(&self) {
        let Some(s) = self.score_rc() else { return };
        // 32-byte stack array indexed by group id in the original (ids >= 32
        // would write past it); the shipped groups are 0..3.
        let mut seen = [false; 256];
        self.st.borrow_mut().cells_in_area = 0;
        self.st.borrow_mut().groups_in_area = 0;
        let mut r = self.get_first_selectable_row();
        if r > self.get_last_selectable_row() {
            return;
        }
        loop {
            let c0 = self.get_first_selectable_column();
            if c0 <= self.get_last_selectable_column() {
                let mut c = c0;
                loop {
                    if let Some(cell) =
                        (r >= 0 && c >= 0).then(|| s.get_cell(r.cast_unsigned(), c.cast_unsigned(), 0)).flatten()
                    {
                        let g = cell.get_group_id() as usize;
                        if g == 0 {
                            self.st.borrow_mut().groups_in_area += 1;
                        } else if !seen.get(g).copied().unwrap_or(false) {
                            if let Some(x) = seen.get_mut(g) {
                                *x = true;
                            }
                            self.st.borrow_mut().groups_in_area += 1;
                        }
                        self.st.borrow_mut().cells_in_area += 1;
                    }
                    let more = c < self.get_last_selectable_column();
                    c += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = r < self.get_last_selectable_row();
            r += 1;
            if !more {
                break;
            }
        }
    }

    /// Stops playback.
    pub fn stop(&self) -> bool {
        section::lock();
        let r = self.stop_no_lock();
        section::unlock();
        r
    }

    /// Stops without taking the lock: unregisters from the sound system, stops any fade, deletes the timer, and stops every busy cell player.
    pub fn stop_no_lock(&self) -> bool {
        if !self.st.borrow().init || !self.st.borrow().playing {
            return true;
        }
        if let (Some(sys), Some(t)) = (com::snd_sys(), self.as_target()) {
            sys.unregister_target(&t);
        }
        self.stop_fade();
        if let Some(t) = self.st.borrow_mut().timer.as_mut() {
            t.stop();
        }
        self.st.borrow_mut().timer = None;
        if let Some(h) = self.hdr() {
            for r in 0..h.rows.max(0) {
                for c in 0..h.cols.max(0) {
                    if let Some(cp) = self.cp(r, c)
                        && cp.is_busy()
                    {
                        cp.stop();
                    }
                }
            }
        }
        self.st.borrow_mut().playing = false;
        true
    }

    /// Stops any running volume fade.
    pub fn stop_fade(&self) {
        if !self.st.borrow().fading {
            return;
        }
        let t = self.fade_timer.borrow().clone();
        if let Some(t) = &t {
            t.stop();
        }
        section::lock();
        self.st.borrow_mut().fading = false;
        section::unlock();
        if let Some(t) = &t {
            t.stop();
        }
        let old = self.fade_timer.borrow_mut().take();
        drop(old);
    }

    // -- the beat engine ---------------------------------------------------------

    /// Update callback, run every 250 ms by the sound system.
    pub fn update(&self, _dt: i32) {
        let Some(_) = self.score_rc() else { return };
        let min_cells = self.get_min_cells_playing();
        let max_cells = self.get_max_cells_playing();
        if !self.st.borrow().init || !self.st.borrow().playing || self.st.borrow().paused {
            return;
        }
        section::lock();
        stats::inc(stats::updates());
        stats::report_tick(|| self.timer_elapsed().cast_signed());
        let now = self.timer_elapsed();
        let mut hint: i32 = 0;
        let (mut row, mut col): (i32, i32);
        loop {
            let tempo = self.st.borrow().tempo;
            let due: u32 = if tempo == 0 {
                u32::MAX
            } else {
                let st = self.st.borrow();
                st.beat.wrapping_sub(st.beat_base).wrapping_mul(60000).wrapping_div(tempo).cast_unsigned()
            };
            if now < due {
                break;
            }
            let Some(h) = self.hdr() else { break };
            if now >= 86_400_001 {
                let b = h.beats_per_bar;
                self.st.borrow_mut().beat_base = b;
                self.st.borrow_mut().beat_in_bar = b;
                self.st.borrow_mut().beat = b;
                if let Some(t) = self.st.borrow_mut().timer.as_mut() {
                    t.restart();
                }
                let _ = self.timer_elapsed();
                break;
            }
            stats::inc(stats::beat_updates());
            let bpb = h.beats_per_bar;
            let is_decision = |b: i32| b == bpb.wrapping_sub(1) || b == bpb.wrapping_sub(6);
            let mut sub_prob: i32 = 0;
            if is_decision(self.st.borrow().beat_in_bar)
                && self.num_cells_playing() >= min_cells
                && !self.st.borrow().manual
                && h.pri != 0
                && let Some((r, c)) = self.cell_to_subtract()
                && let Some(cp) = self.cp(r, c)
            {
                cp.set_dying(true);
                let cell = cp.get_cell();
                hint = cell.as_ref().map_or(0, |c| c.get_group_id().cast_signed());
                if hint == 0 {
                    sub_prob = 0;
                    hint = 0;
                } else {
                    sub_prob = cell.map_or(0, |c| c.get_probability());
                }
            }
            let busy = self.num_cells_busy();
            let dying = self.num_cells_dying();
            if is_decision(self.st.borrow().beat_in_bar) {
                let active = busy.wrapping_sub(dying);
                if active < max_cells
                    && self.st.borrow().play_percent != 0
                    && !(self.st.borrow().fading || self.st.borrow().manual)
                {
                    let mut ok = self.cell_to_add(hint);
                    stats::inc(stats::get_cell_to_adds());
                    if sub_prob == 19 && hint != 0 && ok.is_none() {
                        ok = self.cell_to_add(hint);
                    }
                    if sub_prob == 19 && hint != 0 && ok.is_none() {
                        ok = self.cell_to_add(hint);
                    }
                    if active < min_cells && ok.is_none() {
                        ok = self.cell_to_add(hint);
                        stats::inc(stats::get_cell_to_adds());
                    }
                    if let Some((row, col)) = ok
                        && let Some(cp) = self.cp(row, col)
                        && self.calculate_cellplayer_3d_position(&cp)
                    {
                        let cell = self.score_cell(row, col);
                        stats::inc(stats::starts());
                        cp.set_cell(cell);
                        cp.set_external_sound_system_interface(self.ext.borrow().clone());
                        cp.start();
                        self.st.borrow_mut().last_started = (row, col);
                    }
                }
            }
            // Every cell player's Update; the loop counters are the
            // row/col variables of the out-parameters above.
            row = 0;
            while row < self.hdr().map_or(0, |h| h.rows) {
                col = 0;
                while col < self.hdr().map_or(0, |h| h.cols) {
                    if let Some(cp) = self.cp(row, col) {
                        cp.update();
                    }
                    col += 1;
                }
                row += 1;
            }
            let old = self.st.borrow().beat_in_bar;
            let bpb = self.hdr().map_or(bpb, |h| h.beats_per_bar);
            self.st.borrow_mut().beat_in_bar = if old >= bpb { 1 } else { old.wrapping_add(1) };
            {
                let v = self.st.borrow().beat.wrapping_add(1);
                self.st.borrow_mut().beat = v;
            };
        }
        section::unlock();
    }

    /// Picks a random enabled division other than the previous one (the draw over all enabled divisions can fall past the candidates, keeping the previous one), then sets the head-relative position, distances and position on the cell player.
    pub fn calculate_cellplayer_3d_position(&self, cp: &FreshCellPlayer) -> bool {
        let nx = self.st.borrow().num_divisions_x;
        if nx == u32::MAX {
            return false;
        }
        let enabled = self.st.borrow().division_enabled;
        let en = |x: u32, z: u32| -> bool {
            let i = x as usize * 3 + z as usize;
            enabled.get(i).copied().unwrap_or(false)
        };
        let mut count: u32 = 0;
        let mut x = 0u32;
        while x < nx.wrapping_add(1) {
            let nz = self.st.borrow().num_divisions_z;
            if nz != u32::MAX {
                let mut z = 0u32;
                while z < nz.wrapping_add(1) {
                    count = count.wrapping_add(u32::from(en(x, z)));
                    z += 1;
                }
            }
            x += 1;
        }
        if count == 0 {
            return false;
        }
        let (mut lx, mut lz) = self.st.borrow().last_division;
        let mut r = self.st.borrow_mut().rng.random_uint32_uniform(count.wrapping_mul(1000));
        let nx = self.st.borrow().num_divisions_x;
        'found: {
            if nx == u32::MAX {
                break 'found;
            }
            let mut x = 0u32;
            while x < nx.wrapping_add(1) {
                let nz = self.st.borrow().num_divisions_z;
                if nz != u32::MAX {
                    let mut z = 0u32;
                    while z < nz.wrapping_add(1) {
                        let (px, pz) = self.st.borrow().last_division;
                        if en(x, z) && (x != px || z != pz) {
                            if r < 1000 {
                                lx = x;
                                lz = z;
                                break 'found;
                            }
                            r -= 1000;
                        }
                        z += 1;
                    }
                }
                x += 1;
            }
        }
        self.st.borrow_mut().last_division = (lx, lz);
        let head_relative = self.st.borrow().head_relative;
        cp.set_head_relative(head_relative);
        let min_distance = self.st.borrow().min_distance;
        let max_distance = self.st.borrow().max_distance;
        cp.set_min_max_distance(min_distance, max_distance);
        let pos = self.st.borrow().division_pos;
        let p = pos.get(lx as usize).and_then(|row| row.get(lz as usize)).copied().unwrap_or((0, 0, 0));
        cp.set_3d_position(p.0, p.1, p.2);
        true
    }

    /// Returns the chance a cell starts: 0 = no, 1 = yes (random), 2 = group of the hint, 100 = certain, 101 = certain and of the hint's group.
    pub fn prob_of_cell_starting(&self, row: i32, col: i32, hint: i32) -> i32 {
        let Some(cell) = self.score_cell(row, col) else { return 0 };
        // No null test on the cell player in the original.
        let Some(cp) = self.cp(row, col) else { return 0 };
        if cp.is_dead() || cp.is_busy() {
            return 0;
        }
        if !self.cell_is_in_selection_area(row, col) {
            return 0;
        }
        if self.st.borrow().last_subtracted == (row, col) {
            return 0;
        }
        let Some(h) = self.hdr() else { return 0 };
        if cell.get_group_id() != 0 {
            let mut r = 0;
            while r < self.hdr().map_or(0, |h| h.rows) {
                let mut c = 0;
                while c < self.hdr().map_or(0, |h| h.cols) {
                    if let Some(o) = self.cp(r, c)
                        && let Some(oc) = o.get_cell()
                        && cell.get_group_id() == oc.get_group_id()
                        && o.is_busy()
                        && !o.is_dying()
                    {
                        return 0;
                    }
                    c += 1;
                }
                r += 1;
            }
        }
        for p in cell.exclusions() {
            if p.y < h.rows && p.x < h.cols {
                // Signed compares: negative coordinates pass and read before
                // the array, an empty slot is a null call in the original.
                if let Some(o) = self.cp(p.y, p.x)
                    && o.is_busy()
                    && !o.is_dying()
                {
                    return 0;
                }
            }
        }
        let p = cell.get_probability();
        if p >= 21 {
            cell.set_probability(20);
        } else {
            if p < 0 {
                cell.set_probability(0);
                return 0;
            }
            if p == 0 {
                return 0;
            }
            if p != 20 {
                if self.st.borrow().cells_in_area == 0 {
                    self.st.borrow_mut().cells_in_area = 10;
                }
                let n = self.st.borrow().cells_in_area;
                if hint != 0 && cell.get_group_id().cast_signed() == hint {
                    return 2;
                }
                let threshold = AL_CELL_PROB_MULTIPLIER[cell.get_probability().wrap::<usize>()].wrapping_div(n);
                return i32::from(libc_rand::rand() < threshold);
            }
        }
        if hint != 0 && cell.get_group_id().cast_signed() == hint { 101 } else { 100 }
    }

    /// True when `|row - y| <= SelY && |col - x| <= SelX`.
    pub fn cell_is_in_selection_area(&self, row: i32, col: i32) -> bool {
        if tables::abs_i32(row.wrapping_sub(self.st.borrow().y_pos)) > self.st.borrow().sel_y {
            return false;
        }
        tables::abs_i32(col.wrapping_sub(self.st.borrow().x_pos)) <= self.st.borrow().sel_x
    }

    /// Searches for the cell to start: from a random start inside the selection area, scans rows start..=last then first..start, each row from the start column to the last and then from the first column to the start, keeping the first cell with the highest probability. The cell is `None` when the best probability is 0.
    pub fn cell_to_add(&self, hint: i32) -> Option<(i32, i32)> {
        let r = self.random_uint32();
        let first_row = self.get_first_selectable_row();
        let first_col = self.get_first_selectable_column();
        let last_row = self.get_last_selectable_row();
        let last_col = self.get_last_selectable_column();
        let h = self.hdr()?;
        let a = ((r >> 8) & 0xff).cast_signed();
        let b = (r & 0xff).cast_signed();
        let sy = self.st.borrow().sel_y;
        let row_off = a.wrapping_rem(sy.wrapping_mul(2).wrapping_add(1));
        let sx = self.st.borrow().sel_x;
        let col_off = b.wrapping_rem(sx.wrapping_mul(2).wrapping_add(1));
        let mut start_row = self.st.borrow().y_pos.wrapping_sub(sy).wrapping_add(row_off);
        let mut start_col = self.st.borrow().x_pos.wrapping_sub(sx).wrapping_add(col_off);
        if start_row < 0 {
            start_row = 0;
        }
        if start_col < 0 {
            start_col = 0;
        }
        if start_row >= h.rows {
            start_row = h.rows.wrapping_sub(1);
        }
        if start_col >= h.cols {
            start_col = h.cols.wrapping_sub(1);
        }
        let mut best = 0;
        let mut found = (0, 0);
        let mut try_cell = |rr: i32, cc: i32, best: &mut i32| {
            let p = self.prob_of_cell_starting(rr, cc, hint);
            if p > *best {
                found = (rr, cc);
                *best = p;
            }
        };
        let scan_row = |rr: i32, best: &mut i32, try_cell: &mut dyn FnMut(i32, i32, &mut i32)| {
            if start_col <= last_col {
                let mut c = start_col;
                loop {
                    try_cell(rr, c, best);
                    let more = c < last_col;
                    c = c.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            let mut c = first_col;
            while c < start_col {
                try_cell(rr, c, best);
                c += 1;
            }
        };
        if start_row <= last_row {
            let mut rr = start_row;
            loop {
                scan_row(rr, &mut best, &mut try_cell);
                let more = rr < last_row;
                rr = rr.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        let mut rr = first_row;
        while rr < start_row {
            scan_row(rr, &mut best, &mut try_cell);
            rr += 1;
        }
        // `hint == 3 && best <= 1` walks an empty std::list<int>: no effect.
        (best != 0).then_some(found)
    }

    pub fn toggle_cell(&self, row: i32, col: i32) -> bool {
        let Some(cp) = self.cp(row, col) else { return true };
        if cp.is_busy() {
            self.subtract_cell(row, col);
            return true;
        }
        if self.calculate_cellplayer_3d_position(&cp) {
            cp.set_cell(self.score_cell(row, col));
            cp.start();
        }
        true
    }

    /// Finds a cell to stop: first a playing, non-dying cell outside the selection area, scanning all rows from a random start (rows r0.. then 0..r0, each from c0 then 0..c0); else a random playing, non-dying cell inside the area whose probability is not 20. The two index arrays it allocates are never freed. Only reached when the score's "pri" is set.
    pub fn cell_to_subtract(&self) -> Option<(i32, i32)> {
        let (mut row_v, mut col_v) = (0i32, 0i32);
        let (row, col) = (&mut row_v, &mut col_v);
        let r = self.random_uint32();
        let h = self.hdr()?;
        // Divisions by rows/cols: zero would trap in the original.
        if h.rows == 0 || h.cols == 0 {
            return None;
        }
        let r0 = (((r >> 8) & 0xff).cast_signed()).wrapping_rem(h.rows);
        let c0 = ((r & 0xff).cast_signed()).wrapping_rem(h.cols);
        let outside = |rr: i32, cc: i32| -> bool {
            // No null test on the cell player in the original.
            match self.cp(rr, cc) {
                Some(cp) => cp.is_playing() && !self.cell_is_in_selection_area(rr, cc) && !cp.is_dying(),
                None => false,
            }
        };
        let rows = || self.hdr().map_or(0, |h| h.rows);
        let cols = || self.hdr().map_or(0, |h| h.cols);
        *row = r0;
        if r0 < rows() {
            loop {
                *col = c0;
                while *col < cols() {
                    if outside(*row, *col) {
                        return Some((*row, *col));
                    }
                    *col += 1;
                }
                *col = 0;
                while *col < c0 {
                    if outside(*row, *col) {
                        return Some((*row, *col));
                    }
                    *col += 1;
                }
                *row += 1;
                if *row >= rows() {
                    break;
                }
            }
        }
        *row = 0;
        if r0 != 0 {
            loop {
                *col = c0;
                while *col < cols() {
                    if outside(*row, *col) {
                        return Some((*row, *col));
                    }
                    *col += 1;
                }
                *col = 0;
                while *col < c0 {
                    if outside(*row, *col) {
                        return Some((*row, *col));
                    }
                    *col += 1;
                }
                *row += 1;
                if *row >= r0 {
                    break;
                }
            }
        }
        // Inside the area.
        let y = self.st.borrow().y_pos;
        let x = self.st.borrow().x_pos;
        let sy = self.st.borrow().sel_y;
        let sx = self.st.borrow().sel_x;
        let r1 = (y.wrapping_sub(sy)).max(0);
        let c1 = (x.wrapping_sub(sx)).max(0);
        let rows_n = rows();
        let cols_n = cols();
        let r2 = if sy.wrapping_add(y) < rows_n { sy.wrapping_add(y) } else { rows_n.wrapping_sub(1) };
        let c2 = if sx.wrapping_add(x) < cols_n { sx.wrapping_add(x) } else { cols_n.wrapping_sub(1) };
        let mut cand: Vec<(i32, i32)> = Vec::new();
        *row = r1;
        if r1 > r2 {
            return None;
        }
        loop {
            *col = c1;
            if c1 <= c2 {
                loop {
                    if let Some(cp) = self.cp(*row, *col)
                        && cp.is_playing()
                    {
                        let p = cp.get_cell().map_or(0, |c| c.get_probability());
                        if p != 20 && !cp.is_dying() {
                            cand.push((*row, *col));
                        }
                    }
                    let more = *col < c2;
                    *col += 1;
                    if !more {
                        break;
                    }
                }
            }
            let more = *row < r2;
            *row += 1;
            if !more {
                break;
            }
        }
        if cand.is_empty() {
            return None;
        }
        let k = (self.random_uint32() % cand.len().trunc::<u32>()) as usize;
        Some(cand[k])
    }

    pub fn subtract_cell(&self, row: i32, col: i32) {
        self.st.borrow_mut().last_subtracted = (row, col);
        let Some(cp) = self.cp(row, col) else { return };
        if !cp.is_busy() {
            // IsPlaying (vtable f50) with the result unused.
            let _ = cp.is_playing();
        }
        if cp.is_busy() {
            cp.stop();
        }
    }

    // -- volume and fades -------------------------------------------------------

    pub fn set_volume(&self, v: i32) -> bool {
        section::lock();
        let r = self.set_volume_no_lock(v);
        section::unlock();
        r
    }

    /// Sets the player volume, then the volume factor on every cell player.
    pub fn set_volume_no_lock(&self, v: i32) -> bool {
        if !self.st.borrow().init {
            return true;
        }
        self.st.borrow_mut().volume = v;
        if let Some(h) = self.hdr() {
            for r in 0..h.rows.max(0) {
                for c in 0..h.cols.max(0) {
                    if let Some(cp) = self.cp(r, c) {
                        let volume = self.st.borrow().volume;
                        cp.set_vol(volume);
                    }
                }
            }
        }
        true
    }

    /// Called by the fade timer: skipped while the section is held; takes one step of `(target - volume) / 20`, clamped to 0..1024; ends the fade at the target (and stops the player for a fade-out with the stop flag).
    pub fn process_volume_fade_timer_callback(&self) -> i32 {
        if section::is_locked() {
            return 1;
        }
        section::lock();
        if self.st.borrow().fading {
            let mut v = self.st.borrow().fade_step.wrapping_add(self.st.borrow().volume);
            if v < 0 {
                v = 0;
            }
            if v >= 1025 {
                v = 1024;
            }
            self.set_volume_no_lock(v);
            let step = self.st.borrow().fade_step;
            if step < 0 {
                if v <= self.st.borrow().fade_target {
                    self.stop_fade();
                    if self.st.borrow().fade_stop {
                        self.stop_no_lock();
                    }
                }
            } else if step != 0 && v >= self.st.borrow().fade_target {
                self.stop_fade();
            }
        }
        section::unlock();
        0
    }

    /// Fades the volume over `ms`: steps of `(target - volume) / 20` every `ms / 20` ms on a callback timer; a difference under 20 sets the volume at once (and stops when asked).
    pub fn fade_volume(&self, ms: i32, target: i32, stop: bool) -> bool {
        section::lock();
        if self.st.borrow().init && self.st.borrow().playing {
            self.st.borrow_mut().fade_stop = stop;
            self.st.borrow_mut().fade_target = target;
            let diff = target.wrapping_sub(self.st.borrow().volume);
            self.st.borrow_mut().fade_step = diff / 20;
            if diff.wrapping_add(19).cast_unsigned() > 38 {
                if !self.st.borrow().fading {
                    let t = CallbackTimer::new();
                    *self.fade_timer.borrow_mut() = Some(t.clone());
                    let me = self.me.clone();
                    t.set_callback_function(Some(Rc::new(move || {
                        if let Some(p) = me.upgrade() {
                            p.process_volume_fade_timer_callback();
                        }
                    })));
                    t.set_resolution(100);
                    t.start_periodic((ms / 20).cast_unsigned());
                    self.st.borrow_mut().fading = true;
                }
            } else {
                self.set_volume(target);
                if stop {
                    self.stop();
                }
            }
        }
        section::unlock();
        true
    }

    pub fn set_tempo(&self, t: i32) -> bool {
        section::lock();
        if self.is_playing() && self.st.borrow().tempo != t {
            self.st.borrow_mut().tempo = t;
            if let Some(tm) = self.st.borrow_mut().timer.as_mut() {
                tm.stop();
                tm.restart();
            }
            {
                let v = self.st.borrow().beat_base.wrapping_add(self.st.borrow().beat_in_bar);
                self.st.borrow_mut().beat = v;
            };
            let _ = self.timer_elapsed();
            let _ = self.timer_elapsed();
        }
        section::unlock();
        true
    }

    // -- position --------------------------------------------------------------

    /// Sets the x position: `v * cols / 1000`, snapped to the selection grid when the score's "pri" is set, clamped to `[SelX, cols - SelX - 1]`, then to `[0, cols - 1]`.
    pub fn set_x_pos(&self, a: i32) -> bool {
        if !self.st.borrow().init {
            return true;
        }
        let Some(h) = self.hdr() else { return true };
        let cols = h.cols;
        let mut v = a.wrapping_mul(cols) / 1000;
        let s = self.st.borrow().sel_x;
        if h.pri != 0 {
            let m = v.wrapping_rem(s.wrapping_mul(2).wrapping_add(1));
            v = v.wrapping_add(s).wrapping_sub(m);
        }
        let hi = cols.wrapping_sub(s);
        let mut d = if v < hi { v } else { hi.wrapping_sub(1) };
        if d < s {
            d = s;
        }
        let e = if d >= 0 { d } else { 0 };
        self.st.borrow_mut().x_pos = if e < cols { e } else { cols.wrapping_sub(1) };
        self.update_player_info();
        true
    }

    /// As the x position, but with rows and `SelY`, and clamped to `rows - 1` before 0.
    pub fn set_y_pos(&self, a: i32) -> bool {
        if !self.st.borrow().init {
            return true;
        }
        let Some(h) = self.hdr() else { return true };
        let rows = h.rows;
        let mut v = a.wrapping_mul(rows) / 1000;
        let s = self.st.borrow().sel_y;
        if h.pri != 0 {
            let m = v.wrapping_rem(s.wrapping_mul(2).wrapping_add(1));
            v = v.wrapping_add(s).wrapping_sub(m);
        }
        let hi = rows.wrapping_sub(s);
        let mut d = if v < hi { v } else { hi.wrapping_sub(1) };
        if d < s {
            d = s;
        }
        let e = if d < rows { d } else { rows.wrapping_sub(1) };
        self.st.borrow_mut().y_pos = if e >= 0 { e } else { 0 };
        self.update_player_info();
        true
    }

    /// `cFreshPlayer::SetZPos`: does nothing.
    pub fn set_z_pos(&self, _v: i32) -> bool {
        true
    }

    /// `cFreshPlayer::SetZoom`.
    pub fn set_zoom(&self, v: i32) -> bool {
        if self.st.borrow().init {
            self.st.borrow_mut().zoom = v;
        }
        true
    }

    /// `cFreshPlayer::SetPlayPercent`.
    pub fn set_play_percent(&self, v: i32) -> bool {
        if self.st.borrow().init {
            self.st.borrow_mut().play_percent = v;
        }
        true
    }

    /// `cFreshPlayer::SetManual`.
    pub fn set_manual(&self, b: bool) -> bool {
        if self.st.borrow().init {
            self.st.borrow_mut().manual = b;
        }
        true
    }

    // -- counts ------------------------------------------------------------------

    fn count_cell_players(&self, f: impl Fn(&FreshCellPlayer) -> bool) -> i32 {
        let Some(h) = self.hdr() else { return 0 };
        let mut n = 0;
        for r in 0..h.rows.max(0) {
            for c in 0..h.cols.max(0) {
                if let Some(cp) = self.cp(r, c) {
                    n += i32::from(f(&cp));
                }
            }
        }
        n
    }

    /// `cFreshPlayer::NumCellsBusy`.
    pub fn num_cells_busy(&self) -> i32 {
        self.count_cell_players(super::cell_player::FreshCellPlayer::is_busy)
    }
    /// `cFreshPlayer::NumCellsDying`.
    pub fn num_cells_dying(&self) -> i32 {
        self.count_cell_players(super::cell_player::FreshCellPlayer::is_dying)
    }
    /// `cFreshPlayer::NumCellsPlaying`.
    pub fn num_cells_playing(&self) -> i32 {
        self.count_cell_players(super::cell_player::FreshCellPlayer::is_playing)
    }

    /// `cFreshPlayer::ShowUsage`.
    pub fn show_usage(&self) -> bool {
        if !self.st.borrow().init {
            return true;
        }
        if !self.st.borrow().playing {
            return false;
        }
        self.num_cells_busy();
        self.num_cells_playing();
        true
    }

    /// Sets the selection area's row and column sizes (rows, cols).
    pub fn set_selection_area_max_distances(&self, rows: i32, cols: i32) -> bool {
        self.st.borrow_mut().sel_y = rows;
        self.st.borrow_mut().sel_x = cols;
        true
    }

    /// `cFreshPlayer::GetSelectionAreaMaxDistances`: (rows, cols).
    pub fn get_selection_area_max_distances(&self) -> (i32, i32) {
        (self.st.borrow().sel_y, self.st.borrow().sel_x)
    }

    /// `cFreshPlayer::GetDataDir`.
    pub fn get_data_dir(&self) -> String {
        self.st.borrow().data_dir.clone()
    }

    /// `cFreshPlayer::UpdateListener` (stores, never read).
    pub fn update_listener(&self, a: i32, b: i32) {
        self.st.borrow_mut().listener = (a, b);
    }

    /// Minimum cells playing: `min * pct / 100 + DifX * (x + 1) / (cols - 1 or 1) + DifY * (y + 1) / (rows - 1 or 1)`, capped by the cells/groups count of the area.
    pub fn get_min_cells_playing(&self) -> i32 {
        let Some(h) = self.hdr() else { return 0 };
        let a = self.st.borrow().play_percent.wrapping_mul(h.min_cells) / 100;
        let mut cols1 = h.cols.wrapping_sub(1);
        if cols1 == 0 {
            cols1 = 1;
        }
        let b = self.st.borrow().x_pos.wrapping_add(1).wrapping_mul(h.dif_x).wrapping_div(cols1);
        let mut rows1 = h.rows.wrapping_sub(1);
        if rows1 == 0 {
            rows1 = 1;
        }
        let c = self.st.borrow().y_pos.wrapping_add(1).wrapping_mul(h.dif_y).wrapping_div(rows1);
        let v = b.wrapping_add(a).wrapping_add(c);
        let cap = self.st.borrow().groups_in_area;
        if v > cap { cap } else { v }
    }

    /// `cFreshPlayer::GetMaxCellsPlaying`: `max * pct / 100`.
    pub fn get_max_cells_playing(&self) -> i32 {
        self.hdr().map_or(0, |h| self.st.borrow().play_percent.wrapping_mul(h.max_cells) / 100)
    }

    /// `cFreshPlayer::GetFirstSelectableRow`: `max(y - SelY, 0)`.
    pub fn get_first_selectable_row(&self) -> i32 {
        self.st.borrow().y_pos.wrapping_sub(self.st.borrow().sel_y).max(0)
    }
    /// `cFreshPlayer::GetLastSelectableRow`: `min(y + SelY, rows - 1)`.
    pub fn get_last_selectable_row(&self) -> i32 {
        let v = self.st.borrow().y_pos.wrapping_add(self.st.borrow().sel_y);
        let rows = self.hdr().map_or(0, |h| h.rows);
        if v < rows { v } else { rows.wrapping_sub(1) }
    }
    /// `cFreshPlayer::GetFirstSelectableColumn`: `max(x - SelX, 0)`.
    pub fn get_first_selectable_column(&self) -> i32 {
        self.st.borrow().x_pos.wrapping_sub(self.st.borrow().sel_x).max(0)
    }
    /// `cFreshPlayer::GetLastSelectableColumn`: `min(x + SelX, cols - 1)`.
    pub fn get_last_selectable_column(&self) -> i32 {
        let v = self.st.borrow().x_pos.wrapping_add(self.st.borrow().sel_x);
        let cols = self.hdr().map_or(0, |h| h.cols);
        if v < cols { v } else { cols.wrapping_sub(1) }
    }

    /// Seeds the random generator, resets the beat counters (and the never-read min/max copies), clears the last subtracted/started cells, recounts the area and restarts when playing.
    pub fn reseed(&self, seed: u32) -> bool {
        self.st.borrow_mut().rng.seed(seed);
        self.st.borrow_mut().beat_in_bar = 0;
        self.st.borrow_mut().beat = 1;
        self.st.borrow_mut().beat_base = 0;
        self.st.borrow_mut().min_cells = 0;
        self.st.borrow_mut().max_cells = 4;
        self.st.borrow_mut().last_subtracted = (0, 0);
        self.st.borrow_mut().last_started = (0, 0);
        self.update_player_info();
        if self.st.borrow().playing {
            self.stop();
            self.play();
        }
        true
    }

    // -- divisions -----------------------------------------------------------

    /// `cFreshPlayer::SetDivisionEnabled`: x, z <= 2.
    pub fn set_division_enabled(&self, x: u32, z: u32, b: bool) -> bool {
        if x <= 2 && z <= 2 {
            let mut e = self.st.borrow().division_enabled;
            e[(x * 3 + z) as usize] = b;
            self.st.borrow_mut().division_enabled = e;
            return true;
        }
        false
    }
    /// `cFreshPlayer::SetDivision3DPosition`: x, z <= 2.
    pub fn set_division_3d_position(&self, x: u32, z: u32, px: i32, py: i32, pz: i32) -> bool {
        if x <= 2 && z <= 2 {
            let mut p = self.st.borrow().division_pos;
            p[x as usize][z as usize] = (px, py, pz);
            self.st.borrow_mut().division_pos = p;
            return true;
        }
        false
    }
    /// `cFreshPlayer::SetNumDivisionsX`: <= 2.
    pub fn set_num_divisions_x(&self, n: u32) -> bool {
        if n > 2 {
            return false;
        }
        self.st.borrow_mut().num_divisions_x = n;
        true
    }
    /// `cFreshPlayer::SetNumDivisionsZ`: <= 2.
    pub fn set_num_divisions_z(&self, n: u32) -> bool {
        if n > 2 {
            return false;
        }
        self.st.borrow_mut().num_divisions_z = n;
        true
    }
    /// The division grid: (enabled flags `[x * 3 + z]`, positions `[x][z]`).
    pub fn divisions(&self) -> ([bool; 9], DivisionPositions) {
        (self.st.borrow().division_enabled, self.st.borrow().division_pos)
    }

    // -- the rest of the interface ------------------------------------------------

    /// `cFreshPlayer::SetExternalSoundSystemInterface`.
    pub fn set_external_sound_system_interface(&self, ext: Option<Rc<dyn ExternalSoundSystem>>) {
        let same = match (&*self.ext.borrow(), &ext) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *self.ext.borrow_mut(), ext);
            drop(old);
        }
    }

    /// `cFreshPlayer::LoadScore(StringInterface` const&, unsigned): Init(path).
    pub fn load_score(&self, name: &str, _index: u32) -> bool {
        self.init_path(name)
    }

    /// `cFreshPlayer::GetScore`.
    pub fn get_score(&self, _index: u32) -> Option<Rc<FreshScore>> {
        self.score_rc()
    }
    /// `cFreshPlayer::IsPlaying`.
    pub fn is_playing(&self) -> bool {
        self.st.borrow().playing
    }
    pub fn get_y_pos(&self) -> i32 {
        self.st.borrow().y_pos
    }
    pub fn get_x_pos(&self) -> i32 {
        self.st.borrow().x_pos
    }
    pub fn get_z_pos(&self) -> i32 {
        self.st.borrow().z_pos
    }
    pub fn get_zoom(&self) -> i32 {
        self.st.borrow().zoom
    }
    /// `cFreshPlayer::GetCellPlayer(row`, col, unused): slot `row * 64 + col`.
    pub fn get_cell_player(&self, row: u32, col: u32, _u: u32) -> Option<Rc<FreshCellPlayer>> {
        let i = score::grid_index(i64::from(row), i64::from(col))?;
        self.cell_players.borrow()[i].clone()
    }
    pub fn set_head_relative(&self, b: bool) -> bool {
        self.st.borrow_mut().head_relative = b;
        true
    }
    pub fn set_min_max_distance(&self, min: u32, max: u32) -> bool {
        self.st.borrow_mut().min_distance = min;
        self.st.borrow_mut().max_distance = max;
        true
    }
    pub fn set_key(&self, key: &ResourceKey) {
        self.st.borrow_mut().key = *key;
    }
    pub fn get_key(&self) -> ResourceKey {
        self.st.borrow().key
    }
    pub fn set_stress_level(&self, v: i32) {
        self.st.borrow_mut().stress_level = v;
    }
    pub fn set_pause(&self, b: bool) {
        self.st.borrow_mut().paused = b;
    }

    // -- diagnostics ---------------------------------------------------------------

    /// (beat in bar, beat, base).
    pub fn beat_state(&self) -> (i32, i32, i32) {
        (self.st.borrow().beat_in_bar, self.st.borrow().beat, self.st.borrow().beat_base)
    }
    /// (cells in area, cells/groups in area).
    pub fn area_counts(&self) -> (i32, i32) {
        (self.st.borrow().cells_in_area, self.st.borrow().groups_in_area)
    }
    pub fn is_fading(&self) -> bool {
        self.st.borrow().fading
    }
    pub fn tempo(&self) -> i32 {
        self.st.borrow().tempo
    }
    /// The last started cell.
    pub fn last_started(&self) -> (i32, i32) {
        self.st.borrow().last_started
    }
    pub fn is_init(&self) -> bool {
        self.st.borrow().init
    }
}

impl Object for FreshPlayer {
    // Only the player interface is exposed for querying.
    framework::interfaces! { FreshPlayer {
        dyn FreshPlayerInterface,
    } }
}

impl SndUpdateTarget for FreshPlayer {
    fn update(&self, dt: i32) -> bool {
        FreshPlayer::update(self, dt);
        true
    }
}

impl FreshPlayerInterface for FreshPlayer {
    fn init(&self) -> bool {
        FreshPlayer::init(self)
    }
    fn init_key(&self, key: &ResourceKey) -> bool {
        FreshPlayer::init_key(self, key)
    }
    fn load_score(&self, name: &str, index: u32) -> bool {
        FreshPlayer::load_score(self, name, index)
    }
    fn get_score(&self, index: u32) -> Option<Rc<FreshScore>> {
        FreshPlayer::get_score(self, index)
    }
    fn shutdown(&self) -> bool {
        FreshPlayer::shutdown(self)
    }
    fn play(&self) -> bool {
        FreshPlayer::play(self)
    }
    fn is_playing(&self) -> bool {
        FreshPlayer::is_playing(self)
    }
    fn stop(&self) -> bool {
        FreshPlayer::stop(self)
    }
    fn set_volume(&self, v: i32) -> bool {
        FreshPlayer::set_volume(self, v)
    }
    fn fade_volume(&self, ms: i32, target: i32, stop: bool) -> bool {
        FreshPlayer::fade_volume(self, ms, target, stop)
    }
    fn set_y_pos(&self, v: i32) -> bool {
        FreshPlayer::set_y_pos(self, v)
    }
    fn set_x_pos(&self, v: i32) -> bool {
        FreshPlayer::set_x_pos(self, v)
    }
    fn set_zoom(&self, v: i32) -> bool {
        FreshPlayer::set_zoom(self, v)
    }
    fn set_play_percent(&self, v: i32) -> bool {
        FreshPlayer::set_play_percent(self, v)
    }
    fn set_tempo(&self, v: i32) -> bool {
        FreshPlayer::set_tempo(self, v)
    }
    fn get_y_pos(&self) -> i32 {
        FreshPlayer::get_y_pos(self)
    }
    fn get_x_pos(&self) -> i32 {
        FreshPlayer::get_x_pos(self)
    }
    fn get_zoom(&self) -> i32 {
        FreshPlayer::get_zoom(self)
    }
    fn set_manual(&self, b: bool) -> bool {
        FreshPlayer::set_manual(self, b)
    }
    fn get_first_selectable_row(&self) -> i32 {
        FreshPlayer::get_first_selectable_row(self)
    }
    fn get_last_selectable_row(&self) -> i32 {
        FreshPlayer::get_last_selectable_row(self)
    }
    fn get_first_selectable_column(&self) -> i32 {
        FreshPlayer::get_first_selectable_column(self)
    }
    fn get_last_selectable_column(&self) -> i32 {
        FreshPlayer::get_last_selectable_column(self)
    }
    fn get_cell_player(&self, row: u32, col: u32, u: u32) -> Option<Rc<FreshCellPlayer>> {
        FreshPlayer::get_cell_player(self, row, col, u)
    }
    fn reseed(&self, seed: u32) -> bool {
        FreshPlayer::reseed(self, seed)
    }
    fn set_head_relative(&self, b: bool) -> bool {
        FreshPlayer::set_head_relative(self, b)
    }
    fn set_min_max_distance(&self, min: u32, max: u32) -> bool {
        FreshPlayer::set_min_max_distance(self, min, max)
    }
    fn set_num_divisions_x(&self, n: u32) -> bool {
        FreshPlayer::set_num_divisions_x(self, n)
    }
    fn set_num_divisions_z(&self, n: u32) -> bool {
        FreshPlayer::set_num_divisions_z(self, n)
    }
    fn set_division_enabled(&self, x: u32, z: u32, enabled: bool) -> bool {
        FreshPlayer::set_division_enabled(self, x, z, enabled)
    }
    fn set_division_3d_position(&self, x: u32, z: u32, px: i32, py: i32, pz: i32) -> bool {
        FreshPlayer::set_division_3d_position(self, x, z, px, py, pz)
    }
    fn set_key(&self, key: &ResourceKey) {
        FreshPlayer::set_key(self, key);
    }
    fn get_key(&self) -> ResourceKey {
        FreshPlayer::get_key(self)
    }
    fn set_external_sound_system_interface(&self, ext: Option<Rc<dyn ExternalSoundSystem>>) {
        FreshPlayer::set_external_sound_system_interface(self, ext);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FreshPlayerState>();
    }

    #[test]
    fn default_state_matches_construction() {
        let st = FreshPlayerState::new();
        assert!(!st.init && !st.playing && !st.manual && st.timer.is_none());
        assert_eq!(st.volume, 1024);
        assert_eq!((st.x_pos, st.y_pos, st.z_pos, st.zoom), (1, 1, 1, 1));
        assert_eq!((st.cells_in_area, st.beat), (15, 1));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let p = FreshPlayer::new();
        assert!(!p.is_playing());
        // Without an initialised score the position setters are no-ops, so the
        // defaults stay untouched.
        assert!(p.set_x_pos(3));
        assert!(p.set_y_pos(4));
        assert_eq!((FreshPlayerInterface::get_x_pos(&*p), FreshPlayerInterface::get_y_pos(&*p)), (1, 1));
        let key = ResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
        p.set_key(&key);
        assert_eq!(p.get_key(), key);
        p.set_head_relative(false);
        p.set_min_max_distance(5, 6);
    }
}
