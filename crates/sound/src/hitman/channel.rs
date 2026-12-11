//! One playable sound (plain or 3D) driven by registers. The register sets form a list:
//! the channel's own set comes first, followed by the parent sets found through the
//! parent-link property, which is keyed by the id.
//! Behaviour kept as-is:
//! - the interface lookup does not answer interface ID 1.
//! - `set_register_val` / `set_register_float` write to the own set and, unless told not to,
//!   return the result of `handle_notify_set_property_value`.
//! - `has_register_val` only checks the own set.
//! - `clear_register_val` computes the legacy id but clears the id it was given, and never notifies.
//! - The notification switch in `handle_notify_set_property_value` is reproduced case by case.
//! - `note_on` returns 1 even when the sound's play fails. The volume passed to play is the one
//!   last computed by `update_vol_pan`, starting at 1024.
//! - `update_pitch` returns the negation of the frequency-set result.
//!   Unlike the original game, `init` does not zero the reference count, since zeroing it was a bug
//!   and is not reproduced.
//!   Unlike the original game, cases that would dereference a missing data source holder
//!   (`update_patch`, `get_data_source`) or a missing sound in the 3D query inside `create_snd`
//!   are skipped rather than crashing.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com::{self, Object};
use crate::gzsound::mgr::SndMgrImpl;
use crate::ids;
use crate::interfaces::*;
use crate::property_set::PropertySet;
use crate::resources;

use super::any;
use super::regs::{self, map_legacy};

pub use framework::x86::cvttss2si64 as cvtt_f32_i64;

use framework::cast::*;
pub use framework::x86::cvttss2si as cvtt_f32_i32;

pub struct HitChannel {
    /// f34: volume handed to the sound's Play (written by `UpdateVolPan`).
    play_volume: Cell<i32>,
    /// f40
    snd: RefCell<Option<Rc<dyn SndInterface>>>,
    /// f48
    holder: RefCell<Option<Rc<dyn SndDataSourceHolder>>>,
    /// f50
    data_source: RefCell<Option<Rc<dyn SndDataSource>>>,
    /// f58
    mgr: Option<Rc<SndMgrImpl>>,
    /// f60: own set first, then the parents.
    sets: RefCell<Vec<Rc<PropertySet>>>,
}

impl HitChannel {
    /// `CreatecHitChannel` (CLSID 991864254): an own property set and the
    /// sound manager.
    pub fn new() -> Rc<Self> {
        Rc::new(HitChannel {
            play_volume: Cell::new(1024),
            snd: RefCell::new(None),
            holder: RefCell::new(None),
            data_source: RefCell::new(None),
            mgr: com::snd_mgr(),
            sets: RefCell::new(vec![Rc::new(PropertySet::new())]),
        })
    }

    fn own_set(&self) -> Rc<PropertySet> {
        self.sets.borrow()[0].clone()
    }

    fn snd(&self) -> Option<Rc<dyn SndInterface>> {
        self.snd.borrow().clone()
    }

    /// The playable sound (diagnostics / tests).
    pub fn sound(&self) -> Option<Rc<dyn SndInterface>> {
        self.snd()
    }

    /// The property set list (diagnostics / tests).
    pub fn property_sets(&self) -> Vec<Rc<PropertySet>> {
        self.sets.borrow().clone()
    }

    pub fn as_register_set(self: &Rc<Self>) -> Rc<dyn SndRegisterSet> {
        Rc::clone(self) as Rc<dyn SndRegisterSet>
    }

    // -- notes ------------------------------------------------------------

    /// `NoteOn`.
    pub fn note_on(&self) -> bool {
        self.update_patch();
        let Some(snd) = self.snd() else { return true };
        if !self.load_snd() {
            return false;
        }
        let looped = self.get_register_val(regs::LOOP) != 0;
        snd.play(self.play_volume.get(), looped, 1);
        true
    }

    /// `NoteOff` → `NoteKill`.
    pub fn note_off(&self) -> bool {
        self.note_kill()
    }

    /// `NoteKill`.
    pub fn note_kill(&self) -> bool {
        if let Some(s) = self.snd() {
            s.kill();
        }
        true
    }

    /// `NoteIsPlaying`.
    pub fn note_is_playing(&self) -> bool {
        self.snd().is_some_and(|s| s.is_playing())
    }

    /// `cHitChannel::UpdatePatch`.
    pub fn update_patch(&self) -> bool {
        if self.snd.borrow().is_none() {
            self.create_snd();
        }
        let holder = self.holder.borrow().clone();
        let ds = self.data_source.borrow().clone();
        if let Some(h) = holder {
            h.set_data_source(ds, 2);
        }
        self.update_vol_pan();
        self.update_pitch();
        true
    }

    /// `cHitChannel::Load`.
    fn load_snd(&self) -> bool {
        self.update_patch();
        let Some(snd) = self.snd() else { return true };
        let r = snd.load();
        self.update_patch();
        self.update_pitch();
        r
    }

    /// `cHitChannel::CreateSnd`: the 2D or 3D default player class of the
    /// sound manager, Init, its data source holder; 3D settings.
    pub fn create_snd(&self) -> bool {
        let is3d = self.get_register_val(regs::IS_3D);
        let clsid = match &self.mgr {
            Some(m) if is3d == 0 => m.get_default_snd_data_source_player_2d_class_id(),
            Some(m) => m.get_default_snd_data_source_player_3d_class_id(),
            None => 0,
        };
        let old = self.snd.borrow_mut().take();
        drop(old);
        let snd = com::create::<dyn SndInterface>(clsid);
        *self.snd.borrow_mut() = snd.clone();
        if let Some(s) = &snd {
            s.init();
            let old = self.holder.borrow_mut().take();
            drop(old);
            let h = s.clone().query_data_source_holder();
            *self.holder.borrow_mut() = h;
        }
        if self.get_register_val(regs::IS_3D) == 0 {
            return self.holder.borrow().is_some();
        }
        if let Some(s3) = snd.and_then(|s| s.clone().query_snd3d()) {
            s3.set_head_relative(self.get_register_val(regs::HEAD_RELATIVE) != 0);
            if self.get_register_val(regs::MIN_DISTANCE) != 0 {
                s3.set_minimum_distance(self.get_register_val(regs::MIN_DISTANCE).to_f32_lossy());
            }
            if self.get_register_val(regs::MAX_DISTANCE) != 0 {
                s3.set_maximum_distance(self.get_register_val(regs::MAX_DISTANCE).to_f32_lossy());
            }
        }
        self.holder.borrow().is_some()
    }

    pub fn update_pitch(&self) -> bool {
        let Some(snd) = self.snd() else { return false };
        if !snd.is_loaded() {
            return false;
        }
        let m = if self.has_register_val(regs::PITCH_MULTIPLIER) {
            self.get_register_float(regs::PITCH_MULTIPLIER.cast_unsigned())
        } else {
            1.0f32
        };
        if self.has_register_val(regs::FREQUENCY) {
            let f = self.get_register_val(regs::FREQUENCY).to_f32_lossy();
            !snd.set_frequency(cvtt_f32_i64(m * f).trunc::<i32>())
        } else {
            let f = snd.get_frequency().to_f32_lossy();
            self.set_register_val(regs::FREQUENCY, cvtt_f32_i64(m * f).trunc::<i32>(), true);
            true
        }
    }

    /// `cHitChannel::UpdateVolPan`: pan (2D) or 3D parameters, then
    /// `volume = reg(-7296312) * reg(-11281421) / 1024` (signed) into f34 and
    /// the sound's `SetVolume`.
    pub fn update_vol_pan(&self) -> bool {
        let Some(snd) = self.snd() else { return true };
        if self.get_register_val(regs::IS_3D) == 0 {
            snd.set_pan(self.get_register_val(regs::PAN));
        } else if let Some(s3) = snd.clone().query_snd3d() {
            s3.set_minimum_distance(self.get_register_val(regs::MIN_DISTANCE).to_f32_lossy());
            let maxd = self.get_register_val(regs::MAX_DISTANCE);
            s3.set_maximum_distance(if maxd == 0 { 100000.0 } else { maxd.to_f32_lossy() });
            let (x, y, z) = (
                self.get_register_val(regs::POS_X).to_f32_lossy(),
                self.get_register_val(regs::POS_Y).to_f32_lossy(),
                self.get_register_val(regs::POS_Z).to_f32_lossy(),
            );
            s3.set_position(x, y, z);
            let (x, y, z) = (
                self.get_register_val(regs::VEL_X).to_f32_lossy(),
                self.get_register_val(regs::VEL_Y).to_f32_lossy(),
                self.get_register_val(regs::VEL_Z).to_f32_lossy(),
            );
            s3.set_velocity(x, y, z);
        }
        let v = self.get_register_val(regs::VOLUME).wrapping_mul(self.get_register_val(regs::FADE_VOLUME)) / 1024;
        self.play_volume.set(v);
        snd.set_volume(v);
        true
    }

    /// The renderer effect setters (`SetRolloffFactor`, `SetInputDryLevel`,
    /// `SetInputEffectLevel`, `SetLowPassCutoff`, `SetHighPassCutoff`,
    /// `SetTimeMultiplier`) query the sound for interfaces 1795442411 /
    /// 1266270633 that no Mac sound has: they return 0.
    fn effect_setter(&self) -> bool {
        false
    }

    // Arms with equal bodies are kept apart so each register stays listed under its own handler.
    #[allow(clippy::match_same_arms)]
    pub fn handle_notify_set_property_value(&self, id: i32) -> bool {
        match id {
            regs::HIGH_PASS_CUTOFF => {
                let _ = self.get_register_val(id);
                self.effect_setter()
            }
            regs::PATCH => {
                let _ = self.get_register_val(id);
                self.set_data_source(None, 2);
                true
            }
            regs::INPUT_DRY_LEVEL | regs::INPUT_EFFECT_LEVEL | regs::TIME_MULTIPLIER => {
                let _ = self.get_register_float(id.cast_unsigned());
                self.effect_setter()
            }
            regs::FREQUENCY | regs::PITCH_MULTIPLIER => {
                self.update_pitch();
                true
            }
            regs::MAX_DISTANCE | regs::MIN_DISTANCE => {
                self.update_vol_pan();
                true
            }
            regs::PAUSE => {
                if let Some(s) = self.snd() {
                    if self.get_register_val(regs::PAUSE) != 0 {
                        s.pause(true);
                    } else {
                        s.unpause();
                    }
                }
                true
            }
            regs::LOW_PASS_CUTOFF => {
                let _ = self.get_register_val(id);
                self.effect_setter()
            }
            regs::FADE_ACTIVE => {
                // Faithful: notifies itself again while the note is not
                // playing (unbounded recursion in the original as well).
                if !self.note_is_playing() {
                    self.set_register_val(regs::FADE_ACTIVE, 0, false);
                }
                true
            }
            regs::ROLLOFF_FACTOR => {
                let _ = self.get_register_float(id.cast_unsigned());
                self.effect_setter();
                true
            }
            regs::PARENT => {
                self.rebuild_parent_chain();
                self.update_vol_pan()
            }
            regs::PAN
            | regs::VEL_X
            | regs::POS_Z
            | regs::POS_Y
            | regs::FADE_VOLUME
            | regs::VOLUME
            | regs::VEL_Y
            | regs::POS_X
            | regs::VEL_Z => self.update_vol_pan(),
            _ => true,
        }
    }

    /// Case -11757634: keeps the own set, then follows the -11757634 chain
    /// through {0xEBFEE345, 0xFC45CAF7, id} resources (no cycle check).
    fn rebuild_parent_chain(&self) {
        let own = self.own_set();
        {
            let mut s = self.sets.borrow_mut();
            s.clear();
            s.push(own.clone());
        }
        let mut cur = own;
        while let Some(id) = any::value_u32(&cur, regs::PARENT.cast_unsigned()) {
            if id == 0 {
                break;
            }
            let key = resources::key(ids::TYPE_HITPROPERTYSET, ids::GROUP_HITMAN_DEFAULTS, id);
            let next = match &self.mgr {
                Some(m) => m.get_resource(&key),
                None => resources::get_resource(&key),
            }
            .and_then(|r| r.property_set());
            let Some(next) = next else { break };
            self.sets.borrow_mut().push(next.clone());
            cur = next;
        }
    }

    /// SetDataSource(ds, type) (f150 / holder interface): keeps `ds`.
    pub fn set_data_source(&self, ds: Option<Rc<dyn SndDataSource>>, _t: SndStreamingType) -> bool {
        let old = std::mem::replace(&mut *self.data_source.borrow_mut(), ds);
        drop(old);
        true
    }

    /// CopyAllRegisters(int*, int): 1.
    pub fn copy_all_registers(&self) -> bool {
        true
    }
}

/// Does nothing.
impl super::SndViewUpdateTarget for HitChannel {
    fn update_view(&self) {}
}

impl Object for HitChannel {
    framework::interfaces! { HitChannel {
        dyn SndDataSourceHolder,
        dyn SndInterface,
        dyn super::SndViewUpdateTarget,
        dyn SndRegisterSet,
        dyn SndUpdateTarget,
        dyn Snd3D,
    } }
}

impl SndRegisterSet for HitChannel {
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        Some(self)
    }
    fn set_register_val(&self, id: i32, value: i32, no_notify: bool) -> bool {
        let id = map_legacy(id);
        any::set_u32(&self.own_set(), id.cast_unsigned(), value.cast_unsigned());
        if no_notify {
            return true;
        }
        self.handle_notify_set_property_value(id)
    }
    fn get_register_val(&self, id: i32) -> i32 {
        let id = map_legacy(id);
        let sets = self.sets.borrow().clone();
        for s in &sets {
            if let Some(v) = any::value_u32(s, id.cast_unsigned()) {
                return v.cast_signed();
            }
        }
        0
    }
    fn clear_register_val(&self, id: i32, _no_notify: bool) {
        self.own_set().clear_value(id.cast_unsigned());
    }
    fn has_register_val(&self, id: i32) -> bool {
        let id = map_legacy(id);
        self.own_set().has_value(id.cast_unsigned())
    }
    fn set_register_float(&self, id: u32, value: f32, no_notify: bool) -> bool {
        let id = map_legacy(id.cast_signed());
        any::set_f32(&self.own_set(), id.cast_unsigned(), value);
        if no_notify {
            return true;
        }
        self.handle_notify_set_property_value(id)
    }
    fn get_register_float(&self, id: u32) -> f32 {
        let id = map_legacy(id.cast_signed()).cast_unsigned();
        let sets = self.sets.borrow().clone();
        for s in &sets {
            if let Some(v) = any::value_f32(s, id) {
                return v;
            }
        }
        0.0
    }
}

impl SndUpdateTarget for HitChannel {
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn query_view_update_target(self: Rc<Self>) -> Option<Rc<dyn crate::hitman::SndViewUpdateTarget>> {
        Some(self)
    }
    /// `cHitChannel::Update`: nothing.
    fn update(&self, _dt: i32) -> bool {
        false
    }
}

impl SndDataSourceHolder for HitChannel {
    fn query_register_set(self: Rc<Self>) -> Option<Rc<dyn SndRegisterSet>> {
        Some(self)
    }
    fn set_data_source(&self, ds: Option<Rc<dyn SndDataSource>>, streaming: SndStreamingType) -> bool {
        HitChannel::set_data_source(self, ds, streaming)
    }
    /// `GetDataSource`: the sound holder's data source.
    fn get_data_source(&self) -> Option<Rc<dyn SndDataSource>> {
        let h = self.holder.borrow().clone();
        h.and_then(|h| h.get_data_source())
    }
}

impl SndInterface for HitChannel {
    fn query_snd3d(self: Rc<Self>) -> Option<Rc<dyn Snd3D>> {
        Some(self)
    }
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        Some(self)
    }
    fn query_register_set(self: Rc<Self>) -> Option<Rc<dyn SndRegisterSet>> {
        Some(self)
    }
    fn query_update_target(self: Rc<Self>) -> Option<Rc<dyn SndUpdateTarget>> {
        Some(self)
    }
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        let old = self.snd.borrow_mut().take();
        drop(old);
        true
    }
    fn play(&self, _v: i32, _l: bool, _d: SndDup) -> bool {
        self.note_on()
    }
    fn play_args(&self, _a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        self.note_on()
    }
    fn is_playing(&self) -> bool {
        self.note_is_playing()
    }
    fn stop(&self) -> bool {
        self.note_off()
    }
    fn kill(&self) -> bool {
        self.note_kill()
    }
    fn stop_all_instances(&self) -> bool {
        false
    }
    fn get_use_count(&self) -> i32 {
        0
    }
    fn get_id(&self) -> u32 {
        self.snd().map_or(0, |s| s.get_id())
    }
    fn set_id(&self, id: u32) {
        if let Some(s) = self.snd() {
            s.set_id(id);
        }
    }
    fn load(&self) -> bool {
        self.load_snd()
    }
    fn unload(&self) -> bool {
        if let Some(s) = self.snd() {
            s.unload();
        }
        true
    }
    fn is_loaded(&self) -> bool {
        self.snd().is_some_and(|s| s.is_loaded())
    }
    /// Pause(b): register 24 = 1 (whatever `b`).
    fn pause(&self, _b: bool) -> bool {
        self.set_register_val(24, 1, false);
        true
    }
    fn unpause(&self) -> bool {
        self.set_register_val(24, 0, false);
        true
    }
    fn is_paused(&self) -> bool {
        self.get_register_val(24) != 0
    }
    fn get_volume(&self) -> i32 {
        self.get_register_val(regs::VOLUME)
    }
    fn set_volume(&self, v: i32) -> bool {
        self.set_register_val(regs::VOLUME, v, false)
    }
    fn fade_volume(&self, _f: i32, _t: i32, _ms: u32, _e: bool) -> bool {
        false
    }
    fn is_fading(&self) -> bool {
        false
    }
    fn get_pan(&self) -> i32 {
        self.get_register_val(regs::PAN)
    }
    fn set_pan(&self, p: i32) -> bool {
        self.set_register_val(regs::PAN, p, false)
    }
    fn get_frequency(&self) -> i32 {
        self.get_register_val(regs::FREQUENCY)
    }
    fn set_frequency(&self, f: i32) -> bool {
        self.set_register_val(regs::FREQUENCY, f, false)
    }
    fn get_original_frequency(&self) -> i32 {
        self.snd().map_or(0, |s| s.get_original_frequency())
    }
    fn set_effects_type(&self, _t: i32, _x: u32) -> bool {
        false
    }
    fn set_effects_level(&self, _l: i32, _x: u32) -> bool {
        false
    }
    fn get_sound_priority(&self) -> i32 {
        0
    }
    fn set_sound_priority(&self, _p: i32) {}
    fn set_name(&self, _name: &str) -> bool {
        false
    }
    fn get_name(&self) -> Option<String> {
        None
    }
    fn set_sound_file(&self, _p: &str, _s: SndStreamingType) -> bool {
        false
    }
}

impl Snd3D for HitChannel {
    fn as_igzsnd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn get_position(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        *x = self.get_register_val(regs::POS_X).to_f32_lossy();
        *y = self.get_register_val(regs::POS_Y).to_f32_lossy();
        *z = self.get_register_val(regs::POS_Z).to_f32_lossy();
    }
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        self.set_register_val(regs::POS_X, cvtt_f32_i32(x), false);
        self.set_register_val(regs::POS_Y, cvtt_f32_i32(y), false);
        self.set_register_val(regs::POS_Z, cvtt_f32_i32(z), false);
        true
    }
    fn get_velocity(&self, x: &mut f32, y: &mut f32, z: &mut f32) {
        *x = self.get_register_val(regs::VEL_X).to_f32_lossy();
        *y = self.get_register_val(regs::VEL_Y).to_f32_lossy();
        *z = self.get_register_val(regs::VEL_Z).to_f32_lossy();
    }
    fn set_velocity(&self, x: f32, y: f32, z: f32) -> bool {
        self.set_register_val(regs::VEL_X, cvtt_f32_i32(x), false);
        self.set_register_val(regs::VEL_Y, cvtt_f32_i32(y), false);
        self.set_register_val(regs::VEL_Z, cvtt_f32_i32(z), false);
        true
    }
    /// `GetAll`: velocity first, then position (order of the original).
    fn get_all(&self, px: &mut f32, py: &mut f32, pz: &mut f32, vx: &mut f32, vy: &mut f32, vz: &mut f32) {
        *vx = self.get_register_val(regs::VEL_X).to_f32_lossy();
        *vy = self.get_register_val(regs::VEL_Y).to_f32_lossy();
        *vz = self.get_register_val(regs::VEL_Z).to_f32_lossy();
        *px = self.get_register_val(regs::POS_X).to_f32_lossy();
        *py = self.get_register_val(regs::POS_Y).to_f32_lossy();
        *pz = self.get_register_val(regs::POS_Z).to_f32_lossy();
    }
    /// The velocity z value is also used for the position z: the value is converted once and written to both.
    fn set_all(&self, px: f32, py: f32, _pz: f32, vx: f32, vy: f32, vz: f32) -> bool {
        self.set_register_val(regs::VEL_X, cvtt_f32_i32(vx), false);
        self.set_register_val(regs::VEL_Y, cvtt_f32_i32(vy), false);
        let z = cvtt_f32_i32(vz);
        self.set_register_val(regs::VEL_Z, z, false);
        self.set_register_val(regs::POS_X, cvtt_f32_i32(px), false);
        self.set_register_val(regs::POS_Y, cvtt_f32_i32(py), false);
        self.set_register_val(regs::POS_Z, z, false);
        true
    }
    fn set_power(&self, _p: u32) {}
    /// GetMinimumDistance(float*): reads the register, leaves `d` untouched.
    fn get_minimum_distance(&self, _d: &mut f32) {
        let _ = self.get_register_val(regs::MIN_DISTANCE);
    }
    fn set_minimum_distance(&self, d: f32) -> bool {
        self.set_register_val(regs::MIN_DISTANCE, cvtt_f32_i32(d), false)
    }
    fn get_maximum_distance(&self, _d: &mut f32) {
        let _ = self.get_register_val(regs::MAX_DISTANCE);
    }
    fn set_maximum_distance(&self, d: f32) -> bool {
        self.set_register_val(regs::MAX_DISTANCE, cvtt_f32_i32(d), false)
    }
    fn set_head_relative(&self, b: bool) -> bool {
        self.set_register_val(regs::HEAD_RELATIVE, i32::from(b), false)
    }
    fn get_head_relative(&self) -> bool {
        self.get_register_val(regs::HEAD_RELATIVE) != 0
    }
}
