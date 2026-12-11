//! Plays one cell of a score through the sound manager (or through an external sound system when one is set).
//! State: 0 idle, 2 playing, 3 stopping (fading out). `IsPlaying` is state 2, `IsBusy` is state != 0.
//! Quirks reproduced deliberately:
//! Start plays at the volume computed by the previous Start/SetVol (the stored volume is only recomputed after play), then sets the new volume.
//! With a fade-in time the fade uses the cell's fade-out time as its duration (`FadeVolume(0, vol, cell->fadeOutTime, 1)`).
//! The random volume and pitch take the random value as a signed int: the pitch index is `(int)r % (high + 1 - low) + low`, so it spans `[2 * low - high, high]`, and negative indices divide by `afFreqMult`.
//! The cell's master volume factors: `cell vol * base * player vol / 2^20 * score vol * SetVol value / 2^20`. The player's volume setter passes its own volume to `set_vol`, so the player volume counts twice.
//! A looped cell that was marked dying is killed (sound released, not stopped) on the next Update whose decremented loop counter is not 0.
//! Kill only releases the sound: the sound object keeps whatever state it had (the sound system may still hold it as an update target).
//! When Update sees a non-looped sound that stopped playing, it calls Stop (which may start a fade-out and enter state 3) and then forces state 0 while keeping the sound pointer. The next Start replaces that pointer and releases the previous sound so voices and PCM do not accumulate.
//! The Mac renderer stores `SetFrequency` without effect and its PCM sounds report `IsPlaying` forever once played; nothing here compensates.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::com::{self, Object};
use crate::interfaces::SndInterface;
use crate::rzutil;

use super::player::FreshPlayer;
use super::scan;
use super::score::FreshCell;
use super::tables;
use super::{IID_IFRESHCELLPLAYER, stats};
use framework::cast::*;

/// cIExternalSoundSystem: an alternative renderer a cFreshCellPlayer can use
/// instead of the sound manager (`SetExternalSoundSystemInterface`). Slot
/// order of its vtable (f18..f48). Nothing in the game implements or installs one,
/// so this is only the hook. `cell_id` is what the original passes: the low
/// 32 bits of the cFreshCell pointer ([`cell_id`]).
pub trait ExternalSoundSystem {
    /// f18 (file name, sound id, cell, head relative, looped, fade-in ms).
    fn start_sound(
        &self,
        filename: &[u8],
        sound_id: u32,
        cell_id: u32,
        head_relative: bool,
        looped: bool,
        fade_in: f32,
    ) -> bool;
    /// f20 (cell, fade-out ms)
    fn stop_sound(&self, cell_id: u32, fade_out: f32);
    /// f28
    fn set_position(&self, cell_id: u32, x: f32, y: f32, z: f32);
    /// f30 (volume / 1024)
    fn set_volume(&self, cell_id: u32, volume: f32);
    /// f38 (frequency factor)
    fn set_pitch(&self, cell_id: u32, pitch: f32);
    /// f40
    fn set_min_max_distance(&self, cell_id: u32, min: f32, max: f32);
    /// f48: true while the cell's sound is still playing.
    fn is_playing(&self, cell_id: u32) -> bool;
}

/// The "cell id" the original passes to cIExternalSoundSystem: the cell
/// pointer truncated to 32 bits.
pub fn cell_id(cell: &Rc<FreshCell>) -> u32 {
    (Rc::as_ptr(cell) as usize).trunc::<u32>()
}

/// True when the name has 8 consecutive characters from "0123456789abcdefABCDEF" (searched over 23 bytes, so a NUL counts too).
pub fn filename_has_guid(name: &[u8]) -> bool {
    const HEX: &[u8; 23] = b"0123456789abcdefABCDEF\0";
    let mut run = 0;
    for &c in name {
        run = if HEX.contains(&c) { run + 1 } else { 0 };
        if run == 8 {
            return true;
        }
    }
    false
}

/// The sound id Start derives from a GUID name: the text before the first
/// '.' (`SplitToken`("."), empty when there is none), its last 8 characters
/// (Right(8)) through `AtoUint32HexA`.
pub fn guid_sound_id(name: &[u8]) -> u32 {
    let mut n = name.to_vec();
    let stem = scan::split_token(&mut n, b".");
    rzutil::atouint32_hex(&String::from_utf8_lossy(scan::right(&stem, 8)))
}

/// Returns the file name without its directory and extension.
/// Unlike the original game, the name is first resolved against the file system's current
/// directory, so the name that gets hashed can depend on the working directory (documented, not
/// settled against the binary). The shipped scores only reach this path with an empty name
/// (the 11 malformed lines of AA60CE7D:6B967359), and no 0xFF-prefixed instance exists in
/// Sound.dat, so `GetSound` fails either way.
pub fn path_file_name(name: &[u8]) -> Vec<u8> {
    let base = match name.iter().rposition(|&c| c == b'/') {
        Some(i) => &name[i + 1..],
        None => name,
    };
    match base.iter().rposition(|&c| c == b'.') {
        Some(i) => base[..i].to_vec(),
        None => base.to_vec(),
    }
}

/// Sound id of a name: CRC24 of the name OR'd with 0xFF000000.
pub fn sound_id_from_name_bytes(name: &[u8]) -> u32 {
    framework::crc24(name, false) | 0xFF00_0000
}

/// The sound id the original resolves for a cell file name (GUID or name).
pub fn resolve_sound_id(name: &[u8]) -> u32 {
    if filename_has_guid(name) { guid_sound_id(name) } else { sound_id_from_name_bytes(&path_file_name(name)) }
}

/// Plain-data state of a [`FreshCellPlayer`] (all `Copy`, so reads take a snapshot and never hold the borrow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlayerState {
    /// 0 idle, 2 playing, 3 fading out.
    pub(crate) state: u32,
    /// Loop countdown, set by Start; the constructor does not initialise it.
    pub(crate) loop_count: i32,
    /// Marked dying by `FreshPlayer::Update` after `GetCellToSubtract`.
    pub(crate) dying: bool,
    /// Base volume (1024 or randomised).
    pub(crate) base_volume: i32,
    /// The `SetVol` factor, 1024 by default.
    pub(crate) vol: i32,
    /// The current volume (0 until the first Start).
    pub(crate) cur_volume: i32,
    /// Set when `Set3DPosition` is called.
    pub(crate) has_3d_position: bool,
    /// Whether the sound is head relative (true).
    pub(crate) head_relative: bool,
    /// Position defaults: (0, 0, 100).
    pub(crate) pos: (i32, i32, i32),
    /// Minimum and maximum distance. The defaults are swapped (1000 and 100);
    /// `FreshPlayer` always sets them before Start.
    pub(crate) min_distance: u32,
    pub(crate) max_distance: u32,
    pub(crate) dead: bool,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            state: 0,
            loop_count: 0,
            dying: false,
            base_volume: 0,
            vol: 1024,
            cur_volume: 0,
            has_3d_position: false,
            head_relative: true,
            pos: (0, 0, 100),
            min_distance: 1000,
            max_distance: 100,
            dead: false,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<PlayerState>();
};

pub struct FreshCellPlayer {
    /// The player that started this sound (`None` for the default object created by the
    /// constructor).
    player: RefCell<Weak<FreshPlayer>>,
    /// The current sound.
    snd: RefCell<Option<Rc<dyn SndInterface>>>,
    /// The cell this player belongs to.
    cell: RefCell<Option<Rc<FreshCell>>>,
    /// The external sound system.
    ext: RefCell<Option<Rc<dyn ExternalSoundSystem>>>,
    /// Plain-data state; never borrowed across calls out.
    st: RefCell<PlayerState>,
}

impl FreshCellPlayer {
    fn construct(player: Weak<FreshPlayer>) -> Rc<Self> {
        Rc::new(FreshCellPlayer {
            player: RefCell::new(player),
            snd: RefCell::new(None),
            cell: RefCell::new(None),
            ext: RefCell::new(None),
            st: RefCell::new(PlayerState::default()),
        })
    }

    /// A copy of the plain-data state (the borrow ends before this returns).
    fn snap(&self) -> PlayerState {
        *self.st.borrow()
    }

    /// `cFreshCellPlayer::cFreshCellPlayer()` / Create (CLSID -1109796955):
    /// no player.
    pub fn new() -> Rc<Self> {
        Self::construct(Weak::new())
    }

    pub fn with_player(player: &Rc<FreshPlayer>) -> Rc<Self> {
        Self::construct(Rc::downgrade(player))
    }

    pub fn me(self: &Rc<Self>) -> Rc<FreshCellPlayer> {
        Rc::clone(self)
    }

    fn player(&self) -> Option<Rc<FreshPlayer>> {
        self.player.borrow().upgrade()
    }

    // -- simple accessors ----------------------------------------------------

    /// `GetCell` (f18).
    pub fn get_cell(&self) -> Option<Rc<FreshCell>> {
        self.cell.borrow().clone()
    }
    /// `SetCell` (f20).
    pub fn set_cell(&self, cell: Option<Rc<FreshCell>>) -> bool {
        *self.cell.borrow_mut() = cell;
        true
    }
    /// `IsPlaying` (f50): state == 2.
    pub fn is_playing(&self) -> bool {
        self.snap().state == 2
    }
    /// `IsBusy` (f58): state != 0.
    pub fn is_busy(&self) -> bool {
        self.snap().state != 0
    }
    /// `IsDead` (f60).
    pub fn is_dead(&self) -> bool {
        self.snap().dead
    }
    /// `SetDead` (f68).
    pub fn set_dead(&self, b: bool) {
        self.st.borrow_mut().dead = b;
    }
    /// `SetHeadRelative` (f78).
    pub fn set_head_relative(&self, b: bool) -> bool {
        self.st.borrow_mut().head_relative = b;
        true
    }
    /// `Set3DPosition` (f80): also marks the position as set.
    pub fn set_3d_position(&self, x: i32, y: i32, z: i32) -> bool {
        self.st.borrow_mut().has_3d_position = true;
        self.st.borrow_mut().pos = (x, y, z);
        true
    }
    /// `SetMinMaxDistance` (f88).
    pub fn set_min_max_distance(&self, min: u32, max: u32) -> bool {
        self.st.borrow_mut().min_distance = min;
        self.st.borrow_mut().max_distance = max;
        true
    }
    /// `GetHeadRelative` (f98).
    pub fn get_head_relative(&self) -> bool {
        self.snap().head_relative
    }
    /// Get3DPosX/Y/Z (fa0..fb0).
    pub fn get_3d_pos_x(&self) -> i32 {
        self.snap().pos.0
    }
    pub fn get_3d_pos_y(&self) -> i32 {
        self.snap().pos.1
    }
    pub fn get_3d_pos_z(&self) -> i32 {
        self.snap().pos.2
    }
    /// Whether the sound is dying (`dying` field).
    pub fn is_dying(&self) -> bool {
        self.snap().dying
    }
    /// Sets whether the sound is dying; `FreshPlayer::Update` writes it directly.
    pub fn set_dying(&self, b: bool) {
        self.st.borrow_mut().dying = b;
    }
    /// The state, for diagnostics.
    pub fn state(&self) -> u32 {
        self.snap().state
    }
    /// The current sound.
    pub fn sound(&self) -> Option<Rc<dyn SndInterface>> {
        self.snd.borrow().clone()
    }
    /// The current volume.
    pub fn current_volume(&self) -> i32 {
        self.snap().cur_volume
    }
    /// The loop countdown.
    pub fn loop_count(&self) -> i32 {
        self.snap().loop_count
    }
    /// Minimum and maximum distance.
    pub fn min_max_distance(&self) -> (u32, u32) {
        (self.snap().min_distance, self.snap().max_distance)
    }
    /// Whether `Set3DPosition` was called.
    pub fn has_3d_position(&self) -> bool {
        self.snap().has_3d_position
    }

    /// `SetExternalSoundSystemInterface` (f90).
    pub fn set_external_sound_system_interface(&self, ext: Option<Rc<dyn ExternalSoundSystem>>) {
        let same = match (&*self.ext.borrow(), &ext) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.ext.borrow_mut(), ext);
        drop(old);
    }

    fn ext(&self) -> Option<Rc<dyn ExternalSoundSystem>> {
        self.ext.borrow().clone()
    }

    // -- volume ------------------------------------------------------------

    /// The volume computation shared by Start, `StartCellExternal` and `SetVol`:
    /// `((base * cellvol) * player vol / 2^20 * score vol * vol) / 2^20`,
    /// all in wrapping 32-bit arithmetic with C division.
    fn compute_volume(&self, player: &FreshPlayer, cell: &FreshCell) {
        let v = self.snap().base_volume.wrapping_mul(cell.get_volume());
        self.st.borrow_mut().cur_volume = v;
        let v = v.wrapping_mul(player.master_volume()) / 1_048_576;
        self.st.borrow_mut().cur_volume = v;
        let v = v.wrapping_mul(player.score_volume()).wrapping_mul(self.snap().vol) / 1_048_576;
        self.st.borrow_mut().cur_volume = v;
    }

    /// The randomised base volume of Start/StartCellExternal:
    /// `1024 - |(int)r| % (1024 / 4)`.
    fn randomise_base_volume(&self, player: &FreshPlayer, cell: &FreshCell) {
        self.st.borrow_mut().base_volume = 1024;
        if cell.get_vol_is_random() {
            let r = tables::abs_i32(player.random_uint32().cast_signed());
            let b = self.snap().base_volume;
            self.st.borrow_mut().base_volume = b - r.wrapping_rem(b / 4);
        }
    }

    // -- Start / Stop ------------------------------------------------------------

    pub fn start(&self) -> bool {
        let Some(sys) = com::snd_sys() else { return false };
        if self.is_dead() || self.is_busy() {
            return false;
        }
        self.st.borrow_mut().dying = false;
        let Some(cell) = self.get_cell() else { return false }; // null cell: crash in the original
        if self.ext().is_some() {
            return self.start_cell_external(&cell);
        }
        let Some(mgr) = com::snd_mgr() else { return false };
        let name = cell.get_filename();
        let got = if filename_has_guid(&name) {
            let id = guid_sound_id(&name);
            // Stored straight into the cell.
            cell.set_snd_id(id);
            mgr.get_snd(id, 0, None)
        } else {
            let stem = path_file_name(&name);
            match std::str::from_utf8(&stem) {
                Ok(s) => mgr.get_snd_by_name(s, 0, None),
                Err(_) => mgr.get_snd(sound_id_from_name_bytes(&stem), 0, None),
            }
        };
        let Some(snd) = got else { return false };
        let Some(player) = self.player() else { return false }; // null player: crash in the original
        drop(self.snd.borrow_mut().replace(snd.clone()));
        stats::inc(stats::snds_loaded());

        if let Some(rs) = snd.clone().query_register_set() {
            rs.set_register_val(28, 1, false);
        }
        // The original does not test this QI (a non-3D sound would crash).
        if let Some(s3) = snd.clone().query_snd3d() {
            s3.set_head_relative(self.snap().head_relative);
            s3.set_minimum_distance(self.snap().min_distance.to_f32_lossy());
            s3.set_maximum_distance(self.snap().max_distance.to_f32_lossy());
            if self.snap().has_3d_position {
                let (x, y, z) = self.snap().pos;
                s3.set_position(x.to_f32_lossy(), y.to_f32_lossy(), z.to_f32_lossy());
            }
        }
        if cell.get_fade_in_time() == 0 {
            snd.play(self.snap().cur_volume, cell.get_sample_looped(), 1);
        } else {
            snd.play(0, cell.get_sample_looped(), 1);
            snd.fade_volume(0, self.snap().cur_volume, cell.get_fade_out_time().cast_unsigned(), true);
        }
        self.st.borrow_mut().state = 2;
        if let Some(t) = snd.clone().query_update_target() {
            sys.register_target(t, 250);
        }
        self.randomise_base_volume(&player, &cell);
        self.compute_volume(&player, &cell);
        snd.set_volume(self.snap().cur_volume);
        if cell.get_sample_looped() {
            self.st.borrow_mut().loop_count = cell.get_loop_length();
        }
        let lo = cell.get_rand_pitch_shift_low();
        let hi = cell.get_rand_pitch_shift_high();
        if (lo | hi) != 0 && lo <= hi {
            let r = player.random_uint32().cast_signed();
            let range = hi.wrapping_add(1).wrapping_sub(lo);
            let m = r.wrapping_rem(range);
            let freq = snd.get_frequency();
            let idx = m.wrapping_add(lo);
            let f = f64::from(freq);
            let f = if idx < 0 {
                let k = idx.wrapping_neg();
                // k < 0 only for idx == i32::MIN: a read before the table.
                f / if k < 0 { 0.0 } else { tables::freq_mult(k.wrap::<usize>()) }
            } else {
                f * tables::freq_mult(idx.wrap::<usize>())
            };
            snd.set_frequency(tables::cvttsd2si(f));
        }
        true
    }

    /// The volume and pitch use the player's own cell; the file name, fade-in and loop flag come from the argument (Start passes the same cell).
    pub fn start_cell_external(&self, new_cell: &Rc<FreshCell>) -> bool {
        let Some(ext) = self.ext() else { return false };
        let Some(cell) = self.get_cell() else { return false };
        let Some(player) = self.player() else { return false };
        stats::inc(stats::snds_loaded());
        self.st.borrow_mut().state = 2;
        self.randomise_base_volume(&player, &cell);
        self.compute_volume(&player, &cell);
        if cell.get_sample_looped() {
            self.st.borrow_mut().loop_count = cell.get_loop_length();
        }
        let lo = cell.get_rand_pitch_shift_low();
        let hi = cell.get_rand_pitch_shift_high();
        let mut pitch = tables::EXTERNAL_DEFAULT_PITCH;
        if (lo | hi) != 0 && lo <= hi {
            let r = player.random_uint32().cast_signed();
            let idx = r.wrapping_rem(hi.wrapping_add(1).wrapping_sub(cell.get_rand_pitch_shift_low())).wrapping_add(lo);
            let k = tables::abs_i32(idx);
            pitch = if k < 0 { 0.0 } else { tables::freq_mult(k.wrap::<usize>()).to_f32_lossy() };
        }
        let name = new_cell.get_filename();
        let mut id = 0;
        if filename_has_guid(&name) {
            id = guid_sound_id(&name);
        }
        if id == 0 {
            // Takes the file name of the path; unlike `start` this also covers a GUID name whose hex part reads as 0.
            id = sound_id_from_name_bytes(&path_file_name(&name));
        }
        let cid = cell_id(new_cell);
        if !ext.start_sound(
            &name,
            id,
            cid,
            self.snap().head_relative,
            new_cell.get_sample_looped(),
            new_cell.get_fade_in_time().to_f32_lossy(),
        ) {
            return false;
        }
        let (x, y, z) = self.snap().pos;
        ext.set_position(cid, x.to_f32_lossy(), y.to_f32_lossy(), z.to_f32_lossy());
        ext.set_min_max_distance(cid, self.snap().min_distance.to_f32_lossy(), self.snap().max_distance.to_f32_lossy());
        ext.set_volume(cid, self.snap().cur_volume.to_f32_lossy() * tables::EXTERNAL_VOLUME_SCALE);
        ext.set_pitch(cid, pitch);
        true
    }

    /// Called on every beat by the player.
    pub fn update(&self) {
        let state = self.snap().state;
        if state == 3 {
            if let Some(ext) = self.ext() {
                let cell = self.get_cell();
                let cid = cell.as_ref().map_or(0, cell_id);
                if !ext.is_playing(cid) {
                    self.external_stop_and_idle(&*ext);
                    return;
                }
            }
            let Some(snd) = self.sound() else { return };
            if snd.get_volume() != 0 {
                return;
            }
            self.kill();
            self.st.borrow_mut().state = 0;
            return;
        }
        if state != 2 {
            return;
        }
        let Some(cell) = self.get_cell() else { return };
        if cell.get_sample_looped() {
            let n = self.snap().loop_count.wrapping_sub(1);
            self.st.borrow_mut().loop_count = n;
            if !self.snap().dying {
                if n == 0 {
                    self.st.borrow_mut().loop_count = cell.get_loop_length();
                }
            } else if n != 0 {
                self.kill();
            }
            return;
        }
        if let Some(ext) = self.ext()
            && !ext.is_playing(cell_id(&cell))
        {
            self.external_stop_and_idle(&*ext);
            return;
        }
        let Some(snd) = self.sound() else { return };
        if snd.is_playing() {
            return;
        }
        self.stop();
        self.st.borrow_mut().state = 0;
    }

    /// The `L1004cb822` tail of Update: external Stop(cell, fade-out), idle.
    fn external_stop_and_idle(&self, ext: &dyn ExternalSoundSystem) {
        let cell = self.get_cell();
        let (cid, fade) = cell.as_ref().map_or((0, 0.0), |c| (cell_id(c), c.get_fade_out_time().to_f32_lossy()));
        ext.stop_sound(cid, fade);
        self.st.borrow_mut().state = 0;
    }

    pub fn stop(&self) -> bool {
        if self.ext().is_some() {
            if let Some(cell) = self.get_cell() {
                self.stop_cell_external(&cell);
            }
            return true;
        }
        if let Some(snd) = self.sound() {
            // GetSystemService(SndSys) -> UnregisterTarget(snd as target).
            if let Some(sys) = com::snd_sys()
                && let Some(t) = snd.clone().query_update_target()
            {
                sys.unregister_target(&t);
            }
        }
        match self.snap().state {
            3 => return true,
            2 => {}
            _ => {
                self.st.borrow_mut().state = 0;
                return true;
            }
        }
        let fade_out = self.get_cell().map_or(0, |c| c.get_fade_out_time());
        if fade_out == 0 {
            self.kill();
            return true;
        }
        self.st.borrow_mut().state = 3;
        if let Some(snd) = self.sound() {
            let cur = snd.get_volume();
            snd.fade_volume(cur, 0, fade_out.cast_unsigned(), true);
        }
        true
    }

    pub fn stop_cell_external(&self, cell: &Rc<FreshCell>) -> bool {
        if self.snap().state == 2
            && let Some(ext) = self.ext()
        {
            ext.stop_sound(cell_id(cell), cell.get_fade_out_time().to_f32_lossy());
        }
        match self.snap().state {
            3 => {}
            2 => {
                if cell.get_fade_out_time() != 0 {
                    self.st.borrow_mut().state = 3;
                }
            }
            _ => self.st.borrow_mut().state = 0,
        }
        true
    }

    /// Releases the sound (no Stop), clears dying, and sets state 0.
    pub fn kill(&self) -> bool {
        let old = self.snd.borrow_mut().take();
        drop(old);
        self.st.borrow_mut().dying = false;
        self.st.borrow_mut().state = 0;
        true
    }

    /// Stores the factor and, when a sound is loaded, recomputes the volume from the current base.
    pub fn set_vol(&self, v: i32) -> bool {
        self.st.borrow_mut().vol = v;
        let Some(snd) = self.sound() else { return true };
        let (Some(player), Some(cell)) = (self.player(), self.get_cell()) else { return true };
        self.compute_volume(&player, &cell);
        snd.set_volume(self.snap().cur_volume)
    }

    /// Puts the sound at `(pan - 512) / 512 * 100` on X (LR) and Z (FB), choosing a random side for centred random pans. Not called by [`FreshPlayer`].
    pub fn auto_pan(&self) {
        let Some(cell) = self.get_cell() else { return };
        if tables::B_OVERRIDE2 {
            cell.set_pan_is_random(true);
        }
        let px = cell.get_pan_x();
        let pz = cell.get_pan_z();
        let mut x = f64::from(px.wrapping_sub(512)) * tables::AUTOPAN_PAN_SCALE;
        let mut z = f64::from(pz.wrapping_sub(512)) * tables::AUTOPAN_PAN_SCALE;
        let rand = cell.get_pan_is_random();
        let player = self.player();
        let rnd = || player.as_ref().map_or(0, |p| p.random_uint32());
        if pz == 512 && px == 512 && rand {
            let mut q = (rnd() & 3).cast_signed();
            if tables::B_OVERRIDE1 {
                q = tables::L_SLAM_QUADRANT;
            }
            if (q.cast_unsigned()) < 4 {
                z = tables::AUTOPAN_Z_TABLE[q.wrap::<usize>()];
                x = tables::AUTOPAN_X_TABLE[q.wrap::<usize>()];
            }
        } else {
            if rand && px == 512 {
                x = f64::from(((rnd() & 1) << 1).cast_signed() - 1);
            }
            if cell.get_pan_is_random() && cell.get_pan_z() == 512 {
                z = f64::from(((rnd() & 1) << 1).cast_signed() - 1);
            }
        }
        // QI on the sound without a null test in the original.
        if let Some(s3) = self.sound().and_then(super::super::interfaces::SndInterface::query_snd3d) {
            s3.set_position(
                (x * tables::AUTOPAN_DISTANCE).to_f32_lossy(),
                0.0,
                (z * tables::AUTOPAN_DISTANCE).to_f32_lossy(),
            );
        }
    }
}

crate::concrete_face!(FreshCellPlayer = IID_IFRESHCELLPLAYER);

impl Object for FreshCellPlayer {
    // Registered class: answers the base interface and the cell player interface.
    framework::interfaces! { FreshCellPlayer {
        dyn Object,
        id IID_IFRESHCELLPLAYER => |s| s.clone() as framework::DynObj,
    } }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn player_state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<PlayerState>();
    }

    #[test]
    fn defaults_and_accessors() {
        let p = FreshCellPlayer::new();
        assert!(!p.is_busy() && !p.is_playing() && !p.is_dead() && !p.is_dying());
        assert_eq!(p.min_max_distance(), (1000, 100));
        assert!(p.get_head_relative() && !p.has_3d_position());
        assert_eq!(p.get_3d_pos_z(), 100);
        p.set_3d_position(1, 2, 3);
        assert!(p.has_3d_position());
        assert_eq!((p.get_3d_pos_x(), p.get_3d_pos_y(), p.get_3d_pos_z()), (1, 2, 3));
        assert!(p.kill() && p.state() == 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_names() {
        assert!(filename_has_guid(b"am_construct_large1_bec82bdc.xa"));
        assert!(!filename_has_guid(b"rooster.xa"));
        assert!(!filename_has_guid(b""));
        assert!(filename_has_guid(b"deadbeef"));
        assert!(!filename_has_guid(b"deadbee_f"));
        assert_eq!(guid_sound_id(b"am_construct_large1_bec82bdc.xa"), 0xbec82bdc);
        assert_eq!(guid_sound_id(b"moo3_becada8e.xa"), 0xbecada8e);
        // No '.': SplitToken gives "", the id is 0.
        assert_eq!(guid_sound_id(b"am_x_bec82bdc"), 0);
        // Right(8) of the stem, hex read up to the first non-hex character.
        assert_eq!(guid_sound_id(b"deadbeef_x.xa"), 0xadbeef);
        assert_eq!(path_file_name(b"dir/name.xa"), b"name");
        assert_eq!(path_file_name(b"name"), b"name");
        assert_eq!(path_file_name(b""), b"");
    }
}
