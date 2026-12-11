//! Several scores ("dimensions") played together. `load_score(name, index)` creates a fresh player and loads the score into it. Enabled scores contribute the cell players of their selection areas to one map, and the dimension's `update` starts one of them at a time, chosen with probability proportional to the cells' probability values. the game does not use this type, since nothing in the game creates it; it is kept for completeness.
//! Behaviour notes: map index 0 is never mapped (`update_cell_player_map` skips key 0). The volume starts at 0, and `load_score` pushes it, along with the position (also 0), into the new player. `fade_volume` only records flags. `set_tempo` returns false. The cell player picked may already be busy, in which case its `start` fails, but it is still appended to the active list. `reseed` seeds the dimension's random generator once per loaded score, and not at all without one.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use framework::random::Random;
use persist::ResourceKey;

use crate::clock::Timer;
use crate::com::{self, Object};
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::SndUpdateTarget;

use super::IID_IFRESHDIMENSIONPLAYER;
use super::cell_player::{ExternalSoundSystem, FreshCellPlayer};
use super::player::{FreshPlayer, FreshPlayerInterface};
use super::score::{FreshCell, FreshScore};

type DivisionPositions = [[(i32, i32, i32); 3]; 3];

/// Plain-data state of [`FreshDimensionPlayer`]: the scalar, flag, timer and position fields that are not shared handles.
struct FreshDimensionPlayerState {
    /// Defaults are (2, 2).
    num_divisions_x: u32,
    num_divisions_z: u32,
    /// Defaults to true.
    head_relative: bool,
    /// Enabled flags, indexed `x * 3 + z`, for the four sides, the same as in the fresh player.
    division_enabled: [bool; 9],
    division_pos: DivisionPositions,
    /// Defaults are 100 and 1000.
    min_distance: u32,
    max_distance: u32,
    last_division: (u32, u32),
    /// A timer, constructed empty and started by Play.
    timer: Timer,
    /// Start time, and the time of the last pick (the latter reset to 0 after each pick,
    /// with the timer restarted).
    start_time: u32,
    last_pick: u32,
    /// Cell players mapped; sum of their cells' probabilities; enabled scores.
    map_count: u32,
    prob_sum: u32,
    enabled_scores: i32,
    /// Random number generator, constructed with -1.
    rng: Random,
    playing: bool,
    manual: bool,
    /// Volume starts at 0; position and zoom also start at 0.
    volume: i32,
    x_pos: i32,
    y_pos: i32,
    z_pos: i32,
    zoom: i32,
    /// Starts at 0.
    play_percent: i32,
    /// Pause flag, fade requested flag, and fade stop flag (never read).
    paused: bool,
    fade_requested: bool,
    fade_stop: bool,
    key: ResourceKey,
    /// A map from an integer key to a flag.
    enabled: BTreeMap<u32, bool>,
}

impl FreshDimensionPlayerState {
    fn new() -> Self {
        let min_distance = 100u32;
        let (num_divisions_x, num_divisions_z) = (2u32, 2u32);
        let dist = min_distance.cast_signed();
        let mut division_pos: DivisionPositions = [[(0, 0, 0); 3]; 3];
        for x in 0..=num_divisions_x.min(2) {
            for z in 0..=num_divisions_z.min(2) {
                division_pos[x as usize][z as usize] =
                    (dist.wrapping_mul(x.cast_signed() - 1), 0, dist.wrapping_mul(1 - z.cast_signed()));
            }
        }
        Self {
            num_divisions_x,
            num_divisions_z,
            head_relative: true,
            division_enabled: [false, true, false, true, false, true, false, true, false],
            division_pos,
            min_distance,
            max_distance: 1000,
            last_division: (0, 0),
            timer: Timer::new(),
            start_time: 0,
            last_pick: 0,
            map_count: 0,
            prob_sum: 0,
            enabled_scores: 0,
            rng: Random::new(u32::MAX),
            playing: false,
            manual: false,
            volume: 0,
            x_pos: 0,
            y_pos: 0,
            z_pos: 0,
            zoom: 0,
            play_percent: 0,
            paused: false,
            fade_requested: false,
            fade_stop: false,
            key: ResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
            enabled: BTreeMap::new(),
        }
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<FreshDimensionPlayerState>;
};

pub struct FreshDimensionPlayer {
    /// Plain-data state (scalars, flags, timers, positions).
    st: RefCell<FreshDimensionPlayerState>,
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): Play and Stop,
    /// cIFreshPlayer methods the game calls through `&dyn`, register the
    /// player with the sound system.
    me: Weak<FreshDimensionPlayer>,
    /// The sound system, set up at Init.
    snd_sys: RefCell<Option<Rc<SndSys>>>,
    /// A map from an integer key to a reference-counted fresh player.
    players: RefCell<BTreeMap<u32, Rc<dyn FreshPlayerInterface>>>,
    /// A map from an integer key to a reference-counted fresh score.
    scores: RefCell<BTreeMap<u32, Option<Rc<FreshScore>>>>,
    /// A map from an integer key to a cell player (keys 0..n in map order).
    cell_player_map: RefCell<BTreeMap<u32, Rc<FreshCellPlayer>>>,
    /// A map from an integer key to a cell.
    cell_map: RefCell<BTreeMap<u32, Rc<FreshCell>>>,
    /// A list of the cell players started.
    active: RefCell<Vec<Rc<FreshCellPlayer>>>,
}

impl FreshDimensionPlayer {
    /// Creates a new dimension player, returned as a shared handle.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| FreshDimensionPlayer {
            me: me.clone(),
            snd_sys: RefCell::new(None),
            players: RefCell::new(BTreeMap::new()),
            scores: RefCell::new(BTreeMap::new()),
            st: RefCell::new(FreshDimensionPlayerState::new()),
            cell_player_map: RefCell::new(BTreeMap::new()),
            cell_map: RefCell::new(BTreeMap::new()),
            active: RefCell::new(Vec::new()),
        })
    }

    pub fn me(&self) -> Rc<FreshDimensionPlayer> {
        self.me.upgrade().expect("FreshDimensionPlayer alive")
    }

    fn as_target(&self) -> Option<Rc<dyn SndUpdateTarget>> {
        self.me.upgrade().map(|p| p as Rc<dyn SndUpdateTarget>)
    }

    fn test_mode(&self) -> bool {
        self.snd_sys.borrow().as_ref().is_some_and(|s| s.get_test_mode())
    }

    /// `AsIFreshPlayer` (f18): the cIFreshPlayer base (this + 8).
    pub fn as_ifresh_player(&self) -> Option<Rc<dyn FreshPlayerInterface>> {
        self.me.upgrade().map(|d| d as Rc<dyn FreshPlayerInterface>)
    }

    /// Takes the global sound system; returns true when one is present.
    pub fn init(&self) -> bool {
        let sys = com::snd_sys();
        *self.snd_sys.borrow_mut() = sys;
        self.snd_sys.borrow().is_some()
    }

    /// Registers with the sound system at a 250 ms interval and restarts the timer. The sound system pointer is not checked here.
    pub fn play(&self) -> bool {
        if self.st.borrow().playing {
            return true;
        }
        let sys = self.snd_sys.borrow().clone();
        if let (Some(sys), Some(t)) = (sys, self.as_target()) {
            sys.register_target(t, 250);
        }
        {
            let mut st = self.st.borrow_mut();
            st.timer.restart();
            let now = st.timer.elapsed_ms();
            st.start_time = now;
            st.last_pick = now;
            st.playing = true;
        }
        true
    }

    pub fn stop(&self) -> bool {
        if !self.st.borrow().playing {
            return true;
        }
        let sys = self.snd_sys.borrow().clone();
        if let (Some(sys), Some(t)) = (sys, self.as_target()) {
            sys.unregister_target(&t);
        }
        self.st.borrow_mut().playing = false;
        true
    }

    /// `FadeVolume`: only records the request.
    pub fn fade_volume(&self, _ms: i32, _target: i32, stop: bool) -> bool {
        self.st.borrow_mut().fade_requested = true;
        self.st.borrow_mut().fade_stop = stop;
        true
    }

    /// Stores the volume and applies it to the active cell players.
    pub fn set_volume(&self, v: i32) -> bool {
        self.st.borrow_mut().volume = v;
        let active = self.active.borrow().clone();
        for cp in active {
            let volume = self.st.borrow().volume;
            cp.set_vol(volume);
        }
        true
    }

    /// Creates a fresh player and loads the named score into it as its first score. The player is stored under `index` in a disabled state, then receives the dimension's current volume, position and zoom.
    pub fn load_score(&self, name: &str, index: u32) -> bool {
        // A player exists only when its class is registered.
        if !com::has_class(ids::CLSID_FRESHPLAYER) {
            return false;
        }
        let p: Rc<dyn FreshPlayerInterface> = FreshPlayer::new();
        if !p.load_score(name, 0) {
            return false;
        }
        self.players.borrow_mut().insert(index, p.clone());
        let s = p.get_score(0);
        self.scores.borrow_mut().insert(index, s);
        self.set_score_enabled(index, false);
        let volume = self.st.borrow().volume;
        p.set_volume(volume);
        let x_pos = self.st.borrow().x_pos;
        p.set_x_pos(x_pos);
        let y_pos = self.st.borrow().y_pos;
        p.set_y_pos(y_pos);
        let zoom = self.st.borrow().zoom;
        p.set_zoom(zoom);
        true
    }

    /// GetScore(index).
    pub fn get_score(&self, index: u32) -> Option<Rc<FreshScore>> {
        self.scores.borrow().get(&index).cloned().flatten()
    }

    /// Enables or disables the score at `index`. Disabling stops every cell player in that score's selection area.
    pub fn set_score_enabled(&self, index: u32, b: bool) -> bool {
        self.st.borrow_mut().enabled.insert(index, b);
        if !b {
            let p = self.players.borrow().get(&index).cloned();
            if let Some(p) = p {
                let _ = p.get_score(0);
                let r0 = p.get_first_selectable_row();
                let r1 = p.get_last_selectable_row();
                let c0 = p.get_first_selectable_column();
                let c1 = p.get_last_selectable_column();
                let mut r = r0;
                while r <= r1 {
                    let mut c = c0;
                    while c <= c1 {
                        if let Some(cp) = p.get_cell_player(r.cast_unsigned(), c.cast_unsigned(), 0) {
                            cp.stop();
                        }
                        c += 1;
                    }
                    r += 1;
                }
            }
        }
        self.update_cell_player_map();
        true
    }

    /// Reseeds every player. The dimension's own random generator is seeded within the same loop.
    pub fn reseed(&self, seed: u32) -> bool {
        let players: Vec<_> = self.players.borrow().values().cloned().collect();
        for p in players {
            p.reseed(seed);
            self.st.borrow_mut().rng.seed(seed);
        }
        self.update_cell_player_map();
        true
    }

    /// Sets the x position on every player, then updates the cell player map.
    pub fn set_x_pos(&self, v: i32) -> bool {
        self.st.borrow_mut().x_pos = v;
        let players: Vec<_> = self.players.borrow().values().cloned().collect();
        for p in players {
            p.set_x_pos(v);
        }
        self.update_cell_player_map();
        true
    }

    /// `SetYPos`.
    pub fn set_y_pos(&self, v: i32) -> bool {
        self.st.borrow_mut().y_pos = v;
        let players: Vec<_> = self.players.borrow().values().cloned().collect();
        for p in players {
            p.set_y_pos(v);
        }
        self.update_cell_player_map();
        true
    }

    /// `SetZoom`.
    pub fn set_zoom(&self, v: i32) -> bool {
        self.st.borrow_mut().zoom = v;
        let players: Vec<_> = self.players.borrow().values().cloned().collect();
        for p in players {
            p.set_zoom(v);
        }
        self.update_cell_player_map();
        true
    }

    /// Rebuilds the cell player and cell maps from the selection areas of enabled scores, summing the cells' probabilities. Map key 0 is skipped. Not run in test mode.
    pub fn update_cell_player_map(&self) -> bool {
        if self.test_mode() {
            return true;
        }
        self.cell_player_map.borrow_mut().clear();
        self.st.borrow_mut().map_count = 0;
        self.st.borrow_mut().prob_sum = 0;
        self.st.borrow_mut().enabled_scores = 0;
        let players: Vec<(u32, Rc<dyn FreshPlayerInterface>)> =
            self.players.borrow().iter().map(|(k, p)| (*k, p.clone())).collect();
        for (k, p) in players {
            if k == 0 {
                continue;
            }
            if !self.st.borrow().enabled.get(&k).copied().unwrap_or(false) {
                continue;
            }
            self.st.borrow_mut().enabled_scores += 1;
            let _ = p.get_score(0);
            let r0 = p.get_first_selectable_row();
            let r1 = p.get_last_selectable_row();
            let c0 = p.get_first_selectable_column();
            let c1 = p.get_last_selectable_column();
            let mut r = r0;
            while r <= r1 {
                let mut c = c0;
                while c <= c1 {
                    if let Some(cp) = p.get_cell_player(r.cast_unsigned(), c.cast_unsigned(), 0) {
                        let n = self.st.borrow().map_count;
                        self.cell_player_map.borrow_mut().insert(n, cp.clone());
                        if let Some(cell) = cp.get_cell() {
                            self.cell_map.borrow_mut().insert(n, cell.clone());
                            {
                                let v = self.st.borrow().prob_sum.wrapping_add(cell.get_probability().cast_unsigned());
                                self.st.borrow_mut().prob_sum = v;
                            };
                        }
                        self.st.borrow_mut().map_count = n.wrapping_add(1);
                    }
                    c += 1;
                }
                r += 1;
            }
        }
        true
    }

    /// Drops the first active cell player that has stopped playing. When the volume is not 0, and at most every `max(7 - enabled, 2)` seconds while fewer than 3 are active, it picks a mapped cell player weighted by probability sum and starts it. Then it updates the active cell players.
    pub fn update(&self, _dt: i32) {
        if self.test_mode() {
            return;
        }
        let first_stopped = self.active.borrow().iter().position(|cp| !cp.is_playing());
        if let Some(i) = first_stopped {
            let old = self.active.borrow_mut().remove(i);
            drop(old);
        }
        if self.st.borrow().volume != 0 {
            let n = 7 - self.st.borrow().enabled_scores;
            let secs = if n > 1 { n } else { 2 };
            let elapsed = self.st.borrow().timer.elapsed_ms();
            if elapsed.wrapping_sub(self.st.borrow().last_pick) > (secs.wrapping_mul(1000)).cast_unsigned() {
                if self.active.borrow().len() <= 3 {
                    let r = {
                        let mut st = self.st.borrow_mut();
                        let sum = st.prob_sum;
                        st.rng.random_uint32_uniform(sum)
                    };
                    let map: Vec<Rc<FreshCellPlayer>> = self.cell_player_map.borrow().values().cloned().collect();
                    let mut acc: u32 = 0;
                    for cp in map {
                        let Some(cell) = cp.get_cell() else { continue };
                        acc = acc.wrapping_add(cell.get_probability().cast_unsigned());
                        if acc >= r {
                            self.active.borrow_mut().push(cp.clone());
                            let volume = self.st.borrow().volume;
                            cp.set_vol(volume);
                            self.calculate_cellplayer_3d_position(&cp);
                            cp.start();
                            break;
                        }
                    }
                }
                self.st.borrow_mut().timer.restart();
                self.st.borrow_mut().last_pick = 0;
            }
        }
        let active = self.active.borrow().clone();
        for cp in active {
            cp.update();
        }
    }

    /// Calculates a cell player's 3D position the same way as the single-score player, using the dimension's division grid and random generator.
    pub fn calculate_cellplayer_3d_position(&self, cp: &FreshCellPlayer) -> bool {
        let nx = self.st.borrow().num_divisions_x;
        if nx == u32::MAX {
            return false;
        }
        let enabled = self.st.borrow().division_enabled;
        let en = |x: u32, z: u32| enabled.get(x as usize * 3 + z as usize).copied().unwrap_or(false);
        let nz = self.st.borrow().num_divisions_z;
        let mut count: u32 = 0;
        for x in 0..nx.wrapping_add(1) {
            if nz != u32::MAX {
                for z in 0..nz.wrapping_add(1) {
                    count = count.wrapping_add(u32::from(en(x, z)));
                }
            }
        }
        if count == 0 {
            return false;
        }
        let (mut lx, mut lz) = self.st.borrow().last_division;
        let mut r = self.st.borrow_mut().rng.random_uint32_uniform(count.wrapping_mul(1000));
        'found: for x in 0..nx.wrapping_add(1) {
            if nz == u32::MAX {
                continue;
            }
            for z in 0..nz.wrapping_add(1) {
                let (px, pz) = self.st.borrow().last_division;
                if en(x, z) && (x != px || z != pz) {
                    if r < 1000 {
                        lx = x;
                        lz = z;
                        break 'found;
                    }
                    r -= 1000;
                }
            }
        }
        self.st.borrow_mut().last_division = (lx, lz);
        let head_relative = self.st.borrow().head_relative;
        cp.set_head_relative(head_relative);
        let min_distance = self.st.borrow().min_distance;
        let max_distance = self.st.borrow().max_distance;
        cp.set_min_max_distance(min_distance, max_distance);
        let p = self
            .st
            .borrow()
            .division_pos
            .get(lx as usize)
            .and_then(|r| r.get(lz as usize))
            .copied()
            .unwrap_or((0, 0, 0));
        cp.set_3d_position(p.0, p.1, p.2);
        true
    }

    pub fn set_division_enabled(&self, x: u32, z: u32, b: bool) -> bool {
        if x <= 2 && z <= 2 {
            let mut e = self.st.borrow().division_enabled;
            e[(x * 3 + z) as usize] = b;
            self.st.borrow_mut().division_enabled = e;
            return true;
        }
        false
    }
    pub fn set_division_3d_position(&self, x: u32, z: u32, px: i32, py: i32, pz: i32) -> bool {
        if x <= 2 && z <= 2 {
            let mut p = self.st.borrow().division_pos;
            p[x as usize][z as usize] = (px, py, pz);
            self.st.borrow_mut().division_pos = p;
            return true;
        }
        false
    }
    pub fn set_num_divisions_x(&self, n: u32) -> bool {
        if n > 2 {
            return false;
        }
        self.st.borrow_mut().num_divisions_x = n;
        true
    }
    pub fn set_num_divisions_z(&self, n: u32) -> bool {
        if n > 2 {
            return false;
        }
        self.st.borrow_mut().num_divisions_z = n;
        true
    }
    /// Init(key): returns false.
    pub fn init_key(&self, _key: &ResourceKey) -> bool {
        false
    }
    pub fn shutdown(&self) -> bool {
        true
    }
    pub fn is_playing(&self) -> bool {
        self.st.borrow().playing
    }
    /// `SetPlayPercent`: stores (never read) and remaps.
    pub fn set_play_percent(&self, v: i32) -> bool {
        self.st.borrow_mut().play_percent = v;
        self.update_cell_player_map();
        true
    }
    /// `SetTempo`: returns false.
    pub fn set_tempo(&self, _v: i32) -> bool {
        false
    }
    pub fn set_manual(&self, b: bool) -> bool {
        self.st.borrow_mut().manual = b;
        true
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
    pub fn set_z_pos(&self, v: i32) -> bool {
        self.st.borrow_mut().z_pos = v;
        true
    }
    pub fn get_x_pos(&self) -> i32 {
        self.st.borrow().x_pos
    }
    pub fn get_y_pos(&self) -> i32 {
        self.st.borrow().y_pos
    }
    pub fn get_z_pos(&self) -> i32 {
        self.st.borrow().z_pos
    }
    pub fn get_zoom(&self) -> i32 {
        self.st.borrow().zoom
    }
    pub fn set_key(&self, key: &ResourceKey) {
        self.st.borrow_mut().key = *key;
    }
    pub fn get_key(&self) -> ResourceKey {
        self.st.borrow().key
    }
    /// `SetPause`: stores (never read).
    pub fn set_pause(&self, b: bool) {
        self.st.borrow_mut().paused = b;
    }
    /// Mapped cell players, probability sum, enabled scores (diagnostics).
    pub fn map_state(&self) -> (u32, u32, i32) {
        (self.st.borrow().map_count, self.st.borrow().prob_sum, self.st.borrow().enabled_scores)
    }
    /// Active (started) cell players (diagnostics).
    pub fn active_count(&self) -> usize {
        self.active.borrow().len()
    }
}

crate::concrete_face!(FreshDimensionPlayer = IID_IFRESHDIMENSIONPLAYER);

impl Object for FreshDimensionPlayer {
    // Interface query: the generic id `1` and the dimension player interface return this object. The player interface returns the base player.
    framework::interfaces! { FreshDimensionPlayer {
        dyn Object,
        id IID_IFRESHDIMENSIONPLAYER => |s| s.clone() as framework::DynObj,
        dyn FreshPlayerInterface,
    } }
}

impl SndUpdateTarget for FreshDimensionPlayer {
    fn update(&self, dt: i32) -> bool {
        FreshDimensionPlayer::update(self, dt);
        true
    }
}

/// The cIFreshPlayer base of cFreshDimensionPlayer (thunks into the
/// methods above; the selectable area and cell player getters return 0).
impl FreshPlayerInterface for FreshDimensionPlayer {
    fn init(&self) -> bool {
        FreshDimensionPlayer::init(self)
    }
    fn init_key(&self, key: &ResourceKey) -> bool {
        FreshDimensionPlayer::init_key(self, key)
    }
    fn load_score(&self, name: &str, index: u32) -> bool {
        FreshDimensionPlayer::load_score(self, name, index)
    }
    fn get_score(&self, index: u32) -> Option<Rc<FreshScore>> {
        FreshDimensionPlayer::get_score(self, index)
    }
    fn shutdown(&self) -> bool {
        FreshDimensionPlayer::shutdown(self)
    }
    fn play(&self) -> bool {
        FreshDimensionPlayer::play(self)
    }
    fn is_playing(&self) -> bool {
        FreshDimensionPlayer::is_playing(self)
    }
    fn stop(&self) -> bool {
        FreshDimensionPlayer::stop(self)
    }
    fn set_volume(&self, v: i32) -> bool {
        FreshDimensionPlayer::set_volume(self, v)
    }
    fn fade_volume(&self, ms: i32, target: i32, stop: bool) -> bool {
        FreshDimensionPlayer::fade_volume(self, ms, target, stop)
    }
    fn set_y_pos(&self, v: i32) -> bool {
        FreshDimensionPlayer::set_y_pos(self, v)
    }
    fn set_x_pos(&self, v: i32) -> bool {
        FreshDimensionPlayer::set_x_pos(self, v)
    }
    fn set_zoom(&self, v: i32) -> bool {
        FreshDimensionPlayer::set_zoom(self, v)
    }
    fn set_play_percent(&self, v: i32) -> bool {
        FreshDimensionPlayer::set_play_percent(self, v)
    }
    fn set_tempo(&self, v: i32) -> bool {
        FreshDimensionPlayer::set_tempo(self, v)
    }
    fn get_y_pos(&self) -> i32 {
        FreshDimensionPlayer::get_y_pos(self)
    }
    fn get_x_pos(&self) -> i32 {
        FreshDimensionPlayer::get_x_pos(self)
    }
    fn get_zoom(&self) -> i32 {
        FreshDimensionPlayer::get_zoom(self)
    }
    fn set_manual(&self, b: bool) -> bool {
        FreshDimensionPlayer::set_manual(self, b)
    }
    fn get_first_selectable_row(&self) -> i32 {
        0
    }
    fn get_last_selectable_row(&self) -> i32 {
        0
    }
    fn get_first_selectable_column(&self) -> i32 {
        0
    }
    fn get_last_selectable_column(&self) -> i32 {
        0
    }
    fn get_cell_player(&self, _row: u32, _col: u32, _u: u32) -> Option<Rc<FreshCellPlayer>> {
        None
    }
    fn reseed(&self, seed: u32) -> bool {
        FreshDimensionPlayer::reseed(self, seed)
    }
    fn set_head_relative(&self, b: bool) -> bool {
        FreshDimensionPlayer::set_head_relative(self, b)
    }
    fn set_min_max_distance(&self, min: u32, max: u32) -> bool {
        FreshDimensionPlayer::set_min_max_distance(self, min, max)
    }
    fn set_num_divisions_x(&self, n: u32) -> bool {
        FreshDimensionPlayer::set_num_divisions_x(self, n)
    }
    fn set_num_divisions_z(&self, n: u32) -> bool {
        FreshDimensionPlayer::set_num_divisions_z(self, n)
    }
    fn set_division_enabled(&self, x: u32, z: u32, enabled: bool) -> bool {
        FreshDimensionPlayer::set_division_enabled(self, x, z, enabled)
    }
    fn set_division_3d_position(&self, x: u32, z: u32, px: i32, py: i32, pz: i32) -> bool {
        FreshDimensionPlayer::set_division_3d_position(self, x, z, px, py, pz)
    }
    fn set_key(&self, key: &ResourceKey) {
        FreshDimensionPlayer::set_key(self, key);
    }
    fn get_key(&self) -> ResourceKey {
        FreshDimensionPlayer::get_key(self)
    }
    /// `SetExternalSoundSystemInterface`: does nothing.
    fn set_external_sound_system_interface(&self, _ext: Option<Rc<dyn ExternalSoundSystem>>) {}
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FreshDimensionPlayerState>();
    }

    #[test]
    fn default_state_matches_construction() {
        let st = FreshDimensionPlayerState::new();
        assert_eq!((st.num_divisions_x, st.num_divisions_z), (2, 2));
        assert!(st.head_relative && !st.playing);
        assert_eq!((st.min_distance, st.max_distance), (100, 1000));
        assert_eq!(st.division_pos[0][0], (-100, 0, 100));
        assert_eq!(st.division_pos[2][2], (100, 0, -100));
        assert_eq!(st.volume, 0);
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let d = FreshDimensionPlayer::new();
        assert!(d.set_volume(5));
        assert!(d.set_z_pos(9));
        assert_eq!(d.get_z_pos(), 9);
        assert!(d.set_min_max_distance(1, 2));
        assert!(d.set_division_enabled(0, 0, true));
        assert!(!d.set_division_enabled(3, 0, true));
        assert!(!d.set_num_divisions_x(3));
        assert!(d.set_x_pos(4));
        assert_eq!(d.get_x_pos(), 4);
        assert_eq!(d.map_state(), (0, 0, 0));
        assert!(d.play() && d.is_playing());
        assert!(d.stop() && !d.is_playing());
        let key = ResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
        d.set_key(&key);
        assert_eq!(d.get_key(), key);
    }
}
