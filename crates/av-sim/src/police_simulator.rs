//! Police simulator. It implements the base protection simulator's pure slots through [`ProtectionSimulatorHost`] and registers itself in `base.host` in the constructor, as the fire protection simulator does.
//! As in the base, pointers held with `AddRef` (the crime simulator, budgets, list occupants) are `Rc`. Pushing one into a list is the `AddRef`, and removing it is the release.
//! The helicopter dispatch source is created here. `Init` takes a reference to it, and `Shutdown`, `Read` and the destructor release it; that release is what shuts it down.
//! Calls to this type's own methods are direct calls, since nothing derives from it.

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::geometry_utilities::GeometryUtilities;
use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{LoadError, read_i32_checked, read_occupant_list, write_occupant_list};
use ::av_lib::property::PropertyHelp;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Ext, MessageTarget2Interface, TargetRef};

use crate::protection_simulator::{ProtectionEffect, ProtectionSimulator, ProtectionSimulatorHost};

/// Answers the `MessageTarget2Interface` query by returning the interface at offset `0x8` of the object.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Budget purpose ID for police stations, set after protection initialisation: `0x0a567baa`.
pub const K_BUDGET_PURPOSE: u32 = 0x0a56_7baa;
/// Budget purpose ID for jails, a fixed value: `0xea56768a`.
pub const K_JAIL_BUDGET_PURPOSE: u32 = 0xea56_768a;
/// `CreateDepartmentBudget` e `SetDepartmentName` do Init: delegacias e cadeias.
pub const K_DEPARTMENT_ID: u32 = 0xa296_3983;
pub const K_JAIL_DEPARTMENT_ID: u32 = 0xa296_3984;
pub const K_DEPARTMENT_ARG: u32 = 0x4a35_7b40;
pub const K_DEPARTMENT_NAME: (u32, u32) = (0x6a3f_f01c, 0xaa49_3855);
pub const K_JAIL_DEPARTMENT_NAME: (u32, u32) = (0x6a3f_f01c, 0x4a4f_c955);
/// `SetInstanceID` of the grids in Init: adjusted and not adjusted.
pub const K_GRID_INSTANCE_ADJUSTED: u32 = 0x49d5_bbb9;
pub const K_GRID_INSTANCE_UNADJUSTED: u32 = 0x49d5_bbce;

/// Crime notification: the lot arrives through `GetUnknown`. The notification is registered during init and handled in the message handler.
pub const MSG_CRIME: u32 = <msg::CrimeEvent as MessageId>::ID;
/// Department funding changed (`DoMessage`: `GetData2` against the id of the jails' budget).
pub const MSG_DEPARTMENT_FUNDING: u32 = <msg::FundingPercentageChanged as MessageId>::ID;
/// `DoMessage`: tipo, `GetData1` e `GetData2` que recarregam os ajustes.
pub const MSG_TUNING_CHANGED: (u32, u32, u32) = (0xc53d_10aa, 0xe7e2_c2db, 0x28df_cf89);
/// Mensagens postadas: fim do ciclo, início e fim da greve, início e fim da fuga da cadeia.
pub const MSG_END_OF_CYCLE: u32 = <msg::PoliceEndOfCycle as MessageId>::ID;
pub const MSG_BEGIN_STRIKE: u32 = <msg::PoliceBeginStrike as MessageId>::ID;
pub const MSG_END_STRIKE: u32 = <msg::PoliceEndStrike as MessageId>::ID;
pub const MSG_BEGIN_JAILBREAK: u32 = <msg::BeginJailbreak as MessageId>::ID;
pub const MSG_END_JAILBREAK: u32 = <msg::EndJailbreak as MessageId>::ID;
/// `RecordHistoryData` of `ProtectionEndOfCycle`: covered fraction * 100 and average coverage.
pub const HISTORY_COVERAGE: [u32; 2] = [0x4a11_d354, 0x4a11_d355];
/// Last month's crimes (`last_month_crimes`) and arrests (`last_month_arrests`), recorded by the monthly
/// crime stats.
pub const HISTORY_CRIME: [u32; 2] = [0x0a5c_c155, 0x0a5c_c156];

/// Day the police station's strike started (0 = no strike).
pub const PROP_STRIKE_START_DAY: u32 = 0xeaa6_9f83;
/// vector<uint32> of the police station: [0] and [1] last month's crimes and arrests, [2] and [3] this month's.
pub const PROP_STATION_CRIME_STATS: u32 = 0x8a70_a0b9;
/// Capacidade da cadeia e presos nela (`RecalculateCriminalStatistics`).
pub const PROP_JAIL_CAPACITY: u32 = 0x48d7_1ee0;
pub const PROP_JAIL_POPULATION: u32 = 0x48d7_1ee1;
/// Read (and discarded) by `DoMonthlySimulation`.
pub const PROP_JAIL_48D71EE4: u32 = 0x48d7_1ee4;

/// Tuning values are read from the exemplar with key `0xe7e2c2db6534284a` and instance `0x28dfcf89`. The resource lookup uses the IID `0xa52160f5`.
pub const K_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0x28df_cf89 };
const IID_ISC_RES_EXEMPLAR_QI: u32 = 0xa521_60f5;
/// Propriedades do exemplar, na ordem do `ReadSimulatorTunableValues`.
pub const PROP_F180: u32 = 0x68dd_ae92;
pub const PROP_EFFICIENCY_CURVE: u32 = 0x68dd_ae93;
pub const PROP_JAIL_EFFICIENCY_CURVE: u32 = 0x68dd_aea0;
pub const PROP_MAX_FUNDING: u32 = 0x68dd_ae95;
pub const PROP_REHABILITATION_RATE: u32 = 0x68dd_ae97;
pub const PROP_STRIKE_EFFICIENCY: u32 = 0x68dd_ae9a;
pub const PROP_MAX_STRIKE_DAYS: u32 = 0x68dd_ae9b;
pub const PROP_STRIKE_END_FUNDING: u32 = 0x68dd_ae9c;
pub const PROP_ARREST_THRESHOLD: u32 = 0x68dd_ae9f;
pub const PROP_STRIKE_CURVE: u32 = 0x68dd_ae9e;
pub const PROP_JAILBREAK_CURVE: u32 = 0xea61_4f63;
pub const PROP_JAILBREAK_ESCAPE_RANGE: u32 = 0xea61_4f64;
pub const PROP_JAILBREAK_END: u32 = 0xea61_4f65;

/// Occupant group name for striking police.
pub const K_STRIKER_GROUP: &str = "striking_police";
/// Occupant group name for jailbreaks.
pub const K_JAILBREAK_GROUP: &str = "jailbreak";

/// Adding `12582912.0` to a float rounds it to an integer, leaving the integer in the low bits of the float's mantissa.
const K_ROUND_MAGIC: f32 = 12_582_912.0;
const K_ROUND_MAGIC_BITS: i32 = 0x4b40_0000;
/// Float constants: 1.0, 100.0 and 0.01.
const K_ONE: f32 = 1.0;
const K_HUNDRED: f32 = 100.0;
const K_CENTI: f32 = 0.01;

/// Class ID returned by the class-identity query.
pub const K_GZCLSID: u32 = 0x6990_c04f;
/// Reads the station effect: two integer fields and a radius (float).
/// The radius also tells whether the occupant is a police station, via a property check.
pub const PROP_STATION_EFFECT: [u32; 3] = [0x48d7_1ed0, 0x48d7_1ed1, 0x48d7_1ed2];
/// Reads the dispatch effect: two fields and the radius.
pub const PROP_DISPATCH_EFFECT: [u32; 3] = [0x48d7_1ed9, 0x48d7_1eda, 0x48d7_1edb];
/// Dispatches at a station: the count, the base number and the mask.
pub const PROP_DISPATCH_COUNT: u32 = 0x48d7_1ed5;
pub const PROP_DISPATCH_BASE: u32 = 0x48d7_1ed7;
pub const PROP_DISPATCH_MASK: u32 = 0x48d7_1ed8;
/// Occupant type accepted by the inserted and removed handlers.
pub const K_BUILDING_OCCUPANT_TYPE: u32 = 0x2781_28a0;
/// Message sent when a police station is added, removed or changed.
pub const MSG_POLICE_STATIONS_CHANGED: u32 = <msg::PoliceStationsChanged as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::CrimeEvent];
/// Dispatch automaton type when a disaster is in effect. The type without a disaster is also read here, along with the first field of the third output.
pub const K_DISPATCH_AUTOMATON_DISASTER: u32 = 0x4207;
pub const K_DISPATCH_AUTOMATON_NORMAL: u32 = 0x4228;
pub const K_DISPATCH_AUTOMATON_KIND: u32 = 0x1_1882;

/// Crime type used when updating police station crime statistics.
pub const K_CRIME_UNSOLVED: i32 = 0;
pub const K_CRIME_ARRESTED: i32 = 1;
pub const K_CRIME_MONTH_END: i32 = 2;

thread_local! {
    /// Flag recording whether static initialisation has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

// Reads a u32 property through the shared property helper, using the same shortcut as the fire protection simulator.
use av_iface::get_property_value as prop_u32;

// Reads an i32 property through the shared property helper.
use av_iface::get_property_value as prop_i32;

// Reads an f32 property through the shared property helper.
use av_iface::get_property_value as prop_f32;

// Reads a percentage property via the av_lib property helper.
fn prop_percentage(h: &dyn PropertyHolderInterface, id: u32) -> Option<Percentage> {
    let mut out = Percentage::default();
    ::av_lib::property::PropertyHelp::get_property_value_percentage(h, id, &mut out).then_some(out)
}

// Reads a list of u32 values into the output vector; the vector ends up with the stored count's length. Returns false when the property is absent. This is the same local helper used in budget_simulator.rs and av-lib/occupant.rs.
fn prop_u32_vec(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let mut values = var.uint32_values();
    // A count with no stored values reads as zeros; a hostile count cannot force a huge allocation.
    let n = (var.get_count() as usize).min(values.len().max(64));
    values.resize(n, 0);
    *out = values;
    true
}

use framework::x86::cvttss2si as cvtt32;

use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

// Evaluates the response curve at the given input. The av_iface curve lacks this method, so it delegates to the av_lib port using the points stored when the curve data was set. The same approach is used in land_value_simulator.rs, and a test checks it against reference values.
fn response_curve_output(curve: &ResponseCurve, input: f32) -> f32 {
    use ::av_lib::response_curve as rc;
    let pts: Vec<rc::CurveControlPoint> = curve.data.iter().map(|d| rc::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut c = rc::ResponseCurve::new();
    c.set_data(&pts);
    c.get_output_value(input)
}

// The helicopter dispatch source (police_helicopter_dispatch_source.rs): its constructor, Init and Shutdown
// are called directly, not through an interface.

/// Creates a new helicopter dispatch source.
fn helicopter_new() -> Rc<dyn DispatchSource> {
    crate::police_helicopter_dispatch_source::PoliceHelicopterDispatchSource::new()
}

/// The helicopter source as the concrete class (called directly): Read creates it through the
/// component factory,
/// but the class is always the helicopter dispatch source (its class ID face).
fn helicopter_of(
    src: &Rc<dyn DispatchSource>,
) -> Rc<crate::police_helicopter_dispatch_source::PoliceHelicopterDispatchSource> {
    crate::police_helicopter_dispatch_source::PoliceHelicopterDispatchSource::concrete_of(src)
        .expect("+0x180 is not a cSC4PoliceHelicopterDispatchSource (the original calls it directly)")
}

/// Initialises the helicopter dispatch source via a direct call.
fn helicopter_init(src: &Rc<dyn DispatchSource>) -> bool {
    helicopter_of(src).init()
}

/// Shuts down the helicopter dispatch source via a direct call.
fn helicopter_shutdown(src: &Rc<dyn DispatchSource>) -> bool {
    helicopter_of(src).shutdown()
}

/// Gets the occupant's property-holder view. No null check is performed.
fn holder_of(occ: &Rc<dyn OccupantInterface>) -> Rc<dyn PropertyHolderInterface> {
    occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)")
}

fn same_occ(a: Option<&Rc<dyn OccupantInterface>>, b: &Rc<dyn OccupantInterface>) -> bool {
    a.is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)))
}

/// The `LotInterface` of the crime message's `GetUnknown`, through the interface lookup.
fn msg_lot(msg: &MessageRef) -> Option<Rc<dyn LotInterface>> {
    assert!(msg.get_unknown().is_some(), "GetIGZUnknown null (the original crashes in InterfaceLookup)");
    framework::message2::take_unknown::<dyn LotInterface>(&**msg)
}

/// `movd(x + 12582912.0f) - 0x4b400000`: the rounding by the magic sum, in 32 bits.
fn magic_round(x: f32) -> i32 {
    ((x + K_ROUND_MAGIC).to_bits().cast_signed()).wrapping_sub(K_ROUND_MAGIC_BITS)
}

/// Computes the criminals remaining after release: `n = round(v * f)`. Returns `None` when `n` is zero, meaning no update. Otherwise returns `max(0, criminals - n)`, computed in 32-bit arithmetic and clamped at zero. Used by monthly rehabilitation and when a jailbreak begins.
pub fn criminals_after_release(criminals: i32, v: i32, f: f32) -> Option<i32> {
    let bits = ((v.to_f32_lossy()) * f + K_ROUND_MAGIC).to_bits().cast_signed();
    if bits == K_ROUND_MAGIC_BITS {
        return None;
    }
    let r = K_ROUND_MAGIC_BITS.wrapping_sub(bits).wrapping_add(criminals);
    Some(if r < 0 { 0 } else { r })
}

/// Jail population: `c = round(cap * efficiency)`, then `round(c * ratio)`. The conversions from the u32 values go through 64-bit integers.
pub fn jail_population_of(cap: u32, efficiency: f32, ratio: f32) -> u32 {
    let c = magic_round(cap.to_f32_lossy() * efficiency).cast_unsigned();
    magic_round(c.to_f32_lossy() * ratio).cast_unsigned()
}

/// The occupancy of the jails in `RecalculateCriminalStatistics`: 0 without capacity; 1.0f if there are more
/// prisoners than places; otherwise `(float)prisoners / (float)places`.
pub fn jail_ratio(criminals: i32, capacity: i32) -> f32 {
    if capacity <= 0 {
        return 0.0;
    }
    if criminals > capacity { K_ONE } else { criminals.to_f32_lossy() / capacity.to_f32_lossy() }
}

/// Combines a running chance with a new chance: `acc = acc + p - p * acc`, the probability that either event occurs.
pub fn accumulate_chance(acc: f32, p: f32) -> f32 {
    (acc + p) - p * acc
}

/// Finds the index of the nearest police station: the first one with the smallest distance, scanning from the largest float value with a strict comparison. Returns `None` when the list is empty or every distance is NaN or the largest float value.
pub fn nearest_index(dists: &[f32]) -> Option<usize> {
    let mut best = None;
    let mut min = f32::MAX;
    for (i, &d) in dists.iter().enumerate() {
        if min > d {
            best = Some(i);
        }
        if d < min {
            min = d;
        }
    }
    best
}

/// Two history values for the end-of-cycle record, in `HISTORY_COVERAGE` order: `fraction * 100` and `average`, each truncated to a 32-bit integer. Out-of-range and NaN inputs yield `i32::MIN`.
pub fn end_of_cycle_history(fraction: f32, average: f32) -> [i32; 2] {
    let cvtt = |f: f32| {
        if f.is_nan() || f >= 2_147_483_648.0 || f < -2_147_483_648.0 { i32::MIN } else { f.trunc_sat::<i32>() }
    };
    [cvtt(fraction * K_HUNDRED), cvtt(average)]
}

/// Plain-data core of [`PoliceSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct PoliceState {
    /// Set once Init has run.
    pub initialized: bool,
    /// Read sets it to 1 (nobody reads it here).
    pub loaded: bool,
    /// The sum of the jails' spaces.
    pub jail_capacity: i32,
    /// The sum of the jails' prisoners.
    pub jail_population: i32,
    /// Arrested criminals.
    pub criminal_count: i32,
    /// Prisoners of last month.
    pub last_month_arrests: i32,
    /// Crimes of last month.
    pub last_month_crimes: i32,
    /// Prisoners of this month.
    pub arrests: i32,
    /// Crimes of this month.
    pub crimes: i32,
    /// Crimes without arrest (only added to).
    pub unsolved_crimes: i32,
    /// A `Percentage` taken from the exemplar 0x68ddae92 (default 1.1); the following value
    /// stays 0.
    pub max_unjailed_ratio: Percentage,
    /// Funding to efficiency curve of the police stations.
    pub efficiency_curve: ResponseCurve,
    /// Funding to efficiency curve of the jails.
    pub jail_efficiency_curve: ResponseCurve,
    /// Maximum funding of the two departments.
    pub max_funding: Percentage,
    /// Fraction of the prisoners rehabilitated per month.
    pub rehabilitation_rate: Percentage,
    /// Multiplier of the efficiency on strike.
    pub strike_efficiency: Percentage,
    /// Maximum duration of the strike, in days.
    pub max_strike_days: i32,
    /// Local funding from which the strike ends.
    pub strike_end_funding: Percentage,
    /// Funding to strike chance curve (0..100).
    pub strike_curve: ResponseCurve,
    /// Grid coverage above which a crime results in an arrest.
    pub arrest_threshold: i32,
    /// Occupancy to escape chance curve (0..100).
    pub jailbreak_curve: ResponseCurve,
    /// Range of the fraction of prisoners who escape.
    pub escape_min: f32,
    pub escape_max: f32,
    /// Occupancy below which the escape ends.
    pub jailbreak_end: Percentage,
}

impl PoliceState {
    /// The state a freshly constructed simulator starts with: scalars zeroed and the four response curves empty.
    pub fn new() -> Self {
        Self {
            initialized: false,
            loaded: false,
            jail_capacity: 0,
            jail_population: 0,
            criminal_count: 0,
            last_month_arrests: 0,
            last_month_crimes: 0,
            arrests: 0,
            crimes: 0,
            unsolved_crimes: 0,
            max_unjailed_ratio: Percentage(0.0),
            efficiency_curve: ResponseCurve::new(),
            jail_efficiency_curve: ResponseCurve::new(),
            max_funding: Percentage(0.0),
            rehabilitation_rate: Percentage(0.0),
            strike_efficiency: Percentage(0.0),
            max_strike_days: 0,
            strike_end_funding: Percentage(0.0),
            strike_curve: ResponseCurve::new(),
            arrest_threshold: 0,
            jailbreak_curve: ResponseCurve::new(),
            escape_min: 0.0,
            escape_max: 0.0,
            jailbreak_end: Percentage(0.0),
        }
    }
}

/// PoliceSimulator.
pub struct PoliceSimulator {
    /// Self handle: `protection_end_of_cycle`, `post_stations_changed`, `as_message_target`, `as_dispatch_source` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// The protection simulator.
    pub base: ProtectionSimulator,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The police helicopter dispatch source (read as `DispatchSource` in Read).
    pub helicopter_source: RefCell<Option<Rc<dyn DispatchSource>>>,
    /// The crime simulator.
    pub crime_sim: RefCell<Option<Rc<dyn CrimeSimulatorInterface>>>,
    /// The jails' budget.
    pub jail_budget: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// A list of the jails (its size is kept separately).
    pub jails: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    /// A second list of occupants (its size is kept separately; what fills it is in R5-O1-07b).
    pub list_168: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    /// A list of the jails in escape (its size is kept separately).
    pub jailbreaks: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<PoliceState>,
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

impl PoliceSimulator {
    state_accessors! {
        initialized, set_initialized: bool;
        loaded, set_loaded: bool;
        jail_capacity, set_jail_capacity: i32;
        jail_population, set_jail_population: i32;
        criminal_count, set_criminal_count: i32;
        last_month_arrests, set_last_month_arrests: i32;
        last_month_crimes, set_last_month_crimes: i32;
        arrests, set_arrests: i32;
        crimes, set_crimes: i32;
        unsolved_crimes, set_unsolved_crimes: i32;
        max_unjailed_ratio, set_max_unjailed_ratio: Percentage;
        max_funding, set_max_funding: Percentage;
        rehabilitation_rate, set_rehabilitation_rate: Percentage;
        strike_efficiency, set_strike_efficiency: Percentage;
        max_strike_days, set_max_strike_days: i32;
        strike_end_funding, set_strike_end_funding: Percentage;
        arrest_threshold, set_arrest_threshold: i32;
        escape_min, set_escape_min: f32;
        escape_max, set_escape_max: f32;
        jailbreak_end, set_jailbreak_end: Percentage;
    }
}

impl PoliceSimulator {
    /// Constructs a simulator with its fields cleared. Scalar fields and several reserved blocks are zeroed, pointer fields are null, the lists are empty, and the four response curves start empty.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me: &Weak<Self>| {
            let base = ProtectionSimulator::new();
            Self {
                me: me.clone(),
                base,
                ref_count: framework::refcount::RefCount::new(0),
                helicopter_source: RefCell::new(None),
                crime_sim: RefCell::new(None),
                jail_budget: RefCell::new(None),
                jails: RefCell::new(Vec::new()),
                list_168: RefCell::new(Vec::new()),
                jailbreaks: RefCell::new(Vec::new()),
                st: RefCell::new(PoliceState::new()),
            }
        });
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn av_iface::DispatchSource>));
        rc
    }

    fn budget_sim(&self) -> Rc<dyn BudgetSimulatorInterface> {
        self.base.budget_sim.borrow().clone().expect("+0x98 null (the original crashes)")
    }

    fn purpose(&self) -> u32 {
        self.base.budget_purpose()
    }

    /// `f88->GetSimulator()->GetSimDate()->DayNumber()`, without null checks.
    fn today(&self) -> u32 {
        let city = self.base.city.borrow().clone().expect("+0x88 null (the original crashes)");
        let sim = city.get_simulator().expect("GetSimulator null (the original crashes)");
        sim.get_sim_date().expect("GetSimDate null (the original crashes)").day_number()
    }

    /// `GetBudgetItemForPurpose` of the occupant for its purpose; the caller zeroes the item.
    fn budget_item(&self, occ: &Rc<dyn OccupantInterface>, item: &mut BudgetSimulator_BudgetItem) -> bool {
        let bs = self.budget_sim();
        let h = occ.as_property_holder();
        bs.get_budget_item_for_purpose(h.as_ref(), self.purpose(), item)
    }

    /// Posts the message to the message service without a null check.
    /// If the service has not been set, this panics.
    fn post<M: MessageId<Data = M>>(&self, msg: &M) {
        let ms2 = self.base.ms2.borrow().clone().expect("+0x90 null (the original crashes)");
        ms2.post(msg, false);
    }

    /// Static shutdown: clears the static-initialised flag.
    pub fn static_shutdown(_data: *mut c_void) -> bool {
        STATIC_INITIALIZED.with(|s| s.set(false));
        true
    }

    /// Initialises the simulator.
    pub fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.set_initialized(true);
        if !STATIC_INITIALIZED.with(|s| s.replace(true)) {
            let app = ctx().sc4();
            app.register_shutdown_callback_function(Some(PoliceSimulator::static_shutdown), std::ptr::null_mut());
        }
        self.read_simulator_tunable_values();
        self.base.protection_init(self);
        self.base.put_budget_purpose(K_BUDGET_PURPOSE);
        if self.base.dept_budget.borrow().is_none() {
            let db = self
                .budget_sim()
                .create_department_budget(K_DEPARTMENT_ID, K_DEPARTMENT_ARG)
                .expect("CreateDepartmentBudget null (the original falls into AddRef)");
            *self.base.dept_budget.borrow_mut() = Some(db.clone());
            db.set_department_name(K_DEPARTMENT_NAME.0, K_DEPARTMENT_NAME.1);
            db.set_max_allowed_funding_percentage(&self.max_funding());
            let li = db.create_line_item(1, true).expect("CreateLineItem null (the original crashes)");
            li.set_display_flag(1, false);
        }
        if self.jail_budget.borrow().is_none() {
            let db = self
                .budget_sim()
                .create_department_budget(K_JAIL_DEPARTMENT_ID, K_DEPARTMENT_ARG)
                .expect("CreateDepartmentBudget null (the original falls into AddRef)");
            *self.jail_budget.borrow_mut() = Some(db.clone());
            db.set_department_name(K_JAIL_DEPARTMENT_NAME.0, K_JAIL_DEPARTMENT_NAME.1);
            db.set_max_allowed_funding_percentage(&self.max_funding());
            let li = db.create_line_item(1, true).expect("CreateLineItem null (the original crashes)");
            li.set_display_flag(1, false);
        }
        if self.crime_sim.borrow().is_none() {
            let c = ctx().try_crime_sim();
            assert!(c.is_some(), "spCrimeSim null (the original falls into AddRef)");
            *self.crime_sim.borrow_mut() = c;
        }
        let ms2 = self.base.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            SUBSCRIPTIONS.add(&*ms2, &self.as_message_target());
        }
        let g = self.base.adjusted_grid.borrow().clone();
        if let Some(g) = g {
            g.set_instance_id(K_GRID_INSTANCE_ADJUSTED);
        }
        let g = self.base.unadjusted_grid.borrow().clone();
        if let Some(g) = g {
            g.set_instance_id(K_GRID_INSTANCE_UNADJUSTED);
        }
        let cur = self.helicopter_source.borrow().clone();
        let src = if let Some(s) = cur {
            s
        } else {
            let p = helicopter_new();
            framework::refcount::add_ref(&*p); // Takes an extra reference on the object as part of initialisation.
            *self.helicopter_source.borrow_mut() = Some(p.clone());
            p
        };
        helicopter_init(&src);
        true
    }

    /// Shuts down the simulator. It shuts down and releases the helicopter dispatcher, releases the crime notification and the base, and returns the three lists to the city's occupant manager, the global city and the crime simulator. It also releases the two budgets.
    pub fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        let cur = self.helicopter_source.borrow().clone();
        if let Some(src) = cur {
            helicopter_shutdown(&src);
            let old = self.helicopter_source.borrow_mut().take();
            if let Some(old) = old {
                framework::refcount::release(&*old); // Releases the reference held by shutdown.
            }
        }
        let ms2 = self.base.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            SUBSCRIPTIONS.remove(&*ms2, &self.as_message_target());
        }
        self.base.protection_shutdown(self);
        let city = ctx().city();
        let om = city.get_occupant_manager().expect("GetOccupantManager null (the original crashes)");
        for list in [&self.jails, &self.list_168, &self.jailbreaks] {
            let mut l: Vec<Rc<dyn OccupantInterface>> = list.borrow_mut().drain(..).flatten().collect();
            om.release_occupant_list(&mut l);
        }
        self.crime_sim.borrow_mut().take();
        self.base.dept_budget.borrow_mut().take();
        self.jail_budget.borrow_mut().take();
        true
    }

    /// Loads the simulator's tunable values: tract 2 and a 40-day cycle, a base of 1.1, efficiency curves for police stations and jails ((0,0) (100,100) (120,110)), maximum funding 1.2, rehabilitation 0.01, efficiency on strike 0.5, 10 days, end of strike 0.9, arrest threshold 16, a strike and escape curve ((0,20) (100,100)), and escape of 1% to 5% of prisoners, ending at 50%.
    /// Then applies the exemplar of `K_TUNING_KEY` when the resource manager has it.
    /// The return value is unused by callers.
    pub fn read_simulator_tunable_values(&self) {
        self.base.put_tract_size(2);
        self.base.put_cycle_days(40);
        self.set_max_unjailed_ratio(Percentage(f32::from_bits(0x3f8c_cccd)));
        let pts = [
            GridPoint { x: 0.0, y: 0.0 },
            GridPoint { x: f32::from_bits(0x42c8_0000), y: f32::from_bits(0x42c8_0000) },
            GridPoint { x: f32::from_bits(0x42f0_0000), y: f32::from_bits(0x42dc_0000) },
        ];
        self.st.borrow_mut().efficiency_curve.set_response_curve_data(&pts);
        self.st.borrow_mut().jail_efficiency_curve.set_response_curve_data(&pts);
        self.set_max_funding(Percentage(f32::from_bits(0x3f99_999a)));
        self.set_rehabilitation_rate(Percentage(f32::from_bits(0x3c23_d70a)));
        self.set_strike_efficiency(Percentage(f32::from_bits(0x3f00_0000)));
        self.set_max_strike_days(10);
        self.set_strike_end_funding(Percentage(f32::from_bits(0x3f66_6666)));
        self.set_arrest_threshold(16);
        let pts = [
            GridPoint { x: 0.0, y: f32::from_bits(0x41a0_0000) },
            GridPoint { x: f32::from_bits(0x42c8_0000), y: f32::from_bits(0x42c8_0000) },
        ];
        self.st.borrow_mut().strike_curve.set_response_curve_data(&pts);
        self.st.borrow_mut().jailbreak_curve.set_response_curve_data(&pts);
        self.set_escape_min(f32::from_bits(0x3f80_0000));
        self.set_escape_max(f32::from_bits(0x40a0_0000));
        self.set_jailbreak_end(Percentage(f32::from_bits(0x3f00_0000)));
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(any) = rm.get_resource(&K_TUNING_KEY, IID_ISC_RES_EXEMPLAR_QI) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let pct = |get: fn(&Self) -> Percentage, set: fn(&Self, Percentage), id: u32| {
            let mut p = get(self);
            if let Some(v) = prop_percentage(&*h, id) {
                p = v;
            }
            set(self, p);
        };
        pct(Self::max_unjailed_ratio, Self::set_max_unjailed_ratio, PROP_F180);
        self.st.borrow_mut().efficiency_curve.set_response_curve_data_from_key(&K_TUNING_KEY, PROP_EFFICIENCY_CURVE);
        self.st
            .borrow_mut()
            .jail_efficiency_curve
            .set_response_curve_data_from_key(&K_TUNING_KEY, PROP_JAIL_EFFICIENCY_CURVE);
        pct(Self::max_funding, Self::set_max_funding, PROP_MAX_FUNDING);
        pct(Self::rehabilitation_rate, Self::set_rehabilitation_rate, PROP_REHABILITATION_RATE);
        pct(Self::strike_efficiency, Self::set_strike_efficiency, PROP_STRIKE_EFFICIENCY);
        let mut i = self.max_strike_days();
        prop_i32(&*h, PROP_MAX_STRIKE_DAYS, &mut i);
        self.set_max_strike_days(i);
        pct(Self::strike_end_funding, Self::set_strike_end_funding, PROP_STRIKE_END_FUNDING);
        let mut i = self.arrest_threshold();
        prop_i32(&*h, PROP_ARREST_THRESHOLD, &mut i);
        self.set_arrest_threshold(i);
        self.st.borrow_mut().strike_curve.set_response_curve_data_from_key(&K_TUNING_KEY, PROP_STRIKE_CURVE);
        self.st.borrow_mut().jailbreak_curve.set_response_curve_data_from_key(&K_TUNING_KEY, PROP_JAILBREAK_CURVE);
        if let Some(p) = h.get_property(PROP_JAILBREAK_ESCAPE_RANGE) {
            let v = p.get_property_value();
            if v.get_count() >= 2 {
                let data = v.float32_values();
                let a = data.first().copied().unwrap_or_default();
                let b = data.get(1).copied().unwrap_or_default();
                self.set_escape_min(a * K_CENTI);
                self.set_escape_max(K_CENTI * b);
            }
        }
        pct(Self::jailbreak_end, Self::set_jailbreak_end, PROP_JAILBREAK_END);
    }

    /// Writes the state: version 8 as a Uint16, the base data, then (if it was written) the jails' budget, the two occupant lists, the eight counters, and the helicopter dispatcher (null if there is none).
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(8);
        if self.base.write(s) {
            let db = self.jail_budget.borrow().clone();
            write_serializable_rc(s, db.as_ref());
            write_occupant_list(s, &self.list_168.borrow());
            write_occupant_list(s, &self.jails.borrow());
            s.set_sint32(self.jail_capacity());
            s.set_sint32(self.jail_population());
            s.set_sint32(self.criminal_count());
            s.set_sint32(self.last_month_arrests());
            s.set_sint32(self.arrests());
            s.set_sint32(self.unsolved_crimes());
            s.set_sint32(self.last_month_crimes());
            s.set_sint32(self.crimes());
            let src = self.helicopter_source.borrow().clone();
            write_serializable_rc(s, src.as_ref());
        }
        !s.get_error()
    }

    /// Reads state written by [`write`]. Versions above 8 are refused.
    /// The base and, if present, the same fields that write emits are read.
    /// The helicopter dispatcher is read only from version 8 on; an older dispatcher is released first (interface ID 0xc9c00435).
    /// The completion flag is set even if the base read failed. A failed base read or a failed occupant list makes the result false.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut version = 0u16;
        if !s.get_uint16(&mut version) {
            self.set_loaded(true);
            return Err(LoadError::StreamError);
        }
        if version > 8 {
            return Err(LoadError::UnsupportedVersion { expected: 8, got: u32::from(version) });
        }
        let result = self.read_body(s, version);
        self.set_loaded(true);
        result
    }

    /// Everything after the version: the base, the jails' budget, the two occupant lists, the eight counters and (from version 8) the helicopter dispatcher.
    fn read_body(&self, s: &dyn IStream, version: u16) -> Result<(), LoadError> {
        if !self.base.read(s) {
            return Err(LoadError::StreamError);
        }
        *self.jail_budget.borrow_mut() = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        if !(read_occupant_list(s, &mut self.list_168.borrow_mut())
            && read_occupant_list(s, &mut self.jails.borrow_mut()))
        {
            return Err(LoadError::StreamError);
        }
        self.set_jail_capacity(read_i32_checked(s)?);
        self.set_jail_population(read_i32_checked(s)?);
        self.set_criminal_count(read_i32_checked(s)?);
        self.set_last_month_arrests(read_i32_checked(s)?);
        self.set_arrests(read_i32_checked(s)?);
        self.set_unsolved_crimes(read_i32_checked(s)?);
        self.set_last_month_crimes(read_i32_checked(s)?);
        self.set_crimes(read_i32_checked(s)?);
        if version >= 8 {
            let old = self.helicopter_source.borrow_mut().take();
            if let Some(old) = old {
                framework::refcount::release(&*old);
            }
            let out: Option<Rc<dyn DispatchSource>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            *self.helicopter_source.borrow_mut() = out;
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Returns the police station nearest to the cell (x, z).
    /// The cell's center is taken from the global city via `CellCenterToPosition`, and the nearest station is chosen by 2D distance on the position's x and z, using [`nearest_index`].
    pub fn get_nearest_station(&self, x: i32, z: i32) -> Option<Rc<dyn OccupantInterface>> {
        let city = ctx().city();
        let (mut cx, mut cz) = (0f32, 0f32);
        city.cell_center_to_position(x, z, &mut cx, &mut cz);
        let cell = [cx, cz];
        let stations = self.base.stations.borrow().clone();
        let mut dists = Vec::with_capacity(stations.len());
        for occ in &stations {
            let occ = occ.as_ref().expect("police station null in the list (the original crashes)");
            let mut pos = [0f32; 3];
            occ.get_position(&mut pos);
            dists.push(GeometryUtilities::length_of_line_2d(&[pos[0], pos[2]], &cell));
        }
        nearest_index(&dists).and_then(|i| stations[i].clone())
    }

    /// Updates a police station's crime statistics. Reads the vector of property 0x8a70a0b9 (four zeros if missing).
    /// Kind 2 turns the month; 0 counts a crime; 1 counts a crime and an arrest.
    /// The receiver is not used.
    pub fn update_police_station_crime_stats(occ: &Rc<dyn OccupantInterface>, kind: i32) {
        let _ = occ.as_property_holder();
        let mut v: Vec<u32> = Vec::new();
        // Missing or short vectors read as zeros.
        let _ = prop_u32_vec(&*holder_of(occ), PROP_STATION_CRIME_STATS, &mut v);
        if v.len() < 4 {
            v.resize(4, 0);
        }
        match kind {
            K_CRIME_MONTH_END => {
                v[1] = v[3];
                v[0] = v[2];
                v[2] = 0;
                v[3] = 0;
            }
            K_CRIME_UNSOLVED => v[2] = v[2].wrapping_add(1),
            K_CRIME_ARRESTED => {
                v[3] = v[3].wrapping_add(1);
                v[2] = v[2].wrapping_add(1);
            }
            _ => {}
        }
        PropertyHelp::set_property_value_uint32_array(&*holder_of(occ), PROP_STATION_CRIME_STATS, &v);
    }

    /// Calculates a jail's efficiency from its funding (purpose 0xea56768a; 100 without an item or a department), passed through the curve and multiplied by 0.01.
    pub fn calculate_jail_efficiency(&self, h: &Rc<dyn PropertyHolderInterface>) -> f32 {
        let bs = self.budget_sim();
        let mut item = BudgetSimulator_BudgetItem::default();
        let x = if bs.get_budget_item_for_purpose(Some(h), K_JAIL_BUDGET_PURPOSE, &mut item) {
            match bs.get_department_budget(item.department_id) {
                None => K_HUNDRED,
                Some(db) => {
                    let f = if db.is_locally_funded_object_in_department(Some(h), K_JAIL_BUDGET_PURPOSE) {
                        item.local_funding
                    } else {
                        db.get_funding_percentage().0
                    };
                    f * K_HUNDRED
                }
            }
        } else {
            K_HUNDRED
        };
        response_curve_output(&self.st.borrow().jail_efficiency_curve, x) * K_CENTI
    }

    /// Recalculates criminal statistics. The total jail places is the sum of each jail's capacity (`GetJailCapacity`).
    /// The occupancy ratio is [`jail_ratio`].
    /// In each jail, capacity (property 0x48d71ee0) scaled by efficiency and occupancy gives the prisoners (property 0x48d71ee1), and these are summed into the prisoner total.
    /// No return value is used.
    pub fn recalculate_criminal_statistics(&self) {
        self.set_jail_capacity(0);
        self.set_jail_population(0);
        let jails = self.jails.borrow().clone();
        let mut ratio = 0.0f32;
        if !jails.is_empty() {
            let mut sum = 0i32;
            for j in &jails {
                let cap = self.get_jail_capacity_for_occupant(j.as_ref());
                sum = cap.wrapping_add(self.jail_capacity());
                self.set_jail_capacity(sum);
            }
            ratio = jail_ratio(self.criminal_count(), sum);
        }
        for j in &jails {
            let occ = j.as_ref().expect("cadeia null in the list (the original crashes)");
            let h = holder_of(occ);
            let mut cap = 0u32;
            prop_u32(&*h, PROP_JAIL_CAPACITY, &mut cap);
            let eff = self.calculate_jail_efficiency(&h);
            let pop = jail_population_of(cap, eff, ratio);
            PropertyHelp::set_property_value_uint32(&*h, PROP_JAIL_POPULATION, pop);
            self.set_jail_population(self.jail_population().wrapping_add(pop.cast_signed()));
        }
    }

    /// Handles a message: runs the base handler (its return is ignored), then the crime in a lot, the jails' funding and the adjustments.
    /// Always returns true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(self, msg);
        match msg.get_type() {
            MSG_CRIME => {
                let Some(lot) = msg_lot(msg) else { return true };
                let (mut x, mut z) = (0i32, 0i32);
                lot.get_location(&mut x, &mut z);
                let grid = self.base.adjusted_grid.borrow().clone().expect("+0xb0 null (the original crashes)");
                let v = grid.get_cell_value(x, z);
                let station = self.get_nearest_station(x, z);
                if self.arrest_threshold() < i32::from(v) {
                    self.set_arrests(self.arrests().wrapping_add(1));
                    if let Some(s) = station.as_ref() {
                        PoliceSimulator::update_police_station_crime_stats(s, K_CRIME_ARRESTED);
                    }
                } else {
                    self.set_unsolved_crimes(self.unsolved_crimes().wrapping_add(1));
                    if let Some(s) = station.as_ref() {
                        PoliceSimulator::update_police_station_crime_stats(s, K_CRIME_UNSOLVED);
                    }
                }
                self.set_crimes(self.crimes().wrapping_add(1));
                true
            }
            MSG_DEPARTMENT_FUNDING => {
                let d2 = <msg::FundingPercentageChanged as MessageId>::take(msg::AsMessage2::as_message2(msg))
                    .unwrap()
                    .department;
                let db = self.jail_budget.borrow().clone().expect("+0x128 null (the original crashes)");
                if d2 != db.get_department_id().cast_unsigned() {
                    return true;
                }
                self.recalculate_criminal_statistics();
                true
            }
            t if t == MSG_TUNING_CHANGED.0 => {
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                if d1 != MSG_TUNING_CHANGED.1 || d2 != MSG_TUNING_CHANGED.2 {
                    return true;
                }
                self.read_simulator_tunable_values();
                true
            }
            _ => true,
        }
    }

    /// Releases round(prisoners * rehabilitation rate) prisoners via [`criminals_after_release`] and recalculates. Does nothing if the rounded count is 0.
    pub fn do_monthly_criminal_rehabilitation(&self) {
        let cc = self.criminal_count();
        if let Some(v) = criminals_after_release(cc, cc, self.rehabilitation_rate().0) {
            self.set_criminal_count(v);
            self.recalculate_criminal_statistics();
        }
    }

    /// Updates a police station's strike state.
    /// Not on strike: the chance is the curve over local funding * 100 (or 100 without an item), times 0.01, compared with a uniform random draw. A strike starts today when the chance is higher than the draw.
    /// On strike: after more than the configured number of days (unsigned), the strike ends; otherwise it ends when local funding (1.0 without an item) reaches the end-of-strike threshold.
    /// When the state changes, it stores the property and adds or removes the occupant from the group "`striking_police`" in the global city's `AutomataControllerManager`. Returns true when it changed.
    pub fn update_striking_state(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let today = self.today();
        let mut start = 0u32;
        prop_u32(&*holder_of(occ), PROP_STRIKE_START_DAY, &mut start);
        let new_start = if start == 0 {
            let mut item = BudgetSimulator_BudgetItem::default();
            let ok = self.budget_item(occ, &mut item);
            let x = if ok { K_HUNDRED * item.local_funding } else { K_HUNDRED };
            let chance = response_curve_output(&self.st.borrow().strike_curve, x) * K_CENTI;
            let r = self.base.rng.borrow_mut().random_double_uniform().to_f32_lossy();
            if chance > r { today } else { 0 }
        } else if today.wrapping_sub(start) > self.max_strike_days().cast_unsigned() {
            0
        } else {
            let mut item = BudgetSimulator_BudgetItem::default();
            let ok = self.budget_item(occ, &mut item);
            let f = if ok { item.local_funding } else { K_ONE };
            if f >= self.strike_end_funding().0 { 0 } else { start }
        };
        if new_start == start {
            return false;
        }
        PropertyHelp::set_property_value_uint32(&*holder_of(occ), PROP_STRIKE_START_DAY, new_start);
        let city = ctx().city();
        let Some(acm) = city.get_automata_controller_manager() else { return true };
        let name = EngineString::from_str(K_STRIKER_GROUP);
        if new_start == 0 {
            acm.remove_controllers_from_occupant_group_by_name(&name, Some(occ));
        } else {
            acm.add_controllers_from_occupant_group_by_name(&name, Some(occ), None);
        }
        true
    }

    /// Checks the strike state of each police station. If any changed, `begin_strike` is called on the stations on strike, starting from the first change.
    /// If none is on strike, `end_strike` is called and the unadjusted grid is redone.
    /// The list is copied before iterating; the called functions do not modify it.
    pub fn check_for_strike_start_or_end(&self) {
        let stations = self.base.stations.borrow().clone();
        let mut changed = false;
        let mut striking = 0i32;
        for occ in &stations {
            let occ = occ.as_ref().expect("police station null in the list (the original crashes)");
            if self.update_striking_state(occ) {
                changed = true;
            }
            if self.is_station_on_strike(occ) {
                striking += 1;
                if changed {
                    self.begin_strike(Some(occ));
                }
            }
        }
        if !changed {
            return;
        }
        if striking == 0 && self.is_on_strike() {
            self.end_strike();
        }
        self.base.update_unadjusted_protection_grid(self);
    }

    /// Ends the jailbreak in jails whose jailed percentage fell below the threshold.
    /// Iterates over a copy of the list so that ending an escape cannot disturb the loop.
    pub fn check_for_jailbreak_end(&self) {
        let list = self.jailbreaks.borrow().clone();
        for occ in &list {
            let pct = self.get_jailed_percentage();
            if self.jailbreak_end().0 > pct {
                self.end_jailbreak(occ.as_ref());
            }
        }
    }

    /// Returns the chance of a jailbreak. It is 0 with no occupant, if the occupant is not a jail, has no prisoners, or is already in an escape.
    /// Otherwise it is the curve over occupancy * 100, times 0.01.
    pub fn get_chance_of_jailbreak(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        let Some(occ) = occ else { return 0.0 };
        if !self.is_jail(Some(occ)) || self.jail_population() <= 0 {
            return 0.0;
        }
        if self.jailbreaks.borrow().iter().any(|o| same_occ(o.as_ref(), occ)) {
            return 0.0;
        }
        let pct = self.get_jailed_percentage();
        response_curve_output(&self.st.borrow().jailbreak_curve, pct * K_HUNDRED) * K_CENTI
    }

    /// For each jail with a chance above 0, draws a uniform random number (the generator only advances then) and begins a jailbreak if the chance is greater than the draw.
    pub fn check_for_jailbreak_start(&self) {
        let jails = self.jails.borrow().clone();
        for occ in &jails {
            let p = self.get_chance_of_jailbreak(occ.as_ref());
            if p > 0.0 {
                let r = self.base.rng.borrow_mut().random_double_uniform().to_f32_lossy();
                if p > r {
                    self.begin_jailbreak(occ.as_ref());
                }
            }
        }
    }

    /// Runs the monthly simulation: the base, rehabilitation, strikes, and escapes.
    /// The three properties of each jail are read and discarded.
    pub fn do_monthly_simulation(&self) {
        self.base.do_monthly_simulation();
        self.do_monthly_criminal_rehabilitation();
        self.check_for_strike_start_or_end();
        let jails = self.jails.borrow().clone();
        for occ in &jails {
            let h = holder_of(occ.as_ref().expect("cadeia null in the list (the original crashes)"));
            let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
            prop_u32(&*h, PROP_JAIL_CAPACITY, &mut a);
            prop_u32(&*h, PROP_JAIL_POPULATION, &mut b);
            prop_u32(&*h, PROP_JAIL_48D71EE4, &mut c);
        }
        self.check_for_jailbreak_end();
        self.check_for_jailbreak_start();
    }

    /// Processes the monthly crime statistics. The month's arrests are added to the prisoners (floored at 0), and the prisoners are recalculated.
    /// The month advances (two month counters), and two monthly counters are zeroed.
    /// Each police station advances its month, and the crime and arrest history is recorded.
    pub fn process_monthly_crime_stats(&self) {
        let arrests = self.arrests();
        if arrests > 0 {
            let v = self.criminal_count().wrapping_add(arrests);
            self.set_criminal_count(if v < 0 { 0 } else { v });
            self.recalculate_criminal_statistics();
        }
        self.set_last_month_arrests(self.arrests());
        self.set_arrests(0);
        self.set_last_month_crimes(self.crimes());
        self.set_crimes(0);
        let stations = self.base.stations.borrow().clone();
        for occ in &stations {
            let occ = occ.as_ref().expect("police station null in the list (the original crashes)");
            PoliceSimulator::update_police_station_crime_stats(occ, K_CRIME_MONTH_END);
        }
        let hw = ctx().history_warehouse();
        hw.record_history_data(HISTORY_CRIME[0], self.last_month_crimes());
        hw.record_history_data(HISTORY_CRIME[1], self.last_month_arrests());
    }

    /// Resets the grid multiplier to 1.0, then runs the base daily simulation.
    pub fn do_daily_simulation(&self, day: u32) {
        self.base.put_grid_multiplier(K_ONE);
        self.base.do_daily_simulation(self, day);
    }

    /// Records the end-of-cycle history ([`end_of_cycle_history`]) and posts message 0xa8daf510, with this simulator's unknown interface as both payload fields.
    pub fn protection_end_of_cycle(&self) {
        let hw = ctx().history_warehouse();
        let [a, b] = end_of_cycle_history(self.base.covered_fraction(), self.base.average_value());
        hw.record_history_data(HISTORY_COVERAGE[0], a);
        hw.record_history_data(HISTORY_COVERAGE[1], b);
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn PoliceSimulatorInterface>);
        self.post(&msg::PoliceEndOfCycle { simulator_ptr: std::ptr::from_ref::<Self>(self) as u64, simulator });
    }

    /// Returns a station's efficiency. Funding is 0 without an item, 1.0 without a department, and otherwise the local funding if the department funds it locally, or the department's funding.
    /// That funding * 100 goes through the curve, times 0.01, and is multiplied by the on-strike factor if the station is on strike.
    pub fn get_station_efficiency(&self, occ: &Rc<dyn OccupantInterface>) -> f32 {
        let h = occ.as_property_holder();
        let mut item = BudgetSimulator_BudgetItem::default();
        let bs = self.budget_sim();
        let mut v = 0.0f32;
        if bs.get_budget_item_for_purpose(h.as_ref(), self.purpose(), &mut item) {
            v = match bs.get_department_budget(item.department_id) {
                None => K_ONE,
                Some(db) => {
                    if db.is_locally_funded_object_in_department(h.as_ref(), self.purpose()) {
                        item.local_funding
                    } else {
                        db.get_funding_percentage().0
                    }
                }
            };
        }
        let eff = response_curve_output(&self.st.borrow().efficiency_curve, v * K_HUNDRED) * K_CENTI;
        if self.is_station_on_strike(occ) { eff * self.strike_efficiency().0 } else { eff }
    }

    /// Returns the station's dispatch radius from the protection dispatch-effect lookup, or 0 if that lookup failed.
    pub fn get_station_dispatch_radius(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        let mut ef = ProtectionEffect::default();
        if self.protection_get_dispatch_effect(occ, &mut ef) { ef.radius } else { 0.0 }
    }

    pub fn is_station_on_strike(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let mut v = 0u32;
        let ok = prop_u32(&*holder_of(occ), PROP_STRIKE_START_DAY, &mut v);
        ok && (v != 0)
    }

    /// Returns whether a strike is in progress.
    pub fn is_on_strike(&self) -> bool {
        self.base.flag_e8()
    }

    /// Returns 1.0 while on strike. Otherwise returns the chance that some police station starts a strike, accumulated with [`accumulate_chance`] using each station's chance = curve * 0.01.
    pub fn get_chance_of_strike(&self) -> f32 {
        if self.base.flag_e8() {
            return K_ONE;
        }
        let stations = self.base.stations.borrow().clone();
        let mut acc = 0.0f32;
        for occ in &stations {
            let occ = occ.as_ref().expect("police station null in the list (the original crashes)");
            let mut item = BudgetSimulator_BudgetItem::default();
            let ok = self.budget_item(occ, &mut item);
            let x = if ok { item.local_funding * K_HUNDRED } else { K_HUNDRED };
            let p = response_curve_output(&self.st.borrow().strike_curve, x) * K_CENTI;
            acc = accumulate_chance(acc, p);
        }
        acc
    }

    /// Begins a strike at a station. Returns false if already on strike.
    /// Otherwise records today's day as the strike start and posts message 0xa8daf511 with the station.
    pub fn begin_strike(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if self.base.flag_e8() {
            return false;
        }
        self.base.put_flag_e8(true);
        self.base.put_value_ec(self.today());
        self.post(&msg::PoliceBeginStrike {
            occupant_ptr: occ.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64),
            occupant: occ.cloned(),
        });
        true
    }

    /// Ends the strike. Returns false if none is in progress.
    /// Otherwise clears the strike flag and the strike start day, and posts message 0xa8daf512.
    pub fn end_strike(&self) -> bool {
        if !self.base.flag_e8() {
            return false;
        }
        self.base.put_flag_e8(false);
        self.base.put_value_ec(0);
        self.post(&msg::PoliceEndStrike {});
        true
    }

    /// Returns the strike start day.
    pub fn get_strike_start_date(&self) -> i32 {
        self.base.value_ec().cast_signed()
    }

    /// Returns the strike length, or -1 when not on strike.
    pub fn get_strike_length(&self) -> i32 {
        let start = self.base.value_ec();
        if start == 0 {
            return -1;
        }
        self.today().wrapping_sub(start).cast_signed()
    }

    /// Without a strike, returns 0. Otherwise appends the police stations on strike to the end of the list (cloning each reference) and returns how many were added.
    pub fn get_striking_stations(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        if !self.is_on_strike() {
            return 0;
        }
        let stations = self.base.stations.borrow().clone();
        let mut n = 0i32;
        for occ in &stations {
            let occ = occ.as_ref().expect("police station null in the list (the original crashes)");
            if self.is_station_on_strike(occ) {
                out.push(occ.clone());
                n += 1;
            }
        }
        n
    }

    fn copy_list(out: &mut Vec<Rc<dyn OccupantInterface>>, src: &[Option<Rc<dyn OccupantInterface>>]) -> i32 {
        let src = src.to_vec();
        let mut tmp: Vec<Option<Rc<dyn OccupantInterface>>> = out.drain(..).map(Some).collect();
        let n = ProtectionSimulator::copy_occupant_list(&mut tmp, &src);
        out.extend(tmp.into_iter().flatten());
        n
    }

    /// Copies the police station list into `out`.
    pub fn get_police_stations(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        let src = self.base.stations.borrow().clone();
        PoliceSimulator::copy_list(out, &src)
    }

    /// Returns the police station count.
    pub fn get_police_station_count(&self) -> i32 {
        self.base.stations.borrow().len().trunc::<i32>()
    }

    /// Copies the jail list into `out`.
    pub fn get_jails(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        let src = self.jails.borrow().clone();
        PoliceSimulator::copy_list(out, &src)
    }

    /// Returns the jail count.
    pub fn get_jail_count(&self) -> i32 {
        self.jails.borrow().len().trunc::<i32>()
    }

    /// Begins a jailbreak in a jail that is not already in one, and only for jails.
    /// The jail is added to the end of the jailbreak list.
    /// The escaped count is round(slots * uniform random value between the two escape-range tunables), and that many criminals are released via [`criminals_after_release`], recalculating unless the count is 0.
    /// Posts message 0x2a614891 (this simulator as the void payload, the jail as the unknown payload), and adds the jail to the "jailbreak" group.
    pub fn begin_jailbreak(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        if !self.is_jail(Some(occ)) {
            return false;
        }
        if self.jailbreaks.borrow().iter().any(|o| same_occ(o.as_ref(), occ)) {
            return false;
        }
        self.jailbreaks.borrow_mut().push(Some(occ.clone()));
        let (lo, hi) = (f64::from(self.escape_min()), f64::from(self.escape_max()));
        let r = self.base.rng.borrow_mut().random_double_range_uniform(lo, hi).to_f32_lossy();
        let cap = self.get_jail_capacity_for_occupant(Some(occ));
        if let Some(v) = criminals_after_release(self.criminal_count(), cap, r) {
            self.set_criminal_count(v);
            self.recalculate_criminal_statistics();
        }
        self.post(&msg::BeginJailbreak {
            simulator_ptr: std::ptr::from_ref::<Self>(self) as u64,
            jail: Some(occ.clone()),
        });
        let city = ctx().city();
        if let Some(acm) = city.get_automata_controller_manager() {
            acm.add_controllers_from_occupant_group_by_name(
                &EngineString::from_str(K_JAILBREAK_GROUP),
                Some(occ),
                None,
            );
        }
        true
    }

    /// Ends a jailbreak for a jail, and only for jails. Removes it from the "jailbreak" group.
    /// If it was in a jailbreak, posts message 0x2a614892 (simulator and jail) and removes it from the list.
    /// Always returns false.
    pub fn end_jailbreak(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        if !self.is_jail(Some(occ)) {
            return false;
        }
        let city = ctx().city();
        if let Some(acm) = city.get_automata_controller_manager() {
            acm.remove_controllers_from_occupant_group_by_name(&EngineString::from_str(K_JAILBREAK_GROUP), Some(occ));
        }
        let pos = self.jailbreaks.borrow().iter().position(|o| same_occ(o.as_ref(), occ));
        let Some(pos) = pos else { return false };
        self.post(&msg::EndJailbreak {
            simulator_ptr: std::ptr::from_ref::<Self>(self) as u64,
            jail: Some(occ.clone()),
        });
        let removed = self.jailbreaks.borrow_mut().remove(pos);
        drop(removed);
        false
    }

    pub fn is_in_jailbreak(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        if !self.is_jail(Some(occ)) {
            return false;
        }
        self.jailbreaks.borrow().iter().any(|o| same_occ(o.as_ref(), occ))
    }

    /// Returns 0 without an escape in progress. Otherwise copies the escape list into `out`.
    pub fn get_jailbreak_buildings(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        if self.jailbreaks.borrow().is_empty() {
            return 0;
        }
        let src = self.jailbreaks.borrow().clone();
        PoliceSimulator::copy_list(out, &src)
    }
}

// R5-O1-07b.
impl PoliceSimulator {
    /// Reads a station's funding from its budget item (the item's purpose is the simulator's budget purpose), its local funding percentage, and the item's cost (32-bit).
    pub fn get_station_funding(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        cost: Option<&mut i32>,
        pct: Option<&mut Percentage>,
    ) -> bool {
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if !self.budget_item(occ, &mut item) {
            return false;
        }
        if let Some(p) = pct {
            *p = Percentage(item.local_funding);
        }
        if let Some(c) = cost {
            *c = item.cost.trunc::<i32>();
        }
        true
    }

    /// Sets the local funding percentage on the item's department. Returns false if there is no item or no department.
    pub fn set_station_funding(&self, occ: &Rc<dyn OccupantInterface>, pct: &Percentage) -> bool {
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if !self.budget_item(occ, &mut item) {
            return false;
        }
        let Some(db) = self.budget_sim().get_department_budget(item.department_id) else { return false };
        let h = occ.as_property_holder();
        db.set_local_funding_percent(h.as_ref(), pct, self.purpose());
        true
    }

    /// Checks whether the occupant has the police station radius property (0x48d71ed2).
    pub fn is_police_station(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        holder_of(occ).has_property(PROP_STATION_EFFECT[2])
    }

    /// Returns true when the occupant has the jail-capacity property.
    pub fn is_jail(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ.expect("occupant null (the original crashes)");
        holder_of(occ).has_property(PROP_JAIL_CAPACITY)
    }

    /// Computes occupant coverage from the police station's effect, using the same computation as [`crate::fire_protection_simulator::occupant_coverage`]: the u32 is converted through a 64-bit signed value and compared unsigned.
    /// Unlike the fire version, the outputs are not zeroed first, so without an effect they keep their previous values.
    pub fn get_occupant_coverage(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        pct: &Percentage,
        coverage: &mut f32,
        radius: &mut f32,
    ) -> bool {
        let mut ef = ProtectionEffect::default();
        let mut f14 = 0i32;
        if !self.station_effect_ex(occ, &mut ef, &mut f14) {
            return false;
        }
        let (c, r) = crate::fire_protection_simulator::occupant_coverage(&ef, f14, pct.0);
        *radius = r;
        *coverage = c;
        true
    }

    /// Clamps the criminal count to the jail capacity scaled by a factor (`capacity * factor`, truncated to an integer).
    /// The excess over the clamp is returned, plus an accumulated counter, which is then reset to zero.
    pub fn reset_unjailed_criminals(&self) -> i32 {
        let v = cvtt32(self.jail_capacity().to_f32_lossy() * self.max_unjailed_ratio().0);
        let c = self.criminal_count();
        let unsolved = self.unsolved_crimes();
        let r = if c < v {
            unsolved
        } else {
            self.set_criminal_count(v);
            c.wrapping_sub(v).wrapping_add(unsolved)
        };
        self.set_unsolved_crimes(0);
        r
    }

    /// Returns the jail purpose item's current upkeep cost: its factor times the stored value, truncated to a 64-bit integer.
    /// Returns 0 when the occupant has no such item.
    pub fn get_jail_current_upkeep_cost(&self, occ: &dyn OccupantInterface) -> i64 {
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        let bs = self.budget_sim();
        let h = occ.as_property_holder();
        let (a, b) = if bs.get_budget_item_for_purpose(h.as_ref(), K_JAIL_BUDGET_PURPOSE, &mut item) {
            (item.local_funding, item.cost.to_f32_lossy())
        } else {
            (0.0f32, 0.0f32)
        };
        cvtt64(a * b)
    }

    /// Returns the jail capacity for an occupant: the place count times the jail efficiency, rounded.
    /// A missing property counts as 0.
    pub fn get_jail_capacity_for_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        let occ = occ.expect("occupant null (the original crashes)");
        let h = holder_of(occ);
        let e = self.calculate_jail_efficiency(&h);
        let mut cap = 0u32;
        prop_u32(&*h, PROP_JAIL_CAPACITY, &mut cap);
        magic_round(cap.to_f32_lossy() * e)
    }

    /// Returns the fraction of criminals who are jailed: 1.0 if the jailed count exceeds capacity, otherwise jailed divided by capacity.
    /// The 0/0 case yields a negative NaN (bit pattern `0xffc00000`, the x86 default), which is written out explicitly rather than left to the platform.
    pub fn get_jailed_percentage(&self) -> f32 {
        let cap = self.jail_capacity();
        let c = self.criminal_count();
        if c > cap {
            return K_ONE;
        }
        let r = c.to_f32_lossy() / cap.to_f32_lossy();
        if r.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
    }

    /// Message 0xa949569a with this in `SetUnknown`, posted (`DoOccupantInserted`, Removed and
    /// Changed: new, `AddRef`, `SetType`, `SetUnknown`, MessagePost(msg, false), Release).
    fn post_stations_changed(&self) {
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn PoliceSimulatorInterface>);
        self.post(&msg::PoliceStationsChanged { simulator });
    }

    /// Runs the base insertion handling; only the matching occupant type continues.
    /// Police stations send the message.
    /// Jails are appended to the jail list. If a jail has the purpose item and a department, it is also added to the item list if not already present, and that item's department gains the locally funded object (no null check).
    /// Finally the criminal statistics are recalculated.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        self.base.do_occupant_inserted(self, occ);
        if occ.get_type() != K_BUILDING_OCCUPANT_TYPE {
            return;
        }
        if self.is_police_station(occ) {
            self.post_stations_changed();
        }
        if !self.is_jail(Some(occ)) {
            return;
        }
        let h = occ.as_property_holder();
        self.jails.borrow_mut().push(Some(occ.clone()));
        let bs = self.budget_sim();
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if bs.get_budget_item_for_purpose(h.as_ref(), K_JAIL_BUDGET_PURPOSE, &mut item)
            && bs.get_department_budget(item.department_id).is_some()
        {
            if !self.list_168.borrow().iter().any(|o| same_occ(o.as_ref(), occ)) {
                self.list_168.borrow_mut().push(Some(occ.clone()));
            }
            let mut item2 = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
            let h2 = occ.as_property_holder();
            if bs.get_budget_item_for_purpose(h2.as_ref(), K_JAIL_BUDGET_PURPOSE, &mut item2) {
                let db =
                    bs.get_department_budget(item2.department_id).expect("departamento null (the original crashes)");
                let h3 = occ.as_property_holder();
                db.add_locally_funded_object(h3.as_ref(), K_JAIL_BUDGET_PURPOSE);
            }
        }
        self.recalculate_criminal_statistics();
    }

    /// Handles removal for the matching occupant type only.
    /// The occupant leaves the item list. If it was in the jail list, it is removed, the jail item's department loses the locally funded object (no null check), and the criminal statistics are recalculated.
    /// Then the base removal handling runs and, for police stations, the message is sent.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() != K_BUILDING_OCCUPANT_TYPE {
            return;
        }
        let pos = self.list_168.borrow().iter().position(|o| same_occ(o.as_ref(), occ));
        if let Some(pos) = pos {
            let removed = self.list_168.borrow_mut().remove(pos);
            drop(removed);
        }
        let pos = self.jails.borrow().iter().position(|o| same_occ(o.as_ref(), occ));
        if let Some(pos) = pos {
            let removed = self.jails.borrow_mut().remove(pos);
            drop(removed);
            let h = occ.as_property_holder();
            let bs = self.budget_sim();
            let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
            if bs.get_budget_item_for_purpose(h.as_ref(), K_JAIL_BUDGET_PURPOSE, &mut item) {
                let db =
                    bs.get_department_budget(item.department_id).expect("departamento null (the original crashes)");
                db.remove_locally_funded_object(h.as_ref(), K_JAIL_BUDGET_PURPOSE);
            }
            self.recalculate_criminal_statistics();
        }
        self.base.do_occupant_removed(self, occ);
        if self.is_police_station(occ) {
            self.post_stations_changed();
        }
    }

    /// Runs the base changed handling and, for police stations, sends the message.
    pub fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>) {
        self.base.do_occupant_changed(self, occ);
        if self.is_police_station(occ) {
            self.post_stations_changed();
        }
    }

    pub fn can_handle_dispatch_type(&self, kind: u32) -> bool {
        kind == 0
    }

    /// The dispatch type is chosen by whether a disaster is ongoing in the city's disaster layer; the resource key is zeroed and the type id is fixed at `0x11882`.
    /// Always returns true.
    pub fn get_dispatch_automata_properties(
        &self,
        kind: &mut u32,
        key: &mut PersistResourceKey,
        extra: &mut u32,
    ) -> bool {
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("GetDisasterLayer null (the original crashes)");
        *kind = if layer.is_a_disaster_ongoing() { K_DISPATCH_AUTOMATON_DISASTER } else { K_DISPATCH_AUTOMATON_NORMAL };
        key.type_id = 0;
        key.group_id = 0;
        key.instance_id = 0;
        *extra = K_DISPATCH_AUTOMATON_KIND;
        true
    }

    /// Returns the total dispatch count: the sum of the dispatch quantities of all police stations, with stations lacking the property counted as 0.
    pub fn get_total_dispatch_count(&self) -> i32 {
        let stations = self.base.stations.borrow().clone();
        let mut total = 0i32;
        for occ in &stations {
            let occ = occ.as_ref().expect("police station null in the list (the original crashes)");
            let mut n = 0u32;
            let v = if prop_u32(&*holder_of(occ), PROP_DISPATCH_COUNT, &mut n) { n.cast_signed() } else { 0 };
            total = total.wrapping_add(v);
        }
        total
    }

    /// Reports a station's dispatches: the quantity, a mask of the low `n` bits (`& ((1 << n) - 1)`, 32-bit), and the base number.
    /// Returns false if any requested property is missing.
    pub fn get_dispatches_at_station(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        mask: Option<&mut u32>,
        base: Option<&mut u32>,
        count: Option<&mut u32>,
    ) -> bool {
        let occ = occ.expect("occupant null (the original crashes)");
        let h = holder_of(occ);
        let mut n = 0u32;
        if !prop_u32(&*h, PROP_DISPATCH_COUNT, &mut n) {
            return false;
        }
        if let Some(c) = count {
            *c = n;
        }
        if let Some(m) = mask {
            let mut v = 0u32;
            if !prop_u32(&*h, PROP_DISPATCH_MASK, &mut v) {
                return false;
            }
            *m = v & 1u32.wrapping_shl(n & 0xff).wrapping_sub(1);
        }
        let Some(b) = base else { return true };
        let mut v = 0u32;
        if !prop_u32(&*h, PROP_DISPATCH_BASE, &mut v) {
            return false;
        }
        *b = v;
        true
    }

    pub fn protection_set_station_base_call_number(&self, occ: &Rc<dyn OccupantInterface>, n: u32) {
        PropertyHelp::set_property_value_uint32(&*holder_of(occ), PROP_DISPATCH_BASE, n);
    }

    pub fn protection_set_station_availability_flags(&self, occ: &Rc<dyn OccupantInterface>, flags: u32) {
        PropertyHelp::set_property_value_uint32(&*holder_of(occ), PROP_DISPATCH_MASK, flags);
    }

    /// Reads the station's funding from its funding item's property holder. A null output gives true; otherwise the item's cost (32-bit) is written to it.
    pub fn protection_get_station_funding(&self, occ: &Rc<dyn OccupantInterface>, out: Option<&mut i32>) -> bool {
        let h = occ.as_property_holder();
        let Some(out) = out else { return true };
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if !self.budget_sim().get_budget_item_for_purpose(h.as_ref(), self.purpose(), &mut item) {
            return false;
        }
        *out = item.cost.trunc::<i32>();
        true
    }

    /// Zeroes x and z, reads the dispatch property (a zero value gives false), and fills the effect's value and radius.
    /// The value is also copied into the extra field, which nothing reads afterwards.
    /// The effect is then adjusted by the station's efficiency.
    pub fn protection_get_dispatch_effect(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        ef: &mut ProtectionEffect,
    ) -> bool {
        let occ = occ.expect("occupant null (the original crashes)");
        let h = holder_of(occ);
        ef.x = 0.0;
        ef.z = 0.0;
        ef.value_c = 0;
        prop_i32(&*h, PROP_DISPATCH_EFFECT[0], &mut ef.value_c);
        if ef.value_c == 0 {
            return false;
        }
        prop_i32(&*h, PROP_DISPATCH_EFFECT[1], &mut ef.value_10);
        prop_f32(&*h, PROP_DISPATCH_EFFECT[2], &mut ef.radius);
        let e = self.get_station_efficiency(occ);
        self.base.adjust_protection_effect(ef, e);
        true
    }

    /// Zeroes and reads the value field; zero gives false, leaving the rest untouched.
    /// Fills the radius and the station's position. `f14` holds a copy of the value before adjustment.
    /// With the funding property, the effect is the funding curve evaluated at the department's funding times 100, divided by 100. Otherwise the station's efficiency is used.
    /// Then the adjustment is applied and the property is released.
    pub fn station_effect_ex(&self, occ: &Rc<dyn OccupantInterface>, ef: &mut ProtectionEffect, f14: &mut i32) -> bool {
        let h = holder_of(occ);
        ef.value_c = 0;
        prop_i32(&*h, PROP_STATION_EFFECT[0], &mut ef.value_c);
        if ef.value_c == 0 {
            return false;
        }
        prop_i32(&*h, PROP_STATION_EFFECT[1], &mut ef.value_10);
        prop_f32(&*h, PROP_STATION_EFFECT[2], &mut ef.radius);
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        ef.x = pos[0];
        ef.z = pos[2];
        *f14 = ef.value_c;
        let is_prop = occ.as_prop_occupant().is_some();
        let e = if is_prop {
            let db = self.base.dept_budget.borrow().clone().expect("+0xa8 null (the original crashes)");
            let pct = db.get_funding_percentage().0;
            response_curve_output(&self.st.borrow().efficiency_curve, pct * K_HUNDRED) / K_HUNDRED
        } else {
            self.get_station_efficiency(occ)
        };
        self.base.adjust_protection_effect(ef, e);
        true
    }

    /// Returns the second value of the stored vector, or 0 without the property.
    /// A vector with fewer than two values reads as 0.
    pub fn get_police_station_arrest_count(&self, occ: &Rc<dyn OccupantInterface>) -> i32 {
        let mut v = Vec::new();
        if prop_u32_vec(&*holder_of(occ), PROP_STATION_CRIME_STATS, &mut v) {
            v.get(1).copied().unwrap_or(0).cast_signed()
        } else {
            0
        }
    }

    /// Returns the first value of the stored vector, or 0 without the property.
    /// An empty vector reads as 0.
    pub fn get_police_station_crime_count(&self, occ: &Rc<dyn OccupantInterface>) -> i32 {
        let mut v = Vec::new();
        if prop_u32_vec(&*holder_of(occ), PROP_STATION_CRIME_STATS, &mut v) {
            v.first().copied().unwrap_or(0).cast_signed()
        } else {
            0
        }
    }
}

impl Drop for PoliceSimulator {
    /// Drops the occupant lists and curves. Clearing the lists alone does not release their references.
    /// The held reference is released, then the base is dropped.
    fn drop(&mut self) {
        if let Some(p) = self.helicopter_source.get_mut().take() {
            framework::refcount::release(&*p);
        }
        self.base.destroy();
    }
}

impl Object for PoliceSimulator {
    // Interface lookup checks the requested IIDs in order.
    // AddRef increments the reference count. Release decrements it while the count is above 1; at the last reference it shuts down and frees the object, returning 0.
    framework::interfaces! { PoliceSimulator [ref_count => PoliceSimulator::shutdown] {
        dyn Object,
        dyn MessageTarget2Interface,
        dyn PoliceSimulatorInterface,
        dyn DispatchSource,
        dyn Serializable,
    } }
}

impl PoliceSimulatorInterface for PoliceSimulator {
    fn init(&self) -> bool {
        PoliceSimulator::init(self)
    }
    fn shutdown(&self) -> bool {
        PoliceSimulator::shutdown(self)
    }
    /// Returns the police power grid stored in the simulator.
    fn get_police_power_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.base.adjusted_grid.borrow().clone()
    }
    /// Returns the department budget.
    fn get_department_budget(&self) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.base.dept_budget.borrow().clone()
    }
    fn get_station_funding(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_station_funding: Option<&mut i32>,
        out_percentage: Option<&mut Percentage>,
    ) -> bool {
        PoliceSimulator::get_station_funding(
            self,
            occupant.expect("occupant null (the original crashes)"),
            out_station_funding,
            out_percentage,
        )
    }
    fn set_station_funding(&self, occupant: Option<&Rc<dyn OccupantInterface>>, percentage: &Percentage) -> bool {
        PoliceSimulator::set_station_funding(self, occupant.expect("occupant null (the original crashes)"), percentage)
    }
    /// Returns the jail department budget.
    fn get_jail_department_budget(&self) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.jail_budget.borrow().clone()
    }
    fn is_on_strike(&self) -> bool {
        PoliceSimulator::is_on_strike(self)
    }
    fn get_chance_of_strike(&self) -> f32 {
        PoliceSimulator::get_chance_of_strike(self)
    }
    fn begin_strike(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::begin_strike(self, occupant)
    }
    fn end_strike(&self) -> bool {
        PoliceSimulator::end_strike(self)
    }
    fn get_strike_start_date(&self) -> i32 {
        PoliceSimulator::get_strike_start_date(self)
    }
    fn get_strike_length(&self) -> i32 {
        PoliceSimulator::get_strike_length(self)
    }
    fn get_striking_stations(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_striking_stations(self, out_occupants)
    }
    fn is_station_on_strike(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::is_station_on_strike(self, occupant.expect("occupant null (the original crashes)"))
    }
    /// Returns the average coverage value.
    fn get_average_coverage(&self) -> f32 {
        self.base.average_value()
    }
    /// Returns the percent coverage.
    fn get_percent_coverage(&self) -> Percentage {
        Percentage(self.base.covered_fraction())
    }
    fn get_occupant_coverage(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        percentage: &Percentage,
        out_coverage: &mut f32,
        out_radius: &mut f32,
    ) -> bool {
        PoliceSimulator::get_occupant_coverage(
            self,
            occupant.expect("occupant null (the original crashes)"),
            percentage,
            out_coverage,
            out_radius,
        )
    }
    fn get_police_stations(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_police_stations(self, out_occupants)
    }
    fn is_police_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::is_police_station(self, occupant.expect("occupant null (the original crashes)"))
    }
    fn get_station_dispatch_radius(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        PoliceSimulator::get_station_dispatch_radius(self, occupant)
    }
    fn get_police_station_count(&self) -> i32 {
        PoliceSimulator::get_police_station_count(self)
    }
    fn get_station_efficiency(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        PoliceSimulator::get_station_efficiency(self, occupant.expect("occupant null (the original crashes)"))
    }
    fn get_total_dispatch_count(&self) -> i32 {
        PoliceSimulator::get_total_dispatch_count(self)
    }
    fn reset_unjailed_criminals(&self) -> i32 {
        PoliceSimulator::reset_unjailed_criminals(self)
    }
    /// Returns the jail capacity.
    fn get_jail_capacity(&self) -> i32 {
        self.jail_capacity()
    }
    /// Returns the jail population.
    fn get_jail_population(&self) -> i32 {
        self.jail_population()
    }
    /// Returns the criminal count.
    fn get_criminal_count(&self) -> i32 {
        self.criminal_count()
    }
    fn get_jails(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_jails(self, out_occupants)
    }
    fn is_jail(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::is_jail(self, occupant)
    }
    /// Returns the arrest count.
    fn get_arrest_count(&self) -> i32 {
        self.last_month_arrests()
    }
    fn get_jail_count(&self) -> i32 {
        PoliceSimulator::get_jail_count(self)
    }
    fn get_jail_capacity_for_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_jail_capacity_for_occupant(self, occupant)
    }
    fn get_jailed_percentage(&self) -> f32 {
        PoliceSimulator::get_jailed_percentage(self)
    }
    fn get_jail_current_upkeep_cost(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> i64 {
        PoliceSimulator::get_jail_current_upkeep_cost(self, &**occupant.expect("occupant null (the original crashes)"))
    }
    fn process_monthly_crime_stats(&self) {
        PoliceSimulator::process_monthly_crime_stats(self);
    }
    fn is_in_jailbreak(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::is_in_jailbreak(self, occupant)
    }
    fn begin_jailbreak(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::begin_jailbreak(self, occupant)
    }
    fn end_jailbreak(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        PoliceSimulator::end_jailbreak(self, occupant)
    }
    fn get_jailbreak_buildings(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_jailbreak_buildings(self, out_occupants)
    }
    fn get_police_station_arrest_count(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_police_station_arrest_count(self, occupant.expect("occupant null (the original crashes)"))
    }
    fn get_police_station_crime_count(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        PoliceSimulator::get_police_station_crime_count(self, occupant.expect("occupant null (the original crashes)"))
    }
}

impl ProtectionSimulatorHost for PoliceSimulator {
    fn protection_base(&self) -> &ProtectionSimulator {
        &self.base
    }
    fn as_message_target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4PoliceSimulator without an Rc") as TargetRef
    }
    fn as_dispatch_source(&self) -> Rc<dyn DispatchSource> {
        self.me.upgrade().expect("cSC4PoliceSimulator without an Rc") as Rc<dyn DispatchSource>
    }
    fn protection_set_station_availability_flags(&self, occ: &Rc<dyn OccupantInterface>, flags: u32) {
        PoliceSimulator::protection_set_station_availability_flags(self, occ, flags);
    }
    fn protection_get_station_funding(&self, occ: &Rc<dyn OccupantInterface>, out: &mut i32) -> bool {
        PoliceSimulator::protection_get_station_funding(self, occ, Some(out))
    }
    fn protection_get_dispatch_effect(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        ef: &mut ProtectionEffect,
    ) -> bool {
        PoliceSimulator::protection_get_dispatch_effect(self, occ, ef)
    }
    /// Always returns 0.
    fn protection_get_dispatch_type(&self) -> u32 {
        0
    }
    fn protection_get_station_effect(&self, occ: &Rc<dyn OccupantInterface>, ef: &mut ProtectionEffect) -> bool {
        let mut f14 = 0i32;
        self.station_effect_ex(occ, ef, &mut f14)
    }
    fn protection_set_station_base_call_number(&self, occ: &Rc<dyn OccupantInterface>, n: u32) {
        PoliceSimulator::protection_set_station_base_call_number(self, occ, n);
    }
    /// Empty: processing a protection cell does nothing.
    fn protection_process_cell(&self, _x: i32, _z: i32, _value: i32) {}
    fn protection_end_of_cycle(&self) {
        PoliceSimulator::protection_end_of_cycle(self);
    }
    fn get_dispatches_at_station(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        mask: Option<&mut u32>,
        base: Option<&mut u32>,
        count: Option<&mut u32>,
    ) -> bool {
        PoliceSimulator::get_dispatches_at_station(self, occ, mask, base, count)
    }
    fn do_daily_simulation(&self, day: u32) {
        PoliceSimulator::do_daily_simulation(self, day);
    }
    fn do_monthly_simulation(&self) {
        PoliceSimulator::do_monthly_simulation(self);
    }
    fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        PoliceSimulator::do_occupant_inserted(self, occ);
    }
    fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        PoliceSimulator::do_occupant_removed(self, occ);
    }
    fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>) {
        PoliceSimulator::do_occupant_changed(self, occ);
    }
}

impl DispatchSource for PoliceSimulator {
    fn can_handle_dispatch_type(&self, handle_dispatch_type: u32) -> bool {
        PoliceSimulator::can_handle_dispatch_type(self, handle_dispatch_type)
    }
    framework::delegate! { to self.base, hooks self;
        fn can_dispatch(&self, x: f32, z: f32, out_ok: &mut bool) -> bool;
        fn get_max_possible_dispatch_count(&self) -> i32;
    }
    fn get_stations(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> bool {
        let mut tmp: Vec<Option<Rc<dyn OccupantInterface>>> = out_occupants.drain(..).map(Some).collect();
        let r = self.base.get_stations(&mut tmp);
        out_occupants.extend(tmp.into_iter().flatten());
        r
    }
    fn get_dispatches_at_station(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_count: Option<&mut u32>,
        out_first: Option<&mut u32>,
        out_mask: Option<&mut u32>,
    ) -> bool {
        ProtectionSimulatorHost::get_dispatches_at_station(self, occupant, out_count, out_first, out_mask)
    }
    fn dispatch_from_nearest_station(
        &self,
        x: f32,
        z: f32,
        out_dispatch: &mut u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        self.base.dispatch_from_nearest_station(self, x, z, out_dispatch)
    }
    fn dispatch_from_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>, out_index: &mut u32) -> bool {
        self.base.dispatch_from_station(self, occupant.expect("occupant null (the original crashes)"), Some(out_index))
    }
    fn revoke_dispatch_from_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>, dispatch_id: u32) -> bool {
        self.base.revoke_dispatch_from_station(self, occupant, dispatch_id)
    }
    fn get_dispatch_automata_properties(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_group: &mut u32,
        out_key: &mut PersistResourceKey,
        out_flags: &mut u32,
        target: &Vector3,
    ) -> bool {
        let _ = (occupant, target);
        PoliceSimulator::get_dispatch_automata_properties(self, out_group, out_key, out_flags)
    }
}

impl Serializable for PoliceSimulator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        PoliceSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        PoliceSimulator::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the class identifier constant.
        return K_GZCLSID
    }
}

impl MessageTarget2Interface for PoliceSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        PoliceSimulator::do_message(self, msg)
    }
}

#[cfg(test)]
mod tests_jails;
#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_stations;
#[cfg(test)]
mod tests_strikes;
#[cfg(test)]
pub(crate) mod tests_support;
#[cfg(test)]
mod tests_tuning;
