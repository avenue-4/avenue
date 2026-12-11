//! 2D and 3D default semantics: each copies a track's registers to its channel.
//! Ids 2110647597 ("2D default") and 2110647613 ("3D default").
//! Register numbers below are legacy ids, mapped by the register sets.
//! AddRef/Release return 1: both sems are owned by the `HitMan` manager.
//! In the shipped game no track uses them. The game layer removes and re-registers these two ids with its own 2D and 3D emanation models, and registers a 3D-effects model under another id, all before any track exists. These sems only run in a host without that layer.

use std::rc::Rc;

use crate::com::thin;
use crate::interfaces::SndRegisterSet;

/// cIHitSem (IID -573621289).
pub trait HitSemInterface {
    /// `GetId`.
    fn get_id(&self) -> u32;
    /// `GetName`.
    fn get_name(&self) -> String;
    /// UpdateVolPan(track registers, channel registers).
    fn update_vol_pan(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool;
    /// ConfigureChannel(track registers, channel registers).
    fn configure_channel(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool;
}
framework::interface_id!(dyn HitSemInterface = crate::hitman::IID_IHITSEM);

pub const SEM_2D_DEFAULT: u32 = 2110647597;
pub const SEM_3D_DEFAULT: u32 = 2110647613;

/// The volume both sems write is `reg21 * reg20 / 1024`, or `/ 2048` when `HitMan`'s duck threshold (register -5333541) is non-zero and above the track's own -5333541 (signed divisions).
/// The `/ 2048` branch is dead here: `GetRegisterVal` reads a global register set this implementation never creates, so it returns 0 (see `hitman.rs`).
/// The shipped game never reaches this branch because it never runs these sems. It has no ducking.
fn ducked_volume(src: &dyn SndRegisterSet) -> i32 {
    let p = src.get_register_val(21).wrapping_mul(src.get_register_val(20));
    let mut v = p / 1024;
    let threshold = super::hm().map_or(0, |hm| hm.get_register_val(-5333541));
    if threshold != 0 {
        let own = src.get_register_val(-5333541);
        if own < threshold {
            v = p / 2048;
        }
    }
    v
}

pub struct HitSem2dDefault;

impl HitSemInterface for HitSem2dDefault {
    fn get_id(&self) -> u32 {
        SEM_2D_DEFAULT
    }
    fn get_name(&self) -> String {
        "2D default".to_string()
    }
    /// Pan (22) copied without notification, then the volume (21) with.
    fn update_vol_pan(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool {
        let pan = src.get_register_val(22);
        let vol = ducked_volume(&**src);
        dst.set_register_val(22, pan, true);
        dst.set_register_val(21, vol, false);
        true
    }
    /// Copies 19, 25, 26, 27, 35, 36, 37, 38, 51 without notification.
    fn configure_channel(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool {
        for r in [19, 25, 26, 27, 35, 36, 37, 38, 51] {
            let v = src.get_register_val(r);
            dst.set_register_val(r, v, true);
        }
        true
    }
}

pub struct HitSem3dDefault;

impl HitSemInterface for HitSem3dDefault {
    fn get_id(&self) -> u32 {
        SEM_3D_DEFAULT
    }
    fn get_name(&self) -> String {
        "3D default".to_string()
    }
    /// Returns 0 when both sets are the same object. Copies the position
    /// (32..34) and velocity (64..66); min/max distance (30, 31) from the
    /// track when its 31 is non-zero, else `min = reg56 ? reg56 : 4`,
    /// `max = min * 500`; then the volume (21) with notification, whose
    /// result is returned.
    fn update_vol_pan(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool {
        if thin(src) == thin(dst) {
            return false;
        }
        for r in [32, 33, 34, 64, 65, 66] {
            let v = src.get_register_val(r);
            dst.set_register_val(r, v, true);
        }
        if src.get_register_val(31) != 0 && src.get_register_val(31) != 0 {
            let v = src.get_register_val(30);
            dst.set_register_val(30, v, true);
            let v = src.get_register_val(31);
            dst.set_register_val(31, v, true);
        } else {
            let m = src.get_register_val(56);
            let m = if m != 0 { m } else { 4 };
            dst.set_register_val(30, m, true);
            dst.set_register_val(31, m.wrapping_mul(500), true);
        }
        let vol = ducked_volume(&**src);
        dst.set_register_val(21, vol, false)
    }
    /// Sets 28 = 1, then copies 29, 19, 25, 26, 27, 35, 36, 37, 38, 51, 30,
    /// 31, all without notification.
    fn configure_channel(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool {
        dst.set_register_val(28, 1, true);
        for r in [29, 19, 25, 26, 27, 35, 36, 37, 38, 51, 30, 31] {
            let v = src.get_register_val(r);
            dst.set_register_val(r, v, true);
        }
        true
    }
}
