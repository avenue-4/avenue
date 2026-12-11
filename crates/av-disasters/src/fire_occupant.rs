//! Fire occupant state: the base occupant is embedded first, followed by the top and side flame counts, a counter, the current stage and max stage, the hosed count, the target, the flame list and the family. The struct is 0xb0 bytes.
//! Points on the target's model are gathered by [`get_points_on_model`].

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use ::av_lib::occupant::Occupant;
use ::av_lib::property::PropertyHelp;
use av_api::prelude::ctx;
use av_iface::*;
use framework::random::Random;

use ::av_scene3d::res_model::{IndexArray, PrimitiveArray, VertexArray};

use crate::disaster_manager_fire::{
    FireOccupantOps, FireRef, OCCUPANT_TYPE_BUILDING, OCCUPANT_TYPE_FLORA, PROP_ON_FIRE, side_fire_curve,
    top_fire_curve,
};
use crate::flame::Flame;
use crate::triangle_rec::TriangleRec;

/// Class ID of the fire occupant.
pub const CLSID_FIRE_OCCUPANT: u32 = 0x29d2_5f1d;
/// Occupant type set when the occupant is constructed.
pub const OCCUPANT_TYPE_FIRE: u32 = 0x69d2_5c5f;
/// Version written first on save and required on load.
pub const FIRE_OCCUPANT_VERSION: u16 = 3;
/// Property holding the target's max fire stage, read by `SetTarget`. Defaults to 2 when the property is absent.
pub const PROP_MAX_FIRE_STAGE: u32 = 0x49be_da31;
/// Occupant group added during Init.
pub const FIRE_OCCUPANT_GROUP_ID: u32 = 0x5005;
/// Automata occupant group started for a burning prop in `SetTarget`.
pub const FIRE_OCCUPANT_GROUP: &str = "fire_occupant";
/// Salt `XORed` into the random generator's seed at startup.
pub const RANDOM_SEED_XOR: u32 = 0xec09_c147;

/// `FirePoint` (20 B): what `GetPointsOnModel` gives per flame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FirePoint {
    pub pos: [f32; 3],
    /// The side flag, copied as a byte to the flame's second byte.
    pub side: u8,
    /// The rotation of the flame.
    pub rotation: u32,
}

/// Returns the current 3D view level. Unlike the other checks, `CreateFlames` does not test whether the 3D view exists first.
fn view3d_level() -> i32 {
    ctx().view3d().get_current_view_level()
}

/// The signature of [`get_points_on_model`].
pub type PointsOnModel = fn(u32, Option<&Rc<dyn OccupantInterface>>, &mut Vec<FirePoint>) -> bool;

#[cfg(test)]
thread_local! {
    /// Test seam: tests install a replacement for get_points_on_model through this hook.
    pub(crate) static POINTS_HOOK: Cell<Option<PointsOnModel>> = const { Cell::new(None) };
}

/// `GetPointsOnModel` as `CreateFlames` and `ViewUpdate` call it.
fn points_on_model(n: u32, t: Option<&Rc<dyn OccupantInterface>>, out: &mut Vec<FirePoint>) -> bool {
    #[cfg(test)]
    if let Some(f) = POINTS_HOOK.with(|h| h.get()) {
        return f(n, t, out);
    }
    get_points_on_model(n, t, out)
}

/// One triangle as phase 1 of [`get_points_on_model`] collects it: the model instance (its
/// transform) and the three vertex positions.
type RawTriangle = (usize, [Vector3; 3]);

/// Reads the first 12 bytes of vertex i, at data + i * stride, where the stride is the array's 16-bit stride field.
/// Returns None when the stride is under 12 bytes or the vertex lies outside the data.
fn vertex_at(va: &VertexArray, i: u16) -> Option<Vector3> {
    if va.stride < 12 {
        return None;
    }
    let o = usize::from(i) * usize::from(va.stride);
    if o + 12 > va.data.len() {
        return None;
    }
    let p = va.position(usize::from(i));
    Some(Vector3 { x: p[0], y: p[1], z: p[2] })
}

/// Gathers candidate fire points on the target's model. Returns false when there is nothing usable.
/// The target's placeable object is fetched (none gives false), then its model count (zero gives false) and its models. `GetModels` may lower the count. For each model it takes the transform and queries the mesh-and-material interface. For each mesh it counts the indices of the first primitive, reads them three at a time as triangles, and accumulates each triangle's area across all models. If there are no triangles it returns false.
/// Otherwise it resizes out to n and draws n points from a generator seeded with 0xffffffff. For each point, a uniform value in 0..total picks the first triangle whose cumulative area (as f64) is not below it; a NaN cumulative area stops the search. The first barycentric weight a is a uniform f32, and the remainder 1 - a is split by a second uniform draw. The point is v0*a + v1*b + v2*c plus the unit normal, then rotated, scaled and translated. The side flag is the facing-up byte and the rotation is the axis. All arithmetic is f32, in a fixed order.
/// Triangles are built in a second pass, after all virtual calls, so they can borrow the transforms and vertices. `TriangleRec::new` is pure. Reading past the end (a model count raised by `GetModels`, a missing primitive, or a draw past the total) panics instead of reading out-of-bounds memory.
pub fn get_points_on_model(n: u32, target: Option<&Rc<dyn OccupantInterface>>, out: &mut Vec<FirePoint>) -> bool {
    let t = target.expect("GetPointsOnModel: null occupant (the original dereferences it)");
    let Some(po) = t.get_placeable_object() else {
        return false;
    };
    let mut count = po.get_model_count().cast_unsigned();
    if count == 0 {
        return false;
    }
    let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
    po.get_models(&mut models, &mut count);
    let mut transforms: Vec<Transform> = vec![Transform::default(); count as usize];
    // Phase one: makes the virtual calls in order and collects raw triangle data.
    let mut raw: Vec<RawTriangle> = Vec::new();
    let mut i = 0u32;
    while i < count {
        let inst = models[i as usize].clone().expect("GetPointsOnModel: null cIS3DModelInstance");
        inst.get_transform(&mut transforms[i as usize]);
        if let Some(mm) = inst.as_mesh_and_material() {
            let nm = mm.mesh_count().cast_unsigned();
            let mut m = 0u32;
            while m < nm {
                // SAFETY: Mesh(m) (slot 5) is an interior pointer to a ModelMesh whose three
                // fields are the `Arc::into_raw` of the vertex, index and primitive arrays (the
                // av_iface convention, as model_processor.rs and the av_effects read them).
                let mesh = unsafe { &*mm.mesh_mut(m) };
                // A mesh without a primitive, vertex or index array has no usable triangles.
                if mesh.primitives.is_null() || mesh.vertices.is_null() || mesh.indices.is_null() {
                    m += 1;
                    continue;
                }
                // SAFETY: `f10` is the `Arc::into_raw` of the primitive array (convention above); the mesh keeps it alive.
                let prims = unsafe { &*(mesh.primitives as *const PrimitiveArray) };
                let Some(p0) = prims.prims.first() else {
                    m += 1;
                    continue;
                };
                // SAFETY: `f0` is the `Arc::into_raw` of the vertex array (convention above); the mesh keeps it alive.
                let va = unsafe { &*(mesh.vertices as *const VertexArray) };
                // SAFETY: `f8` is the `Arc::into_raw` of the index array (convention above); the mesh keeps it alive.
                let ia = unsafe { &*(mesh.indices as *const IndexArray) };
                let nidx = (p0.count as usize).min(ia.indices.len());
                let mut k = 0usize;
                while k + 2 < nidx {
                    if let (Some(a), Some(b), Some(c)) = (
                        vertex_at(va, ia.indices[k]),
                        vertex_at(va, ia.indices[k + 1]),
                        vertex_at(va, ia.indices[k + 2]),
                    ) {
                        raw.push((i as usize, [a, b, c]));
                    }
                    k += 3;
                }
                m += 1;
            }
        }
        i += 1;
    }
    // Phase two: builds the triangle records in order, keeping a running total area.
    let mut area = 0.0f32;
    let mut recs: Vec<TriangleRec<'_>> = Vec::with_capacity(raw.len());
    for (ti, v) in &raw {
        let r = TriangleRec::new(area, &transforms[*ti], &v[0], &v[1], &v[2]);
        area = r.cumulative_area;
        recs.push(r);
    }
    if recs.is_empty() {
        return false;
    }
    out.resize(n as usize, FirePoint::default());
    let mut rng = Random::new(0xffff_ffff);
    let total = f64::from(area);
    let cnt = recs.len().trunc::<u32>() as usize;
    for p in out.iter_mut().take(n as usize) {
        let r = rng.random_double_range_uniform(0.0, total);
        let mut j = 0usize;
        while j < cnt {
            if !(r > f64::from(recs[j].cumulative_area)) {
                break;
            }
            j += 1;
        }
        let a = rng.random_double_uniform().to_f32_lossy();
        let rest = 1.0f32 - a;
        let b = rng.random_double_range_uniform(0.0, f64::from(rest)).to_f32_lossy();
        let c = rest - b;
        let tr = &recs[j];
        let (seed, running_total, tri_index) = (tr.v0, tr.v1, tr.v2);
        let mut x = tri_index.x * c + (running_total.x * b + seed.x * a);
        let mut y = tri_index.y * c + (running_total.y * b + seed.y * a);
        let mut z = tri_index.z * c + (running_total.z * b + seed.z * a);
        x += tr.normal.x;
        y += tr.normal.y;
        z += tr.normal.z;
        let m = tr.transform;
        let rw = &m.rot.rows;
        let tx = rw[0].z * z + (rw[0].x * x + rw[0].y * y);
        let ty = rw[1].z * z + (rw[1].x * x + rw[1].y * y);
        let tz = z * rw[2].z + (x * rw[2].x + y * rw[2].y);
        let s = m.trans_scale[3];
        *p = FirePoint {
            pos: [tx * s + m.trans_scale[0], ty * s + m.trans_scale[1], tz * s + m.trans_scale[2]],
            side: u8::from(tr.facing_up),
            rotation: tr.axis,
        };
    }
    true
}

thread_local! {
    /// Shared random generator (a Random) for this module.
    static RANDOM: RefCell<Option<Random>> = const { RefCell::new(None) };
}

/// Shared random generator, built at startup with a seed of the local time in seconds `XORed` with the salt. The first use seeds it if nothing has. Draws happen sequentially in call order.
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    RANDOM.with(|s| {
        let mut g = s.borrow_mut();
        f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
    })
}

/// Replaces sRandom (tests).
pub fn set_s_random(r: Random) {
    RANDOM.with(|s| *s.borrow_mut() = Some(r.game_static()));
}

/// Evaluates a response curve at x through the shared av_lib response-curve code, the same implementation the fire disaster manager uses.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut rc = ::av_lib::response_curve::ResponseCurve::new();
    rc.set_data(&pts);
    rc.get_output_value(x)
}

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_u32;
use framework::cast::*;

/// Rounds to the nearest integer, ties to even, using the add-and-subtract of 1.5 * 2^23 trick.
fn magic_round(v: f32) -> u32 {
    (v + 12_582_912.0f32).to_bits().wrapping_sub(0x4b40_0000)
}

fn same_occupant(a: Option<&Rc<dyn OccupantInterface>>, b: Option<&Rc<dyn OccupantInterface>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => Rc::as_ptr(x).cast::<()>() == Rc::as_ptr(y).cast::<()>(),
        (None, None) => true,
        _ => false,
    }
}

/// FireOccupant.
pub struct FireOccupant {
    /// The base occupant that this fire occupant builds on.
    pub occ: Occupant,
    /// The number of flames on top of the target, as set by `SetTarget` (`top_count`).
    top_count: Cell<u32>,
    /// The number of flames on the sides.
    side_count: Cell<u32>,
    counter: Cell<u32>,
    stage: Cell<u32>,
    max_stage: Cell<u32>,
    hosed: Cell<u32>,
    /// The extinguishing state, set by `Extinguish`.
    extinguishing: Cell<i32>,
    /// The target occupant this fire is on. Holds a reference to it.
    target: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The list of flames on the occupant.
    // Each flame is handed out by pointer while the list grows, so every one keeps its own allocation.
    #[allow(clippy::vec_box)]
    flames: RefCell<Vec<Box<Flame>>>,
    /// Whether the flames came from `GetPointsOnModel`.
    flames_from_model: Cell<bool>,
    family: Cell<u32>,
    /// Self handle: `as_occupant`, `self_occupant` (`sc4_occupant_impl`!) hand out `this` from `&self` methods no `Rc` reaches.
    me: Weak<FireOccupant>,
}

impl FireOccupant {
    /// Creates a new fire occupant: the base occupant is set up, counts and counter are zero, stage is 0xffffffff, max stage and hosed count are zero, there is no target, the flame list is empty, and the occupant type is set. The family field is left uninitialised by the C++ constructor; it is zero here.
    pub fn new() -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_FIRE);
        let fire = Rc::new_cyclic(|me| FireOccupant {
            occ,
            top_count: Cell::new(0),
            side_count: Cell::new(0),
            counter: Cell::new(0),
            stage: Cell::new(0xffff_ffff),
            max_stage: Cell::new(0),
            hosed: Cell::new(0),
            extinguishing: Cell::new(0),
            target: RefCell::new(None),
            flames: RefCell::new(Vec::new()),
            flames_from_model: Cell::new(false),
            family: Cell::new(0),
            me: me.clone(),
        });
        THREAD_STATE.with(|tls| tls.fire_occupants.publish(&fire));
        fire
    }

    /// The fire behind a fire-occupant handle, read from this crate's typed slot. None when the handle is not a fire this crate created.
    pub fn concrete_of(f: &Rc<dyn FireOccupantInterface>) -> Option<Rc<Self>> {
        THREAD_STATE.with(|tls| tls.fire_occupants.get(f))
    }

    /// The flame counts as `SetTarget` leaves them (used by tests).
    pub fn set_flame_counts(&self, top: u32, side: u32) {
        self.top_count.set(top);
        self.side_count.set(side);
    }

    /// Puts `t` in the target slot without the property and flame work of `SetTarget` (used by tests).
    #[cfg(test)]
    pub(crate) fn test_put_target(&self, t: Option<Rc<dyn OccupantInterface>>) {
        *self.target.borrow_mut() = t;
    }

    /// The flames.
    pub fn flames(&self) -> std::cell::Ref<'_, Vec<Box<Flame>>> {
        self.flames.borrow()
    }

    pub fn flames_from_model(&self) -> bool {
        self.flames_from_model.get()
    }

    fn target(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.target.borrow().clone()
    }

    /// Adds the argument to the hosed count. A negative amount larger than the current count sets it to zero.
    pub fn set_hosed_impl(&self, a: i32) {
        let h = self.hosed.get();
        let v = if a < 0 {
            if h > a.wrapping_neg().cast_unsigned() { h.wrapping_add(a.cast_unsigned()) } else { 0 }
        } else {
            h.wrapping_add(a.cast_unsigned())
        };
        self.hosed.set(v);
    }

    /// Returns the bounding box of the target, or of the base occupant when there is no target.
    pub fn get_bounding_box_impl(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        match self.target() {
            Some(t) => t.get_bounding_box(lo, hi),
            None => self.occ.get_bounding_box(lo, hi),
        }
    }

    /// Sets the target, releasing the previous one and taking a reference to the new one.
    /// Sets the max stage from a property, using 2 when it is absent. Takes the target's box: the top area is dx*dz and the side area is 2*(dz*dy + dx*dy). The top and side fire curves turn these into flame counts, rounded to nearest.
    /// Marks the target as on fire and sets removal flag 2. A building also gets the fire occupant automata group. A missing target is not handled and will crash.
    pub fn set_target_impl(&self, a: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if !same_occupant(self.target.borrow().as_ref(), a) {
            let old = self.target.replace(a.cloned());
            drop(old);
        }
        let a = a.expect("cSC4FireOccupant::SetTarget: null target (the original dereferences it)");
        let mut ms = self.max_stage.get();
        let ok = match a.as_property_holder() {
            Some(h) => prop_u32(&*h, PROP_MAX_FIRE_STAGE, &mut ms),
            None => false,
        };
        self.max_stage.set(if ok { ms } else { 2 });
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        self.get_bounding_box_impl(&mut lo, &mut hi);
        let dx = hi[0] - lo[0];
        let dy = hi[1] - lo[1];
        let dz = hi[2] - lo[2];
        let top = dx * dz;
        let s = dz * dy + dx * dy;
        let side = s + s;
        let top_curve = top_fire_curve().expect("cSC4FireOccupant::mpTopFireCurve null");
        self.top_count.set(magic_round(curve_output(&top_curve.borrow(), top)));
        let side_curve = side_fire_curve().expect("cSC4FireOccupant::mpSideFireCurve null");
        self.side_count.set(magic_round(curve_output(&side_curve.borrow(), side)));
        let t = self.target().expect("cSC4FireOccupant::SetTarget: mTarget");
        if let Some(h) = t.as_property_holder() {
            PropertyHelp::set_property_value_bool(&*h, PROP_ON_FIRE, true);
        }
        t.set_removal_flags(2);
        if t.get_type() != OCCUPANT_TYPE_BUILDING {
            return true;
        }
        let city = ctx().city();
        let acm = city
            .get_automata_controller_manager()
            .expect("cSC4FireOccupant::SetTarget: no automata controller manager (not tested by the original)");
        acm.add_controllers_from_occupant_group_by_name(&EngineString::from_str(FIRE_OCCUPANT_GROUP), Some(&t), None);
        true
    }

    /// Creates the flames. With points from the model (top plus side count), there is one flame per point. Each flame gets the side flag, position and rotation, and is transform-updated. The from-model flag is set.
    /// Without points, uses the target's box (min starts at (1,1,1), max at (0,0,0)) and creates top + side + 1 flames. The loop runs while the count is at most the total, so the total is inclusive. For flora, the box centre sits at min y.
    /// Otherwise the first top flames are top flames at y = max(min y, max y - 1). With more than one, they are placed by two Gaussians over x and z. The rest are side flames on a random face (uniform over 4) with a uniform y.
    /// Off view level 1 the flames are hidden by stopping their effect. Nothing is freed here: this only runs with an empty list, from `set_stage`.
    pub fn create_flames(&self) {
        let mut points: Vec<FirePoint> = Vec::new();
        let view_level = view3d_level();
        let total = self.top_count.get().wrapping_add(self.side_count.get());
        let target = self.target();
        let ok = points_on_model(total, target.as_ref(), &mut points);
        let hide = |f: &mut Flame| {
            if view_level != 1 && f.visible {
                f.visible = false;
                if let Some(e) = &f.effect {
                    e.stop(VisualEffectTransitionType(1));
                }
            }
        };
        if ok {
            // Number of points, truncated to 32 bits.
            let n = points.len().trunc::<u32>();
            let mut out: Vec<Box<Flame>> = Vec::with_capacity(n as usize);
            for p in points.iter().take(n as usize) {
                let mut f = Box::new(Flame::new());
                if !f.active {
                    f.active = true;
                }
                f.side = p.side != 0;
                f.position = Vector3 { x: p.pos[0], y: p.pos[1], z: p.pos[2] };
                f.update_transform();
                f.rotation = p.rotation;
                f.update_transform();
                hide(&mut f);
                out.push(f);
            }
            *self.flames.borrow_mut() = out;
            self.flames_from_model.set(true);
            return;
        }
        let mut lo = [1.0f32, 1.0, 1.0];
        let mut hi = [0.0f32, 0.0, 0.0];
        self.get_bounding_box_impl(&mut lo, &mut hi);
        self.flames.borrow_mut().clear();
        let uniform = |a: f32, b: f32| with_s_random(|r| r.random_double_range_uniform(f64::from(a), f64::from(b)));
        while self.flames.borrow().len() as u64 <= u64::from(total) {
            let mut f = Box::new(Flame::new());
            if !f.active {
                f.active = true;
            }
            let sum_x = lo[0] + hi[0];
            let sum_z = lo[2] + hi[2];
            let ty = target.as_ref().expect("cSC4FireOccupant::CreateFlames: mTarget null").get_type();
            let mut x = sum_x * 0.5f32;
            let mut z = sum_z * 0.5f32;
            let y;
            if ty == OCCUPANT_TYPE_FLORA {
                y = lo[1];
            } else {
                let side = self.flames.borrow().len() as u64 >= u64::from(self.top_count.get());
                f.side = side;
                if side {
                    let r = with_s_random(|r| r.random_uint32_uniform(4));
                    match r {
                        0 => {
                            x = hi[0];
                            z = uniform(lo[2], hi[2]).to_f32_lossy();
                        }
                        1 => {
                            x = uniform(lo[0], hi[0]).to_f32_lossy();
                            z = lo[2];
                        }
                        2 => {
                            x = lo[0];
                            z = uniform(lo[2], hi[2]).to_f32_lossy();
                        }
                        3 => {
                            x = uniform(lo[0], hi[0]).to_f32_lossy();
                            z = hi[2];
                        }
                        _ => {}
                    }
                    let yd = uniform(lo[1], hi[1]);
                    f.rotation = r;
                    f.update_transform();
                    y = yd.to_f32_lossy();
                } else {
                    let a = lo[1];
                    let b = hi[1] + -1.0f32;
                    y = if a > b { a } else { b };
                    if self.top_count.get() > 1 {
                        let gx = with_s_random(|r| r.random_double_range_gaussian(f64::from(lo[0]), f64::from(hi[0])));
                        let gz = with_s_random(|r| r.random_double_range_gaussian(f64::from(lo[2]), f64::from(hi[2])));
                        x = gx.to_f32_lossy();
                        z = gz.to_f32_lossy();
                    }
                }
            }
            f.position = Vector3 { x, y, z };
            f.update_transform();
            hide(&mut f);
            self.flames.borrow_mut().push(f);
        }
    }

    /// Sets the stage. If it is already the same, nothing happens. Otherwise it stores the stage, creates flames if there are none, and updates each flame to the new stage.
    pub fn set_stage_impl(&self, a: u32) {
        if self.stage.get() == a {
            return;
        }
        self.stage.set(a);
        if self.flames.borrow().is_empty() {
            self.create_flames();
        }
        for f in self.flames.borrow_mut().iter_mut() {
            f.update(a);
        }
    }

    /// Shuts the occupant down. If it is not initialised, returns true.
    /// Otherwise shuts down and deletes each flame from the front, and sets the target's on-fire flag to false. It clears removal flag 2 and removes the target's automata controllers, via the city and then via the manager when there is one. The target reference is released, the base occupant is shut down, and true is returned.
    fn occ_shutdown(&self) -> bool {
        if !OccupantInterface::is_initialized(self) {
            return true;
        }
        loop {
            let f = {
                let mut v = self.flames.borrow_mut();
                if v.is_empty() {
                    break;
                }
                v.remove(0)
            };
            let mut f = f;
            f.shutdown();
            drop(f);
        }
        let t = self.target().expect("cSC4FireOccupant::Shutdown: mTarget null (the original dereferences it)");
        if let Some(h) = t.as_property_holder() {
            PropertyHelp::set_property_value_bool(&*h, PROP_ON_FIRE, false);
        }
        t.unset_removal_flags(2);
        let city = ctx().city();
        if let Some(acm) = city.get_automata_controller_manager() {
            acm.remove_controllers(Some(&t));
        }
        drop(t);
        let old = self.target.borrow_mut().take();
        drop(old);
        self.occ.shutdown(self);
        true
    }

    /// Initialises the occupant. If already initialised, returns true.
    /// Otherwise initialises the base occupant, adds the fire occupant group, and activates each inactive flame, updating each to the current stage. Returns true.
    fn occ_init(&self) -> bool {
        if OccupantInterface::is_initialized(self) {
            return true;
        }
        self.occ.init(self);
        OccupantInterface::add_occupant_group(self, FIRE_OCCUPANT_GROUP_ID);
        let stage = self.stage.get();
        for f in self.flames.borrow_mut().iter_mut() {
            if !f.active {
                f.active = true;
            }
            f.update(stage);
        }
        true
    }

    /// Extinguish: if the hosed count is zero, it takes the argument. If it is at least the argument, it is kept; otherwise it becomes zero. Returns the count.
    pub fn extinguish_impl(&self, a: u32) -> u32 {
        let cur = self.extinguishing.get().cast_unsigned();
        let mut a = a;
        if cur != 0 {
            if cur >= a {
                return cur;
            }
            a = 0;
        }
        self.extinguishing.set(a.cast_signed());
        a
    }

    /// Sets visibility on every flame.
    pub fn set_visible_impl(&self, v: bool) {
        for f in self.flames.borrow_mut().iter_mut() {
            f.set_visible(v);
        }
    }

    /// Refreshes model-generated flames for the current view. Does nothing unless the flames came from the model.
    /// The view level is read and discarded on purpose. With the flame count (truncated to 32 bits), it fetches points from the target. If exactly that many points come back, each flame gets the point's side flag, rotation and position. Flames are hidden off view level 1, which is read again at that point.
    pub fn view_update_impl(&self) {
        if !self.flames_from_model.get() {
            return;
        }
        let mut points: Vec<FirePoint> = Vec::new();
        let _ = view3d_level();
        let n = self.flames.borrow().len().trunc::<u32>();
        if n == 0 {
            return;
        }
        let target = self.target();
        if !points_on_model(n, target.as_ref(), &mut points) {
            return;
        }
        if points.len() as u64 != u64::from(n) {
            return;
        }
        let level = view3d_level();
        let mut flames = self.flames.borrow_mut();
        for i in 0..n as usize {
            let p = points[i];
            let f = &mut flames[i];
            f.side = p.side != 0;
            f.rotation = p.rotation;
            f.update_transform();
            f.position = Vector3 { x: p.pos[0], y: p.pos[1], z: p.pos[2] };
            f.update_transform();
            if level != 1 && f.visible {
                f.visible = false;
                if let Some(e) = &f.effect {
                    e.stop(VisualEffectTransitionType(1));
                }
            }
        }
    }

    /// Returns the position of the target, or of the base occupant when there is no target.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        match self.target() {
            Some(t) => t.get_position(p),
            None => self.occ.get_position(p),
        }
    }

    /// Setting the position does nothing for fire occupants.
    fn occ_set_position(&self, _p: &[f32; 3]) {}

    fn occ_get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        self.get_bounding_box_impl(lo, hi);
    }

    /// Writes version 3, the base occupant, the counter, stage, max stage, the target, the flame count and each flame. Returns false if any write fails.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(FIRE_OCCUPANT_VERSION);
        if self.occ.write(self, s) {
            s.set_uint32(self.counter.get());
            s.set_uint32(self.stage.get());
            s.set_uint32(self.max_stage.get());
            let t = self.target();
            ::av_lib::load_save::write_serializable_rc(s, t.as_ref());
            let flames = self.flames.borrow();
            s.set_uint32(flames.len().trunc::<u32>());
            for f in flames.iter() {
                if !f.write(s) {
                    return false;
                }
            }
        }
        !s.get_error()
    }

    /// Reads the occupant state. Returns false for any version other than 3, or if the stream reports an error.
    /// Reads the base occupant, counter, stage and max stage. Releases the old target and reads the new one without adding a reference. Then reads the flames, returning false if one fails. When the stream fails, the version and count start as zero here.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != FIRE_OCCUPANT_VERSION {
            return false;
        }
        if self.occ.read(s) {
            for c in [&self.counter, &self.stage, &self.max_stage] {
                let mut v = c.get();
                s.get_uint32(&mut v);
                c.set(v);
            }
            let old = self.target.borrow_mut().take();
            drop(old);
            let t: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            *self.target.borrow_mut() = t;
            let mut n = 0u32;
            s.get_uint32(&mut n);
            let mut i = 0u32;
            while i < n {
                let mut f = Box::new(Flame::new());
                if !f.read(s) {
                    return false;
                }
                self.flames.borrow_mut().push(f);
                i += 1;
            }
        }
        !s.get_error()
    }
}

impl Drop for FireOccupant {
    /// Drop: frees the flame storage, releases the target, then drops the base occupant. Flames still in the list are dropped with it; Shutdown normally empties the list first.
    fn drop(&mut self) {
        drop(std::mem::take(self.flames.get_mut()));
        drop(self.target.get_mut().take());
    }
}

::av_lib::sc4_occupant_impl!(FireOccupant, occ, self_handle me, kind {
    fn as_fire_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::FireOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::FireOccupantInterface>)
    }
});

impl Object for FireOccupant {
    // Interface lookup checks this class first, then the base occupant's interface through the base and its property holder.
    framework::interfaces! { FireOccupant {
        dyn FireOccupantInterface,
        dyn FireOccupantOps,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn ExemplarPropertyHolderInterface>,
        dyn PropertyHolderInterface => |o| o.occ.holder().clone() as Rc<dyn PropertyHolderInterface>,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The reference count belongs to the base occupant, whose last release runs the final release. This class forwards AddRef to it.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Release forwards to the base occupant's Release.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for FireOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        /// Returns the class ID constant.
        return CLSID_FIRE_OCCUPANT
    }
}

impl FireOccupantInterface for FireOccupant {
    /// Returns the base occupant as an occupant interface reference.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn set_target(&self, a: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.set_target_impl(a)
    }
    fn get_target(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.target()
    }
    fn get_stage(&self) -> i32 {
        self.stage.get().cast_signed()
    }
    fn get_max_stage(&self) -> i32 {
        self.max_stage.get().cast_signed()
    }
    fn set_stage(&self, a: u32) {
        self.set_stage_impl(a);
    }
    fn get_counter(&self) -> i32 {
        self.counter.get().cast_signed()
    }
    fn set_counter(&self, new_counter: u32) {
        self.counter.set(new_counter);
    }
    fn get_hosed(&self) -> i32 {
        self.hosed.get().cast_signed()
    }
    fn set_hosed(&self, a: i32) {
        self.set_hosed_impl(a);
    }
    fn get_family(&self) -> i32 {
        self.family.get().cast_signed()
    }
    fn set_family(&self, new_family: u32) {
        self.family.set(new_family);
    }
}

impl FireOccupantOps for FireOccupant {
    fn get_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        self.get_bounding_box_impl(min, max);
    }
    /// The extinguishing value. `UpdateFire` reads this field.
    fn extinguishing(&self) -> i32 {
        self.extinguishing.get()
    }
    fn init_fire(&self) -> bool {
        self.occ_init()
    }
    fn extinguish_at(&self, now: u32) -> i32 {
        self.extinguish_impl(now).cast_signed()
    }
    fn view_update(&self) {
        self.view_update_impl();
    }
    fn set_visible(&self, v: bool) {
        self.set_visible_impl(v);
    }
}

/// `new FireOccupant()`, for `FireEnv::new_fire_occupant`.
pub fn new_fire_occupant() -> FireRef {
    FireOccupant::new()
}

#[cfg(test)]
mod tests_state;
