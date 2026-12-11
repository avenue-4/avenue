//! `SimFireCrew`: the fire crew a fire truck drops next to a fire or a toxic spill.
//! It is a pedestrian whose truck reference and members sit past the pedestrian base. The base, its constructor, Init, Shutdown, `DoAnimationTick`, Read and Write live in other modules; this file holds the members past the base as `SimFireCrew`. Functions that touch the base or call virtuals of `this` take the assembled object as `this: &dyn SimFireCrewClass`.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use framework::cast::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::types::{GridRect, Vector3};
use av_iface::{
    AutomatonInterface, FireOccupantInterface, Matrix3, ModelInstanceAnimatedInterface, NetworkOccupantInterface,
    OccupantFilterInterface, OccupantInterface, Percentage, Render3DInterface, ToxicOccupantInterface, Transform,
    VisualEffectInterface, VisualEffectTransitionType,
};
use framework::message2::{MessageRef, MessageServer2Interface};

use crate::automata::{AutomatonClass, with_s_random, with_tuning_params};

/// The class id this automaton is registered under.
pub const CLSID_SIM_FIRE_CREW: u32 = 0x4a22_2e4d;

/// Sound IDs sent with the "crew deployed" message, indexed by the competence level.
pub const K_COMPETENCE_SOUND_IDS: [u32; 3] = [0x29de_8fd6, 0xc9de_8ee4, 0xc9de_8ee4];

/// The message posted when the crew is in place.
pub const K_MSG_FIRE_CREW_DEPLOYED: u32 = <msg::CrewDeployed as MessageId>::ID;

/// The message this crew handles itself; its void 1 is the occupant that went away.
pub const K_MSG_FIRE_CREW_TARGET_GONE: u32 = <msg::OccupantRemoved as MessageId>::ID;

/// The reg point that the reg translation initialisation reads: `"regpoint01"`.
pub const K_REG_POINT_NAME: &str = "regpoint01";

/// cos(90°) in float, as the original rotates by it (4.371139e-8).
const COS_90: f32 = 4.371_139e-8;
/// 1/sqrt(2) (0.70710677).
const SQRT_HALF: f32 = 0.707_106_77;

/// The fire truck this crew belongs to: its automaton interface plus the two class slots the crew calls. The fire truck's port implements it.
pub trait FireCrewTruck: AutomatonInterface {
    /// The truck as its class through its self handle: the fire truck's CLSID face (0xaa222b83),
    /// which only the fire truck's leaf answers (with `this`). Port glue, not a slot.
    fn self_fire_truck_class(&self) -> Option<Rc<dyn crate::fire_truck::FireTruckClass>> {
        None
    }
    /// The network occupant of the truck's traffic automaton, if any.
    fn get_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;
    /// The destination the emergency vehicle drives to.
    fn get_dispatch_destination(&self) -> Vector3;
    /// Whether the truck has a point to stream at; if so it is written to `out`.
    /// Implemented by [`crate::fire_truck::FireTruck::stream_target_point`] on the class ([`fire_truck_class`]).
    fn stream_target_point(&self) -> Option<Vector3> {
        crate::fire_truck::FireTruck::stream_target_point(&*fire_truck_class(self))
    }
    /// Called when the crew finishes. No class below the fire truck overrides it, so this is [`crate::fire_truck::FireTruck::handle_crew_finished`].
    fn handle_crew_finished(&self) {
        crate::fire_truck::FireTruck::handle_crew_finished(&*fire_truck_class(self));
    }
}

/// The crew's truck (`truck`, a fire truck) as its class: the fire truck's CLSID face (0xaa222b83),
/// which the truck's leaf object answers with `this` as the class (the static cast of the
/// original).
fn fire_truck_class<T: FireCrewTruck + ?Sized>(t: &T) -> Rc<dyn crate::fire_truck::FireTruckClass> {
    t.self_fire_truck_class().expect("cSC4FireTruck (the crew's +0x3b8; static type of the member)")
}

/// The assembled crew object (pedestrian base plus `SimFireCrew`), for functions that call its virtuals (`MoveTo`, `SetOpacity`, `GetPosition`, `DoAnimationTick`) or reach the base (models, visibility, messages).
pub trait SimFireCrewClass: crate::pedestrian::PedestrianClass {
    /// The members past the pedestrian base.
    fn fire_crew(&self) -> &SimFireCrew;
    /// The message target. Init and Shutdown register it for message 0x99ef1143.
    fn message_target(&self) -> framework::message2::TargetRef;
}

/// What `DoAnimationTick` reaches of the assembled crew besides the members past the base: the direct calls into the base and the base members it reads. [`ClassTickHost`] is the real one; tests hook the two direct calls on both sides.
pub trait FireCrewTickHost {
    /// The members past the pedestrian base.
    fn crew(&self) -> &SimFireCrew;
    /// Runs the pedestrian base's animation tick.
    fn pedestrian_tick(&self, ticks: u32, dt: f32) -> bool;
    /// Checks the given automata flag.
    fn check_automata_flag(&self, automata_flag: u32) -> bool;
    /// `this + 8`, the crew's OccupantInterface.
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;
    /// GetPosition(float*).
    fn get_position(&self, out: &mut [f32; 3]);
    /// The position, read directly.
    fn position(&self) -> Vector3;
    /// The first model (None: the vector is empty).
    fn first_model(&self) -> Option<Rc<dyn ModelInstanceAnimatedInterface>>;
    /// Replaces the model instance under the given persistent resource key, via the automaton base.
    fn replace_model_instance(
        &self,
        model: &Rc<dyn ModelInstanceAnimatedInterface>,
        key: &av_iface::PersistResourceKey,
    );
}

/// The [`FireCrewTickHost`] of an assembled crew.
pub struct ClassTickHost<'a>(pub &'a dyn SimFireCrewClass);

impl FireCrewTickHost for ClassTickHost<'_> {
    fn crew(&self) -> &SimFireCrew {
        self.0.fire_crew()
    }
    fn pedestrian_tick(&self, ticks: u32, dt: f32) -> bool {
        crate::pedestrian::Pedestrian::do_animation_tick(self.0.as_pedestrian_class(), ticks, dt)
    }
    fn check_automata_flag(&self, automata_flag: u32) -> bool {
        AutomatonInterface::check_automata_flag(self.0, automata_flag)
    }
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.0.as_occupant()
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        self.0.get_position(out);
    }
    fn position(&self) -> Vector3 {
        self.0.automaton().position.get()
    }
    fn first_model(&self) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        self.0.automaton().models.borrow().first().cloned()
    }
    fn replace_model_instance(
        &self,
        model: &Rc<dyn ModelInstanceAnimatedInterface>,
        key: &av_iface::PersistResourceKey,
    ) {
        self.0.automaton().replace_model_instance(self.0.as_class(), Some(model), key);
    }
}

/// The truck a Read hands back (an automaton interface) is taken as the fire truck, or as the patrol car for riot police. The class is found by CLSID, fire truck 0xaa222b83 first, then patrol car 0x4a222b98, following the crate's cast convention; its `me_*` gives the `FireCrewTruck` face. If neither matches, it panics, as a wrong-class cast would.
// Passed by value as a plain function to `Option::map` in other modules.
#[allow(clippy::needless_pass_by_value, reason = "passed as a value to Option::map")]
pub fn truck_from_automaton(a: Rc<dyn AutomatonInterface>) -> Rc<dyn FireCrewTruck> {
    if let Some(t) = crate::automata::automaton_class_of(&a).and_then(|c| c.as_fire_truck()) {
        return t.me_fire_truck().expect("cSC4FireTruck: me_fire_truck");
    }
    let p = crate::automata::automaton_class_of(&a)
        .and_then(|c| c.as_patrol_car())
        .expect("cSC4FireTruck/cSC4PatrolCar (static cast in the original)");
    p.me_patrol_car().expect("cSC4PatrolCar: me_patrol_car")
}

/// The members of SimFireCrew past the Pedestrian base (offsets from
/// `tools/sc4skel.py SimFireCrew`).
#[derive(Default)]
pub struct SimFireCrew {
    /// The fire truck, held with an added reference.
    pub truck: RefCell<Option<Rc<dyn FireCrewTruck>>>,
    /// The plain-data members (competence, search counters, aim and splash points, stream timer).
    pub st: RefCell<FireCrewState>,
    /// The two water effects.
    pub effect_3c8: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub effect_3d0: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A list of the translations of "regpoint01", one per frame.
    pub reg_translations: RefCell<Vec<Vector3>>,
    /// The fire being hosed, held with an added reference.
    pub closest_fire: RefCell<Option<Rc<dyn FireOccupantInterface>>>,
    /// The toxic spill being hosed, held with an added reference.
    pub closest_toxic: RefCell<Option<Rc<dyn ToxicOccupantInterface>>>,
    /// The active fire occupant filter, used by `FindTargetsInRadius` when it looks up occupants by
    /// bounding box.
    pub fire_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// The active toxic occupant filter.
    pub toxic_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
}

/// Plain-data members of [`SimFireCrew`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FireCrewState {
    /// How competent the crew is.
    pub competence: Percentage,
    /// The competence level (index into the competence sound ids; 2 = hosed level 1).
    pub competence_level: u8,
    /// Incremented by `FindTargetsInRadius` when a search leaves a target.
    pub target_search_count: i32,
    /// Whether the crowd reaction message was already sent.
    pub crowd_reaction_sent: bool,
    /// The point `SetupFireCrew` aims at.
    pub aim_point: Vector3,
    /// Seconds the water stream has run.
    pub stream_elapsed: f32,
    /// The same point (`SetupFireCrew` writes both).
    pub splash_point: Vector3,
}

plain_state_accessors!(SimFireCrew, st, {
    competence / put_competence: Percentage,
    competence_level / put_competence_level: u8,
    target_search_count / put_target_search_count: i32,
    crowd_reaction_sent / put_crowd_reaction_sent: bool,
    aim_point / put_aim_point: Vector3,
    stream_elapsed / put_stream_elapsed: f32,
    splash_point / put_splash_point: Vector3,
});

fn same_addr<T: ?Sized, U: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<U>>) -> bool {
    a.map(|a| Rc::as_ptr(a).cast::<()>()) == b.map(|b| Rc::as_ptr(b).cast::<()>())
}

/// The identity transform the original builds inline (rows of 1/0, scale 1, both bytes 0).
fn identity_transform() -> Transform {
    let r = |x, y, z| Vector3 { x, y, z };
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 { rows: [r(1.0, 0.0, 0.0), r(0.0, 1.0, 0.0), r(0.0, 0.0, 1.0)] },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

/// `SL::spMS2` as the message server.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as the Render3DInterface (`SL::OnView3DInit`).
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// The camera's view direction, read from the injected view utilities (`view_direction`). It is negated where the crew must face the camera.
pub fn view_utilities_camera_dir() -> [f32; 3] {
    ctx().view_utility_statics().view_direction()
}

/// The vector of transforms named `name` in the animation info's reg point map; `None` when there is no such key. The pointer comes from a model's anim info: the live resource's map of reg points, with keys compared byte-wise.
///
/// # Safety
/// `anim` must be non-null and point into a live resource model for the duration of the call.
pub unsafe fn anim_info_reg_points(anim: *mut av_iface::AnimInfo, name: &str) -> Option<Vec<[f32; 7]>> {
    // SAFETY: the caller guarantees `anim` is non-null and points into a live resource model.
    let res = unsafe { ::av_scene3d::res_com::res_model_of_anim_info(anim) };
    res.reg_points.get(name.as_bytes()).cloned()
}

impl Drop for SimFireCrew {
    /// Releases the members in order: four occupant handles, the translation vector, two further handles, then the truck. The base is dropped afterwards by its owner.
    fn drop(&mut self) {
        drop(self.toxic_filter.take());
        drop(self.fire_filter.take());
        drop(self.closest_toxic.take());
        drop(self.closest_fire.take());
        drop(std::mem::take(&mut *self.reg_translations.borrow_mut()));
        drop(self.effect_3d0.take());
        drop(self.effect_3c8.take());
        drop(self.truck.take());
    }
}

impl SimFireCrew {
    /// Adds a reference by forwarding to the automaton base's count (the assembled object's `Object`).
    pub fn add_ref(this: &dyn SimFireCrewClass) -> u32 {
        framework::refcount::add_ref(this) // Adds a reference through the shared count.
    }

    /// Releases a reference by forwarding to the automaton base.
    pub fn release(this: &dyn SimFireCrewClass) -> u32 {
        framework::refcount::release(this) // Releases a reference through the shared count.
    }

    /// The class id: 0x4a222e4d.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_SIM_FIRE_CREW
    }

    /// Sends a fire crew message: creates a standard message, sets its type, attaches the occupant, sets the four data values, posts it with the flag cleared, then releases it.
    /// `this` is unused, so `SetupFireCrew` can pass any value.
    pub fn send_fire_crew_message(
        msg_type: u32,
        occ: Option<&Rc<dyn OccupantInterface>>,
        d1: u32,
        d2: u32,
        d3: u32,
        d4: u32,
    ) {
        // The three types this sends (0xaa0f3f75, 0x8a0f3f7b, 0xa9e3b6e2) share one payload shape
        // (the occupant in the Object slot, data1..data4), so the CrowdReaction layout fills
        // the typed slot and the legacy wrapper for any of them; the type is the caller's.
        let m = framework::message2::StandardMessage::with_type(msg_type);
        <msg::CrowdReaction as MessageId>::put(
            &msg::CrowdReaction {
                occupant: occ.cloned(),
                data1: u64::from(d1),
                data2: u64::from(d2),
                data3: u64::from(d3),
                data4: u64::from(d4),
            },
            &*m,
        );
        let mr: MessageRef = m;
        // The original calls through SL::spMS2 without a null check.
        ms2().expect("SL::spMS2").message_post(&mr, false);
    }

    /// Reads the first model's animation info (the first model is read without checking that the vector is non-empty). A null info does nothing. If it has a `"regpoint01"` entry, the translation vector is cleared and refilled with the first three floats of each transform (28-byte stride).
    pub fn init_reg_translation_array(this: &dyn SimFireCrewClass) {
        let model = this.automaton().models.borrow()[0].clone();
        let anim = model.get_anim_info();
        if anim.is_null() {
            return;
        }
        // SAFETY: `anim` was tested for null above; the model instance holds its resource for the call.
        let found = unsafe { anim_info_reg_points(anim, K_REG_POINT_NAME) };
        this.fire_crew().set_reg_translations(found.as_deref());
    }

    /// After the map lookup: if the key is not found (`None`) the vector is left alone; if found, it is replaced by the first three floats of each transform.
    pub fn set_reg_translations(&self, found: Option<&[[f32; 7]]>) {
        let Some(transforms) = found else { return };
        let mut v = self.reg_translations.borrow_mut();
        v.clear();
        for t in transforms {
            v.push(Vector3 { x: t[0], y: t[1], z: t[2] });
        }
    }

    /// The hose level SetClosestFire/SetClosestToxicSpill pass: `competence_level != 2 ? (b | 2) : 1`.
    fn hose_level(&self, b: bool) -> i32 {
        if self.competence_level() == 2 { 1 } else { i32::from(b) | 2 }
    }

    /// Sets the closest fire. The level is `if competence_level != 2 { (b | 2) } else { 1 }`. The current fire gets `SetHosed(-level)`; a different fire replaces it, with reference counts updated. The fire now held, when not null, gets `SetHosed(level)`, even if it is the same object as before.
    pub fn set_closest_fire(&self, fire: Option<&Rc<dyn FireOccupantInterface>>, b: bool) {
        let level = self.hose_level(b);
        let old = self.closest_fire.borrow().clone();
        if let Some(old) = &old {
            old.set_hosed(level.wrapping_neg());
        }
        let held = if same_addr(old.as_ref(), fire) {
            old
        } else {
            *self.closest_fire.borrow_mut() = fire.cloned();
            drop(old);
            self.closest_fire.borrow().clone()
        };
        if let Some(f) = held {
            f.set_hosed(level);
        }
    }

    /// Sets the closest toxic spill the same way as the fire, using the toxic `SetHosed`.
    pub fn set_closest_toxic_spill(&self, toxic: Option<&Rc<dyn ToxicOccupantInterface>>, b: bool) {
        let level = self.hose_level(b);
        let old = self.closest_toxic.borrow().clone();
        if let Some(old) = &old {
            old.set_hosed(level.wrapping_neg());
        }
        let held = if same_addr(old.as_ref(), toxic) {
            old
        } else {
            *self.closest_toxic.borrow_mut() = toxic.cloned();
            drop(old);
            self.closest_toxic.borrow().clone()
        };
        if let Some(t) = held {
            t.set_hosed(level);
        }
    }

    /// Clamps a position to the city bounds. Without a city, nothing happens. Otherwise x and z are kept in [0, cells * 16 - 1], using the city's cell counts. `this` is unused.
    pub fn clamp_to_city_bounds(v: &mut Vector3) {
        let Some(city) = ctx().try_city() else { return };
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        Self::clamp_to_cells(cx, cz, v);
    }

    /// The clamp body: `x < 0` becomes 0, and `x >= (cx << 4)` becomes `(cx << 4) - 1.0` (NaN stays as it is). z is handled the same way with `cz`.
    pub fn clamp_to_cells(cx: i32, cz: i32, v: &mut Vector3) {
        let x = v.x;
        if x < 0.0f32 {
            v.x = 0.0;
        } else {
            let max = cx.wrapping_shl(4).to_f32_lossy();
            if x >= max {
                v.x = max + -1.0f32;
            }
        }
        let z = v.z;
        if z < 0.0f32 {
            v.z = 0.0;
        } else {
            let max = cz.wrapping_shl(4).to_f32_lossy();
            if z >= max {
                v.z = max + -1.0f32;
            }
        }
    }

    /// Stores the competence percentage. The competence level is not touched.
    pub fn set_competence(&self, p: &Percentage) {
        self.put_competence(*p);
    }

    /// Places the crew.
    /// The traffic network gives the road altitudes. If the truck is dispatched (dispatch state 5), the crew starts at the truck's position. Unless the state is 16, the direction is the normalized vector from truck to destination (or the truck's orientation when that vector is tiny, length <= 1e-5) and the target is the destination. In state 16 the orientation is turned 90 degrees about y, one way or the other by a random uniform draw (value >= 0x7fffffff means one way), and the target is 48 units along it.
    /// The crew stands at position + dir times a tuning distance (clamped, on the road), facing dir. The hose (second model) sits at position + (dir turned 45 degrees) times another tuning distance, oriented with Z aligned to dir, and is moved in the renderer. Two target fields are set, and the 'deployed' message goes out with the truck's occupant and the sound for the competence level.
    /// If not dispatched, the truck's rotation is turned 90 degrees and the crew stands at position + its -z times a tuning distance. It switches to the other side when that cell is outside the truck's network occupant, and faces the camera.
    /// Then opacity is set to 0, and then to 1 with a tuning fade time. Returns nothing.
    pub fn setup_fire_crew(this: &dyn SimFireCrewClass) {
        let city = ctx().city();
        let net = city.get_traffic_network().expect("cISC4City::GetTrafficNetwork (null: crash in the original)");
        let crew = this.fire_crew();
        let truck = crew.truck.borrow().clone().expect("cSC4SimFireCrew +0x3b8 (null: crash in the original)");
        let (f184, f188, f134) = with_tuning_params(|tp| (tp.floats_184[0], tp.floats_184[1], tp.floats_120[5]));
        if truck.get_dispatch_state().0 == 5 {
            let mut pos = [0.0f32; 3];
            let mut dir = [0.0f32; 3];
            truck.get_position(&mut pos);

            let target: [f32; 3] = if truck.find_state(16).is_none() {
                let dest = truck.get_dispatch_destination();
                let dx = dest.x - pos[0];
                let dy = dest.y - pos[1];
                let dz = dest.z - pos[2];
                dir = [dx, dy, dz];
                let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
                if len > 1e-5f32 {
                    let inv = 1.0f32 / len;
                    dir = [dx * inv, dy * inv, dz * inv];
                } else {
                    truck.get_orientation(&mut dir);
                }
                [dest.x, dest.y, dest.z]
            } else {
                truck.get_orientation(&mut dir);
                let r = with_s_random(av_iface::RandomSuper::random_uint32_uniform_raw);
                let (s, c1, c2, c3) = if r >= 0x7fff_ffff {
                    (-1.0f32, -0.0f32, 0.0f32, 1.0f32)
                } else {
                    (1.0f32, 0.0f32, -0.0f32, -1.0f32)
                };
                let [x, y, z] = dir;
                let a = c2 * x;
                let b = c3 * x;
                let k = x * COS_90;
                let zy = 0.0f32 * y;
                let nx = (zy - k) + s * z;
                let ny = c1 * z + (a + y);
                let nz = (b + zy) - z * COS_90;
                dir = [nx, ny, nz];
                let tx = nx * 16.0f32 * 3.0f32;
                let ty = ny * 16.0f32 * 3.0f32;
                let tz = 16.0f32 * nz * 3.0f32;
                [tx + pos[0], ty + pos[1], tz + pos[2]]
            };
            let mut stand = Vector3 { x: dir[0] * f184 + pos[0], y: dir[1] * f184 + pos[1], z: dir[2] * f184 + pos[2] };
            Self::clamp_to_city_bounds(&mut stand);
            stand.y = net.get_road_altitude(stand.x, stand.z);
            this.move_to(Some(&[stand.x, stand.y, stand.z]), Some(&dir));
            // dir turned 45° about y.
            let [x, y, z] = dir;
            let a = x * SQRT_HALF;
            let b = x * 0.0f32 + y;
            let c = y * 0.0f32;
            let d = a + c;
            let e = SQRT_HALF * z;
            let hx = d + e;
            let hy = z * 0.0f32 + b;
            let hz = (c - a) + e;
            let mut hose = Vector3 { x: hx * f188 + pos[0], y: hy * f188 + pos[1], z: hz * f188 + pos[2] };
            Self::clamp_to_city_bounds(&mut hose);
            hose.y = net.get_road_altitude(hose.x, hose.z);
            let model = this.automaton().models.borrow()[1].clone();
            model.set_position(&hose);
            let rot = av_scene3d::utilities::align_z_to_dir_with_y_up(&[hx, hy, hz]);
            let mut t = identity_transform();
            model.get_transform(&mut t);
            t.rot.rows[0] = Vector3 { x: rot[0], y: rot[1], z: rot[2] };
            t.rot.rows[1] = Vector3 { x: rot[3], y: rot[4], z: rot[5] };
            t.rot.rows[2] = Vector3 { x: rot[6], y: rot[7], z: rot[8] };
            t.flags |= 4;
            t.generation = t.generation.wrapping_add(1);
            model.set_transform(&t);
            let renderer = renderer().expect("SL::spRenderer");
            renderer.move_model(model.as_model_instance().as_ref());
            let target = Vector3 { x: target[0], y: target[1], z: target[2] };
            crew.put_aim_point(target);
            crew.put_splash_point(target);
            let occ = truck.as_occupant();
            let sound = K_COMPETENCE_SOUND_IDS[crew.competence_level() as usize];
            Self::send_fire_crew_message(K_MSG_FIRE_CREW_DEPLOYED, occ.as_ref(), sound, 0, 0, 0);
        } else {
            let mut pos = [0.0f32; 3];
            let mut t = identity_transform();
            truck.get_position(&mut pos);
            truck.get_transform(&mut t);
            t.trans_scale[0] = 0.0;
            t.trans_scale[1] = 0.0;
            t.trans_scale[2] = 0.0;
            let flags = t.flags & 0xfa;
            let m00 = t.rot.rows[0].x;
            let m10 = t.rot.rows[1].x;
            let m20 = t.rot.rows[2].x;
            let m02 = t.rot.rows[0].z;
            let m12 = t.rot.rows[1].z;
            let m22 = t.rot.rows[2].z;
            let n00 = m00 * -COS_90 - m02;
            let n10 = m10 * -COS_90 - m12;
            let n20 = -COS_90 * m20 - m22;
            t.rot.rows[0].x = n00;
            t.rot.rows[1].x = n10;
            t.rot.rows[2].x = n20;
            let n02 = m00 - m02 * COS_90;
            let n12 = m10 - m12 * COS_90;
            let n22 = m20 - m22 * COS_90;
            t.rot.rows[0].z = n02;
            t.rot.rows[1].z = n12;
            t.rot.rows[2].z = n22;
            t.flags = flags | 4;
            t.generation = t.generation.wrapping_add(2);
            // (0, 0, -1) through the turned rotation, times the scale.
            let vx = (t.rot.rows[0].y * 0.0f32 + n00 * 0.0f32) - n02;
            let vy = (t.rot.rows[1].y * 0.0f32 + n10 * 0.0f32) - n12;
            let vz = (n20 * 0.0f32 + 0.0f32 * t.rot.rows[2].y) - n22;
            let scale = t.trans_scale[3];
            let vx = vx * scale;
            let vy = vy * scale;
            let vz = vz * scale;
            let mut stand = Vector3 { x: vx * f188 + pos[0], y: f188 * vy + pos[1], z: f188 * vz + pos[2] };
            if let Some(no) = truck.get_network_occupant() {
                let occ = no.as_occupant().expect("cISC4NetworkOccupant::AsOccupant");
                let mut rect = GridRect { x1: 0i32, y1: 0, x2: 0, y2: 0 };
                occ.get_bounding_city_cells(&mut rect);
                let (mut cx, mut cz) = (0i32, 0i32);
                city.position_to_cell(stand.x, stand.z, &mut cx, &mut cz);
                if cx < rect.x1 || cx > rect.x2 || cz < rect.y1 || cz > rect.y2 {
                    stand = Vector3 { x: pos[0] - vx * f188, y: pos[1] - vy * f188, z: pos[2] - vz * f188 };
                }
            }
            Self::clamp_to_city_bounds(&mut stand);
            stand.y = net.get_road_altitude(stand.x, stand.z);
            let cam = view_utilities_camera_dir();
            let face = [-cam[0], -cam[1], -cam[2]];
            this.move_to(Some(&[stand.x, stand.y, stand.z]), Some(&face));
        }
        this.set_opacity(0.0, 0.0);
        this.set_opacity(1.0, f134);
    }

    /// Finds targets around `pos`. A held fire that lost its target, and a held spill that is no longer active, are dropped. If neither is held, the search takes a box of half-side tuning distance around `pos` (or this crew's position when `pos` is null), unbounded in y, and asks the city's occupant manager for active fires matching a filter. It keeps the nearest fire with a target, or, if there is none, the nearest active toxic spill (matching another filter). With a null `pos`, a candidate must also lie ahead, toward the truck's dispatch destination (normalized dot product > 0).
    /// The winner is recorded as the closest toxic spill (interface 0xabf98cb3) or fire (interface 0x69d25c60), with the hosed flag set to `pos != null`. No winner clears both. A counter counts searches that end with a target. Returns true when a target was already held or one was found.
    pub fn find_targets_in_radius(this: &dyn SimFireCrewClass, pos: Option<&Vector3>) -> bool {
        this.fire_crew().find_targets(pos, |c| this.get_position(c))
    }

    /// The body of the target search on the crew's members. This crew's position is fetched through a closure, and only needed when `pos` is null.
    pub fn find_targets(&self, pos: Option<&Vector3>, get_this_position: impl FnOnce(&mut [f32; 3])) -> bool {
        let crew = self;
        let fire = crew.closest_fire.borrow().clone();
        if let Some(f) = fire
            && f.get_target().is_none()
        {
            crew.set_closest_fire(None, false);
        }
        let toxic = crew.closest_toxic.borrow().clone();
        if let Some(t) = toxic
            && !t.is_active()
        {
            crew.set_closest_toxic_spill(None, false);
        }
        if crew.closest_fire.borrow().is_some() || crew.closest_toxic.borrow().is_some() {
            return true;
        }
        let radius = with_tuning_params(|tp| tp.floats_184[5]);
        let mut center = [0.0f32; 3];
        match pos {
            None => get_this_position(&mut center),
            Some(p) => center = [p.x, p.y, p.z],
        }
        let min = [center[0] - radius, f32::from_bits(0xff7f_ffff), center[2] - radius];
        let max = [radius + center[0], f32::from_bits(0x7f7f_ffff), radius + center[2]];
        let truck = crew.truck.borrow().clone().expect("cSC4SimFireCrew +0x3b8 (null: crash in the original)");
        let dest = truck.get_dispatch_destination();
        let dx = dest.x - center[0];
        let dz = dest.z - center[2];
        let dy = dest.y - center[1];
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("cISC4City::GetOccupantManager (null: crash in the original)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let fire_filter = crew.fire_filter.borrow().clone();
        let toxic_filter = crew.toxic_filter.borrow().clone();
        let fires =
            om.get_occupants_by_b_box_filter(&mut list, Some(&min), Some(&max), fire_filter.as_ref(), 0xffff_ffff);
        let inv = 1.0f32 / (dx * dx + dy * dy + dz * dz).sqrt();
        let dxn = dx * inv;
        let dzn = inv * dz;
        let dyn_ = inv * dy;
        // The candidate test of both loops: nearer than the best and, without `pos`, ahead.
        let nearer = |p: &[f32; 3], best: f32| -> Option<f32> {
            let ex = p[0] - center[0];
            let ez = p[2] - center[2];
            let ey = p[1] - center[1];
            let dist = (ez * ez + (ex * ex + ey * ey)).sqrt();
            if !(best > dist) {
                return None;
            }
            if pos.is_none() {
                let i = 1.0f32 / dist;
                let eyn = ey * i;
                let ezn = ez * i;
                let xx = ex * i * dxn;
                let zz = ezn * dzn;
                let s = xx + eyn * dyn_;
                if !(zz + s > 0.0f32) {
                    return None;
                }
            }
            Some(dist)
        };
        let mut result = false;
        let mut best = f32::MAX;
        let mut chosen: Option<Rc<dyn OccupantInterface>> = None;

        if fires {
            for occ in &list {
                let live = match occ.as_fire_occupant() {
                    Some(f) => f.get_target().is_some(),
                    None => false,
                };
                if !live {
                    continue;
                }
                let mut p = [0.0f32; 3];
                occ.get_position(&mut p);
                if let Some(dist) = nearer(&p, best) {
                    result = true;
                    if !same_addr(chosen.as_ref(), Some(occ)) {
                        chosen = Some(occ.clone());
                    }
                    best = dist;
                }
            }
            om.release_occupant_list(&mut list);
            if chosen.is_some() {
                return crew.finish_find(chosen, pos.is_some(), result);
            }
        }
        let found_toxic: bool =
            om.get_occupants_by_b_box_filter(&mut list, Some(&min), Some(&max), toxic_filter.as_ref(), 0xffff_ffff);
        if !found_toxic {
            crew.set_closest_fire(None, false);
            crew.set_closest_toxic_spill(None, false);
            return crew.finish_find_counter(result);
        }
        for occ in &list {
            let live = match occ.as_toxic_occupant() {
                Some(t) => t.is_active(),
                None => false,
            };
            if !live {
                continue;
            }
            let mut p = [0.0f32; 3];
            occ.get_position(&mut p);
            if let Some(dist) = nearer(&p, best) {
                result = true;
                if !same_addr(chosen.as_ref(), Some(occ)) {
                    chosen = Some(occ.clone());
                }
                best = dist;
            }
        }
        om.release_occupant_list(&mut list);
        if chosen.is_none() {
            crew.set_closest_fire(None, false);
            crew.set_closest_toxic_spill(None, false);
            return crew.finish_find_counter(result);
        }
        crew.finish_find(chosen, pos.is_some(), result)
    }

    /// The tail of the target search: a winning toxic spill clears the fire and sets the spill; a winning fire clears the spill and sets the fire; with no winner both are cleared.
    fn finish_find(&self, chosen: Option<Rc<dyn OccupantInterface>>, b: bool, result: bool) -> bool {
        let occ = chosen.expect("winner");
        if let Some(t) = occ.as_toxic_occupant() {
            self.set_closest_fire(None, false);
            self.set_closest_toxic_spill(Some(&t), b);
        } else if let Some(f) = occ.as_fire_occupant() {
            self.set_closest_toxic_spill(None, false);
            self.set_closest_fire(Some(&f), b);
        } else {
            self.set_closest_toxic_spill(None, false);
            self.set_closest_fire(None, false);
        }
        self.finish_find_counter(result)
    }

    /// `FindTargetsInRadius`'s epilogue: `target_search_count` counts the searches that leave a
    /// target.
    fn finish_find_counter(&self, result: bool) -> bool {
        if self.closest_fire.borrow().is_some() || self.closest_toxic.borrow().is_some() {
            self.put_target_search_count(self.target_search_count().wrapping_add(1));
        }
        result
    }

    /// Computes the water hose transform into `t`. `t` is reset to identity when its flag is set. The frame comes from the first model. With reg translations, the index is `frame` if it is below the count, else the last entry (signed comparison). The model's transform is added to `t`'s translation and that reg point, and the rotated and scaled offset is added too. A negative frame would index before the vector; here it panics.
    pub fn get_water_hose_transform(this: &dyn SimFireCrewClass, t: &mut Transform) {
        let model = this.automaton().models.borrow()[0].clone();
        let regs = this.fire_crew().reg_translations.borrow().clone();
        Self::water_hose_transform(t, &regs, || model.get_frame(), |m| model.get_transform(m));
    }

    /// The body of the hose transform, with the two model calls as closures (frame first, then the model transform only when there are reg translations), in the same order.
    pub fn water_hose_transform(
        t: &mut Transform,
        regs: &[Vector3],
        get_frame: impl FnOnce() -> i32,
        get_transform: impl FnOnce(&mut Transform),
    ) {
        if t.flags != 0 {
            let c = t.generation;
            *t = identity_transform();
            t.generation = c.wrapping_add(1);
        }
        let frame = get_frame();
        // `(end - begin) >> 2` times 0xaaaaaaab, as a 32-bit count.
        let n = regs.len().trunc::<i32>();
        if n == 0 {
            return;
        }
        let idx = if frame < n { frame } else { n - 1 };
        let mut m = identity_transform();
        get_transform(&mut m);
        Self::apply_water_hose_transform(t, &m, regs[idx.wrap::<usize>()]);
    }

    /// The arithmetic after the model transform: its translation is added to `t` (flag set, counter incremented), then its rotation applied to the vector, times its scale, is added (counter incremented again). The model's translation and flag are cleared first.
    pub fn apply_water_hose_transform(t: &mut Transform, m: &Transform, v: Vector3) {
        let tx = m.trans_scale[0] + t.trans_scale[0];
        t.trans_scale[0] = tx;
        let ty = m.trans_scale[1] + t.trans_scale[1];
        t.trans_scale[1] = ty;
        let tz = m.trans_scale[2] + t.trans_scale[2];
        t.trans_scale[2] = tz;
        let c0 = t.generation;
        t.flags |= 1;
        t.generation = c0.wrapping_add(1);
        let r = &m.rot.rows;
        let x = r[0].x * v.x + r[0].y * v.y + r[0].z * v.z;
        let y = r[1].x * v.x + r[1].y * v.y + r[1].z * v.z;
        let z = v.x * r[2].x + v.y * r[2].y + v.z * r[2].z;
        let s = m.trans_scale[3];
        t.trans_scale[0] = x * s + tx;
        t.trans_scale[1] = y * s + ty;
        t.trans_scale[2] = z * s + tz;
        t.generation = c0.wrapping_add(2);
    }

    /// Animation tick for the fire crew. Runs the pedestrian base tick first and returns its result. The city's traffic network is held for the whole tick.
    /// The truck must be present. It is asked for state 16.
    /// If the automata flag 1 is set, or there is no state 16 and the truck is not in dispatch state 5: sends the competence sound message (`0x8a0f3f7b`) to the truck's occupant, using this crew's competence sound ID, and stops both started effects (Stop(1)).
    /// Otherwise gets the stream target point and finds targets within a radius of that point, or of nothing if there is no point.
    /// With no point and either state 16 or no target: stops the effects (the started stream also resets its elapsed time), sends the crowd message `0xa9e3b6e2` (1, 0x50) once (only when the crowd counter is above zero and the flag is clear, then sets the flag), and tells the truck the crew has finished.
    /// Otherwise aims the hose. The hose transform is fetched into an identity transform. The aim point is the stream point, or else the spill's position, or else the fire's position (spill checked first).
    /// When the aim point is new, or the target changed (fires are only compared when state 16 is absent), the crew turns to face it. Yaw is computed from the normalized offset in x and z and set as the model's orientation with pitch and roll zero.
    /// If no stream exists yet, creates the stream effect (foam or water by competence level) and the splash effect (`foam_splash` or `water_splash`) through the effects manager. The output pointer is not reset between the two calls.
    /// With a stream running: its source transform is set with scale = distance from hose to point times 0.25, and the transform flags are set (flag 2 on byte 1 when the scale is not 1.0, and byte 0 is incremented).
    /// Level 2 crews wander: the aim point moves toward the crew's position plus a uniform random offset in the range -75 to 75 on x, then z (in double precision). The aim point moves toward that target by dt / 500. Other levels: the aim point is shifted by the difference between the hose and the crew's position.
    /// Clamps the aim point to city bounds, sets the stream's parameter 5 to the point, and sets the splash's source transform (flags 0x101, the point, scale 1).
    /// A running stream adds dt / 1000 to its elapsed time. Otherwise the stream is started and its elapsed time is set to 0.
    /// At 0.8 and above, a splash that has not started is started.
    /// Without flag 1, with the truck in state 1 and a model present: on the model's last frame (frame >= frame count - 1), the model is replaced with a random call-for-help model instance chosen from three.
    /// The effect handle returned by creation is dropped here, so it is released rather than leaked.
    pub fn do_animation_tick(this: &dyn SimFireCrewClass, ticks: u32, dt: f32) -> bool {
        Self::do_animation_tick_with(&ClassTickHost(this), ticks, dt)
    }

    /// Body of the animation tick written against [`FireCrewTickHost`]. The base tick, model replacement and reads of the base's members all go through the host, which keeps the logic testable against a stand-in host.
    pub fn do_animation_tick_with<H: FireCrewTickHost + ?Sized>(h: &H, ticks: u32, dt: f32) -> bool {
        let r = h.pedestrian_tick(ticks, dt);
        let net = ctx().city().get_traffic_network();
        let crew = h.crew();
        let truck = || crew.truck.borrow().clone().expect("cSC4SimFireCrew +0x3b8 (null: crash in the original)");
        let st16 = truck().find_state(16).is_some();
        let flag = h.check_automata_flag(1);
        if flag || (!st16 && truck().get_dispatch_state().0 != 5) {
            // `truck + 8`: the static cast to its OccupantInterface (no call in the original).
            let occ = truck().as_occupant();
            let sound = K_COMPETENCE_SOUND_IDS[crew.competence_level() as usize];
            Self::send_fire_crew_message(0x8a0f_3f7b, occ.as_ref(), sound, 0, 0, 0);
            crew.stop_effects(1, 1);
        } else {
            Self::hose_tick(h, st16, dt);
        }
        if !h.check_automata_flag(1) && truck().get_dispatch_state().0 == 1 {
            let model = h.first_model();
            if let Some(model) = model {
                let frame = model.get_frame();
                let count = model.get_frame_count();
                if frame >= count.wrapping_sub(1) {
                    let k = with_s_random(|r| r.random_uint32_uniform(3));
                    let key = av_iface::PersistResourceKey {
                        type_id: FIRE_CREW_MODEL_TYPE,
                        group_id: FIRE_CREW_MODEL_GROUP,
                        instance_id: K_SIM_CALL_FOR_HELP_RESOURCE_INSTANCE[k as usize],
                    };
                    h.replace_model_instance(&model, &key);
                }
            }
        }
        drop(net);
        r
    }

    /// The branch taken while the truck is dispatched: aims and runs the water hose.
    fn hose_tick<H: FireCrewTickHost + ?Sized>(h: &H, st16: bool, dt: f32) {
        use av_iface::{VisualEffectParamType as Param, VisualEffectTransitionType as Tt};
        let crew = h.crew();
        let truck = crew.truck.borrow().clone().expect("cSC4SimFireCrew +0x3b8 (null: crash in the original)");
        let old_fire = crew.closest_fire.borrow().clone();
        let old_toxic = crew.closest_toxic.borrow().clone();
        let tp = truck.stream_target_point();
        let has_tp = tp.is_some();
        let found = crew.find_targets(tp.as_ref(), |c| h.get_position(c));
        if (st16 || !found) && !has_tp {
            let e = crew.effect_3c8.borrow().clone();
            if let Some(e) = e
                && e.is_started()
            {
                e.stop(Tt(1));
                crew.put_stream_elapsed(0.0);
            }
            let e = crew.effect_3d0.borrow().clone();
            if let Some(e) = e
                && e.is_started()
            {
                e.stop(Tt(1));
            }
            if crew.target_search_count() > 0 && !crew.crowd_reaction_sent() {
                let occ = h.self_occupant();
                Self::send_fire_crew_message(MSG_CROWD_REACTION, occ.as_ref(), 1, 0x50, 0, 0);
                crew.put_crowd_reaction_sent(true);
            }
            truck.handle_crew_finished();
            return;
        }
        let mut xf = identity_transform();
        {
            // Fetches the water hose transform.
            let model = h.first_model().expect("cSC4Automaton +0x1b0[0] (read unchecked in the original)");
            let regs = crew.reg_translations.borrow().clone();
            Self::water_hose_transform(&mut xf, &regs, || model.get_frame(), |m| model.get_transform(m));
        }
        let mut p = crew.aim_point();
        let turn = if let Some(tp) = tp {
            p = tp;
            crew.put_aim_point(p);
            true
        } else {
            let toxic = crew.closest_toxic.borrow().clone();
            let fire = crew.closest_fire.borrow().clone();
            let occ = match (toxic, fire) {
                (Some(t), _) => Some(t.as_occupant().expect("AsOccupant (no test in the original)")),
                (None, Some(f)) => Some(f.as_occupant().expect("AsOccupant (no test in the original)")),
                (None, None) => None,
            };
            if let Some(o) = occ {
                let mut a = [p.x, p.y, p.z];
                o.get_position(&mut a);
                p = Vector3 { x: a[0], y: a[1], z: a[2] };
            }
            crew.put_aim_point(p);
            let toxic_changed = !same_addr(old_toxic.as_ref(), crew.closest_toxic.borrow().as_ref());
            if st16 {
                toxic_changed
            } else {
                !same_addr(old_fire.as_ref(), crew.closest_fire.borrow().as_ref()) || toxic_changed
            }
        };
        if turn {
            let me = h.position();
            let dx = me.x - p.x;
            let dy = me.y - p.y;
            let dz = me.z - p.z;
            let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
            let inv = 1.0f32 / len;
            let yaw = ctx().view_utility_statics().get_yaw_angle_2d(dx * inv, inv * dz);
            let model = h.first_model().expect("cSC4Automaton +0x1b0[0] (read unchecked in the original)");
            model.set_orientation(&Vector3 { x: 0.0, y: yaw, z: 0.0 });
            if crew.effect_3c8.borrow().is_none() {
                let em = ctx().effects_manager();
                let lvl = crew.competence_level() as usize;
                let foam = crew.closest_toxic.borrow().is_some();
                let mut out: Option<Rc<dyn VisualEffectInterface>> = None;
                let name = if foam { K_FOAM_STREAM_EFFECT_NAME[lvl] } else { K_WATER_STREAM_EFFECT_NAME[lvl] };
                em.create_visual_effect_by_name(name, &mut out);
                *crew.effect_3c8.borrow_mut() = out.clone();
                let foam = crew.closest_toxic.borrow().is_some();
                em.create_visual_effect_by_name(if foam { "foam_splash" } else { "water_splash" }, &mut out);
                *crew.effect_3d0.borrow_mut() = out;
            }
        }
        let Some(e) = crew.effect_3c8.borrow().clone() else { return };
        let t = xf.trans_scale;
        let dy = p.y - t[1];
        let (dx, dz) = (p.x - t[0], p.z - t[2]);
        let scale = (dz * dz + (dy * dy + dx * dx)).sqrt() * 0.25f32;
        xf.trans_scale[3] = scale;
        xf.flags = if scale == 1.0 { xf.flags & !2 } else { xf.flags | 2 };
        xf.generation = xf.generation.wrapping_add(1);
        e.set_source_transform(&xf);
        if crew.competence_level() == 2 {
            let mut q = [0f32; 3];
            h.get_position(&mut q);
            q[0] = (with_s_random(|r| r.random_double_range_uniform(-75.0, 75.0)) + f64::from(q[0])).to_f32_lossy();
            q[2] = (with_s_random(|r| r.random_double_range_uniform(-75.0, 75.0)) + f64::from(q[2])).to_f32_lossy();
            let f = crew.splash_point();
            let k = dt / 500.0f32;
            p = Vector3 { x: (q[0] - f.x) * k + f.x, y: (q[1] - f.y) * k + f.y, z: k * (q[2] - f.z) + f.z };
            crew.put_splash_point(p);
        } else {
            let me = h.position();
            p = Vector3 { x: (t[0] - me.x) + p.x, y: (t[1] - me.y) + p.y, z: (t[2] - me.z) + p.z };
        }
        Self::clamp_to_city_bounds(&mut p);
        let e = crew.effect_3c8.borrow().clone().expect("+0x3c8 (reread)");
        e.set_vector_params(Param(5), std::slice::from_ref(&p));
        let splash = crew.effect_3d0.borrow().clone();
        if let Some(s) = splash {
            let mut x2 = identity_transform();
            x2.generation = 1;
            x2.flags = 1;
            x2.trans_scale = [p.x, p.y, p.z, 1.0];
            s.set_source_transform(&x2);
        }
        let elapsed = if e.is_started() {
            let v = dt / 1000.0f32 + crew.stream_elapsed();
            crew.put_stream_elapsed(v);
            v
        } else {
            e.start(Tt(0));
            crew.put_stream_elapsed(0.0);
            0.0
        };
        let splash = crew.effect_3d0.borrow().clone();
        if let Some(s) = splash {
            // ucomiss + jb: NaN skips too.
            if elapsed >= 0.8f32 && !s.is_started() {
                s.start(Tt(0));
            }
        }
    }

    /// Sets zoom and rotation. Runs the base zoom and rotation update. With the truck in state 1, the crew turns to face the camera (moves toward the negated camera direction). Otherwise runs the animation tick with zero ticks and zero dt. Returns 0.
    pub fn set_zoom_and_rotation(this: &dyn SimFireCrewClass, zoom: i32, rotation: i32) -> u32 {
        this.automaton().set_zoom_and_rotation(zoom, rotation);
        let truck =
            this.fire_crew().truck.borrow().clone().expect("cSC4SimFireCrew +0x3b8 (null: crash in the original)");
        if truck.get_dispatch_state().0 == 1 {
            let cam = view_utilities_camera_dir();
            let face = [-cam[0], -cam[1], -cam[2]];
            this.move_to(None, Some(&face));
            return 0;
        }
        AutomatonClass::do_animation_tick(this, 0, 0.0);
        0
    }

    /// The hose effects stop (`IsStarted`, Stop slot 4) with the given transition types.
    fn stop_effects(&self, t3c8: u32, t3d0: u32) {
        let e = self.effect_3c8.borrow().clone();
        if let Some(e) = e
            && e.is_started()
        {
            e.stop(VisualEffectTransitionType(t3c8));
        }
        let e = self.effect_3d0.borrow().clone();
        if let Some(e) = e
            && e.is_started()
        {
            e.stop(VisualEffectTransitionType(t3d0));
        }
    }

    /// Shows or hides the crew. Runs the base visibility update. When hidden, stops the stream and splash effects (Stop(1)).
    pub fn set_visible(this: &dyn SimFireCrewClass, visible: bool) {
        this.automaton().set_visible(this.as_class(), visible);
        if visible {
            return;
        }
        this.fire_crew().stop_effects(1, 1);
    }

    /// Handles messages. Types other than `0x99ef1143` go to the base handler. The base handler, when the message's occupant is the occupant of the fire or spill held, drops both targets and stops the started effects (stream Stop(1), splash Stop(0)). Returns true.
    pub fn do_message(this: &dyn SimFireCrewClass, msg: &MessageRef) -> bool {
        if msg.get_type() != K_MSG_FIRE_CREW_TARGET_GONE {
            return this.automaton().do_message(this.as_class(), msg);
        }
        let gone = <msg::OccupantRemoved as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().occupant_ptr;
        let addr = |o: Option<Rc<dyn OccupantInterface>>| o.map_or(0u64, |o| Rc::as_ptr(&o).cast::<()>() as u64);
        let crew = this.fire_crew();
        let fire = crew.closest_fire.borrow().clone();
        let hit_fire = match &fire {
            Some(f) => addr(f.as_occupant()) == gone,
            None => false,
        };
        if !hit_fire {
            let toxic = crew.closest_toxic.borrow().clone();
            match toxic {
                None => return true,
                Some(t) => {
                    if addr(t.as_occupant()) != gone {
                        return true;
                    }
                }
            }
        }
        crew.set_closest_fire(None, false);
        crew.set_closest_toxic_spill(None, false);
        crew.stop_effects(1, 0);
        true
    }
}

/// Crew model resource instance keys, indexed by competence level. Index 3 is the word that follows the three-entry table, which is the first director model key.
pub const K_SIM_FIRE_CREW_MODEL_RESOURCE_INSTANCE: [u32; 4] = [0x2101_0000, 0x2101_0000, 0x2103_0000, 0x2102_0000];
/// Director model resource instance keys, indexed by competence level. Index 3 is the word that follows this table, which is the first call-for-help key.
pub const K_SIM_FIRE_DIRECTOR_MODEL_RESOURCE_INSTANCE: [u32; 4] = [0x2102_0000, 0x2102_0000, 0x2104_0000, 0x2105_0000];
/// Call-for-help model resource instance keys. One is picked at random.
pub const K_SIM_CALL_FOR_HELP_RESOURCE_INSTANCE: [u32; 3] = [0x2105_0000, 0x2106_0000, 0x2107_0000];
/// Type/group key of the crew's model (`0xbadb57f15ad0e817`). Foam stream effect names, indexed by competence level.
pub const K_FOAM_STREAM_EFFECT_NAME: [&str; 3] = ["foam_stream", "foam_stream", "foam_sputter"];
pub const K_WATER_STREAM_EFFECT_NAME: [&str; 3] = ["water_stream", "water_stream", "water_sputter"];
pub const FIRE_CREW_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const FIRE_CREW_MODEL_GROUP: u32 = 0xbadb_57f1;
/// The crowd reaction message (Init level 2 with -1/64, Shutdown with 0).
pub const MSG_CROWD_REACTION: u32 = <msg::CrowdReaction as MessageId>::ID;
/// The IID `ReadSerializable` asks for the truck (-1447817467).
pub const IID_TRUCK_SERIALIZABLE: u32 = 0xa9b4_0f05;

impl SimFireCrew {
    /// Creates a crew for the given truck. Starts from the pedestrian base with no manager and a zero key. Holds the truck (or none) and sets competence level 1. Clears the stream, splash, crowd and aim state. Creates fresh active fire and active toxic occupant filters.
    pub fn new(truck: Option<Rc<dyn FireCrewTruck>>) -> Self {
        let crew = Self::default();
        *crew.truck.borrow_mut() = truck;
        crew.put_competence_level(1);
        let fire: Rc<dyn OccupantFilterInterface> = crate::active_fire_occupant_filter::ActiveFireOccupantFilter::new();
        *crew.fire_filter.borrow_mut() = Some(fire);
        let toxic: Rc<dyn OccupantFilterInterface> =
            crate::active_toxic_occupant_filter::ActiveToxicOccupantFilter::new();
        *crew.toxic_filter.borrow_mut() = Some(toxic);
        crew
    }

    /// Interface lookup behaves the same as the pedestrian base's.
    pub fn query_face(this: &dyn SimFireCrewClass, iid: u32) -> Option<framework::DynObj> {
        crate::pedestrian::Pedestrian::query_face(this.as_pedestrian_class(), iid)
    }

    /// Initializes the crew. If already initialized (checked on the occupant), returns true. If the truck is dispatched (state 5), picks the crew model by competence level and the director model by competence level, adding two model keys. Level 2 first sends the crowd reaction with -1 and 64 for this occupant. Level 3 uses the word past each table. Otherwise picks a random call-for-help model.
    /// Sets flags 0x2000 and 0x4000. If an instance is in the first key, sets its exemplar.
    /// Then runs the pedestrian init, and the translation array init when dispatched. If the message service is set, notifies it of `0x99ef1143` for this crew. Returns the pedestrian init's result.
    pub fn init(this: &dyn SimFireCrewClass) -> bool {
        let occ = this.as_occupant().expect("cSC4SimFireCrew+0x8 (cSC4Occupant)");
        if occ.is_initialized() {
            return true;
        }
        let crew = this.fire_crew();
        let truck = crew.truck.borrow().clone().expect("cSC4SimFireCrew +0x3b8 (null: crash in the original)");
        let key_of = |instance_id| av_iface::PersistResourceKey {
            type_id: FIRE_CREW_MODEL_TYPE,
            group_id: FIRE_CREW_MODEL_GROUP,
            instance_id,
        };
        let key;
        let dispatched = truck.get_dispatch_state().0 == 5;
        if dispatched {
            let th = with_tuning_params(|tp| [tp.floats_184[2], tp.floats_184[3], tp.floats_184[4]]);
            let level_cell = Cell::new(crew.competence_level());
            let mut lv = crate::riot_police::RiotPolice::competence_level_from(crew.competence().0, th, &level_cell);
            crew.put_competence_level(level_cell.get());
            if lv == 2 {
                Self::send_fire_crew_message(MSG_CROWD_REACTION, Some(&occ), u32::MAX, 64, 0, 0);
                lv = crew.competence_level();
            }
            key = key_of(K_SIM_FIRE_CREW_MODEL_RESOURCE_INSTANCE[lv as usize]);
            crate::riot_police::add_model_resource_key(this.as_class(), &key);
            let director = key_of(K_SIM_FIRE_DIRECTOR_MODEL_RESOURCE_INSTANCE[crew.competence_level() as usize]);
            crate::riot_police::add_model_resource_key(this.as_class(), &director);
        } else {
            let k = with_s_random(|r| r.random_uint32_uniform(3));
            key = key_of(K_SIM_CALL_FOR_HELP_RESOURCE_INSTANCE[k as usize]);
            crate::riot_police::add_model_resource_key(this.as_class(), &key);
        }
        this.automaton().set_automata_flag(0x2000, true);
        this.automaton().set_automata_flag(0x4000, true);
        crate::riot_police::set_exemplar_from_model_key(this.as_class(), &key);
        let r = crate::pedestrian::Pedestrian::init(this.as_pedestrian_class());
        if dispatched {
            Self::init_reg_translation_array(this);
        }
        if let Some(ms) = ms2() {
            ms.subscribe::<msg::OccupantRemoved>(&this.message_target());
        }
        r
    }

    /// Shuts the crew down. If initialized: sends the crowd reaction message with no data for this occupant, then stops and releases each started effect (stream and splash). Clears the closest fire and closest toxic spill. If the message service is set, drops the `0x99ef1143` notification. Releases both filters. Then runs the pedestrian shutdown.
    pub fn shutdown(this: &dyn SimFireCrewClass) -> bool {
        let occ = this.as_occupant();
        if occ.as_ref().is_some_and(|o| o.is_initialized()) {
            let crew = this.fire_crew();
            Self::send_fire_crew_message(MSG_CROWD_REACTION, occ.as_ref(), 0, 0, 0, 0);
            for slot in [&crew.effect_3c8, &crew.effect_3d0] {
                let e = slot.borrow().clone();
                if let Some(e) = e {
                    e.stop(VisualEffectTransitionType(1));
                    drop(slot.take());
                }
            }
            crew.set_closest_fire(None, false);
            crew.set_closest_toxic_spill(None, false);
            if let Some(ms) = ms2() {
                ms.unsubscribe::<msg::OccupantRemoved>(&this.message_target());
            }
            drop(crew.fire_filter.take());
            drop(crew.toxic_filter.take());
        }
        crate::pedestrian::Pedestrian::shutdown(this.as_pedestrian_class())
    }

    /// Writes the crew. Writes version 2, then the pedestrian base data. If that succeeded, writes the truck, the competence level (Uint8), the crowd counter (Sint32), the crowd flag (bool), the aim point (3D vector), the stream elapsed time (Float32) and the wander target (3D vector). Returns true if there was no error.
    pub fn write(this: &dyn SimFireCrewClass, os: &dyn av_iface::OStream) -> bool {
        os.set_uint16(2);
        if crate::pedestrian::Pedestrian::write(this.as_pedestrian_class(), os) {
            let crew = this.fire_crew();
            let truck = crew.truck.borrow().clone();
            ::av_lib::load_save::write_serializable_rc(os, truck.as_ref());
            os.set_float32(crew.competence().0);
            os.set_uint8(crew.competence_level());
            os.set_sint32(crew.target_search_count());
            os.set_uint8(u8::from(crew.crowd_reaction_sent()));
            ::av_lib::load_save_help::write_s3d_vector3(os, &crew.aim_point());
            os.set_float32(crew.stream_elapsed());
            ::av_lib::load_save_help::write_s3d_vector3(os, &crew.splash_point());
        }
        !os.get_error()
    }

    /// Reads the crew. Rejects any version other than 2. Reads the pedestrian base data. If that succeeded, reads the same fields in the same order as the write, with the truck read as a serialized object that replaces the current truck. Returns true if there was no error.
    pub fn read_checked(
        this: &dyn SimFireCrewClass,
        is: &dyn av_iface::IStream,
    ) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(ver) });
        }
        if crate::pedestrian::Pedestrian::read(this.as_pedestrian_class(), is) {
            let crew = this.fire_crew();
            let a: Option<Rc<dyn AutomatonInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            *crew.truck.borrow_mut() = a.map(truck_from_automaton);
            let mut f = 0.0f32;
            is.get_float32(&mut f);
            crew.put_competence(Percentage(f));
            let mut lv = crew.competence_level();
            is.get_uint8(&mut lv);
            crew.put_competence_level(lv);
            let mut n = crew.target_search_count();
            is.get_sint32(&mut n);
            crew.put_target_search_count(n);
            let mut b = 0u8;
            is.get_uint8(&mut b);
            crew.put_crowd_reaction_sent(b != 0);
            let mut v = crew.aim_point();
            ::av_lib::load_save_help::read_s3d_vector3(is, &mut v);
            crew.put_aim_point(v);
            let mut t = crew.stream_elapsed();
            is.get_float32(&mut t);
            crew.put_stream_elapsed(t);
            let mut v = crew.splash_point();
            ::av_lib::load_save_help::read_s3d_vector3(is, &mut v);
            crew.put_splash_point(v);
        }
        if is.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Boolean form of [`Self::read_checked`] for the stream contract.
    pub fn read(this: &dyn SimFireCrewClass, is: &dyn av_iface::IStream) -> bool {
        Self::read_checked(this, is).is_ok()
    }
}

#[cfg(test)]
mod tests_reg_translation;

#[cfg(test)]
mod tests_geometry;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<FireCrewState>();
    };

    #[test]
    fn default_state_is_zeroed() {
        let s = FireCrewState::default();
        assert_eq!((s.competence_level, s.target_search_count, s.crowd_reaction_sent), (0, 0, false));
        assert_eq!(s.stream_elapsed, 0.0);
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let c = SimFireCrew::default();
        c.put_target_search_count(c.target_search_count().wrapping_add(1));
        c.put_crowd_reaction_sent(c.target_search_count() > 0);
        c.put_stream_elapsed(c.stream_elapsed() + 0.5);
        c.put_competence_level(2);
        assert_eq!(
            (c.target_search_count(), c.crowd_reaction_sent(), c.stream_elapsed(), c.competence_level()),
            (1, true, 0.5, 2)
        );
        let p = Vector3 { x: 1.0, y: 2.0, z: 3.0 };
        c.put_aim_point(p);
        c.put_splash_point(c.aim_point());
        assert_eq!(c.splash_point(), p);
    }
}
