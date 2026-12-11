//! The renderer does almost nothing: Init registers it with the sound system and creates the listener. Set/GetMasterVolume return 0 because sounds apply the sound system's master volume themselves. `OnTick` and `OnIdle` return 0. Pause and Unpause both set the paused flag to 1, a deliberately kept quirk.
//! The listener stores position, front and top swizzled like the sounds: (x, y, z) becomes (−y, z, x). The position setter commits immediately, since every loaded 3D sound runs [`Snd::update_3d_sound`]. The orientation setter only marks the listener dirty. The velocity, doppler and distance setters do nothing, and their getters write nothing.
//! Intentional divergence from the Windows build: the rolloff setter is a no-op here, which would leave distant 3D sounds much louder than on Windows. Instead, the listener stores the rolloff factor and [`Snd::update_3d_sound`] applies `DirectSound3D`'s inverse-distance rolloff with it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::com::{self, Object};
use crate::ids;
use crate::interfaces::*;
use crate::mac::snd::{Snd, v3};

thread_local! {
    static LISTENER: RefCell<Option<Rc<Snd3DListener>>> = const { RefCell::new(None) };
}

/// Returns the shared 3D listener, if one has been created.
pub fn listener() -> Option<Rc<Snd3DListener>> {
    LISTENER.with(|l| l.borrow().clone())
}

pub struct Snd3DListener {
    /// f14: settings changed since the last commit
    dirty: Cell<bool>,
    /// f18 position, f24 front (orientation 1..3), f30 top (orientation 4..6)
    position: Cell<v3::V3>,
    front: Cell<v3::V3>,
    top: Cell<v3::V3>,
    /// `DirectSound3D` rolloff factor (1.0 by default, never negative); see the
    /// module divergence note.
    rolloff_factor: Cell<f32>,
}

impl Snd3DListener {
    pub fn new() -> Rc<Self> {
        Rc::new(Snd3DListener {
            dirty: Cell::new(false),
            position: Cell::new([0.0; 3]),
            front: Cell::new([0.0; 3]),
            top: Cell::new([0.0; 3]),
            rolloff_factor: Cell::new(1.0),
        })
    }

    /// The stored `DirectSound3D` rolloff factor (see the module divergence note).
    pub fn rolloff_factor(&self) -> f32 {
        self.rolloff_factor.get()
    }

    /// (position, front, top) as stored.
    pub fn vectors(&self) -> (v3::V3, v3::V3, v3::V3) {
        (self.position.get(), self.front.get(), self.top.get())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }
}

impl Object for Snd3DListener {
    framework::interfaces! { Snd3DListener {
        dyn Object,
        dyn Snd3DListenerInterface,
        dyn Snd3DListenerEx,
    } }
}

impl Snd3DListenerInterface for Snd3DListener {
    /// Init: zero vectors, dirty.
    fn init(&self) -> bool {
        self.position.set([0.0; 3]);
        self.front.set([0.0; 3]);
        self.top.set([0.0; 3]);
        self.dirty.set(true);
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    /// `CommitDeferredSettings`: when dirty, `Update3DSound` on every loaded 3D
    /// sound (all of them are, the listener being dirty), then clean.
    fn commit_deferred_settings(&self) {
        if !self.dirty.get() {
            return;
        }
        for snd in Snd::live_3d_sounds() {
            if snd.is_loaded() && (self.dirty.get() || snd.snd3d_state().is_some_and(|s| s.dirty)) {
                snd.update_3d_sound();
            }
        }
        self.dirty.set(false);
    }
    fn get_position(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        self.position.set([-y, z, x]);
        self.dirty.set(true);
        self.commit_deferred_settings();
        true
    }
    fn get_orientation(
        &self,
        _fx: &mut f32,
        _fy: &mut f32,
        _fz: &mut f32,
        _tx: &mut f32,
        _ty: &mut f32,
        _tz: &mut f32,
    ) {
    }
    fn set_orientation(&self, fx: f32, fy: f32, fz: f32, tx: f32, ty: f32, tz: f32) -> bool {
        self.front.set([-fy, fz, fx]);
        self.top.set([-ty, tz, tx]);
        self.dirty.set(true);
        true
    }
    fn as_ex(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerEx>> {
        Some(self)
    }
}

impl Snd3DListenerEx for Snd3DListener {
    fn get_velocity(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_velocity(&self, _x: f32, _y: f32, _z: f32) -> bool {
        true
    }
    fn get_all(&self, _out: &mut [f32; 12]) {}
    fn set_all(&self, _v: [f32; 12]) -> bool {
        false
    }
    fn get_doppler_factor(&self, _f: &mut f32) {}
    fn set_doppler_factor(&self, _f: f32) -> bool {
        false
    }
    fn get_rolloff_factor(&self, f: &mut f32) {
        *f = self.rolloff_factor.get();
    }
    /// Stores the factor (clamped to >= 0, NaN as 0) and marks the listener
    /// dirty so the next commit re-attenuates every 3D sound. The original is a
    /// no-op that returns true (see the module divergence note).
    fn set_rolloff_factor(&self, f: f32) -> bool {
        let f = if f.is_nan() { 0.0 } else { f.max(0.0) };
        if f != self.rolloff_factor.get() {
            self.rolloff_factor.set(f);
            self.dirty.set(true);
        }
        true
    }
    fn get_distance_factor(&self, _f: &mut f32) {}
    fn set_distance_factor(&self, _f: f32) -> bool {
        false
    }
}

/// SndSysMac.
pub struct SndSysMac {
    service_id: Cell<u32>,
    /// +24
    paused: Cell<bool>,
}

impl SndSysMac {
    /// Creates a new renderer.
    pub fn new() -> Rc<Self> {
        Rc::new(SndSysMac { service_id: Cell::new(ids::SERVICE_GZSNDSYSMAC), paused: Cell::new(false) })
    }

    pub fn get_service_id(&self) -> u32 {
        self.service_id.get()
    }
    pub fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    pub fn get_service_priority(&self) -> i32 {
        ids::PRIORITY_GZSNDSYSMAC
    }
    /// `IsServiceRunning` returns 1.
    pub fn is_service_running(&self) -> bool {
        true
    }
    pub fn set_service_running(&self, _b: bool) {}
    pub fn on_install(&self) -> bool {
        true
    }
    pub fn on_tick(&self, _dt: u32) -> bool {
        false
    }
    pub fn on_idle(&self, _dt: u32) -> bool {
        false
    }

    /// Init: RegisterRenderer(this) with the sound system, create the
    /// listener and Init it.
    pub fn init(self: &Rc<Self>) -> bool {
        if let Some(sys) = com::snd_sys() {
            sys.register_renderer(self.clone());
        }
        let l = Snd3DListener::new();
        l.init();
        LISTENER.with(|x| *x.borrow_mut() = Some(l));
        true
    }

    /// Shutdown: `UnregisterRenderer`, release the listener.
    pub fn shutdown(self: &Rc<Self>) -> bool {
        if let Some(sys) = com::snd_sys() {
            let r: Rc<dyn SndRenderer> = self.clone();
            sys.unregister_renderer(&r);
        }
        let old = LISTENER.with(|x| x.borrow_mut().take());
        drop(old);
        true
    }
}

impl Drop for SndSysMac {
    /// Dropping the renderer shuts it down: it leaves the sound system and the listener is released.
    fn drop(&mut self) {
        let me = std::ptr::from_ref::<SndSysMac>(self).cast::<u8>() as usize;
        if let Some(sys) = com::snd_sys() {
            sys.unregister_renderer_addr(me);
        }
        let old = LISTENER.try_with(|x| x.try_borrow_mut().ok().and_then(|mut l| l.take())).ok().flatten();
        drop(old);
    }
}

crate::concrete_face!(SndSysMac = ids::CLSID_GZSNDSYSMAC);

impl Object for SndSysMac {
    // The listener interfaces are the listener object's.
    framework::interfaces! { SndSysMac {
        dyn SndRenderer,
        id ids::IID_IGZSYSTEMSERVICE => |s| s.clone() as framework::DynObj,
        id ids::IID_IGZSND3DLISTENER => |_| listener()?.by_id(ids::IID_IGZSND3DLISTENER),
        id ids::IID_IGZSND3DLISTENEREX => |_| listener()?.by_id(ids::IID_IGZSND3DLISTENEREX),
    } }
}

impl SndRenderer for SndSysMac {
    fn query_listener(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerInterface>> {
        listener().map(|l| l as Rc<dyn Snd3DListenerInterface>)
    }
    fn query_listener_ex(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerEx>> {
        listener().map(|l| l as Rc<dyn Snd3DListenerEx>)
    }
    fn set_master_volume(&self, _v: i32) -> i32 {
        0
    }
    fn get_master_volume(&self) -> i32 {
        0
    }
    fn pause(&self, _b: bool) -> bool {
        self.paused.set(true);
        true
    }
    /// Sets the flag to 1 too (quirk of the original).
    fn unpause(&self) -> bool {
        self.paused.set(true);
        true
    }
    fn is_paused(&self) -> bool {
        self.paused.get()
    }
}
