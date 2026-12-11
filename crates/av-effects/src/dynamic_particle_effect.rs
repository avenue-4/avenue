//! Dynamic particle system and particle effect. The system is the view object that owns the particles, their rigid bodies and the sectors of static obstacles. The effect is the component for one particle. Floats are `f32` with a fixed operation order so results match the game. The sector map uses libc++-compatible iteration order (`framework::libcxx::UnorderedMap`).

use av_api::msg::{self, MessageId};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use crate::particles_effect::GlobalEffectParams;
use ::av_lib::lot_base_texture_occupant::static_random_seed;
use av_api::prelude::ctx;
use av_iface::types::{DynamicParticleDescriptionData, Matrix3, Transform};
use av_iface::*;
use framework::class_registry::GuidClock;
use framework::libcxx::UnorderedMap;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};
use framework::random::Random;

use crate::rigid_body_simulator2_d::{Link, Object, ObjectDesc, RigidBodySimulator2D};

/// Xor constant applied to the seed of the particle effect's random generator.
pub const RANDOM_SEED_XOR: u32 = 0xac09_c22b;

/// Load-time setup: seeds the random generator from the current local time, with one construction at load. The header constants it also fills are Rust constants defined where their types live.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    THREAD_STATE.with(|tls| *tls.dynamic_particle_effect_m_random.borrow_mut() = Some(Random::new(seed).game_static()));
}

/// Access to the random generator. Unlike the original game, there is no load-time hook here, so the first use without [`static_init`] initializes it from the system clock,
/// using the same seed formula and the local time at that moment. Previously the first effect of this class panicked.
pub fn with_m_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    THREAD_STATE.with(|tls| {
        let r = &tls.dynamic_particle_effect_m_random;
        let mut r = r.borrow_mut();
        let clock = framework::class_registry::SystemClock;
        let rng = r.get_or_insert_with(|| {
            Random::new(static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR)).game_static()
        });
        f(rng)
    })
}

// ---------------------------------------------------------------------------------------------
// DynamicParticleSystem / DynamicParticleEffect (sheet R8-O0-20)
// ---------------------------------------------------------------------------------------------

/// Sector index of a new particle that is not yet assigned to any sector.
pub const NO_SECTOR: i32 = -8388607;
/// Type and group ID of the 3D model resource looked up by `set_model`.
pub const SCENE_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const SCENE_MODEL_GROUP: u32 = 0xbadb_57f1;
/// The six properties checked in this order. An occupant needs at least one of them to block particles.
pub const BLOCKER_PROPERTIES: [u32; 6] = [0x0292_44db, 0x2781_2821, 0x2781_2820, 0x2781_2822, 0x2781_2823, 0x2781_2824];
/// Bool property that must be true on an occupant that is not a building for it to block particles.
pub const PROP_NON_BUILDING_BLOCKS: u32 = 0x8a5e_5db8;
/// Bool property that, when true, lets particles pass through the occupant.
pub const PROP_PASS_THROUGH: u32 = 0x0292_44db;
/// Name of the slave effect attached to each particle.
pub const SLAVE_EFFECT_NAME: &str = "default_dynparticle_slave";

/// A dynamic particle: the value stored in one entry of the system's particle list.
#[derive(Clone)]
pub struct DynamicParticle {
    /// The rigid body (owned by the simulator; null once it is gone).
    pub object: *mut Object,
    /// A reference-counted handle to the model instance.
    pub model: Option<Rc<dyn ModelInstanceInterface>>,
    /// How many sectors it spans: the ceiling of |half size| / sector size.
    pub sector_span: i32,
    /// Current sector (x, y); [`NO_SECTOR`] until the first tick.
    pub sector: [i32; 2],
    pub id: u32,
    pub transform: Transform,
}

impl DynamicParticle {
    /// Blank particle record used as the starting value when adding a particle: zeroed, identity rotation, zero translation, scale 1.0, and bytes 0x20 to 0x24 cleared.
    pub fn blank() -> Self {
        DynamicParticle {
            object: std::ptr::null_mut(),
            model: None,
            sector_span: 0,
            sector: [0, 0],
            id: 0,
            transform: identity_transform(),
        }
    }
}

/// A list element: the original hands out `&node->value` (stable while it is in the list).
pub type ParticleRef = Rc<RefCell<DynamicParticle>>;

/// An `Matrix3` from its nine floats in memory order.
fn mat3(m: [f32; 9]) -> Matrix3 {
    Matrix3 {
        rows: [
            Vector3 { x: m[0], y: m[1], z: m[2] },
            Vector3 { x: m[3], y: m[4], z: m[5] },
            Vector3 { x: m[6], y: m[7], z: m[8] },
        ],
    }
}

/// An identity `Transform` as the inlined constructors write it: the leading fields zero,
/// identity rotation, translation `k_zero`, scale 1.0.
fn identity_transform() -> Transform {
    Transform {
        generation: 0,
        flags: 0,
        rot: mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

/// A sector: the static obstacles it contains, and how many particles keep it active.
#[derive(Clone, Debug, Default)]
pub struct DynamicParticleSector {
    /// Static rigid bodies that are obstacles in this sector.
    pub objects: Vec<*mut Object>,
    pub ref_count: i32,
}

/// Ceiling of `x` via magic-number rounding (add 1.5 * 2^23, then take the bits minus 0x4B400000). The result is one less when `x` is already that integer minus one.
#[inline]
fn ceil_magic(x: f32) -> i32 {
    let b = (0.5f32 + x + 12582912.0f32).to_bits().cast_signed();
    let n = b.wrapping_sub(1262485504);
    let m = b.wrapping_sub(1262485505);
    if x == m.to_f32_lossy() { m } else { n }
}

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_bool;
use framework::cast::*;

/// Data pointer of an `Rc<dyn _>` (the original compares the interface pointers).
#[inline]
fn addr<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

/// Resets the shade on the draw context.
fn draw_context_reset_shade(ctx: &DrawContext) {
    ctx.reset_shade();
}

// ---------------------------------------------------------------------------------------------
// Ficha R9-O0-21: Init/Shutdown/DoMessage/DoAnimationTick/DeleteParticle, the static system and
// the effect's Stop/SetVoidParams.
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// The dynamic particle system shared by all effects. It is created on init and released when the last user shuts down.
    static DYNAMIC_SYSTEM: RefCell<Option<Rc<DynamicParticleSystem>>> = const { RefCell::new(None) };
}

/// Returns the shared particle system, if one exists.
pub fn dynamic_system() -> Option<Rc<DynamicParticleSystem>> {
    DYNAMIC_SYSTEM.with(|s| s.borrow().clone())
}

/// Sets the shared particle system.
pub fn set_sp_dynamic_system(v: Option<Rc<DynamicParticleSystem>>) {
    let old = DYNAMIC_SYSTEM.with(|s| s.replace(v));
    drop(old);
}

/// The source of `SL::ATM()` that Init/Shutdown use (the `_with` variants take another one).
pub type AtmSource<'a> = &'a dyn Fn() -> Option<Rc<dyn AnimationTickManagerInterface>>;

/// Returns the animation tick manager service, or `None` when there is no framework.
pub fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ctx().try_animation_tick_manager()
}

/// `SL::spRenderer` as the Render3DInterface it holds (anything else counts as null).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Message type ID of the animation tick message.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// Tick priority of the system as a tickable object.
pub const TICK_PRIORITY: u32 = 0xc0;
/// Render layer of the system as a view object.
pub const VIEW_LAYER: i32 = 3;
pub const VIEW_PRIORITY: u32 = 1000;
/// Zero constant used by the unit.
const K_ZERO: f32 = 0.0;
const K_ONE: f32 = 1.0;

/// Floor of `x` via magic-number rounding (add -0.5, then add 1.5 * 2^23, then take the bits minus 0x4B400000). The result is one more when `x` is exactly that integer plus one.
#[inline]
fn floor_magic(x: f32) -> i32 {
    let b = (x + -0.5f32 + 12582912.0f32).to_bits().cast_signed();
    let n = b.wrapping_sub(0x4b40_0000);
    let m = b.wrapping_add(0xb4c0_0001u32.cast_signed());
    if x == m.to_f32_lossy() { m } else { n }
}

/// Plain-data scalar state of [`DynamicParticleSystem`], kept in one `Send + Sync` record so a single
/// borrow reads or updates it as a unit.
#[derive(Clone, Copy, Debug)]
struct ParticleSystemState {
    /// 1 / sector size.
    inv_sector_size: f32,
    /// 4 terrain cells.
    sector_size: f32,
    /// (Init/Shutdown).
    init_count: i32,
}

/// The dynamic particle system. It is a view object and a message target.
///
/// The list of particles is a `Vec<ParticleRef>` (same order; the effect keeps its `ParticleRef`,
/// which outlives a removal instead of dangling).
pub struct DynamicParticleSystem {
    /// Self handle: Init/Shutdown (`&self`) register the system with the renderer and the ATM.
    me: Weak<Self>,
    // The unknown reference count is not kept (releasing it has no side effect).
    /// The list of particles.
    pub particles: RefCell<Vec<ParticleRef>>,
    /// The sectors, an `UnorderedMap<u32, DynamicParticleSector>` keyed by `x + (y << 16)`;
    /// `max_load_factor` = 1.0.
    pub sectors: RefCell<UnorderedMap<u32, DynamicParticleSector>>,
    pub simulator: RefCell<RigidBodySimulator2D>,
    /// Plain scalar state, see [`ParticleSystemState`].
    st: RefCell<ParticleSystemState>,
}

impl DynamicParticleSystem {
    /// Current `inv_sector_size`.
    pub(crate) fn inv_sector_size(&self) -> f32 {
        self.st.borrow().inv_sector_size
    }
    /// Current `sector_size`.
    pub(crate) fn sector_size(&self) -> f32 {
        self.st.borrow().sector_size
    }
    /// Current `init_count`.
    pub(crate) fn init_count(&self) -> i32 {
        self.st.borrow().init_count
    }
    /// Sets `init_count`.
    pub(crate) fn set_init_count(&self, v: i32) {
        self.st.borrow_mut().init_count = v;
    }
}

impl DynamicParticleSystem {
    /// Creates the system with an empty particle list and sector map (max load factor 1.0) and an init count of zero. Also creates the simulator. The sector size is four terrain cells, and its inverse is stored alongside.
    pub fn new() -> Rc<Self> {
        let w = ctx().try_terrain_map().expect("SL::spTerrainMap").cell_width();
        Self::with_cell_width(w)
    }

    /// [`Self::new`] with the cell width given (the ctor's arithmetic, without the global).
    pub fn with_cell_width(w: f32) -> Rc<Self> {
        let size = w * 4.0f32;
        Rc::new_cyclic(|me| DynamicParticleSystem {
            me: me.clone(),
            particles: RefCell::new(Vec::new()),
            sectors: RefCell::new(UnorderedMap::new()),
            st: RefCell::new(ParticleSystemState { inv_sector_size: 1.0f32 / size, sector_size: size, init_count: 0 }),
            simulator: RefCell::new(RigidBodySimulator2D::new()),
        })
    }

    /// Adds a reference to every sector in the square `x - r ..= x + r`, `y - r ..= y + r`. Low ends clamp at 0, and rows outside the map are skipped.
    /// A sector new to the map first gets static rigid bodies for the bounding boxes of the occupants found over its square (y from -`f32::MAX` to `f32::MAX`). Only occupants that have a property holder with one of [`BLOCKER_PROPERTIES`], that are buildings or have [`PROP_NON_BUILDING_BLOCKS`] true, and that do not have [`PROP_PASS_THROUGH`] true are used.
    /// Static bodies have zero angular friction and zero collision count, since they never move and nothing reads the count. If the occupant lookup fails, the collected list is simply dropped.
    pub fn activate_sectors(&self, x: i32, y: i32, r: i32) {
        let x1 = r.wrapping_add(x).cast_unsigned();
        let x0 = {
            let v = x.wrapping_sub(r);
            if v < 0 { 0 } else { v.cast_unsigned() }
        };
        let y1 = r.wrapping_add(y).cast_unsigned();
        let mut row = {
            let v = y.wrapping_sub(r);
            if v < 0 { 0 } else { v.cast_unsigned() }
        };
        if row > y1 {
            return;
        }
        loop {
            if x0 <= x1 {
                let row_key = row << 16;
                let row_f0 = row.to_f32_lossy();
                let row_f1 = row.wrapping_add(1).to_f32_lossy();
                let mut col = x0;
                loop {
                    let key = col.wrapping_add(row_key);
                    let inserted = self.sectors.borrow_mut().insert(key, DynamicParticleSector::default());
                    if inserted {
                        if let Some(s) = self.sectors.borrow_mut().get_mut(&key) {
                            s.ref_count = 0;
                        }
                        let size = self.sector_size();
                        let min = [col.to_f32_lossy() * size, f32::from_bits(0xfeff_ffff), size * row_f0];
                        let max =
                            [col.wrapping_add(1).to_f32_lossy() * size, f32::from_bits(0x7eff_ffff), size * row_f1];
                        let objects = self.blocking_objects(&min, &max);
                        if let Some(s) = self.sectors.borrow_mut().get_mut(&key) {
                            s.objects.extend(objects);
                        }
                    }
                    col = col.wrapping_add(1);
                    if let Some(s) = self.sectors.borrow_mut().get_mut(&key) {
                        s.ref_count += 1;
                    }
                    if col > x1 {
                        break;
                    }
                }
            }
            row = row.wrapping_add(1);
            if row > y1 {
                break;
            }
        }
    }

    /// Builds the static bodies for the occupants in the box, in the order the query returned them.
    fn blocking_objects(&self, min: &[f32; 3], max: &[f32; 3]) -> Vec<*mut Object> {
        let om = ctx().try_occupant_manager().expect("SL::spOccupantManager");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let mut out = Vec::new();
        if !om.get_occupants_by_b_box(&mut list, Some(min), Some(max), 0, 0xffff_ffff) {
            return out;
        }
        for occ in &list {
            let Some(holder) = occ.as_property_holder() else { continue };
            if !BLOCKER_PROPERTIES.iter().any(|&id| holder.has_property(id)) {
                continue;
            }
            let building = occ.as_building_occupant();
            let pass = if let Some(b) = building {
                drop(b);
                true
            } else {
                let mut v = false;
                let found = prop_bool(&*holder, PROP_NON_BUILDING_BLOCKS, &mut v);
                v && found
            };
            if !pass {
                continue;
            }
            let mut v = false;
            let found = prop_bool(&*holder, PROP_PASS_THROUGH, &mut v);
            if v && found {
                continue;
            }
            let mut a = [0.0f32; 3];
            let mut b = [0.0f32; 3];
            occ.get_bounding_box(&mut a, &mut b);
            let half = 0.5f32;
            let mid_y = (b[1] + a[1]) * half;
            let desc = ObjectDesc {
                pos: [(b[0] + a[0]) * half, (b[2] + a[2]) * half],
                vel: [0.0, 0.0],
                z: mid_y,
                vz: 0.0,
                angle: 0.0,
                angular_vel: 0.0,
                half_size: [(b[0] - a[0]) * half, (b[2] - a[2]) * half],
                half_height: mid_y,
                inv_mass: 0.0,
                friction: [0.0, 0.0],
                angular_friction: 0.0,
                has_friction: false,
                accel: [0.0, 0.0],
                contact_point: [0.0; 3],
                contact_normal: [0.0, 0.0],
                collisions: 0,
            };
            let o = self.simulator.borrow_mut().add_object(&desc, true);
            out.push(o);
        }
        out
    }

    /// Removes a reference from every sector of the square that is in the map. When a sector's count reaches zero, its bodies leave the simulator in order and the sector is removed from the map.
    pub fn deactivate_sectors(&self, x: i32, y: i32, r: i32) {
        let x0 = {
            let v = x.wrapping_sub(r);
            if v < 0 { 0 } else { v.cast_unsigned() }
        };
        let x1 = r.wrapping_add(x).cast_unsigned();
        let y1 = r.wrapping_add(y).cast_unsigned();
        let mut row = {
            let v = y.wrapping_sub(r);
            if v < 0 { 0 } else { v.cast_unsigned() }
        };
        while row <= y1 {
            let mut col = x0;
            while col <= x1 {
                let key = col.wrapping_add(row << 16);
                let dead = {
                    let mut map = self.sectors.borrow_mut();
                    match map.get_mut(&key) {
                        Some(s) => {
                            s.ref_count -= 1;
                            if s.ref_count == 0 { Some(std::mem::take(&mut s.objects)) } else { None }
                        }
                        None => None,
                    }
                };
                if let Some(objects) = dead {
                    let mut sim = self.simulator.borrow_mut();
                    for o in objects {
                        // SAFETY: the sector's bodies are live static objects of this simulator.
                        unsafe { sim.remove_object(o) };
                    }
                    drop(sim);
                    self.sectors.borrow_mut().remove(&key);
                }
                col = col.wrapping_add(1);
            }
            row = row.wrapping_add(1);
        }
    }

    /// Appends a blank particle and creates its body, not as a static body. The particle starts in [`NO_SECTOR`] and its span is the ceiling of the absolute half size times the inverse sector size. It takes a reference on the model, and its translation is set to (pos.x, 0, pos.y). If the transform was already set, it is first reset to identity.
    pub fn add_particle(&self, desc: &ObjectDesc, model: Option<&Rc<dyn ModelInstanceInterface>>) -> ParticleRef {
        let p = Rc::new(RefCell::new(DynamicParticle::blank()));
        self.particles.borrow_mut().push(p.clone());
        let obj = self.simulator.borrow_mut().add_object(desc, false);
        {
            let mut q = p.borrow_mut();
            q.object = obj;
            q.sector = [NO_SECTOR, NO_SECTOR];
            let h = desc.half_size;
            let v = (h[0] * h[0] + h[1] * h[1]).sqrt() * self.inv_sector_size();
            q.sector_span = ceil_magic(v);
            let same = match (&q.model, model) {
                (Some(a), Some(b)) => addr(a) == addr(b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                let old = std::mem::replace(&mut q.model, model.cloned());
                drop(old);
            }
            let t = &mut q.transform;
            if t.flags != 0 {
                t.rot = mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
                t.trans_scale = [0.0, 0.0, 0.0, 1.0];
                t.flags = 0;
                t.generation = t.generation.wrapping_add(1);
            }
            t.trans_scale[0] = desc.pos[0];
            t.trans_scale[1] = 0.0;
            t.trans_scale[2] = desc.pos[1];
            t.flags = 1;
            t.generation = t.generation.wrapping_add(1);
        }
        p
    }

    /// Links the last particle with id `a` to the last particle with id `b`, if both exist. A particle is never linked to itself, so `a` does not count as `b`. The anchors are (0, -`half_a.y`) and (0, `half_b.y`), the length is 1.0, and the break momentum is 500000.0.
    pub fn link_particles(&self, a: u32, b: u32) {
        let list = self.particles.borrow();
        let mut pa: Option<&ParticleRef> = None;
        let mut pb: Option<&ParticleRef> = None;
        for p in list.iter() {
            let id = p.borrow().id;
            let cand = if id == b { Some(p) } else { pb };
            if id == a {
                pa = Some(p);
            } else {
                pb = cand;
            }
        }
        let (Some(pa), Some(pb)) = (pa, pb) else { return };
        let oa = pa.borrow().object;
        let ob = pb.borrow().object;
        assert!(!oa.is_null() && !ob.is_null(), "LinkParticles: particle without a body (the original reads null)");
        // SAFETY: the bodies of both particles are live objects of this simulator.
        let (ha, hb) = unsafe { (-(*oa).half_size[1], (*ob).half_size[1]) };
        let link =
            Link { a: oa, b: ob, anchor_a: [0.0, ha], anchor_b: [0.0, hb], max_length: 1.0, break_momentum: 500000.0 };
        drop(list);
        self.simulator.borrow_mut().link_objects(&link);
    }

    /// Initializes the system. On the first call (when the init count is zero), it registers the system as a view object (layer 3, priority 1000) and as a tickable object (priority 0xc0). Always returns true.
    pub fn init(&self) -> bool {
        self.init_with(&sl_atm)
    }

    /// [`Self::init`] with the `SL::ATM()` given.
    pub fn init_with(&self, atm: AtmSource) -> bool {
        let v = self.init_count();
        self.set_init_count(v.wrapping_add(1));
        if v != 0 {
            return true;
        }
        if let Some(r) = sl_renderer() {
            let me = self.me.upgrade().map(|m| m as Rc<dyn ViewObject3DInterface>);
            r.add_view_object(me.as_ref(), VIEW_LAYER, VIEW_PRIORITY);
        }
        if let Some(a) = atm() {
            let me = self.me.upgrade().map(|m| m as TargetRef);
            a.add_tickable_object(me.as_ref(), TICK_PRIORITY);
        }
        true
    }

    /// Shuts the system down. When the last user shuts down, it unregisters from the animation tick manager and the renderer and returns true. Otherwise it returns false.
    pub fn shutdown(&self) -> bool {
        self.shutdown_with(&sl_atm)
    }

    /// [`Self::shutdown`] with the `SL::ATM()` given.
    pub fn shutdown_with(&self, atm: AtmSource) -> bool {
        let v = self.init_count().wrapping_sub(1);
        self.set_init_count(v);
        if v != 0 {
            return false;
        }
        if let Some(a) = atm() {
            let me = self.me.upgrade().map(|m| m as TargetRef);
            a.remove_tickable_object(me.as_ref(), TICK_PRIORITY);
        }
        if let Some(r) = sl_renderer() {
            let me = self.me.upgrade().map(|m| m as Rc<dyn ViewObject3DInterface>);
            r.remove_view_object(me.as_ref());
        }
        true
    }

    /// Advances the simulation by `us` microseconds. The step is capped at 0.1 s and split into sub-steps of at most 0.005 s. Dead objects are removed once. Each sub-step advances the simulator time and then updates each particle with a body (see [`tick_particle`]). At the end, each particle with a body gets its transform set.
    pub fn do_animation_tick(&self, us: u32) {
        let dt = us.to_f32_lossy() / 1000000.0f32;
        let tm = ctx().try_terrain_map().expect("SL::spTerrainMap");
        let nx = tm.cell_count_x();
        let mut wx = tm.cell_width();
        let nz = tm.cell_count_z();
        let mut wz = tm.cell_width();
        self.simulator.borrow_mut().remove_dead_objects();
        let mut left = if 0.1f32 < dt { 0.1f32 } else { dt };
        if left > 0.0f32 {
            wx *= nx.to_f32_lossy();
            wz *= nz.to_f32_lossy();
            loop {
                let step = if 0.005f32 < left { 0.005f32 } else { left };
                self.simulator.borrow_mut().advance_time(step);
                let g = step * 9.8f32;
                let list: Vec<ParticleRef> = self.particles.borrow().clone();
                for p in &list {
                    self.tick_particle(&*tm, p, g, wx, wz);
                }
                left -= step;
                if !(left > 0.0f32) {
                    break;
                }
            }
        }
        let list: Vec<ParticleRef> = self.particles.borrow().clone();
        for p in &list {
            let obj = p.borrow().object;
            if obj.is_null() {
                continue;
            }
            // SAFETY: a particle's body is a live object of this simulator; the reads copy plain
            // fields out and end before the simulator is touched again.
            let (px, py, c, s, z, hh) = unsafe {
                let o = &*obj;
                (o.pos[0], o.pos[1], o.cos, o.sin, o.z, o.half_height)
            };
            let mut n = Vector3 { x: K_ZERO, y: K_ZERO, z: K_ZERO };
            tm.get_lerped_normal(px, py, &mut n);
            let mut q = p.borrow_mut();
            let t = &mut q.transform;
            if t.flags != 0 {
                t.rot = mat3([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
                t.trans_scale = [0.0, 0.0, 0.0, 1.0];
                t.flags = 0;
                t.generation = t.generation.wrapping_add(1);
            }
            let ms = -s;
            let a0 = c * n.y - n.z * 0.0f32;
            let a1 = ms * n.z - c * n.x;
            let a2 = s * n.y + n.x * 0.0f32;
            let l = a2 * a2 + (a1 * a1 + a0 * a0);
            let inv = K_ONE / l.sqrt();
            let a0 = a0 * inv;
            let a1 = a1 * inv;
            let a2 = inv * a2;
            let b0 = a1 * n.z - a2 * n.y;
            let b1 = a2 * n.x - a0 * n.z;
            let b2 = a0 * n.y - a1 * n.x;
            let l2 = b2 * b2 + (b1 * b1 + b0 * b0);
            let inv2 = K_ONE / l2.sqrt();
            let r0 = b0 * inv2;
            let r1 = b1 * inv2;
            let r2 = inv2 * b2;
            t.rot = mat3([a0, n.x, r0, a1, n.y, r1, a2, n.z, r2]);
            let (f0, f1) = (t.generation, t.flags);
            t.trans_scale[0] = px;
            t.trans_scale[1] = z - hh;
            t.trans_scale[2] = py;
            t.flags = f1 | 5;
            t.generation = f0.wrapping_add(2);
        }
    }

    /// One particle's update within one sub-step. If the body is outside the terrain (0 to cell count times cell width on each axis), it leaves the simulator and its body is cleared.
    /// Otherwise the body is lifted to the ground altitude plus half its height, and gravity (9.8 * step) is subtracted from vz. A body on the ground (|z - ground| < 0.1) that moves into the lerped normal gets the reaction as acceleration, and its vz is set and a flag is raised.
    /// Then its sector is `floor(pos / sector size)`. The particle activates the new sector and deactivates the old one, if it had one.
    fn tick_particle(&self, tm: &dyn TerrainMapInterface, p: &ParticleRef, g: f32, wx: f32, wz: f32) {
        let obj = p.borrow().object;
        if obj.is_null() {
            return;
        }
        // SAFETY: a particle's body is a live object of this simulator; the reference ends
        // before the simulator is touched again.
        let (sx, sy) = {
            // SAFETY: see the comment above: `obj` is live and this reference ends with the block.
            let o = unsafe { &mut *obj };
            let x = o.pos[0];
            let y = o.pos[1];
            if x <= 0.0f32 || x >= wx || y <= 0.0f32 || y >= wz {
                // SAFETY: as above.
                unsafe { self.simulator.borrow_mut().remove_object(obj) };
                p.borrow_mut().object = std::ptr::null_mut();
                return;
            }
            let mut n = Vector3 { x: K_ZERO, y: K_ZERO, z: K_ZERO };
            tm.get_lerped_normal(x, y, &mut n);
            let ground = tm.get_altitude(x, y) + o.half_height;
            let mut z = o.z;
            if ground > z {
                o.z = ground;
                z = ground;
            }
            let vz = o.vz - g;
            o.vz = vz;
            let vel = o.vel;
            o.has_friction = false;
            if (z - ground).abs() < 0.1f32 {
                let d = vel[1] * n.z + (vz * n.y + vel[0] * n.x);
                if d < 0.0f32 {
                    o.accel[0] = -(n.x * d);
                    o.accel[1] = -(n.z * d);
                    o.vz = vz - n.y * d;
                    o.has_friction = true;
                }
            }
            let inv = self.inv_sector_size();
            (floor_magic(o.pos[0] * inv), floor_magic(o.pos[1] * inv))
        };
        let (span, cur) = {
            let q = p.borrow();
            (q.sector_span, q.sector)
        };
        if cur[0] != sx || cur[1] != sy {
            self.activate_sectors(sx, sy, span);
            if (cur[0] | cur[1]) >= 0 {
                self.deactivate_sectors(cur[0], cur[1], span);
            }
            p.borrow_mut().sector = [sx, sy];
        }
    }

    /// Deletes the first matching particle from the list. Does nothing if it is absent. Otherwise it leaves its sector (if any), leaves the simulator (if it has a body), and is erased. Its model reference is released at that point.
    pub fn delete_particle(&self, p: &ParticleRef) {
        let Some(i) = self.particles.borrow().iter().position(|q| Rc::ptr_eq(q, p)) else { return };
        let (sec, span, obj) = {
            let q = p.borrow();
            (q.sector, q.sector_span, q.object)
        };
        if (sec[0] | sec[1]) >= 0 {
            self.deactivate_sectors(sec[0], sec[1], span);
        }
        if !obj.is_null() {
            // SAFETY: a particle's body is a live object of this simulator.
            unsafe { self.simulator.borrow_mut().remove_object(obj) };
        }
        let node = self.particles.borrow_mut().remove(i);
        let model = node.borrow_mut().model.take();
        drop(model);
    }
}

impl Drop for DynamicParticleSystem {
    /// Teardown: the map is cleared, then the particle list is dropped, releasing each particle's model in order. The simulator is dropped afterwards. Only the model release order is observable.
    fn drop(&mut self) {
        self.sectors.get_mut().clear();
        self.particles.get_mut().clear();
    }
}

impl framework::Object for DynamicParticleSystem {
    // Answers the message-target interface and the base object interface.
    framework::interfaces! { DynamicParticleSystem {
        dyn MessageTarget2Interface,
        dyn framework::Object,
    } }
}

impl ViewObject3DInterface for DynamicParticleSystem {
    /// For each particle with a body, queries the terrain's lerped normal at its position (result unused). If it has a model, it fetches the draw attributes, sets the particle's transform, clears bit 1 of the first attribute word, sets the next four values to 1.0, 1.0, 1.0 and 255.0, writes the attributes back, and draws without the shade flag.
    /// Then it resets the shade on the context and returns true.
    fn update(&self, ctx: &DrawContext) -> bool {
        let tm = av_api::prelude::ctx().try_terrain_map();
        let list: Vec<ParticleRef> = self.particles.borrow().clone();
        for p in &list {
            let (obj, model, t) = {
                let q = p.borrow();
                (q.object, q.model.clone(), q.transform.clone())
            };
            if obj.is_null() {
                continue;
            }
            // SAFETY: a particle's body is a live object of this simulator.
            let pos = unsafe { (*obj).pos };
            let mut n = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            tm.as_ref().expect("SL::spTerrainMap").get_lerped_normal(pos[0], pos[1], &mut n);
            if let Some(m) = model {
                let mut attrs = m.get_draw_attributes();
                m.set_transform(&t);
                attrs[0] &= !2;
                attrs[1] = 1.0f32.to_bits();
                attrs[2] = 1.0f32.to_bits();
                attrs[3] = 1.0f32.to_bits();
                attrs[4] = 255.0f32.to_bits();
                m.set_draw_attributes(&mut attrs);
                m.draw(ctx, false);
            }
        }
        draw_context_reset_shade(ctx);
        true
    }

    /// Picking is not implemented for this object, so it always returns 0.
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

impl MessageTarget2Interface for DynamicParticleSystem {
    /// The animation tick ([`MSG_ANIMATION_TICK`]) runs the animation update on the message's data and returns true; any other message returns false.
    fn do_message(&self, msg: &MessageRef) -> bool {
        av_api::msg::match_msg!(msg {
            msg::AnimationTick(m) => {
                self.do_animation_tick(m.elapsed_ms);
                true
            }
            _ => false,
        })
    }
}

/// Plain-data scalar state of [`DynamicParticleEffect`], kept in one `Send + Sync` record so a single
/// borrow reads or updates it as a unit.
#[derive(Clone, Copy, Debug)]
struct DynamicEffectState {
    /// Reference count.
    ref_count: u32,
    /// SetFloatParams(15). The constructor zeroes only the second and third values (here all 0).
    float_params: [f32; 3],
    /// Started.
    is_started: u8,
    /// The effects manager has "<name>_collide".
    has_collide_effect: u8,
}

/// The dynamic particle effect. It is a component effect with a reference count.
pub struct DynamicParticleEffect {
    /// First transform of `SetTransforms`.
    pub transform_a: RefCell<Transform>,
    /// Second transform of `SetTransforms`.
    pub transform_b: RefCell<Transform>,
    /// The model instance, with an extra reference taken.
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The particle in the system (Start/Stop; the constructor leaves it unset, here None).
    pub particle: RefCell<Option<ParticleRef>>,
    /// The description, with an extra reference taken.
    pub description: RefCell<Option<Rc<RefCell<DynamicParticleDescriptionData>>>>,
    /// The slave visual effect.
    pub slave: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// Plain scalar state, see [`DynamicEffectState`].
    st: RefCell<DynamicEffectState>,
}

impl DynamicParticleEffect {
    /// Current `ref_count`.
    pub(crate) fn ref_count(&self) -> u32 {
        self.st.borrow().ref_count
    }
    /// Sets `ref_count`.
    pub(crate) fn set_ref_count(&self, v: u32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Current `float_params`.
    pub(crate) fn float_params(&self) -> [f32; 3] {
        self.st.borrow().float_params
    }
    /// Sets `float_params`.
    pub(crate) fn set_float_params(&self, v: [f32; 3]) {
        self.st.borrow_mut().float_params = v;
    }
    /// Current `is_started`.
    pub(crate) fn started(&self) -> u8 {
        self.st.borrow().is_started
    }
    /// Sets `is_started`.
    pub(crate) fn set_started(&self, v: u8) {
        self.st.borrow_mut().is_started = v;
    }
    /// Current `has_collide_effect`.
    pub(crate) fn has_collide_effect(&self) -> u8 {
        self.st.borrow().has_collide_effect
    }
    /// Sets `has_collide_effect`.
    pub(crate) fn set_has_collide_effect(&self, v: u8) {
        self.st.borrow_mut().has_collide_effect = v;
    }
}

impl Default for DynamicParticleEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicParticleEffect {
    /// Both transforms start as identity (zero rotation, translation `k_zero`, scale 1.0). The model, description, slave and both flags start zeroed.
    pub fn new() -> Self {
        DynamicParticleEffect {
            st: RefCell::new(DynamicEffectState {
                ref_count: 0,
                float_params: [0.0; 3],
                is_started: 0,
                has_collide_effect: 0,
            }),
            transform_a: RefCell::new(identity_transform()),
            transform_b: RefCell::new(identity_transform()),
            model: RefCell::new(None),
            particle: RefCell::new(None),
            description: RefCell::new(None),
            slave: RefCell::new(None),
        }
    }

    /// Returns true.
    pub fn init(&self) -> bool {
        true
    }

    /// Does nothing.
    pub fn shutdown(&self) {}

    /// Does nothing.
    pub fn set_target(&self, _target: &Vector3) {}

    /// Does nothing.
    pub fn set_global_params(&self, _params: Option<Rc<GlobalEffectParams>>) {}

    /// Setting the same model pointer does nothing. Otherwise the new model is retained, stored, and the old one released.
    pub fn set_model(&self, m: Option<&Rc<dyn ModelInstanceInterface>>) {
        let same = match (&*self.model.borrow(), m) {
            (Some(a), Some(b)) => addr(a) == addr(b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.model.replace(m.cloned());
        drop(old);
    }

    /// An id of 0 does nothing. Otherwise the model resource is looked up by id; if found, the old instance is released and replaced with a new instance from that resource, then the resource is released. No value is returned.
    pub fn set_model_id(&self, id: u32) {
        if id == 0 {
            return;
        }
        let key = PersistResourceKey { type_id: SCENE_MODEL_TYPE, group_id: SCENE_MODEL_GROUP, instance_id: id };
        let rm = ctx().try_rm().expect("SL::spRM");
        let res = av_api::sl::rm_get::<dyn ResModelInterface>(&*rm, &key);
        if let Some(r) = res {
            let old = self.model.borrow_mut().take();
            drop(old);
            let mut slot = None;
            r.get_model_instance(0, &mut slot);
            *self.model.borrow_mut() = slot;
        }
    }

    /// Swaps the description, retaining the new one before releasing the old. If there is a model list, one entry is picked at random with a single RNG draw. Otherwise, if the id is outside {0, -1}, the model is set from that id. Then the collide flag is set to whether a visual effect named `"<name>_collide"` exists.
    pub fn set_description(&self, desc: &Rc<RefCell<DynamicParticleDescriptionData>>) {
        let same = self.description.borrow().as_ref().is_some_and(|d| Rc::ptr_eq(d, desc));
        if !same {
            let old = self.description.replace(Some(desc.clone()));
            drop(old);
        }
        let (id, ids) = {
            let d = desc.borrow();
            (d.field_48.cast_unsigned(), d.vector_50.clone())
        };
        if id.wrapping_add(1) >= 2 || !ids.is_empty() {
            if ids.is_empty() {
                self.set_model_id(id);
            } else {
                let i = with_m_random(|r| r.random_uint32_uniform(ids.len().trunc::<u32>())).cast_signed();
                self.set_model_id(ids[i.wrap::<usize>()]);
            }
        }
        let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager");
        let name = {
            let d = self.description.borrow();
            format!("{}_collide", d.as_ref().expect("description").borrow().string_18)
        };
        let has = mgr.has_visual_effect(&name);
        self.set_has_collide_effect(u8::from(has));
    }

    /// Attaches an effect as a slave. The slave `"default_dynparticle_slave"` is created on first use and started immediately with transition 0. The effect's component effect is then added to the slave. Always returns false.
    pub fn attach_slave_effect(&self, effect: &Rc<dyn VisualEffectInterface>, t: Option<&Transform>) -> bool {
        if self.slave.borrow().is_none() {
            let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager");
            let mut out = None;
            mgr.create_visual_effect_by_name(SLAVE_EFFECT_NAME, &mut out);
            *self.slave.borrow_mut() = out;
            let Some(s) = self.slave.borrow().clone() else { return false };
            s.start(VisualEffectTransitionType(0));
            if self.slave.borrow().is_none() {
                return false;
            }
        }
        let Some(comp) = effect.clone().as_component_effect() else {
            return false;
        };
        let s = self.slave.borrow().clone().expect("slave");
        s.add_component_effect(Some(&comp), t);
        drop(comp);
        false
    }
}

impl DynamicParticleEffect {
    /// Creates the shared dynamic particle system on first use, initialises it, and returns it.
    pub fn init_dynamic_particle_system() -> Rc<DynamicParticleSystem> {
        Self::init_dynamic_particle_system_with(&sl_atm)
    }

    /// [`Self::init_dynamic_particle_system`] with the `SL::ATM()` given.
    pub fn init_dynamic_particle_system_with(atm: AtmSource) -> Rc<DynamicParticleSystem> {
        let s = if let Some(s) = dynamic_system() {
            s
        } else {
            let s = DynamicParticleSystem::new();
            set_sp_dynamic_system(Some(s.clone()));
            dynamic_system().expect("spDynamicSystem")
        };
        s.init_with(atm);
        dynamic_system().expect("spDynamicSystem")
    }

    /// Shuts down the shared particle system. When the last user goes, it is released and the shared global is cleared. Returns nothing.
    pub fn shutdown_dynamic_particle_system() {
        Self::shutdown_dynamic_particle_system_with(&sl_atm);
    }

    /// [`Self::shutdown_dynamic_particle_system`] with the `SL::ATM()` given.
    pub fn shutdown_dynamic_particle_system_with(atm: AtmSource) {
        let s = dynamic_system().expect("spDynamicSystem (the original reads null)");
        if !s.shutdown_with(atm) {
            return;
        }
        set_sp_dynamic_system(None);
    }

    /// Starts the effect with the given transition and ATM source. Without a model, it only clears the started flag. If not yet started, it marks the effect started, initialises the shared particle system, and computes the model's bounds (starting from min (1, 1, 1) and max (0, 0, 0)). It then sets the particle's body from the first transform, the float params and the description, and adds the particle to the system. With a description name, it creates the `"<name>_slave"` visual effect, replacing any previous slave, and starts it. If that slave started, the particle's transform is passed to it as its source transform.
    pub fn start_with(&self, transition: VisualEffectTransitionType, atm: AtmSource) {
        let Some(model) = self.model.borrow().clone() else {
            self.set_started(0);
            return;
        };
        if self.started() != 0 {
            return;
        }
        self.set_started(1);
        let sys = Self::init_dynamic_particle_system_with(atm);
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        model.get_bounds(&mut bb);
        // Takes the box's x and z size (max minus min), then subtracts 0.5 from each.
        let dx = bb.max.x - bb.min.x;
        let dy = bb.max.y - bb.min.y;
        let dz = bb.max.z - bb.min.z;
        let wx = dx + -0.5f32;
        let wz = dz + -0.5f32;
        let half_y = dy * 0.5f32;
        let (ta_x, ta_y, ta_z, r0x, r0z) = {
            let t = self.transform_a.borrow();
            (t.trans_scale[0], t.trans_scale[1], t.trans_scale[2], t.rot.rows[0].x, t.rot.rows[0].z)
        };
        let fp = self.float_params();
        let d = self.description.borrow().clone().expect("Start without description (the original reads null)");
        let mut od = ObjectDesc::default();
        {
            let d = d.borrow();
            od.pos = [ta_x, ta_z];
            od.vel = [fp[0], fp[2]];
            od.z = ta_y + half_y;
            od.vz = fp[1];
            // The angle is the negated atan2 of the two components.
            od.angle = -framework::x86_libm::atan2f(r0x, r0z);
            od.angular_vel = 0.0;
            od.half_size = [wx * 0.5f32, wz * 0.5f32];
            od.half_height = half_y;
            // Inverse mass: 1/mass when mass is positive, otherwise (including NaN) 1e6.
            let mass = f32::from_bits(d.scale.cast_unsigned());
            od.inv_mass = if 0.0f32 < mass { 1.0f32 / mass } else { 1000000.0f32 };
            od.friction = [f32::from_bits(d.field_38.cast_unsigned()), f32::from_bits(d.field_3c.cast_unsigned())];
            od.angular_friction = f32::from_bits(d.field_40.cast_unsigned());
            od.has_friction = f32::from_bits(d.field_38.cast_unsigned()) > 0.0
                || f32::from_bits(d.field_3c.cast_unsigned()) > 0.0
                || f32::from_bits(d.field_40.cast_unsigned()) > 0.0;
            // accel 0, `k_zero`, and two zero fields: the default.
        }
        let p = sys.add_particle(&od, Some(&model));
        *self.particle.borrow_mut() = Some(p.clone());
        let name = d.borrow().string_18.clone();
        if name.is_empty() {
            return;
        }
        let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager (the original reads null)");
        let slave_name = format!("{name}_slave");
        // `movq $0, (%r15)` then the Release of the old slave, before the call.
        let old = self.slave.borrow_mut().take();
        drop(old);
        let mut out = None;
        let ok = mgr.create_visual_effect_by_name(&slave_name, &mut out);
        *self.slave.borrow_mut() = out;
        if !ok {
            return;
        }
        let Some(s) = self.slave.borrow().clone() else {
            panic!("CreateVisualEffect true with a null slave (the original crashes in Start)");
        };
        s.start(transition);
        let Some(s) = self.slave.borrow().clone() else { return };
        if !s.is_started() {
            return;
        }
        let t = p.borrow().transform.clone();
        s.set_source_transform(&t);
    }

    /// Stops a started effect with the given transition and ATM source. Only a started effect is affected: it is marked not started, and its slave is stopped with the same transition and released. The particle is removed from the system, then the system is shut down. If this was the last user, the system is released and the shared global is cleared.
    pub fn stop_with(&self, transition: VisualEffectTransitionType, atm: AtmSource) {
        if self.started() == 0 {
            return;
        }
        self.set_started(0);
        let slave = self.slave.borrow().clone();
        if let Some(s) = slave {
            s.stop(transition);
            drop(s);
            let old = self.slave.borrow_mut().take();
            drop(old);
        }
        let p = self.particle.borrow().clone();
        if let Some(p) = p {
            dynamic_system().expect("spDynamicSystem (the original reads null)").delete_particle(&p);
            *self.particle.borrow_mut() = None;
        }
        let s = dynamic_system().expect("spDynamicSystem (the original reads null)");
        if !s.shutdown_with(atm) {
            return;
        }
        set_sp_dynamic_system(None);
    }
}

impl Drop for DynamicParticleEffect {
    /// Releases the slave, the description and the model, in that order.
    fn drop(&mut self) {
        drop(self.slave.get_mut().take());
        drop(self.description.get_mut().take());
        drop(self.model.get_mut().take());
    }
}

impl ComponentEffect for DynamicParticleEffect {
    /// Starts the effect; see [`DynamicParticleEffect::start_with`].
    fn start(&self, transition: VisualEffectTransitionType) {
        self.start_with(transition, &sl_atm);
    }

    /// Stops the effect; see [`DynamicParticleEffect::stop_with`].
    fn stop(&self, transition: VisualEffectTransitionType) {
        self.stop_with(transition, &sl_atm);
    }

    /// Whether the effect is currently started.
    fn is_started(&self) -> bool {
        self.started() != 0
    }

    /// Assigns both transforms (source and effect) by copying their contents.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        self.transform_a.borrow_mut().assign(source);
        self.transform_b.borrow_mut().assign(effect);
    }

    /// Applies the effect each frame with `dt`. If the particle has no body, the effect is stopped. If the slave is started, it is given the particle's transform as its source transform. If collisions are enabled on the body, a `"<name>_collide"` effect exists, and the body moves faster than 0.01, the collision count is cleared and that effect is created. If created, its transform gets x along the normalised contact normal `(nx, 0, ny)`, y up, and the contact point as translation, and then it is started.
    fn apply_effect(&self, _dt: f32) {
        let p = self.particle.borrow().clone().expect("ApplyEffect without particle (the original reads null)");
        let obj = p.borrow().object;
        if obj.is_null() {
            self.stop(VisualEffectTransitionType(0));
            return;
        }
        let slave = self.slave.borrow().clone();
        if let Some(s) = slave
            && s.is_started()
        {
            let t = p.borrow().transform.clone();
            s.set_source_transform(&t);
        }
        // SAFETY: the particle's body is a live object of the system's simulator.
        let o = unsafe { &mut *obj };
        if o.collisions == 0 || self.has_collide_effect() == 0 {
            return;
        }
        let v = o.vel;
        let sq = v[1] * v[1] + v[0] * v[0];
        if !(sq.sqrt() > 0.01f32) {
            return;
        }
        o.collisions = 0;
        let mgr = ctx().try_effects_manager().expect("SL::spEffectsManager");
        let name = {
            let d = self.description.borrow();
            format!("{}_collide", d.as_ref().expect("description").borrow().string_18)
        };
        let mut fx: Option<Rc<dyn VisualEffectInterface>> = None;
        let ok = mgr.create_visual_effect_by_name(&name, &mut fx);
        if ok {
            let e = fx.clone().expect("CreateVisualEffect true without effect (the original reads null)");
            let nx = o.contact_normal[0];
            let ny = o.contact_normal[1];
            let s = ny * ny + (nx * nx + 0.0f32);
            let inv = 1.0f32 / s.sqrt();
            let dy = 0.0f32 * inv;
            let dx = nx * inv;
            let dz = ny * inv;
            let c_y = dz * 0.0f32 - 0.0f32 * dx;
            let c_z = dx - dy * 0.0f32;
            let c_x = dy * 0.0f32 - dz;
            let t = Transform {
                generation: 0x02,
                flags: 0x05,
                rot: mat3([dx, 0.0, c_x, dy, 1.0, c_y, dz, 0.0, c_z]),
                trans_scale: [o.contact_point[0], o.contact_point[1], o.contact_point[2], 1.0],
            };
            e.set_source_transform(&t);
            e.start(VisualEffectTransitionType(0));
        }
        drop(fx);
    }

    /// Type 15 stores three floats as the float params (the count is not read) and returns true. Any other type returns false.
    fn set_float_params(&self, param_type: VisualEffectParamType, values: &[f32]) -> bool {
        if param_type.0 != 15 {
            return false;
        }
        self.set_float_params([values[0], values[1], values[2]]);
        true
    }

    /// Void params: type 16 stores the low 32 bits of the first pointer as the particle's id. Type 17 links the particle given by the first pointer with this particle's id in the system. Type 7 sets the model from the first pointer, an `Rc<dyn ModelInstanceInterface>` (null means none). Type 18 attaches the effect from the first pointer, an `Rc<dyn VisualEffectInterface>`, using the transform from the second pointer (or null). These return true; any other type returns false. The count is not read.
    fn set_void_params(&self, param_type: VisualEffectParamType, values: &[*mut c_void]) -> bool {
        match param_type.0 {
            16 => {
                let p = self
                    .particle
                    .borrow()
                    .clone()
                    .expect("SetVoidParams(16) without particle (the original reads null)");
                p.borrow_mut().id = (values[0] as usize).trunc::<u32>();
                true
            }
            18 => {
                // SAFETY: the caller's convention above: values[0] points to a live Rc, values[1] to a
                // transform or is null.
                let e = unsafe { (values[0] as *const Rc<dyn VisualEffectInterface>).as_ref() };
                // SAFETY: same convention: values[1] is a live transform or null.
                let t = unsafe { (values[1] as *const Transform).as_ref() };
                let e = e.expect("SetVoidParams(18) without effect (the original reads null)");
                self.attach_slave_effect(e, t);
                true
            }
            7 => {
                // SAFETY: the caller's convention above: values[0] points to a live Rc or is null.
                let m = unsafe { (values[0] as *const Rc<dyn ModelInstanceInterface>).as_ref() };
                self.set_model(m);
                true
            }
            17 => {
                let a = (values[0] as usize).trunc::<u32>();
                let b = self
                    .particle
                    .borrow()
                    .as_ref()
                    .expect("SetVoidParams(17) without particle (the original reads null)")
                    .borrow()
                    .id;
                dynamic_system().expect("spDynamicSystem (the original reads null)").link_particles(a, b);
                true
            }
            _ => false,
        }
    }

    /// Increments the reference count.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count().wrapping_add(1);
        self.set_ref_count(n);
        n
    }

    /// Decrements the reference count. The memory belongs to the owner's `Rc`.
    fn release(&self) -> u32 {
        let n = self.ref_count().wrapping_sub(1);
        self.set_ref_count(n);
        n
    }
}

#[cfg(test)]
mod tests_system_and_effect;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_records_are_send_and_sync() {
        assert_send_sync::<ParticleSystemState>();
        assert_send_sync::<DynamicEffectState>();
    }

    #[test]
    fn effect_state_round_trips_without_borrow_conflicts() {
        let e = DynamicParticleEffect::new();
        assert_eq!(e.started(), 0);
        assert_eq!(e.has_collide_effect(), 0);
        e.set_float_params(e.float_params().map(|v| v + 1.0));
        e.set_started(1);
        e.set_ref_count(e.ref_count() + 1);
        assert_eq!(e.float_params(), [1.0; 3]);
        assert_eq!((e.started(), e.ref_count()), (1, 1));
    }
}
