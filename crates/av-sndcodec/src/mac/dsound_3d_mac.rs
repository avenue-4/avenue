//! 3D sound buffer and listener objects, plus the XZ-plane math that turns a 3D position into the buffer's pan and volume multipliers. Objects live in [`crate::Mem`] using the layout described in `mac/mod.rs`.

use framework::x86_libm;

use crate::Snd;
use crate::mem::{IMAGE_BASE, SndPtr};
use framework::cast::*;

use super::dsound_mac::{DS_OK, DSERR_INVALIDPARAM, E_NOINTERFACE, IDirectSoundBufferMac, IDirectSoundMac, buf};
use super::mtxlib::{Matrix44, mul_matrix44_vector4, rotate_rad_matrix44};

/// Vtable for the 3D buffer object: 21 slots.
pub const VT_3DBUF: SndPtr = IMAGE_BASE + 0xaf_0bf0;
/// Vtable for the 3D listener object: 18 slots.
pub const VT_LISTENER: SndPtr = IMAGE_BASE + 0xaf_0ca8;
/// Size in bytes of a 3D buffer object.
pub const BUFFER3D_SIZE: usize = 0x60;
/// Size in bytes of a 3D listener object.
pub const LISTENER_SIZE: usize = 0xa0;

/// Start angle of each quadrant.
pub const QUADRANT_ANGLE: [f32; 4] =
    [0.0, f32::from_bits(0x3fc90fdb), f32::from_bits(0x40490fdb), f32::from_bits(0x4096cbe4)];
/// The quadrant that follows each quadrant, wrapping around.
pub const NEXT_QUADRANT: [u64; 4] = [1, 2, 3, 0];
/// (left, right) pan multipliers at the start of each quadrant.
pub const PAN_TABLE: [(f32, f32); 4] = [
    (f32::from_bits(0x3ecccccd), 1.0),
    (1.0, 1.0),
    (1.0, f32::from_bits(0x3ecccccd)),
    (f32::from_bits(0x3e99999a), f32::from_bits(0x3e99999a)),
];
/// Angle constants used by the pan calculation: pi/2, 2pi, -2pi, pi and -pi/2, stored as f64.
const HALF_PI: f64 = f64::from_bits(0x3ff921fb54524550);
const TWO_PI: f64 = f64::from_bits(0x401921fb54524550);
const MINUS_TWO_PI: f64 = f64::from_bits(0xc01921fb54524550);
const PI: f64 = f64::from_bits(0x400921fb54524550);
const MINUS_HALF_PI: f64 = f64::from_bits(0xbff921fb54524550);

const F04: f32 = f32::from_bits(0x3ecccccd);
const F03: f32 = f32::from_bits(0x3e99999a);

/// Angle of the normalized vector in the XZ plane: `atanf(z/x)` shifted by quadrant (x <= 0 and z <= 0: unchanged; x > 0: +pi; x <= 0 and z > 0: +2pi). Returns 0 when either normalized component is zero, or when NaN comparisons make that so.
pub fn get_xz_angle(v: [f32; 3]) -> f32 {
    let (x, y, z) = (v[0], v[1], v[2]);
    let len = (z * z + (x * x + y * y)).sqrt();
    let inv = if 0.0 < len { 1.0 / len } else { 0.0 };
    let nx = x * inv;
    let nz = inv * z;
    if nx == -0.0 || nz == -0.0 {
        return 0.0;
    }
    let q: u8 = if x > -0.0 {
        u8::from(z > -0.0) | 2
    } else if z > -0.0 {
        4
    } else {
        1
    };
    let t = nz / nx;
    match q - 1 {
        0 => x86_libm::atanf(t),
        1 | 2 => (f64::from(x86_libm::atanf(t)) + PI).to_f32_lossy(),
        _ => (f64::from(x86_libm::atanf(t)) + TWO_PI).to_f32_lossy(),
    }
}

/// `IDirectSound3DBuffer_Mac` fields.
pub mod b3 {
    /// u64 reference count.
    pub const COUNT: u64 = 0x08;
    /// Buffer parameters: size, position, velocity, cone angles, cone orientation,
    /// cone outside volume, minimum distance, maximum distance, and mode.
    pub const PARAMS: u64 = 0x10;
    pub const POS: u64 = 0x14;
    pub const VEL: u64 = 0x20;
    pub const CONE_IN: u64 = 0x2c;
    pub const CONE_OUT: u64 = 0x30;
    pub const CONE_ORIENT: u64 = 0x34;
    pub const CONE_VOL: u64 = 0x40;
    pub const MIN: u64 = 0x44;
    pub const MAX: u64 = 0x48;
    pub const MODE: u64 = 0x4c;
    /// The `IDirectSoundBuffer_Mac`.
    pub const BUFFER: u64 = 0x50;
    /// u8 dirty flags: position/distances, velocity, cone angles, cone orientation, cone
    /// volume, mode.
    pub const DIRTY_POS: u64 = 0x58;
    pub const DIRTY_VEL: u64 = 0x59;
    pub const DIRTY_CONE: u64 = 0x5a;
    pub const DIRTY_ORIENT: u64 = 0x5b;
    pub const DIRTY_CONEVOL: u64 = 0x5c;
    pub const DIRTY_MODE: u64 = 0x5d;
}

/// `IDirectSound3DListener_Mac` fields.
pub mod li {
    /// i32 reference count.
    pub const COUNT: u64 = 0x08;
    /// Listener parameters: size, position, velocity, front,
    /// top, distance, rolloff, and doppler.
    pub const PARAMS: u64 = 0x0c;
    pub const POS: u64 = 0x10;
    pub const VEL: u64 = 0x1c;
    pub const FRONT: u64 = 0x28;
    pub const TOP: u64 = 0x34;
    pub const DISTANCE: u64 = 0x40;
    pub const ROLLOFF: u64 = 0x44;
    pub const DOPPLER: u64 = 0x48;
    /// The `IDirectSound_Mac`.
    pub const DS: u64 = 0x50;
    /// matrix44 (64 bytes): the rotation by the front's XZ angle, then the negated position.
    pub const MATRIX: u64 = 0x58;
    /// u8 flags: distance, doppler, matrix (orientation/position), rolloff, velocity.
    pub const F_DISTANCE: u64 = 0x98;
    pub const F_DOPPLER: u64 = 0x99;
    pub const F_MATRIX: u64 = 0x9a;
    pub const F_ROLLOFF: u64 = 0x9b;
    pub const F_VELOCITY: u64 = 0x9c;
}

fn wvec(s: &mut Snd, a: SndPtr, v: [f32; 3]) {
    for (i, x) in v.iter().enumerate() {
        s.wf32(a + 4 * i as u64, *x);
    }
}

fn rvec(s: &Snd, a: SndPtr) -> [f32; 3] {
    [s.rf32(a), s.rf32(a + 4), s.rf32(a + 8)]
}

/// `IDirectSound3DBuffer_Mac`.
pub struct IDirectSound3DBufferMac;

impl IDirectSound3DBufferMac {
    /// Constructor: reference count 1, size 64, min distance 1, max distance 1e9, marked clean (no pending changes).
    pub fn ctor(s: &mut Snd, this: SndPtr) {
        s.w64(this, VT_3DBUF);
        s.w64(this + b3::COUNT, 1);
        for o in [0x10, 0x40, 0x48, 0x50, 0x38, 0x30, 0x28, 0x20, 0x18] {
            s.w64(this + o, 0);
        }
        s.w32(this + 0x10, 0x40);
        s.w32(this + b3::MIN, 0x3f80_0000);
        s.w32(this + b3::MAX, 0x4e6e_6b28);
        s.w16(this + 0x5c, 0);
        s.w32(this + 0x58, 0);
    }

    /// Exposes no additional interfaces.
    pub fn query_interface(s: &mut Snd, _this: SndPtr, _iid: SndPtr, out: SndPtr) -> i32 {
        s.w64(out, 0);
        E_NOINTERFACE
    }

    /// Reference count, kept as a 64-bit value.
    pub fn add_ref(s: &mut Snd, this: SndPtr) -> u64 {
        let n = s.r64(this + b3::COUNT).wrapping_add(1);
        s.w64(this + b3::COUNT, n);
        n
    }

    /// Releases a reference; at zero the buffer is unregistered and deleted.
    pub fn release(s: &mut Snd, this: SndPtr) -> u64 {
        let n = s.r64(this + b3::COUNT).wrapping_sub(1);
        s.w64(this + b3::COUNT, n);
        if n != 0 {
            return n;
        }
        s.w64(this, VT_3DBUF);
        let b = s.r64(this + b3::BUFFER);
        if b != 0 {
            s.w64(b + buf::BUF3D, 0);
        }
        s.free(this);
        0
    }

    pub fn get_all_parameters(s: &mut Snd, this: SndPtr, p: SndPtr) -> i32 {
        if p == 0 || s.r32(p) != 64 {
            return DSERR_INVALIDPARAM;
        }
        s.memcpy(p, this + b3::PARAMS, 64);
        DS_OK
    }

    pub fn get_cone_angles(s: &mut Snd, this: SndPtr, inside: SndPtr, outside: SndPtr) -> i32 {
        if inside == 0 || outside == 0 {
            return DSERR_INVALIDPARAM;
        }
        let (a, b) = (s.r32(this + b3::CONE_IN), s.r32(this + b3::CONE_OUT));
        s.w32(inside, a);
        s.w32(outside, b);
        DS_OK
    }

    fn get_bytes(s: &mut Snd, this: SndPtr, off: u64, out: SndPtr, n: usize) -> i32 {
        if out == 0 {
            return DSERR_INVALIDPARAM;
        }
        s.memcpy(out, this + off, n);
        DS_OK
    }

    pub fn get_cone_orientation(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::CONE_ORIENT, out, 12)
    }
    pub fn get_cone_outside_volume(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::CONE_VOL, out, 4)
    }
    pub fn get_max_distance(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::MAX, out, 4)
    }
    pub fn get_min_distance(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::MIN, out, 4)
    }
    pub fn get_mode(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::MODE, out, 4)
    }
    pub fn get_position(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::POS, out, 12)
    }
    pub fn get_velocity(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, b3::VEL, out, 12)
    }

    /// Sets all parameters from the given struct, marking every field dirty; `DS3D_IMMEDIATE` (0) applies the changes now.
    pub fn set_all_parameters(s: &mut Snd, this: SndPtr, p: SndPtr, apply: u32) -> i32 {
        if p != 0 && apply <= 1 && s.r32(p) == 64 {
            s.memcpy(this + b3::PARAMS, p, 64);
            s.w16(this + 0x5c, 257);
            s.w32(this + 0x58, 0x0101_0101);
            if apply == 0 {
                Self::mac_update_listener(s, this);
            }
            return DS_OK;
        }
        DSERR_INVALIDPARAM
    }

    pub fn mac_update_listener(s: &mut Snd, this: SndPtr) {
        let b = s.r64(this + b3::BUFFER);
        let d = IDirectSoundBufferMac::mac_get_direct_sound(s, b);
        let l = IDirectSoundMac::mac_get_3d_listener(s, d);
        IDirectSound3DListenerMac::mac_commit_deferred_buffer_settings(s, l, this);
    }

    /// The common tail of the setters: an apply mode above `DS3D_DEFERRED` is invalid; immediate
    /// commits through the listener.
    fn set_tail(s: &mut Snd, this: SndPtr, apply: u32) -> i32 {
        if apply == 0 {
            Self::mac_update_listener(s, this);
        }
        DS_OK
    }

    pub fn set_cone_angles(s: &mut Snd, this: SndPtr, inside: u32, outside: u32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.w32(this + b3::CONE_IN, inside);
        s.w32(this + b3::CONE_OUT, outside);
        s.w8(this + b3::DIRTY_CONE, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_cone_orientation(s: &mut Snd, this: SndPtr, x: f32, y: f32, z: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        wvec(s, this + b3::CONE_ORIENT, [x, y, z]);
        s.w8(this + b3::DIRTY_ORIENT, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_cone_outside_volume(s: &mut Snd, this: SndPtr, vol: i32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.wi32(this + b3::CONE_VOL, vol);
        s.w8(this + b3::DIRTY_CONEVOL, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_max_distance(s: &mut Snd, this: SndPtr, d: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.wf32(this + b3::MAX, d);
        s.w8(this + b3::DIRTY_POS, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_min_distance(s: &mut Snd, this: SndPtr, d: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.wf32(this + b3::MIN, d);
        s.w8(this + b3::DIRTY_POS, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_mode(s: &mut Snd, this: SndPtr, mode: u32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.w32(this + b3::MODE, mode);
        s.w8(this + b3::DIRTY_MODE, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_position(s: &mut Snd, this: SndPtr, x: f32, y: f32, z: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        wvec(s, this + b3::POS, [x, y, z]);
        s.w8(this + b3::DIRTY_POS, 1);
        Self::set_tail(s, this, apply)
    }

    pub fn set_velocity(s: &mut Snd, this: SndPtr, x: f32, y: f32, z: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        wvec(s, this + b3::VEL, [x, y, z]);
        s.w8(this + b3::DIRTY_VEL, 1);
        Self::set_tail(s, this, apply)
    }

    /// Applies the position when it is dirty. Left/right pan multipliers come from the position: fixed values on the axes, otherwise the listener-space XZ angle interpolated between the `G_PAN_TABLE` entries of its quadrant and clamped to 0.4..1. The volume multiplier is `1 / (min(max, dist) / min)` beyond the min distance, clamped to 0..1. The result is handed to the buffer and the dirty flag is cleared.
    pub fn mac_apply_position(s: &mut Snd, this: SndPtr) {
        if s.r8(this + b3::DIRTY_POS) == 0 {
            return;
        }
        let mut x = s.rf32(this + b3::POS);
        let mut z = s.rf32(this + b3::POS + 8);
        let (l, r);
        if x == 0.0 && z == 0.0 {
            (l, r) = (1.0f32, 1.0f32);
        } else {
            let mut pan_scale = 0.0f32;
            if x == 0.0 {
                pan_scale = if 0.0 > z { F03 } else { 1.0 };
            }
            if z == 0.0 {
                (l, r) = if 0.0 > x { (1.0, F04) } else { (F04, 1.0) };
            } else if pan_scale != 0.0 || pan_scale.is_nan() {
                (l, r) = (pan_scale, pan_scale);
            } else {
                let b = s.r64(this + b3::BUFFER);
                let d = IDirectSoundBufferMac::mac_get_direct_sound(s, b);
                let lst = IDirectSoundMac::mac_get_3d_listener(s, d);
                let m: Matrix44 = std::array::from_fn(|i| s.rf32(lst + li::MATRIX + 4 * i as u64));
                let p = rvec(s, this + b3::POS);
                let t = mul_matrix44_vector4(&m, &[p[0], p[1], p[2], 0.0]);
                let zp = t[2] > -0.0;
                let mut q: u32 = if t[0] > -0.0 { u32::from(zp) + 2 } else { 1 + 3 * u32::from(zp) };
                q += 1;
                let mut a = (f64::from(get_xz_angle([t[0], t[1], t[2]])) + HALF_PI).to_f32_lossy();
                while f64::from(a) > TWO_PI {
                    a = (f64::from(a) + MINUS_TWO_PI).to_f32_lossy();
                }
                let dl: u8 = if q == 5 { 0 } else { (q.trunc::<u8>()).wrapping_add(15) };
                let cl = (dl & 0xf) as usize;
                // cl > 3 cannot happen (q is 2..=5); the original's fallback reads garbage.
                let (start, rcx, rax) = (QUADRANT_ANGLE[cl], NEXT_QUADRANT[cl].wrap::<usize>(), cl);
                let tt = (f64::from(a - start) / HALF_PI).to_f32_lossy();
                let (na, nb) = PAN_TABLE[rcx];
                let (ca, cb) = PAN_TABLE[rax];
                let mut ll = (na - ca) * tt + ca;
                if F04 > ll {
                    ll = F04;
                }
                if ll > 1.0 {
                    ll = 1.0;
                }
                let mut rr = (nb - cb) * tt + cb;
                if F04 > rr {
                    rr = F04;
                }
                if rr > 1.0 {
                    rr = 1.0;
                }
                x = s.rf32(this + b3::POS);
                z = s.rf32(this + b3::POS + 8);
                (l, r) = (ll, rr);
            }
        }
        let y = s.rf32(this + b3::POS + 4);
        let min = s.rf32(this + b3::MIN);
        let dist = (z * z + (y * y + x * x)).sqrt();
        let mut v = if min >= dist {
            1.0f32
        } else {
            let max = s.rf32(this + b3::MAX);
            let m = if max < dist { max } else { dist };
            1.0 / (m / min)
        };
        if !(v > 0.0) {
            v = 0.0;
        }
        if v > 1.0 {
            v = 1.0;
        }
        let b = s.r64(this + b3::BUFFER);
        IDirectSoundBufferMac::mac_set_pan_volume_multipliers(s, b, l, r, v);
        s.w8(this + b3::DIRTY_POS, 0);
    }

    pub fn mac_set_buffer(s: &mut Snd, this: SndPtr, b: SndPtr) {
        s.w64(this + b3::BUFFER, b);
    }
}

/// `IDirectSound3DListener_Mac`.
pub struct IDirectSound3DListenerMac;

impl IDirectSound3DListenerMac {
    /// Constructor: reference count 1, size 64, distance factor 1, no flags set.
    pub fn ctor(s: &mut Snd, this: SndPtr) {
        s.w64(this, VT_LISTENER);
        s.w64(this + 8, 0x40_0000_0001);
        s.w64(this + 0x50, 0);
        s.w64(this + 0x40, 0);
        s.w32(this + 0x48, 0);
        for o in [0x38, 0x30, 0x28, 0x20, 0x18, 0x10] {
            s.w64(this + o, 0);
        }
        s.w32(this + li::DISTANCE, 0x3f80_0000);
        s.w32(this + li::F_DISTANCE, 0);
        s.w8(this + li::F_VELOCITY, 0);
    }

    /// Exposes no additional interfaces.
    pub fn query_interface(s: &mut Snd, _this: SndPtr, _iid: SndPtr, out: SndPtr) -> i32 {
        s.w64(out, 0);
        E_NOINTERFACE
    }

    pub fn add_ref(s: &mut Snd, this: SndPtr) -> i32 {
        let n = s.ri32(this + li::COUNT).wrapping_add(1);
        s.wi32(this + li::COUNT, n);
        n
    }

    /// Releases a reference; the listener is deleted at zero, and the owning `DirectSound` keeps a dangling pointer to it.
    pub fn release(s: &mut Snd, this: SndPtr) -> i32 {
        let n = s.ri32(this + li::COUNT).wrapping_sub(1);
        s.wi32(this + li::COUNT, n);
        if n != 0 {
            return n;
        }
        s.free(this);
        0
    }

    pub fn get_all_parameters(s: &mut Snd, this: SndPtr, p: SndPtr) -> i32 {
        if p == 0 || s.r32(p) != 64 {
            return DSERR_INVALIDPARAM;
        }
        s.memcpy(p, this + li::PARAMS, 64);
        DS_OK
    }

    fn get_bytes(s: &mut Snd, this: SndPtr, off: u64, out: SndPtr, n: usize) -> i32 {
        if out == 0 {
            return DSERR_INVALIDPARAM;
        }
        s.memcpy(out, this + off, n);
        DS_OK
    }

    pub fn get_distance_factor(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, li::DISTANCE, out, 4)
    }
    pub fn get_doppler_factor(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, li::DOPPLER, out, 4)
    }
    pub fn get_position(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, li::POS, out, 12)
    }
    pub fn get_rolloff_factor(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, li::ROLLOFF, out, 4)
    }
    pub fn get_velocity(s: &mut Snd, this: SndPtr, out: SndPtr) -> i32 {
        Self::get_bytes(s, this, li::VEL, out, 12)
    }

    pub fn get_orientation(s: &mut Snd, this: SndPtr, front: SndPtr, top: SndPtr) -> i32 {
        if front == 0 || top == 0 {
            return DSERR_INVALIDPARAM;
        }
        s.memcpy(front, this + li::FRONT, 12);
        s.memcpy(top, this + li::TOP, 12);
        DS_OK
    }

    /// Applies every listener parameter from the given struct, committing each one immediately.
    pub fn set_all_parameters(s: &mut Snd, this: SndPtr, p: SndPtr, apply: u32) -> i32 {
        if p != 0 && apply <= 1 && s.r32(p) == 64 {
            s.memcpy(this + 28, p + 0x10, 48);
            let (pos_bits, vel_bits) = (s.r64(p), s.r64(p + 8));
            s.w64(this + 20, vel_bits);
            s.w64(this + 12, pos_bits);
            s.w8(this + li::F_VELOCITY, 1);
            s.w32(this + li::F_DISTANCE, 0x0101_0101);
            if apply == 0 {
                Self::commit_deferred_settings(s, this);
            }
            return DS_OK;
        }
        DSERR_INVALIDPARAM
    }

    /// The flag is set only when deferred; nothing is committed when applied immediately.
    pub fn set_distance_factor(s: &mut Snd, this: SndPtr, f: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.wf32(this + li::DISTANCE, f);
        s.w8(this + li::F_DISTANCE, u8::from(apply != 0));
        DS_OK
    }

    pub fn set_doppler_factor(s: &mut Snd, this: SndPtr, f: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.wf32(this + li::DOPPLER, f);
        s.w8(this + li::F_DOPPLER, u8::from(apply != 0));
        DS_OK
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_orientation(
        s: &mut Snd,
        this: SndPtr,
        fx: f32,
        fy: f32,
        fz: f32,
        tx: f32,
        ty: f32,
        tz: f32,
        apply: u32,
    ) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        wvec(s, this + li::FRONT, [fx, fy, fz]);
        wvec(s, this + li::TOP, [tx, ty, tz]);
        s.w8(this + li::F_MATRIX, 1);
        if apply == 0 {
            Self::mac_create_listener_matrix(s, this);
        }
        DS_OK
    }

    /// Builds the listener matrix as a rotation about Y by the front vector's XZ angle minus pi/2, with the negated position as the fourth row.
    /// Marks every 3D buffer's position as dirty.
    pub fn mac_create_listener_matrix(s: &mut Snd, this: SndPtr) {
        let front = rvec(s, this + li::FRONT);
        let a = get_xz_angle(front);
        // The original's sret local is uninitialized; 'y' writes all of it.
        let mut m: Matrix44 = [0.0; 16];
        rotate_rad_matrix44(&mut m, b'y', (f64::from(a) + MINUS_HALF_PI).to_f32_lossy());
        for (i, v) in m.iter().enumerate() {
            s.wf32(this + li::MATRIX + 4 * i as u64, *v);
        }
        let p = rvec(s, this + li::POS);
        wvec(s, this + 0x88, [-p[0], -p[1], -p[2]]);
        let d = s.r64(this + li::DS);
        let n = IDirectSoundMac::mac_get_sound_buffer_max_count(s, d);
        for i in 0..n {
            let b = IDirectSoundMac::mac_get_sound_buffer(s, d, i);
            if b != 0 {
                let b3d = IDirectSoundBufferMac::mac_get_3d_buffer(s, b);
                if b3d != 0 {
                    s.w8(b3d + b3::DIRTY_POS, 1);
                }
            }
        }
        s.w8(this + li::F_MATRIX, 0);
    }

    pub fn set_position(s: &mut Snd, this: SndPtr, x: f32, y: f32, z: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        wvec(s, this + li::POS, [x, y, z]);
        s.w8(this + li::F_MATRIX, 1);
        if apply == 0 {
            Self::mac_create_listener_matrix(s, this);
        }
        DS_OK
    }

    pub fn set_rolloff_factor(s: &mut Snd, this: SndPtr, f: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        s.wf32(this + li::ROLLOFF, f);
        s.w8(this + li::F_ROLLOFF, u8::from(apply != 0));
        DS_OK
    }

    pub fn set_velocity(s: &mut Snd, this: SndPtr, x: f32, y: f32, z: f32, apply: u32) -> i32 {
        if apply > 1 {
            return DSERR_INVALIDPARAM;
        }
        wvec(s, this + li::VEL, [x, y, z]);
        s.w8(this + li::F_VELOCITY, u8::from(apply != 0));
        DS_OK
    }

    pub fn commit_deferred_settings(s: &mut Snd, this: SndPtr) -> i32 {
        Self::mac_commit_deferred_buffer_settings(s, this, 0);
        DS_OK
    }

    /// Rebuilds the matrix if flagged, clears the other flags, and applies every dirty 3D buffer; the argument is unused.
    pub fn mac_commit_deferred_buffer_settings(s: &mut Snd, this: SndPtr, _b: SndPtr) {
        if s.r8(this + li::F_MATRIX) != 0 {
            Self::mac_create_listener_matrix(s, this);
        }
        for f in [li::F_VELOCITY, li::F_DISTANCE, li::F_DOPPLER, li::F_ROLLOFF] {
            if s.r8(this + f) != 0 {
                s.w8(this + f, 0);
            }
        }
        Self::mac_process_3d_buffers(s, this, 0);
    }

    /// Applies `MacApplyPosition` to every 3D buffer whose position is dirty.
    pub fn mac_process_3d_buffers(s: &mut Snd, this: SndPtr, _b: SndPtr) {
        let d = s.r64(this + li::DS);
        let n = IDirectSoundMac::mac_get_sound_buffer_max_count(s, d);
        for i in 0..n {
            let b = IDirectSoundMac::mac_get_sound_buffer(s, d, i);
            if b != 0 {
                let b3d = IDirectSoundBufferMac::mac_get_3d_buffer(s, b);
                if b3d != 0 && s.r8(b3d + b3::DIRTY_POS) != 0 {
                    IDirectSound3DBufferMac::mac_apply_position(s, b3d);
                }
            }
        }
    }

    pub fn mac_set_direct_sound(s: &mut Snd, this: SndPtr, d: SndPtr) {
        s.w64(this + li::DS, d);
    }
}

#[cfg(test)]
mod tests;
