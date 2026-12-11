//! Riot police dropped by a patrol car at a riot, or by the "call for help" simulation when the car is not dispatched.
//! Built on a pedestrian base. The car, competence, competence level (which indexes the model and sound tables), a flag and the call-for-help variant are held as members past that base.
//! Functions that reach the base or call virtuals of `this` take the assembled object as `this: &dyn RiotPoliceClass`, as in `sim_fire_crew.rs`.
//! Float arithmetic is done in f32, in a fixed operation order.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::types::{GridRect, Vector3};
use av_iface::{
    AutomatonInterface, IStream, Matrix3, OStream, OccupantInterface, Percentage, PersistResourceKey, Transform,
};
use framework::message2::{Message2 as _, MessageRef};

use crate::automata::{AutomatonClass, with_s_random, with_tuning_params};
use crate::pedestrian::{ORIENTATION_EPSILON, Pedestrian, PedestrianClass};
use crate::sim_fire_crew::{SimFireCrew, view_utilities_camera_dir};

/// The patrol car (`car`): the automaton base, plus the network occupant lookup and the dispatch
/// destination lookup that the riot police calls. The fire crew makes the same two calls on its
/// truck (the patrol car and the fire truck are both emergency vehicles).
pub use crate::sim_fire_crew::FireCrewTruck as RiotPoliceCar;
use framework::cast::*;

/// Class ID of the riot police: 0x8a6e4fa4.
pub const CLSID_RIOT_POLICE: u32 = 0x8a6e_4fa4;

/// Competence sound IDs, indexed by competence level.
pub const K_COMPETENCE_SOUND_IDS: [u32; 3] = [0x29de_8fd6, 0xc9de_8ee4, 0xc9de_8ee4];

/// Riot police model resource instances, indexed by competence level. The last entry is 0 for level 3, meaning no model.
pub const K_RIOT_POLICE_MODEL_RESOURCE_INSTANCE: [u32; 4] = [0x0460_0000, 0x0460_0000, 0x0730_0000, 0];

/// Call-for-help model instances: 6 variants, with 3 models each.
pub const K_SIM_CALL_FOR_HELP_RESOURCE_INSTANCE: [u32; 18] = [
    0x0230_1e00,
    0x0230_1f00,
    0x0230_2000,
    0x0260_1e00,
    0x0260_1f00,
    0x0260_2000,
    0x0240_1e00,
    0x0240_1f00,
    0x0240_2000,
    0x0270_1e00,
    0x0270_1f00,
    0x0270_2000,
    0x0250_1e00,
    0x0250_1f00,
    0x0250_2000,
    0x0280_1e00,
    0x0280_1f00,
    0x0280_2000,
];

/// The type/group of the riot police model key (`0x49a593e729a5d1ec`).
pub const RIOT_POLICE_MODEL_TYPE: u32 = 0x29a5_d1ec;
pub const RIOT_POLICE_MODEL_GROUP: u32 = 0x49a5_93e7;
/// The type/group of the call-for-help model key (`0xbadb57f15ad0e817`).
pub const CALL_FOR_HELP_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const CALL_FOR_HELP_MODEL_GROUP: u32 = 0xbadb_57f1;

/// The crowd reaction message (Init with data -1/64, Shutdown with 0).
pub const MSG_CROWD_REACTION: u32 = <msg::CrowdReaction as MessageId>::ID;
/// Message posted by `setup_riot_police` once the police are in place (the crew-deployed message).
pub const MSG_RIOT_POLICE_DEPLOYED: u32 = <msg::CrewDeployed as MessageId>::ID;
/// Posted by `DoAnimationTick` while flag 1 is set and the car is not dispatched (-1978712197).
pub const MSG_RIOT_POLICE_TICK: u32 = <msg::RiotPoliceTick as MessageId>::ID;
/// The IID `ReadSerializable` asks for the car (-1447817467).
pub const IID_CAR_SERIALIZABLE: u32 = 0xa9b4_0f05;
/// The controller template Init adds ("`riot_police_repulsor`", a 20-character EngineString).
pub const RIOT_POLICE_REPULSOR: &str = "riot_police_repulsor";

/// cos(90°) in float, the rotation the original applies (4.371139e-8).
const COS_90: f32 = 4.371_139e-8;

/// The assembled RiotPolice (pedestrian base + `RiotPolice`).
pub trait RiotPoliceClass: PedestrianClass {
    /// The members past the pedestrian base.
    fn riot_police(&self) -> &RiotPolice;
}

/// The members of RiotPolice past the Pedestrian base (`tools/sc4skel.py RiotPolice`).
pub struct RiotPolice {
    /// The patrol car, held with an added reference.
    pub car: RefCell<Option<Rc<dyn RiotPoliceCar>>>,
    pub competence: Cell<Percentage>,
    /// The competence level, used as the index into the model and sound tables.
    pub competence_level: Cell<u8>,
    /// Serialized as a bool. The constructor's 16-bit store of 1 to `competence_level` zeroes it.
    pub serialized_flag_3c5: Cell<bool>,
    /// Which call-for-help variant is used, picked in `Init` with `RandomUint32Uniform(6)`.
    pub call_for_help_variant: Cell<u8>,
}

/// Adds a model resource key to the automaton. Callers here ignore its result.
pub(crate) fn add_model_resource_key(this: &dyn AutomatonClass, key: &PersistResourceKey) {
    this.automaton().add_model_resource_key(this, key);
}

/// Sets the default exemplar on the automaton's exemplar holder.
/// The exemplar is stored as a raw address and resolved back to an object through the exemplar registry, the same lookup used when automata are created. A zero or unknown address becomes null.
pub(crate) fn set_default_exemplar_raw(this: &dyn AutomatonClass, exemplar: u64) {
    let ex = crate::automata::exemplar_object(exemplar);
    use av_iface::ExemplarPropertyHolderInterface as _;
    this.automaton().occ.holder().set_default_exemplar(ex.as_ref());
}

/// Shared tail with the fire-crew automaton's init. When the key has an instance, the pedestrian manager finds the exemplar for the model key, and the holder takes it as its default exemplar.
pub(crate) fn set_exemplar_from_model_key(this: &dyn AutomatonClass, key: &PersistResourceKey) {
    if key.instance_id == 0 {
        return;
    }
    if let Some(m) = Pedestrian::get_traffic_automata_manager_iface()
        && let Some(d) = m.find_exemplar_from_model_key(key)
    {
        set_default_exemplar_raw(this, d.automaton_param_48);
    }
}

/// The identity Transform built inline by the original.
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
fn ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

impl RiotPolice {
    /// Builds the pedestrian base with no manager and a zero key; the owner creates it.
    /// Stores the car (a shared reference clone), competence 0, level 1 and variant 0. The 16-bit store that sets level 1 also clears the flag byte.
    pub fn new(car: Option<Rc<dyn RiotPoliceCar>>) -> Self {
        Self {
            car: RefCell::new(car),
            competence: Cell::new(Percentage(0.0)),
            competence_level: Cell::new(1),
            serialized_flag_3c5: Cell::new(false),
            call_for_help_variant: Cell::new(0),
        }
    }

    /// Interface query is the pedestrian base's.
    pub fn query_face(this: &dyn RiotPoliceClass, iid: u32) -> Option<framework::DynObj> {
        Pedestrian::query_face(this.as_pedestrian_class(), iid)
    }

    /// Adds a reference, as the automaton base does.
    pub fn add_ref(this: &dyn RiotPoliceClass) -> u32 {
        framework::refcount::add_ref(this)
    }

    /// Releases a reference, as the automaton base does.
    pub fn release(this: &dyn RiotPoliceClass) -> u32 {
        framework::refcount::release(this)
    }

    /// Class ID of the riot police: 0x8a6e4fa4.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_RIOT_POLICE
    }

    /// Posts a message of the given type to the message service.
    /// Creates a fresh standard message, sets its type, attaches the occupant, sets the four 64-bit data values, posts it without immediate delivery, then releases its own reference. `this` is not used.
    pub fn post_message_a(msg_type: u32, occ: Option<&Rc<dyn OccupantInterface>>, d1: u64, d2: u64, d3: u64, d4: u64) {
        let m = framework::message2::StandardMessage::with_type(msg_type);
        crate::automata::put_occupant(&*m, occ.cloned());
        m.set_data(1, d1);
        m.set_data(2, d2);
        m.set_data(3, d3);
        m.set_data(4, d4);
        let mr: MessageRef = m;
        // The original calls through SL::spMS2 without a null check.
        ms2().expect("SL::spMS2").message_post(&mr, false);
    }

    /// Computes the competence level. The level starts at 0; it becomes the index of the first threshold the competence meets, or 3 if none is met. NaN never meets a threshold.
    /// Returns the level.
    pub fn competence_level_from(competence: f32, thresholds: [f32; 3], level: &Cell<u8>) -> u8 {
        level.set(0);
        let mut i = 0u8;
        while i < 3 {
            if competence >= thresholds[i as usize] {
                break;
            }
            i += 1;
            level.set(i);
        }
        i
    }

    /// Initializes the riot police once. If already initialized, returns true.
    /// If the car is dispatched (state 5), the competence level picks the model instance. Level 2 first posts a crowd reaction message (-1 and 64) for this occupant.
    /// If the car is not dispatched (state 1), a random variant (6 choices) is chosen, then a random call-for-help model of that variant (3 choices).
    /// The key goes to `add_model_resource_key`. The city's controller manager adds the "`riot_police_repulsor`" controller to this occupant with no position.
    /// Flags 0x2000 and 0x4000 are set. With a model instance, the exemplar of the model key is set as default.
    /// Then the pedestrian base's init runs.
    pub fn init(this: &dyn RiotPoliceClass) -> bool {
        let occ = this.as_occupant().expect("cSC4RiotPolice+0x8 (cSC4Occupant)");
        if occ.is_initialized() {
            return true;
        }
        let me = this.riot_police();
        let car = me.car.borrow().clone().expect("cSC4RiotPolice +0x3b8 (null: crash in the original)");
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let state = car.get_dispatch_state().0;
        if state == 5 {
            let th = with_tuning_params(|tp| [tp.floats_184[2], tp.floats_184[3], tp.floats_184[4]]);
            let mut lv = Self::competence_level_from(me.competence.get().0, th, &me.competence_level);
            if lv == 2 {
                Self::post_message_a(MSG_CROWD_REACTION, Some(&occ), u64::MAX, 64, 0, 0);
                lv = me.competence_level.get();
            }
            key = PersistResourceKey {
                type_id: RIOT_POLICE_MODEL_TYPE,
                group_id: RIOT_POLICE_MODEL_GROUP,
                instance_id: K_RIOT_POLICE_MODEL_RESOURCE_INSTANCE[lv as usize],
            };
            add_model_resource_key(this.as_class(), &key);
        } else if state == 1 {
            let v = with_s_random(|r| r.random_uint32_uniform(6)).trunc::<u8>();
            me.call_for_help_variant.set(v);
            let k = with_s_random(|r| r.random_uint32_uniform(3));
            let idx = k.wrapping_add(u32::from(v) * 3).trunc::<u8>();
            key = PersistResourceKey {
                type_id: CALL_FOR_HELP_MODEL_TYPE,
                group_id: CALL_FOR_HELP_MODEL_GROUP,
                instance_id: K_SIM_CALL_FOR_HELP_RESOURCE_INSTANCE[idx as usize],
            };
            add_model_resource_key(this.as_class(), &key);
        }
        let city = ctx().city();
        if let Some(ccm) = city.get_automata_controller_manager() {
            let name = framework::string::EngineString::from(RIOT_POLICE_REPULSOR);
            let me_occ = this.as_occupant();
            ccm.add_controller_from_template_name(me_occ.as_ref(), &name, None);
        }
        this.automaton().set_automata_flag(0x2000, true);
        this.automaton().set_automata_flag(0x4000, true);
        set_exemplar_from_model_key(this.as_class(), &key);
        Pedestrian::init(this.as_pedestrian_class())
    }

    /// Shuts down the riot police. If initialized, posts a crowd reaction message with no data for this occupant.
    /// Then runs the pedestrian base's shutdown.
    pub fn shutdown(this: &dyn RiotPoliceClass) -> bool {
        let occ = this.as_occupant();
        if occ.as_ref().is_some_and(|o| o.is_initialized()) {
            Self::post_message_a(MSG_CROWD_REACTION, occ.as_ref(), 0, 0, 0, 0);
        }
        Pedestrian::shutdown(this.as_pedestrian_class())
    }

    /// Clamps a position to the city's cell bounds. Without a city, nothing changes.
    /// X and Z are kept in [0, cells * 16 - 1], using the city's cell counts. This matches the fire-crew clamp.
    pub fn clamp_to_city_bounds(v: &mut Vector3) {
        let Some(city) = ctx().try_city() else { return };
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        SimFireCrew::clamp_to_cells(cx, cz, v);
    }

    /// Places the police.
    /// Road altitudes come from the city's traffic network.
    /// Dispatched (state 5): dir = destination - position. It is normalized only when its length is below the orientation epsilon, which is a known bug and is kept as-is; otherwise the car's orientation is used. The police stand at position + dir * 8, clamped and on the road, facing dir. The crew-deployed message goes out with the car's occupant and the competence sound for the level.
    /// State 1: the car's rotation turns 90 degrees about y. The police stand at position + (its -z) * scale * 6, placed on the other side when that cell is outside the car's network occupant. With no network occupant, the car is removed. The police face the camera.
    /// Then opacity is set to 0, then to 1. Returns 0.
    pub fn setup_riot_police(this: &dyn RiotPoliceClass) -> u32 {
        let city = ctx().city();
        let net = city.get_traffic_network();
        let me = this.riot_police();
        let car = me.car.borrow().clone().expect("cSC4RiotPolice +0x3b8 (null: crash in the original)");
        let state = car.get_dispatch_state().0;
        if state == 5 {
            let mut pos = [0.0f32; 3];
            let mut dir = [0.0f32; 3];
            car.get_position(&mut pos);
            let dest = car.get_dispatch_destination();
            let dx = dest.x - pos[0];
            let dy = dest.y - pos[1];
            let dz = dest.z - pos[2];
            let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
            if ORIENTATION_EPSILON > len {
                let inv = 1.0f32 / len;
                dir = [dx * inv, dy * inv, dz * inv];
            } else {
                car.get_orientation(&mut dir);
            }
            let mut stand =
                Vector3 { x: dir[0] * 8.0f32 + pos[0], y: dir[1] * 8.0f32 + pos[1], z: dir[2] * 8.0f32 + pos[2] };
            Self::clamp_to_city_bounds(&mut stand);
            let net = net.as_ref().expect("cISC4City::GetTrafficNetwork (null: crash in the original)");
            stand.y = net.get_road_altitude(stand.x, stand.z);
            this.move_to(Some(&[stand.x, stand.y, stand.z]), Some(&dir));
            let occ = car.as_occupant();
            let sound = K_COMPETENCE_SOUND_IDS[me.competence_level.get() as usize];
            Self::post_message_a(MSG_RIOT_POLICE_DEPLOYED, occ.as_ref(), u64::from(sound), 0, 0, 0);
        } else if state == 1 {
            let mut pos = [0.0f32; 3];
            let mut t = identity_transform();
            car.get_position(&mut pos);
            car.get_transform(&mut t);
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
            // (0, 0, -1) through the turned rotation, times the scale, times 6.
            let vx = (t.rot.rows[0].y * 0.0f32 + n00 * 0.0f32) - n02;
            let vy = (t.rot.rows[1].y * 0.0f32 + n10 * 0.0f32) - n12;
            let vz = (n20 * 0.0f32 + 0.0f32 * t.rot.rows[2].y) - n22;
            let scale = t.trans_scale[3];
            let ox = vx * scale * 6.0f32;
            let oy = vy * scale * 6.0f32;
            let oz = vz * scale * 6.0f32;
            let mut stand = Vector3 { x: pos[0] + ox, y: pos[1] + oy, z: pos[2] + oz };
            match car.get_network_occupant() {
                None => this.remove(true),
                Some(no) => {
                    let o = no.as_occupant().expect("cISC4NetworkOccupant::AsOccupant");
                    let mut rect = GridRect { x1: 0i32, y1: 0, x2: 0, y2: 0 };
                    o.get_bounding_city_cells(&mut rect);
                    let (mut cx, mut cz) = (0i32, 0i32);
                    city.position_to_cell(stand.x, stand.z, &mut cx, &mut cz);
                    if cx < rect.x1 || cx > rect.x2 || cz < rect.y1 || cz > rect.y2 {
                        stand = Vector3 { x: pos[0] - ox, y: pos[1] - oy, z: pos[2] - oz };
                    }
                    Self::clamp_to_city_bounds(&mut stand);
                    let net = net.as_ref().expect("cISC4City::GetTrafficNetwork (null: crash in the original)");
                    stand.y = net.get_road_altitude(stand.x, stand.z);
                    let cam = view_utilities_camera_dir();
                    let face = [-cam[0], -cam[1], -cam[2]];
                    this.move_to(Some(&[stand.x, stand.y, stand.z]), Some(&face));
                }
            }
        }
        this.set_opacity(0.0, 0.0);
        this.set_opacity(1.0, 1.0);
        drop(net);
        0
    }

    /// Copies the given competence into the competence field.
    pub fn set_competence(&self, p: &Percentage) {
        self.competence.set(*p);
    }

    /// Runs the pedestrian base's animation tick first.
    /// If flag 1 is set and the car is not dispatched, posts message 0x8a0f3f7b with the car's occupant and the competence sound for the level.
    /// Otherwise, if the car is in state 1 and the first model's frame has reached its last frame (frame count minus 1), that model is swapped for a random call-for-help model of this variant (3 choices).
    /// Returns the pedestrian base's result.
    pub fn do_animation_tick(this: &dyn RiotPoliceClass, ticks: u32, dt: f32) -> bool {
        let r = Pedestrian::do_animation_tick(this.as_pedestrian_class(), ticks, dt);
        let flag = this.automaton().check_automata_flag(1);
        let me = this.riot_police();
        let car = me.car.borrow().clone().expect("cSC4RiotPolice +0x3b8 (null: crash in the original)");
        let state = car.get_dispatch_state().0;
        if flag {
            if state == 5 {
                return r;
            }
            let occ = car.as_occupant();
            let sound = K_COMPETENCE_SOUND_IDS[me.competence_level.get() as usize];
            Self::post_message_a(MSG_RIOT_POLICE_TICK, occ.as_ref(), u64::from(sound), 0, 0, 0);
            return r;
        }
        if state != 1 {
            return r;
        }
        let Some(model) = this.automaton().models.borrow().first().cloned() else { return r };
        let frame = model.get_frame();
        let count = model.get_frame_count();
        if frame < count.wrapping_sub(1) {
            return r;
        }
        let k = with_s_random(|r| r.random_uint32_uniform(3));
        let idx = k.wrapping_add(u32::from(me.call_for_help_variant.get()) * 3).trunc::<u8>();
        let key = PersistResourceKey {
            type_id: CALL_FOR_HELP_MODEL_TYPE,
            group_id: CALL_FOR_HELP_MODEL_GROUP,
            instance_id: K_SIM_CALL_FOR_HELP_RESOURCE_INSTANCE[idx as usize],
        };
        this.automaton().replace_model_instance(this.as_class(), Some(&model), &key);
        r
    }

    /// Behaves like the automaton base's zoom and rotation update.
    /// When the car is in state 1, moves the police to the negated camera direction and returns 0. Otherwise returns the dispatch state.
    pub fn set_zoom_and_rotation(this: &dyn RiotPoliceClass, zoom: i32, rotation: i32) -> u32 {
        this.automaton().set_zoom_and_rotation(zoom, rotation);
        let car = this.riot_police().car.borrow().clone().expect("cSC4RiotPolice +0x3b8 (null: crash in the original)");
        let state = car.get_dispatch_state().0;
        if state != 1 {
            return state;
        }
        let cam = view_utilities_camera_dir();
        let face = [-cam[0], -cam[1], -cam[2]];
        this.move_to(None, Some(&face));
        0
    }

    /// Writes version 2 as a u16, then the pedestrian base's data.
    /// If that succeeded, writes the car, the competence (f32), the level (u8) and the flag (bool).
    /// Returns true when the stream reports no error.
    pub fn write(this: &dyn RiotPoliceClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        if Pedestrian::write(this.as_pedestrian_class(), os) {
            let me = this.riot_police();
            let car = me.car.borrow().clone();
            ::av_lib::load_save::write_serializable_rc(os, car.as_ref());
            os.set_float32(me.competence.get().0);
            os.set_uint8(me.competence_level.get());
            os.set_uint8(u8::from(me.serialized_flag_3c5.get()));
        }
        !os.get_error()
    }

    /// Reads the data back. Only version 2 is accepted; otherwise returns false.
    /// Reads the pedestrian base's data. If that succeeded, reads the car (replacing the current one), the competence, the level and the flag.
    /// Returns true when the stream reports no error.
    pub fn read(this: &dyn RiotPoliceClass, is: &dyn IStream) -> bool {
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver != 2 {
            return false;
        }
        if Pedestrian::read(this.as_pedestrian_class(), is) {
            let me = this.riot_police();
            let a: Option<Rc<dyn AutomatonInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            let car = a.map(crate::sim_fire_crew::truck_from_automaton);
            *me.car.borrow_mut() = car;
            let mut f = 0.0f32;
            is.get_float32(&mut f);
            me.competence.set(Percentage(f));
            let mut lv = me.competence_level.get();
            is.get_uint8(&mut lv);
            me.competence_level.set(lv);
            let mut b = 0u8;
            is.get_uint8(&mut b);
            me.serialized_flag_3c5.set(b != 0);
        }
        !is.get_error()
    }
}

impl Drop for RiotPolice {
    /// Releases the car reference. The pedestrian base is dropped by its owner.
    fn drop(&mut self) {
        drop(self.car.take());
    }
}

#[cfg(test)]
mod tests_clamp_to_city_bounds;
