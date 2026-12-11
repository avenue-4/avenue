//! A decal effect puts one decal on the terrain through a terrain overlay manager (from `SL::TerrainView()`). It animates the decal's size, rotation, alpha, colour and the decal info's 0x10 field along the description's curves.
//! `set_description` draws from the shared RNG two or three times, in sequence.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use ::av_lib::lot_base_texture_occupant::static_random_seed;
use ::av_scene3d::texture_binding::TextureBindingRef as TextureBinding;
use av_api::prelude::ctx;
use av_iface::types::{Matrix3, Transform, Vector2, Vector3};
use av_iface::*;
use framework::class_registry::GuidClock;
use framework::random::Random;

use crate::effects_parser::DecalDescription;

/// Xor applied to the seed of the shared RNG.
pub const RANDOM_SEED_XOR: u32 = 0xac09_c20e;

/// Seeds the RNG once at load, using the local time via [`static_random_seed`].
/// The constants this initializer also sets up are Rust constants placed where their types live, not per file.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    THREAD_STATE.with(|tls| *tls.decal_effect_m_random.borrow_mut() = Some(Random::new(seed).game_static()));
}

/// Access to the shared RNG. Unlike the original game, nothing runs a load-time initializer for it here,
/// so the first use without [`static_init`] seeds it from the system clock (same seed formula, local
/// time at that moment). Previously the first effect of this class panicked.
pub fn with_m_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    THREAD_STATE.with(|tls| {
        let r = &tls.decal_effect_m_random;
        let mut r = r.borrow_mut();
        let clock = framework::class_registry::SystemClock;
        let rng = r.get_or_insert_with(|| {
            Random::new(static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR)).game_static()
        });
        f(rng)
    })
}

/// 1/(2*pi) as f32 bits, used to turn an angle into a fraction of a turn.
const INV_TWO_PI: f32 = f32::from_bits(0x3e22_f983);

/// Minimum life time used by `set_description`.
const MIN_LIFE: f32 = f32::from_bits(0x38d1_b717);

/// Floor used by every curve lookup and by the update loop. It computes `bits((-0.5 + x) + 12582912.0) - 0x4b400000`, and adds one when that value plus one, as an int, is exactly `x`. NaN keeps the lower value.
fn floor_magic(x: f32) -> u32 {
    let bits = ((-0.5f32 + x) + 12_582_912.0f32).to_bits();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001);
    if x == hi.cast_signed().to_f32_lossy() { hi } else { lo }
}

/// One float curve of the description at `t` (inline in Start, `SetTransforms` and Update): one
/// point gives it; otherwise `x = (n - 1) * t`, the point at `floor(x)` and, with a positive
/// fraction, `a + frac * (b - a)` towards the next one. Unlike the original game, an empty curve
/// panics on the index; the original reads before the vector.
fn curve(v: &[f32], t: f32) -> f32 {
    let n1 = (v.len().trunc::<u32>()).wrapping_sub(1);
    if n1 == 0 {
        return v[0];
    }
    let x = n1.to_f32_lossy() * t;
    let i = floor_magic(x);
    let frac = x - i.to_f32_lossy();
    let a = v[i as usize];
    if frac > 0.0 { a + frac * (v[i.wrapping_add(1) as usize] - a) } else { a }
}

/// Colour curve: like [`curve`], but a positive fraction blends `b * frac + a * (1 - frac)` per component.
fn color_curve(v: &[Vector3], t: f32) -> Vector3 {
    let n1 = (v.len().trunc::<u32>()).wrapping_sub(1);
    if n1 == 0 {
        return v[0];
    }
    let x = n1.to_f32_lossy() * t;
    let i = floor_magic(x);
    let frac = x - i.to_f32_lossy();
    if frac > 0.0 {
        let w = 1.0f32 - frac;
        let a = v[i as usize];
        let b = v[i.wrapping_add(1) as usize];
        Vector3::new(b.x * frac + a.x * w, b.y * frac + a.y * w, b.z * frac + w * a.z)
    } else {
        v[i as usize]
    }
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
/// `atan2f`: the `x86_64` libm implementation, emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::atan2f;

/// The identity transform of the constructor and of Init (the leading two bytes zero, rotation
/// identity, translation zero, scale 1.0).
fn identity_transform() -> Transform {
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 { rows: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)] },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

/// The source of the terrain view that `start` uses (`SL::TerrainView()`). Tests supply their own.
pub type TerrainViewSource<'a> = &'a dyn Fn() -> Option<Rc<dyn TerrainViewInterface>>;

/// Decal effect. Its description (`DecalDescription`) holds the flags, texture id, draw mode,
/// life mode, life time, rotation curve, size curve, alpha curve, colour curve, decal info,
/// variances, and the decal info's last two words.
pub struct DecalEffect {
    /// The reference count.
    ref_count: Cell<u32>,
    /// The decal description.
    pub description: RefCell<DecalDescription>,
    /// Plain data; never borrowed across overlay-manager or RNG calls.
    st: RefCell<DecalEffectState>,
    /// A reference-counted texture binding (`SetVoidParams` 6).
    pub texture: RefCell<Option<TextureBinding>>,
    /// A reference-counted handle to the overlay manager.
    pub overlay_manager: RefCell<Option<Rc<dyn OverlayManagerInterface>>>,
}

/// Plain per-effect data of [`DecalEffect`] (no handles).
#[derive(Clone, Debug)]
struct DecalEffectState {
    /// Whether the effect has been started.
    is_started: bool,
    /// The decal of the overlay manager, -1 without one.
    decal_id: i32,
    /// A transform that only the constructor and Init touch.
    transform_a: Transform,
    /// The decal's position (x, z), a two-component vector.
    position: Vector2,
    /// The size, the base of the first float given when the decal is added.
    size: f32,
    /// The rotation in turns, the base of the second float given when the decal is added.
    rotation: f32,
    /// The alpha factor (random, `SetDescription`).
    alpha_scale: f32,
    /// The size factor (random, `SetDescription`).
    size_scale: f32,
    /// The rotation amplitude (random, `SetDescription`).
    rotation_scale: f32,
    /// The factor of the decal info's `f14` field, used with flag 8.
    info_flag8_factor: f32,
    /// The factor of the decal info's `f10` field.
    info_factor: f32,
    /// The alpha (`SetFloatParams` 3).
    alpha: f32,
    /// The size factor of Update (`SetFloatParams` 0x102).
    size_factor: f32,
    /// The position is fixed (`SetFloatParams` 12, flag 0x10): `SetTransforms` does nothing.
    fixed_position: bool,
    /// The effect's age. The constructor leaves it unset (here 0); Start writes it before any Update.
    age: f32,
    /// 1 / life time.
    rate: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<DecalEffectState>();
};

impl Default for DecalEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl DecalEffect {
    /// Creates an effect with reference count and started flag at 0, a default description, no decal, both transforms identity, position (0, 0), size 1, rotation 0, every factor 1.0, the field at 0x158 set to 0, rate 1.0, no texture and no overlay manager.
    pub fn new() -> Self {
        DecalEffect {
            ref_count: Cell::new(0),
            description: RefCell::new(DecalDescription::new()),
            st: RefCell::new(DecalEffectState {
                is_started: false,
                decal_id: -1,
                transform_a: identity_transform(),
                position: Vector2 { x: 0.0, y: 0.0 },
                size: 1.0,
                rotation: 0.0,
                alpha_scale: 1.0,
                size_scale: 1.0,
                rotation_scale: 1.0,
                info_flag8_factor: 1.0,
                info_factor: 1.0,
                alpha: 1.0,
                size_factor: 1.0,
                fixed_position: false,
                age: 0.0,
                rate: 1.0,
            }),
            texture: RefCell::new(None),
            overlay_manager: RefCell::new(None),
        }
    }

    /// Init: not started. A first transform with its 0x01 flag set is reset to identity (flag cleared, its 0x00 field incremented). No decal.
    pub fn init(&self) {
        self.st.borrow_mut().is_started = false;
        {
            let mut st = self.st.borrow_mut();
            let t = &mut st.transform_a;
            if t.flags != 0 {
                let id = identity_transform();
                t.rot = id.rot;
                t.trans_scale = id.trans_scale;
                t.flags = 0;
                t.generation = t.generation.wrapping_add(1);
            }
        }
        self.st.borrow_mut().decal_id = -1;
    }

    /// Shutdown: a started effect is stopped with transition argument 1.
    pub fn shutdown(&self) {
        if !self.st.borrow().is_started {
            return;
        }
        self.stop(VisualEffectTransitionType(1));
    }

    /// Starts a stopped effect. `t` is 0, or 1 with a transition and life mode 3 (mode 2 with a
    /// transition does nothing). Without a view nothing happens. The overlay manager is obtained on
    /// first use, with type `bit 2 | 2`, or only bit 2 when flag 0x40 is set.
    /// The decal is a ring decal (flag 0x20), a decal from a binding, or a decal from a texture id,
    /// placed at the position with size `size * curve(t)` and rotation `rotation + amplitude *
    /// curve(t)`. If creation fails (-1), it stops there.
    /// Then the decal info is set from its first few fields and updated. Flag 2 sets the overlay
    /// flags to 1. The overlay alpha, colour and draw mode are set. The age is `t` and the effect is
    /// started.
    pub fn start_with(&self, transition: VisualEffectTransitionType, terrain_view: TerrainViewSource<'_>) {
        if self.st.borrow().is_started {
            return;
        }
        let mut t = 0.0f32;
        if transition.0 != 0 {
            match self.description.borrow().byte_fd {
                2 => return,
                3 => t = 1.0,
                _ => {}
            }
        }
        let Some(view) = terrain_view() else { return };
        let mut mgr = self.overlay_manager.borrow().clone();
        if mgr.is_none() {
            let flags = self.description.borrow().qword_0.trunc::<u32>();
            let bit2 = (flags & 4) >> 2;
            let ty = if flags & 0x40 == 0 { bit2 | 2 } else { bit2 };
            let m = view.get_overlay_manager(TerrainViewOverlayManagerType(ty));
            // AutoRefCount: AddRef of the new one, Release of the old one (null here).
            *self.overlay_manager.borrow_mut() = m.clone();
            mgr = m;
        }
        drop(view);
        let Some(mgr) = mgr else { return };
        let d = self.description.borrow().clone();
        let flags = d.qword_0.trunc::<u32>();
        let size = self.st.borrow().size * curve(&d.floats_30, t);
        let rotation = self.st.borrow().rotation + self.st.borrow().rotation_scale * curve(&d.floats_18, t);
        let pos = self.st.borrow().position;
        let id = if flags & 0x20 == 0 {
            let tex = self.texture.borrow();
            match tex.as_ref() {
                Some(b) => mgr.add_decal_binding(Some(b), &pos, size, rotation),
                None => mgr.add_decal(d.dword_8, &pos, size, rotation),
            }
        } else {
            mgr.add_ring_decal(d.dword_8, &pos, size, rotation)
        };
        self.st.borrow_mut().decal_id = id;
        if id == -1 {
            return;
        }
        // The original zeroes only the first eight bytes of the stack info; DecalInfo fills it.
        let mut info = OverlayManagerDecalInfo::default();
        mgr.decal_info(id.cast_unsigned(), &mut info);
        self.fill_info_tail(&mut info, &d, t);
        let id = id.cast_unsigned();
        mgr.update_decal_info(id, &info);
        let f = (flags >> 1) & 1;
        if f != 0 {
            mgr.set_overlay_flags(id, f);
        }
        let alpha = {
            let s = self.st.borrow();
            s.alpha_scale * curve(&d.floats_48, t) * s.alpha
        };
        mgr.set_overlay_alpha(id, alpha);
        mgr.set_overlay_color(id, &color_curve(&d.vectors_60, t));
        mgr.set_overlay_draw_mode(id, OverlayManagerDrawMode(d.byte_fc));
        self.st.borrow_mut().age = t;
        self.st.borrow_mut().is_started = true;
    }

    /// The info's trailing fields, set by Start and Update: the first is `info_factor * curve(t)`;
    /// with flag 8 the second is `info_flag8_factor * variance[3]` and the third is the first times
    /// the second, otherwise both 1.0; the last two are taken from the description's values for
    /// them.
    fn fill_info_tail(&self, info: &mut OverlayManagerDecalInfo, d: &DecalDescription, t: f32) {
        let f10 = self.st.borrow().info_factor * curve(&d.floats_78, t);
        info.scale_10 = f10;
        let (f14, f18) = if d.qword_0.trunc::<u32>() & 8 == 0 {
            (1.0f32, 1.0f32)
        } else {
            let s = self.st.borrow().info_flag8_factor * d.rotation[3];
            (s, f10 * s)
        };
        info.scale_14 = f14;
        info.scale_18 = f18;
        info.value_1c = f32::from_bits(d.dword_a0);
        info.flags = d.dword_a4;
    }

    /// Update by `dt`. With a decal: the age grows by `dt` and `t = age * rate`. Life mode 1 keeps only the fraction. Otherwise, past 1, mode 2 stops the effect and the rest stay at 1. Flag 0x40 only sets the alpha.
    /// Otherwise the decal info is updated with the position, size `size * curve(t) * 0x154 factor`, rotation `rotation + amplitude * curve(t)`, the same tail as start, the alpha, and the colour, but only with two or more colours.
    pub fn update(&self, dt: f32) {
        let id = self.st.borrow().decal_id;
        if id == -1 {
            return;
        }
        let age = dt + self.st.borrow().age;
        self.st.borrow_mut().age = age;
        let mut t = age * self.st.borrow().rate;
        let mode = self.description.borrow().byte_fd;
        if mode == 1 {
            let i = floor_magic(t);
            t -= i.cast_signed().to_f32_lossy();
        } else if t > 1.0 {
            if mode == 2 {
                self.stop(VisualEffectTransitionType(0));
                return;
            }
            t = 1.0;
        }
        let d = self.description.borrow().clone();
        let flags = d.qword_0.trunc::<u32>();
        let mgr =
            self.overlay_manager.borrow().clone().expect("overlay manager with a decal (the original reads null)");
        if flags & 0x40 != 0 {
            let alpha = {
                let s = self.st.borrow();
                s.alpha_scale * curve(&d.floats_48, t) * s.alpha
            };
            mgr.set_overlay_alpha(id.cast_unsigned(), alpha);
            return;
        }
        let pos = self.st.borrow().position;
        let mut info = OverlayManagerDecalInfo {
            x: pos.x,
            y: pos.y,
            arg1: self.st.borrow().size * curve(&d.floats_30, t) * self.st.borrow().size_factor,
            arg2: self.st.borrow().rotation + self.st.borrow().rotation_scale * curve(&d.floats_18, t),
            ..Default::default()
        };
        self.fill_info_tail(&mut info, &d, t);
        mgr.update_decal_info(id.cast_unsigned(), &info);
        let (alpha, decal_id) = {
            let s = self.st.borrow();
            (s.alpha_scale * curve(&d.floats_48, t) * s.alpha, s.decal_id)
        };
        mgr.set_overlay_alpha(decal_id.cast_unsigned(), alpha);
        if d.vectors_60.len() >= 2 {
            mgr.set_overlay_color(decal_id.cast_unsigned(), &color_curve(&d.vectors_60, t));
        }
    }

    /// Copies the description (the vectors only when it is a different object) and sets the rate to `1 / max(life, 0.0001)`. Drops the texture and sets the 0x150 and 0x154 factors to 1.0.
    /// Then the shared RNG sets the variance factors: alpha factor `1 ± variance[0]`, size factor `1 ± variance[1]`, and, with a positive variance[2], rotation amplitude `±variance[2]` (else 1.0). The 0x148 and 0x14c factors are 1.0, position is (0, 0), size is the size factor, rotation is 0, and it is not fixed.
    /// Flag 0x10 fixes it at the middle of the city (SizeX/2, SizeZ/2) with size `SizeX`.
    pub fn set_description(&self, desc: &DecalDescription) {
        self.description.borrow_mut().clone_from(desc);
        let life = desc.float_10;
        let m = if life > MIN_LIFE { life } else { MIN_LIFE };
        self.st.borrow_mut().rate = 1.0f32 / m;
        let old = self.texture.borrow_mut().take();
        drop(old);
        self.st.borrow_mut().alpha = 1.0;
        self.st.borrow_mut().size_factor = 1.0;
        let v = desc.rotation;
        let a = f64::from(v[0]);
        let r = with_m_random(|r| r.random_double_range_uniform(1.0 - a, a + 1.0));
        self.st.borrow_mut().alpha_scale = r.to_f32_lossy();
        let s = f64::from(v[1]);
        let r = with_m_random(|r| r.random_double_range_uniform(1.0 - s, s + 1.0));
        let size = r.to_f32_lossy();
        self.st.borrow_mut().size_scale = size;
        let amp = v[2];
        let rotation_scale = if amp > 0.0 {
            with_m_random(|r| r.random_double_range_uniform(f64::from(-amp), f64::from(amp))).to_f32_lossy()
        } else {
            1.0
        };
        self.st.borrow_mut().rotation_scale = rotation_scale;
        self.st.borrow_mut().info_flag8_factor = 1.0;
        self.st.borrow_mut().info_factor = 1.0;
        self.st.borrow_mut().position = Vector2 { x: 0.0, y: 0.0 };
        self.st.borrow_mut().size = size;
        self.st.borrow_mut().rotation = 0.0;
        self.st.borrow_mut().fixed_position = false;
        if desc.qword_0.trunc::<u32>() & 0x10 == 0 {
            return;
        }
        self.st.borrow_mut().fixed_position = true;
        let city = ctx().try_city().expect("SL::spCity (the original reads null)");
        let x = city.size_x() * 0.5;
        let z = city.size_z() * 0.5;
        self.st.borrow_mut().position = Vector2 { x, y: z };
        self.st.borrow_mut().size = city.size_x();
    }
}

impl Drop for DecalEffect {
    /// Releases the overlay manager, then the texture. The description's vectors are dropped last.
    fn drop(&mut self) {
        drop(self.overlay_manager.get_mut().take());
        drop(self.texture.get_mut().take());
    }
}

impl ComponentEffect for DecalEffect {
    /// Starts the effect with the game's terrain view. See [`DecalEffect::start_with`].
    fn start(&self, transition: VisualEffectTransitionType) {
        self.start_with(transition, &crate::effects_manager::sl_terrain_view);
    }

    /// A started effect stops. With a decal, the overlay is removed, the decal is cleared, and the overlay manager is released.
    fn stop(&self, _transition: VisualEffectTransitionType) {
        if !self.st.borrow().is_started {
            return;
        }
        self.st.borrow_mut().is_started = false;
        let id = self.st.borrow().decal_id;
        if id == -1 {
            return;
        }
        let mgr =
            self.overlay_manager.borrow().clone().expect("overlay manager with a decal (the original reads null)");
        mgr.remove_overlay(id.cast_unsigned());
        drop(mgr);
        self.st.borrow_mut().decal_id = -1;
        let old = self.overlay_manager.borrow_mut().take();
        drop(old);
    }

    /// Whether the effect is started.
    fn is_started(&self) -> bool {
        self.st.borrow().is_started
    }

    /// Does nothing with a fixed position. Otherwise a copy of the second transform (with its 0x00 field zeroed) is multiplied by the first. This gives the position (translation x, z), the size `scale * size factor`, and the rotation `atan2f(-m[2][0], m[0][0]) / 2pi`.
    /// With flag 0x40 and a decal: the decal info is set, then the position, size `size * curve(0) * 0x154 factor`, rotation `rotation + amplitude * curve(0)`, and the decal info is updated.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        if self.st.borrow().fixed_position {
            return;
        }
        let mut t = Transform { generation: 0, flags: effect.flags, rot: effect.rot, trans_scale: effect.trans_scale };
        t.mul_assign(source);
        let pos = Vector2 { x: t.trans_scale[0], y: t.trans_scale[2] };
        {
            let mut s = self.st.borrow_mut();
            s.position = pos;
            s.size = t.trans_scale[3] * s.size_scale;
            s.rotation = atan2f(-t.rot.rows[2].x, t.rot.rows[0].x) * INV_TWO_PI;
        }
        let d = self.description.borrow().clone();
        if d.qword_0.trunc::<u32>() & 0x40 == 0 {
            return;
        }
        let id = self.st.borrow().decal_id;
        if id == -1 {
            return;
        }
        let mgr =
            self.overlay_manager.borrow().clone().expect("overlay manager with a decal (the original reads null)");
        let mut info = OverlayManagerDecalInfo::default();
        mgr.decal_info(id.cast_unsigned(), &mut info);
        let (pos, size, size_factor, rotation, rotation_scale, decal_id) = {
            let s = self.st.borrow();
            (s.position, s.size, s.size_factor, s.rotation, s.rotation_scale, s.decal_id)
        };
        info.x = pos.x;
        info.y = pos.y;
        info.arg1 = size * curve(&d.floats_30, 0.0) * size_factor;
        info.arg2 = rotation + rotation_scale * curve(&d.floats_18, 0.0);
        mgr.update_decal_info(decal_id.cast_unsigned(), &info);
    }

    /// Does nothing.
    fn apply_effect(&self, _seconds: f32) {}

    /// Parameter 3 sets the 0x150 factor from `values[0]`. Parameter 0x102 sets the 0x154 factor from `values[1]`.
    /// Parameter 12 takes a rectangle `(x0, z0, x1, z1)`: position `(x0 + x1) * 8` and `(z0 + z1) * 8`, size `16 * (x1 - x0)`, rotation 0, 0x14c factor `(z1 - z0) / (x1 - x0)`. With flag 8, the 0x148 factor is `x1 - x0` and the position is fixed.
    /// Any other parameter returns false.
    fn set_float_params(&self, param_id: VisualEffectParamType, values: &[f32]) -> bool {
        match param_id.0 {
            3 => {
                self.st.borrow_mut().alpha = values[0];
                true
            }
            0x102 => {
                self.st.borrow_mut().size_factor = values[1];
                true
            }
            12 => {
                let x = (values[0] + values[2]) * 8.0;
                let z = (values[1] + values[3]) * 8.0;
                self.st.borrow_mut().position = Vector2 { x, y: z };
                let w = values[2] - values[0];
                let h = values[3] - values[1];
                self.st.borrow_mut().size = 16.0 * w;
                self.st.borrow_mut().rotation = 0.0;
                self.st.borrow_mut().info_factor = h / w;
                if self.description.borrow().qword_0.trunc::<u32>() & 8 != 0 {
                    self.st.borrow_mut().info_flag8_factor = w;
                }
                self.st.borrow_mut().fixed_position = true;
                true
            }
            _ => false,
        }
    }

    /// Parameter 6 assigns the texture binding from `values[0]`. Assigning the same binding does nothing. Otherwise the new binding is retained and the old one released. Any other parameter returns false.
    /// Convention: `values[0]` is null or points to a live `av_scene3d` `TextureBindingRef` handle.
    fn set_void_params(&self, param_id: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        if param_id.0 != 6 {
            return false;
        }
        // SAFETY: the convention above.
        let new = unsafe { (values[0] as *const TextureBinding).as_ref() };
        let same = match (self.texture.borrow().as_ref(), new) {
            (Some(a), Some(b)) => a == b,
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.texture.replace(new.cloned());
            drop(old);
        }
        true
    }

    /// Adds a reference: increments the count at offset 0x08.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Releases a reference: decrements the count. At zero the effect destroys itself and returns 0. The memory belongs to the owner's `Rc`.
    fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync_and_defaults() {
        fn ok<T: Send + Sync>() {}
        ok::<DecalEffectState>();
        let e = DecalEffect::new();
        let st = e.st.borrow();
        assert!(!st.is_started && !st.fixed_position);
        assert_eq!(st.decal_id, -1);
        assert_eq!((st.size, st.rate, st.alpha), (1.0, 1.0, 1.0));
    }
}

#[cfg(test)]
mod tests_set_transforms {
    use super::*;

    /// Behaviour: `set_transforms` updates position, size and rotation in one borrow. Why: reading
    /// `size_scale` while the same statement held a mutable borrow panicked with `already borrowed`.
    #[test]
    fn set_transforms_does_not_double_borrow() {
        let e = DecalEffect::new();
        e.st.borrow_mut().size_scale = 2.0;
        let mut t = identity_transform();
        t.trans_scale = [3.0, 0.0, 5.0, 4.0];
        e.set_transforms(&identity_transform(), &t);
        let s = e.st.borrow();
        assert_eq!((s.position.x, s.position.y), (3.0, 5.0));
        assert_eq!(s.size, 8.0);
    }
}

#[cfg(test)]
mod tests_b0349 {
    //! B0349: once the shipped effects loaded, the first decal (the network tool's cell outline) panicked on the RNG. Only load-time static initializers set that RNG, and nothing in the game ran them.

    /// Behaviour: the three effect RNGs are usable on a thread where no `static_init` ran. Why: the
    /// original's mRandom exists from image load, before any effect is created.
    #[test]
    fn effect_rngs_exist_before_any_static_init() {
        std::thread::spawn(|| {
            let d = super::with_m_random(framework::random::Random::random_uint32_uniform_raw);
            let b = crate::brush_effect::with_m_random(framework::random::Random::random_uint32_uniform_raw);
            let p = crate::dynamic_particle_effect::with_m_random(framework::random::Random::random_uint32_uniform_raw);
            let _ = (d, b, p);
        })
        .join()
        .expect("mRandom used before static_init");
    }
}
