//! The three emanation models share one 80-byte layout: a vtable for the hit-sem face at offset 0, a vtable for the init/shutdown face at offset 8, a reference count at 16, the name string at 24 (its heap buffer is freed by the destructors), an id at 64, and an object the model holds at 72, which is released in Shutdown and in the destructor.
//! Releasing the last reference calls the deleting destructor and returns 0; the memory belongs to the owning `Rc`, so only the return value is kept.
//! [`InitShutdown`] is local to this crate and has only the two slots the semantic manager calls. The hit-sem slots are inherent methods that `IHitSem` forwards to.
//! The semantic manager's default sems are the sound crate's `IHitSem`. Their reference counting is a no-op that returns 1, so no count is kept. The hit manager is the [`HitSemService`] seam over the sound crate's `HitMan`. The models also implement the sound crate's `IHitSem`, the interface `HitMan` drives them through.

use std::cell::RefCell;
use std::rc::Rc;

use av_api::audio::HitSemInterface;
use av_iface::Object;
use framework::EngineString;
use sound::SndRegisterSet;
use sound::hitman::hitman::HitMan;
use sound::hitman::sem::{HitSemInterface as HitSem, SEM_2D_DEFAULT, SEM_3D_DEFAULT};

use crate::audio_sound_manager::{AudioSoundManager, sfx};

/// Interface ID for the hit-sem interface, which is the subobject at offset 0.
pub const IID_I_HIT_SEM: u32 = 0xddcf3bd7;
/// Class ID of the semantic manager.
pub const CLSID_AUDIO_SEM_MANAGER: u32 = 0xaa355871;
/// Id of the 3D effects emanation model.
pub const SEM_3D_EFFECTS: u32 = 0x0a63a543;

/// The framework's init/shutdown interface, with Init and Shutdown.
pub use framework::init_shutdown::{IID_IGZ_INIT_SHUTDOWN, InitShutdown};

/// Release of the emanation models and the `SemManager`: `cmpl $1; jne dec`: at 1 it deletes and
/// returns 0 (the count stays 1 in the port: the `Rc` owns the memory); otherwise decrements
/// (0 wraps to -1, as the `decl`). Kept as a real count (observable): the fixtures record these
/// counts, so the AddRef/Release calls on the models and the manager stay `framework::refcount::`.
fn release_eq1(count: &mut i32) -> u32 {
    if *count == 1 {
        return 0;
    }
    *count = count.wrapping_sub(1);
    count.cast_unsigned()
}

/// The plain-data state of an emanation model.
struct ModelState {
    /// The reference count.
    ref_count: i32,
    /// The name, as a string.
    name: EngineString,
    /// A numeric identifier.
    id: u32,
}

/// The plain-data state of the semantic manager.
#[derive(Clone, Copy, Default)]
struct SemManagerState {
    /// The reference count.
    ref_count: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ModelState>();
    ok::<SemManagerState>();
};

/// `ConfigureChannel`: `dst->SetRegisterVal(id, src->GetRegisterVal(id), true)`
/// for each id, in order.
fn copy_registers(src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet, ids: &[i32]) {
    for &id in ids {
        let v = src.get_register_val(id);
        dst.set_register_val(id, v, true);
    }
}

use framework::x86::cvttss2si as cvtt32;

// Single-precision sine, used to compute the pan in the 3D effects volume update.
use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86_libm::sinf as libm_sinf;

/// The six position registers (32, 33, 34, 64, 65, 66) the 3D models copy first:
/// `dst->SetRegisterVal(id, src->GetRegisterVal(id), true)`, in order.
fn copy_position_registers(src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) {
    copy_registers(src, dst, &[32, 33, 34, 64, 65, 66]);
}

/// Sets the sound manager held at offset 72 to the sound manager singleton. Takes a reference on the new one and releases the old one, and does nothing if it is the same object.
/// Returns true when the sound manager reference is set.
fn init_sound_manager(f48: &RefCell<Option<Rc<AudioSoundManager>>>) -> bool {
    let new_mgr = sfx::sound_manager();
    let old_mgr = f48.borrow().clone();
    let same = match (&old_mgr, &new_mgr) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if same {
        return new_mgr.is_some();
    }
    if let Some(v) = &new_mgr {
        framework::refcount::add_ref(&**v); // Adds a reference to the sound manager.
    }
    *f48.borrow_mut() = new_mgr;
    if let Some(v) = old_mgr {
        framework::refcount::release(&*v); // Releases the previous sound manager reference.
    }
    f48.borrow().is_some()
}

/// Returns the master volume of the sound manager held by the model, or 0 when there is none.
fn master_volume(f48: &RefCell<Option<Rc<AudioSoundManager>>>) -> u32 {
    let Some(sm) = f48.borrow().clone() else { return 0 };
    sm.get_master_volume().cast_unsigned()
}

/// The view utilities the 3D effects volume update reads, which supply the viewport size.
/// The interface crate has no matching slot, so the application installs this seam with [`set_view_utilities`].
pub trait EmanationViewUtilities {
    /// The viewport width and height.
    fn viewport_size(&self) -> [i32; 2];
    /// Projects the point in place into 2D viewport coordinates.
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]);
}

thread_local! {
    static VIEW_UTILITIES: RefCell<Option<Rc<dyn EmanationViewUtilities>>> = const { RefCell::new(None) };
}

/// Installs (or clears: `SL::spViewUtilities` null) the view the 3D effects model projects with.
pub fn set_view_utilities(v: Option<Rc<dyn EmanationViewUtilities>>) {
    let old = VIEW_UTILITIES.with(|x| std::mem::replace(&mut *x.borrow_mut(), v));
    drop(old);
}

fn view_utilities() -> Option<Rc<dyn EmanationViewUtilities>> {
    VIEW_UTILITIES.with(|x| x.borrow().clone())
}

macro_rules! emanation_model {
    ($name:ident, $cname:literal) => {
        #[doc = concat!($cname, " (sizeof 0x50).")]
        pub struct $name {
            /// Reference count, name and id; never borrowed across a call out of this object.
            st: RefCell<ModelState>,
            /// The sound manager (Init; released in Shutdown and in the destructor).
            pub f48: RefCell<Option<Rc<AudioSoundManager>>>,
        }

        impl $name {
            /// Returns an empty object with a zero count, an empty name and no sound manager. The semantic manager's init fills in the rest.
            pub fn blank() -> Rc<Self> {
                Self::named("", 0)
            }

            /// Builds an object with a zero count, the given name and id, and no sound manager.
            pub fn named(name: &str, id: u32) -> Rc<Self> {
                Rc::new(Self {
                    st: RefCell::new(ModelState { ref_count: 0, name: EngineString::from(name), id }),
                    f48: RefCell::new(None),
                })
            }

            #[doc = concat!($cname, "::GetId() const: +0x40.")]
            pub fn get_id(&self) -> u32 {
                self.st.borrow().id
            }

            #[doc = concat!($cname, "::GetName(cIGZString&) const: `out.Copy(this+0x18)` (cIGZString slot 16 +0x80); true.")]
            pub fn get_name(&self, out: &mut EngineString) -> bool {
                out.copy_from(&self.st.borrow().name);
                true
            }

            #[doc = concat!($cname, "::Shutdown(): with +0x48 set, nulls it and Releases it; true.")]
            pub fn shutdown(&self) -> bool {
                let v = self.f48.borrow_mut().take();
                if let Some(v) = v {
                    framework::refcount::release(&*v); // Releases the held object during the 3D model's shutdown.
                }
                true
            }
        }

        #[doc = concat!($cname, "::~", $cname, "(): Release of +0x48 when set; the cRZString frees itself.")]
        impl Drop for $name {
            fn drop(&mut self) {
                if let Some(v) = self.f48.get_mut().take() {
                    framework::refcount::release(&*v); // Releases the held object during the semantic manager's shutdown.
                }
            }
        }

        impl Object for $name {
            // The interface lookup: 1 and 0xddcf3bd7 give this, 0x89e51472 gives this+8 (with AddRef);
            // else false. Faces: tools/sc4skel.py AudioEmanationModel2D --faces (the three
            // models share the table).
            framework::interfaces! { $name {
                dyn Object,
                dyn HitSemInterface,
                dyn InitShutdown,
            } }
            // AddRef / Release / RefCount kept as written: they do more than count (a forward
            // to a base, a last-release action, a fake that logs the call)
            fn count_op(&self, op: framework::refcount::Op) -> u32 {
                match op {
                    framework::refcount::Op::AddRef => {
                        let mut st = self.st.borrow_mut();
                        st.ref_count = st.ref_count.wrapping_add(1);
                        st.ref_count.cast_unsigned()
                    }
                    framework::refcount::Op::Release => {
                        release_eq1(&mut self.st.borrow_mut().ref_count)
                    }
                    framework::refcount::Op::Get => {
                        self.st.borrow().ref_count.cast_unsigned()
                    }
                }
            }
        }

        impl HitSemInterface for $name {
            #[doc = concat!($cname, "::GetId() const")]
            fn get_id(&self) -> i32 {
                $name::get_id(self).cast_signed()
            }
            #[doc = concat!($cname, "::GetName(cIGZString&) const")]
            fn get_name(&self, out: &mut EngineString) -> bool {
                $name::get_name(self, out)
            }
            /// UpdateVolPan(SndRegisterSet*, SndRegisterSet*) const: the original
            /// dereferences both registers unchecked.
            fn update_vol_pan(&self, src: Option<&Rc<dyn SndRegisterSet>>, dst: Option<&Rc<dyn SndRegisterSet>>) -> bool {
                $name::update_vol_pan(
                    self,
                    &**src.expect("null source register set (the original dereferences it)"),
                    &**dst.expect("null destination register set (the original dereferences it)"),
                )
            }
            /// ConfigureChannel(SndRegisterSet*, SndRegisterSet*) const: the original
            /// dereferences both registers unchecked.
            fn configure_channel(&self, src: Option<&Rc<dyn SndRegisterSet>>, dst: Option<&Rc<dyn SndRegisterSet>>) -> bool {
                $name::configure_channel(
                    self,
                    &**src.expect("null source register set (the original dereferences it)"),
                    &**dst.expect("null destination register set (the original dereferences it)"),
                )
            }
            fn init(&self) -> bool {
                $name::init(self)
            }
            fn shutdown(&self) -> bool {
                $name::shutdown(self)
            }
        }

        impl InitShutdown for $name {
            fn init(&self) -> bool {
                $name::init(self)
            }
            fn shutdown(&self) -> bool {
                $name::shutdown(self)
            }
        }

        /// The cIHitSem face `HitMan` calls (the sound crate's view of the same slots).
        impl HitSem for $name {
            fn get_id(&self) -> u32 {
                $name::get_id(self)
            }
            fn get_name(&self) -> String {
                self.st.borrow().name.to_string()
            }
            fn update_vol_pan(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool {
                $name::update_vol_pan(self, &**src, &**dst)
            }
            fn configure_channel(&self, src: &Rc<dyn SndRegisterSet>, dst: &Rc<dyn SndRegisterSet>) -> bool {
                $name::configure_channel(self, &**src, &**dst)
            }
        }
    };
}

emanation_model!(SC4AudioEmanationModel2D, "cSC4AudioEmanationModel2D");
emanation_model!(SC4AudioEmanationModel3D, "cSC4AudioEmanationModel3D");
emanation_model!(SC4AudioEmanationModel3DEffects, "cSC4AudioEmanationModel3DEffects");

impl SC4AudioEmanationModel2D {
    /// Initialises the 2D model; see [`init_sound_manager`].
    pub fn init(&self) -> bool {
        init_sound_manager(&self.f48)
    }

    /// Computes the volume as the master volume times register 21 times register 20, divided by 1024 and then shifted right by 10. Writes it to register 12 of `src` and register 21 of `dst`.
    /// Copies register 22 from `src` to `dst`. Returns true.
    pub fn update_vol_pan(&self, src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) -> bool {
        let reg22 = src.get_register_val(22);
        let reg21 = src.get_register_val(21);
        let reg20 = src.get_register_val(20);
        let unsigned_vol = (reg21.wrapping_mul(reg20) / 1024).cast_unsigned();
        let volume = (master_volume(&self.f48).wrapping_mul(unsigned_vol) >> 10).cast_signed();
        src.set_register_val(12, volume, true);
        dst.set_register_val(22, reg22, true);
        dst.set_register_val(21, volume, false);
        true
    }
    /// Copies registers 19, 25, 26, 27, 35, 36, 37, 38 and 51 from `src` to `dst`. Returns true.
    pub fn configure_channel(&self, src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) -> bool {
        copy_registers(src, dst, &[19, 25, 26, 27, 35, 36, 37, 38, 51]);
        true
    }
}

impl SC4AudioEmanationModel3D {
    /// Initialises the 3D model; see [`init_sound_manager`].
    pub fn init(&self) -> bool {
        init_sound_manager(&self.f48)
    }

    /// Copies the position registers. Sets the distances in registers 30 and 31 from register 56: a percentage of the fourth zoom distance, with the second value 16 times the first.
    /// Then computes the volume as the 2D model does. Returns the result of the last register write.
    pub fn update_vol_pan(&self, src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) -> bool {
        copy_position_registers(src, dst);
        let percent = src.get_register_val(56).cast_unsigned();
        let zoom4 = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.af_zoom_distances))[4];
        let radius = percent.to_f32_lossy() / 100.0f32 * zoom4;
        let dist1 = cvtt32(radius);
        let dist2 = radius * 16.0f32;
        dst.set_register_val(30, dist1, true);
        dst.set_register_val(31, cvtt32(dist2), true);
        let reg21 = src.get_register_val(21);
        let reg20 = src.get_register_val(20);
        let product = (reg21.wrapping_mul(reg20) / 1024).cast_unsigned();
        let volume = (master_volume(&self.f48).wrapping_mul(product) >> 10).cast_signed();
        src.set_register_val(12, volume, true);
        dst.set_register_val(21, volume, false)
    }
    /// Sets register 28 of `dst` to 1, then copies registers 29, 19, 25, 26, 27, 35, 36, 37, 38, 51, 30 and 31 from `src`. Returns true.
    pub fn configure_channel(&self, src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) -> bool {
        dst.set_register_val(28, 1, true);
        copy_registers(src, dst, &[29, 19, 25, 26, 27, 35, 36, 37, 38, 51, 30, 31]);
        true
    }
}

impl SC4AudioEmanationModel3DEffects {
    /// Initialises the 3D effects model; see [`init_sound_manager`].
    pub fn init(&self) -> bool {
        init_sound_manager(&self.f48)
    }

    /// Copies the position registers. Without the view utilities it returns false.
    /// Otherwise it projects the source position into the viewport. The projected x gives the pan, computed as sin(x × π / 1024) × 512, mirrored past π/2 and clamped to 0..1024, and written to register 22 of `dst`.
    /// A distance attenuation is applied to the volume. It is 1024 within (width + height) / 2 × register 56 / 100 pixels of the viewport centre. Beyond that it is 1024 divided by distance over that radius.
    /// Returns the result of the last register write.
    pub fn update_vol_pan(&self, src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) -> bool {
        copy_position_registers(src, dst);
        let percent = src.get_register_val(56).cast_unsigned();
        let mut l68 = [0f32; 3];
        l68[0] = src.get_register_val(32).to_f32_lossy();
        l68[1] = src.get_register_val(33).to_f32_lossy();
        l68[2] = src.get_register_val(34).to_f32_lossy();
        let Some(vu) = view_utilities() else { return false };
        let scale = percent.to_f32_lossy() / 100.0f32;
        vu.project_point_to_viewport_coordinates_2d(&mut l68);
        let view_x = cvtt32(l68[0]);
        let view_y = cvtt32(l68[1]);
        let [view_w, view_h] = vu.viewport_size();
        let center_x = view_w / 2;
        let dy = view_y.wrapping_sub(view_h / 2);
        let dx = view_x.wrapping_sub(center_x);
        let radius = view_h.wrapping_add(view_w).to_f32_lossy() * 0.5f32 * scale;
        let dist = (dx.wrapping_mul(dx).wrapping_add(dy.wrapping_mul(dy)).to_f32_lossy()).sqrt();
        let atten = if dist > radius { cvtt32(1024.0f32 / (dist / radius)) } else { 1024 };
        let angle = view_x.to_f32_lossy() * 3.1415927f32 * 0.0009765625f32;
        let sin_val = libm_sinf(angle) * 512.0f32;
        let mirrored = 1024.0f32 - sin_val;
        let pan = if 1.5707964f32 < angle { mirrored } else { sin_val };
        let pan_int = cvtt32(pan);
        let pan_clamped = if pan_int < 1025 { pan_int } else { 1024 };
        dst.set_register_val(22, if pan_int <= 0 { 0 } else { pan_clamped }, true);
        let reg21 = src.get_register_val(21);
        let reg20 = src.get_register_val(20);
        let combined = (reg21.wrapping_mul(reg20) / 1024).wrapping_mul(atten) / 1024;
        let volume = (master_volume(&self.f48).wrapping_mul(combined.cast_unsigned()) >> 10).cast_signed();
        src.set_register_val(12, volume, true);
        dst.set_register_val(21, volume, false)
    }
    /// Same as the 3D model's version, except that register 28 of `dst` is first set to 0.
    pub fn configure_channel(&self, src: &dyn SndRegisterSet, dst: &dyn SndRegisterSet) -> bool {
        dst.set_register_val(28, 0, true);
        copy_registers(src, dst, &[29, 19, 25, 26, 27, 35, 36, 37, 38, 51, 30, 31]);
        true
    }
}

/// The hit manager the `SemManager` keeps in `sem_service` (obtained in Init):
/// the three methods Init and Shutdown call.
pub trait HitSemService: Object {
    /// Looks up a sem by its id.
    fn get_sem(&self, id: u32) -> Option<Rc<dyn HitSem>>;
    /// Registers a sem.
    fn register_sem(&self, sem: Rc<dyn HitSem>) -> bool;
    /// Removes a sem by its id.
    fn remove_sem(&self, id: u32) -> bool;
}

impl HitSemService for HitMan {
    fn get_sem(&self, id: u32) -> Option<Rc<dyn HitSem>> {
        HitMan::get_sem(self, id)
    }
    fn register_sem(&self, sem: Rc<dyn HitSem>) -> bool {
        HitMan::register_sem(self, sem)
    }
    fn remove_sem(&self, id: u32) -> bool {
        HitMan::remove_sem(self, id)
    }
}

/// AudioSemManager (sizeof 0x40).
pub struct AudioSemManager {
    /// The reference count; never borrowed across a call out of this object.
    st: RefCell<SemManagerState>,
    /// The 2D emanation model.
    pub emanation_2d: RefCell<Option<Rc<dyn InitShutdown>>>,
    /// `HitMan`'s default 2D sem (0x7dcded2d), put back by Shutdown
    pub default_sem_2d: RefCell<Option<Rc<dyn HitSem>>>,
    /// The 3D emanation model.
    pub emanation_3d: RefCell<Option<Rc<dyn InitShutdown>>>,
    /// `HitMan`'s default 3D sem (0x7dcded3d), put back by Shutdown
    pub default_sem_3d: RefCell<Option<Rc<dyn HitSem>>>,
    /// The 3D effects emanation model.
    pub emanation_3d_fx: RefCell<Option<Rc<dyn InitShutdown>>>,
    /// The hit manager.
    pub sem_service: RefCell<Option<Rc<dyn HitSemService>>>,
}

impl AudioSemManager {
    /// Allocates a 64-byte semantic manager with a count of 0 and its fields zeroed.
    pub fn create() -> Rc<Self> {
        Rc::new(Self {
            st: RefCell::new(SemManagerState::default()),
            emanation_2d: RefCell::new(None),
            default_sem_2d: RefCell::new(None),
            emanation_3d: RefCell::new(None),
            default_sem_3d: RefCell::new(None),
            emanation_3d_fx: RefCell::new(None),
            sem_service: RefCell::new(None),
        })
    }

    /// Initialises the semantic manager against the framework's hit manager; see [`Self::init_with`]. Returns false when no hit manager is available.
    pub fn init(&self) -> bool {
        match sound::hitman::hm() {
            Some(hm) => self.init_with(hm),
            None => false,
        }
    }

    /// Stores the hit manager and takes its default sems with ids 0x7dcded2d and 0x7dcded3d. Returns false if either is missing.
    /// Then creates three models, each stored, queried for the init/shutdown interface and initialised. Returns false on any failure. They are "2D SC4K" (id 0x7dcded2d), "3D SC4K" (id 0x7dcded3d) and "3DEffect" (id 0x0a63a543).
    /// Finally registers and removes sems in this fixed order: register 3D effects, remove the 2D default, register 2D, remove the 3D default, register 3D. Returns true.
    #[allow(clippy::needless_pass_by_value, reason = "callers hand the service over by value")]
    pub fn init_with(&self, svc: Rc<dyn HitSemService>) -> bool {
        let same = self.sem_service.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, &svc));
        if !same {
            framework::refcount::add_ref(&*svc); // Takes a reference on the hit manager service.
            if let Some(old) = self.sem_service.replace(Some(svc.clone())) {
                framework::refcount::release(&*old); // Releases the previous hit manager reference.
            }
        }
        *self.default_sem_2d.borrow_mut() = svc.get_sem(SEM_2D_DEFAULT);
        if self.default_sem_2d.borrow().is_none() {
            return false;
        }
        *self.default_sem_3d.borrow_mut() = svc.get_sem(SEM_3D_DEFAULT);
        if self.default_sem_3d.borrow().is_none() {
            return false;
        }
        let mut l48: Option<Rc<dyn InitShutdown>> = None;
        let m2d = SC4AudioEmanationModel2D::named("2D SC4K", SEM_2D_DEFAULT);
        let ok = Self::install_model(&self.emanation_2d, m2d.clone(), &mut l48);
        let m3d = SC4AudioEmanationModel3D::named("3D SC4K", SEM_3D_DEFAULT);
        let ok = ok && Self::install_model(&self.emanation_3d, m3d.clone(), &mut l48);
        let fx = SC4AudioEmanationModel3DEffects::named("3DEffect", SEM_3D_EFFECTS);
        let ok = ok && Self::install_model(&self.emanation_3d_fx, fx.clone(), &mut l48);
        if ok {
            svc.register_sem(fx);
            svc.remove_sem(SEM_2D_DEFAULT);
            svc.register_sem(m2d);
            svc.remove_sem(SEM_3D_DEFAULT);
            svc.register_sem(m3d);
        }
        if let Some(v) = l48 {
            framework::refcount::release(&*v); // Releases the temporary interface reference.
        }
        ok
    }

    /// Stores one model: sets it with a count of 1, releasing the previous one, and releases the previous temporary interface reference.
    /// Keeps the model in the temporary and initialises it. Returns false when the init fails.
    fn install_model(
        slot: &RefCell<Option<Rc<dyn InitShutdown>>>,
        model: Rc<dyn InitShutdown>,
        l48: &mut Option<Rc<dyn InitShutdown>>,
    ) -> bool {
        framework::refcount::add_ref(&*model); // the stored count starts at 1
        if let Some(old) = slot.replace(Some(model.clone())) {
            framework::refcount::release(&*old); // Releases the previous temporary interface reference.
        }
        if let Some(old) = l48.take() {
            framework::refcount::release(&*old); // Releases the previous temporary interface reference.
        }
        *l48 = Some(model);
        l48.as_ref().is_some_and(|s| s.init())
    }

    /// Shuts the semantic manager down. Without a hit manager (Init never ran or found none) the sem calls are skipped, but the models are still shut down.
    /// The temporary interface reference is released before each reuse and once at the end. The models are unregistered, and the hit manager's default sems with ids 0x7dcded2d, 0x7dcded3d and 0x0a63a543 are restored.
    /// A null default sem, left by a failed Init, is skipped rather than registered.
    pub fn shutdown(&self) -> bool {
        let svc = self.sem_service.borrow().clone();
        if let Some(svc) = svc {
            let hit_sem = self.default_sem_2d.borrow().clone();
            svc.remove_sem(SEM_2D_DEFAULT);
            if let Some(v) = hit_sem {
                svc.register_sem(v);
            }
            let hit_sem_3d = self.default_sem_3d.borrow().clone();
            svc.remove_sem(SEM_3D_DEFAULT);
            if let Some(v) = hit_sem_3d {
                svc.register_sem(v);
            }
            svc.remove_sem(SEM_3D_EFFECTS);
        }
        let mut l40: Option<Rc<dyn InitShutdown>> = None;
        for slot in [&self.emanation_2d, &self.emanation_3d, &self.emanation_3d_fx] {
            let cur = slot.borrow().clone();
            let Some(m) = cur else { continue };
            if let Some(old) = l40.take() {
                framework::refcount::release(&*old); // Releases the previous temporary interface reference.
            }
            l40 = Some(m);
            if let Some(s) = &l40 {
                s.shutdown();
            }
            if let Some(v) = slot.borrow_mut().take() {
                framework::refcount::release(&*v); // Releases the temporary interface reference.
            }
        }
        // `f18` / `f28`: HitMan's member sems (Release returns 1, nothing to count).
        self.default_sem_2d.borrow_mut().take();
        self.default_sem_3d.borrow_mut().take();
        if let Some(v) = self.sem_service.borrow_mut().take() {
            framework::refcount::release(&*v); // Releases the temporary interface reference.
        }
        if let Some(v) = l40 {
            framework::refcount::release(&*v); // Releases the temporary interface reference.
        }
        true
    }
}

/// Releases each held object that is set, in this order: the hit manager, then the fields at offsets 48, 40, 32, 24 and 16.
impl Drop for AudioSemManager {
    fn drop(&mut self) {
        if let Some(v) = self.sem_service.get_mut().take() {
            framework::refcount::release(&*v); // Releases the held object during the semantic manager's shutdown.
        }
        // `f28` / `f18` are HitMan's member sems (Release returns 1): dropped with the fields.
        for f in [&mut self.emanation_3d_fx, &mut self.emanation_3d, &mut self.emanation_2d] {
            if let Some(v) = f.get_mut().take() {
                framework::refcount::release(&*v); // Releases the reference held during shutdown.
            }
        }
    }
}

impl Object for AudioSemManager {
    // Interface query: the ID `1` and the manager's own ID return this object with its reference count incremented; any other ID returns false.
    // The manager's own ID selects its concrete face.
    framework::interfaces! { AudioSemManager {
        dyn Object,
        struct AudioSemManager,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count.
            framework::refcount::Op::AddRef => {
                let mut st = self.st.borrow_mut();
                st.ref_count = st.ref_count.wrapping_add(1);
                let n = st.ref_count;
                n.cast_unsigned()
            }
            // Decrements the reference count; see `release_eq1`.
            framework::refcount::Op::Release => release_eq1(&mut self.st.borrow_mut().ref_count),
            framework::refcount::Op::Get => self.st.borrow().ref_count.cast_unsigned(),
        }
    }
}

/// The manager's own ID serves as the concrete face of the class.
impl framework::object::InterfaceId for AudioSemManager {
    const IID: u32 = CLSID_AUDIO_SEM_MANAGER;
}
framework::role_slot!(AudioSemManager);

#[cfg(test)]
mod sem_manager_tests {
    use std::collections::BTreeMap;

    use sound::hitman::sem::{HitSem2dDefault, HitSem3dDefault};

    use super::*;
    use crate::audio_com_director::get_audio_com_director;

    /// A register set over a map (the track / channel registers the sems read and write).
    #[derive(Default)]
    struct Regs(RefCell<BTreeMap<i32, i32>>);

    impl Object for Regs {
        framework::interfaces! { Regs {
            dyn Object,
            dyn SndRegisterSet,
        } }
    }

    impl SndRegisterSet for Regs {
        fn set_register_val(&self, id: i32, value: i32, _no_notify: bool) -> bool {
            self.0.borrow_mut().insert(id, value);
            true
        }
        fn get_register_val(&self, id: i32) -> i32 {
            self.0.borrow().get(&id).copied().unwrap_or(0)
        }
        fn clear_register_val(&self, id: i32, _no_notify: bool) {
            self.0.borrow_mut().remove(&id);
        }
        fn has_register_val(&self, id: i32) -> bool {
            self.0.borrow().contains_key(&id)
        }
        fn set_register_float(&self, _id: u32, _value: f32, _no_notify: bool) -> bool {
            false
        }
        fn get_register_float(&self, _id: u32) -> f32 {
            0.0
        }
    }

    /// `HitMan` as `cHitMan::Init` leaves its sems: the two defaults.
    fn hit_man() -> Rc<HitMan> {
        let hm = HitMan::new();
        hm.register_sem(Rc::new(HitSem2dDefault));
        hm.register_sem(Rc::new(HitSem3dDefault));
        hm
    }

    /// Initialises the three emanation models, which replace or join `HitMan`'s sems under IDs 0x7dcded2d, 0x7dcded3d and 0x0a63a543 (see the runtime trace in `sound/tests/hitman_game_sems.rs`).
    /// Each is given the SFX sound manager so its volume and pan updates scale by the SFX master volume.
    /// Shutdown restores the defaults.
    #[test]
    fn init_registers_the_game_sems_with_the_master_volume() {
        let d = get_audio_com_director();
        let sm = AudioSoundManager::create();
        sm.set_master_volume_level(512);
        *d.sound_manager.borrow_mut() = Some(sm.clone());
        let hm = hit_man();
        let mgr = AudioSemManager::create();
        assert!(mgr.init_with(hm.clone()));

        let name = |id| hm.get_sem(id).map(|s| s.get_name());
        assert_eq!(name(SEM_2D_DEFAULT).as_deref(), Some("2D SC4K"));
        assert_eq!(name(SEM_3D_DEFAULT).as_deref(), Some("3D SC4K"));
        assert_eq!(name(SEM_3D_EFFECTS).as_deref(), Some("3DEffect"));
        assert_eq!(hm.num_sems(), 3);
        assert_eq!(mgr.default_sem_2d.borrow().as_ref().map(|s| s.get_name()).as_deref(), Some("2D default"));
        assert_eq!(mgr.default_sem_3d.borrow().as_ref().map(|s| s.get_name()).as_deref(), Some("3D default"));

        // The 2D sem HitMan now calls: volume = 512 · (1024 · 512 / 1024) >> 10 = 256.
        let src: Rc<dyn SndRegisterSet> = Rc::new(Regs::default());
        let dst: Rc<dyn SndRegisterSet> = Rc::new(Regs::default());
        src.set_register_val(20, 1024, true);
        src.set_register_val(21, 512, true);
        src.set_register_val(22, 300, true);
        assert!(hm.get_sem(SEM_2D_DEFAULT).unwrap().update_vol_pan(&src, &dst));
        assert_eq!((dst.get_register_val(21), dst.get_register_val(22)), (256, 300));
        assert_eq!(src.get_register_val(12), 256);

        assert!(mgr.shutdown());
        assert_eq!(name(SEM_2D_DEFAULT).as_deref(), Some("2D default"));
        assert_eq!(name(SEM_3D_DEFAULT).as_deref(), Some("3D default"));
        assert!(hm.get_sem(SEM_3D_EFFECTS).is_none());
        *d.sound_manager.borrow_mut() = None;
    }

    /// Without the sound manager the models' Init fails, so Init returns false and leaves
    /// `HitMan`'s defaults registered; Shutdown without `HitMan` does not crash (divergence).
    #[test]
    fn init_fails_cleanly_without_the_sound_manager_or_hitman() {
        *get_audio_com_director().sound_manager.borrow_mut() = None;
        let hm = hit_man();
        let mgr = AudioSemManager::create();
        assert!(!mgr.init_with(hm.clone()));
        assert_eq!(hm.get_sem(SEM_2D_DEFAULT).map(|s| s.get_name()).as_deref(), Some("2D default"));
        assert!(hm.get_sem(SEM_3D_EFFECTS).is_none());
        assert!(AudioSemManager::create().shutdown());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn ok<T: Send + Sync>() {}

    #[test]
    fn plain_state_is_send_and_sync() {
        ok::<ModelState>();
        ok::<SemManagerState>();
    }

    #[test]
    fn release_stops_at_one_and_wraps_from_zero() {
        let mut c = 1;
        assert_eq!(release_eq1(&mut c), 0);
        assert_eq!(c, 1);
        let mut c = 3;
        assert_eq!(release_eq1(&mut c), 2);
        assert_eq!(c, 2);
        let mut c = 0;
        assert_eq!(release_eq1(&mut c), u32::MAX);
    }

    #[test]
    fn model_keeps_its_name_and_id() {
        let m = SC4AudioEmanationModel2D::named("2D SC4K", 0x7dcded2d);
        assert_eq!(m.get_id(), 0x7dcded2d);
        let mut out = EngineString::from("");
        assert!(m.get_name(&mut out));
        assert_eq!(out.to_string(), "2D SC4K");
        assert!(m.st.try_borrow_mut().is_ok());
    }

    #[test]
    fn sem_manager_starts_with_a_zero_count() {
        let m = AudioSemManager::create();
        assert_eq!(m.st.borrow().ref_count, 0);
    }
}
