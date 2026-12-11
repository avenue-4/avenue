//! Simulator for the air, water, garbage and radiation tract grids (16-bit values), the garbage buildings (water treatment plants, incinerators, waste-to-energy plants, recycling centers), the sanitation department budget, and the garbage bookkeeping for the month.
//! Holds two groups of four grids, four occupant lists whose lengths give the building counts, four visual effect vectors with an iterator over them, the department budget, two response curves, the counters, a daily cell iterator, four message flags, the worst tracts, the funding effect, the garbage supply and the landfill capacity.

use ::av_lib::load_save_help::LoadError;
use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::{Mutex, MutexGuard};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{
    RandomIterator, read_occupant_list, read_random_iterator, write_occupant_list, write_random_iterator,
};
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Interface ID of the message-target interface. Querying it returns the sub-object at offset 8.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// The agent name of Init (the inline EngineString of 22 chars built on the stack).
pub const AGENT_NAME: &str = "cSC4PollutionSimulator";

/// The five notifications Init registers and Shutdown removes, in this order.
pub const NOTIFICATIONS: Subscriptions =
    subscriptions![msg::OccupantInserted, msg::OccupantRemoved, msg::CityPostInit, msg::ReloadTunables, msg::ViewLevel];

/// Instance IDs of the grids (Init: `v4 - 1982481424` and `v4 + 1238744128`).
pub const AUX_GRID_INSTANCE: u32 = 0x89d5_bbf0;
pub const POLLUTION_GRID_INSTANCE: u32 = 0x49d5_bc40;

/// The exemplar of the tunables (`ReadSimulatorTunableValues`, `EndOfCycle`).
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xc911_e35b };
/// IID of the `GetResource` of `SL::spRM` (cISCResExemplar).
pub const IID_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// The department budget (Init: CreateDepartmentBudget(0x6a42a8f5, 0x4a357eaf)).
pub const BUDGET_DEPARTMENT: u32 = 0x6a42_a8f5;
pub const BUDGET_GROUP: u32 = 0x4a35_7eaf;
/// The string table group of the department and line item names.
pub const BUDGET_NAME_GROUP: u32 = 0x6a3f_f01c;

/// The history series `EndOfCycle` records (0xea110138 also gets queue length 2 in Init).
pub const HISTORY_AIR: u32 = 0x0a11_00e8;
pub const HISTORY_WATER: u32 = 0xea11_0130;
pub const HISTORY_GARBAGE: u32 = 0xea11_0134;
pub const HISTORY_F230: u32 = 0xea11_0137;
pub const HISTORY_AIR_PLUS: u32 = 0xea11_0138;

/// The messages `EndOfCycle` posts for the flags in `flags`, and the end of cycle (data 8).
pub const MSG_FLAG_328: u32 = <msg::Flag328 as MessageId>::ID;
pub const MSG_FLAG_329: u32 = 0xfa6d_d0bb;
pub const MSG_FLAG_32A: u32 = 0x5a6d_d1aa;
pub const MSG_FLAG_32B: u32 = 0xda6d_d2cb;
pub const MSG_END_OF_CYCLE: u32 = <msg::UtilityStatus as MessageId>::ID;

/// Maximum sanitation funding percentage: 1.2 as an f32.
pub const MAX_SANITATION_FUNDING_PERCENTAGE: Percentage = Percentage(f32::from_bits(0x3f99_999a));
/// `kPercentageZero` (`_ZL18kPercentageZero_5`, 0 in the same static initializer).
pub const K_PERCENTAGE_ZERO: f32 = 0.0;

/// The class statics of PollutionSimulator (`__DATA`; one set for the process).
pub struct PollutionStatics {
    /// Whether the process-wide static initialization has already run.
    pub static_initialized: bool,
    /// Update period, stored as a 16-bit value.
    pub update_period: u16,
    pub prop_request_curve: Option<Box<ResponseCurve>>,
    pub wp_effect_alpha_curve: Option<Box<ResponseCurve>>,
    pub ap_effect_alpha_curve: Option<Box<ResponseCurve>>,
    pub rp_effect_alpha_curve: Option<Box<ResponseCurve>>,
    pub gp_effect_alpha_curve: Option<Box<ResponseCurve>>,
    pub garbage_transport_capacity: Option<Box<ResponseCurve>>,
    pub traffic_air_factor: f32,
    pub max_garbage_pollute_for_ui: u32,
    pub max_air_pollute_for_ui: u32,
    pub max_water_pollute_for_ui: u32,
    pub max_radiation_pollute_for_ui: u32,
    pub max_air_pollution_delta: u32,
    pub max_water_pollution_delta: u32,
    pub air_polluted_threshold: u32,
    pub water_polluted_threshold: u32,
    pub garbage_polluted_threshold: u32,
    pub radiation_polluted_threshold: u32,
    pub garbage_abduction_amount: u32,
    pub garbage_scaling_factor: f32,
    pub landfill_tile_capacity: u32,
    pub max_garbage_on_valve: u32,
}

impl PollutionStatics {
    const ZERO: Self = Self {
        static_initialized: false,
        update_period: 0,
        prop_request_curve: None,
        wp_effect_alpha_curve: None,
        ap_effect_alpha_curve: None,
        rp_effect_alpha_curve: None,
        gp_effect_alpha_curve: None,
        garbage_transport_capacity: None,
        traffic_air_factor: 0.0,
        max_garbage_pollute_for_ui: 0,
        max_air_pollute_for_ui: 0,
        max_water_pollute_for_ui: 0,
        max_radiation_pollute_for_ui: 0,
        max_air_pollution_delta: 0,
        max_water_pollution_delta: 0,
        air_polluted_threshold: 0,
        water_polluted_threshold: 0,
        garbage_polluted_threshold: 0,
        radiation_polluted_threshold: 0,
        garbage_abduction_amount: 0,
        garbage_scaling_factor: 0.0,
        landfill_tile_capacity: 0,
        max_garbage_on_valve: 0,
    };
}

static STATICS: Mutex<PollutionStatics> = Mutex::new(PollutionStatics::ZERO);

/// The class statics (a poisoned lock is taken as is: the data stays valid).
pub fn statics() -> MutexGuard<'static, PollutionStatics> {
    STATICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A random iterator in its starting state: mode 1, dirty, rect 0, step 1.
fn fresh_iterator() -> RandomIterator {
    RandomIterator { valid: 1, flags: 1, state: 1, current: 0, step: 1, ..Default::default() }
}

/// One of the worst tracts (`worst_tracts`): x, z (u16) and the value (u32).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorstTract {
    pub x: u16,
    pub z: u16,
    pub value: u32,
}

/// `SL::spMS2`: the framework's server or a wrapped trait object.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// PostMessage2(type, d1, 0, 0, 0, nullptr) through `SL::spMS2`.
fn post_message2(msg_type: u32, d1: u32) {
    let ms2 = sl_ms2();
    let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    ::av_lib::utility::broadcast_message2(msg_type, d1, 0, 0, 0, None, &svc);
}

// Reads a property through the holder's GetProperty call. If there is no value, it gives false
// and leaves the output alone. Unlike the original game, which would dereference it, a null holder
// gives false here.

/// Reads the float32 value of property `id` from the holder into `out`, returning whether it was found.
fn prop_f32(h: Option<&dyn PropertyHolderInterface>, id: u32, out: &mut f32) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_float32(out) & 0xff != 0,
        None => false,
    }
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, unsigned int&):
/// `GetValUint32`.
fn prop_u32(h: Option<&dyn PropertyHolderInterface>, id: u32, out: &mut u32) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// Evaluates the response curve at the given input and returns the output value.
fn response_curve_output(curve: &ResponseCurve, input: f32) -> f32 {
    curve.get_output_value(input)
}

/// Creates a new i16 simulation grid for the given tract size and instance ID, starting with one reference and marked initialized.
fn new_grid(tract_size: i32, instance: u32) -> Rc<dyn SimGridInterface<i16>> {
    let g = SimGrid::<i16>::new();
    framework::refcount::add_ref(&*g); // Takes an additional reference on the grid.
    SimGridInterface::init(&*g);
    let g: Rc<dyn SimGridInterface<i16>> = g;
    g.set_tract_size(tract_size);
    g.set_instance_id(instance);
    g
}

/// The visual effects of one 8x8-cell layer.
type EffectList = RefCell<Vec<Option<Rc<dyn VisualEffectInterface>>>>;

/// Plain-data core of [`PollutionSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct PollutionState {
    pub initialized: bool,
    /// Set by Read; Init then keeps the grids and counters it read.
    pub loaded: bool,
    /// The cell of the daily iterator (tract x2).
    pub cell_x: u32,
    pub cell_z: u32,
    /// A `RandomIterator` of the visual effects (`UpdatePollutionVisualEffect`).
    pub effect_iterator: RandomIterator,
    /// Property 0x0911e2e8 and property 0x0911e2e9.
    pub curve_1c8: ResponseCurve,
    pub curve_1e8: ResponseCurve,
    /// The recycling center count when last counted.
    pub recycling_center_count: i32,
    pub average_air_value: i32,
    pub average_water_value: i32,
    /// The cycle's air and water sums (divided by `sample_count` in `EndOfCycle`).
    pub air_sum: i32,
    pub water_sum: i32,
    /// The cycle's water demand and water treated sums (copied to the next two fields in
    /// `EndOfCycle`).
    pub water_demand_sum: i32,
    pub water_treated_sum: i32,
    pub prev_water_demand_sum: i32,
    pub prev_water_treated_sum: i32,
    /// The cycle's sample count.
    pub sample_count: u32,
    pub radiation_sum: i32,
    pub average_garbage_value: u16,
    pub monthly_incinerator_capacity: i32,
    pub monthly_waste_to_energy_capacity: i32,
    /// A percentage: the recycling center effect.
    pub recycling_center_effect: f32,
    /// The uncollected garbage flag.
    pub garbage_uncollected: u8,
    pub total_garbage_uncollected: i32,
    /// Garbage counters: sint64 values, with one float64 among them.
    pub garbage_produced: i64,
    pub garbage_imported: i64,
    pub garbage_exported: i64,
    pub garbage_recycled: f64,
    pub garbage_incinerated: i64,
    pub garbage_converted_to_energy: i64,
    pub garbage_landfilled: i64,
    /// The garbage of the previous month.
    pub garbage_produced_prev_month: i64,
    pub garbage_imported_prev_month: i64,
    pub garbage_exported_prev_month: i64,
    pub garbage_recycled_prev_month: f64,
    pub garbage_incinerated_prev_month: i64,
    pub garbage_converted_to_energy_prev_month: i64,
    pub garbage_landfilled_prev_month: i64,
    /// A sint32 and a uint32, saved in the order uint32 then sint32.
    pub garbage_export_capacity: i32,
    pub garbage_abducted: u32,
    pub garbage_abducted_prev_month: u32,
    pub active_landfill_count: u32,
    pub value_2d0: i64,
    pub sanitation_expense: i64,
    /// Property 0xaa1f8ab7.
    pub expense_per_garbage: f32,
    /// Tracts per day = tracts / (mUpdatePeriod / 2).
    pub cells_per_day: i32,
    /// A `RandomIterator` of the daily cells.
    pub iterator: RandomIterator,
    /// The flags `EndOfCycle` turns into messages (cleared as one u32).
    pub flags: [u8; 4],
    pub show_effects: u8,
    /// The worst air, water and garbage tracts.
    pub worst_tracts: [WorstTract; 3],
    /// A percentage, applied at the end of each cycle.
    pub funding_effect: f32,
    pub garbage_supply: i32,
    pub garbage_capacity: i32,
}

impl PollutionState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            loaded: false,
            cell_x: 0,
            cell_z: 0,
            effect_iterator: fresh_iterator(),
            curve_1c8: ResponseCurve::new(),
            curve_1e8: ResponseCurve::new(),
            recycling_center_count: 0,
            average_air_value: 0,
            average_water_value: 0,
            air_sum: 0,
            water_sum: 0,
            water_demand_sum: 0,
            water_treated_sum: 0,
            prev_water_demand_sum: 0,
            prev_water_treated_sum: 0,
            sample_count: 0,
            radiation_sum: 0,
            average_garbage_value: 0,
            monthly_incinerator_capacity: 0,
            monthly_waste_to_energy_capacity: 0,
            recycling_center_effect: K_PERCENTAGE_ZERO,
            garbage_uncollected: 0,
            total_garbage_uncollected: 0,
            garbage_produced: 0,
            garbage_imported: 0,
            garbage_exported: 0,
            garbage_recycled: 0.0,
            garbage_incinerated: 0,
            garbage_converted_to_energy: 0,
            garbage_landfilled: 0,
            garbage_produced_prev_month: 0,
            garbage_imported_prev_month: 0,
            garbage_exported_prev_month: 0,
            garbage_recycled_prev_month: 0.0,
            garbage_incinerated_prev_month: 0,
            garbage_converted_to_energy_prev_month: 0,
            garbage_landfilled_prev_month: 0,
            garbage_export_capacity: 0,
            garbage_abducted: 0,
            garbage_abducted_prev_month: 0,
            active_landfill_count: 0,
            value_2d0: 0,
            sanitation_expense: 0,
            expense_per_garbage: 0.0,
            cells_per_day: 0,
            iterator: fresh_iterator(),
            flags: [0; 4],
            show_effects: 1,
            worst_tracts: [WorstTract::default(); 3],
            funding_effect: 0.0,
            garbage_supply: 0,
            garbage_capacity: 0,
        }
    }
}

/// Tears down the simulator: frees the random-iterator vectors, both curves and the four effect vectors, releases the budget, and clears the four occupant lists. The fields are dropped by Rust's `Drop`.
pub struct PollutionSimulator {
    /// Self handle: `me_rc` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    ref_count: framework::refcount::RefCount,
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub ordinance_sim: RefCell<Option<Rc<dyn OrdinanceSimulatorInterface>>>,
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    pub traffic_sim: RefCell<Option<Rc<dyn TrafficSimulatorInterface>>>,
    pub residential_sim: RefCell<Option<Rc<dyn ResidentialSimulatorInterface>>>,
    pub neighbors_sim: RefCell<Option<Rc<dyn NeighborsSimulatorInterface>>>,
    pub power_sim: RefCell<Option<Rc<dyn PowerSimulatorInterface>>>,
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// Unlike the original game, this does not add a reference to the landfill developer.
    pub landfill_developer: RefCell<Option<Rc<dyn LandfillDeveloperInterface>>>,
    /// Four grids, instance 0x89d5bbf0 + i, tract size 2; [3] is the radiation grid
    /// (`GetPollutionGrid` with type 3).
    pub aux_grids: [RefCell<Option<Rc<dyn SimGridInterface<i16>>>>; 4],
    /// Air, water, garbage and a fourth grid, instance 0x49d5bc40 + i, tract size 2 (1 for the
    /// garbage grid).
    pub pollution_grids: [RefCell<Option<Rc<dyn SimGridInterface<i16>>>>; 4],
    pub water_treatment_plants: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    pub incinerators: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    pub waste_to_energy_buildings: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    pub recycling_centers: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    /// A list of visual effects, one per 8x8 cells.
    pub effects: [EffectList; 4],
    /// The sanitation department budget.
    pub budget: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<PollutionState>,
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

impl PollutionSimulator {
    state_accessors! {
        initialized, set_initialized: bool;
        loaded, set_loaded: bool;
        cell_x, set_cell_x: u32;
        cell_z, set_cell_z: u32;
        recycling_center_count, set_recycling_center_count: i32;
        average_air_value, set_average_air_value: i32;
        average_water_value, set_average_water_value: i32;
        air_sum, set_air_sum: i32;
        water_sum, set_water_sum: i32;
        water_demand_sum, set_water_demand_sum: i32;
        water_treated_sum, set_water_treated_sum: i32;
        prev_water_demand_sum, set_prev_water_demand_sum: i32;
        prev_water_treated_sum, set_prev_water_treated_sum: i32;
        sample_count, set_sample_count: u32;
        radiation_sum, set_radiation_sum: i32;
        average_garbage_value, set_average_garbage_value: u16;
        monthly_incinerator_capacity, set_monthly_incinerator_capacity: i32;
        monthly_waste_to_energy_capacity, set_monthly_waste_to_energy_capacity: i32;
        recycling_center_effect, set_recycling_center_effect: f32;
        garbage_uncollected, set_garbage_uncollected: u8;
        total_garbage_uncollected, set_total_garbage_uncollected: i32;
        garbage_produced, set_garbage_produced: i64;
        garbage_imported, set_garbage_imported: i64;
        garbage_exported, set_garbage_exported: i64;
        garbage_recycled, set_garbage_recycled: f64;
        garbage_incinerated, set_garbage_incinerated: i64;
        garbage_converted_to_energy, set_garbage_converted_to_energy: i64;
        garbage_landfilled, set_garbage_landfilled: i64;
        garbage_produced_prev_month, set_garbage_produced_prev_month: i64;
        garbage_imported_prev_month, set_garbage_imported_prev_month: i64;
        garbage_exported_prev_month, set_garbage_exported_prev_month: i64;
        garbage_recycled_prev_month, set_garbage_recycled_prev_month: f64;
        garbage_incinerated_prev_month, set_garbage_incinerated_prev_month: i64;
        garbage_converted_to_energy_prev_month, set_garbage_converted_to_energy_prev_month: i64;
        garbage_landfilled_prev_month, set_garbage_landfilled_prev_month: i64;
        garbage_export_capacity, set_garbage_export_capacity: i32;
        garbage_abducted, set_garbage_abducted: u32;
        garbage_abducted_prev_month, set_garbage_abducted_prev_month: u32;
        active_landfill_count, set_active_landfill_count: u32;
        value_2d0, set_value_2d0: i64;
        sanitation_expense, set_sanitation_expense: i64;
        expense_per_garbage, set_expense_per_garbage: f32;
        cells_per_day, set_cells_per_day: i32;
        show_effects, set_show_effects: u8;
        funding_effect, set_funding_effect: f32;
        garbage_supply, set_garbage_supply: i32;
        garbage_capacity, set_garbage_capacity: i32;
    }
}

impl PollutionSimulator {
    /// Creates the simulator with its fields zeroed or set to their starting values: services and flags 0, the four occupant lists empty, both random iterators in state 1 (mode 1, dirty, rect 0, step 1), effect vectors and budget empty, curves empty, the percentage at zero, one further field set to 1, and the grids unset.
    /// Fields that are otherwise uninitialized until Init start at zero.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(PollutionState::new()),
            ref_count: framework::refcount::RefCount::new(0),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            ordinance_sim: RefCell::new(None),
            zone_manager: RefCell::new(None),
            traffic_sim: RefCell::new(None),
            residential_sim: RefCell::new(None),
            neighbors_sim: RefCell::new(None),
            power_sim: RefCell::new(None),
            effects_manager: RefCell::new(None),
            landfill_developer: RefCell::new(None),
            aux_grids: Default::default(),
            pollution_grids: Default::default(),
            water_treatment_plants: RefCell::new(Vec::new()),
            incinerators: RefCell::new(Vec::new()),
            waste_to_energy_buildings: RefCell::new(Vec::new()),
            recycling_centers: RefCell::new(Vec::new()),
            effects: Default::default(),
            budget: RefCell::new(None),
        })
    }

    fn me_rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4PollutionSimulator outside its Rc")
    }

    fn target(&self) -> TargetRef {
        self.me_rc() as TargetRef
    }

    /// Runs Shutdown, then releases the object. Dropping the last Rc frees it.
    pub fn final_release(&self) {
        PollutionSimulatorInterface::shutdown(self);
    }

    /// Runs once. Registers `static_shutdown` with the shared the game services, sets the update period to 30, and creates an empty curve for each of the six static curves that is still null.
    /// If the game services are missing, nothing is registered.
    pub fn static_init(_data: *mut c_void) -> bool {
        {
            let mut st = statics();
            if st.static_initialized {
                return true;
            }
            st.static_initialized = true;
        }
        if let Some(app) = ctx().try_sc4() {
            app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        }
        let mut guard = statics();
        let st = &mut *guard;
        st.update_period = 30;
        for c in [
            &mut st.prop_request_curve,
            &mut st.wp_effect_alpha_curve,
            &mut st.ap_effect_alpha_curve,
            &mut st.rp_effect_alpha_curve,
            &mut st.gp_effect_alpha_curve,
            &mut st.garbage_transport_capacity,
        ] {
            if c.is_none() {
                *c = Some(Box::new(ResponseCurve::new()));
            }
        }
        true
    }

    /// Runs once. Deletes the six static curves in the same order as static init, and clears them.
    pub fn static_shutdown(_data: *mut c_void) -> bool {
        let mut st = statics();
        if !st.static_initialized {
            return true;
        }
        st.static_initialized = false;
        st.prop_request_curve = None;
        st.wp_effect_alpha_curve = None;
        st.ap_effect_alpha_curve = None;
        st.rp_effect_alpha_curve = None;
        st.gp_effect_alpha_curve = None;
        st.garbage_transport_capacity = None;
        true
    }

    /// Reads the tunable values. Defaults: traffic air factor 8, UI maxima 27000, 27000, 32000, 32000, deltas 50 and 50, thresholds 16000 three times and 1, abduction 5000, scaling 0.125, landfill tile 32767, valve 655340. The six static curves get the single point (0, 0), and the two member curves get (0, 1) and (1, 1).
    /// Then reads the exemplar tuning resource: floats and uints by property, and the eight curves from their properties under the same key.
    /// Always returns 0: the only path that would return a resource byte (an empty points vector) never occurs.
    pub fn read_simulator_tunable_values(&self) -> i32 {
        let one = f32::from_bits(0x3f80_0000);
        {
            let mut guard = statics();
            let st = &mut *guard;
            st.traffic_air_factor = f32::from_bits(0x4100_0000);
            st.max_garbage_pollute_for_ui = 27000;
            st.max_air_pollute_for_ui = 27000;
            st.max_water_pollute_for_ui = 32000;
            st.max_radiation_pollute_for_ui = 32000;
            st.max_air_pollution_delta = 50;
            st.max_water_pollution_delta = 50;
            st.air_polluted_threshold = 16000;
            st.water_polluted_threshold = 16000;
            st.garbage_polluted_threshold = 16000;
            st.radiation_polluted_threshold = 1;
            st.garbage_abduction_amount = 5000;
            st.garbage_scaling_factor = f32::from_bits(0x3e00_0000);
            st.landfill_tile_capacity = 32767;
            st.max_garbage_on_valve = 655340;
            let zero = [GridPoint { x: 0.0f32, y: 0.0f32 }];
            for c in [
                &mut st.prop_request_curve,
                &mut st.wp_effect_alpha_curve,
                &mut st.ap_effect_alpha_curve,
                &mut st.rp_effect_alpha_curve,
                &mut st.gp_effect_alpha_curve,
                &mut st.garbage_transport_capacity,
            ] {
                c.as_mut()
                    .expect("static curve null (StaticInit not run; the original does not test)")
                    .set_response_curve_data(&zero);
            }
        }
        let flat = [GridPoint { x: 0.0f32, y: one }, GridPoint { x: one, y: one }];
        self.st.borrow_mut().curve_1c8.set_response_curve_data(&flat);
        self.st.borrow_mut().curve_1e8.set_response_curve_data(&flat);
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(any) = rm.get_resource(&TUNING_KEY, IID_RES_EXEMPLAR) else { return 0 };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return 0 };
        let h = ex.as_isc_property_holder();
        let h = h.as_deref();
        {
            let mut guard = statics();
            let st = &mut *guard;
            prop_f32(h, 0x6950_1944, &mut st.traffic_air_factor);
            prop_u32(h, 0x4913_4bd4, &mut st.max_garbage_pollute_for_ui);
            prop_u32(h, 0x4913_4bdd, &mut st.max_air_pollute_for_ui);
            prop_u32(h, 0x0913_4be2, &mut st.max_water_pollute_for_ui);
            prop_u32(h, 0x8913_5044, &mut st.max_radiation_pollute_for_ui);
            prop_u32(h, 0x6a40_6201, &mut st.max_air_pollution_delta);
            prop_u32(h, 0x8a40_620b, &mut st.max_water_pollution_delta);
            prop_u32(h, 0x0913_519b, &mut st.garbage_polluted_threshold);
            prop_u32(h, 0xa913_51a6, &mut st.air_polluted_threshold);
            prop_u32(h, 0x0913_51ae, &mut st.water_polluted_threshold);
            prop_u32(h, 0x2913_51b5, &mut st.radiation_polluted_threshold);
            prop_u32(h, 0x0913_5479, &mut st.garbage_abduction_amount);
            prop_f32(h, 0x0913_5482, &mut st.garbage_scaling_factor);
        }
        let mut f = self.expense_per_garbage();
        prop_f32(h, 0xaa1f_8ab7, &mut f);
        self.set_expense_per_garbage(f);
        {
            let mut guard = statics();
            let st = &mut *guard;
            prop_u32(h, 0x4a65_2679, &mut st.max_garbage_on_valve);
            prop_u32(h, 0x4a65_267a, &mut st.landfill_tile_capacity);
            for (c, p) in [
                (&mut st.prop_request_curve, 0x69a4_37f6u32),
                (&mut st.wp_effect_alpha_curve, 0x0a10_c772),
                (&mut st.ap_effect_alpha_curve, 0x0a10_c773),
                (&mut st.rp_effect_alpha_curve, 0x0a10_c774),
                (&mut st.gp_effect_alpha_curve, 0x0a10_c775),
                (&mut st.garbage_transport_capacity, 0x8c19_c3e9),
            ] {
                c.as_mut()
                    .expect("static curve null (the original does not test)")
                    .set_response_curve_data_from_key(&TUNING_KEY, p);
            }
        }
        self.st.borrow_mut().curve_1c8.set_response_curve_data_from_key(&TUNING_KEY, 0x0911_e2e8);
        self.st.borrow_mut().curve_1e8.set_response_curve_data_from_key(&TUNING_KEY, 0x0911_e2e9);
        0
    }

    /// First step of the daily iterator, after a reset: returns (x, z) of the next cell and sets the state to 2 on the last one.
    /// An exhausted iterator returns 0 and the index instead of stale values.
    fn first_cell(it: &mut RandomIterator, carry: (i32, i32)) -> (i32, i32) {
        let (mut x, mut z) = carry;
        if it.valid == 2 {
            return (x, z);
        }
        if it.flags == 0 {
            let n = it.cells.len().trunc::<i32>();
            let idx = it.counter_30;
            z = 0;
            x = idx;
            if idx < n {
                it.counter_30 = idx + 1;
                let v = i32::from(it.cells[idx.wrap::<usize>()]);
                z = v & 0xff;
                x = v >> 8;
                if idx + 1 == n {
                    it.valid = 2;
                }
            } else {
                it.valid = 2;
            }
        } else {
            let n = it.modulus;
            let idx = it.counter_30;
            it.counter_30 = idx.wrapping_add(1);
            z = idx;
            if idx < n {
                let cur = it.step.wrapping_add(it.current) % n;
                it.current = cur;
                let w = 1 - it.rect.left + it.rect.right;
                x = cur % w + it.rect.left;
                z = cur / w + it.rect.top;
                if idx + 1 == n {
                    it.valid = 2;
                }
            } else {
                it.valid = 2;
            }
        }
        (x, z)
    }

    /// Returns the unused capacity: the current capacity of the kind, minus the used amount read from the occupant's property, floored at 0.
    /// The current capacity starts at 0.
    pub fn unused_capacity(
        &self,
        kind: u32,
        used_property: u32,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> Option<u32> {
        let mut current = 0u32;
        if !self.get_current_capacity(kind, occ, &mut current) {
            return None;
        }
        let occ = occ.expect("null occupant (the original does not test)");
        let h = occ.as_property_holder();
        let mut used = 0u32;
        if !prop_u32(h.as_deref(), used_property, &mut used) {
            return None;
        }
        Some(current.saturating_sub(used))
    }

    /// Computes the recycling effect. It is 0 when there are no recycling centers.
    /// Otherwise, centers with a current capacity are sorted largest first (a new one goes before the first it is greater than or equal to), and the list is replaced by that set, so others leave it.
    /// With a positive residential population, centers are walked while the population exceeds the summed served population (property 0x68ed1736): effect += served * capacity. The result is effect / max(population, total), or 0 when the total is not positive.
    /// All arithmetic is f32, in this order.
    pub fn calculate_recycling_center_effect(&self) {
        let res = self.residential_sim.borrow().clone().expect("this+0x50 null (the original does not test)");
        let population = res.get_population();
        if self.recycling_center_count() == 0 {
            self.set_recycling_center_effect(K_PERCENTAGE_ZERO);
            return;
        }
        let list: Vec<Option<Rc<dyn OccupantInterface>>> = self.recycling_centers.borrow().clone();
        let mut sorted: Vec<Option<Rc<dyn OccupantInterface>>> = Vec::new();
        let mut pct = Percentage(0.0);
        for occ in &list {
            if !self.get_recycling_center_current_capacity(occ.as_ref(), &mut pct) {
                continue;
            }
            let mut pos = sorted.len();
            for (i, other) in sorted.iter().enumerate() {
                let mut c = Percentage(0.0);
                if self.get_recycling_center_current_capacity(other.as_ref(), &mut c) && pct.0 >= c.0 {
                    pos = i;
                    break;
                }
            }
            sorted.insert(pos, occ.clone());
        }
        *self.recycling_centers.borrow_mut() = sorted;
        let list: Vec<Option<Rc<dyn OccupantInterface>>> = self.recycling_centers.borrow().clone();
        if population <= 0 || list.is_empty() {
            self.set_recycling_center_effect(K_PERCENTAGE_ZERO);
            return;
        }
        let pop = population.to_f32_lossy();
        let mut served = 0.0f32;
        let mut effect = 0.0f32;
        let mut total = 0.0f32;
        for occ in &list {
            let o = occ.as_ref().expect("null occupant in the list (the original does not test)");
            let h = o.as_property_holder();
            if prop_f32(h.as_deref(), 0x68ed_1736, &mut served) {
                let mut cap = Percentage(0.0);
                total += served;
                if self.get_recycling_center_current_capacity(Some(o), &mut cap) {
                    effect += served * cap.0;
                }
            }
            if !(pop > total) {
                break;
            }
        }
        if total > 0.0 {
            let m = if pop > total { pop } else { total };
            self.set_recycling_center_effect(effect / m);
        } else {
            self.set_recycling_center_effect(K_PERCENTAGE_ZERO);
        }
    }

    /// End-of-cycle update: computes the recycling effect and the uncollected flag, and the averages (unsigned division by the sample count, 0 without samples; the garbage average is a u16).
    /// Copies the averages into the previous-average fields, records five history entries, clears the counters, and sends a message for each raised flag, then clears the flags.
    /// Sets the funding effect to curve(funding * 100) * 0.01, using the curve of `TUNING_KEY` property 0x6911e2df. Finally sends the end-of-cycle message (data 8).
    pub fn end_of_cycle(&self) {
        self.calculate_recycling_center_effect();
        let n = self.sample_count();
        self.set_garbage_uncollected(u8::from(self.total_garbage_uncollected() != 0));
        // Every division is guarded by the same `n == 0` test; one `if` keeps the four together.
        #[allow(clippy::manual_checked_ops)]
        let (air, water, garbage, extra) = if n == 0 {
            (0u32, 0u32, 0u16, 0u32)
        } else {
            (
                self.air_sum().cast_unsigned() / n,
                self.water_sum().cast_unsigned() / n,
                (self.total_garbage_uncollected().cast_unsigned() / n).trunc::<u16>(),
                self.radiation_sum().wrapping_mul(100).cast_unsigned() / n,
            )
        };
        self.set_average_air_value(air.cast_signed());
        self.set_average_water_value(water.cast_signed());
        self.set_average_garbage_value(garbage);
        self.set_prev_water_demand_sum(self.water_demand_sum());
        self.set_prev_water_treated_sum(self.water_treated_sum());
        let hw = ctx().history_warehouse();
        hw.record_history_data(HISTORY_AIR, air.cast_signed());
        hw.record_history_data(HISTORY_WATER, self.average_water_value());
        hw.record_history_data(HISTORY_GARBAGE, i32::from(self.average_garbage_value()));
        hw.record_history_data(HISTORY_F230, self.radiation_sum());
        hw.record_history_data(HISTORY_AIR_PLUS, (extra.cast_signed()).wrapping_add(self.average_air_value()));
        self.set_sample_count(0);
        self.set_radiation_sum(0);
        self.set_water_demand_sum(0);
        self.set_water_treated_sum(0);
        self.set_air_sum(0);
        self.set_water_sum(0);
        let flags = self.st.borrow().flags;
        for (flag, msg) in flags.iter().zip([MSG_FLAG_328, MSG_FLAG_329, MSG_FLAG_32A, MSG_FLAG_32B]) {
            if *flag != 0 {
                post_message2(msg, 0);
            }
        }
        self.st.borrow_mut().flags = [0; 4];
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_key(&TUNING_KEY, 0x6911_e2df);
        let budget = self.budget.borrow().clone().expect("this+0x1c0 null (the original does not test)");
        let funding = budget.get_funding_percentage().0;
        let out = response_curve_output(&curve, funding * 100.0f32);
        self.set_funding_effect(out * f32::from_bits(0x3c23_d70a));
        post_message2(MSG_END_OF_CYCLE, 8);
    }
}

impl Object for PollutionSimulator {
    // Interface query dispatches the supported interface IDs in comparison order. AddRef increments the count.
    // Release decrements the count while it is 2 or more. Otherwise it runs final release and returns 0.
    framework::interfaces! { PollutionSimulator [ref_count => PollutionSimulator::final_release] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn PollutionSimulatorInterface,
        dyn PropRequester,
    } }
}

impl PollutionSimulatorInterface for PollutionSimulator {
    /// Initializes the simulator. Runs static init first.
    /// If not yet loaded: creates any null grids, clears counters, sets the recycling center count, and sets tracts per day to the tract count of grid 0x78 divided by (update period >> 1). Starts the daily iterator (mode 0, rect = the grid, reset) to get the first cell, stored in its position fields. Clears the flags and registers the requester with the property developer service.
    /// Once: loads tunables, registers two agents (6 and 4, 2), subscribes to the MS2 service and its five notifications, sizes the effect vectors to (cells/8)^2 and nulls them, sets the effect iterator's rect, creates the department budget with three line items, and sets the history queue length to 2.
    /// Then fills any services that are still null.
    fn init(&self) -> bool {
        Self::static_init(std::ptr::null_mut());
        if !self.loaded() {
            for i in 0..4usize {
                if self.aux_grids[i].borrow().is_none() {
                    let g = new_grid(2, AUX_GRID_INSTANCE.wrapping_add(i.trunc::<u32>()));
                    *self.aux_grids[i].borrow_mut() = Some(g);
                }
                if self.pollution_grids[i].borrow().is_none() {
                    let size = if i == 2 { 1 } else { 2 };
                    let g = new_grid(size, POLLUTION_GRID_INSTANCE.wrapping_add(i.trunc::<u32>()));
                    *self.pollution_grids[i].borrow_mut() = Some(g);
                }
            }
            self.set_average_garbage_value(0);
            self.set_radiation_sum(0);
            self.set_total_garbage_uncollected(0);
            self.set_garbage_export_capacity(0);
            self.set_garbage_abducted(0);
            self.set_garbage_supply(0);
            self.set_garbage_capacity(0);
            self.set_average_air_value(0);
            self.set_average_water_value(0);
            self.set_air_sum(0);
            self.set_water_sum(0);
            self.set_water_demand_sum(0);
            self.set_water_treated_sum(0);
            self.set_prev_water_demand_sum(0);
            self.set_prev_water_treated_sum(0);
            self.set_recycling_center_effect(K_PERCENTAGE_ZERO);
            self.set_garbage_abducted_prev_month(0);
            self.set_active_landfill_count(0);
            self.set_monthly_incinerator_capacity(0);
            self.set_monthly_waste_to_energy_capacity(0);
            self.set_sample_count(0);
            self.set_garbage_produced_prev_month(0);
            self.set_garbage_imported_prev_month(0);
            self.set_garbage_exported_prev_month(0);
            self.set_garbage_recycled_prev_month(0.0);
            self.set_garbage_incinerated_prev_month(0);
            self.set_garbage_converted_to_energy_prev_month(0);
            self.set_garbage_landfilled_prev_month(0);
            self.set_recycling_center_count(self.recycling_centers.borrow().len().trunc::<i32>());
            // Without the first grid (not initialised or loaded yet) the extent is empty.
            let g = self.aux_grids[0].borrow().clone();
            let cx = g.as_ref().map_or(0, |g| g.get_tract_count_x());
            let cz = g.as_ref().map_or(0, |g| g.get_tract_count_z());
            let tracts = cx.wrapping_mul(cz);
            let period = i32::from(statics().update_period >> 1);
            self.set_cells_per_day(tracts.checked_div(period).unwrap_or(0));
            let mut it_st = self.st.borrow_mut();
            let it = &mut it_st.iterator;
            if it.flags != 0 {
                it.flags = 0;
                it.state = 1;
            }
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = if cx <= 0 { 0 } else { cx - 1 };
            it.rect.bottom = if cz <= 0 { 0 } else { cz - 1 };
            it.state = 1;
            it.reset(true);
            let (x, z) = Self::first_cell(it, (0, 0));
            drop(it_st);
            self.set_cell_x((x << 1).cast_unsigned());
            self.set_cell_z((z << 1).cast_unsigned());
            self.st.borrow_mut().flags = [0; 4];
            let pd = ctx().prop_developer();
            let req: Rc<dyn PropRequester> = self.me_rc();
            pd.add_prop_requester(Some(&req));
        }
        if !self.initialized() {
            self.set_initialized(true);
            self.read_simulator_tunable_values();
            let sim = ctx().simulator();
            let target = self.target();
            let name = EngineString::from(AGENT_NAME);
            sim.add_agent(Some(&target), 6, &name, 2);
            sim.add_agent(Some(&target), 4, &name, 2);
            if self.ms2.borrow().is_none() {
                let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
                *self.ms2.borrow_mut() = Some(ms2.clone());
                NOTIFICATIONS.add(&*ms2, &target);
            }
            let city = ctx().city();
            let x = city.cell_count_x();
            let z = city.cell_count_z();
            let ex = (x / 8).cast_unsigned();
            let ez = (z / 8).cast_unsigned();
            let n = ez.wrapping_mul(ex) as usize;
            for v in &self.effects {
                let mut v = v.borrow_mut();
                v.resize(n, None);
                for e in v.iter_mut() {
                    *e = None;
                }
            }
            let mut it_st = self.st.borrow_mut();
            let it = &mut it_st.effect_iterator;
            if it.flags != 1 {
                it.flags = 1;
                it.state = 1;
            }
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = if x <= 7 { 0 } else { ex.wrapping_sub(1).cast_signed() };
            it.rect.bottom = if z <= 7 { 0 } else { ez.wrapping_sub(1).cast_signed() };
            it.state = 1;
            drop(it_st);
            if self.budget.borrow().is_none() {
                let bs = ctx().budget_sim();
                let b = bs.create_department_budget(BUDGET_DEPARTMENT, BUDGET_GROUP);
                *self.budget.borrow_mut() = b.clone();
                let b = b.expect("CreateDepartmentBudget null (the original does not test)");
                b.set_department_name(BUDGET_NAME_GROUP, 0xca49_38f8);
                b.set_max_allowed_funding_percentage(&MAX_SANITATION_FUNDING_PERCENTAGE);
                for (item, name) in [(10u32, 0xca57_fe96u32), (20, 0x4a57_fff0), (30, 0x0a58_0005)] {
                    b.create_line_item(item, false);
                    let li = b.get_line_item(item).expect("GetLineItem null (the original does not test)");
                    li.set_name(BUDGET_NAME_GROUP, name);
                }
            }
            let hw = ctx().history_warehouse();
            hw.set_history_data_queue_length(HISTORY_AIR_PLUS, 2);
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        if self.effects_manager.borrow().is_none() {
            *self.effects_manager.borrow_mut() = ctx().try_effects_manager();
        }
        let city = self.city.borrow().clone().expect("SL::spCity null (the original does not test)");
        if self.ordinance_sim.borrow().is_none() {
            *self.ordinance_sim.borrow_mut() = city.get_ordinance_simulator();
        }
        if self.zone_manager.borrow().is_none() {
            *self.zone_manager.borrow_mut() = city.get_zone_manager();
        }
        if self.traffic_sim.borrow().is_none() {
            *self.traffic_sim.borrow_mut() = city.get_traffic_simulator();
        }
        if self.residential_sim.borrow().is_none() {
            *self.residential_sim.borrow_mut() = city.get_residential_simulator();
        }
        if self.neighbors_sim.borrow().is_none() {
            *self.neighbors_sim.borrow_mut() = city.get_neighbors_simulator();
        }
        if self.power_sim.borrow().is_none() {
            *self.power_sim.borrow_mut() = city.get_power_simulator();
        }
        *self.landfill_developer.borrow_mut() = ctx().try_landfill_developer();
        true
    }

    /// Runs once. Drops the landfill developer, releases the six simulators and the budget, and hands the four occupant lists to the occupant manager's release. Sets the recycling center count.
    /// Stops and releases each started visual effect, then empties the vectors. Releases the effects manager and the city, and shuts down and releases each grid.
    /// Removes the five notifications and releases the MS2 service. Removes the agent from the city's simulator and the requester from its property developer.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        self.landfill_developer.borrow_mut().take();
        self.ordinance_sim.borrow_mut().take();
        self.zone_manager.borrow_mut().take();
        self.traffic_sim.borrow_mut().take();
        self.residential_sim.borrow_mut().take();
        self.neighbors_sim.borrow_mut().take();
        self.power_sim.borrow_mut().take();
        let b = self.budget.borrow_mut().take();
        drop(b);
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager null (the original does not test)");
        for list in
            [&self.water_treatment_plants, &self.incinerators, &self.waste_to_energy_buildings, &self.recycling_centers]
        {
            let mut l: Vec<Rc<dyn OccupantInterface>> = list.borrow_mut().drain(..).flatten().collect();
            om.release_occupant_list(&mut l);
        }
        self.set_recycling_center_count(self.recycling_centers.borrow().len().trunc::<i32>());
        let ex = (city.cell_count_x() / 8).cast_unsigned();
        let n = ((city.cell_count_z() / 8).cast_unsigned()).wrapping_mul(ex) as usize;
        for i in 0..n {
            for v in &self.effects {
                let e = v.borrow_mut().get_mut(i).and_then(std::option::Option::take);
                if let Some(e) = e
                    && e.is_started()
                {
                    e.stop(VisualEffectTransitionType(1));
                }
            }
        }
        for v in &self.effects {
            v.borrow_mut().clear();
        }
        self.effects_manager.borrow_mut().take();
        self.city.borrow_mut().take();
        for i in 0..4usize {
            for slot in [&self.aux_grids[i], &self.pollution_grids[i]] {
                let g = slot.borrow_mut().take();
                if let Some(g) = g {
                    g.shutdown();
                    framework::refcount::release(&*g); // Releases the grid's reference.
                }
            }
        }
        let ms2 = self.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            let target = self.target();
            NOTIFICATIONS.remove(&*ms2, &target);
            self.ms2.borrow_mut().take();
        }
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        if let Some(pd) = city.get_prop_developer() {
            let req: Rc<dyn PropRequester> = self.me_rc();
            pd.remove_prop_requester(Some(&req));
        }
        true
    }

    /// Returns the grid for a pollution type. Type 3 is the radiation grid from the first grid array. Every other type reads from the second array at its own index.
    /// A type above 3 has no grid and yields `None`.
    fn get_pollution_grid(&self, t: PollutionSimulator_PollutionType) -> Option<Rc<dyn SimGridInterface<i16>>> {
        match t.0 {
            3 => self.aux_grids[3].borrow().clone(),
            0..=2 => self.pollution_grids[t.0 as usize].borrow().clone(),
            _ => None,
        }
    }
    /// Returns the cell value of the grid for the pollution type at (x, z), with negatives clamped to 0 and zero-extended from 16 bits.
    fn get_pollution_value(&self, t: PollutionSimulator_PollutionType, x: i32, z: i32) -> i32 {
        let Some(slot) = self.aux_grids.get(t.0 as usize) else { return 0 };
        let v = grid(slot, "this+0x78[type]").get_cell_value(x, z);
        i32::from((if v < 0 { 0 } else { v }).cast_unsigned())
    }
    /// Reads the air grid's cell value at (x, z) into `out`, sign-extended from 16 bits.
    fn get_air_value(&self, x: u32, z: u32, out: &mut i32) {
        *out = i32::from(grid(&self.pollution_grids[0], "this+0x98").get_cell_value(x.cast_signed(), z.cast_signed()));
    }
    /// Reads the water grid's cell value at (x, z) into `out`, sign-extended from 16 bits.
    fn get_water_value(&self, x: u32, z: u32, out: &mut i32) {
        *out = i32::from(grid(&self.pollution_grids[1], "this+0xa0").get_cell_value(x.cast_signed(), z.cast_signed()));
    }
    /// Reads the garbage grid's cell value at (x, z) into `out`, sign-extended, with bit 15 (the landfill flag) cleared.
    fn get_garbage_value(&self, x: u32, z: u32, out: &mut i32) {
        let v = i32::from(grid(&self.pollution_grids[2], "this+0xa8").get_cell_value(x.cast_signed(), z.cast_signed()));
        *out = v & 0xffff_7fffu32.cast_signed();
    }
    /// Returns the average air value.
    fn get_average_air_value(&self) -> i32 {
        self.average_air_value()
    }
    /// Returns the average water value.
    fn get_average_water_value(&self) -> i32 {
        self.average_water_value()
    }
    /// Returns the average garbage value, zero-extended from 16 bits.
    fn get_average_garbage_value(&self) -> i32 {
        i32::from(self.average_garbage_value())
    }
    /// Whether the air value at (x, z) is at or above the air-pollution threshold (unsigned comparison).
    fn is_air_polluted(&self, x: u32, z: u32) -> bool {
        let mut v = 0i32;
        self.get_air_value(x, z, &mut v);
        v.cast_unsigned() >= statics().air_polluted_threshold
    }
    /// Whether the water value at (x, z) is at or above the water-pollution threshold (unsigned comparison).
    fn is_water_polluted(&self, x: u32, z: u32) -> bool {
        let mut v = 0i32;
        self.get_water_value(x, z, &mut v);
        v.cast_unsigned() >= statics().water_polluted_threshold
    }
    /// Whether the garbage value at (x, z) is at or above the garbage threshold (unsigned comparison).
    fn is_garbage_accumulated(&self, x: u32, z: u32) -> bool {
        let mut v = 0i32;
        self.get_garbage_value(x, z, &mut v);
        v.cast_unsigned() >= statics().garbage_polluted_threshold
    }
    /// Whether the radiation grid cell at (x, z) is nonzero, using 16 bits.
    fn is_radioactive(&self, x: u32, z: u32) -> bool {
        grid(&self.aux_grids[3], "this+0x90").get_cell_value(x.cast_signed(), z.cast_signed()) != 0
    }
    /// Writes the stored worst-air tract's x and z (16-bit each) and value (32-bit) into the outputs.
    fn get_worst_air_tract(&self, x: &mut i32, z: &mut i32, v: &mut i32) {
        self.worst_tract(0, x, z, v);
    }
    /// Writes the stored worst-water tract's coordinates and value into the outputs.
    fn get_worst_water_tract(&self, x: &mut i32, z: &mut i32, v: &mut i32) {
        self.worst_tract(1, x, z, v);
    }
    /// Writes the stored worst-garbage tract's coordinates and value into the outputs.
    fn get_worst_garbage_tract(&self, x: &mut i32, z: &mut i32, v: &mut i32) {
        self.worst_tract(2, x, z, v);
    }
    /// Returns the garbage supply. A negative supply is stored and returned as 0; this method updates the stored value.
    fn get_garbage_supply(&self) -> i32 {
        if self.garbage_supply() >= 0 {
            return self.garbage_supply();
        }
        self.set_garbage_supply(0);
        0
    }
    /// Returns the landfill tile capacity constant.
    fn get_landfill_tile_capacity(&self) -> i32 {
        statics().landfill_tile_capacity.cast_signed()
    }
    /// Returns the stored garbage capacity.
    fn get_garbage_capacity(&self) -> i32 {
        self.garbage_capacity()
    }
    /// Reports whether any garbage is currently uncollected.
    fn is_garbage_uncollected(&self) -> bool {
        self.garbage_uncollected() != 0
    }
    /// Returns the total amount of uncollected garbage.
    fn get_total_garbage_uncollected(&self) -> i32 {
        self.total_garbage_uncollected()
    }
    /// Sets the radioactive flag for the tract containing (x, z). The coordinates are shifted down by the tract shift (the shift count is masked to 5 bits), the flag is written to that tract, and the associated update flag is set.
    fn set_is_radioactive(&self, x: u32, z: u32, b: bool) {
        let g = grid(&self.aux_grids[3], "this+0x90");
        let s = g.get_tract_shift().cast_unsigned();
        g.set_tract_value(x.wrapping_shr(s).cast_signed(), z.wrapping_shr(s).cast_signed(), i16::from(b));
        self.st.borrow_mut().flags[0] = 1;
    }
    /// Sets the air-pollution value for the tract containing (x, z), using the same shifted tract lookup and storing the value truncated to 16 bits. Sets the air update flag.
    fn set_air_value(&self, x: u32, z: u32, v: i32) {
        let g = grid(&self.pollution_grids[0], "this+0x98");
        let s = g.get_tract_shift().cast_unsigned();
        g.set_tract_value(x.wrapping_shr(s).cast_signed(), z.wrapping_shr(s).cast_signed(), v.trunc::<i16>());
        self.st.borrow_mut().flags[1] = 1;
    }
    /// Sets the water-pollution value at (x, z) and sets the water update flag.
    fn set_water_value(&self, x: u32, z: u32, v: i32) {
        let g = grid(&self.pollution_grids[1], "this+0xa0");
        let s = g.get_tract_shift().cast_unsigned();
        g.set_tract_value(x.wrapping_shr(s).cast_signed(), z.wrapping_shr(s).cast_signed(), v.trunc::<i16>());
        self.st.borrow_mut().flags[2] = 1;
    }
    /// Sets the garbage value for the tract containing (x, z), keeping the cell's landfill bit and replacing the rest with the new value. Sets the garbage update flag.
    fn set_garbage_value(&self, x: u32, z: u32, v: i32) {
        let g = grid(&self.pollution_grids[2], "this+0xa8");
        let s = g.get_tract_shift().cast_unsigned();
        let cur = i32::from(g.get_cell_value(x.cast_signed(), z.cast_signed()));
        let nv = ((cur & 0xffff_8000u32.cast_signed()) | v).trunc::<i16>();
        g.set_tract_value(x.wrapping_shr(s).cast_signed(), z.wrapping_shr(s).cast_signed(), nv);
        self.st.borrow_mut().flags[3] = 1;
    }
    /// Adds the amount to the garbage supply. A negative amount removes at most the current supply, and the result is clamped to zero. Additions wrap on 32-bit overflow.
    fn add_to_garbage_supply(&self, a: i32) {
        let cur = self.garbage_supply();
        let mut a = a;
        if a < 0 && cur.wrapping_add(a) < 0 {
            a = cur.wrapping_neg();
        }
        let v = cur.wrapping_add(a);
        self.set_garbage_supply(if v < 0 { 0 } else { v });
    }
    /// Sets the garbage capacity.
    fn set_garbage_capacity(&self, v: i32) {
        self.set_garbage_capacity(v);
    }
    /// Returns the monthly incinerator capacity.
    fn get_monthly_incinerator_capacity(&self) -> i32 {
        self.monthly_incinerator_capacity()
    }
    /// Returns the monthly waste-to-energy capacity.
    fn get_monthly_waste_to_energy_capacity(&self) -> i32 {
        self.monthly_waste_to_energy_capacity()
    }
    /// Returns the recycling-center effect percentage.
    fn get_recycling_center_effect(&self) -> Percentage {
        Percentage(self.recycling_center_effect())
    }
    /// Returns the amount of garbage abducted last month.
    fn get_garbage_abducted_prev_month(&self) -> i32 {
        self.garbage_abducted_prev_month().cast_signed()
    }
    /// Returns the amount of garbage produced last month.
    fn get_garbage_produced_prev_month(&self) -> u64 {
        self.garbage_produced_prev_month().cast_unsigned()
    }
    /// Returns the amount of garbage imported last month.
    fn get_garbage_imported_prev_month(&self) -> u64 {
        self.garbage_imported_prev_month().cast_unsigned()
    }
    /// Returns the amount of garbage exported last month.
    fn get_garbage_exported_prev_month(&self) -> u64 {
        self.garbage_exported_prev_month().cast_unsigned()
    }
    /// Returns the amount of garbage recycled last month, converting the stored double to a 64-bit integer by truncation.
    fn get_garbage_recycled_prev_month(&self) -> u64 {
        cvtt_sd_i64(self.garbage_recycled_prev_month()).cast_unsigned()
    }
    /// Returns the amount of garbage incinerated last month.
    fn get_garbage_incinerated_prev_month(&self) -> u64 {
        self.garbage_incinerated_prev_month().cast_unsigned()
    }
    /// Returns the amount of garbage converted to energy last month.
    fn get_garbage_converted_to_energy_prev_month(&self) -> u64 {
        self.garbage_converted_to_energy_prev_month().cast_unsigned()
    }
    /// Returns the amount of garbage landfilled last month.
    fn get_garbage_landfilled_prev_month(&self) -> u64 {
        self.garbage_landfilled_prev_month().cast_unsigned()
    }
    /// Returns the number of incinerators, which is the size of their list.
    fn get_incinerator_count(&self) -> i32 {
        self.incinerators.borrow().len().trunc::<i32>()
    }
    /// Returns the number of waste-to-energy buildings.
    fn get_waste_to_energy_building_count(&self) -> i32 {
        self.waste_to_energy_buildings.borrow().len().trunc::<i32>()
    }
    /// Returns the number of recycling centers.
    fn get_recycling_center_count(&self) -> i32 {
        self.recycling_centers.borrow().len().trunc::<i32>()
    }
    /// Returns the number of water treatment plants.
    fn get_water_treatment_plant_count(&self) -> i32 {
        self.water_treatment_plants.borrow().len().trunc::<i32>()
    }
    /// Appends all garbage buildings to the output in order: incinerators, then waste-to-energy plants, then recycling centers. Each is added as a new reference.
    fn get_garbage_buildings(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) {
        for list in [&self.incinerators, &self.waste_to_energy_buildings, &self.recycling_centers] {
            let l = list.borrow().clone();
            for occ in &l {
                let o = occ.as_ref().expect("null occupant in the list (AddRef on null in the original)");
                out.push(o.clone());
            }
        }
    }
    /// Returns the building's garbage capacity from its Sint32 property, or 0 if it lacks that property.
    fn get_building_garbage_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        let o = occ.expect("null occupant (the original does not test)");
        let h = o.as_property_holder();
        prop_i32(h.as_deref(), 1_223_588_420).unwrap_or(0)
    }
    /// Returns the garbage scaling factor. It starts at 0.125 and is replaced by the value from the tuning exemplar when simulator tunables are read.
    fn get_garbage_scaling_factor(&self) -> f32 {
        statics().garbage_scaling_factor
    }
    /// Returns whether the cell at (x, z) is an active landfill, which is bit 15 of its garbage cell value.
    fn is_active_landfill(&self, x: u32, z: u32) -> bool {
        (i32::from(grid(&self.pollution_grids[2], "this+0xa8").get_cell_value(x.cast_signed(), z.cast_signed()))
            & 0x8000)
            != 0
    }
    /// Sets or clears the active-landfill state for the cell at (x, z) when the requested state differs from the current one. If activating a cell whose zone is not zone 14, returns that zone and changes nothing. Activation sets the landfill bit and increments the active-landfill count. Deactivation clears the bit and decrements the count if it is non-zero. The write uses the unshifted coordinates. Returns 0 after a write. Otherwise returns the current state.
    fn set_is_active_landfill(&self, x: u32, z: u32, active: bool) -> i32 {
        let zm = self.zone_manager.borrow().clone().expect("this+0x40 null (the original does not test)");
        let zt = zm.get_zone_type(x.cast_signed(), z.cast_signed());
        if zt != 14 && active {
            return zt;
        }
        let is = self.is_active_landfill(x, z);
        if !is && active {
            let g = grid(&self.pollution_grids[2], "this+0xa8");
            let v = (i32::from(g.get_cell_value(x.cast_signed(), z.cast_signed())) | 0xffff_8000u32.cast_signed())
                .trunc::<i16>();
            self.set_active_landfill_count(self.active_landfill_count().wrapping_add(1));
            g.set_tract_value(x.cast_signed(), z.cast_signed(), v);
            self.st.borrow_mut().flags[3] = 1;
            return 0;
        }
        if !is || active {
            return i32::from(is);
        }
        let g = grid(&self.pollution_grids[2], "this+0xa8");
        let v = (i32::from(g.get_cell_value(x.cast_signed(), z.cast_signed())) & 0x7fff) as i16;
        if self.active_landfill_count() != 0 {
            self.set_active_landfill_count(self.active_landfill_count() - 1);
        }
        g.set_tract_value(x.cast_signed(), z.cast_signed(), v);
        self.st.borrow_mut().flags[3] = 1;
        0
    }
    /// Adds the amount to the landfilled-garbage total, widened to 64 bits.
    fn garbage_put_in_landfill(&self, a: i32) {
        self.set_garbage_landfilled(self.garbage_landfilled().wrapping_add(i64::from(a)));
    }
    /// Zeroes the output, then fills it from the building's Uint32 property with the given id.
    fn get_max_capacity(&self, id: u32, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        let o = occ.expect("null occupant (the original does not test)");
        let h = o.as_property_holder();
        prop_u32(h.as_deref(), id, out)
    }
    /// Gets the building's current capacity from the Uint32 property with the given id. Without that property, the output is 0 and the result is false. An unpowered building gives 0. Otherwise the value is multiplied by the funding effect and truncated to an integer. If a capacity curve property exists, the output becomes the rounded result of applying that curve to the condition property (0 if absent) times the value.
    fn get_current_capacity(&self, id: u32, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        let o = occ.expect("null occupant (the original does not test)");
        let h = o.as_property_holder();
        if !prop_u32(h.as_deref(), id, out) {
            *out = 0;
            return false;
        }
        let power = self.power_sim.borrow().clone().expect("this+0x60 null (the original does not test)");
        let v = if power.is_occupant_powered(occ) {
            (*out).to_f32_lossy()
        } else {
            *out = 0;
            0.0f32
        };
        *out = cvtt_i64(v * self.funding_effect()).trunc::<u32>();
        let h2 = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let Some(prop) = h2.get_property((-1_977_743_378i32).cast_unsigned()) else { return true };
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_property(Some(&*prop));
        let mut input = 0.0f32;
        prop_f32(Some(&*h2), (-921_652_017i32).cast_unsigned(), &mut input);
        let cur = *out;
        let r = response_curve_output(&curve, input);
        *out = magic_round(r * cur.to_f32_lossy()).cast_unsigned();
        true
    }
    /// Zeroes the output, then reads the recycling center's max capacity as a percentage from its Float32 property.
    fn get_recycling_center_max_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut Percentage) -> bool {
        out.0 = K_PERCENTAGE_ZERO;
        let o = occ.expect("null occupant (the original does not test)");
        let h = o.as_property_holder();
        prop_f32(h.as_deref(), 0x88ed_1059, &mut out.0)
    }
    /// Returns the recycling center's current capacity as a percentage: the current-capacity value multiplied by 0.01. Returns zero and false if there is no value.
    fn get_recycling_center_current_capacity(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        out: &mut Percentage,
    ) -> bool {
        let mut v = 0u32;
        if !self.get_current_capacity(0x88ed_1059, occ, &mut v) {
            out.0 = K_PERCENTAGE_ZERO;
            return false;
        }
        out.0 = v.to_f32_lossy() * f32::from_bits(0x3c23_d70a);
        true
    }
    /// Sets the output to 100%. Without the capacity curve property, returns false. Otherwise the output is the curve applied to the condition property, scaled by 100%, and returns true.
    fn get_current_occupant_condition(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut Percentage) -> bool {
        out.0 = K_PERCENTAGE_ONE_HUNDRED;
        let o = occ.expect("null occupant (the original does not test)");
        let h = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let Some(prop) = h.get_property((-1_977_743_378i32).cast_unsigned()) else { return false };
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_property(Some(&*prop));
        let mut input = 0.0f32;
        prop_f32(Some(&*h), (-921_652_017i32).cast_unsigned(), &mut input);
        let r = response_curve_output(&curve, input);
        out.0 *= r;
        true
    }
    /// If the building is powered, the output is the funding effect times the building's condition, and returns true. Otherwise, or without a condition, the output is zero and returns false.
    fn get_current_occupant_efficiency(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut Percentage) -> bool {
        let power = ctx().power_sim();
        if power.is_occupant_powered(occ) {
            out.0 = self.funding_effect();
            let mut c = Percentage(0.0);
            if self.get_current_occupant_condition(occ, &mut c) {
                out.0 *= c.0;
                return true;
            }
        }
        out.0 = K_PERCENTAGE_ZERO;
        false
    }
    /// Zeroes the output, then reads the incinerator's used capacity from its Uint32 property.
    fn get_incinerator_used_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        let o = occ.expect("null occupant (the original does not test)");
        prop_u32(o.as_property_holder().as_deref(), 0xe8ec_f641, out)
    }
    /// Zeroes the output, then reads the waste-to-energy plant's used capacity from its Uint32 property.
    fn get_waste_to_energy_used_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        let o = occ.expect("null occupant (the original does not test)");
        prop_u32(o.as_property_holder().as_deref(), 0x88ec_f76c, out)
    }
    /// Zeroes the output, then reads the incinerator's current capacity.
    fn get_incinerator_current_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        self.get_current_capacity(0xa8eb_cf0c, occ, out)
    }
    /// Zeroes the output, then reads the waste-to-energy plant's current capacity.
    fn get_waste_to_energy_current_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        self.get_current_capacity(0x48eb_d0b1, occ, out)
    }
    /// Zeroes the output, then reads the water treatment plant's max capacity.
    fn get_water_treatment_max_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        self.get_max_capacity(0xc8eb_d131, occ, out)
    }
    /// Sets `out` to 0, then reads the occupant's current capacity into it.
    fn get_water_treatment_current_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        self.get_current_capacity(0xc8eb_d131, occ, out)
    }
    /// Sets `out` to 0, then reads the occupant's maximum capacity into it.
    fn get_water_treatment_used_capacity(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut u32) -> bool {
        *out = 0;
        self.get_max_capacity(0x28ec_f510, occ, out)
    }
    /// Sets `out` to 0. Returns false unless the occupant has the Sint64, Float32 and curve properties.
    /// Otherwise `out` is the truncated product of the curve's value at the input and the Sint64 value, scaled by the Float32 value.
    fn calc_occupant_maintenance_cost(&self, occ: Option<&Rc<dyn OccupantInterface>>, out: &mut i64) -> bool {
        let o = occ.expect("null occupant (the original does not test)");
        let holder = o.as_property_holder();
        let h = holder.as_deref();
        let mut input = 0.0f32;
        *out = 0;
        if !prop_i64(h, 0x2a58_d350, out) {
            return false;
        }
        if !prop_f32(h, (-921_652_017i32).cast_unsigned(), &mut input) {
            return false;
        }
        let Some(prop) = h.and_then(|h| h.get_property(152_167_143)) else { return false };
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_property(Some(&*prop));
        let r = response_curve_output(&curve, input);
        *out = cvtt_i64(r * (*out).to_f32_lossy());
        true
    }
    /// Adds radiation at a position. When the amount is non-zero and the radius positive, applies a radius effect to the tract at (pos[0], pos[2]) and its data, then updates the pollution visual effect and sends message `0xda6dd35d`.
    /// The tract size is read but unused.
    fn add_radiation_to_city(&self, pos: &[f32; 3], amount: f32, radius: f32) {
        if f64::from(amount) != 0.0 && radius > 0.0 {
            let g = grid(&self.aux_grids[3], "this+0x90");
            let (mut tx, mut tz) = (0i32, 0i32);
            g.position_to_tract(pos[0], pos[2], &mut tx, &mut tz);
            let w = g.get_tract_count_x();
            let h = g.get_tract_count_z();
            g.get_tract_size();
            let data = g.get_grid_data();
            add_radius_effect(&data, w, h, tx, tz, radius, amount, 0.0);
            self.update_pollution_visual_effect();
            post_message2(MSG_FLAG_328, 0);
        }
    }
    /// Returns the maximum air pollution level shown in the UI.
    fn get_max_air_pollution_level_for_ui(&self) -> i32 {
        statics().max_air_pollute_for_ui.cast_signed()
    }
    /// Returns the maximum water pollution level shown in the UI.
    fn get_max_water_pollution_level_for_ui(&self) -> i32 {
        statics().max_water_pollute_for_ui.cast_signed()
    }
    /// Returns the maximum garbage pollution level shown in the UI.
    fn get_max_garbage_pollution_level_for_ui(&self) -> i32 {
        statics().max_garbage_pollute_for_ui.cast_signed()
    }
    /// Returns the maximum radiation pollution level shown in the UI.
    fn get_max_radiation_pollution_level_for_ui(&self) -> i32 {
        statics().max_radiation_pollute_for_ui.cast_signed()
    }
}

impl PropRequester for PollutionSimulator {
    /// Returns the requested share for a rectangle. Sums garbage values over x1..=x2 and y1..=y2 (wrapping i32), divides the sum unsigned by the cell count, converts to float and divides by 32767.
    /// Runs the result through the request curve and rounds to the nearest integer.
    fn get_requested_share(&self, r: &GridRect<i32>) -> i32 {
        let mut sum = 0i32;
        let mut x = r.x1;
        if x <= r.x2 {
            loop {
                let mut z = r.y1;
                if z <= r.y2 {
                    loop {
                        let mut v = 0i32;
                        self.get_garbage_value(x.cast_unsigned(), z.cast_unsigned(), &mut v);
                        sum = sum.wrapping_add(v);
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
        let count = r.x2.wrapping_add(1).wrapping_sub(r.x1).wrapping_mul(r.y2.wrapping_add(1).wrapping_sub(r.y1));
        let avg = if count <= 0 { 0 } else { (sum.cast_unsigned()) / (count.cast_unsigned()) };
        let input = avg.to_f32_lossy() / 32767.0f32;
        let curve = statics().prop_request_curve.clone().expect("mpPropRequestCurve null (the original does not test)");
        magic_round(response_curve_output(&curve, input))
    }
    /// Returns the requester satisfaction ID `0xe9a4300b`.
    fn get_requester_satisfaction_id(&self) -> i32 {
        0xe9a4_300bu32.cast_signed()
    }
    /// Reports that no custom prop selector is used (always false).
    fn uses_custom_prop_selector(&self) -> bool {
        false
    }
    /// Always returns 0; the selector arguments are ignored.
    fn select_prop(&self, _a0: &[u32], _a1: i32, _a2: i32) -> u32 {
        0
    }
}

impl MessageTarget2Interface for PollutionSimulator {
    /// Handles messages by type:
    /// `0xca1b151c` reads tunable values; `0x66956810` begins the simulation; `0x66956814` runs the daily simulation; `0x66956816` runs the monthly simulation.
    /// `0x99ef1142` and `0x99ef1143` handle an occupant change, reading the occupant from the first void argument.
    /// `0xc6cdbf1a` stores whether the second void argument equals 1; if that changed, the visual effect is updated.
    /// `0x26d31ec1` updates the pollution visual effect. Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            msg::ReloadTunables(_) => {
                self.read_simulator_tunable_values();
            }
            msg::IntervalBase(_) => self.simulation_begin(),
            msg::Daily(_) => self.do_daily_simulation(),
            msg::GraphsView(_) => self.do_monthly_simulation(),
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg);
                self.do_occupant_changed(occ.as_ref(), t == 0x99ef_1142);
            }
            msg::ViewLevel(_) => {
                let p = msg.get_data(2).wrap::<usize>() as *const i32;
                assert!(!p.is_null(), "GetVoid2 null (the original dereferences it)");
                // SAFETY: a `ViewLevel` message carries a pointer to the sender's int in its second data slot
                // (checked non-null above); the sender keeps it alive until the message has been dispatched.
                let on = unsafe { *p } == 1;
                if u32::from(self.show_effects()) != u32::from(on) {
                    self.set_show_effects(u8::from(on));
                    self.update_pollution_visual_effect();
                }
            }
            msg::CityPostInit(_) => self.update_pollution_visual_effect(),
            _ => {}
        });
        true
    }
}

impl PollutionSimulator {
    /// Returns false if the version is above 4. Otherwise reads the fields in the same order as write.
    /// Versions 2 and older also skip a string and a uint32 at their positions. Abducted garbage is read only for version 4.
    /// The grids are read with IID `0xc9bd939a`; the budget is released and then read with IID `0x223e2b67`.
    /// Sets the loaded flag and returns true, unless an occupant list or the daily iterator fails, or the stream is in error after the last field: then it returns false.
    /// The version and float locals start at 0, so a failed read leaves them zeroed.
    pub fn read_state_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version > 4 {
            return Err(LoadError::UnsupportedVersion { expected: 4, got: u32::from(version) });
        }
        let unk = s;
        for grids in [&self.aux_grids, &self.pollution_grids] {
            for slot in grids {
                // A null grid is a legitimate record entry; only a decode error fails the load.
                let Ok(g) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<i16>>(unk, false) else {
                    return Err(LoadError::InvalidData("pollution grid"));
                };
                *slot.borrow_mut() = g;
            }
        }
        let rd_u32 = |cur: u32| {
            let mut v = cur;
            s.get_uint32(&mut v);
            v
        };
        let rd_i32u = |cur: i32| {
            let mut v = cur.cast_unsigned();
            s.get_uint32(&mut v);
            v.cast_signed()
        };
        let rd_i32 = |cur: i32| {
            let mut v = cur;
            s.get_sint32(&mut v);
            v
        };
        let rd_i64 = |cur: i64| {
            let mut v = cur;
            s.get_sint64(&mut v);
            v
        };
        let rd_f64 = |cur: f64| {
            let mut v = cur;
            s.get_float64(&mut v);
            v
        };
        let rd_u8 = |cur: u8| {
            let mut v = cur;
            s.get_uint8(&mut v);
            v
        };
        self.set_cell_x(rd_u32(self.cell_x()));
        self.set_cell_z(rd_u32(self.cell_z()));
        if !(read_occupant_list(s, &mut self.water_treatment_plants.borrow_mut())
            && read_occupant_list(s, &mut self.incinerators.borrow_mut())
            && read_occupant_list(s, &mut self.waste_to_energy_buildings.borrow_mut())
            && read_occupant_list(s, &mut self.recycling_centers.borrow_mut()))
        {
            return Err(LoadError::InvalidData("occupant list"));
        }
        self.set_recycling_center_count(rd_i32u(self.recycling_center_count()));
        self.set_average_air_value(rd_i32u(self.average_air_value()));
        self.set_average_water_value(rd_i32u(self.average_water_value()));
        self.set_air_sum(rd_i32(self.air_sum()));
        self.set_water_sum(rd_i32(self.water_sum()));
        self.set_water_demand_sum(rd_i32(self.water_demand_sum()));
        self.set_water_treated_sum(rd_i32(self.water_treated_sum()));
        self.set_prev_water_demand_sum(rd_i32(self.prev_water_demand_sum()));
        self.set_prev_water_treated_sum(rd_i32(self.prev_water_treated_sum()));
        self.set_sample_count(rd_u32(self.sample_count()));
        if version <= 2 {
            let mut skipped = EngineString::from("");
            s.get_gz_str(&mut skipped);
        }
        let mut g = self.average_garbage_value();
        s.get_uint16(&mut g);
        self.set_average_garbage_value(g);
        self.set_monthly_incinerator_capacity(rd_i32u(self.monthly_incinerator_capacity()));
        self.set_monthly_waste_to_energy_capacity(rd_i32u(self.monthly_waste_to_energy_capacity()));
        let mut f = 0.0f32;
        s.get_float32(&mut f);
        self.set_recycling_center_effect(f);
        self.set_garbage_uncollected(rd_u8(self.garbage_uncollected()));
        self.set_total_garbage_uncollected(rd_i32u(self.total_garbage_uncollected()));
        self.set_value_2d0(rd_i64(self.value_2d0()));
        self.set_sanitation_expense(rd_i64(self.sanitation_expense()));
        if version >= 4 {
            self.set_garbage_abducted_prev_month(rd_u32(self.garbage_abducted_prev_month()));
        }
        self.set_garbage_produced_prev_month(rd_i64(self.garbage_produced_prev_month()));
        self.set_garbage_imported_prev_month(rd_i64(self.garbage_imported_prev_month()));
        self.set_garbage_exported_prev_month(rd_i64(self.garbage_exported_prev_month()));
        self.set_garbage_recycled_prev_month(rd_f64(self.garbage_recycled_prev_month()));
        self.set_garbage_incinerated_prev_month(rd_i64(self.garbage_incinerated_prev_month()));
        self.set_garbage_converted_to_energy_prev_month(rd_i64(self.garbage_converted_to_energy_prev_month()));
        self.set_garbage_landfilled_prev_month(rd_i64(self.garbage_landfilled_prev_month()));
        self.set_garbage_produced(rd_i64(self.garbage_produced()));
        self.set_garbage_imported(rd_i64(self.garbage_imported()));
        self.set_garbage_exported(rd_i64(self.garbage_exported()));
        self.set_garbage_recycled(rd_f64(self.garbage_recycled()));
        self.set_garbage_incinerated(rd_i64(self.garbage_incinerated()));
        self.set_garbage_converted_to_energy(rd_i64(self.garbage_converted_to_energy()));
        self.set_garbage_landfilled(rd_i64(self.garbage_landfilled()));
        self.set_garbage_abducted(rd_u32(self.garbage_abducted()));
        self.set_garbage_export_capacity(rd_i32(self.garbage_export_capacity()));
        self.set_active_landfill_count(rd_u32(self.active_landfill_count()));
        self.set_cells_per_day(rd_i32u(self.cells_per_day()));
        if !read_random_iterator(s, &mut self.st.borrow_mut().iterator) {
            return Err(LoadError::InvalidData("daily cell iterator"));
        }
        for flag in self.st.borrow_mut().flags.iter_mut() {
            *flag = rd_u8(*flag);
        }
        let mut local = 0u32;
        if version <= 2 {
            s.get_uint32(&mut local);
        }
        let mut f = f32::from_bits(local);
        s.get_float32(&mut f);
        self.set_funding_effect(f);
        self.set_garbage_supply(rd_i32(self.garbage_supply()));
        self.set_garbage_capacity(rd_i32(self.garbage_capacity()));
        let old = self.budget.borrow_mut().take();
        drop(old);
        let b: Option<Rc<dyn DepartmentBudgetInterface>> =
            ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
        *self.budget.borrow_mut() = b;
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        self.set_loaded(true);
        Ok(())
    }
}

impl Serializable for PollutionSimulator {
    /// Writes the state in a fixed order: version 4 as u16, the eight grids, the daily cell, the four lists, the two counters (the later one first), the daily iterator, the four flags, the funding effect, supply, capacity and budget.
    /// Always returns true, whatever the stream does.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        let unk = s;
        for grids in [&self.aux_grids, &self.pollution_grids] {
            for slot in grids {
                let g = slot.borrow().clone();
                write_serializable_rc(unk, g.as_ref());
            }
        }
        s.set_uint32(self.cell_x());
        s.set_uint32(self.cell_z());
        write_occupant_list(s, &self.water_treatment_plants.borrow());
        write_occupant_list(s, &self.incinerators.borrow());
        write_occupant_list(s, &self.waste_to_energy_buildings.borrow());
        write_occupant_list(s, &self.recycling_centers.borrow());
        s.set_uint32(self.recycling_center_count().cast_unsigned());
        s.set_uint32(self.average_air_value().cast_unsigned());
        s.set_uint32(self.average_water_value().cast_unsigned());
        s.set_sint32(self.air_sum());
        s.set_sint32(self.water_sum());
        s.set_sint32(self.water_demand_sum());
        s.set_sint32(self.water_treated_sum());
        s.set_sint32(self.prev_water_demand_sum());
        s.set_sint32(self.prev_water_treated_sum());
        s.set_uint32(self.sample_count());
        s.set_uint16(self.average_garbage_value());
        s.set_uint32(self.monthly_incinerator_capacity().cast_unsigned());
        s.set_uint32(self.monthly_waste_to_energy_capacity().cast_unsigned());
        s.set_float32(self.recycling_center_effect());
        s.set_uint8(self.garbage_uncollected());
        s.set_uint32(self.total_garbage_uncollected().cast_unsigned());
        s.set_sint64(self.value_2d0());
        s.set_sint64(self.sanitation_expense());
        s.set_uint32(self.garbage_abducted_prev_month());
        s.set_sint64(self.garbage_produced_prev_month());
        s.set_sint64(self.garbage_imported_prev_month());
        s.set_sint64(self.garbage_exported_prev_month());
        s.set_float64(self.garbage_recycled_prev_month());
        s.set_sint64(self.garbage_incinerated_prev_month());
        s.set_sint64(self.garbage_converted_to_energy_prev_month());
        s.set_sint64(self.garbage_landfilled_prev_month());
        s.set_sint64(self.garbage_produced());
        s.set_sint64(self.garbage_imported());
        s.set_sint64(self.garbage_exported());
        s.set_float64(self.garbage_recycled());
        s.set_sint64(self.garbage_incinerated());
        s.set_sint64(self.garbage_converted_to_energy());
        s.set_sint64(self.garbage_landfilled());
        s.set_uint32(self.garbage_abducted());
        s.set_sint32(self.garbage_export_capacity());
        s.set_uint32(self.active_landfill_count());
        s.set_uint32(self.cells_per_day().cast_unsigned());
        write_random_iterator(s, &self.st.borrow().iterator);
        for f in self.st.borrow().flags.iter() {
            s.set_uint8(*f);
        }
        s.set_float32(self.funding_effect());
        s.set_sint32(self.garbage_supply());
        s.set_sint32(self.garbage_capacity());
        let b = self.budget.borrow().clone();
        write_serializable_rc(unk, b.as_ref());
        true
    }

    /// Returns false if the version is above 4. Otherwise reads the fields in the same order as write.
    /// Versions 2 and older also skip a string and a uint32 at their positions. Abducted garbage is read only for version 4.
    /// The grids are read with IID `0xc9bd939a`; the budget is released and then read with IID `0x223e2b67`.
    /// Sets the loaded flag and returns true, unless an occupant list or the daily iterator fails, or the stream is in error after the last field: then it returns false.
    /// The version and float locals start at 0, so a failed read leaves them zeroed.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_state_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns the class ID `0x8990c065`.
        return 0x8990_c065
    }
}

// ---------------------------------------------------------------------------------------------
// Ficha R5-O0-12b: the daily simulation, the garbage disposal and the visual effects.
// ---------------------------------------------------------------------------------------------

/// Salt `XORed` into the random seed (`0x4c09_c4d3`); used alone when the date's julian day is 0.
pub const RANDOM_SEED_XOR: u32 = 0x4c09_c4d3;

/// Random generator for this file, seeded at static initialization with the local time XOR [`RANDOM_SEED_XOR`].
/// If nothing has seeded it, the first use seeds it from the wall clock; either way the seed comes from the clock.
static RANDOM: Mutex<Option<framework::random::RandomSuper>> = Mutex::new(None);

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut framework::random::RandomSuper) -> R) -> R {
    let mut g = RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(|| {
        framework::random::RandomSuper::new(seed_at(::av_lib::lot_base_texture_occupant::local_now())).game_static()
    }))
}

/// Seed of the file's program-start generator at the local time `now`: seconds counted from Julian day 0, `XORed` with [`RANDOM_SEED_XOR`].
fn seed_at(now: framework::class_registry::LocalTime) -> u32 {
    ::av_lib::lot_base_texture_occupant::static_random_seed(now, RANDOM_SEED_XOR)
}

/// Replaces `sRandom` (the static initializer's assignment; tests fix the seed with it).
pub fn set_s_random(r: framework::random::RandomSuper) {
    *RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r.game_static());
}

use framework::x86::cvttss2si as cvtt_i32;

use framework::x86::cvttss2si64 as cvtt_i64;

/// `f2i(x + 12582912.0f) - 0x4b400000`: the add rounds to the nearest even integer, the bits are it.
fn magic_round(x: f32) -> i32 {
    ((x + 12_582_912.0f32).to_bits().cast_signed()).wrapping_sub(0x4b40_0000)
}

/// The floor of eatGarbage: `k = f2i(-0.5f + x + 12582912.0f) - 0x4b400000`, then `k + 1` when
/// `x == (float)(k + 1)` (`ucomiss`, `cmovne`/`cmovp`: unordered keeps `k`).
fn magic_floor(x: f32) -> i32 {
    let bits = ((-0.5f32 + x) + 12_582_912.0f32).to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    if x == hi.to_f32_lossy() { hi } else { lo }
}

/// Reads the property as an i32. Returns None when the property is missing, or when the holder is absent.
fn prop_i32(h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<i32> {
    let p = h?.get_property(id)?;
    let mut out = 0i32;
    (p.get_property_value().get_val_sint32(&mut out) & 0xff != 0).then_some(out)
}

/// The identity Transform `UpdatePollutionVisualEffect` builds on the stack (`k_zero` fill,
/// the diagonal 1.0, scale 1.0, counter and flags 0) with the position written and then
/// `flags |= 1`, `++counter`.
fn effect_transform(x: f32, y: f32, z: f32) -> Transform {
    let row = |a: f32, b: f32, c: f32| Vector3 { x: a, y: b, z: c };
    Transform {
        generation: 1,
        flags: 1,
        rot: Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
        trans_scale: [x, y, z, 1.0],
    }
}

/// The visual effect class of the pollution effects (`CreateVisualEffect`'s first argument).
pub const POLLUTION_EFFECT_ID: u32 = 0x0a78_747a;

impl PollutionSimulator {
    fn neighbors_sim_rc(&self) -> Rc<dyn NeighborsSimulatorInterface> {
        self.neighbors_sim.borrow().clone().expect("this+0x58 null (the original does not test)")
    }

    /// Eats `amount` garbage in order:
    /// the export room (limit minus exported so far, which grows);
    /// the incinerator capacity (`incinerator`, which grows);
    /// the WTE capacity (`wte`, which grows);
    /// the landfills (landfill tile count times the transport capacity curve times the funding effect, minus supply, capped at free landfill room, added to supply);
    /// the abduction room.
    /// Returns the amount eaten. A capacity is used only when it exceeds the garbage, losing its fractional part; otherwise it is zeroed and nothing is eaten from it. Computed in f32, in this order.
    pub fn eat_garbage(&self, amount: f32, incinerator: &mut u32, wte: &mut u32) -> f32 {
        let mut x = amount;
        if x <= 0.0 {
            return 0.0;
        }
        let mut eaten = 0.0f32;
        if x > 0.0 {
            let room = self.garbage_export_capacity().wrapping_sub(self.garbage_exported().trunc::<i32>());
            if room > 0 {
                let cap = room.to_f32_lossy();
                let m = if x <= cap { x } else { cap };
                self.set_garbage_exported(cvtt_i64(self.garbage_exported().to_f32_lossy() + m));
                eaten = 0.0 + m;
                if cap >= x {
                    return eaten;
                }
                x -= cap;
            }
        }
        for (avail, converted) in [(&mut *wte, true), (&mut *incinerator, false)] {
            if x > 0.0 && *avail != 0 {
                let (consumed, left);
                if (*avail).to_f32_lossy() > x {
                    *avail = avail.wrapping_sub(magic_floor(x).cast_unsigned());
                    consumed = x;
                    left = 0.0;
                } else {
                    *avail = 0;
                    consumed = 0.0;
                    left = x;
                }
                if converted {
                    self.set_garbage_converted_to_energy(cvtt_i64(
                        self.garbage_converted_to_energy().to_f32_lossy() + consumed,
                    ));
                } else {
                    self.set_garbage_incinerated(cvtt_i64(self.garbage_incinerated().to_f32_lossy() + consumed));
                }
                eaten += consumed;
                x = left;
            }
        }
        if x > 0.0 {
            let ld = self.landfill_developer.borrow().clone().expect("this+0x70 null (the original does not test)");
            let (mut used, mut total) = (0u32, 0u32);
            ld.get_landfill_usage(&mut used, &mut total);
            let room = (total.cast_signed()).wrapping_sub(used.cast_signed());
            let effect = self.funding_effect();
            let tiles = ld.get_landfill_tile_count();
            let out = {
                let st = statics();
                let curve = st.garbage_transport_capacity.as_deref().expect("mpGarbageTransportCapacity null");
                response_curve_output(curve, tiles.to_f32_lossy())
            };
            let t = out * effect + 12_582_912.0f32;
            let mut n = (0xb4c0_0000u32.cast_signed())
                .wrapping_sub(self.garbage_supply())
                .wrapping_add(t.to_bits().cast_signed());
            if n > room {
                n = room;
            }
            if n > 0 {
                let c = n.to_f32_lossy();
                if c >= x {
                    let r = ((12_582_912.0f32 + x).to_bits().cast_signed()).wrapping_add(0xb4c0_0000u32.cast_signed());
                    PollutionSimulatorInterface::add_to_garbage_supply(self, r);
                    eaten += x;
                    x = 0.0;
                } else {
                    PollutionSimulatorInterface::add_to_garbage_supply(self, n);
                    x -= c;
                    eaten += c;
                }
            }
        }
        if x > 0.0 {
            let room =
                (statics().garbage_abduction_amount.cast_signed()).wrapping_sub(self.garbage_abducted().cast_signed());
            if room > 0 {
                let cap = room.to_f32_lossy();
                let m = if x <= cap { x } else { cap };
                self.set_garbage_abducted(cvtt_i64(self.garbage_abducted().to_f32_lossy() + m).trunc::<u32>());
                eaten += m;
            }
        }
        eaten
    }

    /// Spreads `remaining`, capped at `total`, over the list. Each building gets `min(remaining, total) / count`, limited by its free capacity (current capacity minus the Sint32 of `used_property`).
    /// A building without room gets `remaining / buildings left` instead. Stops when nothing remains or the list ends.
    pub fn set_occupant_list_used_capacity(
        &self,
        list: &[Option<Rc<dyn OccupantInterface>>],
        kind: u32,
        used_property: u32,
        total: u32,
        remaining: &mut u32,
        count: u32,
    ) {
        if total == 0 || count == 0 || *remaining == 0 {
            return;
        }
        let mut share = (*remaining).min(total) / count;
        let mut left = count.wrapping_sub(1);
        let mut it = list.iter();
        loop {
            let Some(occ) = it.next() else { return };
            let o = occ.as_ref().expect("null occupant in the list (the original does not test)");
            let holder = o.as_property_holder();
            let mut cap = 0u32;
            if PollutionSimulatorInterface::get_current_capacity(self, kind, occ.as_ref(), &mut cap) {
                let h = holder.as_ref().expect("AsPropertyHolder null (the original does not test)");
                if let Some(p) = h.get_property(used_property) {
                    let v = p.get_property_value_mut();
                    let used = v.as_sint32_2().cast_unsigned();
                    let free = cap.saturating_sub(used);

                    let take = if (share.cast_signed()) > (free.cast_signed()) {
                        if let Some(q) = remaining.checked_div(left) {
                            share = q;
                        }
                        free
                    } else {
                        share
                    };
                    *remaining = remaining.wrapping_sub(take);
                    v.set_val_sint32(used.wrapping_add(take).cast_signed());
                }
            }
            left = left.wrapping_sub(1);
            if *remaining == 0 {
                return;
            }
        }
    }

    /// For each building with a maintenance cost, if its budget item (purpose `0xca58edc7`) has a different cost, the difference is added to the line item's full expenses and the item's cost is changed to the new cost.
    /// The `BudgetItem` local is fully zeroed first.
    pub fn calc_maintenance_costs(&self, list: &[Option<Rc<dyn OccupantInterface>>]) {
        for occ in list {
            let o = occ.as_ref().expect("null occupant in the list (the original does not test)");
            let holder = o.as_property_holder();
            let mut cost = 0i64;
            if !PollutionSimulatorInterface::calc_occupant_maintenance_cost(self, occ.as_ref(), &mut cost) {
                continue;
            }
            let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
            let bs = ctx().budget_sim();
            if bs.get_budget_item_for_purpose(holder.as_ref(), 0xca58_edc7, &mut item)
                && cost != item.cost
                && let Some(li) = bs.get_line_item_from_budget_item(&mut item)
            {
                li.add_to_full_expenses(cost.wrapping_sub(item.cost));
                bs.change_budget_item_cost(holder.as_ref(), item.index.cast_signed(), cost);
            }
        }
    }

    /// For each building with the `from` property, copies its Sint32 value to the `to` property (as u32) when that exists, then resets `from` to 0.
    pub fn reset_occupant_list_capacity_used_property(
        &self,
        list: &[Option<Rc<dyn OccupantInterface>>],
        from: u32,
        to: u32,
    ) {
        for occ in list {
            let o = occ.as_ref().expect("null occupant in the list (the original does not test)");
            let h = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let Some(p) = h.get_property(from) else { continue };
            let v_from = p.get_property_value_mut();
            if let Some(p2) = h.get_property(to) {
                let v_to = p2.get_property_value_mut();
                let used = v_from.as_sint32_2();
                v_to.set_val_uint32(used.cast_unsigned());
            }
            v_from.set_val_sint32(0);
        }
    }

    /// Ages each building by the usage ratio `used_property / current capacity of kind`. When `used_property` is 0, a fixed pair of fields is used instead.
    /// Age grows by curve(ratio) * curve(funding) * rate (`0xea1cf220`) and is written to `0xc910b4cf`.
    /// Once the value at `0xea1cf221` (99 by default) is reached, the lot under the building becomes condition 2; at `0xea1cf222`, condition 4.
    pub fn age_occupant_list(&self, list: &[Option<Rc<dyn OccupantInterface>>], used_property: u32, kind: u32) {
        for occ in list {
            let o = occ.as_ref().expect("null occupant in the list (the original does not test)");
            let h = o.as_property_holder();
            let mut age = 0.0f32;
            let mut rate = 0.0f32;
            let mut cap = 0u32;
            let mut used = 0i32;
            let mut ratio = K_PERCENTAGE_ZERO;
            let mut worn = 99.0f32;
            let mut ruined = 99.0f32;
            let budget = self.budget.borrow().clone().expect("this+0x1c0 null (the original does not test)");
            let funding = budget.get_funding_percentage();
            if used_property != 0 {
                if let Some(x) = prop_i32(h.as_deref(), used_property) {
                    used = x;
                }
                PollutionSimulatorInterface::get_current_capacity(self, kind, occ.as_ref(), &mut cap);
                if cap != 0 && used > 0 {
                    ratio = used.to_f32_lossy() / cap.to_f32_lossy();
                }
            } else {
                let n = self.recycling_center_count().cast_unsigned();
                if n != 0 {
                    ratio = self.garbage_recycled().to_f32_lossy() / n.to_f32_lossy();
                }
            }
            prop_f32(h.as_deref(), 0xc910_b4cf, &mut age);
            prop_f32(h.as_deref(), 0xea1c_f220, &mut rate);
            prop_f32(h.as_deref(), 0xea1c_f221, &mut worn);
            prop_f32(h.as_deref(), 0xea1c_f222, &mut ruined);
            let m = response_curve_output(&self.st.borrow().curve_1c8, funding.0) * rate;
            age += response_curve_output(&self.st.borrow().curve_1e8, ratio) * m;
            let holder = h.as_ref().expect("AsPropertyHolder null (the original does not test)");
            ::av_lib::property::PropertyHelp::set_property_value_float32(&**holder, 0xc910_b4cf, age);
            if !(age >= ruined) && !(age >= worn) {
                continue;
            }
            let mut pos = [0.0f32; 3];
            o.get_position(&mut pos);
            let (mut cx, mut cz) = (0i32, 0i32);
            ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
            let lm = ctx().lot_manager();
            if let Some(lot) = lm.get_lot(cx, cz, false) {
                if age >= ruined {
                    lot.set_condition(Lot_BuildingCondition(4));
                } else if age >= worn {
                    lot.set_condition(Lot_BuildingCondition(2));
                }
            }
        }
    }

    /// For each waste-to-energy plant with the three properties, adds property `0x27812852` set to `0x08fd1613 * 0x88ecf76c / 0x48ebd0b1` (u32). This adds the property rather than resetting it.
    pub fn compute_waste_to_energy_list_current_capacity(&self) {
        let list: Vec<Option<Rc<dyn OccupantInterface>>> = self.waste_to_energy_buildings.borrow().clone();
        for occ in &list {
            let o = occ.as_ref().expect("null occupant in the list (the original does not test)");
            let h = o.as_property_holder();
            let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
            if prop_u32(h.as_deref(), 0x08fd_1613, &mut a)
                && prop_u32(h.as_deref(), 0x48eb_d0b1, &mut b)
                && prop_u32(h.as_deref(), 0x88ec_f76c, &mut c)
            {
                let h = h.as_ref().expect("AsPropertyHolder null (the original does not test)");
                h.add_property_u32(0x2781_2852, a.wrapping_mul(c) / b, false);
            }
        }
    }

    /// Advances the daily iterator. The next (x, z) goes into `carry`; when the iterator is exhausted it only moves to state 2 and `carry` is left unchanged.
    fn daily_step(it: &mut RandomIterator, carry: &mut (i32, i32)) {
        if it.flags != 0 {
            let n = it.modulus;
            let idx = it.counter_30;
            it.counter_30 = idx.wrapping_add(1);
            if idx >= n {
                it.valid = 2;
                return;
            }
            let cur = it.current.wrapping_add(it.step) % n;
            it.current = cur;
            let w = 1 - it.rect.left + it.rect.right;
            carry.0 = cur % w + it.rect.left;
            carry.1 = cur / w + it.rect.top;
            if idx.wrapping_add(1) == n {
                it.valid = 2;
            }
        } else {
            let count = it.cells.len().trunc::<i32>();
            let idx = it.counter_30;
            if idx >= count {
                it.valid = 2;
                return;
            }
            it.counter_30 = idx + 1;
            let v = it.cells[idx.wrap::<usize>()];
            carry.1 = i32::from(v & 0xff);
            carry.0 = i32::from(v >> 8);
            if idx + 1 == count {
                it.valid = 2;
            }
        }
    }

    /// Runs the daily simulation.
    /// First totals unused capacity of water treatment plants, incinerators and WTE plants, plus the month's incinerator and WTE capacity.
    /// Neighbor garbage deals: exports (`0x4773ffe5`) give 10% of each deal's amount; imports (`0x4773ffe4`) take at most that. Exported garbage is eaten, and the rest goes to supply.
    /// Then processes `cells_per_day` cells from the daily iterator: source grids are scaled by ordinance and zone factors of the 2x2 cells; each cell's garbage is handled (recycling, eating, landfill valve, uncollected total); traffic air and water treatment are applied; air and water values move by at most kMax * `PollutionDelta` (a lone water cell going to 0 is set to 0, otherwise to 1).
    /// When the cycle ends, the iterator resets and `EndOfCycle` is called.
    /// Finally, supply over capacity is eaten, used capacities are spread over the buildings, and maintenance costs are updated. The third list holds the recycling centers.
    /// Before the iterator yields a cell, `carry` is (0, 0). Zone types outside 0..16 panic.
    pub fn do_daily_simulation(&self) {
        let wtp: Vec<Option<Rc<dyn OccupantInterface>>> = self.water_treatment_plants.borrow().clone();
        let (mut wtp_unused, mut wtp_count) = (0u32, 0u32);
        for occ in &wtp {
            let v = self.unused_capacity(0xc8eb_d131, 0x28ec_f510, occ.as_ref()).unwrap_or(0);
            wtp_unused = wtp_unused.wrapping_add(v);
            wtp_count = wtp_count.wrapping_add(1);
        }
        self.set_monthly_incinerator_capacity(0);
        let inc: Vec<Option<Rc<dyn OccupantInterface>>> = self.incinerators.borrow().clone();
        let (mut inc_total, mut inc_count) = (0u32, 0u32);
        for occ in &inc {
            let mut cap = 0u32;
            if PollutionSimulatorInterface::get_current_capacity(self, 0xa8eb_cf0c, occ.as_ref(), &mut cap) {
                self.set_monthly_incinerator_capacity(
                    self.monthly_incinerator_capacity().wrapping_add(cap.cast_signed()),
                );
            }
            let v = self.unused_capacity(0xa8eb_cf0c, 0xe8ec_f641, occ.as_ref()).unwrap_or(0);
            inc_total = inc_total.wrapping_add(v);
            inc_count = inc_count.wrapping_add(1);
        }
        self.set_monthly_waste_to_energy_capacity(0);
        let wte: Vec<Option<Rc<dyn OccupantInterface>>> = self.waste_to_energy_buildings.borrow().clone();
        let (mut wte_total, mut wte_count) = (0u32, 0u32);
        for occ in &wte {
            let mut cap = 0u32;
            if PollutionSimulatorInterface::get_current_capacity(self, 0x48eb_d0b1, occ.as_ref(), &mut cap) {
                self.set_monthly_waste_to_energy_capacity(
                    self.monthly_waste_to_energy_capacity().wrapping_add(cap.cast_signed()),
                );
            }
            let v = self.unused_capacity(0x48eb_d0b1, 0x88ec_f76c, occ.as_ref()).unwrap_or(0);
            wte_total = wte_total.wrapping_add(v);
            wte_count = wte_count.wrapping_add(1);
        }
        let mut inc_unused = inc_total;
        let mut wte_unused = wte_total;

        // The neighbor deals (one list for both calls, as the original's local ilist).
        let ns = self.neighbors_sim_rc();
        let mut deals: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        ns.find_deals_of_type(NeighborsSimulator_DealType::DEAL_4773FFE5, &mut deals);
        let mut exported = 0i32;
        for d in &deals {
            if d.get_amount() > d.get_amount_used() {
                let amount = d.get_amount();
                let used = d.get_amount_used();
                let r = magic_round(amount.to_f32_lossy() * f32::from_bits(0x3dcc_cccd));
                d.set_amount_used(used.wrapping_add(r));
                exported = r.wrapping_add(exported);
                self.set_garbage_imported(self.garbage_imported().wrapping_add(i64::from(r)));
            }
        }
        ns.find_deals_of_type(NeighborsSimulator_DealType::DEAL_4773FFE4, &mut deals);
        for d in &deals {
            let amount = d.get_amount();
            let used = d.get_amount_used();
            if amount <= used {
                continue;
            }
            let mut n = amount.wrapping_sub(used);
            let lim = magic_round(d.get_amount().to_f32_lossy() * f32::from_bits(0x3dcc_cccd));
            if n > lim {
                n = lim;
            }
            let used = d.get_amount_used();
            d.set_amount_used(used.wrapping_add(n));
            self.set_garbage_export_capacity(self.garbage_export_capacity().wrapping_add(n));
        }
        let x = exported.to_f32_lossy();
        let eaten = self.eat_garbage(x, &mut inc_unused, &mut wte_unused);
        PollutionSimulatorInterface::add_to_garbage_supply(self, cvtt_i32(x - eaten));

        let os = self.ordinance_sim.borrow().clone().expect("this+0x38 null (the original does not test)");
        let f_traffic = os.get_cumulative_factor(0x8a67_e378, 0);
        let f_air = os.get_cumulative_factor(0x08f7_9b8e, 0);
        let f_water = os.get_cumulative_factor(0xe8f7_9c8b, 0);
        let f_garbage = os.get_cumulative_factor(0xe8f7_9c90, 0);
        let mut zone = [[0.0f32; 3]; 16];
        for (i, z) in zone.iter_mut().enumerate() {
            z[0] = os.get_cumulative_factor(0x8a67_e373, i.trunc::<u32>());
            z[1] = os.get_cumulative_factor(0x8a67_e374, i.trunc::<u32>());
            z[2] = os.get_cumulative_factor(0x8a67_e376, i.trunc::<u32>());
        }

        let mut wtp_left = wtp_unused;
        let cells = self.cells_per_day().cast_unsigned();
        let mut carry = (0i32, 0i32);
        let mut day = 0u32;
        while day < cells {
            let grid = |g: &RefCell<Option<Rc<dyn SimGridInterface<i16>>>>| {
                g.borrow().clone().expect("grid null (the original does not test)")
            };
            let (x, z) = (self.cell_x(), self.cell_z());
            let a0 = grid(&self.aux_grids[0]).get_cell_value(x.cast_signed(), z.cast_signed()).max(0);
            let a1 = grid(&self.aux_grids[1]).get_cell_value(x.cast_signed(), z.cast_signed()).max(0);
            let a2 = grid(&self.aux_grids[2]).get_cell_value(x.cast_signed(), z.cast_signed());
            let a3 = grid(&self.aux_grids[3]).get_cell_value(x.cast_signed(), z.cast_signed());
            let (a2, a3) = (a2.max(0), a3.max(0));
            let mut air = cvtt_i32(f32::from(a0) * f_air);
            let mut water = cvtt_i32(f32::from(a1) * f_water);
            let mut garbage = cvtt_i32(f32::from(a2) * f_garbage);
            let zm = self.zone_manager.borrow().clone().expect("this+0x40 null (the original does not test)");
            let (mut s0, mut s1, mut s2) = (0.0f32, 0.0f32, 0.0f32);
            let mut n = 0i32;
            let mut zoned = false;
            for i in 0..4u32 {
                let zx = (i & 1).wrapping_add(self.cell_x()).cast_signed();
                let zz = (i >> 1).wrapping_add(self.cell_z()).cast_signed();
                let zt = zm.get_zone_type(zx, zz);
                if zt != 14 {
                    let t = &zone[zt.wrap::<usize>()];
                    s0 += t[0];
                    s1 += t[1];
                    s2 += t[2];
                    if zt != 0 {
                        zoned = true;
                    }
                    n += 1;
                }
            }
            if zoned {
                self.set_sample_count(self.sample_count().wrapping_add(1));
            }
            let nf = n.to_f32_lossy();
            if n > 0 {
                let (a, b, c) = (s0 / nf, s1 / nf, s2 / nf);
                air = cvtt_i32(f32::from(air.trunc::<i16>()) * a);
                water = cvtt_i32(f32::from(water.trunc::<i16>()) * b);
                garbage = cvtt_i32(f32::from(garbage.trunc::<i16>()) * c);
            }
            let mut lot_count = i32::from(air.trunc::<i16>());
            let mut cell_idx = i32::from(water.trunc::<i16>());
            let g16 = garbage.trunc::<i16>();
            let per_cell = i32::from(g16).to_f32_lossy() / nf;
            let per_cell_int = magic_round(per_cell);
            let valve_min = if g16 == 0 { 1 } else { per_cell_int };
            let ts = self.traffic_sim.borrow().clone().expect("this+0x48 null (the original does not test)");
            for i in 0..4u32 {
                let cx = (i & 1).wrapping_add(self.cell_x());
                let cz = (i >> 1).wrapping_add(self.cell_z());
                let zt = zm.get_zone_type(cx.cast_signed(), cz.cast_signed());
                let mut gv = 0i32;
                PollutionSimulatorInterface::get_garbage_value(self, cx, cz, &mut gv);
                let map = ts
                    .get_air_polluting_traffic_map()
                    .expect("air polluting traffic map null (the original does not test)");
                let tv = map.get_cell_value(cx.cast_signed(), cz.cast_signed());
                let traffic = f32::from(tv) * statics().traffic_air_factor;
                if zt != 14 {
                    self.set_garbage_produced(self.garbage_produced().wrapping_add(i64::from(per_cell_int)));
                    let mut rem = per_cell;
                    if per_cell > 0.0 {
                        let e = self.recycling_center_effect();
                        if e > K_PERCENTAGE_ZERO {
                            let prod = e * per_cell;
                            let r = if per_cell < prod { per_cell } else { prod };
                            self.set_garbage_recycled(f64::from(r) + self.garbage_recycled());
                            rem = per_cell - r;
                        }
                    }
                    let gvf = gv.to_f32_lossy();
                    PollutionSimulatorInterface::set_garbage_value(self, cx, cz, 0);
                    let total = rem + gvf;
                    let tg = self.total_garbage_uncollected().cast_unsigned();
                    if tg >= gv.cast_unsigned() {
                        self.set_total_garbage_uncollected(tg.wrapping_sub(gv.cast_unsigned()).cast_signed());
                    }
                    let eaten = self.eat_garbage(total, &mut inc_unused, &mut wte_unused);
                    let mut left = total - eaten;
                    if left > 0.0 {
                        if left > 32767.0 {
                            PollutionSimulatorInterface::set_garbage_value(self, cx, cz, 0x7fff);
                            left += -32767.0f32;
                            self.set_total_garbage_uncollected(self.total_garbage_uncollected().wrapping_add(0x7fff));
                        } else {
                            let mut acc = left;
                            let d = self.garbage_capacity().wrapping_sub(self.garbage_supply());
                            if 32767.0 > left && d < 0 {
                                let d = d.wrapping_neg();
                                let take = if per_cell_int < d { valve_min } else { d };
                                let k = if take.to_f32_lossy() + left > 32767.0 {
                                    cvtt_i32(32767.0f32 - left)
                                } else {
                                    take
                                };
                                PollutionSimulatorInterface::add_to_garbage_supply(self, k.wrapping_neg());
                                acc = left + k.to_f32_lossy();
                                PollutionSimulatorInterface::set_garbage_value(self, cx, cz, cvtt_i32(acc));
                            } else {
                                PollutionSimulatorInterface::set_garbage_value(self, cx, cz, cvtt_i32(left));
                            }
                            let tg = self.total_garbage_uncollected().cast_unsigned();
                            self.set_total_garbage_uncollected(cvtt_i64(tg.to_f32_lossy() + acc).trunc::<i32>());
                            left = 0.0;
                        }
                    }
                    if left > 0.0 {
                        PollutionSimulatorInterface::add_to_garbage_supply(self, cvtt_i32(left));
                    }
                }
                lot_count = cvtt_i32(lot_count.to_f32_lossy() + traffic * f_traffic);
            }
            self.set_water_demand_sum(self.water_demand_sum().wrapping_add(cell_idx));
            if wtp_left != 0 && (water.trunc::<i16>()) > 0 {
                let mut t = wtp_left.cast_signed();
                let (f224, f228) = (self.prev_water_demand_sum(), self.prev_water_treated_sum());
                if f224 > 0 && f228 > 0 && wtp_left <= f228.cast_unsigned() {
                    let ratio = f228.to_f32_lossy() / f224.to_f32_lossy();
                    let r = magic_round(cell_idx.to_f32_lossy() * ratio);
                    t = if r == 0 { 1 } else { r };
                }
                if t > cell_idx {
                    t = cell_idx;
                }
                if t.cast_unsigned() > wtp_left {
                    t = wtp_left.cast_signed();
                }
                self.set_water_treated_sum(self.water_treated_sum().wrapping_add(t));
                cell_idx = cell_idx.wrapping_sub(t);
                wtp_left = wtp_left.wrapping_sub(t.cast_unsigned());
            }
            self.set_water_sum(self.water_sum().wrapping_add(cell_idx));
            self.set_air_sum(self.air_sum().wrapping_add(lot_count));
            self.set_radiation_sum(self.radiation_sum().wrapping_add(i32::from(a3.cast_unsigned())));
            let clamp = |v: i32| {
                if v <= 0 {
                    0
                } else if v < 0x8000 {
                    v
                } else {
                    0x7fff
                }
            };
            let (clamp_a, clamp_w) = (clamp(lot_count), clamp(cell_idx));
            let (max_air, max_water) = {
                let st = statics();
                (st.max_air_pollution_delta, st.max_water_pollution_delta)
            };
            let mut cur = 0i32;
            PollutionSimulatorInterface::get_air_value(self, self.cell_x(), self.cell_z(), &mut cur);
            if cur < clamp_a {
                let d = (clamp_a.wrapping_sub(cur).cast_unsigned()).min(max_air);
                PollutionSimulatorInterface::set_air_value(
                    self,
                    self.cell_x(),
                    self.cell_z(),
                    (d.cast_signed()).wrapping_add(cur),
                );
            } else if cur > clamp_a {
                let d = (cur.wrapping_sub(clamp_a).cast_unsigned()).min(max_air);
                PollutionSimulatorInterface::set_air_value(
                    self,
                    self.cell_x(),
                    self.cell_z(),
                    cur.wrapping_sub(d.cast_signed()),
                );
            }
            PollutionSimulatorInterface::get_water_value(self, self.cell_x(), self.cell_z(), &mut cur);
            if cur < clamp_w {
                let d = (clamp_w.wrapping_sub(cur).cast_unsigned()).min(max_water);
                PollutionSimulatorInterface::set_water_value(
                    self,
                    self.cell_x(),
                    self.cell_z(),
                    (d.cast_signed()).wrapping_add(cur),
                );
            } else if cur > clamp_w {
                let d = (cur.wrapping_sub(clamp_w).cast_unsigned()).min(max_water);
                let mut v = cur.wrapping_sub(d.cast_signed());
                if v == 0 {
                    let (cx, cz) = (self.cell_x(), self.cell_z());
                    let mut nb = 0i32;
                    let mut lone = if cx == 0 {
                        true
                    } else {
                        PollutionSimulatorInterface::get_water_value(self, cx - 1, cz, &mut nb);
                        nb < 2
                    };
                    if lone && self.cell_z() != 0 {
                        PollutionSimulatorInterface::get_water_value(self, self.cell_x(), self.cell_z() - 1, &mut nb);
                        if nb > 1 {
                            lone = false;
                        }
                    }
                    let gx = self.cell_x();
                    let w = grid(&self.aux_grids[0]).get_tract_count_x();
                    if lone && gx < (w.cast_unsigned()).wrapping_sub(1) {
                        PollutionSimulatorInterface::get_water_value(self, self.cell_x() + 1, self.cell_z(), &mut nb);
                        if nb > 1 {
                            lone = false;
                        }
                    }
                    let gz = self.cell_z();
                    let h = grid(&self.aux_grids[0]).get_tract_count_z();
                    if lone && gz < (h.cast_unsigned()).wrapping_sub(1) {
                        PollutionSimulatorInterface::get_water_value(self, self.cell_x(), self.cell_z() + 1, &mut nb);
                        if nb > 1 {
                            lone = false;
                        }
                    }
                    v = i32::from(!lone);
                }
                PollutionSimulatorInterface::set_water_value(self, self.cell_x(), self.cell_z(), v);
            }
            let exhausted = self.st.borrow().iterator.valid == 2;
            if exhausted {
                self.st.borrow_mut().iterator.reset(true);
                self.end_of_cycle();
            }
            {
                let mut it_st = self.st.borrow_mut();
                let it = &mut it_st.iterator;
                if !(exhausted && it.valid == 2) {
                    Self::daily_step(it, &mut carry);
                }
            }
            self.set_cell_x((carry.0.cast_unsigned()).wrapping_mul(2));
            self.set_cell_z((carry.1.cast_unsigned()).wrapping_mul(2));
            day += 1;
        }

        let d = self.garbage_capacity().wrapping_sub(self.garbage_supply());
        if d < 0 {
            let d = d.wrapping_neg();
            let ei = cvtt_i32(self.eat_garbage(d.to_f32_lossy(), &mut inc_unused, &mut wte_unused));
            let rest = d.wrapping_sub(ei).cast_unsigned();
            let valve = statics().max_garbage_on_valve;
            let over = rest.saturating_sub(valve);
            PollutionSimulatorInterface::add_to_garbage_supply(
                self,
                (over.cast_signed()).wrapping_add(ei).wrapping_neg(),
            );
        }
        let mut r = wtp_unused.wrapping_sub(wtp_left);
        if r != 0 {
            let list = self.water_treatment_plants.borrow().clone();
            self.set_occupant_list_used_capacity(&list, 0xc8eb_d131, 0x28ec_f510, wtp_unused, &mut r, wtp_count);
        }
        let mut r = inc_total.wrapping_sub(inc_unused);
        if r != 0 {
            let list = self.incinerators.borrow().clone();
            self.set_occupant_list_used_capacity(&list, 0xa8eb_cf0c, 0xe8ec_f641, inc_total, &mut r, inc_count);
        }
        let mut r = wte_total.wrapping_sub(wte_unused);
        if r != 0 {
            let list = self.waste_to_energy_buildings.borrow().clone();
            self.set_occupant_list_used_capacity(&list, 0x48eb_d0b1, 0x88ec_f76c, wte_total, &mut r, wte_count);
        }
        let list = self.water_treatment_plants.borrow().clone();
        self.calc_maintenance_costs(&list);
        let list = self.incinerators.borrow().clone();
        self.calc_maintenance_costs(&list);
        let list = self.recycling_centers.borrow().clone();
        self.calc_maintenance_costs(&list);
    }

    /// One pollution effect of a block: above 0.05 (and, but for the water effect, when a related
    /// flag is set) the effect gets the alpha or is created at `pos` with visual effect id `id`,
    /// has its source transform and float parameters set, and is started; otherwise a live one is
    /// stopped (if started), released and cleared.
    fn update_block_effect(
        &self,
        slot_vec: usize,
        idx: usize,
        alpha: f32,
        show: bool,
        id: u32,
        param_type: u32,
        pos: impl FnOnce() -> (f32, f32, f32),
    ) {
        let cur = self.effects[slot_vec].borrow()[idx].clone();
        if alpha > 0.05f32 && show {
            if let Some(e) = cur {
                e.set_float_params(VisualEffectParamType(param_type), &[alpha]);
            } else {
                let (x, y, z) = pos();
                let tr = effect_transform(x, y, z);
                let em = self.effects_manager.borrow().clone().expect("this+0x68 null (the original does not test)");
                let mut slot: Option<Rc<dyn VisualEffectInterface>> = None;
                em.create_visual_effect_by_ids(POLLUTION_EFFECT_ID, id, &mut slot);
                self.effects[slot_vec].borrow_mut()[idx] = slot.clone();
                if let Some(e) = slot {
                    e.set_source_transform(&tr);
                    e.set_float_params(VisualEffectParamType(param_type), &[alpha]);
                    e.start(VisualEffectTransitionType(0));
                }
            }
        } else if let Some(e) = cur {
            if e.is_started() {
                e.stop(VisualEffectTransitionType(0));
            }
            self.effects[slot_vec].borrow_mut()[idx] = None;
        }
    }

    /// Recomputes the worst tracts over every 8x8 block of the effect iterator, clearing values first.
    /// Per block, sums of water, air, radiation and garbage (each shifted right by 6; garbage masked to 15 bits) are taken. The worst tract keeps the block centre (x*8+4, z*8+4).
    /// Each sum / 32767 goes through its alpha curve and drives the block's effect (ids 1 to 4).
    /// The water effect sits at a random offset (two uniform values from the shared RNG, +/- cell width * 2) at altitude 0. The others sit at the block middle on the terrain, with radiation raised 3.
    pub fn update_pollution_visual_effect(&self) {
        let city = self.city.borrow().clone().expect("this+0x28 null (the original does not test)");
        let cw_x = city.cell_width_x();
        let cw_z = city.cell_width_z();
        let ncx = ctx().city().cell_count_x();
        self.st.borrow_mut().effect_iterator.reset(true);
        for t in self.st.borrow_mut().worst_tracts.iter_mut() {
            t.value = 0;
        }
        if self.st.borrow().effect_iterator.valid == 2 {
            return;
        }
        let block_w = cvtt_i32(cw_x * 8.0f32);
        let block_depth = cvtt_i32(cw_z * 8.0f32);
        let blocks_x = ncx / 8;
        let dx = f64::from(block_w / 4);
        let dz = f64::from(block_depth / 4);
        let half_x = (block_w / 2).to_f32_lossy();
        let half_z = (block_depth / 2).to_f32_lossy();
        let grid = |g: &RefCell<Option<Rc<dyn SimGridInterface<i16>>>>| {
            g.borrow().clone().expect("grid null (the original does not test)")
        };
        loop {
            let (bx, bz);
            {
                let mut it_st = self.st.borrow_mut();
                let it = &mut it_st.effect_iterator;
                if it.flags != 0 {
                    let n = it.modulus;
                    let idx = it.counter_30;
                    it.counter_30 = idx.wrapping_add(1);
                    if idx >= n {
                        it.valid = 2;
                        return;
                    }
                    let cur = it.current.wrapping_add(it.step) % n;
                    it.current = cur;
                    let w = 1 - it.rect.left + it.rect.right;
                    bx = cur % w + it.rect.left;
                    bz = cur / w + it.rect.top;
                    if idx.wrapping_add(1) == n {
                        it.valid = 2;
                    }
                } else {
                    let count = it.cells.len().trunc::<i32>();
                    let idx = it.counter_30;
                    if idx >= count {
                        it.valid = 2;
                        return;
                    }
                    it.counter_30 = idx + 1;
                    let v = it.cells[idx.wrap::<usize>()];
                    bz = i32::from(v & 0xff);
                    bx = i32::from(v >> 8);
                    if idx + 1 == count {
                        it.valid = 2;
                    }
                }
            }
            let (x8, z8) = (bx.wrapping_mul(8), bz.wrapping_mul(8));
            let (gw, ga, gr, gg) = (
                grid(&self.pollution_grids[1]),
                grid(&self.pollution_grids[0]),
                grid(&self.aux_grids[3]),
                grid(&self.pollution_grids[2]),
            );
            let [sw, sa, sr, sg] = effect_block_sums([&*gw, &*ga, &*gr, &*gg], x8, z8);
            let (water, air, garbage, radiation) = (sw >> 6, sa >> 6, sg >> 6, sr >> 6);
            let center = ((x8 | 4).trunc::<u16>(), (z8 | 4).trunc::<u16>());
            for (t, v) in self.st.borrow_mut().worst_tracts.iter_mut().zip([air, water, garbage]) {
                if t.value < v {
                    *t = WorstTract { x: center.0, z: center.1, value: v };
                }
            }
            let alpha = |which: usize, v: u32| {
                let st = statics();
                let curve = match which {
                    0 => &st.wp_effect_alpha_curve,
                    1 => &st.ap_effect_alpha_curve,
                    2 => &st.rp_effect_alpha_curve,
                    _ => &st.gp_effect_alpha_curve,
                };
                response_curve_output(
                    curve.as_deref().expect("alpha curve null"),
                    v.cast_signed().to_f32_lossy() / 32767.0f32,
                )
            };
            let idx = (bz.wrapping_mul(blocks_x)).wrapping_add(bx).cast_unsigned() as usize;
            let show = self.show_effects() != 0;
            let block_pos = |lift: f32| {
                let fx = x8.to_f32_lossy();
                let px = city.cell_width_x() * fx + half_x;
                let fz = z8.to_f32_lossy();
                let pz = city.cell_width_z() * fz + half_z;
                let terrain = ctx().terrain();
                let alt = terrain.get_altitude(px, pz);
                (px, if lift == 0.0 { alt } else { alt + lift }, pz)
            };
            let a_wp = alpha(0, water);
            self.update_block_effect(0, idx, a_wp, true, 1, 3, || {
                let fx = x8.to_f32_lossy();
                let px = f64::from(city.cell_width_x() * fx);
                let rx = with_s_random(|r| r.random_double_range_uniform(-dx, dx));
                let tx = (rx + px).to_f32_lossy();
                let fz = z8.to_f32_lossy();
                let pz = f64::from(city.cell_width_z() * fz);
                let rz = with_s_random(|r| r.random_double_range_uniform(-dz, dz));
                let tz = (rz + pz).to_f32_lossy();
                (tx, 0.0, tz)
            });
            let a_ap = alpha(1, air);
            self.update_block_effect(1, idx, a_ap, show, 2, 2, || block_pos(0.0));
            let a_rp = alpha(2, radiation);
            self.update_block_effect(2, idx, a_rp, show, 3, 2, || block_pos(3.0));
            let a_gp = alpha(3, garbage);
            self.update_block_effect(3, idx, a_gp, show, 4, 2, || block_pos(0.0));
            if self.st.borrow().effect_iterator.valid == 2 {
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Ficha R5-O0-12c: the interface, the messages, the monthly simulation and the occupants.
// ---------------------------------------------------------------------------------------------

/// Percentage constant for 100%, equal to 1.0.
pub const K_PERCENTAGE_ONE_HUNDRED: f32 = 1.0;

/// Four zero default outer values.
pub const DEFAULT_OUTER_VALUES: [i32; 4] = [0, 0, 0, 0];
/// Default radii for the four occupant-changed effects: 2.5, 1.5, 0.5 and 4.0.
pub const DEFAULT_RADIUS: [f32; 4] = [2.5, 1.5, 0.5, 4.0];

/// The wrapping sums of the 8x8 cell block at (`x8`, `z8`) over the water, air, radiation and garbage grids, in that
/// order; garbage values are masked to 15 bits. Each cell reads the value of its tract, `(x >> shift, z >> shift)` in
/// the grid's own tract shift, exactly as a cell lookup does, but each grid's rows are borrowed once for the block.
fn effect_block_sums(grids: [&dyn SimGridInterface<i16>; 4], x8: i32, z8: i32) -> [u32; 4] {
    let tract = |v: i32, shift: i32| ((v >> u32::from(shift.trunc::<u8>() & 31)) as isize).cast_unsigned();
    let mut sums = [0u32; 4];
    for (k, (g, sum)) in grids.iter().zip(&mut sums).enumerate() {
        let rows = g.get_grid_data();
        let shift = g.get_tract_shift();
        let mask = if k == 3 { 0x7fff } else { u32::MAX };
        let mut cx = x8;
        loop {
            let row = &rows[tract(cx, shift)];
            let mut cz = z8.wrapping_sub(1);
            loop {
                cz = cz.wrapping_add(1);
                *sum = sum.wrapping_add(i32::from(row[tract(cz, shift)].get()).cast_unsigned() & mask);
                if cz >= z8.wrapping_add(7) {
                    break;
                }
            }
            if cx >= x8.wrapping_add(7) {
                break;
            }
            cx = cx.wrapping_add(1);
        }
    }
    sums
}

/// A grid member; the original calls through it without testing.
fn grid(cell: &RefCell<Option<Rc<dyn SimGridInterface<i16>>>>, what: &str) -> Rc<dyn SimGridInterface<i16>> {
    cell.borrow().clone().unwrap_or_else(|| panic!("{what} null (the original does not test)"))
}

use framework::x86::cvttsd2si as cvtt_sd_i32;

use framework::cast::*;
use framework::x86::cvttsd2si64 as cvtt_sd_i64;

/// Reads a bool property from the holder.
fn prop_bool(h: Option<&dyn PropertyHolderInterface>, id: u32) -> Option<bool> {
    let h = h?;
    let p = h.get_property(id)?;
    let mut v = false;
    if p.get_property_value().get_val_bool(&mut v) & 0xff != 0 { Some(v) } else { None }
}

/// `cSCPropertyHelp::GetPropertyValue(cISCPropertyHolder` const*, unsigned int, long long&): `GetValSint64`.
fn prop_i64(h: Option<&dyn PropertyHolderInterface>, id: u32, out: &mut i64) -> bool {
    let Some(h) = h else { return false };
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_sint64(out) & 0xff != 0,
        None => false,
    }
}

/// Sets an i32 property on the holder. Returns false if the property is missing.
fn set_prop_i32(h: &dyn PropertyHolderInterface, id: u32, v: i32) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value_mut().set_val_sint32(v);
            true
        }
        None => false,
    }
}

/// Sets a u32 property on the holder.
fn set_prop_u32(h: &dyn PropertyHolderInterface, id: u32, v: u32) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value_mut().set_val_uint32(v);
            true
        }
        None => false,
    }
}

/// Sets an i64 property on the holder.
fn set_prop_i64(h: &dyn PropertyHolderInterface, id: u32, v: i64) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value_mut().set_val_sint64(v);
            true
        }
        None => false,
    }
}

/// Adds a radius effect to a grid of i16 rows at (x, z) within a w by h area, using the given radius, centre and edge values.
fn add_radius_effect(
    grid: &[Vec<std::cell::Cell<i16>>],
    w: i32,
    h: i32,
    x: i32,
    z: i32,
    radius: f32,
    center: f32,
    edge: f32,
) {
    ::av_lib::map_utilities::MapUtilities::add_radius_effect_i16(grid, w, h, x, z, radius, center, edge);
}

/// Whether the grid has the tract (x, z).
fn tract_in_grid(g: &dyn SimGridInterface<i16>, x: i32, z: i32) -> bool {
    (0..g.get_tract_count_x()).contains(&x) && (0..g.get_tract_count_z()).contains(&z)
}

/// The occupant of 0x99ef1142/0x99ef1143: the message's `Object` here.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// Static initialization. Sets up the file's constant tables and the maximum sanitation funding percentage (1.2, [`MAX_SANITATION_FUNDING_PERCENTAGE`]).
/// Seeds the random generator with ((Julian day) * 86400 + hours * 3600 + minutes * 60 + seconds) XOR 0x4c09c4d3 of local time, or just the salt when the day is 0. This is the generator's one seeding.
pub fn global_sub_i_pollution_simulator() {
    set_s_random(framework::random::RandomSuper::new(seed_at(::av_lib::lot_base_texture_occupant::local_now())));
}

impl PollutionSimulator {
    /// The worst tract `i` (0x330 + 8i): u16 x, u16 z, u32 value.
    fn worst_tract(&self, i: usize, x: &mut i32, z: &mut i32, v: &mut i32) {
        let t = self.st.borrow().worst_tracts[i];
        *x = i32::from(t.x);
        *z = i32::from(t.z);
        *v = t.value.cast_signed();
    }

    /// Adds or removes an occupant in the list.
    /// Add: takes a reference and appends the occupant, returning true.
    /// Remove: erases the first equal pointer and releases it, returning true; returns false if not found.
    /// `this` is unused.
    pub fn add_or_remove_occupant(
        list: &mut Vec<Option<Rc<dyn OccupantInterface>>>,
        occ: Option<&Rc<dyn OccupantInterface>>,
        add: bool,
    ) -> bool {
        if add {
            let o = occ.expect("null occupant (AddRef on null in the original)");
            list.push(Some(o.clone()));
            return true;
        }
        let key = occ.map(|o| Rc::as_ptr(o).cast::<()>());
        let Some(i) = list.iter().position(|e| e.as_ref().map(|o| Rc::as_ptr(o).cast::<()>()) == key) else {
            return false;
        };
        list.remove(i);
        // the original's Release through the pointer (a null one crashes); the reference is the Rc's
        let _ = occ.expect("null occupant (Release on null in the original)");
        true
    }

    /// Sets the funding effect to tuning curve `0x6911e2df` (looked up under `TUNING_KEY`), evaluated at the funding value (two funding fields multiplied) times 100 times 0.01.
    pub fn simulation_begin(&self) {
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_key(&TUNING_KEY, 0x6911_e2df);
        let budget = self.budget.borrow().clone().expect("this+0x1c0 null (the original does not test)");
        let funding = budget.get_funding_percentage().0;
        let out = response_curve_output(&curve, funding * 100.0f32);
        self.set_funding_effect(out * f32::from_bits(0x3c23_d70a));
    }

    /// Monthly simulation. Clears the amount used on garbage deals `0x4773ffe5` and `0x4773ffe4`, and sums their amounts (i64).
    /// The sanitation expense (budget line item 0x14, set with full expenses) is the truncated product of the float sum of three monthly fields and a rate field.
    /// The current month's counter is copied to the previous-month counter. The month's totals are copied to the previous-month slots and recorded in history (low 32 bits), then cleared.
    /// Ages the lists and resets their used capacities, computes the WTE capacity, updates the pollution visual effect, and marks neighbor deals dirty.
    pub fn do_monthly_simulation(&self) {
        let ns = self.neighbors_sim.borrow().clone().expect("this+0x58 null (the original does not test)");
        let mut deals: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        ns.find_deals_of_type(NeighborsSimulator_DealType(0x4773_ffe5), &mut deals);
        for d in deals.drain(..) {
            d.set_amount_used(0);
        }
        ns.find_deals_of_type(NeighborsSimulator_DealType(0x4773_ffe4), &mut deals);
        let mut sum = 0i64;
        for d in deals.drain(..) {
            d.set_amount_used(0);
            let a = d.get_amount();
            sum = sum.wrapping_add(i64::from(a));
        }
        let total = sum
            .wrapping_add(self.garbage_incinerated())
            .wrapping_add(self.garbage_converted_to_energy())
            .wrapping_add(self.garbage_landfilled());
        let x = total.to_f32_lossy() * self.expense_per_garbage();
        let budget = self.budget.borrow().clone().expect("this+0x1c0 null (the original does not test)");
        let item = budget.get_line_item(0x14).expect("GetLineItem(0x14) null (the original does not test)");
        let v = cvtt_i64(x);
        item.set_full_expenses(v);
        self.set_sanitation_expense(v);
        self.set_garbage_abducted_prev_month(self.garbage_abducted());
        self.set_garbage_produced_prev_month(self.garbage_produced());
        self.set_garbage_imported_prev_month(self.garbage_imported());
        self.set_garbage_exported_prev_month(self.garbage_exported());
        self.set_garbage_recycled_prev_month(self.garbage_recycled());
        self.set_garbage_incinerated_prev_month(self.garbage_incinerated());
        self.set_garbage_converted_to_energy_prev_month(self.garbage_converted_to_energy());
        self.set_garbage_landfilled_prev_month(self.garbage_landfilled());
        let hw = ctx().history_warehouse();
        hw.record_history_data(0xea11_0158, self.garbage_produced().trunc::<i32>());
        hw.record_history_data(0x8ab2_f258, self.garbage_imported().trunc::<i32>());
        hw.record_history_data(0x6ab2_f260, self.garbage_exported().trunc::<i32>());
        hw.record_history_data(0xea11_016f, cvtt_sd_i32(self.garbage_recycled()));
        hw.record_history_data(0xea11_0197, self.garbage_incinerated().trunc::<i32>());
        hw.record_history_data(0xea11_01a1, self.garbage_converted_to_energy().trunc::<i32>());
        hw.record_history_data(0xea11_01aa, self.garbage_landfilled().trunc::<i32>());
        self.set_garbage_export_capacity(0);
        self.set_garbage_abducted(0);
        self.set_garbage_produced(0);
        self.set_garbage_imported(0);
        self.set_garbage_exported(0);
        self.set_garbage_recycled(0.0);
        self.set_garbage_incinerated(0);
        self.set_garbage_converted_to_energy(0);
        self.set_garbage_landfilled(0);
        let l = self.water_treatment_plants.borrow().clone();
        self.age_occupant_list(&l, 0x28ec_f510, 0xc8eb_d131);
        let l = self.incinerators.borrow().clone();
        self.age_occupant_list(&l, 0xe8ec_f641, 0xa8eb_cf0c);
        let l = self.recycling_centers.borrow().clone();
        self.age_occupant_list(&l, 0, 0);
        let l = self.water_treatment_plants.borrow().clone();
        self.reset_occupant_list_capacity_used_property(&l, 0x28ec_f510, 0x08fc_db69);
        let l = self.incinerators.borrow().clone();
        self.reset_occupant_list_capacity_used_property(&l, 0xe8ec_f641, 0xa8fc_dba8);
        self.compute_waste_to_energy_list_current_capacity();
        let l = self.waste_to_energy_buildings.borrow().clone();
        self.reset_occupant_list_capacity_used_property(&l, 0x88ec_f76c, 0x28fc_dbb0);
        self.update_pollution_visual_effect();
        ctx().neighbors_sim().mark_deals_dirty();
    }

    /// Does nothing for an occupant whose flag property is true.
    /// Otherwise, the four-element pollution array is applied to the cells of the city's bounding box: the third value is added or subtracted per cell, and the matching tract value is updated. The bounding box is then marked as changed.
    /// Next, for each of the four pollution grids with a radius greater than zero, a radius effect is added or subtracted at the occupant's tract, using that grid's value and its outer value. Default radii are 2.5, 1.5, 0.5 and 4.0.
    /// Buildings are tracked in lists by property: water, incinerator, waste-to-energy (whose capacity is clamped at zero) and recycling (whose count is kept). The used and current properties are added and zeroed on insertion.
    /// Finally, the budget item for the relevant purpose, line item 10, is added or removed, and its cost is recorded.
    /// The function returns nothing.
    pub fn do_occupant_changed(&self, occ: Option<&Rc<dyn OccupantInterface>>, added: bool) {
        let o = occ.expect("null occupant (the original does not test)");
        let holder = o.as_property_holder();
        if prop_bool(holder.as_deref(), 0x0292_44db).unwrap_or(false) {
            return;
        }
        let hh = holder.clone().expect("AsPropertyHolder null (the original does not test)");
        let h: &dyn PropertyHolderInterface = &*hh;
        if let Some(p) = h.get_property(0x2781_2851) {
            // The four values are read without checking the count: a short array reads as 0.
            let vals: Vec<i32> = p.get_property_value_mut().sint32_values();
            let outer: Vec<i32> = match h.get_property(0xaa58_32f3) {
                Some(p2) => p2.get_property_value_mut().sint32_values(),
                None => DEFAULT_OUTER_VALUES.to_vec(),
            };
            let (mut min, mut max) = ([0f32; 3], [0f32; 3]);
            o.get_bounding_box(&mut min, &mut max);
            let city = self.city.borrow().clone().expect("this+0x28 null (the original does not test)");
            let (mut x0, mut z0, mut x1, mut z1) = (0i32, 0i32, 0i32, 0i32);
            city.position_to_cell(min[0], min[2], &mut x0, &mut z0);
            city.position_to_cell(max[0], max[2], &mut x1, &mut z1);
            let base_value = vals.get(2).copied().unwrap_or_default();
            let delta = if added { base_value } else { base_value.wrapping_neg() };
            let g = grid(&self.aux_grids[2], "this+0x88");
            let shift = g.get_tract_shift().cast_unsigned();
            let mut x = x0;
            if x <= x1 {
                loop {
                    let mut z = z0;
                    if z <= z1 {
                        let tx = x.wrapping_shr(shift);
                        loop {
                            // A lot reaching past the map edge has cells with no tract.
                            if tract_in_grid(&*g, tx, z.wrapping_shr(shift)) {
                                let v = g.get_cell_value(x, z).wrapping_add(delta.trunc::<i16>());
                                g.set_tract_value(tx, z.wrapping_shr(shift), v);
                            }
                            let more = z < z1;
                            z = z.wrapping_add(1);
                            if !more {
                                break;
                            }
                        }
                    }
                    let more = x < x1;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            self.st.borrow_mut().flags[3] = 1;
            let mut pos = [0f32; 3];
            o.get_position(&mut pos);
            let radius: Vec<f32> = match h.get_property(0x68ee_9764) {
                Some(p3) => p3.get_property_value_mut().float32_values(),
                None => DEFAULT_RADIUS.to_vec(),
            };
            for i in 0..4 {
                let r = radius.get(i).copied().unwrap_or_default();
                if r > 0.0 {
                    let g = grid(&self.aux_grids[i], "this+0x78[i]");
                    let w = g.get_tract_count_x();
                    let hz = g.get_tract_count_z();
                    let (mut tx, mut tz) = (0i32, 0i32);
                    g.position_to_tract(pos[0], pos[2], &mut tx, &mut tz);
                    g.get_tract_size();
                    let data = g.get_grid_data();
                    let v = vals.get(i).copied().unwrap_or_default();
                    let w2 = outer.get(i).copied().unwrap_or_default();
                    let (v, w2) = if added { (v, w2) } else { (v.wrapping_neg(), w2.wrapping_neg()) };
                    add_radius_effect(&data, w, hz, tx, tz, r, v.to_f32_lossy(), w2.to_f32_lossy());
                }
            }
        }
        let null = std::ptr::null_mut();
        if h.get_property(0xc8eb_d131).is_some() {
            Self::add_or_remove_occupant(&mut self.water_treatment_plants.borrow_mut(), occ, added);
            if added {
                h.add_property_data(0x28ec_f510, null, 1, false);
                set_prop_i32(h, 0x28ec_f510, 0);
                h.add_property_data(0x08fc_db69, null, 1, false);
                set_prop_u32(h, 0x08fc_db69, 0);
            }
        }
        if h.get_property(0xa8eb_cf0c).is_some() {
            Self::add_or_remove_occupant(&mut self.incinerators.borrow_mut(), occ, added);
            if added {
                h.add_property_data(0xe8ec_f641, null, 1, false);
                set_prop_i32(h, 0xe8ec_f641, 0);
                h.add_property_data(0xa8fc_dba8, null, 1, false);
                set_prop_u32(h, 0xa8fc_dba8, 0);
            }
        }
        if let Some(p) = h.get_property(0x48eb_d0b1) {
            let cap = p.get_property_value_mut().as_uint32_2().cast_signed();
            Self::add_or_remove_occupant(&mut self.waste_to_energy_buildings.borrow_mut(), occ, added);
            let v = if added {
                h.add_property_data(0x88ec_f76c, null, 1, false);
                set_prop_i32(h, 0x88ec_f76c, 0);
                h.add_property_data(0x28fc_dbb0, null, 1, false);
                set_prop_u32(h, 0x28fc_dbb0, 0);
                let mut c = 0u32;
                if prop_u32(Some(h), 0x2781_2852, &mut c) {
                    h.add_property_data(0x08fd_1613, null, 1, false);
                    set_prop_u32(h, 0x08fd_1613, c);
                    h.add_property_u32(0x2781_2852, 0, false);
                }
                cap.wrapping_add(self.monthly_waste_to_energy_capacity())
            } else {
                self.monthly_waste_to_energy_capacity().wrapping_sub(cap)
            };
            self.set_monthly_waste_to_energy_capacity(v);
            if v < 0 {
                self.set_monthly_waste_to_energy_capacity(0);
            }
        }
        if h.get_property(0x88ed_1059).is_some() {
            Self::add_or_remove_occupant(&mut self.recycling_centers.borrow_mut(), occ, added);
            self.set_recycling_center_count(self.recycling_centers.borrow().len().trunc::<i32>());
        }
        let bs = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem::default();
        if !bs.get_budget_item_for_purpose(holder.as_ref(), 0xca58_edc7, &mut item) || item.line_item_id != 10 {
            return;
        }
        if added {
            bs.add_budget_item_to_budget(holder.as_ref(), item.index.cast_signed());
        } else {
            bs.remove_budget_item_from_budget(holder.as_ref(), item.index.cast_signed());
        }
        set_prop_i64(h, 0x2a58_d350, item.cost);
    }
}

#[cfg(test)]
mod tests_effect_blocks;
#[cfg(test)]
mod tests_garbage;
#[cfg(test)]
mod tests_grids;
#[cfg(test)]
mod tests_save;

#[cfg(test)]
mod garbage_scaling_tests {
    use super::*;

    /// Returns the garbage scaling factor from a static value rather than a constant. It defaults to 0.125 and is replaced by the tuning exemplar's value when simulator tunables are read.
    #[test]
    fn garbage_scaling_factor_is_the_tunable_static() {
        let sim = PollutionSimulator::new();
        let saved = statics().garbage_scaling_factor;
        statics().garbage_scaling_factor = f32::from_bits(0x3e00_0000);
        let got = PollutionSimulatorInterface::get_garbage_scaling_factor(&*sim);
        statics().garbage_scaling_factor = 0.75;
        let got2 = PollutionSimulatorInterface::get_garbage_scaling_factor(&*sim);
        statics().garbage_scaling_factor = saved;
        assert_eq!(got, 0.125);
        assert_eq!(got2, 0.75);
    }
}
