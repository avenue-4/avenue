//! Residential simulator (schools, hospitals, EQ/HQ, population by wealth).
//! Implemented here: the constructor, destructor, the Object interface, the exemplar's tunables
//! and the effects of the ordinances. The rest (Init, Shutdown, simulation, queries, Read/Write)
//! is `todo!` and will be filled in later.
//! Layout: the struct implements `ResidentialSimulatorInterface`, `MessageTarget2Interface` and
//! `Serializable`. Field doc comments describe each field; the struct is not `repr(C)`.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{
    LoadError, MAX_VECTOR_COUNT, ScanningIterator, read_bounded_count, read_occupant_list, read_scanning_iterator,
    write_occupant_list, write_scanning_iterator,
};
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

/// The residential tunables exemplar, read by `read_simulator_tunable_values` and `read_tunable_population_values`: type 0xe7e2c2db6534284a, instance 0x69189c84.
pub const K_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0x6918_9c84 };

/// Properties read by `read_simulator_tunable_values`, in read order.
pub mod prop {
    /// First value in %, two curves (the first and the last of the record), a vector (four values)
    /// in %, one value in %, plus two more values and one curve.
    pub const HEALTH_F0: u32 = 0xe918_946f;
    pub const HEALTH_CURVE_18: u32 = 0x2918_949e;
    pub const HEALTH_CURVE_58: u32 = 0x0a53_b2f9;
    pub const HEALTH_F90_F4: u32 = 0xa918_9479;
    pub const HEALTH_F8: u32 = 0x8918_9482;
    pub const HEALTH_FC: u32 = 0x8918_948b;
    pub const HEALTH_F10: u32 = 0x8918_9495;
    pub const HEALTH_CURVE_38: u32 = 0x6918_94a4;
    /// Same order as the health record.
    pub const SCHOOL_F0: u32 = 0xc918_94a8;
    pub const SCHOOL_CURVE_18: u32 = 0x6918_94c6;
    pub const SCHOOL_CURVE_58: u32 = 0xea53_b30f;
    pub const SCHOOL_F90_F4: u32 = 0x8918_94ad;
    pub const SCHOOL_F8: u32 = 0xe918_94b3;
    pub const SCHOOL_FC: u32 = 0xa918_94bc;
    pub const SCHOOL_F10: u32 = 0x6918_94c0;
    pub const SCHOOL_CURVE_38: u32 = 0xc918_94cb;
    /// As nove curvas: 0xea540621 + i.
    pub const CURVES_400: u32 = 0xea54_0621;
    pub const F520: u32 = 0x8a89_1421;
    pub const F524: u32 = 0x8a89_142a;
    pub const F568: u32 = 0x6a9f_6edd;
    pub const F560: u32 = 0x4aa8_4161;
    pub const F564: u32 = 0x2aa8_4164;
    pub const IDS_528: u32 = 0xec43_826b;
    pub const IDS_540: u32 = 0xac43_826d;
}

/// Properties of the ordinance exemplars, read by `get_ordinance_effects`: set B goes to the second
/// list, set A to the first list.
pub mod ordinance_prop {
    pub const B_F0: u32 = 0xa91b_3af4;
    pub const B_CURVE_8: u32 = 0xa91b_3afa;
    pub const B_F28: u32 = 0xa92d_9d7a;
    pub const B_F68: u32 = 0x692e_f65a;
    pub const B_F2C: u32 = 0x892d_9d02;
    pub const B_CURVE_30: u32 = 0xc91b_3b02;
    pub const A_F0: u32 = 0x491b_3ad5;
    pub const A_CURVE_8: u32 = 0x891b_3ae6;
    pub const A_F28: u32 = 0xe91b_3aee;
    pub const A_F68: u32 = 0xc92d_9c7a;
    pub const A_F2C: u32 = 0x092d_909b;
    pub const A_CURVE_30: u32 = 0xe92d_9db4;
}

/// Properties read by `read_tunable_population_values`, one per field, in order.
pub mod population_prop {
    pub const F0: u32 = 0xc929_c433;
    pub const F4: u32 = 0x0929_c439;
    pub const F8: u32 = 0xc929_c652;
    pub const FA: u32 = 0x0929_cc30;
    pub const FC: u32 = 0x0929_cc36;
    pub const FE: u32 = 0xca02_7307;
    pub const F10: u32 = 0xca02_7325;
    pub const F14: u32 = 0xca02_7328;
    pub const F18: u32 = 0xc929_cc58;
    pub const F1C: u32 = 0x0929_cc65;
    pub const F20: u32 = 0x2929_cc6b;
    pub const F24: u32 = 0xc929_cc8d;
    pub const F28: u32 = 0x6929_cc92;
    pub const F2C: u32 = 0x4929_cc97;
    pub const F30: u32 = 0x6ab7_0da7;
    pub const F34: u32 = 0x6ab7_1654;
    pub const F38: u32 = 0x4ab7_1659;
    pub const F3C: u32 = 0x4ab7_0dac;
    pub const CURVE_40: u32 = 0x6941_b022;
    pub const CURVE_60: u32 = 0xa941_b028;
    pub const CURVE_80: u32 = 0xc941_b02e;
}

fn pt(x: u32, y: u32) -> GridPoint<f32> {
    GridPoint { x: f32::from_bits(x), y: f32::from_bits(y) }
}

// The property helper getters (Lib) do not have a public port yet: these make the same calls in the
// same order as the original (GetProperty, GetPropertyValue and the variant's getter), like those of
// fire_protection_simulator.rs.

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_u32;

/// GetPropertyValue(holder, id, short&): `GetValSint16`.
fn prop_i16(h: &dyn PropertyHolderInterface, id: u32) -> Option<i16> {
    let mut out = 0i16;
    let p = h.get_property(id)?;
    (p.get_property_value().get_val_sint16(&mut out) & 0xff != 0).then_some(out)
}

use av_iface::get_property_value as prop_u8;

/// Reads the percentage value stored under property `id` on the holder, if any.
fn prop_percentage(h: &dyn PropertyHolderInterface, id: u32) -> Option<Percentage> {
    let mut out = Percentage::default();
    ::av_lib::property::PropertyHelp::get_property_value_percentage(h, id, &mut out).then_some(out)
}

/// GetPropertyValue(holder, id, `std::vector`<float>&): `GetCount` floats of `RefFloat32`; the vector ends with exactly those values.
/// Found the property: true.
fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.float32_values();
    true
}

/// GetPropertyValue(holder, id, `std::vector`<unsigned int>&): como o de float, com `RefUint32`.
fn prop_vec_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.uint32_values();
    true
}

/// The exemplar `K_TUNING_KEY` is fetched through spRM (`GetResource`, with the IID 0xa52160f5), and
/// its property holder comes with it. Without spRM the original falls over.
fn tuning_exemplar() -> Option<(Rc<dyn ResExemplarInterface>, Rc<dyn PropertyHolderInterface>)> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
    let any = rm.get_resource(&K_TUNING_KEY, IID_ISC_RES_EXEMPLAR)?;
    let ex: Rc<dyn ResExemplarInterface> = any.role::<dyn ResExemplarInterface>()?;
    let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
    Some((ex, h))
}

/// Per-department data. The health record is `health` (read by `health_is_on_strike`) and the
/// school record is `school` (read by `school_is_on_strike`).
pub struct DepartmentData {
    /// Value 0.6.
    pub base_efficiency: f32,
    /// Value 1.2.
    pub max_funding: f32,
    /// Value 0.2.
    pub flat_efficiency: f32,
    /// Value 10. The constructor does not initialize it (here 0).
    pub strike_max_days: i32,
    /// Value 0.9.
    pub strike_end_threshold: Percentage,
    pub curve_18: ResponseCurve,
    pub curve_38: ResponseCurve,
    pub curve_58: ResponseCurve,
    /// Whether the department is on strike. The constructor does not initialize it (here
    ///     false).
    pub on_strike: bool,
    /// Day the strike started. The constructor does not initialize it (here 0).
    pub strike_start_day: i32,
    /// The department's budgets (Init: `CreateDepartmentBudget`).
    pub budget_80: Option<Rc<dyn DepartmentBudgetInterface>>,
    pub budget_88: Option<Rc<dyn DepartmentBudgetInterface>>,
    /// Value 0.25.
    pub default_funding: f32,
    /// Value 100.0. The constructor does not initialize it (here 0).
    pub value_94: f32,
    /// 0x077accd2 for health, 0x077accd0 for school. The constructor does not initialize it
    ///     (here 0).
    pub strike_message_type: u32,
}

impl DepartmentData {
    /// Creates zeroed department data with three empty curves. Some fields are not set up at construction; they are zeroed here too, since `read_simulator_tunable_values` writes them before any read.
    pub fn new() -> Self {
        Self {
            base_efficiency: 0.0,
            max_funding: 0.0,
            flat_efficiency: 0.0,
            strike_max_days: 0,
            strike_end_threshold: Percentage(0.0),
            curve_18: ResponseCurve::new(),
            curve_38: ResponseCurve::new(),
            curve_58: ResponseCurve::new(),
            on_strike: false,
            strike_start_day: 0,
            budget_80: None,
            budget_88: None,
            default_funding: 0.0,
            value_94: 0.0,
            strike_message_type: 0,
        }
    }
}

impl Default for DepartmentData {
    fn default() -> Self {
        Self::new()
    }
}

/// Ordinance effect record, stored as the values of the two ordinance lists.
/// `read_tunable_population_values` reads one field of it through a node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OrdinanceEffects {
    pub radius_factor: f32,
    pub curve_8: ResponseCurve,
    pub factor_28: f32,
    pub capacity_factor: f32,
    pub curve_30: ResponseCurve,
    /// A list of unsigned ints (the ordinance-effects lookup only clears it).
    pub list_50: Vec<u32>,
    pub population_factor: f32,
}

/// Population tunables record, stored in `population_tunables`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PopulationTunableValues {
    /// Values 1.0; `ReadTunablePopulationValues` multiplies by the ordinances' effects.
    pub eq_loss: f32,
    pub hq_loss_base: f32,
    /// Values 25, 30, 35.
    pub new_age_wealth1: i16,
    pub new_age_wealth2: i16,
    pub new_age_wealth3: i16,
    /// Value 40.
    pub reset_age: u8,
    /// Values 0.7.
    pub eq_keep_factor: Percentage,
    pub hq_keep_factor: Percentage,
    /// Values 4, 6, 8, 4, 6, 8.
    pub eq_gain_wealth1: f32,
    pub eq_gain_wealth2: f32,
    pub eq_gain_wealth3: f32,
    pub hq_gain_wealth1: f32,
    pub hq_gain_wealth2: f32,
    pub hq_gain_wealth3: f32,
    /// Values 0.
    pub buzzard_hq_threshold: f32,
    pub buzzard_altitude_offset: f32,
    pub buzzard_altitude_range: f32,
    pub buzzard_chance: f32,
    pub curve_40: ResponseCurve,
    pub curve_60: ResponseCurve,
    pub curve_80: ResponseCurve,
}

/// Plain-data core of [`ResidentialSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct ResidentialState {
    /// The population.
    pub population: u32,
    /// Set once Init has run.
    pub initialized: bool,
    /// Set by Init and Read.
    pub state_initialized: u8,
    pub value_5c: u32,
    /// Set to 1 in the constructor.
    pub proximity_tract_size: u32,
    /// Set to 4 in the constructor.
    pub population_tract_size: i32,
    /// Set to 4 in the constructor.
    pub quality_tract_size: i32,
    pub daily_state: u32,
    pub value_124: u32,
    pub value_128: i32,
    /// Set to 1 in the constructor.
    pub dirty_flag: u8,
    pub new_population: u32,
    /// Random number generator, seeded from the clock (seed -1).
    pub random: Random,
    /// The ordinances' effects, first set (set A from `get_ordinance_effects`);
    /// multiplies one of the population tunable values.
    pub ordinance_effects_2a0: Vec<OrdinanceEffects>,
    /// The ordinances' effects, second set (set B); multiplies one of the population tunable
    /// values.
    pub ordinance_effects_2b8: Vec<OrdinanceEffects>,
    /// Used by the population change step. The constructor does not initialize them;
    /// here they start zeroed.
    pub opaque_360: [u32; 40],
    /// Nine response curves.
    pub curves_400: [ResponseCurve; 9],
    /// Defaults to 30 in the tunables.
    pub school_capacity_divisor: u32,
    pub hospital_capacity_divisor: u32,
    /// A list of unsigned integers.
    pub ids_528: Vec<u32>,
    pub ids_540: Vec<u32>,
    /// The running sums of the school and hospital scores. `do_daily_simulation` zeroes both at state 0,
    /// and the occupant-grade computation adds to them. The constructor does not initialize them; here
    /// they start at 0.
    pub school_score_sum: f32,
    pub hospital_score_sum: f32,
    /// Defaults to 10.0 in the tunables. The constructor does not initialize these two values;
    /// here they start at 0.
    pub value_560: f32,
    pub value_564: f32,
    /// Set to 0 in the constructor and 1.1 in the tunables.
    pub radius_scale: f32,
    /// The scanning iterator.
    pub scan: ScanningIterator,
    pub age_sum: u64,
    /// The population tunable values.
    pub population_tunables: PopulationTunableValues,
    /// Set once the population tunables have been read.
    pub population_tunables_read: bool,
    /// Global auto-budget flag for schools, followed by the same flag for hospitals.
    pub global_auto_budget_for_schools: bool,
    pub global_auto_budget_for_hospitals: bool,
}

impl ResidentialState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        let rect = IntRect { left: i32::MIN, top: i32::MIN, right: i32::MAX, bottom: i32::MAX };
        let mut scan = ScanningIterator { byte_0: 0, value_4: 0, value_8: 0, value_c: 1, rect };
        // Inline reset at the end of the constructor.
        scan.value_4 = 0;
        scan.value_8 = 0;
        scan.byte_0 = 0;
        if !(scan.rect.left <= 0 && scan.rect.top <= 0 && scan.rect.right >= 0 && scan.rect.bottom >= 0) {
            scan.byte_0 = 2;
        }
        Self {
            population: 0,
            initialized: false,
            state_initialized: 0,
            value_5c: 0,
            proximity_tract_size: 1,
            population_tract_size: 4,
            quality_tract_size: 4,
            daily_state: 0,
            value_124: 0,
            value_128: 0,
            dirty_flag: 1,
            new_population: 0,
            random: Random::new(u32::MAX),
            ordinance_effects_2a0: Vec::new(),
            ordinance_effects_2b8: Vec::new(),
            opaque_360: [0; 40],
            curves_400: std::array::from_fn(|_| ResponseCurve::new()),
            school_capacity_divisor: 0,
            hospital_capacity_divisor: 0,
            ids_528: Vec::new(),
            ids_540: Vec::new(),
            school_score_sum: 0.0,
            hospital_score_sum: 0.0,
            value_560: 0.0,
            value_564: 0.0,
            radius_scale: 0.0,
            scan,
            age_sum: 0,
            population_tunables: PopulationTunableValues::default(),
            population_tunables_read: false,
            global_auto_budget_for_schools: false,
            global_auto_budget_for_hospitals: false,
        }
    }
}

/// ResidentialSimulator (sizeof 0x650).
pub struct ResidentialSimulator {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// Reference count (contagem de referências).
    pub ref_count: framework::refcount::RefCount,
    /// The message server, obtained from the service locator.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The city, obtained from the service locator.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The occupant manager, obtained from the service locator.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The building development simulator, obtained from the service locator.
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// A demanda, from the demand simulator (`GetDemand(0x1000, 0)`).
    pub demand: RefCell<Option<Rc<dyn DemandInterface>>>,
    /// Os desenvolvedores 0x1010, 0x1020, 0x1030.
    pub developers: [RefCell<Option<Rc<dyn GrowthDeveloperInterface>>>; 3],
    /// The proximity maps for wealth levels 1, 2 and 3.
    pub proximity_maps: [RefCell<Option<Rc<dyn SimGridInterface<u8>>>>; 3],
    /// The population grids for wealth levels 1, 2 and 3.
    pub population_grids: [RefCell<Option<Rc<dyn SimGridInterface<u16>>>>; 3],
    /// Grid of average occupant age.
    pub average_age_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A list of byte grids, 7 entries null in the constructor.
    pub grids_a8: RefCell<Vec<Option<Rc<dyn SimGridInterface<u8>>>>>,
    /// A list of byte grids, 3 entries null in the constructor.
    pub grids_c0: RefCell<Vec<Option<Rc<dyn SimGridInterface<u8>>>>>,
    /// Grid of average school grades.
    pub school_average_grade_map: RefCell<Option<Rc<dyn SimGridInterface<f32>>>>,
    /// Grid of average hospital grades.
    pub hospital_average_grade_map: RefCell<Option<Rc<dyn SimGridInterface<f32>>>>,
    /// The EQ grades for wealth levels 1, 2 and 3.
    pub eq_grids: [RefCell<Option<Rc<dyn SimGridInterface<f32>>>>; 3],
    /// The HQ grades for wealth levels 1, 2 and 3.
    pub hq_grids: [RefCell<Option<Rc<dyn SimGridInterface<f32>>>>; 3],
    pub school_coverage_total: Cell<u32>,
    pub hospital_coverage_total: Cell<u32>,
    /// The city's budget simulator.
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// Record for the health department.
    pub health: RefCell<DepartmentData>,
    /// Record for the school department.
    pub school: RefCell<DepartmentData>,
    /// A list of occupants.
    pub occupants_2d0: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    pub occupants_2e8: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    pub occupants_300: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    /// A list of occupant lists, with 7 entries set up in the constructor.
    pub occupant_lists_318: RefCell<Vec<Vec<Rc<dyn OccupantInterface>>>>,
    /// A list of occupant lists, with 3 entries set up in the constructor.
    pub occupant_lists_330: RefCell<Vec<Vec<Rc<dyn OccupantInterface>>>>,
    /// A list of occupants.
    pub occupants_348: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    /// Proximity distance grid: a u8 grid with instance ID 0x49b9e602, created in
    /// `do_daily_simulation` during states 13..15 and freed in `shutdown`.
    pub grid_640: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<ResidentialState>,
}

/// Generates the by-value getter and setter of every plain `Copy` field of the state, so no borrow guard
/// ever escapes a call.
macro_rules! state_accessors {
    ($($get:ident, $set:ident: $ty:ty;)*) => {
        $(
            pub fn $get(&self) -> $ty {
                self.st.borrow().$get
            }
            pub fn $set(&self, v: $ty) {
                self.st.borrow_mut().$get = v;
            }
        )*
    };
}

/// Generates scoped shared and exclusive views of every non-`Copy` field of the state. The guards borrow the
/// state cell, so they are held only for the statement that uses them.
macro_rules! state_ref_accessors {
    ($($field:ident, $shared:ident, $exclusive:ident: $ty:ty;)*) => {
        $(
            pub fn $shared(&self) -> std::cell::Ref<'_, $ty> {
                std::cell::Ref::map(self.st.borrow(), |s| &s.$field)
            }
            pub fn $exclusive(&self) -> std::cell::RefMut<'_, $ty> {
                std::cell::RefMut::map(self.st.borrow_mut(), |s| &mut s.$field)
            }
        )*
    };
}

impl ResidentialSimulator {
    state_accessors! {
        population, set_population: u32;
        initialized, set_initialized: bool;
        state_initialized, set_state_initialized: u8;
        value_5c, set_value_5c: u32;
        proximity_tract_size, set_proximity_tract_size: u32;
        population_tract_size, set_population_tract_size: i32;
        quality_tract_size, set_quality_tract_size: i32;
        daily_state, set_daily_state: u32;
        value_124, set_value_124: u32;
        value_128, set_value_128: i32;
        dirty_flag, set_dirty_flag: u8;
        new_population, set_new_population: u32;
        school_capacity_divisor, set_school_capacity_divisor: u32;
        hospital_capacity_divisor, set_hospital_capacity_divisor: u32;
        school_score_sum, set_school_score_sum: f32;
        hospital_score_sum, set_hospital_score_sum: f32;
        value_560, set_value_560: f32;
        value_564, set_value_564: f32;
        radius_scale, set_radius_scale: f32;
        scan, set_scan: ScanningIterator;
        age_sum, set_age_sum: u64;
        population_tunables_read, set_population_tunables_read: bool;
        global_auto_budget_for_schools, set_global_auto_budget_for_schools: bool;
        global_auto_budget_for_hospitals, set_global_auto_budget_for_hospitals: bool;
    }
    state_ref_accessors! {
        random, random_ref, random_mut: Random;
        ordinance_effects_2a0, ordinance_effects_2a0_ref, ordinance_effects_2a0_mut: Vec<OrdinanceEffects>;
        ordinance_effects_2b8, ordinance_effects_2b8_ref, ordinance_effects_2b8_mut: Vec<OrdinanceEffects>;
        opaque_360, opaque_360_ref, opaque_360_mut: [u32; 40];
        curves_400, curves_400_ref, curves_400_mut: [ResponseCurve; 9];
        ids_528, ids_528_ref, ids_528_mut: Vec<u32>;
        ids_540, ids_540_ref, ids_540_mut: Vec<u32>;
        population_tunables, population_tunables_ref, population_tunables_mut: PopulationTunableValues;
    }
}

impl ResidentialSimulator {
    /// Constructor. Zeroes the 16-bit flag `initialized` and 64 bytes from `ref_count`; sets the
    /// value before `proximity_tract_size` to 0 and `proximity_tract_size` to 1; leaves the
    /// `proximity_maps` pointers null; sets `population_tract_size` and `quality_tract_size` to 4;
    /// zeroes 8 bytes from `daily_state`, sets `value_128` to 0 and `dirty_flag` to 1; zeroes 16
    /// bytes from `population`; constructs a random number generator with -1; nulls `budget_sim`;
    /// creates the two department records and empty lists; zeroes 56 bytes before
    /// `occupant_lists_318`; creates the nine curves; sets `radius_scale` to 0; zeroes 48 bytes from
    /// `ids_528`; sets up the scanning iterator (state 0, position (0, 0), step 1, rectangle
    /// (`INT_MIN`, `INT_MIN`, `INT_MAX`, `INT_MAX`)); sets the field before `population_tunables` to 0;
    /// zeroes another 8 bytes; creates the three tunables' curves; sets `population_tunables_read` to 0;
    /// nulls `grid_640`; zeroes the 16-bit flag `global_auto_budget_for_schools`. Then creates the
    /// vectors `grids_a8` (7 entries) and `occupant_lists_318`, and `grids_c0` (3 entries) and
    /// `occupant_lists_330`, all with null grids. Finally resets the iterator: state 2 if its rectangle
    /// does not contain (0, 0).
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            ms2: RefCell::new(None),
            city: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            building_development_sim: RefCell::new(None),
            demand: RefCell::new(None),
            developers: Default::default(),
            proximity_maps: Default::default(),
            population_grids: Default::default(),
            average_age_map: RefCell::new(None),
            grids_a8: RefCell::new(vec![None; 7]),
            grids_c0: RefCell::new(vec![None; 3]),
            school_average_grade_map: RefCell::new(None),
            hospital_average_grade_map: RefCell::new(None),
            eq_grids: Default::default(),
            hq_grids: Default::default(),
            school_coverage_total: Cell::new(0),
            hospital_coverage_total: Cell::new(0),
            budget_sim: RefCell::new(None),
            health: RefCell::new(DepartmentData::new()),
            school: RefCell::new(DepartmentData::new()),
            occupants_2d0: RefCell::new(Vec::new()),
            occupants_2e8: RefCell::new(Vec::new()),
            occupants_300: RefCell::new(Vec::new()),
            occupant_lists_318: RefCell::new((0..7).map(|_| Vec::new()).collect()),
            occupant_lists_330: RefCell::new((0..3).map(|_| Vec::new()).collect()),
            occupants_348: RefCell::new(Vec::new()),
            grid_640: RefCell::new(None),
            st: RefCell::new(ResidentialState::new()),
        })
    }

    /// Reads the simulator tunables, starting from defaults: curve A (0,0),(100,100),(120,110) and curve
    /// B (0,20),(100,100). The health and school records get curve A and curve B; `flat_efficiency` = 0.2,
    /// `strike_max_days` = 10, `strike_end_threshold` = 0.9, `base_efficiency` = 0.6, `max_funding` = 1.2;
    /// `strike_message_type` = 0x077accd2 for health and 0x077accd0 for school; `default_funding` = 0.25,
    /// `value_94` = 100; `on_strike` and `strike_start_day` are zeroed. The nine curves in `curves_400`
    /// get curve A.
    /// If the exemplar is present, its properties are then read in order, with percentages multiplied by
    /// 0.01 in f32. They set `school_capacity_divisor` and `hospital_capacity_divisor` (defaults 30),
    /// `radius_scale` (default 1.1), and `value_560` and `value_564` (defaults 10), and the two vectors are
    /// set up. The exemplar is then released (here, by dropping the Rc). Returns nothing; the caller does
    /// not use a result.
    pub fn read_simulator_tunable_values(&self) {
        let curve_a = [pt(0, 0), pt(0x42c8_0000, 0x42c8_0000), pt(0x42f0_0000, 0x42dc_0000)];
        let curve_b = [pt(0, 0x41a0_0000), pt(0x42c8_0000, 0x42c8_0000)];
        for (d, id) in [(&self.health, 0x077a_ccd2u32), (&self.school, 0x077a_ccd0)] {
            let mut d = d.borrow_mut();
            d.curve_18.set_response_curve_data(&curve_a);
            d.curve_38.set_response_curve_data(&curve_b);
            d.curve_58.set_response_curve_data(&curve_b);
            d.flat_efficiency = f32::from_bits(0x3e4c_cccd);
            d.strike_max_days = 10;
            d.strike_end_threshold = Percentage(f32::from_bits(0x3f66_6666));
            d.base_efficiency = f32::from_bits(0x3f19_999a);
            d.max_funding = f32::from_bits(0x3f99_999a);
            d.strike_message_type = id;
            d.default_funding = f32::from_bits(0x3e80_0000);
            d.value_94 = f32::from_bits(0x42c8_0000);
            d.on_strike = false;
            d.strike_start_day = 0;
        }
        for c in self.curves_400_mut().iter_mut() {
            c.set_response_curve_data(&curve_a);
        }
        let Some((ex, h)) = tuning_exemplar() else { return };
        let h = &*h;
        let mut t = 0f32;
        for (dept, pid) in [
            (
                &self.health,
                [
                    prop::HEALTH_F0,
                    prop::HEALTH_CURVE_18,
                    prop::HEALTH_CURVE_58,
                    prop::HEALTH_F90_F4,
                    prop::HEALTH_F8,
                    prop::HEALTH_FC,
                    prop::HEALTH_F10,
                    prop::HEALTH_CURVE_38,
                ],
            ),
            (
                &self.school,
                [
                    prop::SCHOOL_F0,
                    prop::SCHOOL_CURVE_18,
                    prop::SCHOOL_CURVE_58,
                    prop::SCHOOL_F90_F4,
                    prop::SCHOOL_F8,
                    prop::SCHOOL_FC,
                    prop::SCHOOL_F10,
                    prop::SCHOOL_CURVE_38,
                ],
            ),
        ] {
            let mut d = dept.borrow_mut();
            if prop_f32(h, pid[0], &mut t) {
                d.base_efficiency = t * 0.01f32;
            }
            d.curve_18.set_response_curve_data_from_key(&K_TUNING_KEY, pid[1]);
            d.curve_58.set_response_curve_data_from_key(&K_TUNING_KEY, pid[2]);
            let mut v = Vec::new();
            if prop_vec_f32(h, pid[3], &mut v) {
                // A vector shorter than two entries leaves the funding defaults untouched.
                if let [a, b, ..] = v[..] {
                    d.default_funding = a * 0.01f32;
                    d.max_funding = 0.01f32 * b;
                }
            }
            if prop_f32(h, pid[4], &mut t) {
                d.flat_efficiency = t * 0.01f32;
            }
            prop_i32(h, pid[5], &mut d.strike_max_days);
            if let Some(v) = prop_percentage(h, pid[6]) {
                d.strike_end_threshold = v;
            }
            d.curve_38.set_response_curve_data_from_key(&K_TUNING_KEY, pid[7]);
        }
        for (i, c) in self.curves_400_mut().iter_mut().enumerate() {
            c.set_response_curve_data_from_key(&K_TUNING_KEY, prop::CURVES_400.wrapping_add(i.trunc::<u32>()));
        }
        let read_u32 = |get: fn(&Self) -> u32, set: fn(&Self, u32), id: u32| {
            let mut u = get(self);
            prop_u32(h, id, &mut u);
            set(self, u);
        };
        let read_f32 = |get: fn(&Self) -> f32, set: fn(&Self, f32), id: u32| {
            let mut f = get(self);
            prop_f32(h, id, &mut f);
            set(self, f);
        };
        self.set_school_capacity_divisor(30);
        self.set_hospital_capacity_divisor(30);
        read_u32(Self::school_capacity_divisor, Self::set_school_capacity_divisor, prop::F520);
        read_u32(Self::hospital_capacity_divisor, Self::set_hospital_capacity_divisor, prop::F524);
        self.set_radius_scale(f32::from_bits(0x3f8c_cccd));
        read_f32(Self::radius_scale, Self::set_radius_scale, prop::F568);
        drop(ex);
        self.set_value_560(f32::from_bits(0x4120_0000));
        self.set_value_564(f32::from_bits(0x4120_0000));
        read_f32(Self::value_560, Self::set_value_560, prop::F560);
        read_f32(Self::value_564, Self::set_value_564, prop::F564);
        prop_vec_u32(h, prop::IDS_528, &mut self.ids_528_mut());
        prop_vec_u32(h, prop::IDS_540, &mut self.ids_540_mut());
    }

    /// Builds the ordinance effect lists from the ordinances currently in force. The receiver is unused.
    /// The IDs of the ordinances that are on are collected first. For each ordinance that has misc
    /// properties, two effect records start with factor 1, curves (0,100),(100,100), the three factors set
    /// to 1, and an empty `list_50`. Each property found is stored as value × 0.01 and marked; the misc
    /// properties are re-fetched before each lookup. The last curve found is always pushed; otherwise a
    /// record is pushed only if something was marked.
    /// Set B goes to `list_b`, then set A to `list_a`.
    pub fn get_ordinance_effects(list_a: &mut Vec<OrdinanceEffects>, list_b: &mut Vec<OrdinanceEffects>) {
        use ordinance_prop as o;
        let sim = ctx().ordinance_sim();
        let count = sim.get_ordinance_on_count().cast_unsigned();
        let points = [pt(0, 0x42c8_0000), pt(0x42c8_0000, 0x42c8_0000)];
        let mut ids = vec![0u32; count as usize];
        let mut n = count;
        sim.get_ordinance_on_array(&mut ids, &mut n);
        let mut e1 = OrdinanceEffects::default();
        let mut e2 = OrdinanceEffects::default();
        let mut t = 0f32;
        for &id in &ids[..n as usize] {
            let Some(ord) = sim.get_ordinance_by_id(id) else { continue };
            if ord.get_misc_properties().is_none() {
                continue;
            }
            let misc = || ord.get_misc_properties().expect("GetMiscProperties");
            for (e, pid, out) in [
                (&mut e1, [o::B_F0, o::B_CURVE_8, o::B_F28, o::B_F68, o::B_F2C, o::B_CURVE_30], &mut *list_b),
                (&mut e2, [o::A_F0, o::A_CURVE_8, o::A_F28, o::A_F68, o::A_F2C, o::A_CURVE_30], &mut *list_a),
            ] {
                e.radius_factor = 1.0;
                e.curve_8.set_response_curve_data(&points);
                e.factor_28 = 1.0;
                e.capacity_factor = 1.0;
                e.population_factor = 1.0;
                e.curve_30.set_response_curve_data(&points);
                e.list_50.clear();
                let mut found = false;
                if prop_f32(&*misc(), pid[0], &mut t) {
                    e.radius_factor = t * 0.01f32;
                    found = true;
                }
                if let Some(p) = misc().get_property(pid[1]) {
                    e.curve_8.set_response_curve_data_from_property(Some(&*p));
                    found = true;
                }
                if prop_f32(&*misc(), pid[2], &mut t) {
                    e.factor_28 = t * 0.01f32;
                    found = true;
                }
                if prop_f32(&*misc(), pid[3], &mut t) {
                    e.population_factor = t * 0.01f32;
                    found = true;
                }
                if prop_f32(&*misc(), pid[4], &mut t) {
                    e.capacity_factor = t * 0.01f32;
                    found = true;
                }
                match misc().get_property(pid[5]) {
                    Some(p) => {
                        e.curve_30.set_response_curve_data_from_property(Some(&*p));
                        out.push(e.clone());
                    }
                    None if found => out.push(e.clone()),
                    None => {}
                }
            }
        }
    }

    /// Reads the population tunables. First, in f32 and in list order starting from 1.0, the values of the effects in list B
    /// and list A are multiplied together.
    /// Then the defaults are set (1, 1, 25, 30, 35, 40, 0.7, 0.7, 4, 6, 8, 4, 6, 8, and four 0s). If the exemplar is
    /// present, its properties are read in order, along with its three curves, which start with (0,0),(32000,100)
    /// before the exemplar's own points. Without the exemplar the curves are unchanged.
    /// At the end, the first value is multiplied by the B product, the second by the A product, and the flag
    /// `population_tunables_read` is set to 1. Returns the boolean from the resource lookup.
    pub fn read_tunable_population_values(&self, v: &mut PopulationTunableValues) -> bool {
        let product = |l: &[OrdinanceEffects]| {
            let mut p = 1.0f32;
            for e in l.iter() {
                p *= e.population_factor;
            }
            p
        };
        let p_2b8 = product(&self.ordinance_effects_2b8_ref());
        let p_2a0 = product(&self.ordinance_effects_2a0_ref());
        v.eq_loss = 1.0;
        v.hq_loss_base = 1.0;
        v.new_age_wealth1 = 25;
        v.new_age_wealth2 = 30;
        v.new_age_wealth3 = 35;
        v.reset_age = 40;
        v.eq_keep_factor = Percentage(f32::from_bits(0x3f33_3333));
        v.hq_keep_factor = Percentage(f32::from_bits(0x3f33_3333));
        v.eq_gain_wealth1 = 4.0;
        v.eq_gain_wealth2 = 6.0;
        v.eq_gain_wealth3 = 8.0;
        v.hq_gain_wealth1 = 4.0;
        v.hq_gain_wealth2 = 6.0;
        v.hq_gain_wealth3 = 8.0;
        v.buzzard_hq_threshold = 0.0;
        v.buzzard_altitude_offset = 0.0;
        v.buzzard_altitude_range = 0.0;
        v.buzzard_chance = 0.0;
        let found = match tuning_exemplar() {
            None => false,
            Some((ex, h)) => {
                use population_prop as p;
                let h = &*h;
                prop_f32(h, p::F0, &mut v.eq_loss);
                prop_f32(h, p::F4, &mut v.hq_loss_base);
                if let Some(x) = prop_i16(h, p::F8) {
                    v.new_age_wealth1 = x;
                }
                if let Some(x) = prop_i16(h, p::FA) {
                    v.new_age_wealth2 = x;
                }
                if let Some(x) = prop_i16(h, p::FC) {
                    v.new_age_wealth3 = x;
                }
                prop_u8(h, p::FE, &mut v.reset_age);
                if let Some(x) = prop_percentage(h, p::F10) {
                    v.eq_keep_factor = x;
                }
                if let Some(x) = prop_percentage(h, p::F14) {
                    v.hq_keep_factor = x;
                }
                prop_f32(h, p::F18, &mut v.eq_gain_wealth1);
                prop_f32(h, p::F1C, &mut v.eq_gain_wealth2);
                prop_f32(h, p::F20, &mut v.eq_gain_wealth3);
                prop_f32(h, p::F24, &mut v.hq_gain_wealth1);
                prop_f32(h, p::F28, &mut v.hq_gain_wealth2);
                prop_f32(h, p::F2C, &mut v.hq_gain_wealth3);
                prop_f32(h, p::F30, &mut v.buzzard_hq_threshold);
                prop_f32(h, p::F34, &mut v.buzzard_altitude_offset);
                prop_f32(h, p::F38, &mut v.buzzard_altitude_range);
                prop_f32(h, p::F3C, &mut v.buzzard_chance);
                let points = [pt(0, 0), pt(0x46fa_0000, 0x42c8_0000)];
                v.curve_40.set_response_curve_data(&points);
                v.curve_60.set_response_curve_data(&points);
                v.curve_80.set_response_curve_data(&points);
                v.curve_40.set_response_curve_data_from_key(&K_TUNING_KEY, p::CURVE_40);
                v.curve_60.set_response_curve_data_from_key(&K_TUNING_KEY, p::CURVE_60);
                v.curve_80.set_response_curve_data_from_key(&K_TUNING_KEY, p::CURVE_80);
                drop(ex);
                true
            }
        };
        v.eq_loss *= p_2b8;
        v.hq_loss_base *= p_2a0;
        self.set_population_tunables_read(true);
        found
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Initializes the simulator. Sets the static-initialized flag, then for each service that is still unset, looks it up: the city,
    /// the building development simulator, the occupant manager, the developers 0x1010, 0x1020 and 0x1030 (only if the first developer
    /// is null), the demand (returns false if absent), the message server (returns false if absent; subscribes to notifications
    /// 0x99ef1142 and 0x99ef1143) and the budget simulator.
    /// Returns false if the simulator service is absent. Otherwise it registers this simulator as an agent in phases 0, 10, 6 and 4
    /// (with 2), and sets history queues of length 2 for IDs 0xca545cab+k and 0xca545cca+k (k in 0..9), then 0x4a8a3fe2 and 0x4a8a3fe5.
    /// With `state_initialized` cleared: the tract size of the developer's population map (from the first developer) is stored in
    /// `population_tract_size` and `quality_tract_size`, two other fields are zeroed, and `state_initialized` is set to 1.
    /// With `initialized` cleared, the tunables and ordinance effects are read.
    /// Then the missing grids are created: the inline ones (count 1, Init 1, tract size and instance ID set), and the ones in the
    /// vectors `grids_a8` and `grids_c0`, only if the first is null and the vector is not empty. Each gets a reference, Init, its
    /// tract size and instance ID set, using the school (kSchool) and hospital coverage map IDs.
    /// Then the four department budgets are set up, and the scanning iterator is placed at (0, 0, X-1, Z-1) of the first population grid
    /// (negative values become 0; state 2 if the rectangle does not contain the origin). Then the population tunables
    /// (`population_tunables`) are read, a field is set to 0, and `initialized` is set to 1.
    pub fn init(&self) -> bool {
        STATIC_INITIALIZED.with(|s| {
            if !s.get() {
                s.set(true);
            }
        });
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(ctx().city());
        }
        if self.building_development_sim.borrow().is_none() {
            *self.building_development_sim.borrow_mut() = Some(ctx().building_development_sim());
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = Some(ctx().occupant_manager());
        }
        if self.developers[0].borrow().is_none() {
            let bds = ctx().building_development_sim();
            for (cell, t) in self.developers.iter().zip(DEVELOPER_TYPES) {
                let d = bds.get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(t));
                // The original adds a reference without checking the pointer for null.
                *cell.borrow_mut() = Some(d.expect("GetDeveloper null (the original crashes)"));
            }
        }
        if self.demand.borrow().is_none() {
            let ds = ctx().demand_sim();
            let d = ds.get_demand(DEMAND_RESIDENTIAL, 0);
            *self.demand.borrow_mut() = d.clone();
            if d.is_none() {
                return false;
            }
        }
        let target = self.as_target();
        if self.ms2.borrow().is_none() {
            let Some(ms2) = sl_ms2() else { return false };
            *self.ms2.borrow_mut() = Some(ms2.clone());
            if let Some(t) = target.as_ref() {
                MSG_NOTIFICATIONS.add(&*ms2, t);
            }
        }
        if self.budget_sim.borrow().is_none() {
            let city = self.city.borrow().clone().expect("+0x28");
            let b = city.get_budget_simulator().expect("GetBudgetSimulator null (the original crashes)");
            *self.budget_sim.borrow_mut() = Some(b);
        }
        let Some(sim) = ctx().try_simulator() else { return false };
        let name = EngineString::from(AGENT_NAME);
        for phase in [0, 10, 6, 4] {
            sim.add_agent(target.as_ref(), phase, &name, 2);
        }
        let hw = ctx().history_warehouse();
        for k in 0..9u32 {
            hw.set_history_data_queue_length(HISTORY_A.wrapping_add(k), 2);
            hw.set_history_data_queue_length(HISTORY_B.wrapping_add(k), 2);
        }
        hw.set_history_data_queue_length(HISTORY_C, 2);
        hw.set_history_data_queue_length(HISTORY_D, 2);
        if self.state_initialized() == 0 {
            let dev = self.developers[0].borrow().clone().expect("+0x48");
            let map = dev.get_population_map().expect("GetPopulationMap null (the original crashes)");
            let size = map.get_tract_size();
            self.set_population_tract_size(size);
            self.set_population(0);
            self.set_new_population(0);
            self.set_quality_tract_size(size);
            self.set_daily_state(0);
            self.set_state_initialized(1);
        }
        if !self.initialized() {
            self.read_simulator_tunable_values();
            let mut list_a = self.ordinance_effects_2a0_ref().clone();
            let mut list_b = self.ordinance_effects_2b8_ref().clone();
            Self::get_ordinance_effects(&mut list_a, &mut list_b);
            *self.ordinance_effects_2a0_mut() = list_a;
            *self.ordinance_effects_2b8_mut() = list_b;
        }
        let f60 = self.proximity_tract_size().cast_signed();
        for i in [2, 1, 0] {
            if self.proximity_maps[i].borrow().is_none() {
                *self.proximity_maps[i].borrow_mut() = Some(inline_grid::<u8>(f60, PROXIMITY_MAP_IDS[i]));
            }
        }
        let f80 = self.population_tract_size();
        if self.population_grids[0].borrow().is_none() {
            for (i, cell) in self.population_grids.iter().enumerate() {
                *cell.borrow_mut() = Some(inline_grid::<u16>(f80, POPULATION_GRID_ID + i.trunc::<u32>()));
            }
        }
        if self.average_age_map.borrow().is_none() {
            *self.average_age_map.borrow_mut() = Some(inline_grid::<u8>(f80, AVERAGE_AGE_MAP_ID));
        }
        for (vec, ids) in
            [(&self.grids_a8, &SCHOOL_COVERAGE_MAP_IDS[..]), (&self.grids_c0, &HOSPITAL_COVERAGE_MAP_IDS[..])]
        {
            let mut v = vec.borrow_mut();
            if !v.is_empty() && v[0].is_none() {
                for (i, slot) in v.iter_mut().enumerate() {
                    // A saved vector longer than the id table is ignored past the table's end.
                    let Some(&id) = ids.get(i) else { break };
                    let g: Rc<dyn SimGridInterface<u8>> = ::av_lib::sim_grid::SimGrid::<u8>::new();
                    framework::refcount::add_ref(&*g); // Takes an extra COM reference on the grid.
                    g.init();
                    g.set_tract_size(f80);
                    g.set_instance_id(id);
                    *slot = Some(g);
                }
            }
        }
        if self.school_average_grade_map.borrow().is_none() {
            *self.school_average_grade_map.borrow_mut() = Some(inline_grid::<f32>(f80, SCHOOL_AVERAGE_GRADE_MAP_ID));
        }
        if self.hospital_average_grade_map.borrow().is_none() {
            *self.hospital_average_grade_map.borrow_mut() =
                Some(inline_grid::<f32>(f80, HOSPITAL_AVERAGE_GRADE_MAP_ID));
        }
        let fe8 = self.quality_tract_size();
        for (grids, base) in [(&self.eq_grids, EQ_GRID_ID), (&self.hq_grids, HQ_GRID_ID)] {
            if grids[0].borrow().is_none() {
                for (i, cell) in grids.iter().enumerate() {
                    *cell.borrow_mut() = Some(inline_grid::<f32>(fe8, base + i.trunc::<u32>()));
                }
            }
        }
        let bs = self.budget_sim.borrow().clone().expect("+0x158");
        for (dept, ids) in [(&self.health, HEALTH_BUDGETS), (&self.school, SCHOOL_BUDGETS)] {
            let mut d = dept.borrow_mut();
            let max = Percentage(d.max_funding);
            if d.budget_80.is_none() {
                let b = bs.create_department_budget(ids[0], BUDGET_GROUP).expect("CreateDepartmentBudget null");
                d.budget_80 = Some(b.clone());
                b.set_department_name(BUDGET_NAME_GROUP, ids[1]);
                b.set_max_allowed_funding_percentage(&max);
                b.set_funding_percentage(&Percentage(d.default_funding), 0);
            }
            if d.budget_88.is_none() {
                let b = bs.create_department_budget(ids[2], BUDGET_GROUP).expect("CreateDepartmentBudget null");
                d.budget_88 = Some(b.clone());
                b.set_department_name(BUDGET_NAME_GROUP, ids[3]);
                b.set_max_allowed_funding_percentage(&max);
                b.set_funding_percentage(&K_PERCENTAGE_ONE_HUNDRED, 0);
                b.create_line_item(1, true);
                b.get_line_item(1).expect("GetLineItem(1) null (the original crashes)").set_display_flag(1, false);
            }
        }
        let g = self.population_grids[0].borrow().clone().expect("+0x88");
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        let mut it = self.scan();
        it.rect.left = 0;
        it.rect.top = 0;
        it.rect.right = if cx > 0 { cx.wrapping_sub(1) } else { 0 };
        it.rect.bottom = if cz > 0 { cz.wrapping_sub(1) } else { 0 };
        it.value_4 = 0;
        it.value_8 = 0;
        // Flag f0: 2 if the sign bit (bit 31) of `rect.right | rect.bottom` is set, otherwise 0.
        it.byte_0 = ((((it.rect.right | it.rect.bottom).cast_unsigned()) >> 30) as u8 & 2).cast_signed();
        self.set_scan(it);
        {
            // Work on a copy: the reader consults other fields of the state, so no guard may be held across it.
            let mut v = self.population_tunables_ref().clone();
            self.read_tunable_population_values(&mut v);
            *self.population_tunables_mut() = v;
        }
        self.set_age_sum(0);
        self.set_initialized(true);
        true
    }

    /// Shuts the simulator down. If `initialized` is already clear, returns true immediately. Otherwise it clears the flag, removes
    /// this agent from the city's simulator (if there is a city), removes the two notifications, and releases the message server,
    /// the budget simulator and the four department budgets.
    /// Each grid is shut down and released: the proximity maps and the population grids, and, if present, two more grids. Also the
    /// `average_age_map`, the non-null grids in the two vectors (which stay in the vectors as null), the school and hospital averages,
    /// and the two further groups of grid fields and their companion fields.
    /// Then the demand, the proximity grid `grid_640`, the city, the development, the occupant manager and the developers are released.
    /// Finally the occupant list is released through the city's occupant manager, and the lists `occupant_lists_318`,
    /// `occupant_lists_330` and `occupants_348`, along with three other lists, are cleared. Returns true. Services are released by dropping their Rc.
    pub fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        let target = self.as_target();
        if let Some(sim) = ctx().city().get_simulator() {
            sim.remove_agent_by_target(target.as_ref());
        }
        if let Some(ms2) = self.ms2.borrow_mut().take()
            && let Some(t) = target.as_ref()
        {
            MSG_NOTIFICATIONS.remove(&*ms2, t);
        }
        self.budget_sim.borrow_mut().take();
        for dept in [&self.health, &self.school] {
            let mut d = dept.borrow_mut();
            d.budget_80.take();
            d.budget_88.take();
        }
        for i in [2, 1, 0] {
            release_grid(&self.proximity_maps[i], false);
        }
        if release_grid(&self.population_grids[0], false) {
            release_grid(&self.population_grids[1], false);
            release_grid(&self.population_grids[2], false);
        }
        release_grid(&self.average_age_map, false);
        for vec in [&self.grids_a8, &self.grids_c0] {
            for slot in vec.borrow_mut().iter_mut() {
                if let Some(g) = slot.take() {
                    g.shutdown();
                    framework::refcount::release(&*g); // Releases a COM reference on the grid.
                }
            }
        }
        release_grid(&self.school_average_grade_map, false);
        release_grid(&self.hospital_average_grade_map, false);
        for grids in [&self.eq_grids, &self.hq_grids] {
            if release_grid(&grids[0], false) {
                release_grid(&grids[1], false);
                release_grid(&grids[2], false);
            }
        }
        self.demand.borrow_mut().take();
        self.grid_640.borrow_mut().take();
        self.city.borrow_mut().take();
        self.building_development_sim.borrow_mut().take();
        self.occupant_manager.borrow_mut().take();
        for d in &self.developers {
            d.borrow_mut().take();
        }
        let om = ctx().city().get_occupant_manager().expect("GetOccupantManager null (the original crashes)");
        for l in self.occupant_lists_318.borrow_mut().iter_mut() {
            om.release_occupant_list(l);
            l.clear();
        }
        let release = |l: &RefCell<Vec<Rc<dyn OccupantInterface>>>| {
            let mut l = l.borrow_mut();
            om.release_occupant_list(&mut l);
            l.clear();
        };
        release(&self.occupants_2d0);
        for l in self.occupant_lists_330.borrow_mut().iter_mut() {
            om.release_occupant_list(l);
            l.clear();
        }
        release(&self.occupants_2e8);
        release(&self.occupants_300);
        release(&self.occupants_348);
        true
    }

    /// Writes a department record: f32 values `base_efficiency`, `max_funding` and `flat_efficiency`; i32 `strike_max_days`;
    /// f32 `strike_end_threshold`; u8 `on_strike`; i32 `strike_start_day`; the two budgets as serializable objects; f32
    /// `default_funding` and `value_94`; u32 `strike_message_type`. Returns true.
    pub fn write_department_data(&self, s: &dyn OStream, d: &DepartmentData) -> bool {
        s.set_float32(d.base_efficiency);
        s.set_float32(d.max_funding);
        s.set_float32(d.flat_efficiency);
        s.set_sint32(d.strike_max_days);
        s.set_float32(d.strike_end_threshold.0);
        s.set_uint8(u8::from(d.on_strike));
        s.set_sint32(d.strike_start_day);
        let su = s;
        write_serializable_rc(su, d.budget_80.as_ref());
        write_serializable_rc(su, d.budget_88.as_ref());
        s.set_float32(d.default_funding);
        s.set_float32(d.value_94);
        s.set_uint32(d.strike_message_type);
        true
    }

    /// Writes the simulator state, in this order: u16 version 7; i32 `proximity_tract_size`; the proximity maps; i32
    /// `population_tract_size`; the population grids and the values after them; the average-age map `average_age_map`; the vectors
    /// `grids_a8` and `grids_c0` (u32 length, then the grade maps); the school and hospital averages; i32 `quality_tract_size`;
    /// the next group of grid fields; the following group; f32 and f32 fields, then a u32 field; a u8 flag, set when `dirty_flag` is
    /// nonzero or the u32 above is not 10; an i32 field; the health and school records (`health`, `school`); three more lists;
    /// the vectors of lists `occupant_lists_318` and `occupant_lists_330` (u32 length); the list `occupants_348`; the scanning
    /// iterator; a u64 field; an i32 field; and the two bools. Returns true.
    pub fn write(&self, s: &dyn OStream) -> bool {
        let su = s;
        s.set_uint16(7);
        s.set_sint32(self.proximity_tract_size().cast_signed());
        for g in &self.proximity_maps {
            write_grid(su, g.borrow().as_ref());
        }
        s.set_sint32(self.population_tract_size());
        for g in &self.population_grids {
            write_grid(su, g.borrow().as_ref());
        }
        write_grid(su, self.average_age_map.borrow().as_ref());
        for vec in [&self.grids_a8, &self.grids_c0] {
            let v = vec.borrow();
            s.set_uint32(v.len().trunc::<u32>());
            for g in v.iter() {
                write_grid(su, g.as_ref());
            }
        }
        write_grid(su, self.school_average_grade_map.borrow().as_ref());
        write_grid(su, self.hospital_average_grade_map.borrow().as_ref());
        s.set_sint32(self.quality_tract_size());
        for g in self.eq_grids.iter().chain(self.hq_grids.iter()) {
            write_grid(su, g.borrow().as_ref());
        }
        s.set_float32(f32::from_bits(self.value_124()));
        s.set_float32(f32::from_bits(self.value_128().cast_unsigned()));
        s.set_uint32(self.daily_state());
        let flag = if self.dirty_flag() == 0 { self.daily_state() != 10 } else { true };
        s.set_uint8(u8::from(flag));
        s.set_sint32(self.population().cast_signed());
        self.write_department_data(s, &self.health.borrow());
        self.write_department_data(s, &self.school.borrow());
        let list =
            |l: &[Rc<dyn OccupantInterface>]| write_occupant_list(s, &l.iter().cloned().map(Some).collect::<Vec<_>>());
        list(&self.occupants_2d0.borrow());
        list(&self.occupants_2e8.borrow());
        list(&self.occupants_300.borrow());
        for vec in [&self.occupant_lists_318, &self.occupant_lists_330] {
            let v = vec.borrow();
            s.set_uint32(v.len().trunc::<u32>());
            for l in v.iter() {
                list(l);
            }
        }
        list(&self.occupants_348.borrow());
        write_scanning_iterator(s, &self.scan());
        s.set_uint64(self.age_sum());
        s.set_sint32(self.new_population().cast_signed());
        // Writes a bool as one byte.
        s.set_uint8(u8::from(self.global_auto_budget_for_schools()));
        s.set_uint8(u8::from(self.global_auto_budget_for_hospitals()));
        true
    }

    /// Reads a department record for the given version. Floats go through one temporary, so a failed read repeats the previous value.
    /// Reads f32 `base_efficiency`, `max_funding` and `flat_efficiency` (as stored from version 5 on), each scaled by 0.01; i32
    /// `strike_max_days`; f32 `strike_end_threshold` (from version 6), scaled by 0.01; u8 `on_strike`; i32 `strike_start_day`; the two
    /// budgets as serializable objects, without an extra reference; `default_funding` like `base_efficiency`; f32 `value_94` and
    /// u32 `strike_message_type` directly. Returns true.
    /// Note: the byte in `on_strike` is stored as a bool, so any nonzero value reads as true and the raw byte is not kept.
    pub fn read_department_data(&self, s: &dyn IStream, d: &mut DepartmentData, version: u16) -> bool {
        let mut l44 = 0f32;
        if version >= 5 {
            s.get_float32(&mut l44);
            d.base_efficiency = l44;
            s.get_float32(&mut l44);
            d.max_funding = l44;
            s.get_float32(&mut l44);
            d.flat_efficiency = l44;
        } else {
            s.get_float32(&mut l44);
            d.base_efficiency = l44 * 0.01f32;
            s.get_float32(&mut l44);
            d.max_funding = l44 * 0.01f32;
            s.get_float32(&mut l44);
            d.flat_efficiency = 0.01f32 * l44;
        }
        s.get_sint32(&mut d.strike_max_days);
        if version >= 6 {
            s.get_float32(&mut l44);
            d.strike_end_threshold = Percentage(l44);
        } else {
            s.get_float32(&mut l44);
            d.strike_end_threshold = Percentage(l44 * 0.01f32);
        }
        let mut b = u8::from(d.on_strike);
        s.get_uint8(&mut b);
        d.on_strike = b != 0;
        s.get_sint32(&mut d.strike_start_day);
        let su = s;
        d.budget_80 = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        d.budget_88 = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
        if version >= 5 {
            s.get_float32(&mut l44);
            d.default_funding = l44;
        } else {
            s.get_float32(&mut l44);
            d.default_funding = l44 * 0.01f32;
        }
        s.get_float32(&mut d.value_94);
        s.get_uint32(&mut d.strike_message_type);
        true
    }

    /// Reads the simulator state, in the same order as `write`: u16 version; i32 `proximity_tract_size`; the grid maps (serializable,
    /// without an extra reference); the two vectors, resized from u32 lengths (a shared local starts at 1, and the second vector's
    /// value starts from the first's); the lists and vectors of lists, resized; the health and school records, read with the version.
    /// Version 3 or later: the scanning iterator and a u64 field. Version above 3: an i32 field. Version 7 or later: the two bools;
    /// otherwise the 16-bit bool field is set to 0. Version below 3: the iterator is reset (state 2 if its rectangle does not contain
    /// the origin), a u64 field is set to 0, the u32 field becomes 11 when it is 4, and an i32 field and the bool field are set to 0.
    /// In every version, u32 field values 1 to 3 gain 12, `population_tunables_read` is set to 0, and `state_initialized` is set to 1.
    /// Returns true, unless a vector count is above [`MAX_VECTOR_COUNT`](::av_lib::load_save_help::MAX_VECTOR_COUNT), the record
    /// cannot supply a counted element, or an occupant list fails: the read ends there with false. It also returns false, without
    /// marking the state initialized, when the stream is in error after the last field. Vectors grow only as elements
    /// arrive. Note: a null occupant read from the lists is discarded, since the Rust lists hold no nulls.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let su = s;
        let mut version = 0u16;
        s.get_uint16(&mut version);
        let mut i = self.proximity_tract_size().cast_signed();
        s.get_sint32(&mut i);
        self.set_proximity_tract_size(i.cast_unsigned());
        for g in &self.proximity_maps {
            read_grid(su, g);
        }
        let mut i = self.population_tract_size();
        s.get_sint32(&mut i);
        self.set_population_tract_size(i);
        for g in &self.population_grids {
            read_grid(su, g);
        }
        read_grid(su, &self.average_age_map);
        let mut count: u32;
        for vec in [&self.grids_a8, &self.grids_c0] {
            count = read_bounded_count(s, MAX_VECTOR_COUNT)?;
            let mut v = vec.borrow_mut();
            v.truncate(count as usize);
            for i in 0..count as usize {
                let g = ::av_lib::load_save::read_serializable(su, false).ok().flatten();
                if s.get_error() {
                    v.truncate(i);
                    return Err(LoadError::StreamError);
                }
                match v.get_mut(i) {
                    Some(slot) => *slot = g,
                    None => v.push(g),
                }
            }
        }
        read_grid(su, &self.school_average_grade_map);
        read_grid(su, &self.hospital_average_grade_map);
        let mut i = self.quality_tract_size();
        s.get_sint32(&mut i);
        self.set_quality_tract_size(i);
        for g in self.eq_grids.iter().chain(self.hq_grids.iter()) {
            read_grid(su, g);
        }
        let mut f = f32::from_bits(self.value_124());
        s.get_float32(&mut f);
        self.set_value_124(f.to_bits());
        let mut f = f32::from_bits(self.value_128().cast_unsigned());
        s.get_float32(&mut f);
        self.set_value_128(f.to_bits().cast_signed());
        let mut u = 0u32;
        s.get_uint32(&mut u);
        self.set_daily_state(u);
        let mut b = self.dirty_flag();
        s.get_uint8(&mut b);
        self.set_dirty_flag(b);
        let mut i = self.population().cast_signed();
        s.get_sint32(&mut i);
        self.set_population(i.cast_unsigned());
        self.read_department_data(s, &mut self.health.borrow_mut(), version);
        self.read_department_data(s, &mut self.school.borrow_mut(), version);
        let list = |l: &mut Vec<Rc<dyn OccupantInterface>>| {
            let mut tmp = Vec::new();
            let ok = read_occupant_list(s, &mut tmp);
            *l = tmp.into_iter().flatten().collect();
            ok
        };
        if !(list(&mut self.occupants_2d0.borrow_mut())
            && list(&mut self.occupants_2e8.borrow_mut())
            && list(&mut self.occupants_300.borrow_mut()))
        {
            return Err(LoadError::StreamError);
        }
        for vec in [&self.occupant_lists_318, &self.occupant_lists_330] {
            count = read_bounded_count(s, MAX_VECTOR_COUNT)?;
            let mut v = vec.borrow_mut();
            v.truncate(count as usize);
            for i in 0..count as usize {
                if i == v.len() {
                    v.push(Vec::new());
                }
                if !list(&mut v[i]) {
                    v.truncate(i);
                    return Err(LoadError::StreamError);
                }
            }
        }
        if !list(&mut self.occupants_348.borrow_mut()) {
            return Err(LoadError::StreamError);
        }
        if version >= 3 {
            let mut it = self.scan();
            read_scanning_iterator(s, &mut it);
            self.set_scan(it);
            let mut u = self.age_sum();
            s.get_uint64(&mut u);
            self.set_age_sum(u);
            if version > 3 {
                let mut i = self.new_population().cast_signed();
                s.get_sint32(&mut i);
                self.set_new_population(i.cast_unsigned());
                if version >= 7 {
                    // Reads one byte as a bool (nonzero is true).
                    for set in [Self::set_global_auto_budget_for_schools, Self::set_global_auto_budget_for_hospitals] {
                        let mut b = 0u8;
                        s.get_uint8(&mut b);
                        set(self, b != 0);
                    }
                } else {
                    self.set_global_auto_budget_for_schools(false);
                    self.set_global_auto_budget_for_hospitals(false);
                }
            } else {
                self.set_global_auto_budget_for_schools(false);
                self.set_global_auto_budget_for_hospitals(false);
            }
        } else {
            let mut it = self.scan();
            it.value_4 = 0;
            it.value_8 = 0;
            it.byte_0 = 0;
            let r = it.rect;
            if r.left > 0 || r.top > 0 || r.right < 0 || r.bottom < 0 {
                it.byte_0 = 2;
            }
            self.set_scan(it);
            self.set_age_sum(0);
            if self.daily_state() == 4 {
                self.set_daily_state(11);
            }
            self.set_new_population(0);
            self.set_global_auto_budget_for_schools(false);
            self.set_global_auto_budget_for_hospitals(false);
        }
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        let v = self.daily_state();
        if v.wrapping_sub(1) <= 2 {
            self.set_daily_state(v + 12);
        }
        self.set_population_tunables_read(false);
        self.set_state_initialized(1);
        Ok(())
    }

    /// Returns the average pollution over the n × n square whose corner is at (x, z): the u16 pollution values from the pollution simulator are summed and divided by n², and the result is returned as u8. If x + n wraps around, no samples are taken. n = 0 returns 0.
    pub fn get_pollution_tract_value(&self, kind: PollutionSimulator_PollutionType, x: u32, z: u32, n: u32) -> i32 {
        let ps = ctx().try_pollution_sim();
        let end = n.wrapping_add(x);
        let mut sum = 0u32;
        let mut cx = x;
        if end > x {
            let ps = ps.expect("SL::spPollutionSim null (the original crashes)");
            while cx != end {
                if n.wrapping_add(z) > z {
                    let mut cz = z;
                    for _ in 0..n {
                        let v = ps.get_pollution_value(kind, cx.cast_signed(), cz.cast_signed()).trunc::<u16>();
                        sum = sum.wrapping_add(u32::from(v));
                        cz = cz.wrapping_add(1);
                    }
                }
                cx = cx.wrapping_add(1);
            }
        }
        let area = u64::from(n) * u64::from(n);
        if area == 0 {
            return 0;
        }
        i32::from((u64::from(sum) / area).trunc::<u8>())
    }
}

thread_local! {
    /// Set once the one-time static initialization has run.
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Init: o nome do agente (EngineString inline, 24 caracteres).
pub const AGENT_NAME: &str = "cSC4ResidentialSimulator";
/// Init/Shutdown: the spMS2 notifications (0x99ef1142, 0x99ef1143).
pub const MSG_NOTIFICATIONS: Subscriptions = subscriptions![msg::OccupantInserted, msg::OccupantRemoved];
/// Init: looks up the developers and stores them in three developer fields.
pub const DEVELOPER_TYPES: [u32; 3] = [0x1010, 0x1020, 0x1030];
/// Init: spDemandSim->GetDemand(0x1000, 0).
pub const DEMAND_RESIDENTIAL: u32 = 0x1000;
/// Init: as filas do histórico (`leal -0x35aba354(%rbx)` e `-0x35aba335` com ebx de -1 a 7).
pub const HISTORY_A: u32 = 0xca54_5cab;
pub const HISTORY_B: u32 = 0xca54_5cca;
pub const HISTORY_C: u32 = 0x4a8a_3fe2;
pub const HISTORY_D: u32 = 0x4a8a_3fe5;
/// Init: sets the instance ID of each of the `proximity_maps`, created from last to first.
pub const PROXIMITY_MAP_IDS: [u32; 3] = [0x49d5_bcb7, 0x49d5_bca6, 0x49d5_bc96];
/// Init: the population grids (IDs 0x69d5c2a0 + i), `average_age_map`, the average grade maps, and
/// the EQ and HQ maps.
pub const POPULATION_GRID_ID: u32 = 0x69d5_c2a0;
pub const AVERAGE_AGE_MAP_ID: u32 = 0x69d5_c303;
pub const SCHOOL_AVERAGE_GRADE_MAP_ID: u32 = 0x69d5_c324;
pub const HOSPITAL_AVERAGE_GRADE_MAP_ID: u32 = 0x69d5_c330;
pub const EQ_GRID_ID: u32 = 0x69d5_c2d0;
pub const HQ_GRID_ID: u32 = 0x69d5_c2e0;
/// Instance IDs of the school coverage maps (7 entries).
pub const SCHOOL_COVERAGE_MAP_IDS: [u32; 7] =
    [0xaa8e_1dc1, 0x8a8d_f4b6, 0xca8e_449e, 0xaa8d_f4bd, 0x8a8d_f4c4, 0xaa8d_f4d4, 0x69d5_c30d];
pub const HOSPITAL_COVERAGE_MAP_IDS: [u32; 3] = [0xaa8e_1de4, 0x8a8d_f6fc, 0x69d5_c317];
/// Init: creates each department budget under group 0x6a357b7f and sets its name under group
/// 0x6a3ff01c, for the two budgets of each department: [id, name, id, name].
pub const BUDGET_GROUP: u32 = 0x6a35_7b7f;
pub const BUDGET_NAME_GROUP: u32 = 0x6a3f_f01c;
pub const HEALTH_BUDGETS: [u32; 4] = [0x0918_8f42, 0xca49_3a56, 0xaa53_8cb3, 0xca53_8d98];
pub const SCHOOL_BUDGETS: [u32; 4] = [0x0918_8f4c, 0x6a49_3a66, 0x4a53_8cc6, 0x8a53_8dac];
/// The value 100% as an `Percentage` (1.0).
pub const K_PERCENTAGE_ONE_HUNDRED: Percentage = Percentage(1.0);

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Built inline in Init: its count and Init fields are set to 1, then its tract size and instance
/// ID are set.
fn inline_grid<T: ::av_lib::sim_grid::SimGridValue>(tract_size: i32, id: u32) -> Rc<dyn SimGridInterface<T>>
where
    ::av_lib::sim_grid::SimGrid<T>: SimGridInterface<T>,
{
    let g = ::av_lib::sim_grid::SimGrid::<T>::new();
    framework::refcount::add_ref(&*g); // Adds a reference to the grid; the grid is shut down when the last reference is released.
    SimGridInterface::init(&*g);
    let g: Rc<dyn SimGridInterface<T>> = g;
    g.set_tract_size(tract_size);
    g.set_instance_id(id);
    g
}

/// Shuts down and releases a grid, then clears the member. `must` is the original's untested access (null falls over).
/// Returns whether there was a grid.
fn release_grid<T: 'static>(cell: &RefCell<Option<Rc<dyn SimGridInterface<T>>>>, must: bool) -> bool {
    let g = cell.borrow_mut().take();
    match g {
        Some(g) => {
            g.shutdown();
            framework::refcount::release(&*g); // Releases a reference to the grid; the last release shuts it down.
            true
        }
        None if must => panic!("grade null (the original crashes)"),
        None => false,
    }
}

/// One slot of a per-grade `f32` grid triple.
type GradeCellF32 = RefCell<Option<Rc<dyn SimGridInterface<f32>>>>;

fn write_grid<T: 'static>(s: &dyn OStream, g: Option<&Rc<dyn SimGridInterface<T>>>) {
    write_serializable_rc(s, g);
}

fn read_grid<T: av_iface::SimGridCell>(s: &dyn IStream, cell: &RefCell<Option<Rc<dyn SimGridInterface<T>>>>) {
    let g = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
    *cell.borrow_mut() = g;
}

impl Drop for ResidentialSimulator {
    /// Frees the vectors, curves and lists. It does not release services: `shutdown` has already done that, and dropping the Rc handles does not touch their COM counts.
    fn drop(&mut self) {}
}

impl Object for ResidentialSimulator {
    // Interface query: any IID other than the supported ones returns false, without adding a reference or writing the pointer. Adding a reference increments the count.
    // Releasing: if the count is 2 or more, it is decremented and returned. Otherwise the simulator is shut down and destroyed (the last Rc here), and 0 is returned without storing the count.
    framework::interfaces! { ResidentialSimulator [ref_count => ResidentialSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn ResidentialSimulatorInterface,
    } }
}

impl Serializable for ResidentialSimulator {
    fn write(&self, s: &dyn OStream) -> bool {
        ResidentialSimulator::write(self, s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        ResidentialSimulator::read(self, s)
    }
    framework::gzclsid! {
        /// Returns the class ID of this simulator (0x4990c013).
        return CLSID_RESIDENTIAL_SIMULATOR
    }
}

impl framework::message2::MessageTarget2Interface for ResidentialSimulator {
    /// Handles an incoming message.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl ResidentialSimulatorInterface for ResidentialSimulator {
    fn init(&self) -> bool {
        ResidentialSimulator::init(self)
    }
    fn shutdown(&self) -> bool {
        ResidentialSimulator::shutdown(self)
    }
    /// Returns the proximity map for a wealth type: types 1, 2 and 3 give the first, second and third `proximity_maps`; any other
    /// value gives None.
    fn get_proximity_map(&self, wealth_type: BuildingOccupant_WealthType) -> Option<Rc<dyn SimGridInterface<u8>>> {
        match wealth_type.0 {
            1 => self.proximity_maps[0].borrow().clone(),
            2 => self.proximity_maps[1].borrow().clone(),
            3 => self.proximity_maps[2].borrow().clone(),
            _ => None,
        }
    }
    /// Reads the strike flag of the school record.
    fn school_is_on_strike(&self) -> bool {
        self.school.borrow().on_strike
    }
    fn health_is_on_strike(&self) -> bool {
        self.health.borrow().on_strike
    }
    fn end_school_strike(&self) -> bool {
        self.end_department_strike(true)
    }
    fn end_health_strike(&self) -> bool {
        self.end_department_strike(false)
    }
    fn chance_of_school_strike(&self) -> f32 {
        self.chance_of_strike(true)
    }
    fn chance_of_health_strike(&self) -> f32 {
        self.chance_of_strike(false)
    }
    fn get_school_system_rating(&self) -> f32 {
        self.system_rating(true)
    }
    fn get_health_system_rating(&self) -> f32 {
        self.system_rating(false)
    }
    /// Computes school system totals through the shared totals routine, with the school flag enabled.
    fn get_school_system_totals(&self, out_query_data: &mut ResidentialSimulatorQueryData, values: &[u32]) -> i32 {
        self.get_system_totals(&self.occupant_lists_318, out_query_data, true, values)
    }
    /// Computes hospital system totals through the shared totals routine, with the school flag disabled.
    fn get_hospital_system_totals(&self, out_query_data: &mut ResidentialSimulatorQueryData, values: &[u32]) -> i32 {
        self.get_system_totals(&self.occupant_lists_330, out_query_data, false, values)
    }
    fn get_population(&self) -> i32 {
        self.population().cast_signed()
    }
    /// Always returns 0.
    fn get_total_city_education_upkeep_cost(&self) -> i32 {
        0
    }
    /// Always returns 0.
    fn get_total_city_health_upkeep_cost(&self) -> i32 {
        0
    }
    fn set_occupant_funding_percentages(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        percentage: &Percentage,
        percentage2: &Percentage,
        is_school: bool,
    ) {
        self.set_occupant_funding_impl(
            &**occupant.expect("occupant null (the original crashes)"),
            percentage,
            percentage2,
            is_school,
        );
    }
    /// Delegates to the raw occupant funding percentages getter.
    fn get_occupant_funding_percentages(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_percentage: &mut Percentage,
        out_percentage2: &mut Percentage,
        is_school: bool,
    ) {
        self.get_raw_occupant_funding_percentages(
            &**occupant.expect("occupant null (the original crashes)"),
            out_percentage,
            out_percentage2,
            is_school,
        );
    }
    /// Builds a new averaged grid from the EQ grids and the population grids.
    fn get_average_eq_grid(
        &self,
        out_sim_grid: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        out_low: Option<&mut f32>,
        out_high: Option<&mut f32>,
    ) {
        let g = average_grid(self.quality_tract_size(), AVERAGE_EQ_GRID_ID);
        *out_sim_grid = Some(g.clone());
        Self::average_grids(&Self::grids3_f32(&self.eq_grids), &self.pop_grids3(), &*g, out_low, out_high);
    }
    /// Builds a new averaged grid from the HQ grids and the population grids.
    fn get_average_hq_grid(
        &self,
        out_sim_grid: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        out_low: Option<&mut f32>,
        out_high: Option<&mut f32>,
    ) {
        let g = average_grid(self.quality_tract_size(), AVERAGE_HQ_GRID_ID);
        *out_sim_grid = Some(g.clone());
        Self::average_grids(&Self::grids3_f32(&self.hq_grids), &self.pop_grids3(), &*g, out_low, out_high);
    }
    /// Returns the three EQ grid handles, cloned via `Rc`.
    fn get_eq_grids(
        &self,
        out_sim_grid: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        out_sim_grid2: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        out_sim_grid3: &mut Option<Rc<dyn SimGridInterface<f32>>>,
    ) {
        *out_sim_grid = self.eq_grids[0].borrow().clone();
        *out_sim_grid2 = self.eq_grids[1].borrow().clone();
        *out_sim_grid3 = self.eq_grids[2].borrow().clone();
    }
    /// Returns the three HQ grid handles, cloned via `Rc`.
    fn get_hq_grids(
        &self,
        out_sim_grid: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        out_sim_grid2: &mut Option<Rc<dyn SimGridInterface<f32>>>,
        out_sim_grid3: &mut Option<Rc<dyn SimGridInterface<f32>>>,
    ) {
        *out_sim_grid = self.hq_grids[0].borrow().clone();
        *out_sim_grid2 = self.hq_grids[1].borrow().clone();
        *out_sim_grid3 = self.hq_grids[2].borrow().clone();
    }
    /// Returns the three population grid handles, cloned via `Rc`.
    fn get_population_grids(
        &self,
        out_sim_grid: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        out_sim_grid2: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        out_sim_grid3: &mut Option<Rc<dyn SimGridInterface<u16>>>,
    ) {
        *out_sim_grid = self.population_grids[0].borrow().clone();
        *out_sim_grid2 = self.population_grids[1].borrow().clone();
        *out_sim_grid3 = self.population_grids[2].borrow().clone();
    }
    fn get_school_query_data(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_query_data: &mut ResidentialSimulatorQueryData,
    ) -> bool {
        self.get_school_query_data_impl(&**occupant.expect("occupant null (the original crashes)"), out_query_data)
    }
    fn get_hospital_query_data(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_query_data: &mut ResidentialSimulatorQueryData,
    ) -> bool {
        self.get_hospital_query_data_impl(&**occupant.expect("occupant null (the original crashes)"), out_query_data)
    }
    fn estimate_current_occupant_capacity(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_min: &mut u32,
        out_max: &mut u32,
    ) {
        self.estimate_current_occupant_capacity_impl(
            occupant.expect("occupant null (the original crashes)"),
            out_min,
            out_max,
        );
    }
    fn get_cell_life_expectancy(&self, x: u32, z: u32) -> i32 {
        self.get_cell_life_expectancy_impl(x, z)
    }
    fn get_cell_workforce_percent(&self, x: u32, z: u32) -> f32 {
        self.get_cell_workforce_percent_impl(x, z)
    }
    fn get_global_workforce_percent(&self) -> f32 {
        self.get_global_workforce_percent_impl()
    }
    fn get_global_eq(&self) -> f32 {
        self.global_quotient(&Self::grids3_f32(&self.eq_grids))
    }
    fn get_global_hq(&self) -> f32 {
        self.global_quotient(&Self::grids3_f32(&self.hq_grids))
    }
    fn get_global_le(&self) -> i32 {
        self.get_global_le_impl()
    }
    fn get_cell_eq(&self, x: u32, z: u32) -> f32 {
        self.cell_quotient(&Self::grids3_f32(&self.eq_grids), x, z)
    }
    fn get_cell_hq(&self, x: u32, z: u32) -> f32 {
        self.cell_quotient(&Self::grids3_f32(&self.hq_grids), x, z)
    }
    fn get_cell_eq_by_wealth(&self, x: u32, z: u32, wealth_type: BuildingOccupant_WealthType) -> f32 {
        Self::cell_by_wealth(&self.eq_grids, x, z, wealth_type.0)
    }
    fn get_cell_hq_by_wealth(&self, x: u32, z: u32, wealth_type: BuildingOccupant_WealthType) -> f32 {
        Self::cell_by_wealth(&self.hq_grids, x, z, wealth_type.0)
    }
    fn get_school_average_grade_map(&self) -> Option<Rc<dyn SimGridInterface<f32>>> {
        self.school_average_grade_map.borrow().clone()
    }
    fn get_hospital_average_grade_map(&self) -> Option<Rc<dyn SimGridInterface<f32>>> {
        self.hospital_average_grade_map.borrow().clone()
    }
    fn get_average_age_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.average_age_map.borrow().clone()
    }
    fn get_average_new_age_by_wealth(&self, wealth_type: BuildingOccupant_WealthType) -> i32 {
        self.get_average_new_age_by_wealth_impl(wealth_type.0)
    }
    fn get_eq_min_and_max_cell_coords(
        &self,
        min_x: &mut u32,
        min_z: &mut u32,
        max_x: &mut u32,
        max_z: &mut u32,
        min_value: &mut f32,
        max_value: &mut f32,
    ) -> bool {
        self.min_and_max_cell_coords(
            &Self::grids3_f32(&self.eq_grids),
            min_x,
            min_z,
            max_x,
            max_z,
            min_value,
            max_value,
        )
    }
    fn get_hq_min_and_max_cell_coords(
        &self,
        min_x: &mut u32,
        min_z: &mut u32,
        max_x: &mut u32,
        max_z: &mut u32,
        min_value: &mut f32,
        max_value: &mut f32,
    ) -> bool {
        self.min_and_max_cell_coords(
            &Self::grids3_f32(&self.hq_grids),
            min_x,
            min_z,
            max_x,
            max_z,
            min_value,
            max_value,
        )
    }
    fn get_occupant_coverage(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        percentage: &Percentage,
        out_x: &mut f32,
        out_radius: &mut f32,
    ) -> bool {
        self.get_occupant_coverage_impl(
            occupant.expect("occupant null (the original crashes)"),
            percentage,
            out_x,
            out_radius,
        )
    }
    /// Returns the school building count as the sum of two list sizes.
    fn get_school_building_count(&self) -> i32 {
        let n = self.occupant_lists_318.borrow().iter().fold(0u32, |a, l| a.wrapping_add(l.len().trunc::<u32>()));
        n.wrapping_add(self.occupants_2d0.borrow().len().trunc::<u32>()).cast_signed()
    }
    /// Collects the school buildings from both school occupant lists into the output vector, optionally filtered by the given ids.
    fn get_school_buildings(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>, ids: Option<&[u32]>) {
        for l in self.occupant_lists_318.borrow().iter() {
            Self::get_buildings(l, out_occupants, ids);
        }
        Self::get_buildings(&self.occupants_2d0.borrow(), out_occupants, ids);
    }
    /// Returns the hospital building count, combining the two hospital occupant lists.
    fn get_hospital_building_count(&self) -> i32 {
        let n = self.occupant_lists_330.borrow().iter().fold(0u32, |a, l| a.wrapping_add(l.len().trunc::<u32>()));
        n.wrapping_add(self.occupants_2e8.borrow().len().trunc::<u32>()).cast_signed()
    }
    /// Collects the hospital buildings from both hospital occupant lists into the output vector, optionally filtered by the given ids.
    fn get_hospital_buildings(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>, ids: Option<&[u32]>) {
        for l in self.occupant_lists_330.borrow().iter() {
            Self::get_buildings(l, out_occupants, ids);
        }
        Self::get_buildings(&self.occupants_2e8.borrow(), out_occupants, ids);
    }
    /// The maximum EQ value is 200.
    fn get_max_eq(&self) -> i32 {
        0xc8
    }
    /// The maximum HQ value is 200.
    fn get_max_hq(&self) -> i32 {
        0xc8
    }
    /// Returns the global auto-budget flag for schools.
    fn get_global_auto_budget_for_schools(&self) -> bool {
        self.global_auto_budget_for_schools()
    }
    /// Sets the global auto-budget flag for schools.
    fn set_global_auto_budget_for_schools(&self, enabled: bool) {
        self.set_global_auto_budget_for_schools(enabled);
    }
    /// Returns the global auto-budget flag for hospitals.
    fn get_global_auto_budget_for_hospitals(&self) -> bool {
        self.global_auto_budget_for_hospitals()
    }
    /// Sets the global auto-budget flag for hospitals.
    fn set_global_auto_budget_for_hospitals(&self, enabled: bool) {
        self.set_global_auto_budget_for_hospitals(enabled);
    }
    /// Returns the occupant's auto-budget flag from its bool property; false when the property is absent.
    fn get_auto_budget(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let h = occupant
            .expect("occupant null (the original crashes)")
            .as_property_holder()
            .expect("AsPropertyHolder null (the original crashes)");
        let mut b = false;
        prop_bool(&*h, PROP_AUTO_BUDGET, &mut b);
        b
    }
    /// Stores the occupant's auto-budget flag as an unsigned-char property.
    fn set_auto_budget(&self, occupant: Option<&Rc<dyn OccupantInterface>>, auto_budget: bool) -> bool {
        let h = occupant
            .expect("occupant null (the original crashes)")
            .as_property_holder()
            .expect("AsPropertyHolder null (the original crashes)");
        ::av_lib::property::PropertyHelp::set_property_value_uint8(&*h, PROP_AUTO_BUDGET, u8::from(auto_budget)) & 0xff
            != 0
    }
    fn estimate_ideal_funding(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_percentage: &mut Percentage,
    ) -> bool {
        match self.estimate_ideal_funding_impl(occupant.expect("occupant null (the original crashes)")) {
            Some(p) => {
                *out_percentage = p;
                true
            }
            None => false,
        }
    }
    /// Intentionally empty: toggling tract tracking has no effect.
    fn toggle_tract_tracking(&self, _a0: i32, _a1: i32) {}
}

/// Oracle of card R5-O1-08a: the original runs the constructors, the `Object`, the tunables (spRM false without the exemplar) and
/// the products of the ordinances; the port is compared with the fixture.
// ---------------------------------------------------------------------------------------------
// Card R5-O1-08c: school/hospital coverage, served population, population change, history and strikes. The order and width of the
// float operations follow the machine code (all `ss`, except where the comment says `sd`).
use framework::message2::Message2 as _;

/// Name of the visual effect that a population change creates.
pub const BUZZARDS_EFFECT: &str = "buzzards";
/// Message type ID used to record history data.
pub const MSG_RECORD_HISTORY_DATA: u32 = <msg::RecordHistoryData as MessageId>::ID;
/// History series ID for average age, recorded after a population change.
pub const HISTORY_AVERAGE_AGE: u32 = 0x2a5e_7009;
/// Looks up the purpose in the budget (bool false: 0xca565486 with `health`; true:
/// 0xea5654b6 with `school`).
pub const PURPOSE_FALSE: u32 = 0xca56_5486;
pub const PURPOSE_TRUE: u32 = 0xea56_54b6;
/// Uint property that, when present, makes efficiency use a flat multiplier of funding instead of the curve.
pub const PROP_FLAT_EFFICIENCY: u32 = 0xeaa6_9f83;
/// Property IDs of the three curves used when the flag is true.
pub const CURVE_PROPS_TRUE: [u32; 3] = [0xc929_9662, 0xc92d_7ec0, 0xe921_a936];
pub const CURVE_PROPS_FALSE: [u32; 3] = [0xa92a_e3bd, 0xa92d_9fcd, 0x2921_a9cc];
/// Divisors used during population growth, indexed by whether the value is positive: 1.0 when not, 2.0 when it is.
const GROWTH_DIVISOR: [f32; 2] = [1.0, 2.0];

use framework::x86::cvttss2si as cvtt32;

use framework::x86::cvttss2si64 as cvtt64;

/// Evaluates the response curve at x by interpolating its stored points. A NaN input returns the last point's value.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    lib_curve(c).get_output_value(x)
}

/// The av_iface curve like the av_lib one (the same points), which the port's MapUtilities reads.
fn lib_curve(c: &ResponseCurve) -> ::av_lib::response_curve::ResponseCurve {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc
}

/// Funding source passed to the `_with` variants: supplies the occupant's funding percentages as (occupant, funding, funding2, `is_school`).
pub type FundingFn<'a> = &'a dyn Fn(&Rc<dyn OccupantInterface>, &mut Percentage, &mut Percentage, bool);

/// The x86 divss: 0/0 (an invalid operation without a NaN input) gives the indefinite NaN 0xffc00000; arm64 would give 0x7fc00000.
fn div_x86(a: f32, b: f32) -> f32 {
    let q = a / b;
    if q.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { q }
}

impl ResidentialSimulator {
    fn pop_grid(&self, i: usize) -> Rc<dyn SimGridInterface<u16>> {
        self.population_grids[i].borrow().clone().expect("population grid null (the original crashes)")
    }

    fn eq_grid(&self, i: usize) -> Rc<dyn SimGridInterface<f32>> {
        self.eq_grids[i].borrow().clone().expect("EQ grid null (the original crashes)")
    }

    fn hq_grid(&self, i: usize) -> Rc<dyn SimGridInterface<f32>> {
        self.hq_grids[i].borrow().clone().expect("HQ grid null (the original crashes)")
    }

    fn age_map(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.average_age_map.borrow().clone().expect("averageAgeMap null (the original crashes)")
    }

    /// Collects the tracts within an occupant's covered radius, centred on its lot (or on its position if it has no lot), and appends them to the list without clearing it. The radius is scaled by a fixed factor.
    pub fn get_covered_tract_list(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        radius: f32,
        width: f32,
        count_x: u32,
        count_z: u32,
        out: &mut Vec<GridPoint<u32>>,
    ) {
        let lm = ctx().lot_manager();
        let mut pos = [0f32; 3];
        match lm.get_occupant_lot(Some(occ)) {
            None => occ.get_position(&mut pos),
            Some(lot) => lot.get_center(&mut pos),
        }
        ::av_lib::map_utilities::MapUtilities::get_tracts_in_radius(
            pos[0],
            pos[2],
            radius * self.radius_scale(),
            width,
            count_x,
            count_z,
            out,
        );
    }

    /// Radius and capacity come from the occupant's properties; without either, nothing is marked. The position lookups are made but their results are unused.
    /// The effective radius is factor × radius. If it is above 0, each covered tract gets capacity / divisor (unsigned), written to the grid as u8, saturating at 255 when the high bits are set.
    /// A tract that is zero in this grid and in all earlier grids adds the three population grids into `total`.
    #[allow(clippy::too_many_arguments)]
    pub fn mark_building_coverage(
        &self,
        grids: &[Option<Rc<dyn SimGridInterface<u8>>>],
        index: i32,
        occ: &Rc<dyn OccupantInterface>,
        radius_prop: u32,
        factor: f32,
        capacity_prop: u32,
        divisor: u32,
        total: &mut i32,
    ) {
        let grid = grids[index.wrap::<usize>()].clone().expect("coverage grid null (the original crashes)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut radius = 0f32;
        if !prop_f32(&*holder, radius_prop, &mut radius) {
            return;
        }
        let mut capacity = 0u32;
        if !prop_u32(&*holder, capacity_prop, &mut capacity) {
            return;
        }
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        grid.get_one_over_tract_width_x();
        let radius = factor * radius;
        if !(radius > 0.0) {
            return;
        }
        let mut tracts = Vec::new();
        let width = grid.get_tract_width_x();
        let count_x = grid.get_tract_count_x();
        let count_z = grid.get_tract_count_z();
        self.get_covered_tract_list(occ, radius, width, count_x.cast_unsigned(), count_z.cast_unsigned(), &mut tracts);
        for p in &tracts {
            let (x, z) = (p.x.cast_signed(), p.y.cast_signed());
            let old = grid.get_tract_value(x, z);
            let v = (capacity / divisor).wrapping_add(u32::from(old));
            let nv = if v & 0xff00 > 0xff { 0xff } else { v.trunc::<u8>() };
            grid.set_tract_value(x, z, nv);
            if old != 0 {
                continue;
            }
            let covered = (0..index.max(0).wrap::<usize>()).any(|k| {
                grids[k].as_ref().expect("coverage grid null (the original crashes)").get_tract_value(x, z) != 0
            });
            if covered {
                continue;
            }
            let mut sum = 0i32;
            for i in 0..3 {
                sum = sum.wrapping_add(i32::from(self.pop_grid(i).get_tract_value(x, z)));
            }
            *total = total.wrapping_add(sum);
        }
    }

    /// Returns 0 if the radius is not positive. Starts from the occupant's tract in population grid 0; for each covered tract with a nonzero grid value, computes the distance as a percentage of the radius using wrapping unsigned arithmetic, then the distance and age factors (percent / 100) multiplied by the ordinance factors.
    /// For each wealth level, adds ((capacity / divisor) / grid × population) × age factor × (wealth curve / 100) × distance factor. The result is rounded to the nearest integer. The last parameter is unused.
    #[allow(clippy::too_many_arguments)]
    pub fn get_population_served(
        &self,
        occ: &dyn OccupantInterface,
        radius: f32,
        capacity: u32,
        age_curve: &ResponseCurve,
        wealth_curve: &ResponseCurve,
        distance_curve: &ResponseCurve,
        effects: &[OrdinanceEffects],
        grid: &dyn SimGridInterface<u8>,
        divisor: u32,
        tracts: &[GridPoint<u32>],
        unused: Option<&Rc<dyn SimGridInterface<f32>>>,
    ) -> u32 {
        let served = self.population_served(
            occ,
            radius,
            capacity,
            age_curve,
            wealth_curve,
            distance_curve,
            effects,
            grid,
            divisor,
            tracts,
            unused,
        );
        let event = crate::sim_trace::ResidentialEvent::PopulationServed {
            occupant: occ,
            radius,
            capacity,
            divisor,
            tracts: tracts.len(),
            served,
        };
        crate::sim_trace::residential(self, &event);
        served
    }

    /// The count of [`Self::get_population_served`].
    #[allow(clippy::too_many_arguments)]
    fn population_served(
        &self,
        occ: &dyn OccupantInterface,
        radius: f32,
        capacity: u32,
        age_curve: &ResponseCurve,
        wealth_curve: &ResponseCurve,
        distance_curve: &ResponseCurve,
        effects: &[OrdinanceEffects],
        grid: &dyn SimGridInterface<u8>,
        divisor: u32,
        tracts: &[GridPoint<u32>],
        _unused: Option<&Rc<dyn SimGridInterface<f32>>>,
    ) -> u32 {
        let per = capacity / divisor;
        if 0.0 >= radius {
            return 0;
        }
        let mut total = 0f32;
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (mut tx, mut tz) = (0i32, 0i32);
        self.pop_grid(0).position_to_tract(pos[0], pos[2], &mut tx, &mut tz);
        let fper = per.to_f32_lossy();
        for p in tracts {
            let (x, z) = (p.x, p.y);
            if grid.get_tract_value(x.cast_signed(), z.cast_signed()) == 0 {
                continue;
            }
            let dx = (tx.cast_unsigned()).wrapping_sub(x);
            let dz = (tz.cast_unsigned()).wrapping_sub(z);
            let fdx = dx.to_f32_lossy();
            let d2 = dz.wrapping_mul(dz).to_f32_lossy() + fdx * fdx;
            let dist = d2.sqrt() / radius * 100.0;
            let o_dist = curve_output(distance_curve, dist);
            let age = f32::from(self.age_map().get_tract_value(x.cast_signed(), z.cast_signed()));
            let o_age = curve_output(age_curve, age);
            let mut f_dist = o_dist / 100.0;
            let mut f_age = o_age / 100.0;
            for e in effects {
                let e_dist = curve_output(&e.curve_8, dist);
                let e_age = curve_output(&e.curve_30, age);
                f_dist *= e_dist / 100.0;
                f_age *= e_age / 100.0;
            }
            for i in 0..3usize {
                let pop = f32::from(self.pop_grid(i).get_tract_value(x.cast_signed(), z.cast_signed()));
                let d = f32::from(grid.get_tract_value(x.cast_signed(), z.cast_signed()));
                let t = fper / d * pop;
                let w = curve_output(wealth_curve, i.to_f32_lossy()) / 100.0;
                total += t * f_age * w * f_dist;
            }
        }
        (total + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000)
    }

    /// Does not use self. The occupant is always treated as a property holder. An empty type list applies to every occupant; otherwise the effect applies when one of the occupant's values for the property is in the list.
    pub fn does_ordinance_affect_occupant(occ: &dyn OccupantInterface, e: &OrdinanceEffects, prop: u32) -> bool {
        let holder = occ.as_property_holder();
        if e.list_50.is_empty() {
            return true;
        }
        let holder = holder.expect("AsPropertyHolder null (the original crashes)");
        let Some(p) = holder.get_property(prop) else { return false };
        let v = p.get_property_value();
        if v.get_count() == 0 {
            return false;
        }
        v.uint32_values().iter().any(|val| e.list_50.contains(val))
    }

    /// Does not use self. Clears the output and copies, in order, the effects that affect the occupant.
    pub fn get_ordinance_effect_list_for_occupant(
        occ: &dyn OccupantInterface,
        prop: u32,
        list: &[OrdinanceEffects],
        out: &mut Vec<OrdinanceEffects>,
    ) {
        out.clear();
        for e in list {
            if Self::does_ordinance_affect_occupant(occ, e, prop) {
                out.push(e.clone());
            }
        }
    }

    /// Does not use self, the occupant or the id. Clears both output lists and copies the two curves of each effect.
    pub fn get_ordinance_curve_lists_for_occupant(
        _occ: Option<&Rc<dyn OccupantInterface>>,
        _prop: u32,
        list: &[OrdinanceEffects],
        out_a: &mut Vec<ResponseCurve>,
        out_b: &mut Vec<ResponseCurve>,
    ) {
        out_a.clear();
        out_b.clear();
        for e in list {
            out_a.push(e.curve_8.clone());
            out_b.push(e.curve_30.clone());
        }
    }

    /// Applies one population update for the tract at (x, z): builds the population maps of the three developers, applies pollution to the three curves, and removes EQ/HQ by wealth. Once per call, vultures are drawn (2 draws).
    /// New population arrivals get the EQ/HQ adjustment. Then the average age is updated (December adds 1), the life expectancy ceiling is applied, and the totals are accumulated by age band.
    pub fn do_population_change(&self, t: &PopulationTunableValues, x: u32, z: u32) {
        crate::sim_trace::residential(self, &crate::sim_trace::ResidentialEvent::PopulationChangeBegin { x, z });
        self.population_change(t, x, z);
        crate::sim_trace::residential(self, &crate::sim_trace::ResidentialEvent::PopulationChangeEnd { x, z });
    }

    /// The update of [`Self::do_population_change`].
    fn population_change(&self, t: &PopulationTunableValues, x: u32, z: u32) {
        let dev = |i: usize| {
            let d = self.developers[i].borrow().clone().expect("desenvolvedor null (the original crashes)");
            d.get_population_map().expect("GetPopulationMap null (the original crashes)")
        };
        let d0 = dev(0);
        let d1 = dev(1);
        let d2 = dev(2);
        let tsz = self.pop_grid(0).get_tract_size().cast_unsigned();
        let base = t.hq_loss_base;
        let cx = tsz.wrapping_mul(x);
        let cz = tsz.wrapping_mul(z);
        let p = self.get_pollution_tract_value(PollutionSimulator_PollutionType(0), cx, cz, tsz).trunc::<u8>();
        let o0 = curve_output(&t.curve_40, f32::from(p));
        let p = self.get_pollution_tract_value(PollutionSimulator_PollutionType(1), cx, cz, tsz).trunc::<u8>();
        let o1 = curve_output(&t.curve_60, f32::from(p));
        let p = self.get_pollution_tract_value(PollutionSimulator_PollutionType(2), cx, cz, tsz).trunc::<u8>();
        let o2 = curve_output(&t.curve_80, f32::from(p));
        let hq_loss = base + o0 + o1 + o2;
        let (xi, zi) = (x.cast_signed(), z.cast_signed());
        let (fx, fz) = (xi.to_f32_lossy(), zi.to_f32_lossy());
        let mut buzzards = false;
        for i in 0..3usize {
            let eq = self.eq_grid(i);
            let v = eq.get_tract_value(xi, zi) - t.eq_loss;
            let v = if 0.0 > v { 0.0 } else { v };
            eq.set_tract_value(xi, zi, v);
            let hq = self.hq_grid(i);
            let h = hq.get_tract_value(xi, zi) - hq_loss;
            let h = if 0.0 > h { 0.0 } else { h };
            hq.set_tract_value(xi, zi, h);
            if buzzards || !(t.buzzard_hq_threshold > h) || self.pop_grid(i).get_tract_value(xi, zi) == 0 {
                continue;
            }
            let r = self.random_mut().random_double_range_uniform(0.0, 100.0);
            if !(f64::from(t.buzzard_chance) > r) {
                continue;
            }
            let em = ctx().effects_manager();
            let mut effect: Option<Rc<dyn VisualEffectInterface>> = None;
            em.create_visual_effect_by_name(BUZZARDS_EFFECT, &mut effect);
            let Some(effect) = effect else { continue };
            let wx0 = eq.get_tract_width_x();
            let wx1 = eq.get_tract_width_x();
            let wz0 = eq.get_tract_width_z();
            let wz1 = eq.get_tract_width_z();
            let px = wx1 * 0.5 + wx0 * fx;
            let pz = wz1 * 0.5 + wz0 * fz;
            let terrain = ctx().terrain();
            let alt = terrain.get_altitude(px, pz);
            let hi = f64::from(t.buzzard_altitude_range);
            let lo = f64::from(-t.buzzard_altitude_range);
            let r = self.random_mut().random_double_range_uniform(lo, hi);
            // Computes the buzzard height in double precision and narrows the result back to f32.
            let py = (r + f64::from(alt + t.buzzard_altitude_offset)).to_f32_lossy();
            let make_vec3 = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
            let tr = Transform {
                generation: 1,
                flags: 1,
                rot: Matrix3 { rows: [make_vec3(1.0, 0.0, 0.0), make_vec3(0.0, 1.0, 0.0), make_vec3(0.0, 0.0, 1.0)] },
                trans_scale: [px, py, pz, 1.0],
            };
            effect.set_source_transform(&tr);
            effect.start(VisualEffectTransitionType(0));
            buzzards = true;
        }

        let n = [
            d0.get_tract_value(xi, zi).cast_unsigned(),
            d1.get_tract_value(xi, zi).cast_unsigned(),
            d2.get_tract_value(xi, zi).cast_unsigned(),
        ];
        let mut old = [0u16; 3];
        let mut diff = [0i16; 3];
        let mut sum = 0u32;
        let mut grew = false;
        let add_eq = [t.eq_gain_wealth1, t.eq_gain_wealth2, t.eq_gain_wealth3];
        let add_hq = [t.hq_gain_wealth1, t.hq_gain_wealth2, t.hq_gain_wealth3];
        for i in 0..3usize {
            let g = self.pop_grid(i);
            let o = g.get_tract_value(xi, zi);
            old[i] = o;
            g.set_tract_value(xi, zi, n[i]);
            self.set_new_population(self.new_population().wrapping_add(u32::from(n[i])));
            let eq = self.eq_grid(i);
            let hq = self.hq_grid(i);
            if n[i] > o {
                let d = i32::from(n[i]).wrapping_sub(i32::from(o)).trunc::<i16>();
                diff[i] = d;
                let of = f32::from(o);
                let df = i32::from(d).to_f32_lossy();
                let nf = i32::from(n[i]).to_f32_lossy();
                let ev = eq.get_tract_value(xi, zi);
                let a = (add_eq[i] + ev) / GROWTH_DIVISOR[usize::from(ev > 0.0)];
                let v = (a * df + ev * of) / nf;
                eq.set_tract_value(xi, zi, if 200.0 < v { 200.0 } else { v });
                let hv = hq.get_tract_value(xi, zi);
                let a = (add_hq[i] + hv) / GROWTH_DIVISOR[usize::from(hv > 0.0)];
                let v = (a * df + of * hv) / nf;
                grew = true;
                hq.set_tract_value(xi, zi, if 200.0 < v { 200.0 } else { v });
            } else {
                diff[i] = 0;
                if n[i] == 0 {
                    eq.set_tract_value(xi, zi, 0.0);
                    hq.set_tract_value(xi, zi, 0.0);
                }
            }
            sum = sum.wrapping_add(u32::from(n[i]));
        }

        let age = self.age_map().get_tract_value(xi, zi);
        let age1: i32 = if sum == 0 {
            0
        } else {
            let sim = ctx().simulator();
            let mut month = 0i32;
            sim.get_sim_date_fields(None, Some(&mut month), None, None, None);
            i32::from(age.wrapping_add(u8::from(month == 12)))
        };
        let mut new_age: i32 = if grew {
            let total = i32::from(n[0]) + i32::from(n[1]) + i32::from(n[2]);
            if total == 0 {
                0
            } else {
                let s = (i32::from(old[0]) + i32::from(old[1]) + i32::from(old[2])).wrapping_mul(age1);
                let s = i32::from(diff[0]).wrapping_mul(i32::from(t.new_age_wealth1)).wrapping_add(s);
                let s = i32::from(diff[1]).wrapping_mul(i32::from(t.new_age_wealth2)).wrapping_add(s);
                let s = i32::from(diff[2]).wrapping_mul(i32::from(t.new_age_wealth3)).wrapping_add(s);
                s / total
            }
        } else {
            age1
        };
        let ts1 = self.pop_grid(0).get_tract_size().cast_unsigned();
        let ts2 = self.pop_grid(0).get_tract_size().cast_unsigned();
        let le = i32::from(
            ResidentialSimulatorInterface::get_cell_life_expectancy(self, ts1.wrapping_mul(x), ts2.wrapping_mul(z))
                .trunc::<u8>(),
        );
        if new_age > le {
            new_age = i32::from(t.reset_age);
            for i in 0..3usize {
                let eq = self.eq_grid(i);
                let v = eq.get_tract_value(xi, zi) * t.eq_keep_factor.0;
                eq.set_tract_value(xi, zi, v);
                let hq = self.hq_grid(i);
                let v = hq.get_tract_value(xi, zi) * t.hq_keep_factor.0;
                hq.set_tract_value(xi, zi, v);
            }
        }
        self.age_map().set_tract_value(xi, zi, new_age.trunc::<u8>());
        let add = i64::from(sum.wrapping_mul(le.cast_unsigned()).cast_signed()).cast_unsigned();
        self.set_age_sum(self.age_sum().wrapping_add(add));
        let k = new_age.wrapping_sub(20) / 3;
        let k = if k.cast_unsigned() >= 19 { 19 } else { k.wrap::<usize>() };
        for i in 0..3usize {
            let pop = self.pop_grid(i).get_tract_value(xi, zi);
            let ev = self.eq_grid(i).get_tract_value(xi, zi);
            let mut acc = self.opaque_360_mut();
            acc[k] = acc[k].wrapping_add(u32::from(pop));
            acc[20 + k] =
                acc[20 + k].wrapping_add((cvtt64(ev).trunc::<i32>().cast_unsigned()).wrapping_mul(u32::from(pop)));
        }
    }

    /// Does nothing without a server; otherwise sends a history-data message carrying id and value.
    pub fn record_history_data(&self, id: u32, value: u32) {
        let Some(ms2) = self.ms2.borrow().clone() else { return };
        ms2.send(&msg::RecordHistoryData { history_id: id, value: value.cast_signed() });
    }

    /// Sets the population count from the working count and computes the average age.
    /// Computes the ratio of the age-band accumulators, then for each curve sums the truncated weighted values and the average weighted by that ratio.
    pub fn post_population_change(&self) {
        let n = self.new_population();
        self.set_population(n);
        let avg =
            if n == 0 { 0 } else { (self.age_sum() / (i64::from(n.cast_signed()).cast_unsigned())).trunc::<u32>() };
        self.record_history_data(HISTORY_AVERAGE_AGE, avg);
        let acc = *self.opaque_360_ref();
        let mut ratio = [0f32; 20];
        for i in 0..20 {
            ratio[i] = if acc[i] == 0 { 0.0 } else { acc[20 + i].to_f32_lossy() / acc[i].to_f32_lossy() };
        }
        for c in 0..9u32 {
            let curve = self.curves_400_ref()[c as usize].clone();
            let mut count = 0i32;
            let mut weighted = 0i32;
            let mut input = 21i32;
            for j in 0..20 {
                if acc[j] != 0 {
                    let out = curve_output(&curve, input.to_f32_lossy());
                    let t = cvtt32(acc[j].to_f32_lossy() * out / 100.0);
                    count = count.wrapping_add(t);
                    weighted = cvtt32(weighted.to_f32_lossy() + t.to_f32_lossy() * ratio[j]);
                }
                input += 3;
            }
            let id = HISTORY_A.wrapping_add(c);
            self.record_history_data(id, count.cast_unsigned());
            let mean = if count > 0 { weighted / count } else { 0 };
            self.record_history_data(id.wrapping_add(0x1f), mean.cast_unsigned());
        }
    }

    /// Does not use self. Each curve is read from the property holder's property; if absent, the flat curve {(0, 100), (100, 100)} is used.
    pub fn get_property_holder_curve_data(
        holder: &dyn PropertyHolderInterface,
        c1: &mut ResponseCurve,
        c2: &mut ResponseCurve,
        c3: &mut ResponseCurve,
        is_school: bool,
    ) {
        let def = [GridPoint { x: 0.0f32, y: 100.0 }, GridPoint { x: 100.0, y: 100.0 }];
        let ids = if is_school { CURVE_PROPS_TRUE } else { CURVE_PROPS_FALSE };
        for (c, id) in [c1, c2, c3].into_iter().zip(ids) {
            match holder.get_property(id) {
                None => {
                    c.set_response_curve_data(&def);
                }
                Some(p) => {
                    c.set_response_curve_data_from_property(Some(&*p));
                }
            }
        }
    }

    /// Both outputs start at 1.0 and stay so without a budget item. Otherwise the first is funding × the flat-efficiency multiplier if `!skip_prop` and that property is present, or else curve(funding × 100) × 0.01.
    /// The second output is curve2(funding2 × 100) × 0.01.
    pub fn get_occupant_efficiency_ratings(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        a: &mut Percentage,
        b: &mut Percentage,
        school: bool,
        skip_prop: bool,
    ) {
        self.get_occupant_efficiency_ratings_with(occ, a, b, school, skip_prop, &|o, p1, p2, s| {
            ResidentialSimulatorInterface::get_occupant_funding_percentages(self, Some(o), p1, p2, s);
        });
    }

    /// Variant of `get_occupant_efficiency_ratings` that takes the funding source as a parameter, so tests can inject funding.
    pub fn get_occupant_efficiency_ratings_with(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        a: &mut Percentage,
        b: &mut Percentage,
        school: bool,
        skip_prop: bool,
        funding: FundingFn,
    ) {
        a.0 = 1.0;
        b.0 = 1.0;
        let mut p1 = Percentage(0.0);
        let mut p2 = Percentage(0.0);
        let mut item = BudgetSimulator_BudgetItem::default();
        funding(occ, &mut p1, &mut p2, school);
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        let holder = occ.as_property_holder();
        let (purpose, dept) = if school { (PURPOSE_TRUE, &self.school) } else { (PURPOSE_FALSE, &self.health) };
        if !bs.get_budget_item_for_purpose(holder.as_ref(), purpose, &mut item) {
            return;
        }
        let d = dept.borrow();
        let mut flat = 0u32;
        let use_flat = !skip_prop
            && {
                let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                prop_u32(&*h, PROP_FLAT_EFFICIENCY, &mut flat)
            }
            && flat != 0;
        a.0 = if use_flat { d.flat_efficiency * p1.0 } else { curve_output(&d.curve_18, p1.0 * 100.0) * 0.01 };
        b.0 = curve_output(&d.curve_58, p2.0 * 100.0) * 0.01;
    }

    /// Zeroes the coverage grid. The ordinance list parameter is not read. For each occupant: computes efficiency, the product of ordinance factors, and marks coverage with divisor ids[index] and the total chosen by the flag.
    pub fn update_coverage_map(
        &self,
        grids: &[Option<Rc<dyn SimGridInterface<u8>>>],
        index: i32,
        occupants: &[Rc<dyn OccupantInterface>],
        _effects: &[OrdinanceEffects],
        school: bool,
    ) {
        grids[index.wrap::<usize>()].as_ref().expect("coverage grid null (the original crashes)").set_tract_values(0);
        let mut pa = Percentage(0.0);
        let mut pb = Percentage(0.0);
        let (list, ids, p_eff, p_radius, p_cap) = if school {
            (
                self.ordinance_effects_2b8_ref().clone(),
                self.ids_528_ref().clone(),
                (-1_456_632_256i32).cast_unsigned(),
                1_763_394_227u32,
                (-1_994_259_429i32).cast_unsigned(),
            )
        } else {
            (
                self.ordinance_effects_2a0_ref().clone(),
                self.ids_540_ref().clone(),
                690_851_739u32,
                152_781_474u32,
                1_763_836_949u32,
            )
        };
        let divisor = ids[index.wrap::<usize>()];
        let total_cell = if school { &self.school_coverage_total } else { &self.hospital_coverage_total };
        let mut effects = Vec::new();
        for occ in occupants {
            self.get_occupant_efficiency_ratings(occ, &mut pa, &mut pb, school, false);
            effects.clear();
            Self::get_ordinance_effect_list_for_occupant(&**occ, p_eff, &list, &mut effects);
            let mut m = 1.0f32;
            for e in &effects {
                m *= e.radius_factor;
            }
            let factor = m * pb.0;
            let mut total = total_cell.get().cast_signed();
            self.mark_building_coverage(grids, index, occ, p_radius, factor, p_cap, divisor, &mut total);
            total_cell.set(total.cast_unsigned());
        }
        crate::sim_trace::residential(
            self,
            &crate::sim_trace::ResidentialEvent::CoverageUpdated { grids, index, school },
        );
    }

    /// Returns the occupant's funding. With a budget item, returns curve(funding × 100) × 0.01.
    pub fn get_base_staff_efficiency(&self, occ: &Rc<dyn OccupantInterface>, school: bool) -> f32 {
        self.get_base_staff_efficiency_with(occ, school, &|o, p1, p2, s| {
            ResidentialSimulatorInterface::get_occupant_funding_percentages(self, Some(o), p1, p2, s);
        })
    }

    /// Variant of `get_base_staff_efficiency` that takes the funding source as a parameter.
    pub fn get_base_staff_efficiency_with(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        school: bool,
        funding: FundingFn,
    ) -> f32 {
        let mut p1 = Percentage(0.0);
        let mut p2 = Percentage(0.0);
        let mut item = BudgetSimulator_BudgetItem::default();
        funding(occ, &mut p1, &mut p2, school);
        let funding = p1.0;
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        let holder = occ.as_property_holder();
        let (purpose, dept) = if school { (PURPOSE_TRUE, &self.school) } else { (PURPOSE_FALSE, &self.health) };
        if !bs.get_budget_item_for_purpose(holder.as_ref(), purpose, &mut item) {
            return funding;
        }
        let out = curve_output(&dept.borrow().curve_18, p1.0 * 100.0);
        out * 0.01
    }

    /// Without a radius, the three outputs are 0. Otherwise computes efficiencies, the occupant's curves and ordinance factors, then the effective radius, covered tracts, capacity, and served population.
    /// Writes the ratio cap × factor × base / served to the occupant and the grade cap × factor × funding / served, spread per tract as min(1, (cap/div) × grade / coverage + old × (coverage − 1)). With radius > 0, adds radius effects per wealth level.
    /// The position-to-cell result is discarded.
    #[allow(clippy::too_many_arguments)]
    pub fn compute_occupant_grade(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        coverage: &dyn SimGridInterface<u8>,
        divisor: u32,
        grade: &dyn SimGridInterface<f32>,
        grade_maps: &[Option<Rc<dyn SimGridInterface<f32>>>],
        max_value: f32,
        school: bool,
        total: &mut f32,
    ) {
        self.compute_occupant_grade_with(
            occ,
            coverage,
            divisor,
            grade,
            grade_maps,
            max_value,
            school,
            total,
            &|o, a, b, s| {
                ResidentialSimulatorInterface::get_occupant_funding_percentages(self, Some(o), a, b, s);
            },
        );
    }

    /// Variant of `compute_occupant_grade` that takes the funding source as a parameter. Keeps the operations in a fixed order and precision.
    #[allow(clippy::too_many_arguments)]
    pub fn compute_occupant_grade_with(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        coverage: &dyn SimGridInterface<u8>,
        divisor: u32,
        grade: &dyn SimGridInterface<f32>,
        grade_maps: &[Option<Rc<dyn SimGridInterface<f32>>>],
        max_value: f32,
        school: bool,
        total: &mut f32,
        funding: FundingFn,
    ) {
        crate::sim_trace::residential(self, &crate::sim_trace::ResidentialEvent::GradeBegin { grade, total: *total });
        self.occupant_grade(occ, coverage, divisor, grade, grade_maps, max_value, school, total, funding);
        let event = crate::sim_trace::ResidentialEvent::GradeEnd {
            occupant: &**occ,
            divisor,
            max_value,
            school,
            total: *total,
            grade,
            maps: grade_maps,
        };
        crate::sim_trace::residential(self, &event);
    }

    /// The grade of [`Self::compute_occupant_grade_with`].
    #[allow(clippy::too_many_arguments)]
    fn occupant_grade(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        coverage: &dyn SimGridInterface<u8>,
        divisor: u32,
        grade: &dyn SimGridInterface<f32>,
        grade_maps: &[Option<Rc<dyn SimGridInterface<f32>>>],
        max_value: f32,
        school: bool,
        total: &mut f32,
        funding: FundingFn,
    ) {
        // The property IDs and ordinance lists for each side (school or not).
        let (list, p_eff, p_radius, p_cap, p_mult, p_served, p_grade_cap, p_ratio, p_ratio1) = if school {
            (
                self.ordinance_effects_2b8_ref().clone(),
                0xa92d_8e40u32,
                0x691b_42b3u32,
                0x8922_041bu32,
                0xa92a_e446u32,
                0x0922_0161u32,
                0xe924_4b2eu32,
                0x2924_53c5u32,
                0x2a97_6c20u32,
            )
        } else {
            (
                self.ordinance_effects_2a0_ref().clone(),
                0x292d_8f9b,
                0x091b_42a2,
                0x6922_0415,
                0xc929_9659,
                0xc922_015c,
                0x4924_4b21,
                0x0924_53cb,
                0xaa97_6be7,
            )
        };
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let holder2 = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut radius = 0f32;
        let (served, grade_cap, ratio) = if prop_f32(&*holder2, p_radius, &mut radius) {
            let mut pa = Percentage(0.0);
            let mut pb = Percentage(0.0);
            self.get_occupant_efficiency_ratings_with(occ, &mut pa, &mut pb, school, false, funding);
            let base = self.get_base_staff_efficiency_with(occ, school, funding);
            let mut c_age = ResponseCurve::new();
            let mut c_wealth = ResponseCurve::new();
            let mut c_dist = ResponseCurve::new();
            Self::get_property_holder_curve_data(&*holder, &mut c_age, &mut c_wealth, &mut c_dist, school);
            let mut effects = Vec::new();
            Self::get_ordinance_effect_list_for_occupant(&**occ, p_eff, &list, &mut effects);
            let (mut prod0, mut prod2c, mut prod28) = (1.0f32, 1.0f32, 1.0f32);
            for e in &effects {
                prod0 *= e.radius_factor;
                prod2c *= e.capacity_factor;
                prod28 *= e.factor_28;
            }
            let radius = prod0 * pb.0 * radius;
            let mut tracts = Vec::new();
            let pop0 = self.pop_grid(0);
            let width = pop0.get_tract_width_x();
            let count_x = pop0.get_tract_count_x();
            let count_z = pop0.get_tract_count_z();
            self.get_covered_tract_list(
                occ,
                radius,
                width,
                count_x.cast_unsigned(),
                count_z.cast_unsigned(),
                &mut tracts,
            );
            // Unlike the original game, which continues with leftover stack data (-0x64) when the
            // property is missing, this starts from 0.
            let mut cap = 0u32;
            prop_u32(&*holder, p_cap, &mut cap);
            // Community fix B0426 (live gameplay): the Opera House's capacity.
            let cap = occupant_school_capacity(&**occ, p_cap, cap);
            let served = self.get_population_served(
                &**occ, radius, cap, &c_age, &c_wealth, &c_dist, &effects, coverage, divisor, &tracts, None,
            );
            // Truncates the float to a 64-bit integer, then keeps the low 32 bits.
            let staff = cvtt64(cap.to_f32_lossy() * prod2c * base).trunc::<u32>();
            let r1 = if staff == 0 {
                0.0
            } else if served == 0 {
                1.0
            } else {
                staff.to_f32_lossy() / served.to_f32_lossy()
            };
            ::av_lib::property::PropertyHelp::set_property_value_float32(
                &*holder,
                p_ratio1,
                if 1.0 < r1 { 1.0 } else { r1 },
            );
            let grade_cap = cvtt64(cap.to_f32_lossy() * prod2c * pa.0).trunc::<u32>();
            let r = if grade_cap == 0 {
                0.0
            } else if served == 0 {
                1.0
            } else {
                grade_cap.to_f32_lossy() / served.to_f32_lossy()
            };
            let ratio = if r > 1.0 { 1.0 } else { r };
            let per = cap / divisor;
            if !tracts.is_empty() {
                let val = per.to_f32_lossy() * ratio;
                for p in &tracts {
                    let (x, z) = (p.x.cast_signed(), p.y.cast_signed());
                    let v = coverage.get_tract_value(x, z);
                    let mut prev = 0f32;
                    if v >= 2 {
                        prev = grade.get_tract_value(x, z) * (u32::from(v) - 1).to_f32_lossy();
                    }
                    let n = div_x86(val, i32::from(v).to_f32_lossy()) + prev;
                    grade.set_tract_value(x, z, if 1.0 < n { 1.0 } else { n });
                }
            }
            let mut mult = 1.0f32;
            prop_f32(&*holder, p_mult, &mut mult);
            let lm = ctx().lot_manager();
            let mut pos = [0f32; 3];
            match lm.get_occupant_lot(Some(occ)) {
                Some(lot) => lot.get_center(&mut pos),
                None => occ.get_position(&mut pos),
            }
            let city = ctx().city();
            let (mut cell_x, mut cell_z) = (0i32, 0i32);
            city.position_to_cell(pos[0], pos[2], &mut cell_x, &mut cell_z);
            if radius > 0.0 {
                let mut dist_curves = Vec::new();
                let mut age_curves = Vec::new();
                Self::get_ordinance_curve_lists_for_occupant(None, 0, &effects, &mut dist_curves, &mut age_curves);
                age_curves.push(c_age.clone());
                dist_curves.push(c_dist.clone());
                let age_curves: Vec<_> = age_curves.iter().map(lib_curve).collect();
                let dist_curves: Vec<_> = dist_curves.iter().map(lib_curve).collect();
                let age_map = self.average_age_map.borrow().clone();
                #[allow(
                    clippy::needless_range_loop,
                    reason = "the count is the three grades and the index is also the curve input"
                )]
                for i in 0..3usize {
                    let w = curve_output(&c_wealth, i.to_f32_lossy()) * 0.01;
                    let magnitude = mult * ratio * prod28 * w;
                    let gm = grade_maps[i].clone().expect("grade grid null (the original crashes)");
                    ::av_lib::map_utilities::MapUtilities::add_radius_effect_with_curves(
                        age_map.as_deref(),
                        &*gm,
                        &age_curves,
                        pos[0],
                        pos[2],
                        radius * self.radius_scale(),
                        &dist_curves,
                        magnitude,
                        max_value,
                        per.cast_signed(),
                        coverage,
                        &*self.pop_grid(i),
                        total,
                    );
                }
            }
            (served, grade_cap, ratio)
        } else {
            (0u32, 0u32, 0f32)
        };
        ::av_lib::property::PropertyHelp::set_property_value_uint32(&*holder, p_served, served);
        ::av_lib::property::PropertyHelp::set_property_value_uint32(&*holder, p_grade_cap, grade_cap);
        ::av_lib::property::PropertyHelp::set_property_value_float32(&*holder, p_ratio, ratio);
    }

    /// Returns false if the department is already on strike. Otherwise marks it as striking, records the current day number, and posts a strike-start message carrying the occupant (flag 1) to the message system.
    pub fn begin_strike(&self, d: &mut DepartmentData, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if d.on_strike {
            return false;
        }
        d.on_strike = true;
        let city = self.city.borrow().clone().expect("+0x28 null (the original crashes)");
        let sim = city.get_simulator().expect("GetSimulator null (the original crashes)");
        let date = sim.get_sim_date().expect("GetSimDate null (the original crashes)");
        d.strike_start_day = date.day_number().cast_signed();
        // The type is the department's (0x077accd2 health, 0x077accd0 school), runtime, and no
        // catalog message has this payload (the occupant in the Object slot, data2): set_unknown.
        let msg = framework::message2::StandardMessage::new();
        msg.set_type(d.strike_message_type);
        msg.set_data(1, occ.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64));
        msg.set_unknown(occ.map(|o| av_iface::occupant_handle(o.clone())));
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original crashes)");
        msg.set_data(2, 1);
        let msg: MessageRef = msg;
        ms2.message_post(&msg, false);
        true
    }

    /// Returns false if the department is not on strike. Otherwise clears the strike flag and start day, and posts an end-of-strike message with data2 = 0 and data3 = `reason`.
    pub fn end_strike(&self, d: &mut DepartmentData, reason: u32) -> bool {
        if !d.on_strike {
            return false;
        }
        d.on_strike = false;
        d.strike_start_day = 0;
        let msg = framework::message2::StandardMessage::new();
        msg.set_type(d.strike_message_type);
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original crashes)");
        msg.set_data(2, 0);
        msg.set_data(3, u64::from(reason));
        let msg: MessageRef = msg;
        ms2.message_post(&msg, false);
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Ficha R5-O1-08d: greves (UpdateStrikingState, DoMonthlyStrikeCheck) e a máquina de estados
// diária (DoDailySimulation).

/// Property holding the day an occupant began striking (0 means not striking). It shares its id with the flat-efficiency property.
pub const PROP_STRIKE_START_DAY: u32 = PROP_FLAT_EFFICIENCY;
/// Message kind for health strikes, stored in the department data's message slot when striking state is updated.
pub const MSG_HEALTH_STRIKE: u32 = <msg::HealthStrike as MessageId>::ID;
/// Occupant group name for health strikers.
pub const K_HEALTH_STRIKER_GROUP: &str = "striking_health";
/// Occupant group name for education strikers.
pub const K_EDUCATION_STRIKER_GROUP: &str = "striking_education";
/// Occupant group ids that count as schools (7 entries); the hospital list has 3 entries.
pub const SCHOOL_OCCUPANT_GROUPS: [u32; 7] = [0x150f, 0x1510, 0x1514, 0x1504, 0x1505, 0x1506, 0x151b];
pub const HOSPITAL_OCCUPANT_GROUPS: [u32; 3] = [0x1512, 0x1513, 0x151c];
/// `DoDailySimulation`, estado 0: os argumentos de `DoMonthlyStrikeCheck` (propriedade da verba,
/// propriedade da chance de greve, grupo do ocupante) da escola e da saúde.
pub const SCHOOL_STRIKE_ARGS: (u32, u32, u32) = (0x2a97_6c20, 0x2924_53c5, 0x1a03);
pub const HEALTH_STRIKE_ARGS: (u32, u32, u32) = (0xaa97_6be7, 0x0924_53cb, 0x1a02);
/// `DoDailySimulation`, states 6 and 8: the occupant's automatic-budget bool property.
pub const PROP_AUTO_BUDGET: u32 = 0x6c05_fc4d;
/// States 13 to 15 of the daily simulation: the grid instance `grid_640`.
pub const PROXIMITY_DISTANCE_GRID_ID: u32 = 0x49b9_e602;
/// State 9 of the daily simulation: the history series (EQ, HQ, population, and the ratios per
/// inhabitant × 1000).
pub const HISTORY_GLOBAL_EQ: u32 = 0xaa1a_2864;
pub const HISTORY_GLOBAL_HQ: u32 = 0xaa1a_2866;
pub const HISTORY_POPULATION: u32 = 0xaa1a_2cca;
/// Ceiling for occupant grades when they are computed.
const K_MAX_GRADE: f32 = 200.0;

/// `DoDailySimulation(unsigned int)::sTimerHistoryProximityLow/Medium/High` e
/// `sTimerHistoryPopulationChange` (estáticos com guard: o u64 1024).
pub static TIMER_HISTORY_PROXIMITY: [crate::land_value_simulator::TimerHistory; 3] = [
    crate::land_value_simulator::TimerHistory {
        interval: std::sync::atomic::AtomicI32::new(1024),
        trend: std::sync::atomic::AtomicI32::new(0),
    },
    crate::land_value_simulator::TimerHistory {
        interval: std::sync::atomic::AtomicI32::new(1024),
        trend: std::sync::atomic::AtomicI32::new(0),
    },
    crate::land_value_simulator::TimerHistory {
        interval: std::sync::atomic::AtomicI32::new(1024),
        trend: std::sync::atomic::AtomicI32::new(0),
    },
];
pub static TIMER_HISTORY_POPULATION_CHANGE: crate::land_value_simulator::TimerHistory =
    crate::land_value_simulator::TimerHistory {
        interval: std::sync::atomic::AtomicI32::new(1024),
        trend: std::sync::atomic::AtomicI32::new(0),
    };

/// The limit timer's milliseconds-to-cycles coefficient, shared by every limit timer: 1.0 until
/// the simulator calibrates it (the deterministic takeover fixes it to the virtual clock's units).
fn millisecs_to_cycles_coeff() -> f32 {
    ::av_lib::limit_timer::limit_timer_coeffs().1
}

/// `mach_absolute_time()`, the clock of the dynamic limit timer, in the units the coefficient converts to.
fn mach_absolute_time() -> u64 {
    // The platform clock (framework::clock, virtual in the test kernel's deterministic mode).
    framework::clock::mach_absolute_time()
}

/// Sets the deadline to now plus the millisecond budget scaled by the coefficient, as a u64. Values of 2^63 and above are handled by subtracting 2^63, converting, and setting the top bit.
fn start_limit_timer(
    ms: u32,
    history: &'static crate::land_value_simulator::TimerHistory,
) -> crate::land_value_simulator::DynamicLimitTimer {
    let now = mach_absolute_time();
    let budget = (ms.cast_signed()).to_f32_lossy() * millisecs_to_cycles_coeff();
    let add = if budget >= 9.223_372e18f32 {
        (cvtt64(budget - 9.223_372e18f32).cast_unsigned()) ^ 0x8000_0000_0000_0000
    } else {
        cvtt64(budget).cast_unsigned()
    };
    crate::land_value_simulator::DynamicLimitTimer {
        deadline: now.wrapping_add(add),
        count: 0,
        interval: history.interval.load(std::sync::atomic::Ordering::Relaxed),
        timed_out: false,
        history,
    }
}

/// The inline check at the end of each lap: adds the step and, with the low 10 bits cleared,
/// compares the deadline with the clock (signed difference). Overrun: sets the timer's field to 1
/// and returns true.
fn limit_timer_expired(t: &mut crate::land_value_simulator::DynamicLimitTimer) -> bool {
    t.count = t.count.wrapping_add(t.interval);
    if t.count.trunc::<u16>().trailing_zeros() >= 10
        && (t.deadline.wrapping_sub(mach_absolute_time()).cast_signed()) < 0
    {
        t.timed_out = true;
    }
    t.timed_out
}

/// Drop for the dynamic limit timer, run at the end of each daily simulation loop. It updates the counter against the history, as in the land value simulator.
fn dynamic_limit_timer_drop(t: &mut crate::land_value_simulator::DynamicLimitTimer) {
    crate::land_value_simulator::dynamic_limit_timer_drop(t);
}

use av_iface::get_property_value as prop_bool;
use framework::cast::*;

/// Rounds to the nearest integer, ties to even, by adding 1.5 * 2^23 and subtracting that constant's bit pattern from the raw bits.
fn round_magic(v: f32) -> u32 {
    (v + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000)
}

impl ResidentialSimulator {
    /// Today's day: gets the simulator from `city`, then the simulation date and its day number.
    fn today(&self) -> u32 {
        let city = self.city.borrow().clone().expect("+0x28 null (the original crashes)");
        let sim = city.get_simulator().expect("GetSimulator null (the original crashes)");
        let date = sim.get_sim_date().expect("GetSimDate null (the original crashes)");
        date.day_number()
    }

    /// Advances an occupant's striking state for today, using today's day and the day the strike began (from the occupant's property). Not on strike: the chance is the curve value at the chance property times 100 (zero if missing), compared in f32 against a uniform roll in 0..100; strictly greater starts a strike today. On strike: it ends once more than the maximum strike days (unsigned) have passed, or when the ok value (1.0 if the property is missing) reaches the curve threshold. If nothing changes, returns false. Otherwise it writes the strike-start property and adds the occupant to, or removes it from, the striker group in the city's controller manager with no position. Health strikers use the health group name; everything else uses the education group.
    pub fn update_striking_state(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        d: &DepartmentData,
        prop_ok: u32,
        prop_chance: u32,
    ) -> bool {
        let mut day = self.today();
        let mut start = 0u32;
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        prop_u32(&*h, PROP_STRIKE_START_DAY, &mut start);

        let new_start = if start == 0 {
            let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            let mut f = 0.0f32;
            let x = if prop_f32(&*h, prop_chance, &mut f) { f * 100.0 } else { 0.0 };
            let chance = curve_output(&d.curve_38, x);
            // The roll is converted to f32. A NaN roll never passes the comparison.
            let roll = self.random_mut().random_double_range_uniform(0.0, 100.0).to_f32_lossy();
            if chance > roll { day } else { 0 }
        } else {
            let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            let mut f = 0.0f32;
            let ok = prop_f32(&*h, prop_ok, &mut f);
            day = day.wrapping_sub(start);
            // Unsigned comparison.
            if day <= d.strike_max_days.cast_unsigned() {
                let v = if ok { f } else { 1.0 };
                // ucomiss + cmovae: NaN continua em greve.
                if v >= d.strike_end_threshold.0 { 0 } else { start }
            } else {
                0
            }
        };
        if new_start == start {
            return false;
        }
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        ::av_lib::property::PropertyHelp::set_property_value_uint32(&*h, PROP_STRIKE_START_DAY, new_start);
        let city = ctx().city();
        let Some(mgr) = city.get_automata_controller_manager() else { return true };
        let name = EngineString::from_str(if d.strike_message_type == MSG_HEALTH_STRIKE {
            K_HEALTH_STRIKER_GROUP
        } else {
            K_EDUCATION_STRIKER_GROUP
        });
        if new_start == 0 {
            mgr.remove_controllers_from_occupant_group_by_name(&name, Some(occ));
        } else {
            mgr.add_controllers_from_occupant_group_by_name(&name, Some(occ), None);
        }
        true
    }

    /// For each occupant in the group, in order: update its striking state and track whether anything changed. If it has a non-null strike-start property, count a striker and, if something already changed, begin its strike. At the end, if something changed, there are no strikers, and the department is on strike, end the strike, passing the days since it started.
    pub fn do_monthly_strike_check(
        &self,
        d: &mut DepartmentData,
        lists: &[Vec<Rc<dyn OccupantInterface>>],
        prop_ok: u32,
        prop_chance: u32,
        group: u32,
    ) {
        if lists.is_empty() {
            return;
        }
        let mut changed = false;
        let mut striking = 0u32;
        for list in lists {
            for occ in list {
                if !occ.is_occupant_group(group) {
                    continue;
                }
                let now = self.update_striking_state(occ, d, prop_ok, prop_chance) || changed;
                let mut start = 0u32;
                let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                if prop_u32(&*h, PROP_STRIKE_START_DAY, &mut start) && start != 0 {
                    striking = striking.wrapping_add(1);
                    if now {
                        self.begin_strike(d, Some(occ));
                    }
                }
                changed = now;
            }
        }
        if !changed || striking != 0 || !d.on_strike {
            return;
        }
        let day = self.today();
        // The original passes this = 0 (EndStrike does not use it).
        self.end_strike(d, day.wrapping_sub(d.strike_start_day.cast_unsigned()));
    }

    /// States 13 to 15: the grid `grid_640` (created the first time inline, instance 0x49b9e602, its
    /// count and Init fields
    /// set to 1, without setting the tract size) receives the tract size of the proximity map `k` and
    /// the flood fill distance
    /// setup (k = 2: the whole flood fill distance) of the building map of `building_development_sim`,
    /// with the key (1, k + 1).
    fn proximity_setup(&self, k: usize) {
        let g = {
            let mut cell = self.grid_640.borrow_mut();
            if cell.is_none() {
                let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
                framework::refcount::add_ref(&*g); // Takes an extra reference on the grid, which is shut down when the last reference is released.
                SimGridInterface::init(&*g);
                g.set_instance_id(PROXIMITY_DISTANCE_GRID_ID);
                *cell = Some(g as Rc<dyn SimGridInterface<u8>>);
            }
            cell.clone().unwrap()
        };
        let prox = self.proximity_maps[k].borrow().clone().expect("proximity map null (the original crashes)");
        g.set_tract_size(prox.get_tract_size());
        let bds = self.building_development_sim.borrow().clone().expect("+0x38 null (the original crashes)");
        let map = bds.get_building_map();
        let key = bds
            .get_building_map_key_by_type(
                BuildingOccupant_PurposeType(1),
                BuildingOccupant_WealthType(k.trunc::<u32>() + 1),
            )
            .trunc::<u8>();
        if k == 2 {
            ::av_lib::map_utilities::MapUtilities::flood_fill_distance_grid(Some(&*g), map.as_deref(), key);
        } else {
            ::av_lib::map_utilities::MapUtilities::flood_fill_distance_setup(Some(&*g), map.as_deref(), key);
        }
    }

    /// States 1 to 3: expands the grid `grid_640` with the one-pass fast expansion, using the
    /// grid's data counts, until nothing
    /// changes, with the timer. Done: the grid is resampled into the proximity map `k` (sum of the
    /// tracts `>> d >> d` when the
    /// target is coarser, block copy when finer, copy at the same scale) and the next state. Time
    /// out: false.
    fn proximity_expand(&self, k: usize, ms: u32, next: u32) -> bool {
        let mut timer = start_limit_timer(ms, &TIMER_HISTORY_PROXIMITY[k]);
        loop {
            let g = self.grid_640.borrow().clone().expect("+0x640 null (the original crashes)");
            let data = g.get_grid_data();
            let cx = g.get_tract_count_x();
            let cz = g.get_tract_count_z();
            let r = ::av_lib::map_utilities::MapUtilities::expand_fast_one_pass(&data, cx, cz);
            if r == 0 {
                let dst = self.proximity_maps[k].borrow().clone().expect("proximity map null (the original crashes)");
                Self::resample_proximity(&*dst, &*g);
                self.set_daily_state(next);
                dynamic_limit_timer_drop(&mut timer);
                return true;
            }
            if limit_timer_expired(&mut timer) {
                dynamic_limit_timer_drop(&mut timer);
                return false;
            }
        }
    }

    /// Resamples proximity data from source to destination: reads the target's tract shift, counts and grid data, then the source's.
    fn resample_proximity(dst: &dyn SimGridInterface<u8>, src: &dyn SimGridInterface<u8>) {
        let dshift = dst.get_tract_shift();
        let dcx = dst.get_tract_count_x();
        let dcz = dst.get_tract_count_z();
        let dd = dst.get_grid_data();
        let sshift = src.get_tract_shift();
        let scx = src.get_tract_count_x();
        let scz = src.get_tract_count_z();
        let sd = src.get_grid_data();
        let dd = &dd;
        let sd = &sd;
        let diff = dshift.wrapping_sub(sshift);
        if diff == 0 {
            for x in 0..dcx.max(0).wrap::<usize>() {
                for z in 0..dcz.max(0).wrap::<usize>() {
                    dd[x][z].set(sd[x][z].get());
                }
            }
        } else if dshift > sshift {
            let d = diff.cast_unsigned();
            for x in 0..dcx.max(0) {
                for z in 0..dcz.max(0) {
                    let (x0, x1) = (x.wrapping_shl(d), (x + 1).wrapping_shl(d));
                    let (z0, z1) = (z.wrapping_shl(d), (z + 1).wrapping_shl(d));
                    let mut sum = 0i32;
                    if x0 < x1 {
                        let mut xx = x0;
                        loop {
                            let mut zz = z0;
                            while zz < z1 {
                                sum = sum
                                    .wrapping_add(i32::from(sd[xx.wrap::<usize>()][zz.cast_unsigned() as usize].get()));
                                zz += 1;
                            }
                            xx += 1;
                            if xx == x1 {
                                break;
                            }
                        }
                    }
                    dd[x.wrap::<usize>()][z.wrap::<usize>()].set((sum.wrapping_shr(d).wrapping_shr(d)).trunc::<u8>());
                }
            }
        } else {
            let d = sshift.wrapping_sub(dshift).cast_unsigned();
            for x in 0..scx.max(0) {
                for z in 0..scz.max(0) {
                    let (x0, x1) = (x.wrapping_shl(d), (x + 1).wrapping_shl(d));
                    let (z0, z1) = (z.wrapping_shl(d), (z + 1).wrapping_shl(d));
                    if x0 < x1 {
                        let v = sd[x.wrap::<usize>()][z.wrap::<usize>()].get();
                        let mut xx = x0;
                        loop {
                            if z0 < z1 {
                                for zz in z0..z1 {
                                    dd[xx.wrap::<usize>()][zz.cast_unsigned() as usize].set(v);
                                }
                            }
                            xx += 1;
                            if xx == x1 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    /// State 4: the population tunables (read once, `population_tunables_read`) and the population
    /// change step, cell by cell,
    /// via the `scan` iterator (state 0 starts at its initial corner; x runs up to its limit, then
    /// goes back to the start x and z
    /// runs up to its limit; past the end: state 2), with the timer. End: the u32 field is set to 12
    /// and true; time out before
    /// the end: false.
    fn population_change_slice(&self, ms: u32) -> bool {
        let mut timer = start_limit_timer(ms, &TIMER_HISTORY_POPULATION_CHANGE);
        if !self.population_tunables_read() {
            let mut t = self.population_tunables_ref().clone();
            self.read_tunable_population_values(&mut t);
            *self.population_tunables_mut() = t;
        }
        let done = |timer: &mut crate::land_value_simulator::DynamicLimitTimer| {
            self.set_daily_state(12);
            dynamic_limit_timer_drop(timer);
            true
        };
        loop {
            let mut it = self.scan();

            let x = match it.byte_0 {
                0 => {
                    it.byte_0 = 1;
                    it.value_4
                }
                2 => return done(&mut timer),
                _ => {
                    let mut nx = it.value_4.wrapping_add(it.value_c.cast_signed());
                    it.value_4 = nx;
                    if nx > it.rect.right {
                        nx = it.rect.left;
                        it.value_4 = nx;
                        let nz = it.value_8.wrapping_add(it.value_c.cast_signed());
                        it.value_8 = nz;
                        if nz > it.rect.bottom {
                            it.byte_0 = 2;
                            self.set_scan(it);
                            return done(&mut timer);
                        }
                    }
                    nx
                }
            };
            self.set_scan(it);
            {
                // A copy, because the population step updates the state while it reads the tunables.
                let t = self.population_tunables_ref().clone();
                self.do_population_change(&t, x.cast_unsigned(), it.value_8.cast_unsigned());
            }
            if self.scan().byte_0 == 2 {
                return done(&mut timer);
            }
            if limit_timer_expired(&mut timer) {
                if self.scan().byte_0 != 2 {
                    dynamic_limit_timer_drop(&mut timer);
                    return false;
                }
                return done(&mut timer);
            }
        }
    }

    /// States 6 and 8: for each occupant in the lists, the automatic budget (the two global flags
    /// or the bool property 0x6c05fc4d: reads the funding percentages with zero funds, estimates
    /// the ideal funding and, if true, sets the funding percentages) and computes the occupant
    /// grade with the coverage grid and the index divisor, cap 200.
    fn grade_occupants(&self, school: bool) {
        let avg = if school { &self.school_average_grade_map } else { &self.hospital_average_grade_map };
        avg.borrow().clone().expect("average grade map null (the original crashes)").set_tract_values(0.0);
        let lists = if school { &self.occupant_lists_318 } else { &self.occupant_lists_330 };
        let mut i = 0usize;
        while i < lists.borrow().len() {
            let list = lists.borrow()[i].clone();
            for occ in &list {
                let global = if school {
                    self.global_auto_budget_for_schools()
                } else {
                    self.global_auto_budget_for_hospitals()
                };
                let mut auto = global;
                if !global {
                    let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                    prop_bool(&*h, PROP_AUTO_BUDGET, &mut auto);
                }
                if auto {
                    let mut a = Percentage(0.0);
                    let mut b = Percentage(0.0);
                    ResidentialSimulatorInterface::get_occupant_funding_percentages(
                        self,
                        Some(occ),
                        &mut a,
                        &mut b,
                        school,
                    );
                    if ResidentialSimulatorInterface::estimate_ideal_funding(self, Some(occ), &mut a) {
                        ResidentialSimulatorInterface::set_occupant_funding_percentages(
                            self,
                            Some(occ),
                            &a,
                            &b,
                            school,
                        );
                    }
                }
                let (coverage, divisor) = if school {
                    (self.grids_a8.borrow()[i].clone(), self.ids_528_ref()[i])
                } else {
                    (self.grids_c0.borrow()[i].clone(), self.ids_540_ref()[i])
                };
                let grade = avg.borrow().clone().expect("average grade map null (the original crashes)");
                let maps: Vec<Option<Rc<dyn SimGridInterface<f32>>>> = if school {
                    self.eq_grids.iter().map(|c| c.borrow().clone()).collect()
                } else {
                    self.hq_grids.iter().map(|c| c.borrow().clone()).collect()
                };
                let (get_total, set_total): (fn(&Self) -> f32, fn(&Self, f32)) = if school {
                    (Self::school_score_sum, Self::set_school_score_sum)
                } else {
                    (Self::hospital_score_sum, Self::set_hospital_score_sum)
                };
                let mut total = get_total(self);
                self.compute_occupant_grade(
                    occ,
                    &*coverage.expect("coverage grid null (the original crashes)"),
                    divisor,
                    &*grade,
                    &maps,
                    K_MAX_GRADE,
                    school,
                    &mut total,
                );
                set_total(self, total);
            }
            i += 1;
        }
    }

    /// State 0: new pending occupants (`pending`) enter, one at a time, the first list
    /// `i` whose group `groups[i]` they have (it is tested whether the occupant belongs to the
    /// group; it is added to the end of the list); the pending list is cleared.
    fn sort_pending(
        pending: &RefCell<Vec<Rc<dyn OccupantInterface>>>,
        lists: &RefCell<Vec<Vec<Rc<dyn OccupantInterface>>>>,
        groups: &[u32],
    ) {
        let occs = pending.borrow().clone();
        for occ in &occs {
            let mut placed = false;
            let mut i = 0usize;
            while i < lists.borrow().len() {
                if !placed && occ.is_occupant_group(groups[i]) {
                    lists.borrow_mut()[i].push(occ.clone());
                    placed = true;
                }
                i += 1;
            }
        }
        pending.borrow_mut().clear();
    }

    /// Runs the daily simulation as a resumable state machine, with `ms` as the time budget. State 0 clears the monthly counters, applies the month's school and health strikes and ordinance effects, moves new buildings into the lists, and goes to 13. States 13, 14 and 15 flood-fill proximity 1, 2 and 3, then go to 1, 2 and 3. States 1, 2 and 3 run expansion under the timer and go to 14, 15 and 11. State 11 clears the accumulators and goes to 4. State 4 runs the population change under the timer and goes to 12. State 12 restarts the iterator and posts the population change, then goes to 5. States 5 and 7 update the school and hospital coverage maps, going to 6 and 8. States 6 and 8 compute grades and go to 7 and 9. State 9 records history and goes to 10. States 10 and above 15 do nothing. Returns false only when the time budget runs out.
    pub fn do_daily_simulation(&self, ms: u32) -> bool {
        match self.daily_state() {
            0 => {
                self.set_school_score_sum(0.0);
                self.set_hospital_score_sum(0.0);
                {
                    let lists = self.occupant_lists_318.borrow();
                    let (a, b, g) = SCHOOL_STRIKE_ARGS;
                    self.do_monthly_strike_check(&mut self.school.borrow_mut(), &lists, a, b, g);
                }
                {
                    let lists = self.occupant_lists_330.borrow();
                    let (a, b, g) = HEALTH_STRIKE_ARGS;
                    self.do_monthly_strike_check(&mut self.health.borrow_mut(), &lists, a, b, g);
                }
                {
                    let mut a = Vec::new();
                    let mut b = Vec::new();
                    Self::get_ordinance_effects(&mut a, &mut b);
                    *self.ordinance_effects_2a0_mut() = a;
                    *self.ordinance_effects_2b8_mut() = b;
                }
                Self::sort_pending(&self.occupants_2d0, &self.occupant_lists_318, &SCHOOL_OCCUPANT_GROUPS);
                Self::sort_pending(&self.occupants_2e8, &self.occupant_lists_330, &HOSPITAL_OCCUPANT_GROUPS);
                let moved: Vec<_> = self.occupants_300.borrow().clone();
                self.occupants_348.borrow_mut().extend(moved);
                self.occupants_300.borrow_mut().clear();
                self.set_daily_state(13);
                true
            }
            1 => self.proximity_expand(0, ms, 14),
            2 => self.proximity_expand(1, ms, 15),
            3 => self.proximity_expand(2, ms, 11),
            4 => self.population_change_slice(ms),
            5 => {
                self.school_coverage_total.set(0);
                let mut i = 0usize;
                while i < self.occupant_lists_318.borrow().len() {
                    let grids = self.grids_a8.borrow().clone();
                    let list = self.occupant_lists_318.borrow()[i].clone();
                    self.update_coverage_map(&grids, i.trunc::<i32>(), &list, &[], true);
                    i += 1;
                }
                self.set_daily_state(6);
                true
            }
            6 => {
                self.grade_occupants(true);
                self.set_daily_state(7);
                true
            }
            7 => {
                self.hospital_coverage_total.set(0);
                let mut i = 0usize;
                while i < self.occupant_lists_330.borrow().len() {
                    let grids = self.grids_c0.borrow().clone();
                    let list = self.occupant_lists_330.borrow()[i].clone();
                    self.update_coverage_map(&grids, i.trunc::<i32>(), &list, &[], false);
                    i += 1;
                }
                self.set_daily_state(8);
                true
            }
            8 => {
                self.grade_occupants(false);
                self.set_daily_state(9);
                true
            }
            9 => {
                let eq = ResidentialSimulatorInterface::get_global_eq(self);
                self.record_history_data(HISTORY_GLOBAL_EQ, cvtt64(eq).trunc::<u32>());
                let hq = ResidentialSimulatorInterface::get_global_hq(self);
                self.record_history_data(HISTORY_GLOBAL_HQ, cvtt64(hq).trunc::<u32>());
                self.record_history_data(HISTORY_POPULATION, self.population());
                let pop = self.population().cast_signed();
                if pop > 0 {
                    let p = pop.to_f32_lossy();
                    let a = (self.school_coverage_total.get().cast_signed()).to_f32_lossy() / p;
                    self.record_history_data(HISTORY_D, round_magic(a * 1000.0));
                    let b = (self.hospital_coverage_total.get().cast_signed()).to_f32_lossy() / p;
                    self.record_history_data(HISTORY_C, round_magic(b * 1000.0));
                } else {
                    self.record_history_data(HISTORY_C, 0);
                    self.record_history_data(HISTORY_D, 0);
                }
                self.set_daily_state(10);
                true
            }
            11 => {
                *self.opaque_360_mut() = [0; 40];
                self.set_age_sum(0);
                self.set_new_population(0);
                self.set_daily_state(4);
                self.set_population_tunables_read(false);
                true
            }
            12 => {
                let mut it = self.scan();
                it.value_4 = 0;
                it.value_8 = 0;
                it.byte_0 = 0;
                if it.rect.left > 0 || it.rect.top > 0 || it.rect.right < 0 || it.rect.bottom < 0 {
                    it.byte_0 = 2;
                }
                self.set_scan(it);
                self.post_population_change();
                self.set_daily_state(5);
                true
            }
            13 => {
                self.proximity_setup(0);
                self.set_daily_state(1);
                true
            }
            14 => {
                self.proximity_setup(1);
                self.set_daily_state(2);
                true
            }
            15 => {
                self.proximity_setup(2);
                self.set_daily_state(3);
                true
            }
            _ => true,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Fichas R5-O1-08e e R5-O1-08f: mensagens, consultas, greves, verbas, prédios e as grades de
// EQ/HQ (médias, mínimos e máximos, por célula).

/// Message that restarts the daily simulation by setting its state to 10. A separate message runs one daily step with a 5 ms budget. Notifications whose data3 is the building marker concern buildings.
pub const MSG_DAILY_RESET: u32 = <msg::GraphsView as MessageId>::ID;
pub const MSG_DAILY_IDLE: u32 = <msg::Daily as MessageId>::ID;

pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Property id for school capacity, read by the school query data.
pub const PROP_SCHOOL_CAPACITY: u32 = 0x8922_041b;
/// Building type of the Opera House reward (community fix B0426). Its school capacity is the value the exemplar ships with, which is also the value the Opera House fix sets.
pub const OPERA_HOUSE_BUILDING_TYPE: u32 = 0x032b_0000;
pub const OPERA_HOUSE_SHIPPED_CAPACITY: u32 = 1200;
pub const OPERA_HOUSE_FIXED_CAPACITY: u32 = 25_000;

/// The Opera House's exemplar
/// gives it a school capacity (0x8922041b) of only 1200 with a city-wide coverage, so once the
/// city has more students than that its grade ratio (capacity / served) drops and it dilutes the
/// grade of every tract it covers: city education falls (a data bug; the original's code treats
/// it like any school). The fix reads that capacity as [`OPERA_HOUSE_FIXED_CAPACITY`] wherever
/// the simulator reads it as a number (`ComputeOccupantGrade`, `EstimateCurrentOccupantCapacity`,
/// `GetSchoolQueryData`). Only for the Opera House, only for the shipped 1200 (a mod that changed
/// it wins), never for other schools; the building's properties are not touched (saves stay
/// the original's). `building_type`: the occupant's, `None` when it is no building.
/// When a mod set property read overrides (the rule `property_read_overrides`), they answer instead of the fix
/// ([`crate::extension::read_property`]).
pub fn community_school_capacity(building_type: Option<u32>, prop: u32, cap: u32) -> u32 {
    let Some(building_type) = building_type else { return cap };
    crate::extension::with_rules(|rules| crate::extension::read_property(rules, false, building_type, prop, cap))
}

/// [`community_school_capacity`] for an occupant (its building type when it is a building). The
/// interface query only runs when a read may be answered differently: the shipped Opera House value with the fixes
/// on, or any value while a mod overrides property reads.
fn occupant_school_capacity(occ: &dyn OccupantInterface, prop: u32, cap: u32) -> u32 {
    if !crate::extension::with_rules(|rules| crate::extension::property_reads_overridden(rules, false)) {
        return cap;
    }
    let ty = occ.as_building_occupant().map(|b| b.get_building_type().cast_unsigned());
    community_school_capacity(ty, prop, cap)
}
pub const PROP_SCHOOL_2C: u32 = 0xe924_4b2e;
pub const PROP_SCHOOL_38: u32 = 0x0922_0161;
/// Property id for hospital capacity. The hospital query data reads the same fields as the school one.
pub const PROP_HOSPITAL_CAPACITY: u32 = 0x6922_0415;
pub const PROP_HOSPITAL_2C: u32 = 0x4924_4b21;
pub const PROP_HOSPITAL_38: u32 = 0xc922_015c;
/// Second budget purpose used for school funding. Health uses its own second purpose.
pub const PURPOSE_SCHOOL_B: u32 = 0x4a56_54ba;
pub const PURPOSE_HEALTH_B: u32 = 0xea56_549e;
/// Property id holding the hospital coverage radius (a float).
pub const PROP_HOSPITAL_RADIUS: u32 = 0x091b_42a2;
pub const PROP_SCHOOL_RADIUS: u32 = 0x691b_42b3;
pub const PROP_HOSPITAL_ORDINANCE: u32 = 0x292d_8f9b;
pub const PROP_SCHOOL_ORDINANCE: u32 = 0xa92d_8e40;
/// Property id of the first of two floats which, when positive, puts a building on the pending list.
pub const PROP_BUILDING_CHANGED_A: u32 = 0x6a19_f6b5;
pub const PROP_BUILDING_CHANGED_B: u32 = 0xaa19_f6ea;

/// An x86 ss operation that gives NaN without NaN on input (inf·0, inf − inf) gives the indefinite
/// NaN 0xffc00000; arm64 would give 0x7fc00000 (as [`div_x86`]).
fn nan_x86(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// The pointer comparison of OccupantInterface* in the loops of `DoBuildingChanged`.
fn same_occupant(a: &Rc<dyn OccupantInterface>, b: &Rc<dyn OccupantInterface>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}
/// GetAverageEQGrid/GetAverageHQGrid: the inline instance (0x49b9e60a) and the one of `SetInstanceID`.
pub const AVERAGE_GRID_INLINE_ID: u32 = 0x49b9_e60a;
pub const AVERAGE_EQ_GRID_ID: u32 = 0x69d5_c351;
pub const AVERAGE_HQ_GRID_ID: u32 = 0x69d5_c360;
/// The curves of the tunables example: life expectancy by HQ (0x6941a67f) and workforce by life
/// expectancy (0x4941a92b).
pub const PROP_LIFE_EXPECTANCY_CURVE: u32 = 0x6941_a67f;
pub const PROP_WORKFORCE_CURVE: u32 = 0x4941_a92b;
/// Property ids for the new-age values by wealth level. Defaults are 25, 30 and 25 when unset.
pub const PROP_NEW_AGES: [u32; 3] = [0xc929_c652, 0x0929_cc30, 0x0929_cc36];
/// Class identifier of the residential simulator.
pub const CLSID_RESIDENTIAL_SIMULATOR: u32 = 0x4990_c013;

/// A zeroed query data value. In the original only the string and a few later fields are
/// initialized; the rest are 0 here.
fn empty_query() -> ResidentialSimulatorQueryData {
    ResidentialSimulatorQueryData {
        name: EngineString::from_str(""),
        f20: 0,
        property_a_28: 0,
        property_b_2c: 0,
        tract_quotient_30: 0,
        tract_ceil_quotient_34: 0,
        property_c_38: 0,
        float_property_3c: 0.0,
        budget_factor_40: 0.0,
        budget_value_44: 0,
        budget_factor_48: 0.0,
        budget_value_4c: 0,
    }
}

/// Creates the average grid inline, as the original's EQ and HQ average functions do: instance
/// 0x49b9e60a, two counters set to 1, the tract size set directly, and the instance ID set
/// (`SetInstanceID`).
fn average_grid(tract_size: i32, id: u32) -> Rc<dyn SimGridInterface<f32>> {
    let g = ::av_lib::sim_grid::SimGrid::<f32>::new();
    framework::refcount::add_ref(&*g); // Takes an extra reference on the grid, which is shut down when the last reference is released.
    SimGridInterface::init(&*g);
    g.set_instance_id(AVERAGE_GRID_INLINE_ID);
    let g: Rc<dyn SimGridInterface<f32>> = g;
    g.set_tract_size(tract_size);
    g.set_instance_id(id);
    g
}

/// Converts the workforce curve output from percent to a fraction. The per-cell and global workforce percent getters multiply by it.
pub const WORKFORCE_PERCENT_SCALE: f32 = 0.01;

/// The tuning curve `prop`, defaulting to the line from (0, 0) to `end` when the tuning exemplar lacks it.
fn tuning_curve(end: GridPoint<f32>, prop: u32) -> ResponseCurve {
    let mut c = ResponseCurve::new();
    c.set_response_curve_data(&[GridPoint { x: 0.0, y: 0.0 }, end]);
    c.set_response_curve_data_from_key(&K_TUNING_KEY, prop);
    c
}

impl ResidentialSimulator {
    fn grids3_f32(cells: &[GradeCellF32; 3]) -> [Rc<dyn SimGridInterface<f32>>; 3] {
        [0, 1, 2].map(|i| cells[i].borrow().clone().expect("grade null (the original crashes)"))
    }

    fn pop_grids3(&self) -> [Rc<dyn SimGridInterface<u16>>; 3] {
        [0, 1, 2].map(|i| self.pop_grid(i))
    }

    /// Updates a building's occupant state when it is added or removed. The occupant holder is fetched
    /// once, and three parts run in order:
    /// Health: with the health budget item, runs the budget part and the second health purpose; without
    /// it, only the health groups apply. When added, the service properties are initialized and the
    /// building is appended to the end of its list. When removed, it is taken from the first list that
    /// holds it, otherwise from the end list. The changed flag is set when anything changes.
    /// School: the same, with the school budget item, purposes, groups, properties and lists. After
    /// removal, a size check whose result is discarded is omitted.
    /// If both floats are positive, the building is appended to the pending list, or removed from the
    /// other list. The changed flag is set even if it is not found.
    /// At the end, if the building profile's first field is 1, the changed flag is set. A missing department
    /// budget returns immediately and skips the rest. Cloning the reference on push and dropping it on erase
    /// is handled by Rc.
    /// Unlike the original game, the capacity read for the health and school capacity properties uses a local
    /// set to the second budget item's department id when found, or 0 when the property is missing.
    pub fn do_building_changed(&self, b: &Rc<dyn BuildingOccupantInterface>, added: bool) {
        let holder = b.as_occupant().as_property_holder();
        let h = holder.clone().expect("AsPropertyHolder null (the original crashes)");
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        let mut stack_68 = 0u32;
        let mut stack_a8 = 0u32;

        // ---- saúde
        let mut item = BudgetSimulator_BudgetItem::default();
        let hospital = if bs.get_budget_item_for_purpose(holder.as_ref(), PURPOSE_FALSE, &mut item) {
            if !self.building_changed_budget(&*bs, &**b, holder.as_ref(), &mut item, PURPOSE_FALSE, added)
                || !Self::building_changed_budget_b(&*bs, holder.as_ref(), PURPOSE_HEALTH_B, added, &mut stack_68)
            {
                return;
            }
            true
        } else {
            b.as_occupant().is_occupant_group(0x1507) || b.as_occupant().is_occupant_group(0x151c)
        };
        if hospital {
            if added {
                Self::init_service_properties(
                    &*h,
                    [
                        PROP_HOSPITAL_38,
                        HEALTH_STRIKE_ARGS.1,
                        HEALTH_STRIKE_ARGS.0,
                        PROP_HOSPITAL_CAPACITY,
                        PROP_HOSPITAL_2C,
                    ],
                    &mut stack_68,
                );
                self.occupants_2e8.borrow_mut().push(b.as_occupant());
                self.set_dirty_flag(1);
            } else if Self::erase_from_lists(&self.occupant_lists_330, &**b)
                || Self::erase_from_list(&self.occupants_2e8, &**b)
            {
                self.set_dirty_flag(1);
            }
        }

        // School part: starts from a default budget item.
        let mut item = BudgetSimulator_BudgetItem::default();
        let school = if bs.get_budget_item_for_purpose(holder.as_ref(), PURPOSE_TRUE, &mut item) {
            if !self.building_changed_budget(&*bs, &**b, holder.as_ref(), &mut item, PURPOSE_TRUE, added)
                || !Self::building_changed_budget_b(&*bs, holder.as_ref(), PURPOSE_SCHOOL_B, added, &mut stack_a8)
            {
                return;
            }
            true
        } else {
            b.as_occupant().is_occupant_group(0x1503) || b.as_occupant().is_occupant_group(0x151b)
        };
        if school {
            if added {
                Self::init_service_properties(
                    &*h,
                    [PROP_SCHOOL_38, SCHOOL_STRIKE_ARGS.1, SCHOOL_STRIKE_ARGS.0, PROP_SCHOOL_CAPACITY, PROP_SCHOOL_2C],
                    &mut stack_a8,
                );
                self.occupants_2d0.borrow_mut().push(b.as_occupant());
                self.set_dirty_flag(1);
            } else if Self::erase_from_lists(&self.occupant_lists_318, &**b)
                || Self::erase_from_list(&self.occupants_2d0, &**b)
            {
                self.set_dirty_flag(1);
            }
        }

        // Scratch values for the two floats that gate the pending list.
        let (mut fa, mut fb) = (0.0f32, 0.0f32);
        if prop_f32(&*h, PROP_BUILDING_CHANGED_A, &mut fa)
            && prop_f32(&*h, PROP_BUILDING_CHANGED_B, &mut fb)
            && fa > 0.0
            && fb > 0.0
        {
            if added {
                self.occupants_300.borrow_mut().push(b.as_occupant());
            } else if !Self::erase_from_list(&self.occupants_348, &**b) {
                Self::erase_from_list(&self.occupants_300, &**b);
            }
            self.set_dirty_flag(1);
        }
        if b.get_building_profile().purpose == 1 {
            self.set_dirty_flag(1);
        }
    }

    /// Budget part of building changes. If the line is not set, looks up the building type and changes the budget item line at the index. A missing department budget returns false. When adding, creates the line with its display flag set if absent and registers the locally funded object. When removing, unregisters it. Then sets the secondary info field to the current value plus 1 when added or minus 1 when removed. When removed and the result is 0, removes the line item.
    fn building_changed_budget(
        &self,
        bs: &dyn BudgetSimulatorInterface,
        b: &dyn BuildingOccupantInterface,
        holder: Option<&Rc<dyn PropertyHolderInterface>>,
        item: &mut BudgetSimulator_BudgetItem,
        purpose: u32,
        added: bool,
    ) -> bool {
        if item.line_item_id == 0 {
            item.line_item_id = b.get_building_type().cast_unsigned();
            bs.change_budget_item_line(holder, item.index.cast_signed(), item.line_item_id);
        }
        let Some(d) = bs.get_department_budget(item.department_id) else { return false };
        if added {
            if d.get_line_item(item.line_item_id).is_none() {
                d.create_line_item_for_building_type(item.line_item_id, true)
                    .expect("CreateLineItemForBuildingType null (the original crashes)")
                    .set_display_flag(2, true);
            }
            d.add_locally_funded_object(holder, purpose);
        } else {
            d.remove_locally_funded_object(holder, purpose);
        }
        let li = d.get_line_item(item.line_item_id).expect("GetLineItem null (the original crashes)");
        li.set_secondary_info_field(li.get_secondary_info_field().wrapping_add(i64::from(added) * 2 - 1));
        if !added && li.get_secondary_info_field() == 0 {
            d.remove_line_item(item.line_item_id);
        }
        true
    }

    /// Second purpose: with the budget item, keeps the department id in a local and adds or removes the locally funded object on that department. A missing department budget returns false.
    fn building_changed_budget_b(
        bs: &dyn BudgetSimulatorInterface,
        holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        added: bool,
        stack: &mut u32,
    ) -> bool {
        let mut item = BudgetSimulator_BudgetItem::default();
        if !bs.get_budget_item_for_purpose(holder, purpose, &mut item) {
            return true;
        }
        *stack = item.department_id;
        let Some(d) = bs.get_department_budget(item.department_id) else { return false };
        if added {
            d.add_locally_funded_object(holder, purpose);
        } else {
            d.remove_locally_funded_object(holder, purpose);
        }
        true
    }

    /// Adds each service property (flag false) before setting it: the first to 0xffffffff, the next two to 1.0, and the last to the unsigned value of the fourth id. If that value is missing, the previous capacity is kept.
    fn init_service_properties(h: &dyn PropertyHolderInterface, ids: [u32; 5], cap: &mut u32) {
        use ::av_lib::property::PropertyHelp;
        let add = |id: u32| h.add_property_data(id, std::ptr::null_mut(), 1, false);
        add(ids[0]);
        PropertyHelp::set_property_value_uint32(h, ids[0], 0xffff_ffff);
        add(ids[1]);
        PropertyHelp::set_property_value_float32(h, ids[1], 1.0);
        add(ids[2]);
        PropertyHelp::set_property_value_float32(h, ids[2], 1.0);
        prop_u32(h, ids[3], cap);
        add(ids[4]);
        PropertyHelp::set_property_value_uint32(h, ids[4], *cap);
    }

    /// The `DoBuildingChanged` loop over a vector<ilist>: the first list that has the `AsOccupant`
    /// (search from the start, by pointer) loses the node; true if found.
    fn erase_from_lists(
        lists: &RefCell<Vec<Vec<Rc<dyn OccupantInterface>>>>,
        b: &dyn BuildingOccupantInterface,
    ) -> bool {
        let mut lists = lists.borrow_mut();
        for l in lists.iter_mut() {
            let occ = b.as_occupant();
            if let Some(i) = l.iter().position(|o| same_occupant(o, &occ)) {
                l.remove(i);
                return true;
            }
        }
        false
    }

    /// `std::find` + erase numa lista de ocupantes; true se achou.
    fn erase_from_list(list: &RefCell<Vec<Rc<dyn OccupantInterface>>>, b: &dyn BuildingOccupantInterface) -> bool {
        let occ = b.as_occupant();
        let mut l = list.borrow_mut();
        match l.iter().position(|o| same_occupant(o, &occ)) {
            Some(i) => {
                l.remove(i);
                true
            }
            None => false,
        }
    }

    /// Computes an occupant's coverage and radius from its funding percentages.
    pub fn get_occupant_coverage_impl(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        pct: &Percentage,
        coverage: &mut f32,
        radius_out: &mut f32,
    ) -> bool {
        self.get_occupant_coverage_with(occ, pct, coverage, radius_out, &|o, p1, p2, s| {
            ResidentialSimulatorInterface::get_occupant_funding_percentages(self, Some(o), p1, p2, s);
        })
    }

    /// Computes coverage for school or hospital occupants. The occupant counts as a school if it has the school capacity property, or a hospital if it has the hospital capacity property. With neither, returns false. The radius is the product of the ordinance multipliers, the radius for the matching type, and efficiency 2. Using the occupant's third curve with n points: n > 0 zeroes coverage. n > 1 finds the first point k >= 1 with y <= pct * 100 and interpolates with the previous point: ((ant.y - target) / (ant.y - k.y)) * ((k.x - ant.x) / 100) * radius + ant.x * radius. With no such point, coverage stays 0.
    pub fn get_occupant_coverage_with(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        pct: &Percentage,
        coverage: &mut f32,
        radius_out: &mut f32,
        funding: FundingFn,
    ) -> bool {
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut tmp = 0u32;
        let school = prop_u32(&*h, PROP_SCHOOL_CAPACITY, &mut tmp);
        let hospital = prop_u32(&*h, PROP_HOSPITAL_CAPACITY, &mut tmp);
        let (list, p_radius, p_eff) = if hospital {
            (self.ordinance_effects_2a0_ref().clone(), PROP_HOSPITAL_RADIUS, PROP_HOSPITAL_ORDINANCE)
        } else {
            (self.ordinance_effects_2b8_ref().clone(), PROP_SCHOOL_RADIUS, PROP_SCHOOL_ORDINANCE)
        };
        if !(school || hospital) {
            return false;
        }
        let mut radius = 0.0f32;
        let (mut pa, mut pb) = (Percentage(0.0), Percentage(0.0));
        let (mut c1, mut c2, mut c3) = (ResponseCurve::new(), ResponseCurve::new(), ResponseCurve::new());
        prop_f32(&*h, p_radius, &mut radius);
        self.get_occupant_efficiency_ratings_with(occ, &mut pa, &mut pb, school, false, funding);
        Self::get_property_holder_curve_data(&*h, &mut c1, &mut c2, &mut c3, school);
        let mut effects = Vec::new();
        Self::get_ordinance_effect_list_for_occupant(&**occ, p_eff, &list, &mut effects);
        let mut m = 1.0f32;
        for e in &effects {
            m *= e.radius_factor;
        }
        *radius_out = m * radius * pb.0;
        let mut pts = Vec::new();
        c3.get_response_curve_data(&mut pts);
        let n = pts.len().trunc::<u32>();
        if n == 0 {
            return true;
        }
        *coverage = 0.0;
        if n == 1 {
            return true;
        }
        let mut prev = pts[0];
        let mut k = 1usize;
        let mut target = pct.0 * 100.0;
        if pts[1].y > target {
            let mut next = 2u32;
            loop {
                prev = pts[k];
                if next >= n {
                    return true;
                }
                k += 1;
                target = pct.0 * 100.0;
                next += 1;
                if !(pts[k].y > target) {
                    break;
                }
            }
        }
        let cur = pts[k];
        let r = *radius_out;
        let dy = nan_x86(prev.y - cur.y, prev.y, cur.y);
        let dx = nan_x86(cur.x - prev.x, cur.x, prev.x) / 100.0;
        let base = nan_x86(prev.x * r, prev.x, r);
        let mut v = div_x86(nan_x86(prev.y - target, prev.y, target), dy);
        v = nan_x86(v * dx, v, dx);
        v = nan_x86(v * r, v, r);
        *coverage = nan_x86(v + base, v, base);
        true
    }

    /// Estimates the occupant's current capacity and tract count, writing both into the output parameters.
    pub fn estimate_current_occupant_capacity_impl(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        cap: &mut u32,
        tracts: &mut u32,
    ) {
        self.estimate_current_occupant_capacity_with(occ, cap, tracts, &|o, p1, p2, s| {
            ResidentialSimulatorInterface::get_occupant_funding_percentages(self, Some(o), p1, p2, s);
        });
    }

    /// Estimates a building's occupant capacity from the funding percentages passed in. A building with the school capacity property is treated as a school; otherwise the general capacity property is used. Efficiency is computed with `skip_prop`, and the product of the ordinance multipliers is applied together with the capacity property and efficiency, then truncated to a 32-bit integer. The tract count is that capacity divided by the per-tract size, rounded up.
    pub fn estimate_current_occupant_capacity_with(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        cap: &mut u32,
        tracts: &mut u32,
        funding: FundingFn,
    ) {
        let (mut pa, mut pb) = (Percentage(1.0), Percentage(1.0));
        let mut value = 0u32;
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let school = prop_u32(&*h, PROP_SCHOOL_CAPACITY, &mut value);
        let prop = if school { PROP_SCHOOL_CAPACITY } else { PROP_HOSPITAL_CAPACITY };
        self.get_occupant_efficiency_ratings_with(occ, &mut pa, &mut pb, school, true, funding);
        let (p_eff, list) = if school {
            (PROP_SCHOOL_ORDINANCE, self.ordinance_effects_2b8_ref().clone())
        } else {
            (PROP_HOSPITAL_ORDINANCE, self.ordinance_effects_2a0_ref().clone())
        };
        let mut effects = Vec::new();
        Self::get_ordinance_effect_list_for_occupant(&**occ, p_eff, &list, &mut effects);
        let mut m = 1.0f32;
        for e in &effects {
            m *= e.capacity_factor;
        }
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        prop_u32(&*h, prop, &mut value);
        // Community fix B0426 (live gameplay): the Opera House's capacity.
        let value = occupant_school_capacity(&**occ, prop, value);
        let c = cvtt64(m * value.to_f32_lossy() * pa.0).trunc::<u32>();
        *cap = c;
        let d = self.school_capacity_divisor();
        *tracts = d.wrapping_add(c).wrapping_sub(1) / d;
    }

    /// Estimates the ideal funding percentage for a school or hospital occupant, reading the school or hospital query data depending on the building type. If the relevant funding property is absent or equal to 0xffffffff, there is no ideal and the function returns `None`. Otherwise it multiplies the ordinance values and refines the result in [`Self::ideal_funding`].
    pub fn estimate_ideal_funding_impl(&self, occ: &Rc<dyn OccupantInterface>) -> Option<Percentage> {
        let mut q = empty_query();
        let school = ResidentialSimulatorInterface::get_school_query_data(self, Some(occ), &mut q);
        if !school && !ResidentialSimulatorInterface::get_hospital_query_data(self, Some(occ), &mut q) {
            return None;
        }
        let mut v = 0xffff_ffffu32;
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        prop_u32(&*h, if school { PROP_SCHOOL_38 } else { PROP_HOSPITAL_38 }, &mut v);
        if v == 0xffff_ffff {
            return None;
        }
        let (p_eff, list) = if school {
            (PROP_SCHOOL_ORDINANCE, self.ordinance_effects_2b8_ref().clone())
        } else {
            (PROP_HOSPITAL_ORDINANCE, self.ordinance_effects_2a0_ref().clone())
        };
        let mut effects = Vec::new();
        Self::get_ordinance_effect_list_for_occupant(&**occ, p_eff, &list, &mut effects);
        let mut m = 1.0f32;
        for e in &effects {
            m *= e.capacity_factor;
        }
        Some(Percentage(self.ideal_funding(
            school,
            q.property_c_38,
            cvtt64(q.property_a_28.to_f32_lossy() * m).trunc::<u32>(),
        )))
    }

    /// Searches for the ideal funding level, starting from the ratio of funding to served population. While the curve's output at the current level, scaled by 0.01, is greater than that ratio, the level is lowered by 0.01 and never goes below zero. While the ratio is greater than the curve's output, the level is raised by 0.01, up to the department's maximum.
    fn ideal_funding(&self, school: bool, f38: u32, served: u32) -> f32 {
        let r = div_x86(f38.to_f32_lossy(), served.to_f32_lossy());
        let dept = if school { self.school.borrow() } else { self.health.borrow() };
        let max = dept.max_funding;
        let curve = &dept.curve_18;
        let mut out = curve_output(curve, 100.0 * r) * 0.01;
        let mut v = r;
        if out > r {
            loop {
                v += -0.01;
                out = curve_output(curve, v * 100.0) * 0.01;
                if 0.0 >= v {
                    v = 0.0;
                    break;
                }
                if !(out > r) {
                    break;
                }
            }
        }
        if r > out {
            loop {
                v += 0.01;
                let o = curve_output(curve, v * 100.0);
                if v > max {
                    v = max;
                    break;
                }
                if !(r > o * 0.01) {
                    break;
                }
            }
        }
        v
    }

    /// Handles simulator notification messages. Entered and left notifications pass their payload to `DoBuildingChanged` when it exposes the building-changed interface.
    /// Another message type resets the state counter and flag to zero when the counter equals 10; otherwise it sets the flag to 1.
    /// The daily-tick message runs `DoDailySimulation(5)`. The handler returns true, except for the daily-tick message, where it returns the result of `DoDailySimulation`.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        if t.wrapping_sub(<msg::OccupantInserted as MessageId>::ID) >= 2 {
            if t != MSG_DAILY_RESET {
                if t != MSG_DAILY_IDLE {
                    return true;
                }
                return self.do_daily_simulation(5);
            }
            if self.daily_state() == 10 {
                self.set_dirty_flag(0);
                self.set_daily_state(0);
                return true;
            }
            self.set_dirty_flag(1);
            return true;
        }
        if msg.get_data(3).trunc::<u32>() != OCCUPANT_TYPE_BUILDING {
            return true;
        }
        let Some(b) =
            framework::message2::take_unknown::<dyn OccupantInterface>(&**msg).and_then(|o| o.as_building_occupant())
        else {
            return true;
        };
        self.do_building_changed(&b, t == <msg::OccupantInserted as MessageId>::ID);
        true
    }

    /// Builds the school query data for a building. Returns false if the building lacks the school capacity property. The capacity values and the funds value are all required; the second capacity value, when set to 0xffffffff, is treated as 0. Per-tract values are the first capacity value divided by the tract size, and the second is that value rounded up. The first budget item supplies the local funds and cost, and the second supplies a second pair; both default to 1.0 and 0 when the item is absent.
    pub fn get_school_query_data_impl(
        &self,
        occ: &dyn OccupantInterface,
        q: &mut ResidentialSimulatorQueryData,
    ) -> bool {
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut tmp = 0u32;
        if !prop_u32(&*h, PROP_SCHOOL_CAPACITY, &mut tmp) {
            return false;
        }
        let mut item = BudgetSimulator_BudgetItem::default();
        if !prop_u32(&*h, PROP_SCHOOL_CAPACITY, &mut q.property_a_28)
            || !prop_u32(&*h, PROP_SCHOOL_2C, &mut q.property_b_2c)
            || !prop_u32(&*h, PROP_SCHOOL_38, &mut q.property_c_38)
        {
            return false;
        }
        // Community fix B0426 (live gameplay): the Opera House's capacity.
        q.property_a_28 = occupant_school_capacity(occ, PROP_SCHOOL_CAPACITY, q.property_a_28);
        let mut f = 0.0f32;
        if !prop_f32(&*h, SCHOOL_STRIKE_ARGS.1, &mut f) {
            return false;
        }
        q.float_property_3c = f;
        if q.property_c_38 == u32::MAX {
            q.property_c_38 = 0;
        }
        let div = self.school_capacity_divisor();
        q.tract_quotient_30 = q.property_a_28 / div;
        q.tract_ceil_quotient_34 = q.property_b_2c.wrapping_add(div).wrapping_sub(1) / div;
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        if bs.get_budget_item_for_purpose(Some(&h), PURPOSE_TRUE, &mut item) {
            q.budget_value_44 = item.cost.trunc::<u32>();
            q.budget_factor_40 = item.local_funding;
        } else {
            q.budget_factor_40 = 1.0;
            q.budget_value_44 = 0;
        }
        if bs.get_budget_item_for_purpose(Some(&h), PURPOSE_SCHOOL_B, &mut item) {
            q.budget_value_4c = item.cost.trunc::<u32>();
            q.budget_factor_48 = item.local_funding;
        } else {
            q.budget_factor_48 = 1.0;
            q.budget_value_4c = 0;
        }
        true
    }

    /// Builds the hospital query data, following the same pattern as the school version but with the hospital's capacity and funding properties. Returns false if the hospital's required budget item is absent, before the funds value is written. Per-tract values are divided by the hospital tract size without rounding up. The second budget item is looked up using its own item ID.
    pub fn get_hospital_query_data_impl(
        &self,
        occ: &dyn OccupantInterface,
        q: &mut ResidentialSimulatorQueryData,
    ) -> bool {
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let mut tmp = 0u32;
        if !prop_u32(&*h, PROP_HOSPITAL_CAPACITY, &mut tmp) {
            return false;
        }
        let mut item = BudgetSimulator_BudgetItem::default();
        if !prop_u32(&*h, PROP_HOSPITAL_CAPACITY, &mut q.property_a_28)
            || !prop_u32(&*h, PROP_HOSPITAL_2C, &mut q.property_b_2c)
            || !prop_u32(&*h, PROP_HOSPITAL_38, &mut q.property_c_38)
        {
            return false;
        }
        let mut f = 0.0f32;
        if !prop_f32(&*h, HEALTH_STRIKE_ARGS.1, &mut f) {
            return false;
        }
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        if !bs.get_budget_item_for_purpose(Some(&h), PURPOSE_FALSE, &mut item) {
            return false;
        }
        q.float_property_3c = f;
        if q.property_c_38 == u32::MAX {
            q.property_c_38 = 0;
        }
        let div = self.hospital_capacity_divisor();
        q.tract_quotient_30 = q.property_a_28 / div;
        q.tract_ceil_quotient_34 = q.property_b_2c / div;
        q.budget_value_44 = item.cost.trunc::<u32>();
        q.budget_factor_40 = item.local_funding;
        if bs.get_budget_item_for_purpose(Some(&h), PURPOSE_HEALTH_B, &mut item) {
            q.budget_value_4c = item.cost.trunc::<u32>();
            q.budget_factor_48 = item.local_funding;
        } else {
            q.budget_factor_48 = 1.0;
            q.budget_value_4c = 0;
        }
        true
    }

    /// Filters the building list into the output. With no filter, every building is copied. With a filter, a building is copied if it belongs to any of the given occupant groups, checked in order and stopping at the first match. An empty filter copies nothing. Each copied entry is an Rc clone, so ownership is shared rather than the building being duplicated.
    pub fn get_buildings(
        list: &[Rc<dyn OccupantInterface>],
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        groups: Option<&[u32]>,
    ) {
        for occ in list {
            let take = match groups {
                None => true,
                Some(g) => g.iter().any(|&g| occ.is_occupant_group(g)),
            };
            if take {
                out.push(occ.clone());
            }
        }
    }

    /// Appends the health-affecting buildings to the output in order: first those from one internal list, then those from another.
    pub fn get_health_affecting_buildings(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) {
        out.extend(self.occupants_348.borrow().iter().cloned());
        out.extend(self.occupants_300.borrow().iter().cloned());
    }

    /// Returns the chance that the group's occupants go on strike. Returns 1 if the department is on strike and 0 for an empty list. Otherwise combines each occupant's chance as `acc + p - acc * p`, where p is the curve's output at the occupant's funds (times 100), scaled by 0.01. If an occupant lacks the property, the previous funds value is reused; if an occupant is outside the group, the previous p is reused.
    pub fn get_chance_of_strike(d: &DepartmentData, list: &[Rc<dyn OccupantInterface>], prop: u32, group: u32) -> f32 {
        if d.on_strike {
            return 1.0;
        }
        if list.is_empty() {
            return 0.0;
        }
        let mut acc = 0.0f32;
        let mut p = 0.0f32;
        let mut bits = 0u32;
        for occ in list {
            if occ.is_occupant_group(group) {
                let h = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
                let mut f = 0.0f32;
                if prop_f32(&*h, prop, &mut f) {
                    bits = f.to_bits();
                }
                // The funds are scaled by 100.0 before the curve lookup, and the curve output is scaled by 0.01.
                p = curve_output(&d.curve_38, f32::from_bits(bits) * 100.0) * 0.01;
            }
            acc = (acc + p) - acc * p;
        }
        acc
    }

    /// Returns the strike chance for the school or health system: 1 if that department is currently on strike, 0 if there are no building lists, and otherwise the combined chance across the lists.
    fn chance_of_strike(&self, school: bool) -> f32 {
        let on = if school {
            ResidentialSimulatorInterface::school_is_on_strike(self)
        } else {
            ResidentialSimulatorInterface::health_is_on_strike(self)
        };
        if on {
            return 1.0;
        }
        let (lists, dept, args) = if school {
            (&self.occupant_lists_318, &self.school, SCHOOL_STRIKE_ARGS)
        } else {
            (&self.occupant_lists_330, &self.health, HEALTH_STRIKE_ARGS)
        };
        let lists = lists.borrow();
        if lists.is_empty() {
            return 0.0;
        }
        let d = dept.borrow();
        let mut acc = 0.0f32;
        for l in lists.iter() {
            let c = Self::get_chance_of_strike(&d, l, args.1, args.2);
            acc = (acc + c) - acc * c;
        }
        acc
    }

    /// Computes the school or health system rating as the sum of the query values over the population, capped at 1. Each occupant's query is written into shared query data, and a failed query contributes the previous occupant's values again. With no population the rating is 1; a zero sum or no lists gives 0.
    fn system_rating(&self, school: bool) -> f32 {
        let lists = if school { &self.occupant_lists_318 } else { &self.occupant_lists_330 };
        if lists.borrow().is_empty() {
            return 0.0;
        }
        let mut q = empty_query();
        let mut served = 0u32;
        let mut i = 0usize;
        while i < lists.borrow().len() {
            let list = lists.borrow()[i].clone();
            for occ in &list {
                if school {
                    ResidentialSimulatorInterface::get_school_query_data(self, Some(occ), &mut q);
                } else {
                    ResidentialSimulatorInterface::get_hospital_query_data(self, Some(occ), &mut q);
                }
                served = served.wrapping_add(q.property_b_2c);
            }
            i += 1;
        }
        if served == 0 {
            return 0.0;
        }
        let pop = self.population().cast_signed();
        if pop == 0 {
            return 1.0;
        }
        let v = served.to_f32_lossy() / pop.to_f32_lossy();
        if 1.0 < v { 1.0 } else { v }
    }

    /// Zeroes the output totals. For each occupant that belongs to any group in the filter (an empty filter matches nothing), adds its school or hospital query into the totals, summing the integer fields and the funds float. Returns the number of occupants counted.
    pub fn get_system_totals(
        &self,
        lists: &RefCell<Vec<Vec<Rc<dyn OccupantInterface>>>>,
        out: &mut ResidentialSimulatorQueryData,
        school: bool,
        groups: &[u32],
    ) -> i32 {
        let mut tmp = empty_query();
        out.property_c_38 = 0;
        out.float_property_3c = 0.0;
        out.tract_quotient_30 = 0;
        out.tract_ceil_quotient_34 = 0;
        out.property_a_28 = 0;
        out.property_b_2c = 0;
        let mut n = 0i32;
        let mut i = 0usize;
        while i < lists.borrow().len() {
            let list = lists.borrow()[i].clone();
            for occ in &list {
                if !groups.iter().any(|&g| occ.is_occupant_group(g)) {
                    continue;
                }
                if school {
                    ResidentialSimulatorInterface::get_school_query_data(self, Some(occ), &mut tmp);
                } else {
                    ResidentialSimulatorInterface::get_hospital_query_data(self, Some(occ), &mut tmp);
                }
                out.property_a_28 = out.property_a_28.wrapping_add(tmp.property_a_28);
                out.property_b_2c = out.property_b_2c.wrapping_add(tmp.property_b_2c);
                out.tract_quotient_30 = out.tract_quotient_30.wrapping_add(tmp.tract_quotient_30);
                out.tract_ceil_quotient_34 = out.tract_ceil_quotient_34.wrapping_add(tmp.tract_ceil_quotient_34);
                out.property_c_38 = out.property_c_38.wrapping_add(tmp.property_c_38);
                out.float_property_3c += tmp.float_property_3c;
                n = n.wrapping_add(1);
            }
            i += 1;
        }
        n
    }

    /// The two budget purposes: school (0xea5654b6, 0x4a5654ba), health (0xca565486, 0xea56549e).
    fn purposes(school: bool) -> (u32, u32) {
        if school { (PURPOSE_TRUE, PURPOSE_SCHOOL_B) } else { (PURPOSE_FALSE, PURPOSE_HEALTH_B) }
    }

    /// Sets an occupant's funding percentages for both purposes. For the first purpose's budget item, sets the department's local funding percent; the same is done for the second. If the department is missing, the function returns without marking the occupant as changed. Otherwise it marks the occupant as changed at the end.
    pub fn set_occupant_funding_impl(&self, occ: &dyn OccupantInterface, a: &Percentage, b: &Percentage, school: bool) {
        let h = occ.as_property_holder();
        let mut item = BudgetSimulator_BudgetItem::default();
        let (p1, p2) = Self::purposes(school);
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        if bs.get_budget_item_for_purpose(h.as_ref(), p1, &mut item) {
            let Some(db) = bs.get_department_budget(item.department_id) else { return };
            db.set_local_funding_percent(h.as_ref(), a, p1);
            if bs.get_budget_item_for_purpose(h.as_ref(), p2, &mut item) {
                let Some(db) = bs.get_department_budget(item.department_id) else { return };
                db.set_local_funding_percent(h.as_ref(), b, p2);
            }
        }
        self.set_dirty_flag(1);
    }

    /// Reads an occupant's raw funding percentages for two purposes. If the first purpose has no budget item, both values are 1.0. Otherwise, with the department present (if it is missing the outputs are left unset), each value is the item's local funds if the occupant is locally funded, or else the department's funding value. The second purpose follows the same rule, defaulting to 1.0 when it has no item.
    pub fn get_raw_occupant_funding_percentages(
        &self,
        occ: &dyn OccupantInterface,
        a: &mut Percentage,
        b: &mut Percentage,
        school: bool,
    ) {
        let h = occ.as_property_holder();
        let mut item = BudgetSimulator_BudgetItem::default();
        let (p1, p2) = Self::purposes(school);
        let bs = self.budget_sim.borrow().clone().expect("+0x158 null (the original crashes)");
        if !bs.get_budget_item_for_purpose(h.as_ref(), p1, &mut item) {
            *a = Percentage(1.0);
            *b = Percentage(1.0);
            return;
        }
        let Some(db) = bs.get_department_budget(item.department_id) else { return };
        *a = if db.is_locally_funded_object_in_department(h.as_ref(), p1) {
            Percentage(item.local_funding)
        } else {
            db.get_funding_percentage()
        };
        if !bs.get_budget_item_for_purpose(h.as_ref(), p2, &mut item) {
            *b = Percentage(1.0);
            return;
        }
        let Some(db) = bs.get_department_budget(item.department_id) else { return };
        *b = if db.is_locally_funded_object_in_department(h.as_ref(), p2) {
            Percentage(item.local_funding)
        } else {
            db.get_funding_percentage()
        };
    }

    /// Ends a school or health strike. Returns false if there is no current strike; otherwise ends the strike using the number of days since the department's recorded date.
    fn end_department_strike(&self, school: bool) -> bool {
        let on = if school {
            ResidentialSimulatorInterface::school_is_on_strike(self)
        } else {
            ResidentialSimulatorInterface::health_is_on_strike(self)
        };
        if !on {
            return false;
        }
        let day = self.today();
        let mut d = if school { self.school.borrow_mut() } else { self.health.borrow_mut() };
        let reason = day.wrapping_sub(d.strike_start_day.cast_unsigned());
        self.end_strike(&mut d, reason)
    }

    /// Computes a tract's quotient as the average of the three rating grids, weighted by the population of the three wealth levels: (p0·e0 + p1·e1 + p2·e2) / total population, with the population total summed as 16-bit. Returns 0 when there is no population.
    pub fn get_tract_quotient(
        eq: &[Rc<dyn SimGridInterface<f32>>; 3],
        pop: &[Rc<dyn SimGridInterface<u16>>; 3],
        x: u32,
        z: u32,
    ) -> f32 {
        let (x, z) = (x.cast_signed(), z.cast_signed());
        let t0 = pop[0].get_tract_value(x, z);
        let t1 = pop[1].get_tract_value(x, z);
        let s = t1.wrapping_add(t0);
        let t2 = pop[2].get_tract_value(x, z);
        let total = t2.wrapping_add(s);
        if total == 0 {
            return 0.0;
        }
        let e0 = eq[0].get_tract_value(x, z);
        let p0 = pop[0].get_tract_value(x, z);
        let v = f32::from(p0) * e0;
        let e1 = eq[1].get_tract_value(x, z);
        let p1 = pop[1].get_tract_value(x, z);
        let v = f32::from(p1) * e1 + v;
        let e2 = eq[2].get_tract_value(x, z);
        let p2 = pop[2].get_tract_value(x, z);
        div_x86(f32::from(p2) * e2 + v, f32::from(total))
    }

    /// Fills the output grid with each tract's quotient, computed as in the tract quotient, truncated to an integer and stored back as a float. The grid dimensions are re-read on each pass and compared as unsigned values. Also records the minimum (starting at 255) and maximum (starting at 0) values into the outputs.
    pub fn average_grids(
        eq: &[Rc<dyn SimGridInterface<f32>>; 3],
        pop: &[Rc<dyn SimGridInterface<u16>>; 3],
        out: &dyn SimGridInterface<f32>,
        min: Option<&mut f32>,
        max: Option<&mut f32>,
    ) {
        let mut mn = 255.0f32;
        let mut mx = 0.0f32;
        if out.get_tract_count_x() != 0 {
            let mut x = 0u32;
            loop {
                if out.get_tract_count_z() != 0 {
                    let mut z = 0u32;
                    loop {
                        let (xi, zi) = (x.cast_signed(), z.cast_signed());
                        let t0 = pop[0].get_tract_value(xi, zi);
                        let t1 = pop[1].get_tract_value(xi, zi);
                        let s = t1.wrapping_add(t0);
                        let t2 = pop[2].get_tract_value(xi, zi);
                        let total = t2.wrapping_add(s);
                        let q = if total == 0 {
                            0
                        } else {
                            let e0 = eq[0].get_tract_value(xi, zi);
                            let p0 = pop[0].get_tract_value(xi, zi);
                            let v = f32::from(p0) * e0;
                            let e1 = eq[1].get_tract_value(xi, zi);
                            let p1 = pop[1].get_tract_value(xi, zi);
                            let v = f32::from(p1) * e1 + v;
                            let e2 = eq[2].get_tract_value(xi, zi);
                            let p2 = pop[2].get_tract_value(xi, zi);
                            cvtt32(div_x86(f32::from(p2) * e2 + v, f32::from(total)))
                        };
                        let v = q.to_f32_lossy();
                        mn = if v < mn { v } else { mn };
                        mx = if v > mx { v } else { mx };
                        out.set_tract_value(xi, zi, v);
                        z += 1;
                        if z >= out.get_tract_count_z().cast_unsigned() {
                            break;
                        }
                    }
                }
                x += 1;
                if x >= out.get_tract_count_x().cast_unsigned() {
                    break;
                }
            }
        }
        if let Some(m) = min {
            *m = mn;
        }
        if let Some(m) = max {
            *m = mx;
        }
    }

    /// Returns the minimum and maximum cell coordinates of the EQ or HQ quotient. Without population, all results are zero and false. Otherwise, over the tracts with population, it finds the smallest quotient (starting bound 200) and the largest (starting bound -200), and returns each one's center cell as tract size times the index plus half the tract size. Without any populated tract, the coordinates are zero.
    #[allow(clippy::too_many_arguments)]
    fn min_and_max_cell_coords(
        &self,
        eq: &[Rc<dyn SimGridInterface<f32>>; 3],
        min_x: &mut u32,
        min_z: &mut u32,
        max_x: &mut u32,
        max_z: &mut u32,
        min_v: &mut f32,
        max_v: &mut f32,
    ) -> bool {
        if ResidentialSimulatorInterface::get_population(self) == 0 {
            *max_x = 0;
            *min_x = 0;
            *max_z = 0;
            *min_z = 0;
            *min_v = 0.0;
            *max_v = 0.0;
            return false;
        }
        let pop = self.pop_grids3();
        let cx = eq[0].get_tract_count_x();
        let cz = eq[0].get_tract_count_z();
        *min_v = 200.0;
        *max_v = -200.0;
        let (mut ax, mut az, mut bx, mut bz) = (0i32, 0i32, 0i32, 0i32);
        let mut x = 0i32;
        while x != cx {
            let mut z = 0i32;
            while z != cz {
                let any = pop[0].get_tract_value(x, z) != 0
                    || pop[1].get_tract_value(x, z) != 0
                    || pop[2].get_tract_value(x, z) != 0;
                if any {
                    let q = Self::get_tract_quotient(eq, &pop, x.cast_unsigned(), z.cast_unsigned());
                    if *min_v > q {
                        *min_v = q;
                        ax = x;
                        az = z;
                    }
                    if q > *max_v {
                        *max_v = q;
                        bx = x;
                        bz = z;
                    }
                }
                z = z.wrapping_add(1);
            }
            x = x.wrapping_add(1);
        }
        let cell = |t: i32| {
            let a = eq[0].get_tract_size().wrapping_mul(t);
            let h = eq[0].get_tract_size() / 2;
            h.wrapping_add(a).cast_unsigned()
        };
        *min_x = cell(ax);
        *min_z = cell(az);
        *max_x = cell(bx);
        *max_z = cell(bz);
        true
    }

    /// Returns the global EQ or HQ quotient. Without population it returns 0; otherwise it sums each tract's weighted rating (p0·e0 + p1·e1 + p2·e2) over the population.
    fn global_quotient(&self, eq: &[Rc<dyn SimGridInterface<f32>>; 3]) -> f32 {
        if ResidentialSimulatorInterface::get_population(self) == 0 {
            return 0.0;
        }
        let pop = self.pop_grids3();
        let cx = eq[0].get_tract_count_x();
        let cz = eq[0].get_tract_count_z();
        let mut sum = 0.0f32;
        if cx != 0 {
            let mut x = 0i32;
            loop {
                let mut z = 0i32;
                while cz != z {
                    let e0 = eq[0].get_tract_value(x, z);
                    let p0 = pop[0].get_tract_value(x, z);
                    let v = f32::from(p0) * e0;
                    let e1 = eq[1].get_tract_value(x, z);
                    let p1 = pop[1].get_tract_value(x, z);
                    let v = f32::from(p1) * e1 + v;
                    let e2 = eq[2].get_tract_value(x, z);
                    let p2 = pop[2].get_tract_value(x, z);
                    sum += f32::from(p2) * e2 + v;
                    z = z.wrapping_add(1);
                }
                x = x.wrapping_add(1);
                if x == cx {
                    break;
                }
            }
        }
        let pop = ResidentialSimulatorInterface::get_population(self).to_f32_lossy();
        div_x86(sum, pop)
    }

    /// Returns the quotient for a single cell. The cell coordinates are converted to a tract by integer division by the tract size, and the tract quotient is then computed.
    fn cell_quotient(&self, eq: &[Rc<dyn SimGridInterface<f32>>; 3], x: u32, z: u32) -> f32 {
        let tx = x / eq[0].get_tract_size().cast_unsigned();
        let tz = z / eq[0].get_tract_size().cast_unsigned();
        Self::get_tract_quotient(eq, &self.pop_grids3(), tx, tz)
    }

    /// Returns the cell's value from the rating grid for its wealth level, where the grid index is the wealth level minus one, cast to a byte. The index is not range-checked. The value is read from the cell's tract.
    fn cell_by_wealth(cells: &[GradeCellF32; 3], x: u32, z: u32, w: u32) -> f32 {
        let g0 = cells[0].borrow().clone().expect("grade null (the original crashes)");
        let tx = x / g0.get_tract_size().cast_unsigned();
        let tz = z / g0.get_tract_size().cast_unsigned();
        let i = (w.trunc::<u8>()).wrapping_sub(1) as usize;
        let g = cells[i].borrow().clone().expect("grade null (the original crashes)");
        g.get_tract_value(tx.cast_signed(), tz.cast_signed())
    }

    /// Returns the cell's life expectancy. Without the tuning example it returns 0. Otherwise the life-expectancy curve (default from (0, 0) to (200, 200)) is evaluated at the cell's health quotient and truncated to an 8-bit integer.
    pub fn get_cell_life_expectancy_impl(&self, x: u32, z: u32) -> i32 {
        if tuning_exemplar().is_none() {
            return 0;
        }
        let c = tuning_curve(GridPoint { x: 200.0, y: 200.0 }, PROP_LIFE_EXPECTANCY_CURVE);
        let hq = ResidentialSimulatorInterface::get_cell_hq(self, x, z);
        i32::from((curve_output(&c, hq).trunc_sat::<i32>()).trunc::<u8>())
    }

    /// Returns the cell's workforce fraction. Without the exemplar it returns 0. Otherwise the workforce curve (default from (0, 0) to (200, 100): life expectancy in, percentage out) is evaluated at the cell's life expectancy and multiplied by 0.01, giving a fraction rather than a percentage.
    pub fn get_cell_workforce_percent_impl(&self, x: u32, z: u32) -> f32 {
        if tuning_exemplar().is_none() {
            return 0.0;
        }
        let c = tuning_curve(GridPoint { x: 200.0, y: 100.0 }, PROP_WORKFORCE_CURVE);
        let le = ResidentialSimulatorInterface::get_cell_life_expectancy(self, x, z).trunc::<u8>();
        curve_output(&c, f32::from(le)) * WORKFORCE_PERCENT_SCALE
    }

    /// Returns the global workforce fraction, computed like the cell version but using the global life expectancy.
    pub fn get_global_workforce_percent_impl(&self) -> f32 {
        if tuning_exemplar().is_none() {
            return 0.0;
        }
        let c = tuning_curve(GridPoint { x: 200.0, y: 100.0 }, PROP_WORKFORCE_CURVE);
        let le = ResidentialSimulatorInterface::get_global_le(self).trunc::<u8>();
        // Scales the curve output by 0.01 to turn the percentage into a fraction, as in the cell version.
        curve_output(&c, f32::from(le)) * WORKFORCE_PERCENT_SCALE
    }

    /// Returns the global life expectancy. Without the tuning example it returns 0. Otherwise the life-expectancy curve is evaluated at the global health quotient and truncated to an 8-bit integer.
    pub fn get_global_le_impl(&self) -> i32 {
        if tuning_exemplar().is_none() {
            return 0;
        }
        let c = tuning_curve(GridPoint { x: 200.0, y: 200.0 }, PROP_LIFE_EXPECTANCY_CURVE);
        let hq = ResidentialSimulatorInterface::get_global_hq(self);
        i32::from((curve_output(&c, hq).trunc_sat::<i32>()).trunc::<u8>())
    }

    /// Returns the average new age for a wealth level: 25, 30 and 25 by default, or the values from the tuning exemplar when it is present, stored as bytes. The index is the wealth level minus one, cast to a byte.
    pub fn get_average_new_age_by_wealth_impl(&self, w: u32) -> i32 {
        let mut ages = [25u8, 30, 25];
        let i = (w.trunc::<u8>()).wrapping_sub(1) as usize;
        if let Some((_ex, h)) = tuning_exemplar() {
            for (k, id) in PROP_NEW_AGES.iter().enumerate() {
                prop_u8(&*h, *id, &mut ages[k]);
            }
        }
        i32::from(ages[i])
    }

    /// Placeholder: does nothing.
    pub fn track_tracts(&self) {}

    /// Placeholder: does nothing.
    pub fn output_tract_info(&self, _p: GridPoint<u32>) {}
}

#[cfg(test)]
mod tests_common;
#[cfg(test)]
mod tests_population_served;
#[cfg(test)]
mod tests_quality;
#[cfg(test)]
mod tests_save_load;
#[cfg(test)]
mod tests_state;
#[cfg(test)]
mod tests_tunables;
/// `get_cell_workforce_percent` and `get_global_workforce_percent` return a fraction: the workforce curve's output times 0.01. When the tuning exemplar is present but the curve properties are not, both curves keep their defaults ({(0, 0), (200, 200)} for life expectancy and {(0, 0), (100, 100)} for workforce). So an HQ of 50 gives a life expectancy of 50 and a workforce of 0.5. The demand census multiplies residential units by this value.
#[cfg(test)]
mod tests_workforce;

/// The Opera House's school capacity.
#[cfg(test)]
mod tests_opera_house_capacity {
    use super::*;

    /// The original reads the exemplar's 1200 as is (a data bug, no code path changes it).
    #[test]
    fn b0426_original_keeps_the_shipped_capacity() {
        let ty = Some(OPERA_HOUSE_BUILDING_TYPE);
        assert_eq!(community_school_capacity(ty, PROP_SCHOOL_CAPACITY, 1200), 1200);
    }
}

#[cfg(test)]
mod tests_plain_state;
