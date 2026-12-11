//! Static initializer for this unit. Besides its own state, it rewrites the header constants every unit copies (`kPercentageZero/OneHundred`, `k_zero/k_one`, the `kColor*` colors), which the crates already have as `const`. It also zeroes the class's prop list and registers its destructor to run at exit.

use crate::load_save::write_serializable_rc;
use crate::lot_base_texture_occupant::static_random_seed;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;

use framework::class_registry::GuidClock;
use framework::class_registry::LocalTime;
use framework::date::JulianDate;
use framework::random::Random;

/// Julian day of the time reference date (`JulianDate(0, 0)` = 0 + 2415386; the same value as `REF_JDAY` in the framework crate).
/// The initializer reads the reference date, so it assumes the time module is already initialized, which the link order guarantees (`Frame` before `Lib`).
const REF_JDAY: u32 = 2_415_386;

/// XOR constant applied to the seed of `sRandom`.
pub const RANDOM_SEED_XOR: u32 = 0xec09_c32a;

/// The initializer writes 0x270 into the first word of the construction occupant allocator.
pub const CONSTRUCTION_OCCUPANT_ALLOCATOR_INIT: u32 = 0x270;

thread_local! {
    /// The unit's static random generator. `None` until [`static_init`] runs.
    static RANDOM: RefCell<Option<Random>> = const { RefCell::new(None) };
}

/// The seed of `sRandom` when the program starts: the local time counted as a program-start generator's
/// ([`static_random_seed`]: seconds since Julian day 0, xor [`RANDOM_SEED_XOR`]; the constant alone for a date whose
/// Julian day is 0).
pub fn s_random_seed(now: LocalTime) -> u32 {
    static_random_seed(now, RANDOM_SEED_XOR)
}

/// The unit's own part is seeding `sRandom` with [`s_random_seed`] from the local time (one RNG call, at load). `avenue` calls this at boot, in initializer order.
pub fn static_init(clock: &dyn GuidClock) {
    let now = clock.local(clock.now());
    let seed = s_random_seed(now);
    RANDOM.with(|r| *r.borrow_mut() = Some(Random::new(seed).game_static()));
}

/// Access to `sRandom` (only after [`static_init`]).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    RANDOM.with(|r| f(r.borrow_mut().as_mut().expect("sRandom before static_init")))
}

// ---------------------------------------------------------------------------------------------
// ConstructionOccupant (sheet R-O1-02a; o resto da classe em R-O1-02b/02c)
// ---------------------------------------------------------------------------------------------

use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_iface::{
    AutomatonInterface, BoundingBox, BuildingOccupantInterface, ConstructionOccupantInterface, IStream, LotInterface,
    Matrix3, ModelInstanceInterface, OStream, Object, OccupantInterface, Percentage, PersistResourceKey,
    PropOccupantInterface, Serializable, TextureBindingRef, Transform, Vector3, sl,
};
use av_scene3d::model::ModelInstanceBasic;
use av_scene3d::packed_render_state::PackedRenderStateBits;
use framework::class_registry::SystemClock;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use crate::linear_random_iterator::LinearRandomIterator;
use crate::load_save_help::{
    LoadError, MAX_VECTOR_COUNT, read_bounded_count, read_s3d_transform, read_s3d_vector3, read_u32_checked,
    transform_legacy_load, write_s3d_bounding_box, write_s3d_transform, write_s3d_vector3,
};
use crate::occupant::Occupant;
use crate::prop_occupant::VisualEffectObject;
use av_iface::PropOccupantVisualEffectInterface;

/// Type identifier reported for construction occupants: `CONSTRUCTION_OCCUPANT_TYPE`.
pub const CONSTRUCTION_OCCUPANT_TYPE: u32 = 0x096e_763c;
/// Interface ID under which a prop occupant visual effect is read back from a serialized stream (decimal 695708233).
pub const IID_PROP_OCCUPANT_VISUAL_EFFECT: u32 = 0x2977_aa49;
/// IID of `ReadSerializable` for the crew's automaton (Read, -1447817467; the same as
/// the dispatch manager's IID).
pub const IID_CREW_AUTOMATON: u32 = 0xa9b4_0f05;
/// The four message-server notifications a construction occupant registers in Init and removes in
/// Shutdown, in order.
pub const CONSTRUCTION_NOTIFICATIONS: msg::Subscriptions =
    msg::subscriptions![msg::Daily, msg::ViewChanged, msg::ViewFilterChanged, msg::CityPostInit];
/// RemoveTickableObject/AddTickableObject(this+8, 128).
pub const ATM_TICK_FLAGS: u32 = 128;
/// `SendConstructionMessage` do Shutdown (-907562520).
pub const MSG_CONSTRUCTION_SHUTDOWN: u32 = <msg::ConstructionShutdown as MessageId>::ID;
/// `SendConstructionMessage` do `DoDailySim` ao passar ao estado 1 (1239921122).
pub const MSG_CONSTRUCTION_STAGE: u32 = <msg::ConstructionStage as MessageId>::ID;
/// Mensagem do `SetBuildingCompletion` (695709231).
pub const MSG_BUILDING_COMPLETION: u32 = <msg::BuildingCompletion as MessageId>::ID;
/// `PostOccupantMessage` do `SetScaffoldHeight` (-1712385722).
pub const MSG_OCCUPANT_MOVED: u32 = <msg::OccupantMoved as MessageId>::ID;
/// `AddOccupantGroup` do Init (`movl $0x5007`).
pub const CONSTRUCTION_OCCUPANT_GROUP: u32 = 0x5007;

/// Resource IDs of the scaffold textures: the first of five textures for each of the six games.
pub const SCAFFOLD_TEXTURE_RES_ID: [u32; 6] =
    [0x696f_3000, 0x696f_2000, 0x696f_1000, 0x696f_2000, 0x696f_4000, 0x696f_5000];
/// Model IDs of the crane models.
pub const CRANE_MODEL_ID: [u32; 3] = [0x1c21_0000, 0x1c22_0000, 0x282a_0000];
/// Universal prop IDs, added to the prop list before the ground-only props.
pub const UNIVERSAL_PROPS: [u32; 5] = [0x0200_0000, 0x0201_0000, 0x0205_0000, 0x0304_0000, 0x0305_0000];
/// Ground-only prop IDs, added to the prop list after the universal props and only when the prop manager knows them.
pub const GROUND_ONLY_PROPS: [u32; 3] = [0x0303_0000, 0x0205_0000, 0x0206_0000];
/// Type and group of the scaffold's textures (Init: `0x1abe787d7ab50e44`).
pub const SCAFFOLD_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const SCAFFOLD_TEXTURE_GROUP: u32 = 0x1abe_787d;
/// Key of the tuning exemplar (`StaticInit`: `0x2989fd576534284a`, instance 0x8989dbe3) and the IID of
/// `GetResource` (-1524539147).
pub const TUNING_KEY: (u32, u32, u32) = (0x6534_284a, 0x2989_fd57, 0x8989_dbe3);
pub const IID_RES_EXEMPLAR: u32 = 0xa521_60f5;
/// As propriedades de tuning (0x8989ec22..0x8989ec2e), na ordem do `StaticInit`.
pub const TUNING_PROPS: [u32; 13] = [
    0x8989_ec22,
    0x8989_ec23,
    0x8989_ec24,
    0x8989_ec25,
    0x8989_ec26,
    0x8989_ec27,
    0x8989_ec28,
    0x8989_ec29,
    0x8989_ec2a,
    0x8989_ec2b,
    0x8989_ec2c,
    0x8989_ec2d,
    0x8989_ec2e,
];
/// Type and group of the crane model objects (`0xbadb57f15ad0e817`) and the IID (-1697585181).
pub const CRANE_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const CRANE_MODEL_GROUP: u32 = 0xbadb_57f1;
pub const IID_CRANE_MODEL_RES: u32 = 0x9ad0_e7e3;

/// 12-byte entry holding a prop's ID and two words (at offsets 4 and 12) taken from its profile.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConstructionPropEntry {
    pub id: u32,
    pub width: u32,
    pub depth: u32,
}

/// The class's statics (sf*, sn*, sb*, sPropList). The initial values come from the __DATA
/// (the initialised data section); the rest are zero-initialised.
#[derive(Clone, Debug)]
pub struct ConstructionStatics {
    /// Set once the class-wide static data has been initialised.
    pub static_initialized: bool,
    /// Height of one scaffold segment (3.0).
    pub segment_height: f32,
    /// Width of a scaffold post (1.0).
    pub post_width: f32,
    /// Scaffold gap (1.0).
    pub scaffold_gap: f32,
    /// Width of a scaffold plank (2.0).
    pub plank_width: f32,
    /// Rate at which the scaffold grows (1.0).
    pub scaffold_growth_rate: f32,
    /// Rate at which the scaffold is removed (2.0).
    pub scaffold_removal_rate: f32,
    /// Width of a crane post (1.5).
    pub crane_post_width: f32,
    /// Gap between a crane post and the building (0.5).
    pub crane_post_to_building_gap: f32,
    /// How far the crane rises above the scaffold (1.0).
    pub crane_height_above_scaffold: f32,
    /// Time for one full crane rotation (6000.0).
    pub crane_time_of_full_rotation: f32,
    /// Length of each of the three cranes, derived from the model bounds during static init.
    pub crane_length: [f32; 3],
    /// Front-arm length of each of the three cranes, derived from the model bounds during static init.
    pub crane_front_arm_length: [f32; 3],
    /// Back-arm length of each of the three cranes, derived from the model bounds during static init.
    pub crane_back_arm_length: [f32; 3],
    /// Texture scale for planks.
    pub plank_texture_scale: f32,
    /// Texture scale for scaffolding.
    pub scaffold_texture_scale: f32,
    /// Texture scale for girders.
    pub girder_texture_scale: f32,
    /// The (dx, dz) offsets of the four top planks, at plus or minus the plank width, fixed on the first model rebuild; `None` until then.
    pub inset_value: Option<[f32; 8]>,
    /// Prop list shared by all construction occupants, filled during static init.
    pub prop_list: Vec<ConstructionPropEntry>,
    /// Total number of entries in the prop list.
    pub total_prop_count: u32,
    /// Number of universal props at the start of the prop list.
    pub universal_prop_count: u32,
}

/// Places one prop: (box, prop index, out prop, flag) -> placed.
type PlaceProp<'a> = dyn FnMut(&mut BoundingBox, u32, &mut Option<Rc<dyn PropOccupantInterface>>, bool) -> bool + 'a;

impl Default for ConstructionStatics {
    fn default() -> Self {
        ConstructionStatics {
            static_initialized: false,
            segment_height: 3.0,
            post_width: 1.0,
            scaffold_gap: 1.0,
            plank_width: 2.0,
            scaffold_growth_rate: 1.0,
            scaffold_removal_rate: 2.0,
            crane_post_width: 1.5,
            crane_post_to_building_gap: 0.5,
            crane_height_above_scaffold: 1.0,
            crane_time_of_full_rotation: 6000.0,
            crane_length: [0.0; 3],
            crane_front_arm_length: [0.0; 3],
            crane_back_arm_length: [0.0; 3],
            plank_texture_scale: 0.0,
            scaffold_texture_scale: 0.0,
            girder_texture_scale: 0.0,
            inset_value: None,
            prop_list: Vec::new(),
            total_prop_count: 0,
            universal_prop_count: 0,
        }
    }
}

/// Acesso aos estáticos da classe.
pub fn with_statics<R>(f: impl FnOnce(&mut ConstructionStatics) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.statics.borrow_mut()))
}

/// Seeds the shared random generator, creating it if it does not exist yet.
/// The generator is marked static before it is seeded. Static init runs at the first construction occupant's init, after the takeover reseed, so draws continue from the local-time seed. Marking it after seeding made the first draw use the takeover seed and changed the props, cranes and crews of every new city.
fn seed_s_random(seed: u32) {
    RANDOM.with(|r| {
        let mut r = r.borrow_mut();
        r.get_or_insert_with(|| Random::new(seed).game_static()).seed(seed);
    });
}

/// Seed for the class's static init, which runs while the game runs: the local date (month + 1, day, year + 1900) and time as seconds since the time reference date, without any xor; a Julian day of 0 yields 0.
pub fn static_init_seed(now: LocalTime) -> u32 {
    let jday = JulianDate::new(now.mon + 1, now.mday, now.year + 1900).jday();
    if jday == 0 {
        return 0;
    }
    jday.wrapping_sub(REF_JDAY)
        .wrapping_mul(86_400)
        .wrapping_add(now.hour.wrapping_mul(3600).wrapping_add(now.sec.wrapping_add(now.min.wrapping_mul(60))))
}

/// Static initialisation using the system clock.
pub fn static_init_class() {
    static_init_class_with(&SystemClock);
}

/// Runs static initialisation once: reseeds the random generator from local time (one draw), reads the tuning exemplar and the measurements of the three cranes from the resource manager, and builds the prop list from the universal props followed by the ground-only props the prop manager knows.
pub fn static_init_class_with(clock: &dyn GuidClock) {
    if with_statics(|s| s.static_initialized) {
        return;
    }
    with_statics(|s| s.static_initialized = true);
    let now = clock.local(clock.now());
    seed_s_random(static_init_seed(now));
    load_tuning_and_crane_lengths();
    // sPropList: end = begin, reserve(8), snUniversalPropCount = 0. The spPropManager is read once,
    // without a null check.
    let pm = ctx().prop_manager();
    with_statics(|s| {
        s.prop_list.clear();
        s.prop_list.reserve(8);
        s.universal_prop_count = 0;
    });
    for id in UNIVERSAL_PROPS {
        if let Some(p) = pm.get_prop_profile_ptr(id) {
            with_statics(|s| {
                s.prop_list.push(ConstructionPropEntry { id, width: p.values[0], depth: p.values[2] });
                s.universal_prop_count = s.universal_prop_count.wrapping_add(1);
            });
        }
    }
    with_statics(|s| s.total_prop_count = s.universal_prop_count);
    for id in GROUND_ONLY_PROPS {
        if let Some(p) = pm.get_prop_profile_ptr(id) {
            with_statics(|s| {
                s.prop_list.push(ConstructionPropEntry { id, width: p.values[0], depth: p.values[2] });
                s.total_prop_count = s.total_prop_count.wrapping_add(1);
            });
        }
    }
}

/// Reads the tuning exemplar's 13 float properties. The four scales and two rates are stored as 1.0 / value when the property is present.
/// For each crane model, takes the bounds of its first model, starting from min (1, 1, 1) and max 0. Crane length is max.x - min.x, the front arm length is the larger of |min.x| and |max.x|, and the back arm length is the smaller.
fn load_tuning_and_crane_lengths() {
    let key = PersistResourceKey { type_id: TUNING_KEY.0, group_id: TUNING_KEY.1, instance_id: TUNING_KEY.2 };
    if let Some(ex) = sl::get_resource::<dyn av_iface::ResExemplarInterface>(&key) {
        // AsISCPropertyHolder; the property helper calls GetProperty on it without testing.
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original dereferences it)");
        let get = |id: u32, v: &mut f32| crate::property::PropertyHelp::get_property_value_float32(&*h, id, v);
        with_statics(|s| {
            let p = TUNING_PROPS;
            get(p[0], &mut s.segment_height);
            get(p[1], &mut s.post_width);
            get(p[2], &mut s.scaffold_gap);
            get(p[3], &mut s.plank_width);
            if get(p[4], &mut s.plank_texture_scale) {
                s.plank_texture_scale = 1.0f32 / s.plank_texture_scale;
            }
            if get(p[5], &mut s.scaffold_texture_scale) {
                s.scaffold_texture_scale = 1.0f32 / s.scaffold_texture_scale;
            }
            if get(p[6], &mut s.girder_texture_scale) {
                s.girder_texture_scale = 1.0f32 / s.girder_texture_scale;
            }
            if get(p[7], &mut s.scaffold_growth_rate) {
                s.scaffold_growth_rate = 1.0f32 / s.scaffold_growth_rate;
            }
            if get(p[8], &mut s.scaffold_removal_rate) {
                s.scaffold_removal_rate = 1.0f32 / s.scaffold_removal_rate;
            }
            get(p[9], &mut s.crane_post_width);
            get(p[10], &mut s.crane_post_to_building_gap);
            get(p[11], &mut s.crane_height_above_scaffold);
            get(p[12], &mut s.crane_time_of_full_rotation);
        });
        // Release: the drop of `ex`.
    }
    for (i, &id) in CRANE_MODEL_ID.iter().enumerate() {
        let key = PersistResourceKey { type_id: CRANE_MODEL_TYPE, group_id: CRANE_MODEL_GROUP, instance_id: id };
        let Some(Some(m)) = crane_model(&key) else { continue };
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        m.get_bounds(&mut bb);
        let (mn, mx) = (bb.min.x, bb.max.x);
        let (len, front, back) = crane_arm_lengths(mn, mx);
        with_statics(|s| {
            s.crane_length[i] = len;
            s.crane_front_arm_length[i] = front;
            s.crane_back_arm_length[i] = back;
        });
    }
}

/// Arithmetic on min.x and max.x of the crane bounds: (max - min, max(|min|, |max|), min(|max|, |min|)), where |x| is x < 0 ? -x : x.
fn crane_arm_lengths(mn: f32, mx: f32) -> (f32, f32, f32) {
    let abs = |x: f32| if x < 0.0 { -x } else { x };
    let (a_mn, a_mx) = (abs(mn), abs(mx));
    // maxss dst, src: dst > src ? dst : src; minss dst, src: dst < src ? dst : src.
    let front = if a_mn > a_mx { a_mn } else { a_mx };
    let back = if a_mx < a_mn { a_mx } else { a_mn };
    (mx - mn, front, back)
}

/// The plain-data (`Send + Sync`) scalar tail of a construction record: the stage, the day and segment counters, the
/// durations, the crane animation state. It is decoded as one unit by [`ConstructionOccupant::read_checked`] and
/// written back in the same order, so the save format stays byte-identical.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConstructionSchedule {
    pub stage: i32,
    pub start_day: u32,
    pub unknown_208: u32,
    pub next_day: u32,
    pub segment_count: u32,
    pub current_segment: u32,
    pub scaffold_total_height: f32,
    pub base_height: f32,
    pub grow_duration: u32,
    pub segment_duration: u32,
    pub removal_duration: u32,
    pub build_duration: u32,
    pub ticks: u32,
    pub crane_state: i32,
    pub crane_yaw_min: f32,
    pub crane_yaw_max: f32,
    pub flag_240: u8,
    pub crane_ticks: u32,
    pub crane_duration: u32,
    pub crane_yaw_to: f32,
    pub crane_yaw_from: f32,
    pub crane_kind: u8,
}

fn read_f32_checked(s: &dyn IStream) -> Result<f32, LoadError> {
    let mut v = 0f32;
    if s.get_float32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

fn read_i8_checked(s: &dyn IStream) -> Result<i8, LoadError> {
    let mut v = 0i8;
    if s.get_sint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

fn read_u8_checked(s: &dyn IStream) -> Result<u8, LoadError> {
    let mut v = 0u8;
    if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

impl ConstructionSchedule {
    /// Decodes the tail in the order `write` produces it; a flag byte is any non-zero value.
    pub fn read(s: &dyn IStream) -> Result<Self, LoadError> {
        Ok(Self {
            stage: i32::from(read_i8_checked(s)?),
            start_day: read_u32_checked(s)?,
            unknown_208: read_u32_checked(s)?,
            next_day: read_u32_checked(s)?,
            segment_count: read_u32_checked(s)?,
            current_segment: read_u32_checked(s)?,
            scaffold_total_height: read_f32_checked(s)?,
            base_height: read_f32_checked(s)?,
            grow_duration: read_u32_checked(s)?,
            segment_duration: read_u32_checked(s)?,
            removal_duration: read_u32_checked(s)?,
            build_duration: read_u32_checked(s)?,
            ticks: read_u32_checked(s)?,
            crane_state: i32::from(read_i8_checked(s)?),
            crane_yaw_min: read_f32_checked(s)?,
            crane_yaw_max: read_f32_checked(s)?,
            flag_240: u8::from(read_u8_checked(s)? != 0),
            crane_ticks: read_u32_checked(s)?,
            crane_duration: read_u32_checked(s)?,
            crane_yaw_to: read_f32_checked(s)?,
            crane_yaw_from: read_f32_checked(s)?,
            crane_kind: read_u8_checked(s)?,
        })
    }

    /// Writes the tail; stage and crane state are stored as signed bytes.
    pub fn write(&self, s: &dyn OStream) {
        s.set_sint8(self.stage.trunc::<i8>());
        s.set_uint32(self.start_day);
        s.set_uint32(self.unknown_208);
        s.set_uint32(self.next_day);
        s.set_uint32(self.segment_count);
        s.set_uint32(self.current_segment);
        s.set_float32(self.scaffold_total_height);
        s.set_float32(self.base_height);
        s.set_uint32(self.grow_duration);
        s.set_uint32(self.segment_duration);
        s.set_uint32(self.removal_duration);
        s.set_uint32(self.build_duration);
        s.set_uint32(self.ticks);
        s.set_sint8(self.crane_state.trunc::<i8>());
        s.set_float32(self.crane_yaw_min);
        s.set_float32(self.crane_yaw_max);
        write_bool(s, self.flag_240 != 0);
        s.set_uint32(self.crane_ticks);
        s.set_uint32(self.crane_duration);
        s.set_float32(self.crane_yaw_to);
        s.set_float32(self.crane_yaw_from);
        s.set_uint8(self.crane_kind);
    }

    /// Copies the occupant's cells.
    pub fn from_occupant(o: &ConstructionOccupant) -> Self {
        Self {
            stage: o.stage.get(),
            start_day: o.start_day.get(),
            unknown_208: o.unknown_208.get(),
            next_day: o.next_day.get(),
            segment_count: o.segment_count.get(),
            current_segment: o.current_segment.get(),
            scaffold_total_height: o.scaffold_total_height.get(),
            base_height: o.base_height.get(),
            grow_duration: o.grow_duration.get(),
            segment_duration: o.segment_duration.get(),
            removal_duration: o.removal_duration.get(),
            build_duration: o.build_duration.get(),
            ticks: o.ticks.get(),
            crane_state: o.crane_state.get(),
            crane_yaw_min: o.crane_yaw_min.get(),
            crane_yaw_max: o.crane_yaw_max.get(),
            flag_240: o.flag_240.get(),
            crane_ticks: o.crane_ticks.get(),
            crane_duration: o.crane_duration.get(),
            crane_yaw_to: o.crane_yaw_to.get(),
            crane_yaw_from: o.crane_yaw_from.get(),
            crane_kind: o.crane_kind.get(),
        }
    }

    /// Stores every field into the occupant's cells.
    pub fn store_into(&self, o: &ConstructionOccupant) {
        o.stage.set(self.stage);
        o.start_day.set(self.start_day);
        o.unknown_208.set(self.unknown_208);
        o.next_day.set(self.next_day);
        o.segment_count.set(self.segment_count);
        o.current_segment.set(self.current_segment);
        o.scaffold_total_height.set(self.scaffold_total_height);
        o.base_height.set(self.base_height);
        o.grow_duration.set(self.grow_duration);
        o.segment_duration.set(self.segment_duration);
        o.removal_duration.set(self.removal_duration);
        o.build_duration.set(self.build_duration);
        o.ticks.set(self.ticks);
        o.crane_state.set(self.crane_state);
        o.crane_yaw_min.set(self.crane_yaw_min);
        o.crane_yaw_max.set(self.crane_yaw_max);
        o.flag_240.set(self.flag_240);
        o.crane_ticks.set(self.crane_ticks);
        o.crane_duration.set(self.crane_duration);
        o.crane_yaw_to.set(self.crane_yaw_to);
        o.crane_yaw_from.set(self.crane_yaw_from);
        o.crane_kind.set(self.crane_kind);
    }
}

/// Crew list entry: two boolean flags and an automaton.
#[derive(Clone)]
pub struct CrewData {
    pub f10: bool,
    /// The crew follows the height of the scaffold (`SetScaffoldHeight`).
    pub follows_scaffold_height: bool,
    pub automaton: Option<Rc<dyn AutomatonInterface>>,
}

/// The original's COM interfaces (the occupant interface, the message target, the base occupant and
/// the base model) are the object itself and the fields `occ` and `model`.
///
/// The scaffold's vertex buffers (`verts`, `girder_verts` and `crane_verts`) are flat `Vec<f32>`s:
/// the index is the byte offset / 4 (filled in by RebuildModel/CreateCrane, R-O1-02b/02c).
pub struct ConstructionOccupant {
    me: Weak<ConstructionOccupant>,
    /// The base occupant (its flags byte is read through `get_flags()`).
    pub occ: Occupant,
    /// The base model instance (its properties value is 5).
    pub model: ModelInstanceBasic,
    /// The lot.
    pub lot: RefCell<Option<Rc<dyn LotInterface>>>,
    /// The building under construction.
    pub building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
    /// The transform.
    pub transform: RefCell<Transform>,
    /// The model's bounding box (min (1,1,1), max 0 in the constructor).
    pub bounds: RefCell<BoundingBox>,
    /// The scaffold's bounding box; max.y is the current height.
    pub scaffold_box: RefCell<BoundingBox>,
    /// The first is a bool read in Read; the second is 1 after a Read.
    pub has_crane: Cell<u8>,
    pub loaded_from_save: Cell<u8>,
    /// The six vertex arrays (freed in Shutdown); 0..3 are the posts (20 B vertices), and the two
    /// at the end are the planks.
    pub verts: RefCell<[Option<Vec<f32>>; 6]>,
    /// The beam vertices (16 B per vertex, 20 per post).
    pub girder_verts: RefCell<Option<Vec<f32>>>,
    pub render_state: Cell<PackedRenderStateBits>,
    pub rotation_change_pending: Cell<u8>,
    /// The crane model.
    pub crane: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    /// The crane's position.
    pub crane_pos: RefCell<Vector3>,
    /// The crane's vertices (16 B per vertex).
    pub crane_verts: RefCell<Option<Vec<f32>>>,
    /// A list of lists of texture bindings, 6 x 5.
    pub textures: RefCell<Vec<Vec<Option<Rc<TextureBindingRef>>>>>,
    pub crane_kind: Cell<u8>,
    /// A list of prop occupants (null stays in the list, as in Read).
    pub props_a: RefCell<Vec<Option<Rc<dyn PropOccupantInterface>>>>,
    /// A list of prop occupants, the ones that follow the scaffold.
    pub props_b: RefCell<Vec<Option<Rc<dyn PropOccupantInterface>>>>,
    /// Spark visual effects, held through the `PropOccupantVisualEffectInterface` interface, so a loaded effect is the same object as a created one.
    pub effects: RefCell<Vec<Option<Rc<dyn PropOccupantVisualEffectInterface>>>>,
    /// The dust visual effect (the base interface, as `effects`).
    pub dust: RefCell<Option<Rc<dyn PropOccupantVisualEffectInterface>>>,
    /// The stage (0..4; 4 = ready).
    pub stage: Cell<i32>,
    pub start_day: Cell<u32>,
    pub unknown_208: Cell<u32>,
    /// The simulator day of the next stage change.
    pub next_day: Cell<u32>,
    /// How many segments.
    pub segment_count: Cell<u32>,
    /// The current segment (1-based).
    pub current_segment: Cell<u32>,
    /// Floats.
    pub scaffold_total_height: Cell<f32>,
    pub base_height: Cell<f32>,
    /// The durations (in days and in ticks) of each stage.
    pub grow_duration: Cell<u32>,
    pub segment_duration: Cell<u32>,
    pub removal_duration: Cell<u32>,
    pub build_duration: Cell<u32>,
    /// Ticks accumulated in the stage.
    pub ticks: Cell<u32>,
    /// The crane state (0 stopped, 1 waiting, 2 rotating).
    pub crane_state: Cell<i32>,
    /// The range of the turn.
    pub crane_yaw_min: Cell<f32>,
    pub crane_yaw_max: Cell<f32>,
    /// A bool.
    pub flag_240: Cell<u8>,
    /// Ticks of the current movement; its duration.
    pub crane_ticks: Cell<u32>,
    pub crane_duration: Cell<u32>,
    /// The destination yaw; the origin yaw.
    pub crane_yaw_to: Cell<f32>,
    pub crane_yaw_from: Cell<f32>,
    /// A list of `CrewData`.
    pub crews: RefCell<Vec<CrewData>>,
}

fn identity_transform() -> Transform {
    let v = |x, y, z| Vector3 { x, y, z };
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

fn empty_box() -> BoundingBox {
    BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } }
}

/// spMS2 of av_iface (the slot is `dyn Any`). The original does not check for null.
fn sl_ms2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}

/// Reads the min and then the max corner, in the same order that `write_s3d_bounding_box` writes them.
fn read_s3d_bounding_box(s: &dyn IStream, b: &mut BoundingBox) {
    read_s3d_vector3(s, &mut b.min);
    read_s3d_vector3(s, &mut b.max);
}

/// Reads one byte; nonzero means true.
fn read_bool(s: &dyn IStream) -> u8 {
    let mut b = 0u8;
    s.get_uint8(&mut b);
    u8::from(b != 0)
}

/// Writes the flag as one byte.
fn write_bool(s: &dyn OStream, b: bool) {
    s.set_uint8(u8::from(b));
}

fn addr_of<T: ?Sized>(r: &Rc<T>) -> u64 {
    Rc::as_ptr(r).cast::<()>() as u64
}

framework::concrete_slot!(ConstructionOccupant);

impl ConstructionOccupant {
    /// Creates a construction occupant with an identity transform and both bounding boxes empty (min 1, max 0), everything else zeroed or null, empty lists, type 0x096e763c, and the model's properties count set to 5.
    pub fn new() -> Rc<Self> {
        let rc = {
            Rc::new_cyclic(|me| {
                let occ = Occupant::new();
                occ.set_type(CONSTRUCTION_OCCUPANT_TYPE);
                let model = ModelInstanceBasic::new();
                model.set_properties(5);
                ConstructionOccupant {
                    me: me.clone(),
                    occ,
                    model,
                    lot: RefCell::new(None),
                    building: RefCell::new(None),
                    transform: RefCell::new(identity_transform()),
                    bounds: RefCell::new(empty_box()),
                    scaffold_box: RefCell::new(empty_box()),
                    has_crane: Cell::new(0),
                    loaded_from_save: Cell::new(0),
                    verts: RefCell::new(Default::default()),
                    girder_verts: RefCell::new(None),
                    render_state: Cell::new(PackedRenderStateBits::default()),
                    rotation_change_pending: Cell::new(0),
                    crane: RefCell::new(None),
                    crane_pos: RefCell::new(Vector3 { x: 0.0, y: 0.0, z: 0.0 }),
                    crane_verts: RefCell::new(None),
                    textures: RefCell::new(Vec::new()),
                    crane_kind: Cell::new(0),
                    props_a: RefCell::new(Vec::new()),
                    props_b: RefCell::new(Vec::new()),
                    effects: RefCell::new(Vec::new()),
                    dust: RefCell::new(None),
                    stage: Cell::new(0),
                    start_day: Cell::new(0),
                    unknown_208: Cell::new(0),
                    next_day: Cell::new(0),
                    segment_count: Cell::new(0),
                    current_segment: Cell::new(0),
                    scaffold_total_height: Cell::new(0.0),
                    base_height: Cell::new(0.0),
                    grow_duration: Cell::new(0),
                    segment_duration: Cell::new(0),
                    removal_duration: Cell::new(0),
                    build_duration: Cell::new(0),
                    ticks: Cell::new(0),
                    crane_state: Cell::new(0),
                    crane_yaw_min: Cell::new(0.0),
                    crane_yaw_max: Cell::new(0.0),
                    flag_240: Cell::new(0),
                    crane_ticks: Cell::new(0),
                    crane_duration: Cell::new(0),
                    crane_yaw_to: Cell::new(0.0),
                    crane_yaw_from: Cell::new(0.0),
                    crews: RefCell::new(Vec::new()),
                }
            })
        };
        ConstructionOccupant::publish_concrete(&rc);
        rc
    }

    fn rc(&self) -> Rc<ConstructionOccupant> {
        self.me.upgrade().expect("cSC4ConstructionOccupant outside the Rc")
    }

    /// The message target subobject.
    fn as_target(&self) -> TargetRef {
        self.rc() as TargetRef
    }

    /// Forwards the reference count to the base occupant.
    pub fn add_ref(&self) -> u32 {
        self.occ.add_ref()
    }

    /// Forwards the release to the base occupant.
    pub fn release(&self) -> u32 {
        self.occ.release()
    }

    pub fn occ_init(&self) -> bool {
        if self.occ.is_initialized() {
            return true;
        }
        self.occ.init(self);
        if !with_statics(|s| s.static_initialized) {
            static_init_class();
        }
        let ms2 = sl_ms2();
        let target = self.as_target();
        CONSTRUCTION_NOTIFICATIONS.add(&*ms2, &target);
        let atm = crate::sl_accessor::atm_typed().expect("SL::ATM null (the original dereferences it)");
        atm.add_tickable_object(Some(&target), ATM_TICK_FLAGS);
        if self.textures.borrow().is_empty() {
            {
                let mut tex = self.textures.borrow_mut();
                tex.resize(6, Vec::new());
                for row in tex.iter_mut() {
                    row.resize(5, None);
                }
            }
            let factory = ctx().try_texture_binding_factory();
            for (i, &base) in SCAFFOLD_TEXTURE_RES_ID.iter().enumerate() {
                for j in 0..5u32 {
                    let key = PersistResourceKey {
                        type_id: SCAFFOLD_TEXTURE_TYPE,
                        group_id: SCAFFOLD_TEXTURE_GROUP,
                        instance_id: base.wrapping_add(j),
                    };
                    // The original does not check the null service; the lookup is
                    // `get_binding_by_key`.
                    let f = factory.as_ref().expect("cIS3DTextureBindingFactory null (the original dereferences it)");
                    let out = f.get_binding_by_key(&key);
                    self.textures.borrow_mut()[i][j as usize] = out;
                }
            }
        }
        let mut rs = self.render_state.get();
        rs.pack_render_state(true, true, true, false, true, 1, false, 3, 4, 5, -1, -1.0, 1, -1);
        self.render_state.set(rs);
        self.occ.add_occupant_group(self, CONSTRUCTION_OCCUPANT_GROUP);
        true
    }

    /// Builds a standard message of the given type with the occupant attached and the flag stored as data 1, then posts it to the message service without immediate delivery.
    pub fn send_construction_message(&self, msg_type: u32, is_immediate: bool) {
        // 0xc9e7b1e8 and 0x49e7b1e2 have the same payload: the first one's, with the type given.
        let m: MessageRef = framework::message2::make::<msg::ConstructionShutdown>(&msg::ConstructionShutdown {
            occupant: ConstructionOccupantInterface::as_occupant(self),
            flag: is_immediate,
        });
        m.set_type(msg_type);
        sl_ms2().message_post(&m, false);
    }

    /// Shuts the occupant down by releasing the dust and effects references. They are dropped from the field rather than left dangling, since an Rc cannot dangle.
    pub fn occ_shutdown(&self) -> bool {
        if !self.occ.is_initialized() {
            return true;
        }
        self.send_construction_message(MSG_CONSTRUCTION_SHUTDOWN, false);
        self.occ.shutdown(self);
        drop(self.lot.borrow_mut().take());
        drop(self.building.borrow_mut().take());
        let ms2 = sl_ms2();
        let target = self.as_target();
        CONSTRUCTION_NOTIFICATIONS.remove(&*ms2, &target);
        let atm = crate::sl_accessor::atm_typed().expect("SL::ATM null (the original dereferences it)");
        atm.remove_tickable_object(Some(&target), ATM_TICK_FLAGS);
        if !self.textures.borrow().is_empty() {
            // Releases each texture binding, then empties the vectors.
            self.textures.borrow_mut().clear();
        }
        for v in self.verts.borrow_mut().iter_mut() {
            *v = None;
        }
        *self.girder_verts.borrow_mut() = None;
        drop(self.crane.borrow_mut().take());
        *self.crane_verts.borrow_mut() = None;
        let pm = ctx().try_prop_manager();
        for list in [&self.props_a, &self.props_b] {
            let items: Vec<_> = list.borrow_mut().drain(..).collect();
            for p in items.into_iter().flatten() {
                if let Some(pm) = &pm {
                    pm.remove_prop_a(p.as_occupant().as_ref());
                }
                drop(p);
            }
        }
        let dust = self.dust.borrow_mut().take();
        if let (Some(pm), Some(d)) = (&pm, &dust) {
            pm.remove_prop_a(d.as_occupant().as_ref());
        }
        drop(dust);
        let effects: Vec<_> = self.effects.borrow_mut().drain(..).collect();
        for e in effects.into_iter().flatten() {
            if let Some(pm) = &pm {
                pm.remove_prop_a(e.as_occupant().as_ref());
            }
            drop(e);
        }
        if self.crews.borrow().is_empty() {
            return true;
        }
        let ped = ctx().city().get_pedestrian_manager();
        let crews: Vec<_> = self.crews.borrow_mut().drain(..).collect();
        for c in crews {
            if let Some(ped) = &ped {
                ped.remove_automaton(c.automaton.as_ref(), false);
            }
            drop(c);
        }
        true
    }

    /// Writes the data as version 5: the version number, the base data, then the fields in order.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(5);
        if self.occ.write(self, s) {
            let su = s;
            let lot = self.lot.borrow().clone();
            write_serializable_rc(su, lot.as_ref());
            let b = self.building.borrow().clone();
            write_serializable_rc(su, b.as_ref());
            write_s3d_transform(s, &self.transform.borrow());
            write_s3d_bounding_box(s, &self.bounds.borrow());
            write_s3d_bounding_box(s, &self.scaffold_box.borrow());
            write_bool(s, self.crane.borrow().is_some());
            write_s3d_vector3(s, &self.crane_pos.borrow());
            for list in [&self.props_a, &self.props_b] {
                let items = list.borrow().clone();
                s.set_uint32(items.len().trunc::<u32>());
                for p in &items {
                    write_serializable_rc(su, p.as_ref());
                }
            }
            let effects = self.effects.borrow().clone();
            s.set_uint32(effects.len().trunc::<u32>());
            for e in &effects {
                let o = e.as_ref().and_then(|e| e.as_occupant());
                write_serializable_rc(su, o.as_ref());
            }
            let dust = self.dust.borrow().clone().and_then(|d| d.as_occupant());
            write_serializable_rc(su, dust.as_ref());
            ConstructionSchedule::from_occupant(self).write(s);
            let crews = self.crews.borrow().clone();
            s.set_uint32(crews.len().trunc::<u32>());
            for c in &crews {
                write_bool(s, c.f10);
                write_bool(s, c.follows_scaffold_height);
                write_serializable_rc(su, c.automaton.as_ref());
            }
        }
        !s.get_error()
    }

    /// Fails if the stored version is below 4. Sets an internal flag to 1 and reads the base, then the objects through the serializer without adding references; null entries go into the lists. The legacy transform is applied up to version 4.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read_impl`]: the cause of a failed load. The object lists are filled as they are read,
    /// the scalar tail is stored once it is complete.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut version = 0u16;
        if !s.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version < 4 {
            return Err(LoadError::UnsupportedVersion { expected: 4, got: u32::from(version) });
        }
        self.loaded_from_save.set(1);
        if self.occ.read(s) {
            let su = s;
            drop(self.lot.borrow_mut().take());
            let lot = crate::load_save::read_serializable::<dyn LotInterface>(su, false).ok().flatten();
            *self.lot.borrow_mut() = lot;
            drop(self.building.borrow_mut().take());
            let b = crate::load_save::read_serializable::<dyn BuildingOccupantInterface>(su, false).ok().flatten();
            *self.building.borrow_mut() = b;
            if version <= 4 {
                transform_legacy_load(s, &mut self.transform.borrow_mut());
            } else {
                read_s3d_transform(s, &mut self.transform.borrow_mut());
            }
            read_s3d_bounding_box(s, &mut self.bounds.borrow_mut());
            read_s3d_bounding_box(s, &mut self.scaffold_box.borrow_mut());
            self.has_crane.set(read_bool(s));
            read_s3d_vector3(s, &mut self.crane_pos.borrow_mut());
            for list in [&self.props_a, &self.props_b] {
                let n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
                for _ in 0..n {
                    if s.get_error() {
                        return Err(LoadError::StreamError);
                    }
                    let p = crate::load_save::read_serializable::<dyn PropOccupantInterface>(su, false).ok().flatten();
                    list.borrow_mut().push(p);
                }
            }
            let n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
            self.effects.borrow_mut().reserve((n as usize).min(4096));
            for _ in 0..n {
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                let e = crate::load_save::read_serializable_as::<dyn PropOccupantVisualEffectInterface>(
                    su,
                    IID_PROP_OCCUPANT_VISUAL_EFFECT,
                    false,
                )
                .ok()
                .flatten();
                self.effects.borrow_mut().push(e);
            }
            let d = crate::load_save::read_serializable_as::<dyn PropOccupantVisualEffectInterface>(
                su,
                IID_PROP_OCCUPANT_VISUAL_EFFECT,
                false,
            )
            .ok()
            .flatten();
            *self.dust.borrow_mut() = d;
            ConstructionSchedule::read(s)?.store_into(self);
            let n = read_bounded_count(s, MAX_VECTOR_COUNT)?;
            for _ in 0..n {
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                let f10 = read_bool(s) != 0;
                let f11 = read_bool(s) != 0;
                let a = crate::load_save::read_serializable::<dyn AutomatonInterface>(su, false).ok().flatten();
                self.crews.borrow_mut().push(CrewData { f10, follows_scaffold_height: f11, automaton: a });
            }
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Repositions the sparks. The four sides are shuffled with a linear random iterator. For each spark, a Gaussian point is drawn on its side of the scaffold and a Gaussian height between the bounding box's min and max y. Each spark is then positioned and its effect started.
    pub fn reposition_sparks(&self) {
        let n = self.effects.borrow().len().trunc::<i32>();
        if n == 0 {
            return;
        }
        let b = *self.scaffold_box.borrow();
        Self::spark_positions(&b, n, |i, pos| {
            let Some(e) = self.effects.borrow().get(i).cloned().flatten() else { return };
            if let Some(o) = e.as_occupant() {
                o.set_position(pos);
            }
            e.start_effect(true);
        });
    }

    /// Computes the same spark side and Gaussian positions as the repositioning, in the same order, without touching objects. Calls place(i, pos) for each spark instead. The placement callback does not consume the random generator.
    pub(crate) fn spark_positions(b: &BoundingBox, n: i32, mut place: impl FnMut(usize, &[f32; 3])) {
        let mut it = LinearRandomIterator {
            state: 1,
            mode: 0,
            needs_rebuild: 1,
            count: 4,
            position: 0,
            start: 0,
            step: 1,
            ..Default::default()
        };
        it.reset(true);
        // The position (stack garbage in the original until the first drawn side).
        let mut pos = [0.0f32; 3];
        let mut side: u32 = 0;
        // Um passo do Next inline: `Some(lado)` ou `None` com o iterador esgotado (estado 2).
        fn step(it: &mut LinearRandomIterator) -> Option<u32> {
            if it.mode == 0 {
                let i = it.position.cast_signed();
                if i >= it.vector_8.len().trunc::<i32>() {
                    it.state = 2;
                    return None;
                }
                it.position = it.position.wrapping_add(1);
                Some(it.vector_8[i.wrap::<usize>()])
            } else {
                let i = it.position.cast_signed();
                if i >= it.count.cast_signed() {
                    it.state = 2;
                    return None;
                }
                let v = (it.step.wrapping_add(it.start)) % (it.count.cast_signed());
                it.start = v;
                it.position = it.position.wrapping_add(1);
                Some(v.cast_unsigned())
            }
        }
        let (minx, miny, minz, maxx, maxy, maxz) = (b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z);
        let gauss =
            |lo: f32, hi: f32| with_s_random(|r| r.random_double_range_gaussian_fast(f64::from(lo), f64::from(hi)));
        for i in 0..n {
            let first = if it.state == 2 { None } else { step(&mut it) };
            if let Some(v) = first {
                side = v;
            } else {
                // Exhausted: Reset(true) and a new attempt; if it fails, the previous side stays.
                it.state = 2;
                it.reset(true);
                if it.state != 2
                    && let Some(v) = step(&mut it)
                {
                    side = v;
                }
            }
            match side {
                0 => {
                    pos[0] = gauss(minx, maxx).to_f32_lossy();
                    pos[2] = minz;
                }
                1 => {
                    pos[2] = gauss(minz, maxz).to_f32_lossy();
                    pos[0] = maxx;
                }
                2 => {
                    pos[0] = gauss(minx, maxx).to_f32_lossy();
                    pos[2] = maxz;
                }
                3 => {
                    pos[2] = gauss(minz, maxz).to_f32_lossy();
                    pos[0] = minx;
                }
                _ => {}
            }
            pos[1] = gauss(miny, maxy).to_f32_lossy();
            place(i.wrap::<usize>(), &pos);
        }
    }

    /// Does nothing without a building or when the value is unchanged. Otherwise updates the completion percent and posts a building-completion message that carries the building.
    pub fn set_building_completion(&self, p: &Percentage) {
        let Some(b) = self.building.borrow().clone() else { return };
        let cur = b.get_completion_percent();
        if cur.0 == p.0 {
            return;
        }
        b.set_completion_percent(p);
        // Posts the building-completion message without immediate delivery.
        // Receivers that want the building as a plain occupant read it from the same payload.
        framework::concrete_slot::publish_role_as(&b, &b.as_occupant());
        let m = msg::BuildingCompletion { building_ptr: addr_of(&b), building: Some(b.clone()) };
        framework::message2::post::<msg::BuildingCompletion>(&*sl_ms2(), &m, false);
    }

    /// The daily simulation stage machine: stages 0 and 2 advance one segment or move to stage 3, stage 1 repositions the sparks, and stage 3 finishes the construction.
    pub fn do_daily_sim(&self) {
        if self.building.borrow().is_none() || self.stage.get() == 4 {
            return;
        }
        let day = ctx().simulator().get_sim_date_number().cast_unsigned();
        if day < self.next_day.get() {
            return;
        }
        self.ticks.set(0);
        match self.stage.get() {
            0 | 2 => {
                let seg = self.current_segment.get().wrapping_add(1);
                self.current_segment.set(seg);
                if seg > self.segment_count.get() {
                    self.stage.set(3);
                    self.next_day.set(day.wrapping_add(self.removal_duration.get()));
                    let pm = ctx().prop_manager();
                    let items: Vec<_> = self.props_b.borrow_mut().drain(..).collect();
                    for p in items.into_iter().flatten() {
                        pm.remove_prop_a(p.as_occupant().as_ref());
                        drop(p);
                    }
                    if let Some(dust) = self.dust.borrow().clone() {
                        dust.stop_effect(true);
                    }
                } else {
                    self.send_construction_message(MSG_CONSTRUCTION_STAGE, true);
                    self.stage.set(1);
                    self.next_day.set(day.wrapping_add(self.segment_duration.get()));
                }
                let effects = self.effects.borrow().clone();
                for e in effects.into_iter().flatten() {
                    e.stop_effect(true);
                }
            }
            1 => {
                self.stage.set(2);
                self.next_day.set(day.wrapping_add(self.build_duration.get()));
                self.reposition_sparks();
            }
            3 => {
                self.stage.set(4);
                self.set_building_completion(&Percentage(1.0));
                if self.occ.get_flags() & 2 != 0 {
                    let r = ctx().renderer();
                    r.remove_model(self.as_model_instance().as_ref());
                    self.occ.set_all_flags(self.occ.get_flags() & 0xfd);
                }
                let om = ctx().occupant_manager();
                let me: Rc<dyn OccupantInterface> = self.rc();
                om.remove_occupant(Some(&me), false, 0);
                if let Some(lot) = self.lot.borrow().clone() {
                    lot.set_state(
                        av_iface::Lot_HabitationState(3),
                        av_iface::BuildingOccupant_WealthType(0),
                        av_iface::Lot_VacateReason(0),
                    );
                }
                OccupantInterface::shutdown(self);
            }
            _ => {}
        }
    }

    /// The `ModelInstanceInterface` view of this object (its virtual base subobject), for the renderer.
    // The trait method's signature returns an `Option`.
    #[allow(clippy::unnecessary_wraps, reason = "49 call sites in six crates take the Option form")]
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        Some(self.rc() as Rc<dyn ModelInstanceInterface>)
    }

    /// Sets the scaffold height. Updates the height at the vertices of the posts, planks and beams that have a post width, and moves the crane to the height plus its offset above the scaffold, along with its vertices. Moves the props that rise with the scaffold (their y position, sending a move message) and sets the crews' height.
    pub fn set_scaffold_height(&self, h: f32) {
        self.scaffold_box.borrow_mut().max.y = h;
        {
            let mut verts = self.verts.borrow_mut();
            for v in verts.iter_mut().take(4).flatten() {
                v[0x18 / 4] = h;
                v[0x2c / 4] = h;
            }
            if let Some(v) = verts[4].as_mut() {
                v[1] = h;
                for i in 0..15 {
                    v[(0x18 + 20 * i) / 4] = h;
                }
            }
            if let Some(v) = verts[5].as_mut() {
                v[1] = h;
                for i in 0..3 {
                    v[(0x18 + 20 * i) / 4] = h;
                }
            }
        }
        let (post_width, above) = with_statics(|s| (s.post_width, s.crane_height_above_scaffold));
        if let Some(v) = self.girder_verts.borrow_mut().as_mut() {
            let y = post_width + h;
            for post in 0..4usize {
                // v10 = 2 + 20*post: the vertices v10-1 and v10 of each group of 4 (bytes 4 to
                // 256).
                let base10 = 4 + (2 + 20 * post) * 16;
                for k in 0..4usize {
                    v[(base10 - 16 + 64 * k) / 4] = y;
                    v[(base10 + 64 * k) / 4] = y;
                }
                let base9 = 4 + (16 + 20 * post) * 16;
                for k in 0..4usize {
                    v[(base9 + 16 * k) / 4] = y;
                }
            }
        }
        let crane_y = above + h;
        let crane = self.crane.borrow().clone();
        if let Some(c) = &crane {
            self.crane_pos.borrow_mut().y = crane_y;
            let mut t = identity_transform();
            c.get_transform(&mut t);
            let p = self.crane_pos.borrow();
            t.trans_scale[0] = p.x;
            t.trans_scale[1] = p.y;
            t.trans_scale[2] = p.z;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
            drop(p);
            c.set_transform(&t);
        }
        if let Some(v) = self.crane_verts.borrow_mut().as_mut() {
            for k in 0..4usize {
                v[(20 + 64 * k) / 4] = crane_y;
                v[(36 + 64 * k) / 4] = crane_y;
            }
        }
        let props = self.props_b.borrow().clone();
        if !props.is_empty() {
            let om = ctx().try_occupant_manager();
            for p in props {
                let Some(p) = p else { continue };
                let mut pos = [0.0f32; 3];
                if let Some(o) = p.as_occupant() {
                    o.get_position(&mut pos);
                }
                pos[1] = h;
                if let Some(o) = p.as_occupant() {
                    o.set_position(&pos);
                }
                om.as_ref()
                    .expect("SL::spOccupantManager null (the original dereferences it)")
                    .move_occupant(p.as_occupant().as_ref(), false);
                if let Some(o) = p.as_occupant() {
                    o.post_occupant_message(MSG_OCCUPANT_MOVED, 0);
                }
            }
        }
        let crews = self.crews.borrow().clone();
        for c in crews {
            if c.follows_scaffold_height {
                let Some(a) = c.automaton else { continue };
                let mut pos = [0.0f32; 3];
                a.get_position(&mut pos);
                pos[1] = h;
                a.set_position(&pos);
            }
        }
    }

    /// Normalises yaw + π into (0, 2π] by subtracting 2π. Builds the rotation about y as a quaternion, where the matrix element is 2qx² − 2qy·w rather than the usual rotation-matrix form. Applies it to the crane's transform and returns it.
    pub fn set_crane_yaw(&self, yaw: f32) {
        const PI: f32 = 3.1415927;
        const TWO_PI: f32 = 6.2831855;
        let mut a = yaw + PI;
        if a > TWO_PI {
            loop {
                a += -TWO_PI;
                if !(a > TWO_PI) {
                    break;
                }
            }
        }
        let crane = self.crane.borrow().clone().expect("crane null (the original dereferences it)");
        let mut t = identity_transform();
        crane.get_transform(&mut t);
        let half = a * -0.5f32;
        let k_one = 1.0f32;
        let ax = 0.0f32 * k_one;
        let (s, c) = sincosf(half);
        let qx = ax * s;
        let qy = k_one * s;
        let yy2 = qy * qy + qy * qy;
        let xx2 = qx * qx + qx * qx;
        let one_minus_xx2 = 1.0f32 - xx2;
        t.rot.rows[2].z = one_minus_xx2 - yy2;
        t.rot.rows[1].y = one_minus_xx2 - xx2;
        t.rot.rows[0].x = 1.0f32 - yy2 - xx2;
        let cx = c * qx;
        let xy = qx * qy;
        let xy2 = xy + xy;
        let cx2 = cx + cx;
        let cy = qy * c;
        let cy2 = cy + cy;
        let sum_xy = xy2 + cx2;
        t.rot.rows[0].y = sum_xy;
        t.rot.rows[0].z = xx2 - cy2;
        let diff_xy = xy2 - cx2;
        t.rot.rows[1].x = diff_xy;
        t.rot.rows[1].z = sum_xy;
        t.rot.rows[2].x = cy2 + xx2;
        t.rot.rows[2].y = diff_xy;
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
        crane.set_transform(&t);
    }

    /// While moving, the yaw follows the ease curve (3 − 2t)t² from the start angle to the target. Then the crane pauses for 1000 ticks plus a random 0 to 1000, and picks a new target in the opposite half of the range. The move duration is the angle distance times the full-rotation time divided by 2π, rounded using the 12582912.0f rounding trick.
    pub fn animate_crane(&self, dt: u32) {
        let t = self.crane_ticks.get().wrapping_add(dt);
        self.crane_ticks.set(t);
        let dur = self.crane_duration.get();
        if t < dur {
            if self.crane_state.get() != 0 {
                return;
            }
            let x = (i64::from(t).to_f32_lossy()) / (i64::from(dur).to_f32_lossy());
            let x2 = x * x;
            let s = (3.0f32 - (x + x)) * x2;
            let from = self.crane_yaw_from.get();
            let yaw = (self.crane_yaw_to.get() - from) * s + from;
            self.set_crane_yaw(yaw);
            return;
        }
        self.crane_ticks.set(0);
        match self.crane_state.get() {
            0 => {
                self.crane_state.set(1);
                let r = with_s_random(|r| r.random_uint32_uniform(1000));
                self.crane_duration.set(r.wrapping_add(1000));
            }
            1 => self.crane_state.set(2),
            2 => {
                self.crane_state.set(0);
                let a = self.crane_yaw_min.get();
                let b = self.crane_yaw_max.get();
                let mid = (b - a) * 0.5f32 + a;
                let cur = self.crane_yaw_to.get();
                self.crane_yaw_from.set(cur);
                // cmpltss: cur < mid chooses b, otherwise mid (NaN gives mid).
                let hi = if cur < mid { b } else { mid };
                // ucomiss/ja: mid > cur keeps mid, otherwise a (NaN gives a).
                let lo = if mid > cur { mid } else { a };
                let r = with_s_random(|r| r.random_double_range_uniform(f64::from(lo), f64::from(hi))).to_f32_lossy();
                self.crane_yaw_to.set(r);
                let prev = self.crane_yaw_from.get();
                let diff = if r < prev { prev - r } else { r - prev };
                let time = with_statics(|s| s.crane_time_of_full_rotation);
                let x = diff * time / 6.2831855f32 + 12_582_912.0f32;
                self.crane_duration.set(x.to_bits().wrapping_add(0xb4c0_0000));
            }
            _ => {}
        }
    }

    /// Adds the ticks to the animation counter. Per stage, advances the scaffold height (stage 0 rises from the bounds' min y to the top, stage 1 rises one segment, stage 3 falls) or the building percentage (stage 2), by ticks × 0.002. The crane animates in stages 0 to 2.
    pub fn do_animation_tick(&self, dt: u32) {
        let ticks = self.ticks.get().wrapping_add(dt);
        self.ticks.set(ticks);
        let stage = self.stage.get().cast_unsigned();
        if stage > 3 {
            return;
        }
        let x = (i64::from(ticks).to_f32_lossy()) * 0.002f32;
        let min_y = self.bounds.borrow().min.y;
        // minss: `1.0 < v ? 1.0 : v` (NaN dá v).
        let min1 = |v: f32| if 1.0f32 < v { 1.0f32 } else { v };
        match stage {
            0 => {
                let d = i64::from(self.grow_duration.get()).to_f32_lossy();
                let t = if x < d { x / d } else { 1.0f32 };
                let h = (self.base_height.get() - min_y) * t + min_y;
                self.set_scaffold_height(h);
            }
            1 => {
                let seg = with_statics(|s| s.segment_height);
                let base = (i64::from(self.current_segment.get().wrapping_sub(1)).to_f32_lossy()) * seg
                    + self.base_height.get();
                let t = min1(x / (i64::from(self.segment_duration.get()).to_f32_lossy()));
                self.set_scaffold_height(t * seg + base);
            }
            2 => {
                let step = 1.0f32 / (i64::from(self.segment_count.get()).to_f32_lossy());
                let t = min1(x / (i64::from(self.build_duration.get()).to_f32_lossy()));
                let done = i64::from(self.current_segment.get().wrapping_sub(1)).to_f32_lossy() * step;
                self.set_building_completion(&Percentage(t * step + done));
                if self.crane.borrow().is_some() {
                    self.animate_crane(dt);
                }
                return;
            }
            _ => {
                let t = min1(x / (i64::from(self.removal_duration.get()).to_f32_lossy()));
                let span = (self.base_height.get() - min_y) + self.scaffold_total_height.get();
                self.set_scaffold_height((1.0f32 - t) * span + min_y);
                return;
            }
        }
        if self.crane.borrow().is_some() {
            self.animate_crane(dt);
        }
    }
}

// Provides sincosf, returning (sin, cos) as the x86_64 libm does.
use framework::x86_libm::sincosf;

// ---------------------------------------------------------------------------------------------
// R-O1-02b: CreateCrane, AddToRenderer, DoMessage, DivideLot, RemoveRectangle, AttemptAdd*Crane,
// CreateAndPlaceProp, AddGroundProps, CreateAutomata (RebuildModel ficou pendente).
// ---------------------------------------------------------------------------------------------

/// The daily simulation tick message, which drives the daily simulation.
pub const MSG_DAILY_SIM: u32 = <msg::Daily as MessageId>::ID;
/// `DoMessage`: the void messages with different words mark the stored flag.
pub const MSG_VOID_WORDS: u32 = <msg::ViewChanged as MessageId>::ID;
/// `DoMessage`: o filtro da vista (`GetVoid2`, `**` e slot 3 com o ocupante) mudou.
pub const MSG_VIEW_FILTER: u32 = <msg::ViewFilterChanged as MessageId>::ID;
/// `DoMessage`: rebuild the model after a Read.
pub const MSG_REBUILD: u32 = <msg::CityPostInit as MessageId>::ID;
/// `DoMessage`: the animation tick of `SL::ATM()` (`GetData2` in ms).
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// Lookup table of prop orientations used when creating and placing props.
pub const PROP_ORIENTATION_TABLE: [u32; 4] = [0, 2, 1, 3];
/// Key of the crew's automaton (`CreateAutomata`: `0x49a593e729a5d1ec`, instance = parameter).
pub const CREW_AUTOMATON_TYPE: u32 = 0x29a5_d1ec;
pub const CREW_AUTOMATON_GROUP: u32 = 0x49a5_93e7;
/// A propriedade de guindaste do prédio (`AttemptAddCrane`, -1434233457): 1 fora, 2 dentro, 3 os dois.
pub const CRANE_PLACEMENT_PROPERTY: u32 = 0xaa83_558f;

const PI_F: f32 = 3.141_592_7;
/// Angle pair: 2π, π.
const ANGLE_T: [f32; 2] = [6.283_185_5, PI_F];
/// Angle pair: 3π/2, π/2.
const ANGLE_T2: [f32; 2] = [4.712_389, 1.570_796_4];
/// Angle pair: 5π/2, 3π/2.
const ANGLE_T3: [f32; 2] = [7.853_982, 4.712_389];
/// Angle pair: π, 2π.
const ANGLE_T4: [f32; 2] = [PI_F, 6.283_185_5];

type CoViewFilterSeam = Rc<dyn Fn(&Rc<dyn OccupantInterface>) -> Option<bool>>;
type CoMessageFilterSeam = Rc<dyn Fn(&dyn Message2, &Rc<dyn OccupantInterface>) -> bool>;
type CoVoidWordsSeam = Rc<dyn Fn(&dyn Message2) -> (u32, u32)>;

thread_local! {
    static CO_VIEW_FILTER: RefCell<Option<CoViewFilterSeam>> = const { RefCell::new(None) };
    static CO_MESSAGE_FILTER: RefCell<Option<CoMessageFilterSeam>> = const { RefCell::new(None) };
    static CO_VOID_WORDS: RefCell<Option<CoVoidWordsSeam>> = const { RefCell::new(None) };
    /// Half-width and corner offsets of the crane base, cached in a static on first use from the crane post width.
    static CRANE_CORNERS: Cell<Option<[[f32; 2]; 4]>> = const { Cell::new(None) };
}

/// Reads the current view filter info from the 3D view, then checks the filter with the occupant
/// (the 3D view has no slot in `av_iface::sl`, and the filter info type is from av_ui): `None` when
/// the view has no filter.
pub fn set_view_filter_seam(f: Option<CoViewFilterSeam>) {
    CO_VIEW_FILTER.with(|c| *c.borrow_mut() = f);
}

/// O filtro que a mensagem 0x6cdb65b traz em `GetVoid2` (slot 15, `**` e slot 3 com o ocupante).
pub fn set_message_filter_seam(f: Option<CoMessageFilterSeam>) {
    CO_MESSAGE_FILTER.with(|c| *c.borrow_mut() = f);
}

/// As palavras de `GetVoid1` e `GetVoid2` da mensagem 0xa6b79602.
pub fn set_void_words_seam(f: Option<CoVoidWordsSeam>) {
    CO_VOID_WORDS.with(|c| *c.borrow_mut() = f);
}

/// Looks up the resource for `key` through `sl::get_resource` with type id 0x9ad0e7e3 (the
/// resource manager is not tested), then gets model instance 0 from the resource model and
/// releases the resource: `None` if the lookup failed, `Some(None)` with the model null.
// `None` is a failed `GetResource`, `Some(None)` a resource with a null model: both answers matter.
#[allow(clippy::option_option)]
fn crane_model(key: &PersistResourceKey) -> Option<Option<Rc<dyn ModelInstanceInterface>>> {
    let res = sl::get_resource::<dyn av_iface::ResModelInterface>(key)?;
    let mut m = None;
    res.get_model_instance(0, &mut m);
    Some(m)
}

/// The occupant check of the view filter info (`is_occupant_included`): the type is `dyn Any` in
/// av_iface and the filter info type (av_ui) has no port; whoever wires a filter keeps an
/// `Rc<dyn OccupantFilterInterface>` inside the `Rc<dyn Any>` (the convention of
/// `avenue/model_maker.rs`).
fn view_filter_includes(info: &Rc<av_iface::ViewFilterInformation>, occ: &Rc<dyn OccupantInterface>) -> bool {
    info.is_occupant_included(Some(occ))
}

/// Asks the 3D view for its current filter. If a filter is set, asks it whether it accepts the occupant, then releases the reference. Returns None when the view has no filter.
fn current_view_filter_includes(occ: &Rc<dyn OccupantInterface>) -> Option<bool> {
    if let Some(f) = CO_VIEW_FILTER.with(|c| c.borrow().clone()) {
        return f(occ);
    }
    let v = ctx().view3d();
    let info = v.get_current_view_filter_info();
    info.map(|i| view_filter_includes(&i, occ))
}

/// The message's second void slot holds the address of the new filter pointer. The filter is dereferenced and asked whether it accepts the occupant, with no null check.
fn message_filter_includes(msg: &dyn Message2, occ: &Rc<dyn OccupantInterface>) -> bool {
    if let Some(f) = CO_MESSAGE_FILTER.with(|c| c.borrow().clone()) {
        return f(msg, occ);
    }
    let p = msg.get_data(2).wrap::<usize>() as *const Option<Rc<av_iface::ViewFilterInformation>>;
    assert!(!p.is_null(), "GetVoid2 null at 0x6cdb65b (the original dereferences it)");
    // SAFETY: the sender (SetCurrentViewFilterInfo) keeps the address of a live Option during the
    // MessageSend, as the original does.
    let info = unsafe { (*p).clone() }.expect("filter null at 0x6cdb65b (the original dereferences it)");
    view_filter_includes(&info, occ)
}

/// Returns the u32 at offset 4 of each block pointed to by the message's void1 and void2 slots, without null checks.
fn message_void_words(msg: &dyn Message2) -> (u32, u32) {
    if let Some(f) = CO_VOID_WORDS.with(|c| c.borrow().clone()) {
        return f(msg);
    }
    let word4 = |v: u64| {
        let p = v.wrap::<usize>() as *const u8;
        assert!(!p.is_null(), "GetVoid null at 0xa6b79602 (the original dereferences it)");
        // SAFETY: the sender keeps the address of a live block of at least 8 bytes, as the original does, so +4 stays
        // inside it; the read is unaligned.
        unsafe { std::ptr::read_unaligned(p.add(4).cast::<u32>()) }
    };
    (word4(msg.get_data(1)), word4(msg.get_data(2)))
}

/// Reads the property as a u8 from the holder. A missing holder is not guarded against.
fn property_u8(holder: Option<&Rc<dyn av_iface::PropertyHolderInterface>>, id: u32) -> Option<u8> {
    let holder = holder.expect("cSCPropertyHelp::GetPropertyValue(null holder): the original calls GetProperty on it");
    let mut out = 0u8;
    crate::property::PropertyHelp::get_property_value_uint8(&**holder, id, &mut out).then_some(out)
}

fn crane_corners() -> [[f32; 2]; 4] {
    CRANE_CORNERS.with(|c| {
        if let Some(v) = c.get() {
            return v;
        }
        let h = with_statics(|s| s.crane_post_width) * 0.5f32;
        let n = -h;
        let v = [[n, n], [h, n], [h, h], [n, h]];
        c.set(Some(v));
        v
    })
}

/// One step of the inline Next of `LinearRandomIterator` (the same as RepositionSparks): `Some(i)` or
/// `None` with the iterator exhausted (state 2).
fn lri_step(it: &mut LinearRandomIterator) -> Option<u32> {
    if it.mode == 0 {
        let i = it.position.cast_signed();
        if i >= it.vector_8.len().trunc::<i32>() {
            it.state = 2;
            return None;
        }
        it.position = it.position.wrapping_add(1);
        Some(it.vector_8[i.wrap::<usize>()])
    } else {
        let i = it.position.cast_signed();
        if i >= it.count.cast_signed() {
            it.state = 2;
            return None;
        }
        let v = (it.step.wrapping_add(it.start)) % (it.count.cast_signed());
        it.start = v;
        it.position = it.position.wrapping_add(1);
        Some(v.cast_unsigned())
    }
}

fn bbox(x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32) -> BoundingBox {
    BoundingBox { min: Vector3 { x: x0, y: y0, z: z0 }, max: Vector3 { x: x1, y: y1, z: z1 } }
}

/// `maxss a, b` com o 1º operando no destino: `a > b ? a : b` (NaN dá b).
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// `minss a, b`: `a < b ? a : b` (NaN dá b).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

// Arcsine comes from the x86_64 libm asinf.
use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86_libm::asinf;

fn sl_renderer() -> Rc<dyn av_iface::Render3DInterface> {
    ctx().renderer()
}

/// Corner indices for each of the four faces, four per face.
const K_VERTEX_TO_CORNER: [[usize; 4]; 4] = [[0, 0, 1, 1], [2, 2, 3, 3], [3, 3, 1, 1], [0, 0, 2, 2]];
/// Corner mapping for the girder vertices.
const K_GIRDER_VERTEX_TO_CORNER: [usize; 4] = [2, 0, 1, 3];

/// The last byte of the 16-byte vertex (color alpha) is set to 0xff; the other three stay.
fn set_alpha_ff(v: &mut [f32], i: usize) {
    let mut b = v[i].to_bits().to_le_bytes();
    b[3] = 0xff;
    v[i] = f32::from_bits(u32::from_le_bytes(b));
}

/// Rounds t to the nearest integer via the 12582912.0f trick, giving r. If t is exactly r + 1 (ordered compare), it stays r + 1. The result is then increased by 1, and 0 becomes 1.
fn segment_count(t: f32) -> u32 {
    let bits = ((-0.5f32 + t) + 12_582_912.0f32).to_bits();
    let r = bits.wrapping_sub(0x4b40_0000);
    let mut e = bits.wrapping_add(0xb4c0_0001);
    if t != (e.cast_signed()).to_f32_lossy() {
        e = r;
    }
    e = e.wrapping_add(1);
    if e != 0 { e } else { 1 }
}

impl ConstructionOccupant {
    /// Rebuilds the scaffold model. Allocates the vertex arrays that are missing: posts (80, zeroed), planks (320), top beams (80) and beam posts (1280). Reads the building's bounding box and lowers min y to the lowest terrain altitude at the four corners. Builds posts, planks and beams from the corners opened by the scaffold gap. Sets the base height to min y + 0.1 (computed in double), the segment counts, a built flag to 1, the scaffold, and the model bounding box expanded by the post width.
    /// Buffers are allocated zeroed, so fields never written (u/v of top beams, rgb of beam posts) stay 0 until the rotation change is applied.
    pub fn rebuild_model(&self) {
        let (mn, mx) = self.building_bounds();
        let t = ctx().terrain();
        self.rebuild_model_from(mn, mx, &mut |x, z| t.get_altitude(x, z));
    }

    /// Samples the terrain altitude at (x, z) through the callback, at the four corners in order.
    pub fn rebuild_model_from(&self, bb_min: [f32; 3], bb_max: [f32; 3], alt: &mut dyn FnMut(f32, f32) -> f32) {
        {
            let mut v = self.verts.borrow_mut();
            for p in v.iter_mut().take(4) {
                if p.is_none() {
                    *p = Some(vec![0.0; 20]);
                }
            }
            if v[4].is_none() {
                v[4] = Some(vec![0.0; 80]);
            }
            if v[5].is_none() {
                v[5] = Some(vec![0.0; 20]);
            }
        }
        if self.girder_verts.borrow().is_none() {
            *self.girder_verts.borrow_mut() = Some(vec![0.0; 320]);
        }
        let (mut mn, mut mx) = (bb_min, bb_max);
        // min(y, alt) by `ucomiss alt, y; cmova`: only swaps with y > alt (NaN keeps y).
        let mut lowest = mn[1];
        for (x, z) in [(mn[0], mn[2]), (mx[0], mn[2]), (mn[0], mx[2]), (mx[0], mx[2])] {
            let a = alt(x, z);
            if lowest > a {
                lowest = a;
            }
        }
        let base = (f64::from(mn[1]) + 0.1).to_f32_lossy();
        self.base_height.set(base);
        mn[1] = lowest;
        let s = with_statics(|s| {
            if s.inset_value.is_none() {
                let w = s.plank_width;
                s.inset_value = Some([w, -w, w, w, -w, w, -w, -w]);
            }
            s.clone()
        });
        let inset = s.inset_value.expect("kInsetValue");
        let gap = s.scaffold_gap;
        mn[0] -= gap;
        mn[2] -= gap;
        mx[0] += gap;
        mx[2] += gap;
        let seg = s.segment_height;
        let t = (mx[1] - base) / seg;
        let n = segment_count(t);
        self.segment_count.set(n);
        self.scaffold_total_height.set(n.to_f32_lossy() * seg);
        let (ymin, ymax) = (mn[1], mx[1]);
        // l136: os 4 cantos.
        let c = [[mn[0], ymin, mn[2]], [mx[0], ymin, mn[2]], [mn[0], ymin, mx[2]], [mx[0], ymin, mx[2]]];
        {
            let mut v = self.verts.borrow_mut();
            for (p, row) in K_VERTEX_TO_CORNER.iter().enumerate() {
                let b = v[p].as_mut().expect("postes");
                for (i, &k) in row.iter().enumerate() {
                    b[i * 5] = c[k][0];
                    b[i * 5 + 2] = c[k][2];
                    b[i * 5 + 1] = if i == 0 || i == 3 { ymin } else { ymax };
                }
            }
            let pw = s.plank_width;
            let ts = s.plank_texture_scale;
            let planks = v[4].as_mut().expect("tábuas");
            for k in 0..4usize {
                let q: [[f32; 3]; 4] = match k {
                    0 => [
                        [c[0][0], ymax, c[0][2] + pw],
                        [c[0][0], ymax, c[0][2]],
                        [c[1][0], ymax, c[1][2]],
                        [c[1][0], ymax, pw + c[1][2]],
                    ],
                    1 => [
                        [c[3][0] - pw, ymax, c[3][2] - pw],
                        [c[1][0] - pw, ymax, pw + c[1][2]],
                        [c[1][0], ymax, pw + c[1][2]],
                        [c[3][0], ymax, c[3][2] - pw],
                    ],
                    2 => [
                        [c[2][0], ymax, c[2][2]],
                        [c[2][0], ymax, c[2][2] - pw],
                        [c[3][0], ymax, c[3][2] - pw],
                        [c[3][0], ymax, c[3][2]],
                    ],
                    _ => [
                        [c[2][0], ymax, c[2][2] - pw],
                        [c[0][0], ymax, c[0][2] + pw],
                        [c[0][0] + pw, ymax, c[0][2] + pw],
                        [c[2][0] + pw, ymax, c[2][2] - pw],
                    ],
                };
                for (j, p) in q.iter().enumerate() {
                    let o = k * 20 + j * 5;
                    planks[o] = p[0];
                    planks[o + 1] = p[1];
                    planks[o + 2] = p[2];
                    planks[o + 3] = p[0] * ts;
                    planks[o + 4] = p[2] * ts;
                }
            }
            let top = v[5].as_mut().expect("vigas de cima");
            for (i, &k) in K_GIRDER_VERTEX_TO_CORNER.iter().enumerate() {
                top[i * 5] = c[k][0] + inset[2 * i];
                top[i * 5 + 1] = ymax;
                top[i * 5 + 2] = c[k][2] + inset[2 * i + 1];
            }
        }
        let post_w = s.post_width;
        let h = -0.5f32 * post_w;
        let ytop = post_w + ymax;
        {
            let mut g = self.girder_verts.borrow_mut();
            let g = g.as_mut().expect("girders");
            for (post, cp) in c.iter().enumerate() {
                let x1 = cp[0] + h;
                let z1 = cp[2] + h;
                let q = [
                    [x1, ymin, z1],
                    [post_w + x1, ymin, z1],
                    [x1, ymin, z1 + post_w],
                    [post_w + x1, ymin, z1 + post_w],
                ];
                for (face, row) in K_VERTEX_TO_CORNER.iter().enumerate() {
                    for (k, &idx) in row.iter().enumerate() {
                        let o = (post * 0x140 + face * 64 + k * 16) / 4;
                        g[o] = q[idx][0];
                        g[o + 2] = q[idx][2];
                        g[o + 1] = if k == 0 || k == 3 { ymin } else { ytop };
                        set_alpha_ff(g, o + 3);
                    }
                }
                for (k, &idx) in K_GIRDER_VERTEX_TO_CORNER.iter().enumerate() {
                    let o = (post * 0x140 + 0x100 + k * 16) / 4;
                    g[o] = q[idx][0];
                    g[o + 2] = q[idx][2];
                    g[o + 1] = ytop;
                    set_alpha_ff(g, o + 3);
                }
            }
        }
        self.rotation_change_pending.set(1);
        {
            let mut sb = self.scaffold_box.borrow_mut();
            sb.max = Vector3 { x: mx[0], y: mx[1], z: mx[2] };
            sb.min = Vector3 { x: mn[0], y: mn[1], z: mn[2] };
        }
        let mut b = self.bounds.borrow_mut();
        b.min = Vector3 { x: mn[0] - post_w, y: mn[1], z: mn[2] - post_w };
        b.max = Vector3 { x: mx[0] + post_w, y: mx[1], z: mx[2] + post_w };
    }

    /// The building's bounding box (as an occupant): (min, max).
    fn building_bounds(&self) -> ([f32; 3], [f32; 3]) {
        let b = self.building.borrow().clone().expect("building null (the original dereferences it)");
        let (mut mn, mut mx) = ([0.0f32; 3], [0.0f32; 3]);
        b.as_occupant().get_bounding_box(&mut mn, &mut mx);
        (mn, mx)
    }

    /// Creates the crane. Loads the crane model for the kind through the render manager without adding a reference, sets its transform to the translation (x, 0, z) and a turn about y by the middle of the range, and makes the occupant its owner. Adds 16 vertices for the four faces of the crane's base, from the bounds' min y to +0.1, with color 0xff808080.
    pub fn create_crane(&self, x: f32, z: f32, kind: i32) {
        let key = PersistResourceKey {
            type_id: CRANE_MODEL_TYPE,
            group_id: CRANE_MODEL_GROUP,
            instance_id: CRANE_MODEL_ID[kind.wrap::<usize>()],
        };
        if let Some(Some(m)) = crane_model(&key) {
            *self.crane.borrow_mut() = Some(m.clone());
            let mut t = identity_transform();
            m.get_transform(&mut t);
            *self.crane_pos.borrow_mut() = Vector3 { x, y: 0.0, z };
            t.trans_scale[0] = x;
            t.trans_scale[1] = 0.0;
            t.trans_scale[2] = z;
            let a = self.crane_yaw_min.get();
            let (s, c) = sincosf(-0.5f32 * a + self.crane_yaw_max.get() + a);
            for r in &mut t.rot.rows {
                let (rx, rz) = (r.x, r.z);
                r.x = c * rx - s * rz;
                r.z = rz * c + rx * s;
            }
            t.flags |= 5;
            t.generation = t.generation.wrapping_add(2);
            m.set_transform(&t);
            let owner = av_iface::occupant_handle(self.rc());
            m.set_owner(Some(&owner));
        }
        let corners = crane_corners();
        let y0 = self.bounds.borrow().min.y;
        let y1 = (f64::from(y0) + 0.1).to_f32_lossy();
        // new[256]: the color of the 1st and 3rd vertex of each face is garbage copied to the 2nd
        // and 4th before the color loop; the port starts from zero and the loop rewrites all of them.
        let mut v = vec![0.0f32; 64];
        for i in 1..5usize {
            let b = (i - 1) * 16;
            let (c0, c1) = (corners[i - 1], corners[i & 3]);
            v[b] = c0[0] + x;
            v[b + 1] = y0;
            v[b + 2] = c0[1] + z;
            v[b + 4] = v[b];
            v[b + 6] = v[b + 2];
            v[b + 7] = v[b + 3];
            v[b + 5] = y1;
            v[b + 8] = c1[0] + x;
            v[b + 9] = y1;
            v[b + 10] = c1[1] + z;
            v[b + 12] = v[b + 8];
            v[b + 14] = v[b + 10];
            v[b + 15] = v[b + 11];
            v[b + 13] = y0;
        }
        for k in 0..16 {
            v[k * 4 + 3] = f32::from_bits(0xff80_8080);
        }
        *self.crane_verts.borrow_mut() = Some(v);
    }

    /// If the view's filter rejects the occupant, clears the render flag and removes the model if it was inserted. Otherwise sets the flag and inserts the model if not already inserted.
    pub fn add_to_renderer(&self) {
        let me: Rc<dyn OccupantInterface> = self.rc();
        let shown = current_view_filter_includes(&me).unwrap_or(true);
        let r = sl_renderer();
        let model = self.as_model_instance();
        if !shown {
            OccupantInterface::clear_flag(self, 2);
            if r.is_model_inserted(model.as_ref()) {
                r.remove_model(model.as_ref());
            }
            return;
        }
        OccupantInterface::set_flag(self, 2);
        if !r.is_model_inserted(model.as_ref()) {
            r.insert_model(model.as_ref());
        }
    }

    /// Handles the incoming message and always returns true.
    pub fn do_message_impl(&self, msg: &dyn Message2) -> bool {
        msg::match_msg!(msg {
            msg::Daily(_) => self.do_daily_sim(),
            msg::ViewChanged(_) => {
                let (a, b) = message_void_words(msg);
                if a != b {
                    self.rotation_change_pending.set(1);
                }
            }
            msg::ViewFilterChanged(_) => {
                let me: Rc<dyn OccupantInterface> = self.rc();
                let shown = message_filter_includes(msg, &me);
                let inserted = OccupantInterface::is_flag_set(self, 2);
                if shown {
                    if !inserted {
                        OccupantInterface::set_flag(self, 2);
                        sl_renderer().insert_model(self.as_model_instance().as_ref());
                    }
                } else if inserted {
                    OccupantInterface::clear_flag(self, 2);
                    sl_renderer().remove_model(self.as_model_instance().as_ref());
                }
            }
            msg::CityPostInit(_) => {
                if self.loaded_from_save.get() == 0 {
                    return true;
                }
                if self.building.borrow().is_none() {
                    self.loaded_from_save.set(0);
                    return true;
                }
                self.rebuild_model();
                if self.has_crane.get() != 0 {
                    let p = *self.crane_pos.borrow();
                    self.create_crane(p.x, p.z, i32::from(self.crane_kind.get()));
                }
                self.add_to_renderer();
                if self.stage.get() == 2 {
                    self.stage.set(1);
                    self.do_animation_tick(0);
                    self.stage.set(2);
                } else {
                    self.do_animation_tick(0);
                }
                self.loaded_from_save.set(0);
            }
            msg::AnimationTick(_) => self.do_animation_tick((msg.get_data(2) / 1000).trunc::<u32>()),
            _ => {}
        });
        true
    }

    /// Splits the lot around the building, leaving the scaffold gap, into 8 rectangles. Indices 0 to 3 are the sides (smaller z, larger x, larger z, smaller x), and 4 to 7 are the corners.
    pub fn divide_lot(&self, out: &mut [BoundingBox; 8]) {
        let lot = self.lot.borrow().clone().expect("lot null (the original dereferences it)");
        let mut r = av_iface::GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let city = ctx().city();
        let (mut x0, mut z0, mut x1, mut z1) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        city.cell_corner_to_position(r.x1, r.y1, &mut x0, &mut z0);
        city.cell_corner_to_position(r.x2.wrapping_add(1), r.y2.wrapping_add(1), &mut x1, &mut z1);
        let (mn, mx) = self.building_bounds();
        let g = with_statics(|s| s.scaffold_gap);
        let a = maxss(x0, mn[0] - g);
        let b = minss(x1, mx[0] + g);
        let c = maxss(z0, mn[2] - g);
        let d = minss(z1, g + mx[2]);
        out[0] = bbox(a, 0.0, z0, b, 1.0, c);
        out[1] = bbox(b, 0.0, c, x1, 1.0, d);
        out[2] = bbox(a, 0.0, d, b, 1.0, z1);
        out[3] = bbox(x0, 0.0, c, a, 1.0, d);
        out[4] = bbox(x0, 0.0, z0, a, 1.0, c);
        out[5] = bbox(b, 0.0, z0, x1, 1.0, c);
        out[6] = bbox(b, 0.0, d, x1, 1.0, z1);
        out[7] = bbox(x0, 0.0, d, a, 1.0, z1);
    }

    /// Among the four pieces of a left around b (below z, above x, above z, below x), keeps the largest-area one (positive area; the first wins ties) in a. If none has positive area, a.max is set to a.min.
    pub fn remove_rectangle(a: &mut BoundingBox, b: &BoundingBox) {
        let mut parts = [*a; 4];
        parts[0].max.z = b.min.z;
        parts[1].min.x = b.max.x;
        parts[2].min.z = b.max.z;
        parts[3].max.x = b.min.x;
        let mut best = 0.0f32;
        let mut idx: i32 = -1;
        for (k, p) in parts.iter().enumerate() {
            let area = (p.max.z - p.min.z) * (p.max.x - p.min.x);
            if area > best {
                best = area;
                idx = k.trunc::<i32>();
            }
        }
        if idx >= 0 {
            *a = parts[idx.wrap::<usize>()];
        } else {
            a.max = a.min;
        }
    }

    /// Places the first crane type (0 to 2) that has a free side. The front arm must not pass the opposite side, and the leftover space on the side must fit the back arm, the post and a margin. One of the usable sides is chosen at random, and the crane is placed in its middle. The turn range is limited with `asin` when the arm would pass the edges. The crane is created and its square is removed from the side. Returns the chosen side, or -1 if none fits.
    pub fn attempt_add_outer_crane(&self, a: &mut [BoundingBox; 8]) -> i32 {
        let (pw, gap, len, front, back) = with_statics(|s| {
            (
                s.crane_post_width,
                s.crane_post_to_building_gap,
                s.crane_length,
                s.crane_front_arm_length,
                s.crane_back_arm_length,
            )
        });
        let c = a[0].max.z;
        let b = a[1].min.x;
        let w = b - a[3].max.x;
        let dd = a[2].min.z;
        let d = dd - c;
        let a_w = a[3].max.x + w;
        let c_d = c + d;
        let mut flags = [1u8; 4];
        let mut count: u32 = 4;
        let mut found = false;
        let mut reach = 0.0f32;
        let mut i = 0usize;
        loop {
            'body: {
                if len[i] == 0.0 {
                    break 'body;
                }
                flags = [1; 4];
                let f = front[i];
                count = 4;
                if 12.0f32 > d && f * 0.8f32 > w {
                    break 'body;
                }
                let sh = {
                    let s = self.scaffold_box.borrow();
                    s.max.y - s.min.y
                };
                if 12.0f32 > sh {
                    break 'body;
                }
                if f > (a[1].max.x + w) - b {
                    flags[3] = 0;
                    count = 3;
                }
                if f > a_w - a[3].min.x {
                    flags[1] = 0;
                    count -= 1;
                }
                if f > c_d - a[0].min.z {
                    flags[2] = 0;
                    count -= 1;
                }
                if f > (a[2].max.z + d) - dd {
                    flags[0] = 0;
                    count -= 1;
                    if count == 0 {
                        break 'body;
                    }
                }
                reach = back[i] + pw + gap;
                for k in 0..4 {
                    if flags[k] == 0 {
                        continue;
                    }
                    let ext = if k % 2 == 0 { a[k].max.z - a[k].min.z } else { a[k].max.x - a[k].min.x };
                    if !(ext > reach) {
                        flags[k] = 0;
                        count -= 1;
                    }
                }
                if count != 0 {
                    found = true;
                }
            }
            if i > 1 || found {
                break;
            }
            i += 1;
        }
        if !found {
            return -1;
        }
        let mut n = with_s_random(|g| g.random_uint32_uniform(count));
        // n+1 steps, each to the next free side from -1. The original reads flags[4] (outside the array)
        // if a step starts from side 3, which does not happen with n < count.
        let mut side: i64 = -1;
        loop {
            let mut s = side + 1;
            if flags.get(s.wrap::<usize>()).copied().unwrap_or(0) == 0 {
                loop {
                    s = (s + 1) & 3;
                    if flags[s.wrap::<usize>()] != 0 {
                        break;
                    }
                }
            }
            side = s;
            if n == 0 {
                break;
            }
            n -= 1;
        }
        if side > 3 {
            return -1;
        }
        let k = side.wrap::<usize>();
        let bx = a[k];
        let off = pw * 0.5f32 + gap;
        let (x, z, dx, dz) = match k {
            0 => ((bx.max.x - bx.min.x) * 0.5f32 + bx.min.x, bx.max.z - off, 0.0f32, 1.0f32),
            1 => (bx.min.x + off, (bx.max.z - bx.min.z) * 0.5f32 + bx.min.z, -1.0, 0.0),
            2 => ((bx.max.x - bx.min.x) * 0.5f32 + bx.min.x, bx.min.z + off, 0.0, -1.0),
            _ => (bx.max.x - off, (bx.max.z - bx.min.z) * 0.5f32 + bx.min.z, 1.0, 0.0),
        };
        let f = front[i];
        let (lo, hi);
        if dx == 0.0 {
            let m = minss(a[6].max.x - x, x - a[4].min.x);
            let j = usize::from(0.0f32 > dz);
            if f > m {
                let s = asinf(m / f);
                lo = ANGLE_T2[j] - s;
                hi = ANGLE_T2[j] + s;
            } else {
                lo = if j == 1 { 0.0 } else { PI_F };
                hi = ANGLE_T[j];
            }
        } else {
            let m = minss(a[6].max.z - z, z - a[4].min.z);
            let j = usize::from(0.0f32 > dx);
            if f > m {
                let s = asinf(m / f);
                lo = ANGLE_T[j] - s;
                hi = ANGLE_T[j] + s;
            } else {
                lo = ANGLE_T2[j];
                hi = ANGLE_T3[j];
            }
        }
        self.crane_yaw_min.set(lo);
        self.crane_yaw_max.set(hi);
        self.crane_kind.set(i.trunc::<u8>());
        self.create_crane(x, z, i.trunc::<i32>());
        let r = reach;
        let mut rect = bbox(x - r, 0.0, z - r, r + x, 1.0, r + z);
        let bx = a[k];
        if (x - r) > (r + x) || bx.min.x > bx.max.x {
            rect = bbox(1.0, 1.0, 1.0, 0.0, 0.0, 0.0);
        } else {
            if bx.min.x > rect.min.x {
                rect.min.x = bx.min.x;
            }
            if bx.min.y > 0.0 {
                rect.min.y = bx.min.y;
            }
            if bx.min.z > rect.min.z {
                rect.min.z = bx.min.z;
            }
            if rect.max.x > bx.max.x {
                rect.max.x = bx.max.x;
            }
            if 1.0f32 > bx.max.y {
                rect.max.y = bx.max.y;
            }
            if rect.max.z > bx.max.z {
                rect.max.z = bx.max.z;
            }
        }
        Self::remove_rectangle(&mut a[k], &rect);
        side.trunc::<i32>()
    }

    /// Places the crane inside the building, along the longer axis. A random bit picks the direction. The first crane type whose whole arm fits is used. When the front arm passes half the width, the turn range is limited with `asin`.
    pub fn attempt_add_inner_crane(&self) -> bool {
        let (mn, mx) = self.building_bounds();
        let w = mx[0] - mn[0];
        let d = mx[2] - mn[2];
        let hi_half = i32::from(with_s_random(framework::random::Random::random_uint32_uniform_raw) > 0x7fff_fffe);
        let m = if d <= w { w } else { d };
        let side = if w >= d { 2 * hi_half } else { 2 * hi_half + 1 };
        let (len, front, back) = with_statics(|s| (s.crane_length, s.crane_front_arm_length, s.crane_back_arm_length));
        let Some(i) = (0..3).find(|&i| len[i] > 0.0 && m > front[i] + back[i]) else {
            return false;
        };
        let (f, bk) = (front[i], back[i]);
        let (x, z, lo, hi);
        if w >= d {
            let cx = (mx[0] - mn[0]) * 0.5f32 + mn[0];
            let mut off = f32::midpoint(f, bk) - bk;
            if side == 0 {
                off = -off;
            }
            x = cx + off;
            let half = (mx[2] - mn[2]) * 0.5f32;
            z = mn[2] + half;
            if f > half {
                let s = asinf(half / f);
                let t = ANGLE_T4[usize::from(side == 0)];
                lo = t - s;
                hi = t + s;
            } else {
                let j = usize::from(side == 2);
                lo = ANGLE_T2[j];
                hi = ANGLE_T3[j];
            }
        } else {
            let cz = (mx[2] - mn[2]) * 0.5f32 + mn[2];
            let mut off = f32::midpoint(f, bk) - bk;
            if side == 3 {
                off = -off;
            }
            z = cz + off;
            let half = (mx[0] - mn[0]) * 0.5f32;
            x = mn[0] + half;
            if f > half {
                let s = asinf(half / f);
                let t = ANGLE_T2[usize::from(side == 1)];
                lo = t - s;
                hi = t + s;
            } else {
                lo = if side == 1 { 0.0 } else { PI_F };
                hi = ANGLE_T[usize::from(side == 1)];
            }
        }
        self.crane_yaw_min.set(lo);
        self.crane_yaw_max.set(hi);
        self.crane_kind.set(i.trunc::<u8>());
        self.create_crane(x, z, i.trunc::<i32>());
        true
    }

    /// Chooses the crane placement from the building's property `0xaa83558f`: 1 means outside, 3 means outside or inside, and 2 means inside. The inside case returns -1 here, since inner cranes are placed by `attempt_add_inner_crane`.
    pub fn attempt_add_crane(&self, boxes: &mut [BoundingBox; 8]) -> i32 {
        let b = self.building.borrow().clone().expect("building null (the original dereferences it)");
        let holder = b.as_occupant().as_property_holder();
        let v = property_u8(holder.as_ref(), CRANE_PLACEMENT_PROPERTY).unwrap_or(0);
        match v {
            1 => return self.attempt_add_outer_crane(boxes),
            3 => {
                let r = self.attempt_add_outer_crane(boxes);
                if r != -1 {
                    return r;
                }
            }
            2 => {}
            _ => return -1,
        }
        self.attempt_add_inner_crane();
        -1
    }

    /// Creates the prop from list entry `i` with a random orientation (2 or 4 options) and a random position inside `b`. Its height is the lot's foundation height or the terrain's maximum over the four corners. The prop is added to the lot, and its rectangle is removed from `b`.
    pub fn create_and_place_prop(
        &self,
        b: &mut BoundingBox,
        index: u32,
        out: &mut Option<Rc<dyn PropOccupantInterface>>,
        is_flag_set: bool,
    ) -> bool {
        let e = with_statics(|s| s.prop_list[index as usize]);
        let pm = ctx().prop_manager();
        if !pm.create_prop(e.id, out) {
            return false;
        }
        let (e4, e8) = (f32::from_bits(e.width), f32::from_bits(e.depth));
        let w = b.max.x - b.min.x;
        let d = b.max.z - b.min.z;
        let n = if w > e8 && d > e4 { 4 } else { 2 };
        let orient = PROP_ORIENTATION_TABLE[with_s_random(|g| g.random_uint32_uniform(n)) as usize];
        let (sx, sz) = if orient | 2 == 2 { (e4, e8) } else { (e8, e4) };
        let hx = sx * 0.5f32;
        let hz = 0.5f32 * sz;
        let rx = with_s_random(|g| g.random_double_range_uniform(0.0, f64::from(w - sx)));
        let px = ((rx + f64::from(b.min.x)) + f64::from(hx)).to_f32_lossy();
        let rz = with_s_random(|g| g.random_double_range_uniform(0.0, f64::from(d - sz)));
        let pz = ((rz + f64::from(b.min.z)) + f64::from(hz)).to_f32_lossy();
        let mut pos = [px, 0.0f32, pz];
        let dev = ctx()
            .building_development_sim()
            .get_lot_developer()
            .expect("lot developer null (the original dereferences it)");
        let lot = self.lot.borrow().clone();
        if let Some(fnd) = dev.get_lot_foundation(lot.as_ref()) {
            let mut p = [0.0f32; 3];
            fnd.as_occupant().expect("foundation without occupant (the original dereferences it)").get_position(&mut p);
            pos[1] = p[1];
        } else {
            let (x_hi, x_lo, z_hi, z_lo) = (hx + px, px - hx, hz + pz, pz - hz);
            let t = ctx().terrain();
            let mut best = t.get_altitude(x_lo, z_lo);
            pos[1] = best;
            let y = t.get_altitude(x_hi, z_lo);
            if y > best {
                pos[1] = y;
                best = y;
            }
            let y = t.get_altitude(x_hi, z_hi);
            if y > best {
                pos[1] = y;
                best = y;
            }
            let y = t.get_altitude(x_lo, z_hi);
            if y > best {
                pos[1] = y;
            }
        }
        let prop = out.clone().expect("prop null (the original dereferences it)");
        let occ = prop.as_occupant().expect("prop without occupant (the original dereferences it)");
        occ.set_position(&pos);
        prop.set_orientation(orient.cast_signed());
        if !is_flag_set {
            prop.as_occupant().expect("prop without occupant (the original dereferences it)").set_flag(0x10);
        }
        pm.add_lot_prop_occupant(lot.as_ref(), prop.as_occupant().as_ref());
        let rect = bbox(pos[0] - hx, 0.0, pos[2] - hz, hx + pos[0], 1.0, hz + pos[2]);
        Self::remove_rectangle(b, &rect);
        true
    }

    /// Adds between 1 and 4 props on the ground. Each one goes on the first side that fits by area, with sides visited in random order. The prop is the first one that fits, also in random order over the total prop count. New props are added to the front of the list. Returns no value.
    pub fn add_ground_props(&self, boxes: &mut [BoundingBox; 8]) {
        if with_statics(|s| s.prop_list.is_empty()) {
            return;
        }
        let mut count = with_s_random(|g| g.random_sint32_range_uniform(1, 4));
        if count == 0 {
            return;
        }
        loop {
            let mut it1 = LinearRandomIterator {
                state: 1,
                mode: 0,
                needs_rebuild: 1,
                count: 8,
                position: 0,
                start: 0,
                step: 1,
                ..Default::default()
            };
            it1.reset(true);
            let mut found = false;
            if it1.state != 2 {
                while let Some(side) = lri_step(&mut it1) {
                    if found {
                        break;
                    }
                    let bx = boxes[side as usize];
                    let w = bx.max.x - bx.min.x;
                    if !(w > 0.0) {
                        continue;
                    }
                    let d = bx.max.z - bx.min.z;
                    if !(d > 0.0) {
                        continue;
                    }
                    let total = with_statics(|s| s.total_prop_count);
                    let mut it2 = LinearRandomIterator {
                        state: 1,
                        mode: 0,
                        needs_rebuild: 1,
                        count: total,
                        position: 0,
                        start: 0,
                        step: 1,
                        ..Default::default()
                    };
                    it2.reset(true);
                    if it2.state != 2 {
                        while let Some(p) = lri_step(&mut it2) {
                            if found {
                                break;
                            }
                            let e = with_statics(|s| s.prop_list[p as usize]);
                            if !(w > f32::from_bits(e.width)) || !(d > f32::from_bits(e.depth)) {
                                continue;
                            }
                            let mut out = None;
                            if self.create_and_place_prop(&mut boxes[side as usize], p, &mut out, true) {
                                self.props_a.borrow_mut().insert(0, out);
                            }
                            count -= 1;
                            found = true;
                            if it2.state == 2 {
                                break;
                            }
                        }
                    }
                    if it1.state == 2 {
                        break;
                    }
                }
            }
            if !found || count == 0 {
                return;
            }
        }
    }

    /// Takes a 1 m square out of `b` and creates an automaton at its centre through the pedestrian manager, using `instance`. Clears flag 2 and sets a random direction. Appends the crew to the end of the list, setting the follow flag when `follow` is true.
    pub fn create_automata(&self, b: &mut BoundingBox, follow: bool, instance: u32) {
        let pm = ctx().city().get_pedestrian_manager();
        let x = with_s_random(|g| {
            g.random_double_range_uniform(f64::from(b.min.x + 0.5f32), f64::from((b.max.x + -0.5f32) + -1.0f32))
        })
        .to_f32_lossy();
        let z = with_s_random(|g| {
            g.random_double_range_uniform(f64::from(b.min.z + 0.5f32), f64::from((-0.5f32 + b.max.z) + -1.0f32))
        })
        .to_f32_lossy();
        let x1 = x + 1.0f32;
        let z1 = 1.0f32 + z;
        Self::remove_rectangle(b, &bbox(x, 0.0, z, x1, 1.0, z1));
        let cx = f32::midpoint(x1, x);
        let cz = f32::midpoint(z1, z);
        let mut pos = Vector3 { x: cx, y: 0.5, z: cz };
        pos.y = ctx().terrain().get_altitude(cx, cz);
        let key =
            PersistResourceKey { type_id: CREW_AUTOMATON_TYPE, group_id: CREW_AUTOMATON_GROUP, instance_id: instance };
        let pm = pm.expect("pedestrian manager null (the original dereferences it)");
        let Some(a) = pm.create_automaton(0x4101, &pos, 0x32000, &key, None, 50, None) else {
            return;
        };
        a.set_automata_flag(2, false);
        let dir = with_s_random(av_scene3d::utilities::random_direction2);
        a.set_orientation(&[dir[0], 0.0, dir[1]]);
        // The list keeps its reference.
        self.crews.borrow_mut().push(CrewData { f10: false, follows_scaffold_height: follow, automaton: Some(a) });
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-02c: SetLot e o que ele monta (CreateConstructionCrew, AddRoofProps, CreateDustClouds,
// CreateSparks, CreateLotTexture), o ModelInstanceInterface (GetBounds..Draw, GetOwner/SetOwner),
// DoRotationChange, GetPosition/SetPosition/GetBoundingBox, AsOccupant, GetCLSID e o dtor.
// ---------------------------------------------------------------------------------------------

/// Class ID of the construction occupant.
pub const CLSID_CONSTRUCTION_OCCUPANT: u32 = 0xa97f_909e;
/// Type IDs of the automatons that work on the ground.
pub const GROUND_AUTOMATA: [u32; 3] = [0x0210_b000, 0x0210_c000, 0x0210_a000];
/// Type IDs of the automatons that work on the roof.
pub const ROOF_AUTOMATA: [u32; 2] = [0x0210_9000, 0x0210_d000];
/// Order in which the scaffold sides are drawn at each step, depending on the view's rotation.
pub const DRAW_ORDER_BY_ROTATION: [[usize; 4]; 4] = [[0, 3, 1, 2], [2, 0, 3, 1], [1, 2, 0, 3], [3, 1, 2, 0]];
/// Depth offset applied to each scaffold side at each step.
pub const SIDE_DEPTH_OFFSET: [i32; 4] = [1, 1, -1, -1];
/// Record 7 of the render properties holds the integer value that selects the crew's automaton detail level.
pub const RENDER_PROP_CREW_DETAIL: u32 = 7;
/// Normals used when the rotation changes: -z, +z, +x, -x, +y.
const ROTATION_NORMALS: [[f32; 3]; 5] =
    [[0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// Gets the lighting manager, without checking for null.
fn lighting_manager() -> Rc<dyn av_iface::LightingManagerInterface> {
    ctx().lighting_manager()
}

/// Calls the draw context in this order: zoom, rotation, then the drawing methods. `EnableBlendStateFlag`, `SetTexTransform4`, `SetModelShade` and `SetDefaultRenderState` are still `todo!` in the app. `draw_model` draws the crane with the context itself.
pub trait ConstructionDrawContext {
    fn zoom(&self) -> i32;
    fn rotation(&self) -> i32;
    fn reset_model_view_transform(&self);
    fn set_render_state(&self, s: &PackedRenderStateBits);
    fn set_model_shade(&self, inst: Option<&Rc<dyn ModelInstanceInterface>>, shade: &[f32; 3]);
    fn set_texture(&self, id: u32, stage: u32);
    /// SetTexWrapModes(eGDTextureParam, eGDTextureParam, int).
    fn set_tex_wrap_modes(&self, s: u32, t: u32, stage: i32);
    fn enable_blend_state_flag(&self, f: bool);
    fn set_depth_offset(&self, d: i32);
    fn set_tex_transform4(&self, m: &[[f32; 4]; 4], stage: u32);
    /// DrawPrims(eGDPrimType, eGDVertexFormat, unsigned, void const*).
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[f32]);
    fn clear_tex_transform(&self, stage: u32);
    fn enable_texture_state_flag(&self, f: bool, stage: u32);
    fn reset_shade(&self);
    fn set_default_render_state(&self);
    fn draw_model(&self, m: &Rc<dyn ModelInstanceInterface>, b: bool) -> bool;
}

/// `*(binding+0)`: the first texture of the TextureBindingRef (frame 0 in av_scene3d). The original does
/// not check the null pointer.
fn binding_texture(b: Option<&Rc<TextureBindingRef>>) -> u32 {
    b.expect("cS3DTextureBinding null (the original dereferences it)").texture(0)
}

/// Grava os bytes +0..+2 (r, g, b) da cor de 4 B guardada como f32 no índice `i`.
fn set_rgb(v: &mut [f32], i: usize, c: [u8; 3]) {
    let mut b = v[i].to_bits().to_le_bytes();
    b[0] = c[0];
    b[1] = c[1];
    b[2] = c[2];
    v[i] = f32::from_bits(u32::from_le_bytes(b));
}

/// The `SetLot` rounding: `x + 12582912.0f` and the bits minus 0x4b400000 (`addl
/// $0xb4c00000`), and the original's `cmovge`: 2 or more becomes 1 (a bug of the original: each
/// stage's duration stays <= 1).
fn round_stage_days(x: f32) -> i32 {
    let v = (x + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000).cast_signed();
    if v >= 2 { 1 } else { v }
}

/// Builds the inverse of the transform for bounds calculation. The rotation is transposed and the translation rotated by it when rotation is set. When scale is set, the inverse scale `1/s` is used and the translation is multiplied by `1/s`. The first field is set to 1 and the second to the flag bits.
pub fn bounds_inverse_transform(t: &Transform) -> Transform {
    let r = t.rot.rows;
    let flags = t.flags;
    let mut out = Transform {
        generation: 0,
        flags,
        rot: t.rot,
        trans_scale: [-t.trans_scale[0], -t.trans_scale[1], -t.trans_scale[2], t.trans_scale[3]],
    };
    let (mut x, mut y, mut z) = (out.trans_scale[0], out.trans_scale[1], out.trans_scale[2]);
    if flags & 4 != 0 {
        let v = |x, y, z| Vector3 { x, y, z };
        out.rot.rows = [v(r[0].x, r[1].x, r[2].x), v(r[0].y, r[1].y, r[2].y), v(r[0].z, r[1].z, r[2].z)];
        let nx = r[2].x * z + (r[0].x * x + r[1].x * y);
        let ny = r[2].y * z + (r[1].y * y + r[0].y * x);
        let nz = r[2].z * z + (r[1].z * y + r[0].z * x);
        x = nx;
        y = ny;
        z = nz;
    }
    if flags & 2 != 0 {
        let s = 1.0f32 / t.trans_scale[3];
        out.trans_scale[3] = s;
        x *= s;
        y *= s;
        z *= s;
    }
    out.trans_scale[0] = x;
    out.trans_scale[1] = y;
    out.trans_scale[2] = z;
    out.generation = 1;
    out
}

impl ConstructionOccupant {
    /// Sets the lot. Initialises the object if needed, swaps in the new lot and releases the old building. With no lot, it only re-adds itself to the renderer. With a lot, it takes the lot's building. If there is none, it releases the lot and returns without re-adding to the renderer.
    /// Otherwise it rebuilds the model, places the eight side rectangles (dividing the lot, adding cranes and ground props), then adds the crew, roof props, dust, sparks and the lot texture. The schedule uses the profile's days (or 10) rounded with the float trick `12582912.0`. Completion is set to 0, the scaffold sits 0.001 above the base, the crane starts turning and two messages are sent. Finally it re-adds itself to the renderer.
    pub fn set_lot_impl(&self, lot: Option<&Rc<dyn LotInterface>>) {
        if !self.occ.is_initialized() {
            self.occ_init();
        }
        *self.lot.borrow_mut() = lot.cloned();
        drop(self.building.borrow_mut().take());
        let Some(l) = self.lot.borrow().clone() else {
            self.add_to_renderer();
            return;
        };
        let Some(b) = l.get_building() else {
            *self.lot.borrow_mut() = None;
            return;
        };
        *self.building.borrow_mut() = Some(b.clone());
        self.rebuild_model();
        let mut boxes = [empty_box(); 8];
        self.divide_lot(&mut boxes);
        self.attempt_add_crane(&mut boxes);
        self.add_ground_props(&mut boxes);
        let mut roof = *self.scaffold_box.borrow();
        self.create_construction_crew(&mut boxes, &mut roof);
        self.add_roof_props(&mut roof);
        self.create_dust_clouds();
        self.create_sparks();
        self.create_lot_texture();
        let day = ctx().simulator().get_sim_date_number().cast_unsigned();
        self.start_day.set(day);
        let days = i32::from((b.get_building_profile().word_8 >> 16).trunc::<u8>());
        let total = if days != 0 { days } else { 10 };
        let (growth, seg_h, removal) =
            with_statics(|s| (s.scaffold_growth_rate, s.segment_height, s.scaffold_removal_rate));
        let (min_y, max_y) = {
            let bb = self.bounds.borrow();
            (bb.min.y, bb.max.y)
        };
        let grow = round_stage_days((self.base_height.get() - min_y) * growth);
        self.grow_duration.set(grow.cast_unsigned());
        let seg = round_stage_days(growth * seg_h);
        self.segment_duration.set(seg.cast_unsigned());
        let remove = round_stage_days((max_y - min_y) * removal);
        self.removal_duration.set(remove.cast_unsigned());
        let segs = self.segment_count.get();
        let mut rest = total.wrapping_sub(grow).wrapping_sub(seg.wrapping_mul(segs.cast_signed())).wrapping_sub(remove);
        if rest < segs.cast_signed() {
            rest = segs.cast_signed();
        }
        // divl: without segments the original dies in the division (Rust panics the same way).
        self.build_duration.set((rest.cast_unsigned()) / segs);
        self.stage.set(0);
        self.next_day.set((grow.cast_unsigned()).wrapping_add(day));
        self.current_segment.set(0);
        self.ticks.set(0);
        self.set_building_completion(&Percentage(0.0));
        self.set_scaffold_height((f64::from(min_y) + 0.001).to_f32_lossy());
        if self.crane.borrow().is_some() {
            self.crane_ticks.set(1);
            self.crane_duration.set(0);
            self.crane_state.set(2);
            self.crane_yaw_to.set(self.crane_yaw_min.get());
            self.crane_yaw_from.set(self.crane_yaw_max.get());
            self.set_crane_yaw(self.crane_yaw_min.get());
        }
        self.send_construction_message(MSG_CONSTRUCTION_STAGE, true);
        self.send_construction_message(MSG_CONSTRUCTION_SHUTDOWN, true);
        self.add_to_renderer();
    }

    /// Creates the crew only when the automaton detail level (render property 7) is 3 or higher. See [`Self::create_construction_crew_with`] for the version that makes the real automaton calls.
    pub fn create_construction_crew(&self, boxes: &mut [BoundingBox; 8], roof: &mut BoundingBox) {
        let rp = ctx().render_properties();
        if rp.int_value(RENDER_PROP_CREW_DETAIL) < 3 {
            return;
        }
        self.create_construction_crew_with(boxes, roof, &mut |b, follow, inst| self.create_automata(b, follow, inst));
    }

    /// Places 2 to 4 ground crews. Each goes on the first of the 8 sides (in random order) with more than 2 m free on both sides, using a random ground automaton type. Stops at the first pass with no room.
    /// Then places 1 or 2 roof crews, using a random roof automaton type. They follow the scaffold, and are placed while there is more than 2 m free on both sides. Each is created with [`create_automata`].
    pub fn create_construction_crew_with(
        &self,
        boxes: &mut [BoundingBox; 8],
        roof: &mut BoundingBox,
        create: &mut dyn FnMut(&mut BoundingBox, bool, u32),
    ) {
        let n = with_s_random(|r| r.random_sint32_range_uniform(2, 4)).cast_unsigned();
        if n != 0 {
            let mut i = 0u32;
            loop {
                let mut it = LinearRandomIterator {
                    state: 1,
                    mode: 0,
                    needs_rebuild: 1,
                    count: 8,
                    position: 0,
                    start: 0,
                    step: 1,
                    ..Default::default()
                };
                it.reset(true);
                let mut found = false;
                while it.state != 2 {
                    let Some(side) = lri_step(&mut it) else { break };
                    let b = boxes[side as usize];
                    let w = b.max.x - b.min.x;
                    let d = b.max.z - b.min.z;
                    if d > 2.0f32 && w > 2.0f32 {
                        let k = with_s_random(|r| r.random_uint32_uniform(3));
                        create(&mut boxes[side as usize], false, GROUND_AUTOMATA[k as usize]);
                        found = true;
                        break;
                    }
                }
                i += 1;
                if i >= n || !found {
                    break;
                }
            }
        }
        let m = with_s_random(|r| r.random_uint32_uniform(2));
        let mut c = 0u32;
        while c < m.wrapping_add(1) && roof.max.x - roof.min.x > 2.0f32 {
            if !(roof.max.z - roof.min.z > 2.0f32) {
                return;
            }
            let k = with_s_random(|r| r.random_uint32_uniform(2));
            create(roof, true, ROOF_AUTOMATA[k as usize]);
            c += 1;
        }
    }

    /// Adds props to the roof through [`Self::add_roof_props_with`], using real prop placement. Returns no meaningful value.
    pub fn add_roof_props(&self, b: &mut BoundingBox) {
        self.add_roof_props_with(b, &mut |b, i, out, flag| self.create_and_place_prop(b, i, out, flag));
    }

    /// Adds 0 or 1 props, plus one more if the roof area exceeds 256, and two more if it exceeds 1024. Each pass tries props in random order from the universal prop list and takes the first one whose width exceeds 4 and depth exceeds 8. That prop is placed with `create_and_place_prop` without the flag, and on success is added to the end of the list. Stops when no prop fits or the count reaches zero.
    pub fn add_roof_props_with(&self, b: &mut BoundingBox, place: &mut PlaceProp<'_>) {
        let mut n = with_s_random(|r| r.random_sint32_range_uniform(0, 1));
        let area = (b.max.x - b.min.x) * (b.max.z - b.min.z);
        if area > 256.0f32 {
            if area > 1024.0f32 {
                n += 2;
            } else {
                n += 1;
            }
        }
        if n == 0 {
            return;
        }
        loop {
            let count = with_statics(|s| s.universal_prop_count);
            let mut it = LinearRandomIterator {
                state: 1,
                mode: 0,
                needs_rebuild: 1,
                count,
                position: 0,
                start: 0,
                step: 1,
                ..Default::default()
            };
            it.reset(true);
            let mut found = false;
            if it.state != 2 {
                let w = b.max.x - b.min.x;
                let d = b.max.z - b.min.z;
                while let Some(p) = lri_step(&mut it) {
                    if found {
                        break;
                    }
                    let e = with_statics(|s| s.prop_list[p as usize]);
                    if !(w > f32::from_bits(e.width)) || !(d > f32::from_bits(e.depth)) {
                        continue;
                    }
                    let mut out = None;
                    if place(b, p, &mut out, false) {
                        self.props_b.borrow_mut().push(out);
                    }
                    n -= 1;
                    found = true;
                    if it.state == 2 {
                        break;
                    }
                }
            }
            if n == 0 || !found {
                return;
            }
        }
    }

    /// Creates a new visual effect prop object, takes a reference and initialises it, as the dust and spark code does. The object is the full COM object from the factory ([`VisualEffectObject`]), so its interfaces (occupant view, position setting and query for save) are available as on objects loaded from a file.
    fn new_visual_effect() -> Rc<dyn PropOccupantVisualEffectInterface> {
        let v = VisualEffectObject::new();
        framework::refcount::add_ref(&*v); // Takes a reference on the new object.
        v.effect.init(&*v);
        v
    }

    /// The building's position, read from `building`.
    fn building_position(&self) -> [f32; 3] {
        let b = self.building.borrow().clone().expect("building null (the original dereferences it)");
        let mut p = [0.0f32; 3];
        b.as_occupant().get_position(&mut p);
        p
    }

    /// O maior lado do andaime: `maxss(fundo, largura)`.
    fn scaffold_extent(&self) -> f32 {
        let s = *self.scaffold_box.borrow();
        maxss(s.max.z - s.min.z, s.max.x - s.min.x)
    }

    /// Creates a dust cloud visual effect at the building's position. Its type depends on a 10 m and 20 m threshold: `small_dust` under 10 m, `medium_dust` under 20 m, otherwise `large_dust`. It is added to the prop manager and started, and stored as the current dust. The previous dust is dropped through its Rc rather than explicitly released.
    pub fn create_dust_clouds(&self) {
        let v = Self::new_visual_effect();
        let pos = self.building_position();
        v.as_occupant().expect("AsOccupant null").set_position(&pos);
        let e = self.scaffold_extent();
        let name = if e < 10.0f32 {
            "small_dust"
        } else if e < 20.0f32 {
            "medium_dust"
        } else {
            "large_dust"
        };
        v.set_effect_type_name(name);
        let pm = ctx().prop_manager();
        let lot = self.lot.borrow().clone();
        pm.add_lot_prop_occupant(lot.as_ref(), v.as_occupant().as_ref());
        v.start_effect(true);
        *self.dust.borrow_mut() = Some(v);
    }

    /// Creates 1 (under 20 m), 2 (under 30 m) or 3 `welding_sparks` effects at the building's position. They start stopped, are stored in the sparks list and are added to the prop manager.
    pub fn create_sparks(&self) {
        let e = self.scaffold_extent();
        let n = if e < 20.0f32 {
            1
        } else if e < 30.0f32 {
            2
        } else {
            3
        };
        let pos = self.building_position();
        for _ in 0..n {
            let v = Self::new_visual_effect();
            v.as_occupant().expect("AsOccupant null").set_position(&pos);
            v.set_effect_type_name("welding_sparks");
            v.stop_effect(true);
            self.effects.borrow_mut().push(Some(v.clone()));
            let pm = ctx().prop_manager();
            let lot = self.lot.borrow().clone();
            pm.add_lot_prop_occupant(lot.as_ref(), v.as_occupant().as_ref());
        }
    }

    /// Creates a lot base texture spec for each cell of the lot's rectangle that lies inside the terrain and has no water. Each spec uses a random texture variant from 4 options, based on `0xa990c100`, with the cell's x and z coordinates and fixed 0xff values. The lot developer's base texture occupant receives the specs. It is moved in the occupant manager if already present, otherwise inserted. Returns no meaningful value.
    pub fn create_lot_texture(&self) {
        let t = ctx().terrain();
        let nx = t.cell_count_x().cast_unsigned();
        let nz = t.cell_count_z().cast_unsigned();
        let lot = self.lot.borrow().clone().expect("lot null (the original dereferences it)");
        let mut r = av_iface::GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let specs = Self::lot_texture_specs(&r, nx, nz, |x, z| t.cell_has_water(x, z));
        let dev = ctx()
            .building_development_sim()
            .get_lot_developer()
            .expect("lot developer null (the original dereferences it)");
        let mut tex = None;
        if dev.get_lot_base_texture_occupant(Some(&lot), &mut tex, true) {
            let tex = tex.expect("lot texture null (the original dereferences it)");
            tex.set_texture_specification(&specs, None);
            let om = ctx().occupant_manager();
            let occ = tex.as_occupant();
            if occ.as_ref().expect("occupant null (the original dereferences it)").is_flag_set(1) {
                om.move_occupant(occ.as_ref(), false);
            } else {
                om.insert_occupant(occ.as_ref(), 0);
            }
            drop(tex);
        }
    }

    /// Loops x in the outer loop and z in the inner loop, covering both ends of the range. A cell gets a texture only if x and z are within the bounds (compared as unsigned values) and the cell has no water. Each texture keeps its full 16-bit cell, so a giant city's site lies on its lot.
    pub(crate) fn lot_texture_specs(
        r: &av_iface::GridRect<i32>,
        nx: u32,
        nz: u32,
        mut has_water: impl FnMut(u32, u32) -> bool,
    ) -> Vec<av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification> {
        let mut specs: Vec<av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification> = Vec::new();
        // Reserves (x2 - x1) * (y2 - y1); a negative count would be a length error in the original.
        let n = r.x2.wrapping_sub(r.x1).wrapping_mul(r.y2.wrapping_sub(r.y1));
        if n > 0 {
            specs.reserve(n.wrap::<usize>());
        }
        let mut x = r.x1;
        if x <= r.x2 {
            loop {
                let mut z = r.y1;
                if z <= r.y2 {
                    loop {
                        if (x.cast_unsigned()) < nx
                            && (z.cast_unsigned()) < nz
                            && !has_water(x.cast_unsigned(), z.cast_unsigned())
                        {
                            let k = with_s_random(|g| g.random_uint32_uniform(4));
                            // The bounds check above keeps the cell inside the city, so it fits in 16 bits.
                            let spec = av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification {
                                texture_id: (k << 8).wrapping_add(0xa990_c100).cast_signed(),
                                field_48: [0xff; 4],
                                field_4c: [0xff; 2],
                                ..Default::default()
                            };
                            specs.push(spec.at_cell(x.trunc::<u16>(), z.trunc::<u16>()));
                        }
                        let more = z < r.y2;
                        z = z.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
                let more = x < r.x2;
                x = x.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
        specs
    }

    /// Gets the model's bounding box, transformed by the inverse of the object's transform (see [`bounds_inverse_transform`]).
    pub fn get_bounds_impl(&self, out: &mut BoundingBox) {
        *out = *self.bounds.borrow();
        let t = bounds_inverse_transform(&self.transform.borrow());
        ctx().view_utilities().transform_bounding_box(&t, out);
    }

    /// Clears the pending rotation-change flag. If there are beams or a crane, recomputes their colours for the five normals (-z, +z, +x, -x, +y) from the lighting manager, halving each channel. Updates the five faces of each beam post and the four faces of the crane using the orientation table. The alpha byte is kept.
    pub fn do_rotation_change(&self) {
        self.rotation_change_pending.set(0);
        if self.girder_verts.borrow().is_none() && self.crane_verts.borrow().is_none() {
            return;
        }
        let lm = lighting_manager();
        let mut colors = [[0u8; 3]; 5];
        for (i, n) in ROTATION_NORMALS.iter().enumerate() {
            let (mut r, mut g, mut b) = (0u8, 0u8, 0u8);
            lm.get_color_vector_rgb(&Vector3 { x: n[0], y: n[1], z: n[2] }, &mut r, &mut g, &mut b);
            colors[i] = [r >> 1, g >> 1, b >> 1];
        }
        if let Some(v) = self.girder_verts.borrow_mut().as_mut() {
            for post in 0..4usize {
                for (face, c) in colors.iter().enumerate() {
                    for k in 0..4usize {
                        set_rgb(v, (post * 20 + face * 4 + k) * 4 + 3, *c);
                    }
                }
            }
        }
        if let Some(v) = self.crane_verts.borrow_mut().as_mut() {
            for (i, &o) in PROP_ORIENTATION_TABLE.iter().enumerate() {
                for k in 0..4usize {
                    set_rgb(v, (i * 4 + k) * 4 + 3, colors[o as usize]);
                }
            }
        }
    }

    /// Does nothing when `skip` is set. Otherwise applies any pending rotation change, sets the render state and shadow, and draws the four scaffold sides. Their textures match the current step, their vertices follow the rotation, and their texture matrix is scaled and offset to the view. It then draws the top planks (with the beams' scale), the planks, the beams and, up to stage 2, the crane base and model. Always returns true.
    pub fn draw_impl(&self, ctx: &dyn ConstructionDrawContext, skip: bool) -> bool {
        if skip {
            return true;
        }
        if self.rotation_change_pending.get() != 0 {
            self.do_rotation_change();
        }
        ctx.reset_model_view_transform();
        ctx.set_render_state(&self.render_state.get());
        let attrs = self.model.get_draw_attributes();
        let shade = [f32::from_bits(attrs[1]), f32::from_bits(attrs[2]), f32::from_bits(attrs[3])];
        ctx.set_model_shade(self.as_model_instance().as_ref(), &shade);
        let mut m = [[0.0f32; 4]; 4];
        m[3][3] = 1.0;
        let (scale, girder_scale) = with_statics(|s| (s.scaffold_texture_scale, s.girder_texture_scale));
        m[0][0] = scale;
        m[1][1] = -scale;
        m[2][2] = scale;
        let stage = self.stage.get().cast_unsigned();
        let zoom = ctx.zoom().wrap::<usize>();
        let order = DRAW_ORDER_BY_ROTATION[ctx.rotation().wrap::<usize>()];
        let vu = av_iface::prelude::ctx().view_utilities();
        for k in 0..4usize {
            let verts = self.verts.borrow();
            let Some(v) = verts[order[k]].as_ref() else { continue };
            ctx.set_texture(binding_texture(self.textures.borrow()[k][zoom].as_ref()), 0);
            ctx.set_tex_wrap_modes(3, 3, 0);
            ctx.enable_blend_state_flag(k == 2);
            ctx.set_depth_offset(SIDE_DEPTH_OFFSET[k]);
            let mut p = [v[0], v[1], v[2]];
            vu.project_point_to_view_coordinates(&mut p);
            m[3][0] = -(p[0] * scale);
            m[3][1] = p[1] * scale;
            m[3][2] = -(scale * p[2]);
            ctx.set_tex_transform4(&m, 0);
            ctx.draw_prims(6, 2, 4, v);
        }
        if let Some(v) = self.verts.borrow()[5].as_ref() {
            m[0][0] = girder_scale;
            m[1][1] = -girder_scale;
            m[2][2] = girder_scale;
            let mut p = [v[0], v[1], v[2]];
            vu.project_point_to_view_coordinates(&mut p);
            m[3][0] = -(p[0] * girder_scale);
            m[3][1] = p[1] * girder_scale;
            m[3][2] = -(girder_scale * p[2]);
            ctx.set_tex_transform4(&m, 0);
            ctx.enable_blend_state_flag(true);
            ctx.set_depth_offset(-1);
            ctx.set_texture(binding_texture(self.textures.borrow()[5][zoom].as_ref()), 0);
            ctx.draw_prims(6, 2, 4, v);
        }
        ctx.clear_tex_transform(0);
        if let Some(v) = self.verts.borrow()[4].as_ref() {
            ctx.enable_blend_state_flag(false);
            ctx.set_depth_offset(-1);
            ctx.set_texture(binding_texture(self.textures.borrow()[4][zoom].as_ref()), 0);
            ctx.draw_prims(6, 2, 16, v);
        }
        if let Some(v) = self.girder_verts.borrow().as_ref() {
            ctx.enable_texture_state_flag(false, 0);
            ctx.draw_prims(6, 1, 80, v);
            ctx.enable_texture_state_flag(true, 0);
        }
        if stage <= 2
            && let Some(v) = self.crane_verts.borrow().as_ref()
        {
            ctx.enable_texture_state_flag(false, 0);
            ctx.draw_prims(6, 1, 16, v);
            ctx.enable_texture_state_flag(true, 0);
        }
        ctx.reset_shade();
        ctx.set_default_render_state();
        ctx.set_depth_offset(0);
        if stage <= 2 {
            let crane = self.crane.borrow().clone();
            if let Some(c) = crane {
                ctx.draw_model(&c, false);
            }
        }
        true
    }
}

impl ModelInstanceInterface for ConstructionOccupant {
    /// Returns the owning occupant sub-object.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        Some(av_iface::occupant_handle(self.rc()))
    }
    /// Ignored; the owner cannot be set.
    fn set_owner(&self, _a0: Option<&Rc<dyn Object>>) {}
    framework::delegate! { to self.model;
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, data_ptr: *mut std::ffi::c_void);
    }
    fn get_bounds(&self, out_bounds: &mut BoundingBox) {
        self.get_bounds_impl(out_bounds);
    }
    /// Returns the model's bounding box directly.
    fn get_world_bounds(&self, out_world_bounds: &mut BoundingBox) {
        *out_world_bounds = *self.bounds.borrow();
    }
    /// Copies the stored transform into the output. The output's first field is incremented.
    fn get_transform(&self, out_transform: &mut Transform) {
        out_transform.assign(&self.transform.borrow());
    }
    /// Copies the given transform into the stored one.
    fn set_transform(&self, new_transform: &Transform) {
        self.transform.borrow_mut().assign(new_transform);
    }
    fn pick(&self, _a0: &mut av_iface::PickContext) -> bool {
        self.model.pick()
    }
    /// Draws through [`Self::draw_impl`] using the context's drawing view.
    fn draw(&self, draw_context: &av_iface::DrawContext, success_flag: bool) -> bool {
        self.draw_impl(&S3dConstructionDraw(draw_context), success_flag)
    }
    framework::delegate! { to self.model;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        let a = *out_draw_attributes;
        self.model.set_draw_attributes(&a);
    }
    /// Returns the first texture of the first game, or 0 if there are no games.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        let t = self.textures.borrow();
        *out_sort_value = if t.is_empty() { 0 } else { binding_texture(t[0].first().and_then(|b| b.as_ref())) };
    }
    fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        self.model.get_res_model()
    }
}

impl Drop for ConstructionOccupant {
    /// Releases the block back to the class allocator. Here the memory belongs to the Rc, so the
    /// fields drop on their own.
    /// Clears the crew list, spark vector, both prop lists and texture sets, and releases the
    /// building and lot references. The base types' cleanup is handled by dropping the fields.
    /// Unlike the original game, each prop's Rc drops with its list entry, rather than only
    /// freeing the list nodes.
    fn drop(&mut self) {}
}

impl ConstructionOccupant {
    /// Gets the centre of the bounding box: the average of min and max on each axis.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        let b = *self.bounds.borrow();
        p[0] = f32::midpoint(b.min.x, b.max.x);
        p[1] = f32::midpoint(b.min.y, b.max.y);
        p[2] = f32::midpoint(b.min.z, b.max.z);
    }
    /// Does nothing: the position argument is ignored.
    fn occ_set_position(&self, _p: &[f32; 3]) {}
    /// Writes the min and max corners of the stored bounding box into the two output arrays.
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        let x = *self.bounds.borrow();
        *a = [x.min.x, x.min.y, x.min.z];
        *b = [x.max.x, x.max.y, x.max.z];
    }
}

crate::sc4_occupant_impl!(ConstructionOccupant, occ, self_handle me, kind {
    fn as_construction_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::ConstructionOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::ConstructionOccupantInterface>)
    }
});

impl Object for ConstructionOccupant {
    // Returns this object as the construction-occupant interface; every other interface request is forwarded to the base occupant.
    framework::interfaces! { ConstructionOccupant {
        dyn ConstructionOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.occ.property_holder_face(),
        struct ConstructionOccupant,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => ConstructionOccupant::add_ref(self),
            framework::refcount::Op::Release => ConstructionOccupant::release(self),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

/// This IID exists only in Avenue: it is the interface ID of the concrete construction occupant
/// (see its interface lookup), and is not in the original game. The code that reads the
/// occupant's own members (the original casts the pointer) asks for it by `query`.
pub const IID_PORT_CONSTRUCTION_OCCUPANT: u32 = 0xffff_0d47;
impl framework::object::InterfaceId for ConstructionOccupant {
    const IID: u32 = IID_PORT_CONSTRUCTION_OCCUPANT;
}
framework::role_slot!(ConstructionOccupant);

impl ConstructionOccupantInterface for ConstructionOccupant {
    /// Returns the embedded base occupant sub-object.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.rc() as Rc<dyn OccupantInterface>)
    }
    fn set_lot(&self, lot: Option<&Rc<dyn LotInterface>>) {
        self.set_lot_impl(lot);
    }
}

impl Serializable for ConstructionOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        /// Returns the class ID identifying construction occupants.
        return CLSID_CONSTRUCTION_OCCUPANT
    }
}

impl MessageTarget2Interface for ConstructionOccupant {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(&**msg)
    }
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
}

/// The random generator is seeded at the first construction occupant's initialisation, after the takeover has already reseeded all statics with `0x5c4e2e`, so draws start from the time-based seed set in `StaticInit`. Before the first `set_lot` call the draws are `005c4e2e`, then they follow the time seed's sequence. A lazily created generator must behave the same way.
#[cfg(test)]
mod tests_static_init_after_takeover {
    use super::*;

    #[test]
    fn static_init_seed_wins_over_the_takeover() {
        RANDOM.with(|r| *r.borrow_mut() = None);
        framework::random::takeover_reseed();
        seed_s_random(0x1234_5678);
        let first = with_s_random(|r| r.random_uint32_uniform(1000));
        let mut expect = Random::new(0x1234_5678);
        assert_eq!(first, expect.random_uint32_uniform(1000));
        let mut takeover = Random::new(framework::random::TAKEOVER_SEED);
        let mut fresh = Random::new(0x1234_5678);
        assert_ne!(takeover.random_uint32_uniform(1000), fresh.random_uint32_uniform(1000));
    }

    #[test]
    fn an_existing_srandom_is_reseeded_too() {
        RANDOM.with(|r| *r.borrow_mut() = Some(Random::new(7).game_static()));
        framework::random::takeover_reseed();
        seed_s_random(99);
        assert_eq!(with_s_random(|r| r.raw_state().0), 99);
    }
}

/// The `DrawContext` as [`ConstructionDrawContext`]: each method is the `DrawContext` function
/// of the same name (direct calls in the original).
pub struct S3dConstructionDraw<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl ConstructionDrawContext for S3dConstructionDraw<'_> {
    fn zoom(&self) -> i32 {
        self.0.view_params.get()[4].cast_signed()
    }
    fn rotation(&self) -> i32 {
        self.0.view_params.get()[5].cast_signed()
    }
    framework::delegate! { to self.0;
        fn reset_model_view_transform(&self);
        fn set_render_state(&self, s: &PackedRenderStateBits);
    }
    fn set_model_shade(&self, inst: Option<&Rc<dyn av_iface::ModelInstanceInterface>>, shade: &[f32; 3]) {
        self.0.set_model_shade(inst, Some(&av_iface::Vector3 { x: shade[0], y: shade[1], z: shade[2] }));
    }
    fn set_texture(&self, id: u32, stage: u32) {
        self.0.set_texture(id.cast_signed(), stage.cast_signed());
    }
    fn set_tex_wrap_modes(&self, s: u32, t: u32, stage: i32) {
        self.0.set_tex_wrap_modes(s.cast_signed(), t.cast_signed(), stage);
    }
    framework::delegate! { to self.0;
        fn enable_blend_state_flag(&self, f: bool);
        fn set_depth_offset(&self, d: i32);
    }
    fn set_tex_transform4(&self, m: &[[f32; 4]; 4], stage: u32) {
        self.0.set_tex_transform4(&av_iface::Matrix4 { m: *m }, stage.cast_signed());
    }
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[f32]) {
        // SAFETY: the vertex array of the occupant (`count` vertices of `format`), alive for the call.
        unsafe { self.0.draw_prims_buffer(prim, format, count, vertices.as_ptr().cast::<u8>()) }
    }
    fn clear_tex_transform(&self, stage: u32) {
        self.0.clear_tex_transform(stage.cast_signed());
    }
    fn enable_texture_state_flag(&self, f: bool, stage: u32) {
        self.0.enable_texture_state_flag(f, stage.cast_signed());
    }
    framework::delegate! { to self.0;
        fn reset_shade(&self);
        fn set_default_render_state(&self);
    }
    /// Draws the model instance with this same draw context.
    fn draw_model(&self, m: &Rc<dyn av_iface::ModelInstanceInterface>, b: bool) -> bool {
        m.draw(self.0, b)
    }
}

#[cfg(test)]
mod tests_crane_model_rm {
    //! Looks up the crane's model resource from the resource manager using the key `0x9ad0e7e3`.
    use super::*;
    use av_iface::prelude::ctx;

    #[test]
    fn crane_model_asks_sp_rm() {
        let asked: Rc<RefCell<Vec<(PersistResourceKey, u32)>>> = Rc::default();
        let a2 = asked.clone();
        ctx().set_rm(Some(sl::FnResourceManager::get_resource(move |k, iid| {
            a2.borrow_mut().push((*k, iid));
            None
        })));
        let key = PersistResourceKey { type_id: 0x5ad0e817, group_id: 0x1, instance_id: 0x2 };
        assert!(crane_model(&key).is_none(), "GetResource false: no model");
        assert_eq!(*asked.borrow(), vec![(key, IID_CRANE_MODEL_RES)]);
        assert_eq!(IID_CRANE_MODEL_RES, 0x9ad0e7e3);
        ctx().set_rm(None);
    }
}

#[cfg(test)]
mod tests_prop_visual_effects;

#[cfg(test)]
mod tests_geometry;

#[cfg(test)]
mod tests_plain_state;

#[cfg(test)]
mod tests_corrupt_crew_count {
    use super::*;

    /// Behaviour: a save declaring billions of crews is rejected cleanly instead of looping and allocating
    /// until the process runs out of memory.
    #[test]
    fn corrupt_huge_crew_count_returns_false() {
        let seg = av_testkit::ram::RamSegment::new();
        let src = ConstructionOccupant::new();
        assert!(seg.write(&*src, 1, 2, 3));
        let mut bytes = seg.record(1, 2, 3).expect("written record");
        let at = bytes.len() - 4;
        bytes[at..].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
        seg.set_record(1, 2, 3, bytes);
        let dst = ConstructionOccupant::new();
        assert!(!seg.read(&*dst, 1, 2, 3));
        assert!(dst.crews.borrow().is_empty());
    }

    /// Behaviour: a saved construction occupant whose building reference is absent (e.g. an orphaned scaffold saved
    /// before its building attached or after demolition) clears `loaded_from_save` on `CityPostInit` without panicking.
    #[test]
    fn city_post_init_with_missing_building_does_not_panic() {
        let seg = av_testkit::ram::RamSegment::new();
        let src = ConstructionOccupant::new();
        assert!(seg.write(&*src, 1, 2, 3));
        let dst = ConstructionOccupant::new();
        assert!(seg.read(&*dst, 1, 2, 3));
        assert_eq!(dst.loaded_from_save.get(), 1);
        let msg = framework::message2::make::<msg::CityPostInit>(&msg::CityPostInit {
            city_ptr: 0,
            city: None,
            new_city: 0,
            data3: 0,
        });
        assert!(dst.do_message_impl(&*msg));
        assert_eq!(dst.loaded_from_save.get(), 0);
    }
}
