use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::sync::{Mutex, MutexGuard};

use ::av_lib::load_save_help::{LoadError, read_bounded_count};
use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use framework::class_registry::GuidClock;
use framework::random::RandomSuper;

/// Salt of `sRandom`'s seed (`xorl $0x6c09_c3d7` in the initializer; alone when the date's julian
/// day is 0).
pub const RANDOM_SEED_XOR: u32 = 0x6c09_c3d7;

/// The shared random generator, seeded from the local wall clock as a program-start generator: seconds since Julian day 0, xor [`RANDOM_SEED_XOR`].
/// [`global_init`] seeds it. If that was never called, the first use seeds it instead. The seed always comes from the clock.
static RANDOM: Mutex<Option<RandomSuper>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<RandomSuper>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut RandomSuper) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| RandomSuper::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

/// Seeds the shared random generator from the local time read through `clock`.
/// The header constants (percentage zero and one hundred, `k_zero` and `k_one`) are defined once, where their types live.
pub fn global_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(RandomSuper::new(seed).game_static());
}

// ---------------------------------------------------------------------------------------------
// BudgetSimulator (card R5-O1-05a, partial: see the card's report). Only what does not depend
// on an API not yet verified; the rest of the class is left for the continuation of this card.
// ---------------------------------------------------------------------------------------------

use std::cell::Cell;

/// Interface ID for the budget simulator type, as checked by the interface lookup.
pub const IID_BUDGET_SIMULATOR_TYPE: u32 = 0x6772_bd23;

/// Tax type for each purpose (row) and wealth level (column); -1 means no tax.
/// Nine rows, one per purpose; row 8 is High-Tech.
pub const TAX_TYPE_BY_PURPOSE_AND_WEALTH: [[i16; 4]; 9] = [
    [-1, -1, -1, -1],
    [-1, 0, 1, 2],
    [-1, 3, 4, 5],
    [-1, -1, 6, 7],
    [-1, 3, 4, 5],
    [-1, 8, 8, 8],
    [-1, 9, 9, 9],
    [-1, 10, 10, 10],
    [-1, 11, 11, 11],
];

/// Initial values of the residential, commercial and industrial land-value-to-tax transmogrifiers: 0.0143.
/// The minimum average land value starts at 5.
pub const LV_TO_TAX_TRANSMOGRIFIER_INIT: f32 = f32::from_bits(0x3c6a_4a8c);
pub const MIN_AVERAGE_LV_INIT: u8 = 5;

/// One of the twelve per-type tax entries held by the simulator.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TaxEntry {
    /// Tax percentage (a float).
    pub rate: f32,
    /// Copied from `tunable_rate_7f8` during Init; 25.0 by default.
    pub tax_param_4: f32,
    /// Twelve 64-bit integers.
    pub monthly: [i64; 12],
    pub value_68: i64,
    /// Cleared and summed by `ComputeTax`, which totals the taxable value.
    pub taxable_value: i64,
    /// Written by `ComputeTax` with the tax for each type.
    pub tax_by_type: i64,
}

/// Bond record: 56 bytes of data stored in a linked-list node.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bond {
    pub due_month: i32,
    pub due_year: i32,
    pub amount: i64,
    pub full_cost: i64,
    pub remaining_cost: i64,
    pub total_paid: i64,
    pub monthly_payment: i64,
    pub balance: i64,
}

/// The rounding sum of the tax computation: the bits of `x + 1.5 * 2^23` minus 0x4b400000, as an
/// unsigned 32-bit value (the 32-bit add clears the high half of the 64-bit register before it is
/// added to the property value).
pub fn tax_round_magic(x: f32) -> u32 {
    (x + 12_582_912.0f32).to_bits().wrapping_add(0xb4c0_0000)
}

/// Minimal state of BudgetSimulator for the trivial ones (the rest of the layout comes with the
/// continuation of the card).
#[derive(Debug, Default)]
pub struct BudgetSimulatorRefCount {
    /// The reference count.
    pub ref_count: u32,
}

impl BudgetSimulatorRefCount {
    /// Increments the reference count and returns the new value.
    pub fn add_ref(&mut self) -> u32 {
        self.ref_count = self.ref_count.wrapping_add(1);
        self.ref_count
    }

    /// Returns the simulator type identifier, 0x6772bd23.
    pub fn get_simulator_type(&self) -> u32 {
        IID_BUDGET_SIMULATOR_TYPE
    }
}

// The budget simulator. Its constructor is not reproduced here; `zeroed()` is the all-zero base the tests build on.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use av_iface::sl;
use av_iface::*;
use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};

use crate::department_budget::DepartmentBudget;

/// Message type for a budget group change. Data 1 is the group, data 2 the expenses, data 3 the income.
pub const MSG_BUDGET_GROUP_CHANGED: u32 = 171_865_636;
/// Message type sent when funds fall to or below the allowed minimum.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const MSG_FUNDS_BELOW_MINIMUM: u32 = -1_436_749_341i32 as u32;
/// Message type posted when a bond is issued.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const BOND_MSG_ISSUED: u32 = -948_765_990i32 as u32;
/// `PostBondMessage` do título quitado (`DoMonthlySimulation`: `-901792306`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const BOND_MSG_PAID_OFF: u32 = -901_792_306i32 as u32;

/// Message type that opens the budget window.
pub const MSG_SHOW_BUDGET_WINDOW: u32 = 690_106_114;
pub const MSG_RECORD_TAX_RATE_HISTORY: u32 = 1_721_067_540;
pub const MSG_CHEAT: u32 = 588_130_220;
pub const MSG_POST_FUNDS_CHANGED: u32 = 1_721_067_536;
pub const MSG_SET_DIFFICULTY_FUNDS: u32 = 651_370_180;
pub const MSG_MONTHLY_SIMULATION: u32 = 1_721_067_542;
/// The data value of `MSG_SHOW_BUDGET_WINDOW` selects the income window (`budget_window_kind` = 0)
/// or the expense window (= 1).
pub const BUDGET_WINDOW_INCOME: u64 = 3_374_461_166;
pub const BUDGET_WINDOW_EXPENSE: u64 = 2_300_719_346;
/// `GetData1` do `MSG_CHEAT`: fundos = argv[1]; +1000; desastre com chance crescente.
pub const CHEAT_SET_FUNDS: u64 = 1_228_885_990;
pub const CHEAT_ADD_1000: u64 = 1_253_603_174;
pub const CHEAT_DISASTER: u64 = 3_421_706_563;
/// Disaster cheat: obtains the disaster manager.
pub const CHEAT_DISASTER_MANAGER: u32 = 1_117_141_010;
/// `RecordHistoryData`: tax rate of type `i` at `base + i`; income, expense and funds / 1000 of the month.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const HISTORY_TAX_RATE_BASE: u32 = -1_430_607_201i32 as u32;
pub const HISTORY_MONTHLY_INCOME: u32 = 1_783_699_339;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const HISTORY_MONTHLY_EXPENSE: u32 = -899_963_909i32 as u32;
pub const HISTORY_TOTAL_FUNDS: u32 = 1_247_519_696;
/// cSLString(0x6a3ff01c, id do grupo, true): o nome de um grupo novo (`GetBudgetGroup`).
pub const BUDGET_GROUP_NAME_GROUP: u32 = 0x6a3f_f01c;
/// Budget item properties (parallel vectors): department, line item, purpose (uint32), cost (sint64)
/// and local funding in % (float).
pub const PROP_BUDGET_ITEM_DEPARTMENT: u32 = 0xea54_d283;
pub const PROP_BUDGET_ITEM_LINE: u32 = 0xea54_d284;
pub const PROP_BUDGET_ITEM_PURPOSE: u32 = 0xea54_d285;
pub const PROP_BUDGET_ITEM_COST: u32 = 0xea54_d286;
pub const PROP_BUDGET_ITEM_LOCAL_FUNDING: u32 = 0xea54_d287;
/// Message type posted when funds change.
pub const MSG_FUNDS_CHANGED: u32 = 124_975_828;
/// One of the two other message types that Init registers with the message service and Shutdown removes.
pub const MSG_BUDGET_08DAC3E8: u32 = 148_554_728;
pub const MSG_BUDGET_08DAC3E7: u32 = 148_554_727;
/// Cheat strings registered by Init: the city-funds cheats (variants 3, 2 and base) and this disaster cheat.
pub const CHEAT_STRING_DISASTER: &str = "RiskyMoney";
pub const CHEAT_STRING_ADD_1000: &str = "WeaknessPays";
pub const CHEAT_STRING_SET_FUNDS: &str = "Moolah";
/// Interfaces returned by the interface lookup: the message target and serializable interfaces.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Exemplar key for the simulator tunables read by `read_simulator_tunable_values`.
/// The response curve in the simulator state is keyed by 0x4ac519b8.
pub const TUNABLES_KEY: (u32, u32, u32) = (0x6534_284a, 0xe7e2_c2db, 0x0bff_6824);
pub const PROP_TAX_LV_CURVE: u32 = 0x4ac5_19b8;
/// Property whose 64-bit value is added to the taxable value in `compute_tax`.
pub const PROP_TAXABLE_VALUE_BONUS: u32 = 0xe91a_0b5f;

/// Residential, commercial and industrial land-value-to-tax transmogrifiers (as f32 bit patterns) and the minimum average land value.
/// These are the class-wide defaults that `read_simulator_tunable_values` overrides.
static LV_TO_TAX_TRANSMOGRIFIERS: [AtomicU32; 3] = [
    AtomicU32::new(LV_TO_TAX_TRANSMOGRIFIER_INIT.to_bits()),
    AtomicU32::new(LV_TO_TAX_TRANSMOGRIFIER_INIT.to_bits()),
    AtomicU32::new(LV_TO_TAX_TRANSMOGRIFIER_INIT.to_bits()),
];
static MIN_AVERAGE_LV: AtomicU8 = AtomicU8::new(MIN_AVERAGE_LV_INIT);

/// mfLVToResTaxTransmogrifier (0), mfLVToComTaxTransmogrifier (1), mfLVToIndTaxTransmogrifier (2).
pub fn lv_to_tax_transmogrifier(i: usize) -> f32 {
    f32::from_bits(LV_TO_TAX_TRANSMOGRIFIERS[i].load(Ordering::Relaxed))
}

/// Minimum average land value.
pub fn min_average_lv() -> u8 {
    MIN_AVERAGE_LV.load(Ordering::Relaxed)
}

thread_local! {
    /// Set once the class's static initialisation has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// The game data registry, looked up from the framework's system services.
/// Returns None if the service is unavailable; `AddNode` and `AddValue` then get a null registry.
fn game_data_registry() -> Option<Rc<dyn GameDataRegistryInterface>> {
    ctx().try_game_data_registry()
}

/// kPercentageOneHundred (1.0f), o financiamento de um departamento novo.
const PERCENTAGE_ONE_HUNDRED: Percentage = Percentage(1.0);

use framework::x86::cvttss2si;

use framework::x86::cvttss2si64;

use framework::cast::*;
use framework::x86::cvttsd2si64;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::AdvisorSystemB, msg::BudgetWindow, msg::NeededFundingChanged, msg::FundingPercentageChanged];

fn sl_ms2() -> Rc<dyn MessageServer2Interface> {
    ctx().ms2()
}

/// Reads a list of u32 values for a property from a property holder. Returns false and leaves the vector untouched if the property is absent.
/// Local copy of the reader; the av_lib crate only provides the setters.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    // A count with no stored values reads as zeros.
    let mut values = var.uint32_values();
    values.resize(n, 0);
    *out = values;
    true
}

/// Reads a list of signed 64-bit values for a property. Same behaviour as the u32 reader.
fn prop_i64s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<i64>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    // A count with no stored values reads as zeros.
    let mut values = var.sint64_values();
    values.resize(n, 0);
    *out = values;
    true
}

/// Reads a list of f32 values for a property. Same behaviour as the u32 reader.
fn prop_f32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    // A count with no stored values reads as zeros.
    let mut values = var.float32_values();
    values.resize(n, 0.0);
    *out = values;
    true
}

/// Adds an empty property with the given id to `dst`; the Change and Copy functions do this
/// before calling `SetPropertyValue`.
fn add_empty_property(dst: &dyn PropertyHolderInterface, id: u32) {
    let p: Rc<dyn PropertyInterface> = ::av_lib::property::Property::new(id).into_rc();
    dst.add_property(Some(&p), false);
}

/// Budget group record: the value stored per group in the simulator's group map.
pub struct BudgetGroup {
    pub id: u32,
    /// A string.
    pub name: EngineString,
    /// Sum of `GetTotalExpenses` over the departments.
    pub total_expenses: i64,
    /// Sum of `GetTotalIncome`.
    pub total_income: i64,
    /// The IDs of the group's departments, as a set.
    pub departments: BTreeSet<u32>,
}

impl BudgetGroup {
    fn empty() -> Self {
        Self { id: 0, name: EngineString::new(), total_expenses: 0, total_income: 0, departments: BTreeSet::new() }
    }
}

/// Plain-data core of [`BudgetSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct BudgetState {
    /// Used in Init and Shutdown.
    pub initialized: u8,
    pub loaded_from_save: u8,
    /// Funds on hand.
    pub total_funds: i64,
    /// Copy of the total funds; `DoMonthlySimulation` reverts to it at the start.
    pub total_funds_copy: i64,
    /// Total amount borrowed.
    pub total_borrowed: i64,
    /// Expenses for the year.
    pub ytd_expenses: i64,
    /// Income for the year.
    pub ytd_income: i64,
    /// Disaster cheat attempts.
    pub disaster_cheat_attempts: i32,
    /// A map from ID to `BudgetGroup`.
    pub groups: BTreeMap<u32, BudgetGroup>,
    /// Twelve tax entries.
    pub taxes: [TaxEntry; 12],
    /// Tax income from the most recent `ComputeTax`.
    pub tax_income: i64,
    pub flags_6b0: u8,
    /// Ordinance expenses for the year.
    pub ordinance_expense_ytd: i64,
    /// Ordinance income for the year.
    pub ordinance_income_ytd: i64,
    /// Ordinance expenses by month.
    pub expense_history: [i64; 12],
    /// Ordinance income by month.
    pub income_history: [i64; 12],
    /// Tax for the year.
    pub tax_ytd: i64,
    /// Cleared when the year turns over.
    pub yearly_accum_790: i64,
    pub yearly_accum_798: i64,
    pub yearly_accum_7a0: i64,
    pub yearly_accum_7a8: i64,
    pub yearly_accum_7b0: i64,
    /// A list of `Bond`s in list order; `IssueBond` appends to the end.
    pub bonds: Vec<Bond>,
    /// Bonds outstanding.
    pub outstanding_bonds: i32,
    /// Bond payments for the year.
    pub bond_payments_ytd: i64,
    /// A list of starting funds by difficulty.
    pub starting_funds: Vec<i64>,
    /// A float; set to 25.0 in `ReadSimulatorTunableValues`, and Init copies it into `tax_param_4`.
    pub tunable_rate_7f8: f32,
    /// Minimum allowable funds.
    pub min_allowable_funds: i64,
    /// Bond increment.
    pub bond_increment: i64,
    pub current_max_outstanding_bonds_limit: i32,
    pub current_bond_limit: i64,
    /// Annual interest on the bonds.
    pub bond_annual_interest: f32,
    pub loan_time_in_months: i32,
    /// Twelve floats, one per tax type.
    /// The tax computation multiplies the taxable value by the factor for that type.
    pub tax_type_factors: [f32; 12],
    /// A list of three floats, all 1.0 by default.
    /// The tax computation indexes it by the profile value minus wealth.
    pub vector_858: Vec<f32>,
    /// A response curve from land value to the factor used by the tax computation.
    pub curve_870: ResponseCurve,
    /// A list of floats: the tax multiplier for each difficulty level, used for tax income.
    pub tax_multipliers: Vec<f32>,
    /// A list of floats: the initial tax rate for each difficulty level.
    /// The 4 bytes of the entry are copied into each rate.
    pub default_tax_rates: Vec<f32>,
    pub total_monthly_income: i64,
    pub total_yearly_income: i64,
    pub total_monthly_expense: i64,
    pub total_yearly_expense: i64,
    /// The budget window to open: 0 for income, 1 for expenses.
    pub budget_window_kind: u8,
}

impl BudgetState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: 0,
            loaded_from_save: 0,
            total_funds: 0,
            total_funds_copy: 0,
            total_borrowed: 0,
            ytd_expenses: 0,
            ytd_income: 0,
            disaster_cheat_attempts: 0,
            groups: BTreeMap::new(),
            taxes: [TaxEntry::default(); 12],
            tax_income: 0,
            flags_6b0: 0,
            ordinance_expense_ytd: 0,
            ordinance_income_ytd: 0,
            expense_history: [0; 12],
            income_history: [0; 12],
            tax_ytd: 0,
            yearly_accum_790: 0,
            yearly_accum_798: 0,
            yearly_accum_7a0: 0,
            yearly_accum_7a8: 0,
            yearly_accum_7b0: 0,
            bonds: Vec::new(),
            outstanding_bonds: 0,
            bond_payments_ytd: 0,
            starting_funds: Vec::new(),
            tunable_rate_7f8: 0.0,
            min_allowable_funds: 0,
            bond_increment: 0,
            current_max_outstanding_bonds_limit: 0,
            current_bond_limit: 0,
            bond_annual_interest: 0.0,
            loan_time_in_months: 0,
            tax_type_factors: [0.0; 12],
            vector_858: Vec::new(),
            curve_870: ResponseCurve::new(),
            tax_multipliers: Vec::new(),
            default_tax_rates: Vec::new(),
            total_monthly_income: 0,
            total_yearly_income: 0,
            total_monthly_expense: 0,
            total_yearly_expense: 0,
            budget_window_kind: 0,
        }
    }
}

/// BudgetSimulator (sizeof 0x8e8). Os campos seguem o layout do `tools/sc4skel.py`.
pub struct BudgetSimulator {
    /// Self handle: `rc` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The city, set in Init.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server, set in Init.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The land value simulator, set in Init.
    pub land_value_sim: RefCell<Option<Rc<dyn LandValueSimulatorInterface>>>,
    /// The ordinance simulator, set in Init.
    pub ordinance_sim: RefCell<Option<Rc<dyn OrdinanceSimulatorInterface>>>,
    /// A map from department ID to the department's budget.
    pub departments: RefCell<BTreeMap<u32, Rc<dyn DepartmentBudgetInterface>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<BudgetState>,
    /// This exists only in Avenue: the mods' balanced ledger ([`ModLedger`]); never part of the simulator's record.
    pub ledger: RefCell<ModLedger>,
}

framework::concrete_slot!(BudgetSimulator);

/// The income formula without the state reads: `mult * rate * wav / 1200.0`, computed entirely in f32 in that order and truncated to i64.
pub fn tax_income_value(mult: f32, rate: f32, wav: i64) -> i64 {
    cvttss2si64(mult * rate * (wav.to_f32_lossy()) / 1200.0f32)
}

/// The value that DoMessage(1721067540) writes to the history for a rate:
/// `bits(rate * 10.0f + 12582912.0f) - 0x4b400000` (rounds to the nearest even, as an int).
pub fn tax_rate_history_value(rate: f32) -> i32 {
    ((rate * 10.0f32 + 12_582_912.0f32).to_bits().cast_signed()).wrapping_sub(0x4b40_0000)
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

impl BudgetSimulator {
    /// Funds on hand. The setter is the `BudgetSimulatorInterface::set_total_funds` trait method, which also announces the change.
    pub fn total_funds(&self) -> i64 {
        self.st.borrow().total_funds
    }

    state_accessors! {
        initialized, set_initialized: u8;
        loaded_from_save, set_loaded_from_save: u8;
        total_funds_copy, set_total_funds_copy: i64;
        total_borrowed, set_total_borrowed: i64;
        ytd_expenses, set_ytd_expenses: i64;
        ytd_income, set_ytd_income: i64;
        disaster_cheat_attempts, set_disaster_cheat_attempts: i32;
        tax_income, set_tax_income: i64;
        flags_6b0, set_flags_6b0: u8;
        ordinance_expense_ytd, set_ordinance_expense_ytd: i64;
        ordinance_income_ytd, set_ordinance_income_ytd: i64;
        tax_ytd, set_tax_ytd: i64;
        yearly_accum_790, set_yearly_accum_790: i64;
        yearly_accum_798, set_yearly_accum_798: i64;
        yearly_accum_7a0, set_yearly_accum_7a0: i64;
        yearly_accum_7a8, set_yearly_accum_7a8: i64;
        yearly_accum_7b0, set_yearly_accum_7b0: i64;
        outstanding_bonds, set_outstanding_bonds: i32;
        bond_payments_ytd, set_bond_payments_ytd: i64;
        tunable_rate_7f8, set_tunable_rate_7f8: f32;
        min_allowable_funds, set_min_allowable_funds: i64;
        bond_increment, set_bond_increment: i64;
        current_max_outstanding_bonds_limit, set_current_max_outstanding_bonds_limit: i32;
        current_bond_limit, set_current_bond_limit: i64;
        bond_annual_interest, set_bond_annual_interest: f32;
        loan_time_in_months, set_loan_time_in_months: i32;
        tax_type_factors, set_tax_type_factors: [f32; 12];
        total_monthly_income, set_total_monthly_income: i64;
        total_yearly_income, set_total_yearly_income: i64;
        total_monthly_expense, set_total_monthly_expense: i64;
        total_yearly_expense, set_total_yearly_expense: i64;
        budget_window_kind, set_budget_window_kind: u8;
    }
}

impl BudgetSimulator {
    /// Returns the class ID, 0xe990be01.
    pub fn get_gzclsid(&self) -> u32 {
        0xe990be01
    }

    /// The all-zero state, not the full constructor. The base for tests.
    pub fn zeroed() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                st: RefCell::new(BudgetState::new()),
                ref_count: framework::refcount::RefCount::new(0),
                city: RefCell::new(None),
                ms2: RefCell::new(None),
                land_value_sim: RefCell::new(None),
                ordinance_sim: RefCell::new(None),
                departments: RefCell::new(BTreeMap::new()),
                ledger: RefCell::new(ModLedger::default()),
            });
            BudgetSimulator::publish_concrete(&rc);
            rc
        }
    }

    /// Constructs a simulator with everything zeroed, the twelve per-type factors at 1.0, and the response curve set to points (0, 0) and (255, 10).
    pub fn new() -> Rc<Self> {
        let s = Self::zeroed();
        s.set_tax_type_factors([1.0f32; 12]);
        s.st.borrow_mut()
            .curve_870
            .set_response_curve_data(&[GridPoint { x: 0.0f32, y: 0.0f32 }, GridPoint { x: 255.0f32, y: 10.0f32 }]);
        s
    }

    fn city(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("cSC4BudgetSimulator+0x28 (spCity) null (the original crashes)")
    }

    fn ordinances(&self) -> Rc<dyn OrdinanceSimulatorInterface> {
        self.ordinance_sim
            .borrow()
            .clone()
            .expect("cSC4BudgetSimulator+0x40 (spOrdinanceSim) null (the original crashes)")
    }

    fn department_list(&self) -> Vec<Rc<dyn DepartmentBudgetInterface>> {
        self.departments.borrow().values().cloned().collect()
    }

    fn rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4BudgetSimulator outside its Rc")
    }

    /// The message target interface of this simulator.
    fn target(&self) -> TargetRef {
        self.rc() as TargetRef
    }

    /// The interface lookup (1) de this.
    fn unknown(&self) -> Rc<dyn Object> {
        self.rc() as Rc<dyn Object>
    }

    /// Computes the tax for every lot with a livable building and resets the per-type totals first.
    /// Each lot's tax type comes from the purpose and wealth table (-1 means no tax). The rate comes from the tax type, and the taxable value is the land-value curve times size and location factor, plus the property bonus, truncated to an integer. That value is scaled by the type factor and a wealth factor, then truncated and multiplied by the rate and the difficulty factor, divided by 1200.
    /// Per-type and total accumulators are updated. Afterwards each type stores its accumulator and the function returns the total.
    /// A lot whose purpose or wealth is outside the tax table pays no tax. A wealth difference outside the factor
    /// table takes its nearest entry. A difficulty outside the multipliers panics.
    pub fn compute_tax(&self) -> i64 {
        for e in self.st.borrow_mut().taxes.iter_mut() {
            e.taxable_value = 0;
        }
        let mut acc = [0.0f64; 12];
        let lv = ctx().try_land_value_sim();
        let lm = ctx().lot_manager();
        let it = lm.get_safe_lot_iterator();
        let mut total = 0.0f64;
        it.reset();
        while let Some(lot) = it.next_value().map(|b| b.0) {
            let Some(building) = lot.get_building() else { continue };
            if !lot.is_in_livable_state() {
                continue;
            }
            let profile = building.get_building_profile();
            let wealth = i64::from(lot.get_occupant_wealth().0.cast_signed());
            let ty = tax_type_of(profile.purpose as usize, wealth);
            if ty == -1 {
                continue;
            }
            let rate = BudgetSimulatorInterface::get_tax_rate(self, ty);
            let ft = self.tax_type_factors()[ty.wrap::<usize>()];
            let mut bonus: i64 = 0;
            let holder =
                building.as_occupant().as_property_holder().expect("AsPropertyHolder null (the original crashes)");
            ::av_lib::property::PropertyHelp::get_property_value_sint64(&*holder, PROP_TAXABLE_VALUE_BONUS, &mut bonus);
            let (mut sx, mut sz) = (0u8, 0u8);
            lot.get_size(&mut sx, &mut sz);
            let (mut lx, mut lz) = (0i32, 0i32);
            lot.get_location(&mut lx, &mut lz);
            let lvv = lv.as_ref().expect("SL::spLandValueSim null (the original crashes)").get_land_value(lx, lz);
            let y = self.st.borrow().curve_870.get_output_value(f32::from(lvv)) * f32::from(sx);
            let magic = tax_round_magic(f32::from(sz) * y);
            let v = u64::from(magic).wrapping_add(bonus.cast_unsigned()).cast_signed().to_f32_lossy();
            let idx = i64::from(profile.wealth.cast_signed()).wrapping_sub(wealth);
            let f = ft * v * wealth_factor(&self.st.borrow().vector_858, idx);
            let dif = self.city().get_difficulty_level();
            let t = cvttss2si64(f);
            let mult = self.st.borrow().tax_multipliers.get(i64::from(dif).wrap::<usize>()).copied().unwrap_or(1.0);
            let m = rate * mult;
            let tax = (t.to_f32_lossy() * m) / 1200.0f32;
            {
                let mut taxes_st = self.st.borrow_mut();
                let taxes = &mut taxes_st.taxes;
                taxes[ty.wrap::<usize>()].taxable_value = taxes[ty.wrap::<usize>()].taxable_value.wrapping_add(t);
            }
            let d = f64::from(tax);
            total += d;
            acc[ty.wrap::<usize>()] = d + acc[ty.wrap::<usize>()];
        }
        safe_lot_iterator_release(&lm, &it);
        drop(it);
        for (e, a) in self.st.borrow_mut().taxes.iter_mut().zip(acc.iter()) {
            e.tax_by_type = cvttsd2si64(*a);
        }
        cvttsd2si64(total)
    }

    /// Posts a funds-changed message with this simulator as its payload. Does nothing without the message service. The message is released after posting.
    pub fn post_funds_changed_message(&self) {
        self.post_budget_message(MSG_FUNDS_CHANGED);
    }

    /// Posts a message of the given type the same way as the funds-changed message.
    pub fn post_bond_message(&self, msg_type: u32) {
        self.post_budget_message(msg_type);
    }

    /// The common body of PostFundsChangedMessage/PostBondMessage.
    fn post_budget_message(&self, msg_type: u32) {
        let Some(ms2) = self.ms2.borrow().clone() else { return };
        // The types this sends (FundsChanged and the two bond messages) share one payload shape (this
        // in SetVoid1 and in the Object slot), so the FundsChanged layout fills the slots for any
        // of them; the type is the caller's. SetVoid1(this) is a stable handle (the object's address
        // in the Rc), never dereferenced.
        let m = StandardMessage::with_type(msg_type);
        <msg::FundsChanged as MessageId>::put(
            &msg::FundsChanged {
                simulator_ptr: std::ptr::from_ref::<Self>(self) as u64,
                simulator: Some(self.rc() as Rc<dyn BudgetSimulatorInterface>),
            },
            &*m,
        );
        let m: MessageRef = m;
        ms2.message_post(&m, false);
    }

    /// Sets defaults first: 25.0, minimum -100000, increment 1000, 5 bonds, limit 10000, interest 0.085, 120 months. The per-type tables are resized to 3 with 1.0 and 100000.0.
    /// Then reads the tunables exemplar from the resource manager under the tunables key. Stops if it cannot be fetched.
    /// Reads the properties in order; the interest, if read, is multiplied by 0.01. One field is never read and another is read twice.
    /// Finally sets the response curve with key 0x4ac519b8 and releases the exemplar.
    pub fn read_simulator_tunable_values(&self) -> bool {
        use ::av_lib::property::PropertyHelp as H;
        self.set_tunable_rate_7f8(25.0);
        self.set_min_allowable_funds(-100_000);
        self.set_bond_increment(1000);
        self.set_current_max_outstanding_bonds_limit(5);
        self.set_current_bond_limit(10_000);
        self.set_bond_annual_interest(f32::from_bits(0x3dae_147b));
        self.set_loan_time_in_months(120);
        self.st.borrow_mut().vector_858.resize(3, 1.0);
        self.st.borrow_mut().tax_multipliers.resize(3, 100_000.0);
        let key = PersistResourceKey { type_id: TUNABLES_KEY.0, group_id: TUNABLES_KEY.1, instance_id: TUNABLES_KEY.2 };
        let Some(ex) = sl::get_resource::<dyn ResExemplarInterface>(&key) else { return false };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let h = &*h;
        prop_i64s(h, 0x6a9c_7718, &mut self.st.borrow_mut().starting_funds);
        // Each tunable keeps its current value when the exemplar does not define it.
        let f32p = |id: u32, current: f32| {
            let mut v = current;
            let found = H::get_property_value_float32(h, id, &mut v);
            (v, found)
        };
        let i64p = |id: u32, current: i64| {
            let mut v = current;
            H::get_property_value_sint64(h, id, &mut v);
            v
        };
        self.set_tunable_rate_7f8(f32p(0x890e_0a99, self.tunable_rate_7f8()).0);
        self.set_min_allowable_funds(i64p(0x090e_0a9f, self.min_allowable_funds()));
        self.set_bond_increment(i64p(0x490e_0aa6, self.bond_increment()));
        let mut n = self.current_max_outstanding_bonds_limit();
        H::get_property_value_sint32(h, 0x090e_0aac, &mut n);
        self.set_current_max_outstanding_bonds_limit(n);
        self.set_current_bond_limit(i64p(0x890e_0ab4, self.current_bond_limit()));
        let (interest, found) = f32p(0x8a3f_b98d, self.bond_annual_interest());
        self.set_bond_annual_interest(interest);
        if found {
            self.set_bond_annual_interest(self.bond_annual_interest() * 0.01f32);
        }
        let mut months = self.loan_time_in_months().cast_unsigned();
        H::get_property_value_uint32(h, 0x0a3f_b9a8, &mut months);
        self.set_loan_time_in_months(months.cast_signed());
        for (i, id) in [0x8917_0c6cu32, 0x0917_0c74, 0xc917_0c78].into_iter().enumerate() {
            let mut v = lv_to_tax_transmogrifier(i);
            H::get_property_value_float32(h, id, &mut v);
            LV_TO_TAX_TRANSMOGRIFIERS[i].store(v.to_bits(), Ordering::Relaxed);
        }
        let mut lvmin = min_average_lv();
        H::get_property_value_uint8(h, 0x4917_0c7c, &mut lvmin);
        MIN_AVERAGE_LV.store(lvmin, Ordering::Relaxed);
        let mut f = self.tax_type_factors();
        for (slot, id) in [
            (0usize, 0xa918_8ef5u32),
            (1, 0xe918_c920),
            (2, 0x4918_c925),
            (3, 0xa918_c929),
            (4, 0x4918_c92c),
            (7, 0x4918_c930),
            (6, 0x8918_c937),
            (7, 0x4918_c93a),
            (8, 0x69a3_6e40),
            (9, 0xa918_c942),
            (10, 0x8918_c93e),
            (11, 0xa9a3_6e47),
        ] {
            H::get_property_value_float32(h, id, &mut f[slot]);
        }
        self.set_tax_type_factors(f);
        H::get_property_value_float32_array(h, 0x8a48_0df7, &mut self.st.borrow_mut().vector_858);
        H::get_property_value_float32_array(h, 0xebff_69e7, &mut self.st.borrow_mut().tax_multipliers);
        H::get_property_value_float32_array(h, 0x0c03_2488, &mut self.st.borrow_mut().default_tax_rates);
        self.st.borrow_mut().curve_870.set_response_curve_data_from_key(&key, PROP_TAX_LV_CURVE);
        true
    }

    /// This year's monthly records of the budget's income and expense lines ([`HISTORY_MONTHLY_INCOME`],
    /// [`HISTORY_MONTHLY_EXPENSE`]), oldest first: the monthly runs dated from February 1st to today, each holding the
    /// month before it, so January first. A month whose total did not fit the history reads -1.
    #[must_use]
    pub fn budget_history_snapshot(&self) -> Vec<(u32, Vec<i64>)> {
        let (mut year, mut month, mut day) = (0i32, 0i32, 0i32);
        ctx().simulator().get_sim_date_fields(Some(&mut year), Some(&mut month), Some(&mut day), None, None);
        let year = year.cast_unsigned();
        let from = framework::date::JulianDate::to_jday(2, 1, year);
        let today = framework::date::JulianDate::to_jday(month.cast_unsigned(), day.cast_unsigned(), year);
        let hw = ctx().history_warehouse();
        [HISTORY_MONTHLY_INCOME, HISTORY_MONTHLY_EXPENSE]
            .into_iter()
            .map(|line| (line, hw.history_values(line, from, today).into_iter().map(i64::from).collect()))
            .collect()
    }

    /// Sets the year-to-date value of budget line `line` ([`HISTORY_MONTHLY_INCOME`] or [`HISTORY_MONTHLY_EXPENSE`])
    /// to the sum of `values`, one per month from January (wrapping as the monthly run adds). False, and nothing
    /// changes, for another line.
    pub fn set_year_to_date(&self, line: u32, values: &[i64]) -> bool {
        let sum = values.iter().fold(0i64, |sum, v| sum.wrapping_add(*v));
        match line {
            HISTORY_MONTHLY_INCOME => self.set_ytd_income(sum),
            HISTORY_MONTHLY_EXPENSE => self.set_ytd_expenses(sum),
            _ => return false,
        }
        true
    }

    /// Runs the monthly budget. Copies total funds back from the stored field.
    /// For the previous month (index 0 to 11), adds taxes, decrees, neighbours and departments to income. Charges expenses for decrees, neighbours and departments (departments are recalculated from the year's spending), and bond payments: the monthly payment, interest as the annual rate divided by 12 times the balance in f32, and payoff.
    /// Then updates funds, year totals and three histories. In January it zeroes the year's accumulators.
    /// If funds are at or below the minimum, sends message -1436749341. Returns nothing.
    pub fn do_monthly_simulation(&self) {
        if self.total_funds() != self.total_funds_copy() {
            self.st.borrow_mut().total_funds = self.total_funds_copy();
        }
        let sim = ctx().simulator();
        let (mut year, mut month, mut day, mut doy, mut wday) = (0i32, 0i32, 0i32, 0i32, 0i32);
        // The original passes the same pointer for the day of the year and the week (both discarded).
        sim.get_sim_date_fields(Some(&mut year), Some(&mut month), Some(&mut day), Some(&mut doy), Some(&mut wday));
        let (cur_month, cur_year) = (month, year);
        let idx = if month <= 1 { 11usize } else { (month - 2).wrap::<usize>() };

        let tax = self.compute_tax();
        self.set_tax_ytd(self.tax_ytd().wrapping_add(tax));
        self.set_tax_income(tax);
        let ord = self.ordinances();
        let ord_income = ord.get_ordinance_monthly_income();
        self.st.borrow_mut().income_history[idx] = ord_income;
        self.set_ordinance_income_ytd(self.ordinance_income_ytd().wrapping_add(ord_income));
        let neighbors = ctx().neighbors_sim();
        let mut income = neighbors.get_total_monthly_neighbor_deal_income().wrapping_add(ord_income.wrapping_add(tax));
        for d in self.department_list() {
            income = income.wrapping_add(d.get_total_income());
        }
        // This exists only in Avenue: the mods' ledger transactions of the month, each once. Nothing is added when
        // no mod posted one.
        let (ledger_income, ledger_expense) = self.apply_ledger();
        income = income.wrapping_add(ledger_income);

        let ord_expense = ord.get_ordinance_monthly_expense();
        self.st.borrow_mut().expense_history[idx] = ord_expense;
        self.set_ordinance_expense_ytd(self.ordinance_expense_ytd().wrapping_add(ord_expense));
        let mut expense = neighbors.get_total_monthly_neighbor_deal_expense().wrapping_add(ord_expense);
        expense = expense.wrapping_add(ledger_expense);
        // This exists only in Avenue: the mods hear that the department lines are about to be recalculated, so a line
        // they change now is charged this month. The event is never built when no running mod listens.
        av_mods::site::budget_recalculating(|| {
            let (m, d, y) = (cur_month.cast_unsigned(), day.cast_unsigned(), cur_year.cast_unsigned());
            let date = avenue_mod_api::Date {
                day_number: framework::date::JulianDate::to_jday(m, d, y),
                day: d.trunc::<u8>(),
                month: m.trunc::<u8>(),
                year: y,
            };
            avenue_mod_api::BudgetRecalculatingEvent { date, department: None }
        });
        for d in self.department_list() {
            d.recalculate_all_line_item_current_expenses();
            let e = d.get_total_expenses();
            let s = d.get_total_spending();
            d.set_total_spending(s.wrapping_add(e));
            // GetDepartmentName into a local EngineString, discarded (the original does too).
            let mut name = EngineString::new();
            d.get_department_name(&mut name);
            expense = expense.wrapping_add(e);
        }

        let mut i = 0usize;
        loop {
            let b = {
                let bonds_st = self.st.borrow();
                let bonds = &bonds_st.bonds;
                if i >= bonds.len() {
                    break;
                }
                bonds[i]
            };
            let month_diff = b.due_month.wrapping_sub(cur_month);
            let months_left = if month_diff >= 0 { month_diff } else { month_diff.wrapping_add(12) };
            let years_left = (month_diff >> 31).wrapping_add(b.due_year.wrapping_sub(cur_year));
            let pay = b.monthly_payment;
            self.set_bond_payments_ytd(self.bond_payments_ytd().wrapping_add(pay));
            {
                let mut bonds_st = self.st.borrow_mut();
                let bonds = &mut bonds_st.bonds;
                bonds[i].remaining_cost = bonds[i].remaining_cost.wrapping_sub(pay);
                bonds[i].total_paid = bonds[i].total_paid.wrapping_add(pay);
            }
            if (years_left | months_left) == 0 {
                self.set_total_borrowed(self.total_borrowed().wrapping_sub(b.amount));
                self.st.borrow_mut().bonds.remove(i);
                self.set_outstanding_bonds(self.outstanding_bonds().wrapping_sub(1));
                self.post_bond_message(BOND_MSG_PAID_OFF);
            } else {
                // cvtsi2ss do saldo, divss 12.0f, mulss, cvttss2si (100220 8cc..8e7).
                let interest = self.bond_annual_interest() / 12.0f32 * (b.balance.to_f32_lossy());
                let balance = b.balance.wrapping_add(cvttss2si64(interest).wrapping_sub(pay));
                let mut bonds_st = self.st.borrow_mut();
                let bonds = &mut bonds_st.bonds;
                bonds[i].balance = balance;
                if years_left == 0 && months_left == 1 {
                    bonds[i].monthly_payment = balance;
                }
                i += 1;
            }
            expense = expense.wrapping_add(pay);
        }

        self.set_total_funds(income.wrapping_sub(expense).wrapping_add(self.get_total_funds()));
        self.set_ytd_expenses(expense.wrapping_add(self.ytd_expenses()));
        self.set_ytd_income(income.wrapping_add(self.ytd_income()));
        self.set_total_monthly_income(income);
        self.set_total_monthly_expense(expense);
        // cmpq $0xffffffff + cmovgel: com sinal.
        let inc_hist = if income >= 0xffff_ffff { -1 } else { income.trunc::<i32>() };
        let exp_hist = if expense >= 0xffff_ffff { -1 } else { expense.trunc::<i32>() };
        let funds_hist = (self.get_total_funds() / 1000).trunc::<i32>();
        let hist = ctx().history_warehouse();
        hist.record_history_data(HISTORY_MONTHLY_INCOME, inc_hist);
        hist.record_history_data(HISTORY_MONTHLY_EXPENSE, exp_hist);
        hist.record_history_data(HISTORY_TOTAL_FUNDS, funds_hist);
        self.set_total_funds_copy(self.total_funds());
        if idx == 11 {
            self.set_ordinance_income_ytd(0);
            self.set_ytd_expenses(0);
            self.set_ytd_income(0);
            self.set_tax_ytd(0);
            self.set_yearly_accum_790(0);
            self.set_yearly_accum_798(0);
            self.set_yearly_accum_7a8(0);
            self.set_yearly_accum_7b0(0);
            for d in self.department_list() {
                d.set_total_spending(0);
            }
            self.set_ordinance_expense_ytd(0);
            self.set_yearly_accum_7a0(0);
            self.set_bond_payments_ytd(0);
            self.ledger.borrow_mut().year_to_date.clear();
        }
        if self.total_funds() > self.min_allowable_funds() {
            return;
        }
        let m = StandardMessage::new();
        m.set_type(MSG_FUNDS_BELOW_MINIMUM);
        let m: MessageRef = m;
        sl_ms2().message_post(&m, false);
    }

    /// Handles a message: opens the budget window, records the rate history, and handles cheats: funds, +1000, and disaster (which draws three times from the shared random generator).
    /// Also sets funds and the difficulty's initial rates, and runs the monthly simulation. Unknown message types return true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::BudgetWindow(_) => {
                match msg.get_data(1) {
                    BUDGET_WINDOW_INCOME => self.set_budget_window_kind(0),
                    BUDGET_WINDOW_EXPENSE => self.set_budget_window_kind(1),
                    _ => return true,
                }
                self.show_budget_window();
                true
            }
            msg::Daily(_) => {
                for i in 0..12u32 {
                    let hist = ctx().history_warehouse();
                    let rate = self.st.borrow().taxes[i as usize].rate;
                    hist.record_history_data(HISTORY_TAX_RATE_BASE.wrapping_add(i), tax_rate_history_value(rate));
                }
                true
            }
            msg::Cheat(_) => match msg.get_data(1) {
                CHEAT_SET_FUNDS => {
                    // The cheat text arrives through get_string.
                    // The framework's command line only has a constructor taking arguments,
                    // so the text is split by spaces (no quotes).
                    let text = msg.get_string().expect("cheat without text (the original crashes)");
                    let cl = framework::cmdline::CmdLine::new(text.split_whitespace().map(str::to_owned).collect());
                    if cl.argc() >= 2 {
                        let v = framework::xglobal::atoi64(cl.argv(1).unwrap_or("").as_bytes());
                        self.set_total_funds(v);
                        return true;
                    }
                    false
                }
                CHEAT_ADD_1000 => {
                    self.set_total_funds(self.get_total_funds().wrapping_add(1000));
                    true
                }
                CHEAT_DISASTER => {
                    let city = ctx().city();
                    if !city.get_established() {
                        return true;
                    }
                    self.deposit_funds(10000);
                    self.set_disaster_cheat_attempts(self.disaster_cheat_attempts().wrapping_add(1));
                    let r = with_s_random(av_iface::RandomSuper::random_double_uniform);
                    let p = 1.0f32 / (self.disaster_cheat_attempts().to_f32_lossy() * 0.2f32 + 1.0f32);
                    let chance = 1.0f32 - p;
                    if f64::from(chance) > r {
                        let layer = ctx().disaster_layer();
                        let Some(dm) = layer.get_disaster_manager(CHEAT_DISASTER_MANAGER) else { return true };
                        let x = city.size_x();
                        let z = city.size_z();
                        let base_x = x * 0.125f32 * 3.0f32;
                        let rx = with_s_random(av_iface::RandomSuper::random_double_uniform);
                        let px = (f64::from(x) * rx * 0.25 + f64::from(base_x)).to_f32_lossy();
                        let base_z = 0.125f32 * z * 3.0f32;
                        let rz = with_s_random(av_iface::RandomSuper::random_double_uniform);
                        let pz = (f64::from(z) * rz * 0.25 + f64::from(base_z)).to_f32_lossy();
                        if dm.attempt_disaster_start_at(cvttss2si(px), cvttss2si(pz)) {
                            self.set_disaster_cheat_attempts(0);
                        }
                    }
                    true
                }
                _ => false,
            },
            msg::IntervalBase(_) => {
                self.post_funds_changed_message();
                true
            }
            msg::AdvisorSystemB(_) => {
                let d = i64::from(self.city().get_difficulty_level()).wrap::<usize>();
                let funds = self.st.borrow().starting_funds.get(d).copied().unwrap_or(0);
                self.st.borrow_mut().total_funds = funds;
                self.set_total_funds_copy(funds);
                self.post_funds_changed_message();
                for i in 0..12 {
                    let d = i64::from(self.city().get_difficulty_level()).wrap::<usize>();
                    let rate = self.st.borrow().default_tax_rates.get(d).copied().unwrap_or(0.0);
                    self.st.borrow_mut().taxes[i].rate = rate;
                }
                true
            }
            msg::GraphsView(_) => {
                self.do_monthly_simulation();
                true
            }
            _ => true,
        })
    }

    /// Sums the expenses and incomes of the group's departments. If either total changed, stores them and posts `MSG_BUDGET_GROUP_CHANGED` (Data1 group, Data2 expenses, Data3 incomes) to the message service. A nonexistent group does nothing.
    pub fn do_budget_group_changed(&self, group: u32) {
        let ids: Vec<u32> = match self.st.borrow().groups.get(&group) {
            Some(g) => g.departments.iter().copied().collect(),
            None => return,
        };
        let (mut exp, mut inc) = (0i64, 0i64);
        for id in ids {
            if let Some(d) = self.get_department_budget(id) {
                exp = exp.wrapping_add(d.get_total_expenses());
                inc = inc.wrapping_add(d.get_total_income());
            }
        }
        {
            let mut groups_st = self.st.borrow_mut();
            let groups = &mut groups_st.groups;
            let Some(g) = groups.get_mut(&group) else { return };
            if exp == g.total_expenses && inc == g.total_income {
                return;
            }
            g.total_expenses = exp;
            g.total_income = inc;
        }
        sl_ms2()
            .post(&msg::BudgetGroupChanged { group, value2: exp.cast_unsigned(), value3: inc.cast_unsigned() }, false);
    }

    /// Gets the group with this id, creating it if it does not exist (with the id, zero totals, and a name derived from the id). Here `f` receives the group rather than a returned pointer.
    pub fn get_budget_group<R>(&self, id: u32, f: impl FnOnce(&mut BudgetGroup) -> R) -> R {
        let mut groups_st = self.st.borrow_mut();
        let groups = &mut groups_st.groups;
        if !groups.contains_key(&id) {
            let g = groups.entry(id).or_insert_with(BudgetGroup::empty);
            g.id = id;
            g.total_expenses = 0;
            g.total_income = 0;
            let s = ::av_lib::sl_string::SLString::from_ids(BUDGET_GROUP_NAME_GROUP, id, true);
            g.name = EngineString::from_str(s.string.as_str());
        }
        f(groups.get_mut(&id).expect("newly created group"))
    }
}

/// Serialization version written by `write`; `read` rejects anything below 4.
pub const BUDGET_SERIAL_VERSION: u16 = 5;

impl BudgetSimulator {
    /// Writes version 5, then `total_funds`, the value of `total_funds_copy`, `total_borrowed` and `tax_income`.
    /// Then the departments: their count and, for each key, the key and the department written as a serializable object.
    /// Then the 12 tax entries (rate, a float, 12 monthly values, and the taxable value and tax by type),
    /// `ordinance_expense_ytd`, `ordinance_income_ytd`, the 12 values of two other fields,
    /// the fields from `tax_ytd` through the following ones, and the bonds (list size, then per bond 2 sint32 and 6 sint64).
    /// Then `bond_payments_ytd`, the four totals (monthly and yearly income, then monthly and yearly expense),
    /// and the groups (count, then key, id, name, `total_expenses`, `total_income` and the set of departments).
    /// Returns true unless the stream reports an error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(BUDGET_SERIAL_VERSION);
        s.set_sint64(self.total_funds());
        s.set_sint64(self.total_funds_copy());
        s.set_sint64(self.total_borrowed());
        s.set_sint64(self.tax_income());
        {
            let deps = self.departments.borrow();
            s.set_uint32(deps.len().trunc::<u32>());
            for (k, d) in deps.iter() {
                s.set_uint32(*k);
                ::av_lib::load_save::write_serializable_rc(s, Some(d));
            }
        }
        for t in self.st.borrow().taxes.iter() {
            s.set_float32(t.rate);
            s.set_float32(t.tax_param_4);
            for m in t.monthly {
                s.set_sint64(m);
            }
            s.set_sint64(t.value_68);
            s.set_sint64(t.taxable_value);
            s.set_sint64(t.tax_by_type);
        }
        s.set_sint64(self.ordinance_expense_ytd());
        s.set_sint64(self.ordinance_income_ytd());
        for v in self.st.borrow().expense_history {
            s.set_sint64(v);
        }
        for v in self.st.borrow().income_history {
            s.set_sint64(v);
        }
        for v in [
            self.tax_ytd(),
            self.yearly_accum_790(),
            self.yearly_accum_798(),
            self.yearly_accum_7a0(),
            self.yearly_accum_7a8(),
            self.yearly_accum_7b0(),
        ] {
            s.set_sint64(v);
        }
        {
            let bonds_st = self.st.borrow();
            let bonds = &bonds_st.bonds;
            s.set_uint32(bonds.len().trunc::<u32>());
            for b in bonds.iter() {
                s.set_sint32(b.due_month);
                s.set_sint32(b.due_year);
                for v in [b.amount, b.full_cost, b.remaining_cost, b.total_paid, b.monthly_payment, b.balance] {
                    s.set_sint64(v);
                }
            }
        }
        s.set_sint64(self.bond_payments_ytd());
        s.set_sint64(self.total_monthly_income());
        s.set_sint64(self.total_yearly_income());
        s.set_sint64(self.total_monthly_expense());
        s.set_sint64(self.total_yearly_expense());
        {
            let groups_st = self.st.borrow();
            let groups = &groups_st.groups;
            s.set_uint32(groups.len().trunc::<u32>());
            for (k, g) in groups.iter() {
                s.set_uint32(*k);
                s.set_uint32(g.id);
                s.set_gz_str(&g.name);
                s.set_sint64(g.total_expenses);
                s.set_sint64(g.total_income);
                s.set_uint32(g.departments.len().trunc::<u32>());
                for d in &g.departments {
                    s.set_uint32(*d);
                }
            }
        }
        !s.get_error()
    }

    /// Returns false if the version is below 4.
    /// Otherwise sets the save-read flag to 1 and reads back what `write` writes,
    /// with these differences. Each department is read as a serializable object with CLSID 0xe990bffc
    /// and goes into `map[key]`; a previous entry for that key is not released.
    /// With version 4 or lower and entry 8's rate zero, the entry-8 reset flag is set to 1.
    /// The bond count goes to `outstanding_bonds`, and each bond is appended to the end of the list
    /// without clearing it.
    /// Each group's read name is discarded; the group gets the name derived from its id.
    /// Returns true unless the stream reports an error.
    /// A null department in the stream is not added to the map,
    /// so the map only ever holds non-null departments.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// The typed form of [`Self::read`]: the same stream layout and side effects, with the cause of a failed
    /// load reported as a [`LoadError`].
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        // This exists only in Avenue: the ledger record read from the same save, if any ([`stash_ledger_record`]).
        self.restore_ledger(STASHED_LEDGER.take().as_deref());
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version < 4 {
            return Err(LoadError::UnsupportedVersion { expected: 4, got: u32::from(version) });
        }
        self.set_loaded_from_save(1);
        let mut v: i64 = 0;
        s.get_sint64(&mut v);
        self.st.borrow_mut().total_funds = v;
        s.get_sint64(&mut v);
        self.set_total_funds_copy(v);
        s.get_sint64(&mut v);
        self.set_total_borrowed(v);
        s.get_sint64(&mut v);
        self.set_tax_income(v);
        let mut n = read_bounded_count(s, MAX_SAVED_COUNT)?;
        for _ in 0..n {
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let mut key: u32 = 0;
            s.get_uint32(&mut key);
            let d: Option<Rc<DepartmentBudget>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            let mut deps = self.departments.borrow_mut();
            match d {
                Some(d) => {
                    deps.insert(key, d as Rc<dyn DepartmentBudgetInterface>);
                }
                None => {
                    deps.remove(&key);
                }
            }
        }
        let reset_entry_8 = {
            let mut taxes_st = self.st.borrow_mut();
            let taxes = &mut taxes_st.taxes;
            for t in taxes.iter_mut() {
                s.get_float32(&mut t.rate);
                s.get_float32(&mut t.tax_param_4);
                for m in &mut t.monthly {
                    s.get_sint64(m);
                }
                s.get_sint64(&mut t.value_68);
                s.get_sint64(&mut t.taxable_value);
                s.get_sint64(&mut t.tax_by_type);
            }
            version <= 4 && taxes[8].rate == 0.0
        };
        if reset_entry_8 {
            self.set_flags_6b0(1);
        }
        s.get_sint64(&mut v);
        self.set_ordinance_expense_ytd(v);
        s.get_sint64(&mut v);
        self.set_ordinance_income_ytd(v);
        for x in self.st.borrow_mut().expense_history.iter_mut() {
            s.get_sint64(x);
        }
        for x in self.st.borrow_mut().income_history.iter_mut() {
            s.get_sint64(x);
        }
        for set in [
            Self::set_tax_ytd,
            Self::set_yearly_accum_790,
            Self::set_yearly_accum_798,
            Self::set_yearly_accum_7a0,
            Self::set_yearly_accum_7a8,
            Self::set_yearly_accum_7b0,
        ] {
            s.get_sint64(&mut v);
            set(self, v);
        }
        n = read_bounded_count(s, MAX_SAVED_COUNT)?;
        self.set_outstanding_bonds(n.cast_signed());
        for _ in 0..n {
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let mut b = Bond::default();
            s.get_sint32(&mut b.due_month);
            s.get_sint32(&mut b.due_year);
            for x in [
                &mut b.amount,
                &mut b.full_cost,
                &mut b.remaining_cost,
                &mut b.total_paid,
                &mut b.monthly_payment,
                &mut b.balance,
            ] {
                s.get_sint64(x);
            }
            self.st.borrow_mut().bonds.push(b);
        }
        for set in [
            Self::set_bond_payments_ytd,
            Self::set_total_monthly_income,
            Self::set_total_yearly_income,
            Self::set_total_monthly_expense,
            Self::set_total_yearly_expense,
        ] {
            s.get_sint64(&mut v);
            set(self, v);
        }
        n = read_bounded_count(s, MAX_SAVED_COUNT)?;
        for _ in 0..n {
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let mut key: u32 = 0;
            let mut id: u32 = 0;
            s.get_uint32(&mut key);
            s.get_uint32(&mut id);
            let mut read_name = EngineString::new();
            s.get_gz_str(&mut read_name);
            let name = ::av_lib::sl_string::SLString::from_ids(BUDGET_GROUP_NAME_GROUP, id, true);
            let mut expenses: i64 = 0;
            let mut income: i64 = 0;
            s.get_sint64(&mut expenses);
            s.get_sint64(&mut income);
            let count = read_bounded_count(s, MAX_SAVED_COUNT)?;
            let mut set = BTreeSet::new();
            for _ in 0..count {
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                let mut d: u32 = 0;
                s.get_uint32(&mut d);
                set.insert(d);
            }
            let mut groups_st = self.st.borrow_mut();
            let groups = &mut groups_st.groups;
            let g = groups.entry(key).or_insert_with(BudgetGroup::empty);
            g.id = id;
            g.name = EngineString::from_str(name.string.as_str());
            g.total_income = income;
            g.total_expenses = expenses;
            g.departments = set;
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

/// Largest department, bond or group count accepted from a save.
const MAX_SAVED_COUNT: u32 = 65_536;

/// The serializable sub-object of the budget simulator.
impl Serializable for BudgetSimulator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        BudgetSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        BudgetSimulator::read(self, istream)
    }
    fn get_gzclsid(&self) -> u32 {
        BudgetSimulator::get_gzclsid(self)
    }
}

/// Releases a safe-list lot iterator by removing it from its list's iterator list. Without that step, the iterator is only dropped.
fn safe_lot_iterator_release(_lm: &Rc<dyn LotManager>, it: &Rc<crate::safe_list::SafeListIterator>) {
    it.release();
}

/// Registry-callable wrapper for [`s_deposit_funds`] with the registry's call signature. It passes the input set through without testing it.
fn s_deposit_funds_call(
    entry_data: *mut c_void,
    params: Option<&Rc<dyn CommandParameterSetInterface>>,
    results: Option<&Rc<dyn CommandParameterSetInterface>>,
    gdr: &dyn GameDataRegistryInterface,
) -> bool {
    let params = params.expect("sDepositFunds: null parameters (the original crashes)");
    s_deposit_funds(entry_data, &**params, results.map(|r| &**r), gdr)
}

impl MessageTarget2Interface for BudgetSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        BudgetSimulator::do_message(self, msg)
    }
}

/// The interface ID of [`BudgetSimulator`] exists only in Avenue, not in the original binary.
/// Unlike the original game, the port reads the concrete class through this face.
pub const IID_PORT_BUDGET_SIMULATOR: u32 = 0xffff_0db2;
impl framework::object::InterfaceId for BudgetSimulator {
    const IID: u32 = IID_PORT_BUDGET_SIMULATOR;
}
framework::role_slot!(BudgetSimulator);

impl Object for BudgetSimulator {
    // Interfaces are answered in comparison order. AddRef increments the reference count (`ref_count`).
    // Release, when the count is 2 or more, decrements it and returns the new count.
    // Otherwise it runs shutdown and returns 0; the deletion itself is handled by the owners' Rc.
    framework::interfaces! { BudgetSimulator [ref_count => BudgetSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn BudgetSimulatorInterface,
        struct BudgetSimulator,
    } }
}

impl BudgetSimulatorInterface for BudgetSimulator {
    /// Returns true if already initialized.
    /// Otherwise marks the simulator as static-initialized, reads the simulator tunable values,
    /// and registers as an agent (priority 2) with the simulator in phases 0, 6 and 4.
    /// It also obtains the message service, city, land-value and ordinance simulators when they are null,
    /// and adds the notifications for the message service.
    /// With the cheat manager, registers the cheats `RiskyMoney` and `WeaknessPays`,
    /// plus `Moolah` when the debug-functionality flag of the game service is enabled,
    /// and adds their notifications.
    /// If no save was read (the save-read flag is zero): sets funds and `total_funds_copy` to the starting funds
    /// for the difficulty, posts the funds-changed message, sets the 12 tax entries to the difficulty's initial rate,
    /// zeroes `tunable_rate_7f8` and the rest, sets the history queue length to 365 for each slot (base + i),
    /// and records history with funds and funds / 1000.
    /// If a save was read, the year-to-date sums are left at 0 (the save does not hold them); a mod may rebuild them
    /// through the budget history query ([`Self::budget_history_snapshot`]) and [`Self::set_year_to_date`].
    /// If the entry-8 reset flag is set, entry 8's rate is reset to its initial value.
    /// Finally creates the "budget" node and registers the values "`total_funds`" and "`deposit_funds`" in the game data registry.
    /// Returns true.
    fn init(&self) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        self.set_initialized(1);
        STATIC_INITIALIZED.with(|s| s.set(true));
        self.read_simulator_tunable_values();
        let t = self.target();
        let name = EngineString::from_str("cSC4BudgetSimulator");
        let sim = av_iface::prelude::ctx().simulator();
        for phase in [0, 6, 4] {
            sim.add_agent(Some(&t), phase, &name, 2);
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2();
            *self.ms2.borrow_mut() = Some(ms2.clone());
            SUBSCRIPTIONS.add(&*ms2, &t);
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(av_iface::prelude::ctx().city());
        }
        if self.land_value_sim.borrow().is_none() {
            *self.land_value_sim.borrow_mut() = Some(av_iface::prelude::ctx().land_value_sim());
        }
        if self.ordinance_sim.borrow().is_none() {
            *self.ordinance_sim.borrow_mut() = Some(av_iface::prelude::ctx().ordinance_sim());
        }
        if let Some(ccm) = av_iface::prelude::ctx().try_ccm() {
            ccm.register_cheat_code(CHEAT_DISASTER.trunc::<u32>(), CHEAT_STRING_DISASTER);
            ccm.add_notification2(&t, CHEAT_DISASTER.trunc::<u32>());
            ccm.register_cheat_code(CHEAT_ADD_1000.trunc::<u32>(), CHEAT_STRING_ADD_1000);
            ccm.add_notification2(&t, CHEAT_ADD_1000.trunc::<u32>());
            let app = av_iface::prelude::ctx().sc4();
            if app.get_debug_functionality_enabled() {
                ccm.register_cheat_code(CHEAT_SET_FUNDS.trunc::<u32>(), CHEAT_STRING_SET_FUNDS);
                ccm.add_notification2(&t, CHEAT_SET_FUNDS.trunc::<u32>());
            }
        }
        if self.loaded_from_save() == 0 {
            let d = self.city().get_difficulty_level();
            let funds = self.st.borrow().starting_funds.get(i64::from(d).wrap::<usize>()).copied().unwrap_or(0);
            self.st.borrow_mut().total_funds = funds;
            self.set_total_funds_copy(funds);
            self.post_funds_changed_message();
            for i in 0..12 {
                let d = self.city().get_difficulty_level();
                let rate = self.st.borrow().default_tax_rates.get(i64::from(d).wrap::<usize>()).copied().unwrap_or(0.0);
                let tax_param_4 = self.tunable_rate_7f8();
                let mut taxes_st = self.st.borrow_mut();
                let taxes = &mut taxes_st.taxes;
                let e = &mut taxes[i];
                e.rate = rate;
                e.tax_param_4 = tax_param_4;
                e.monthly = [0; 12];
                e.value_68 = 0;
                e.taxable_value = 0;
                e.tax_by_type = 0;
            }
            for i in 0..12u32 {
                let hw = av_iface::prelude::ctx().history_warehouse();
                hw.set_history_data_queue_length(HISTORY_TAX_RATE_BASE.wrapping_add(i), 365);
            }
            let hw = av_iface::prelude::ctx().history_warehouse();
            hw.record_history_data(HISTORY_TOTAL_FUNDS, (self.total_funds() / 1000).trunc::<i32>());
        }
        if self.flags_6b0() != 0 {
            let d = self.city().get_difficulty_level();
            let rate = self.st.borrow().default_tax_rates.get(d.cast_unsigned() as usize).copied().unwrap_or(0.0);
            self.st.borrow_mut().taxes[8].rate = rate;
        }
        let me = self.unknown();
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_node_c_budget_simulator(
            Some(&me),
            "budget",
            None,
            0,
            std::ptr::null_mut(),
            reg.as_ref(),
        );
        let ctx = std::ptr::from_ref::<Self>(self) as *mut c_void;
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_value_c_budget_simulator_exchange(
            // The entry only needs a key that is unique to this simulator.
            self.st.as_ptr().cast::<c_void>(),
            "total_funds",
            s_exchange_funds,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_value_c_budget_simulator_call(
            s_deposit_funds_call as *mut c_void,
            "deposit_funds",
            s_deposit_funds_call,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        true
    }

    /// Returns true without doing anything if not started. Otherwise clears the started flag. If there is a registry, removes this simulator's child entry from it (the query and release around it only add and take 1 from the count). With the cheat manager, removes the notification and unregisters the three cheats. Releases the city, message service (removing its 4 notifications), land-value and ordinance simulators.
    /// Each department in the map is shut down and released, and the map is emptied. Finally, removes the agent from the city's simulator if there is one. Returns true.
    fn shutdown(&self) -> bool {
        if self.initialized() == 0 {
            return true;
        }
        self.set_initialized(0);
        if let Some(reg) = game_data_registry() {
            reg.remove_child_entry(Some(&self.unknown()));
        }
        let t = self.target();
        if let Some(ccm) = ctx().try_ccm() {
            for id in [CHEAT_DISASTER, CHEAT_ADD_1000, CHEAT_SET_FUNDS] {
                ccm.remove_notification2(&t, id.trunc::<u32>());
                ccm.unregister_cheat_code(id.trunc::<u32>());
            }
        }
        self.city.borrow_mut().take();
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        self.land_value_sim.borrow_mut().take();
        self.ordinance_sim.borrow_mut().take();
        let deps: Vec<Rc<dyn DepartmentBudgetInterface>> = self.departments.borrow().values().cloned().collect();
        for d in &deps {
            // Shuts down the concrete department budget directly, not through the trait object, by querying for its concrete type.
            if let Some(c) = DepartmentBudget::concrete_of(d) {
                c.shutdown();
            }
        }
        self.departments.borrow_mut().clear();
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&t));
        }
        true
    }
    /// If the value is unchanged, does nothing.
    /// Otherwise stores it in `total_funds` and `total_funds_copy` and posts the funds-changed message.
    fn set_total_funds(&self, total_funds_value: i64) {
        if self.total_funds() == total_funds_value {
            return;
        }
        self.st.borrow_mut().total_funds = total_funds_value;
        self.set_total_funds_copy(total_funds_value);
        self.post_funds_changed_message();
    }
    /// Returns the total funds (`total_funds`).
    fn get_total_funds(&self) -> i64 {
        self.total_funds()
    }
    /// Adds a positive amount, saturating at `i64::MAX` if the funds are not negative, then posts the change and returns true. Zero is a no-op returning true. A negative amount is withdrawn instead.
    fn deposit_funds(&self, amount: i64) -> bool {
        if amount > 0 {
            let current = self.total_funds();
            let sum = current.wrapping_add(amount);
            let saturated = if i64::MAX.wrapping_sub(current) > amount { sum } else { i64::MAX };
            let new_funds = if current < 0 { sum } else { saturated };
            self.st.borrow_mut().total_funds = new_funds;
            self.set_total_funds_copy(new_funds);
            self.post_funds_changed_message();
            return true;
        }
        if amount >= 0 {
            return true;
        }
        self.withdraw_funds(amount.saturating_neg())
    }
    /// If there are no funds, returns false. Otherwise subtracts the amount and posts the change, returning true. Zero returns true without change. A negative amount is deposited instead.
    fn withdraw_funds(&self, amount: i64) -> bool {
        if amount > 0 {
            if self.total_funds() < amount {
                return false;
            }
            let v = self.total_funds().wrapping_sub(amount);
            self.st.borrow_mut().total_funds = v;
            self.set_total_funds_copy(v);
            self.post_funds_changed_message();
            return true;
        }
        if amount >= 0 {
            return true;
        }
        self.deposit_funds(amount.saturating_neg())
    }
    /// Returns the minimum allowable funds (`min_allowable_funds`).
    fn get_min_allowable_funds(&self) -> i64 {
        self.min_allowable_funds()
    }
    /// Returns the year-to-date income (`ytd_income`).
    fn get_ytd_income(&self) -> i64 {
        self.ytd_income()
    }
    /// Returns the estimated income for the year: the total monthly income times (13 - month), plus the year-to-date income. The month comes from the simulation date.
    fn get_est_income(&self) -> i64 {
        let mut month = 0i32;
        ctx().simulator().get_sim_date_fields(None, Some(&mut month), None, None, None);
        let ytd = self.get_ytd_income();
        self.get_total_monthly_income().wrapping_mul(13i64.wrapping_sub(i64::from(month))).wrapping_add(ytd)
    }
    /// Returns the year-to-date expenses (`ytd_expenses`).
    fn get_ytd_expenses(&self) -> i64 {
        self.ytd_expenses()
    }
    /// Returns the estimated expenses for the year, calculated the same way as the estimated income but using expenses.
    fn get_est_expenses(&self) -> i64 {
        let mut month = 0i32;
        ctx().simulator().get_sim_date_fields(None, Some(&mut month), None, None, None);
        let ytd = self.get_ytd_expenses();
        self.get_total_monthly_expense().wrapping_mul(13i64.wrapping_sub(i64::from(month))).wrapping_add(ytd)
    }
    /// Returns the total monthly expense: decrees, neighbors, the total expenses of each department, and the payment of each bond.
    fn get_total_monthly_expense(&self) -> i64 {
        let ord = self.ordinances().get_ordinance_monthly_expense();
        let nb = ctx().neighbors_sim().get_total_monthly_neighbor_deal_expense();
        let mut v = nb.wrapping_add(ord);
        for d in self.department_list() {
            v = v.wrapping_add(d.get_total_expenses());
        }
        for b in self.st.borrow().bonds.iter() {
            v = v.wrapping_add(b.monthly_payment);
        }
        v
    }
    /// Returns the stored total yearly expense (`total_yearly_expense`).
    fn get_total_yearly_expense(&self) -> i64 {
        self.total_yearly_expense()
    }
    /// Returns the total monthly income: the tax income for types 0 through 11, decrees, neighbors, and the total income of each department.
    fn get_total_monthly_income(&self) -> i64 {
        let mut v = 0i64;
        for i in 0..12 {
            v = v.wrapping_add(self.get_tax_income_by_type(i));
        }
        let v = self.ordinances().get_ordinance_monthly_income().wrapping_add(v);
        let mut v = ctx().neighbors_sim().get_total_monthly_neighbor_deal_income().wrapping_add(v);
        for d in self.department_list() {
            v = v.wrapping_add(d.get_total_income());
        }
        v
    }
    /// Returns the stored total yearly income (`total_yearly_income`).
    fn get_total_yearly_income(&self) -> i64 {
        self.total_yearly_income()
    }
    /// Returns the stored tax income (`tax_income`).
    fn get_tax_income(&self) -> i64 {
        self.tax_income()
    }
    /// Returns the tax income for one type, computed in float as the city's difficulty multiplier times the rate times the weighted taxable value, divided by 1200.
    fn get_tax_income_by_type(&self, tax_type: i32) -> i64 {
        let d = i64::from(self.city().get_difficulty_level()).wrap::<usize>();
        let mult = self.st.borrow().tax_multipliers.get(d).copied().unwrap_or(1.0);
        let t = self.st.borrow().taxes[tax_type.wrap::<usize>()];
        tax_income_value(mult, t.rate, t.taxable_value)
    }
    /// Stores the value in `total_monthly_expense`.
    fn set_total_monthly_expense(&self, v: i64) {
        self.set_total_monthly_expense(v);
    }
    /// Stores the value in `total_yearly_expense`.
    fn set_total_yearly_expense(&self, v: i64) {
        self.set_total_yearly_expense(v);
    }
    /// Stores the value in `total_monthly_income`.
    fn set_total_monthly_income(&self, v: i64) {
        self.set_total_monthly_income(v);
    }
    /// Stores the value in `total_yearly_income`.
    fn set_total_yearly_income(&self, v: i64) {
        self.set_total_yearly_income(v);
    }
    /// If `budget_window_kind` is zero, opens the income budget window; otherwise opens the expense budget window.
    /// The window's reference is added and then released, so the Rc goes out of scope.
    fn show_budget_window(&self) {
        if self.budget_window_kind() == 0 {
            let w = ::av_ui::budget_ui_income_win_proc::BudgetUIIncomeWinProc::new();
            drop(w);
        } else {
            let w = ::av_ui::budget_ui_expense_win_proc::BudgetUIExpenseWinProc::new();
            drop(w);
        }
    }
    /// Returns the existing department budget for this ID, or creates one. A new one is initialized, inserted into the map, given its department ID, and set to 100% funding (with the second argument 0). Its ID is added to the group's set, the department is assigned to the group, and the group-changed notification runs.
    fn create_department_budget(&self, department_id: u32, group_id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        if let Some(d) = self.departments.borrow().get(&department_id) {
            return Some(d.clone());
        }
        let d = DepartmentBudget::new();
        d.init();
        let di: Rc<dyn DepartmentBudgetInterface> = d.clone();
        self.departments.borrow_mut().insert(department_id, di.clone());
        d.set_department_id(department_id);
        di.set_funding_percentage(&PERCENTAGE_ONE_HUNDRED, 0);
        self.get_budget_group(group_id, |g| {
            g.departments.insert(department_id);
        });
        di.set_budget_group(group_id);
        self.do_budget_group_changed(group_id);
        Some(di)
    }
    /// Removes the ID from the group's department set and runs the group-changed notification. Then removes the department from the map, shuts it down, and releases it. Returns false if there is no such department.
    fn remove_department_budget(&self, department_id: u32) -> bool {
        let Some(d) = self.departments.borrow().get(&department_id).cloned() else { return false };
        let group = d.get_budget_group().cast_unsigned();
        let changed = {
            let mut groups_st = self.st.borrow_mut();
            let groups = &mut groups_st.groups;
            match groups.get_mut(&group) {
                Some(g) => {
                    g.departments.remove(&department_id);
                    Some(g.id)
                }
                None => None,
            }
        };
        if let Some(gid) = changed {
            self.do_budget_group_changed(gid);
        }
        self.departments.borrow_mut().remove(&department_id);
        // Shutdown is not a trait method. The concrete department budget is found first by its class ID.
        if let Some(c) = DepartmentBudget::concrete_of(&d) {
            c.shutdown();
        }
        true
    }
    /// Returns the department from the map, or none.
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.departments.borrow().get(&id).cloned()
    }
    /// Searches in map order for the first department whose lowercase name starts with the lowercase search text. An empty text matches the first department.
    fn get_department_budget_by_name(&self, search_text: &EngineString) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        let mut needle = EngineString::from_str(search_text.as_str());
        needle.make_lower();
        for d in self.department_list() {
            let mut name = EngineString::new();
            d.get_department_name(&mut name);
            name.make_lower();
            let n = needle.as_str().as_bytes();
            if n.is_empty() || name.as_str().as_bytes().starts_with(n) {
                return Some(d);
            }
        }
        None
    }
    /// Clears the output list, reserves space, and copies the id, name and totals of each group, in map order.
    fn get_all_groups(&self, out_group_infos: &mut Vec<BudgetSimulator_BudgetGroupInfo>) {
        out_group_infos.clear();
        let groups_st = self.st.borrow();
        let groups = &groups_st.groups;
        out_group_infos.reserve(groups.len());
        for g in groups.values() {
            out_group_infos.push(BudgetSimulator_BudgetGroupInfo {
                id: g.id,
                _pad: 0,
                name: EngineString::from_str(g.name.as_str()),
                total_expenses: g.total_expenses,
                total_income: g.total_income,
            });
        }
    }
    /// Looks up the budget group, creating it if it is missing, and copies the given text into it.
    fn set_group_name(&self, group_id: u32, name: &mut EngineString) {
        let s = EngineString::from_str(name.as_str());
        self.get_budget_group(group_id, |g| g.name = s);
    }
    /// Clears the output list. For an existing group, reserves space and pushes a reference to each of the group's departments that is present in the department map.
    fn get_department_budgets_in_group(
        &self,
        group_id: u32,
        out_department_budgets: &mut Vec<Rc<dyn DepartmentBudgetInterface>>,
    ) {
        out_department_budgets.clear();
        let ids: Vec<u32> = match self.st.borrow().groups.get(&group_id) {
            Some(g) => g.departments.iter().copied().collect(),
            None => return,
        };
        out_department_budgets.reserve(ids.len());
        for id in ids {
            if let Some(d) = self.departments.borrow().get(&id) {
                out_department_budgets.push(d.clone());
            }
        }
    }
    /// Does nothing if the department is `None`. Otherwise notifies the budget group that its funding need has changed.
    fn needed_funding_changed(&self, department_budget: Option<&Rc<dyn DepartmentBudgetInterface>>) {
        let Some(d) = department_budget else { return };
        let g = d.get_budget_group().cast_unsigned();
        self.do_budget_group_changed(g);
    }
    /// Same behaviour as `needed_funding_changed`: does nothing for `None`, otherwise notifies the budget group of the change.
    fn funding_percentage_changed(&self, department_budget: Option<&Rc<dyn DepartmentBudgetInterface>>) {
        let Some(d) = department_budget else { return };
        let g = d.get_budget_group().cast_unsigned();
        self.do_budget_group_changed(g);
    }
    /// Always returns 0.
    fn get_funding(&self, _a0: Option<&Rc<dyn DepartmentBudgetInterface>>) -> i32 {
        0
    }
    /// Always returns 0.
    fn get_funding_by_id(&self, _a0: u32) -> i32 {
        0
    }
    /// Returns the tax rate for the index when the index is at most 11; otherwise returns 0.
    fn get_tax_rate(&self, tax_type: i32) -> f32 {
        if tax_type <= 11 { self.st.borrow().taxes[tax_type.wrap::<usize>()].rate } else { 0.0 }
    }
    /// Stores the tax rate only when the index is at most 11.
    fn set_tax_rate(&self, tax_type: i32, rate: f32) {
        if tax_type <= 11 {
            self.st.borrow_mut().taxes[tax_type.wrap::<usize>()].rate = rate;
        }
    }
    /// Returns the weighted assessed tax value for the index when it is at most 11; otherwise returns 0.
    fn get_weighted_assessed_tax_value(&self, tax_type: i32) -> i64 {
        if tax_type <= 11 { self.st.borrow().taxes[tax_type.wrap::<usize>()].taxable_value } else { 0 }
    }
    /// Returns the stored bond increment.
    fn get_bond_increment(&self) -> i64 {
        self.bond_increment()
    }
    /// Issues a bond for the requested amount. The amount is rounded down to a multiple of the bond increment, or set to one increment if that rounded 32-bit value is zero. It is then capped by the current bond limit and by the current borrowing limit.
    /// Maturity is today plus the loan term in months. The bond is appended to the list, a bond message is posted, total borrowed is increased, and the funds are deposited.
    fn issue_bond(&self, requested_amount: u32) -> bool {
        if requested_amount == 0 || self.outstanding_bonds() >= self.current_max_outstanding_bonds_limit() {
            return false;
        }
        let inc = self.bond_increment();
        // The quotient and the result are both truncated to 32 bits. A zero increment leaves nothing
        // to round to, so the requested amount is used as it is.
        let prod = if inc == 0 {
            u64::from(requested_amount)
        } else {
            let q = i64::from(requested_amount) / inc;
            let prod = u64::from(q.trunc::<u32>()).wrapping_mul(inc.cast_unsigned());
            if prod.trunc::<u32>() == 0 { inc.cast_unsigned() } else { prod }
        };
        let amount = i64::from(prod.trunc::<u32>());
        if amount > self.current_bond_limit() {
            return false;
        }
        if self.total_borrowed().wrapping_add(amount) > self.get_current_borrowing_limit() {
            return false;
        }
        let full = i64::from(self.get_full_cost_of_loan(amount).trunc::<i32>());
        let monthly = self.get_monthly_payment_for_loan(amount);
        let (mut year, mut month) = (0i32, 0i32);
        ctx().simulator().get_sim_date_fields(Some(&mut year), Some(&mut month), None, None, None);
        let lt = self.loan_time_in_months().cast_unsigned();
        let years = lt / 12;
        let rest = lt.wrapping_sub(years.wrapping_mul(12)).cast_signed();
        let m = month.wrapping_add(rest);
        let due_month = if m <= 12 { m } else { m.wrapping_sub(12) };
        let due_year = i32::from(m > 12).wrapping_add(year.wrapping_add(years.cast_signed()));
        self.set_outstanding_bonds(self.outstanding_bonds().wrapping_add(1));
        self.st.borrow_mut().bonds.push(Bond {
            due_month,
            due_year,
            amount,
            full_cost: full,
            remaining_cost: full,
            total_paid: 0,
            monthly_payment: monthly,
            balance: amount,
        });
        self.post_bond_message(BOND_MSG_ISSUED);
        self.set_total_borrowed(self.total_borrowed().wrapping_add(amount));
        self.deposit_funds(amount);
        true
    }
    /// Returns the total amount borrowed.
    fn get_total_borrowed(&self) -> i64 {
        self.total_borrowed()
    }
    /// Returns the current borrowing limit: the current bond limit multiplied by the maximum-outstanding-bonds limit.
    fn get_current_borrowing_limit(&self) -> i64 {
        self.current_bond_limit().wrapping_mul(i64::from(self.current_max_outstanding_bonds_limit()))
    }
    /// Returns the current bond limit.
    fn get_current_bond_limit(&self) -> i64 {
        self.current_bond_limit()
    }
    /// Returns the maximum-outstanding-bonds limit, keeping its sign.
    fn get_current_max_outstanding_bonds_limit(&self) -> i64 {
        i64::from(self.current_max_outstanding_bonds_limit())
    }
    /// Returns the sum of the monthly payments of all bonds.
    fn get_total_monthly_bond_payments(&self) -> i64 {
        self.st.borrow().bonds.iter().fold(0i64, |s, b| s.wrapping_add(b.monthly_payment))
    }
    /// Clears the output list. For each bond, fills in the months and years until maturity, value, balance and payment, reading the simulation date once per bond.
    fn get_all_loans(&self, out_loans: &mut Vec<BudgetSimulator_LoanInfo>) {
        out_loans.clear();
        let bonds = self.st.borrow().bonds.clone();
        for b in &bonds {
            let (mut year, mut month) = (0i32, 0i32);
            ctx().simulator().get_sim_date_fields(Some(&mut year), Some(&mut month), None, None, None);
            let month_diff = b.due_month.wrapping_sub(month);
            let months_left = if month_diff >= 0 { month_diff } else { month_diff.wrapping_add(12) };
            let years_left = b.due_year.wrapping_sub(year).wrapping_add(month_diff >> 31);
            out_loans.push(BudgetSimulator_LoanInfo {
                months_left,
                years_left,
                amount: b.amount,
                amount_copy: b.balance,
                monthly_payment: b.monthly_payment,
            });
        }
    }
    /// Returns the loan term in months.
    fn get_loan_time_in_months(&self) -> i32 {
        self.loan_time_in_months()
    }
    /// Computes the monthly payment for a loan amount with the standard amortisation formula. The monthly rate is the annual rate divided by 12, and the result is `amount * r / (1 - (1 + r)^-months)`, computed in double precision and truncated.
    /// Uses the x86 libm-compatible `pow` so that results match x86 floating-point output.
    fn get_monthly_payment_for_loan(&self, loan_amount: i64) -> i64 {
        let r = f64::from(self.bond_annual_interest()) / 12.0;
        let numerator = (loan_amount.to_f64_lossy()) * r;
        let discount_factor = framework::x86_libm::pow(r + 1.0, -f64::from(self.loan_time_in_months().cast_unsigned()));
        cvttsd2si64(numerator / (1.0 - discount_factor))
    }
    /// Returns the full cost of a loan: the monthly payment times the loan term in months.
    fn get_full_cost_of_loan(&self, loan_amount: i64) -> i64 {
        self.get_monthly_payment_for_loan(loan_amount)
            .wrapping_mul(i64::from(self.loan_time_in_months().cast_unsigned()))
    }
    /// Fills the output with the budget items of the holder's parallel property vectors. Returns false when there are no departments.
    /// For each item, takes the department, line, purpose and cost (0 when the vector is shorter than the index), plus the index and local funding. Local funding is the stored percentage, or 100.0 if absent, multiplied by 0.01.
    fn get_budget_item_info(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        out_budget_items: &mut Vec<BudgetSimulator_BudgetItem>,
    ) -> bool {
        let h = property_holder.expect("cISCPropertyHolder null (the original crashes)");
        let (mut dep, mut line, mut purpose, mut cost, mut local) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        if !prop_u32s(&**h, PROP_BUDGET_ITEM_DEPARTMENT, &mut dep) {
            return false;
        }
        prop_u32s(&**h, PROP_BUDGET_ITEM_LINE, &mut line);
        prop_u32s(&**h, PROP_BUDGET_ITEM_PURPOSE, &mut purpose);
        prop_i64s(&**h, PROP_BUDGET_ITEM_COST, &mut cost);
        prop_f32s(&**h, PROP_BUDGET_ITEM_LOCAL_FUNDING, &mut local);
        let n = dep.len().trunc::<i32>();
        if n == 0 {
            return false;
        }
        out_budget_items.clear();
        out_budget_items.resize(n.wrap::<usize>(), BudgetSimulator_BudgetItem::default());
        for i in 0..n.wrap::<usize>() {
            let it = &mut out_budget_items[i];
            it.department_id = dep[i];
            it.line_item_id = if line.len() > i { line[i] } else { 0 };
            it.purpose = if purpose.len() > i { purpose[i] } else { 0 };
            it.cost = if cost.len() > i { cost[i] } else { 0 };
            it.index = i.trunc::<u32>();
            let pct = if local.len() > i { local[i] } else { 100.0f32 };
            it.local_funding = pct * 0.01f32;
        }
        true
    }
    /// Returns the first budget item with the given purpose, found through the budget item info lookup.
    fn get_budget_item_for_purpose(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        out_budget_item: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        let mut v = Vec::new();
        if !self.get_budget_item_info(property_holder, &mut v) {
            return false;
        }
        for it in &v {
            if it.purpose == purpose {
                *out_budget_item = *it;
                return true;
            }
        }
        false
    }
    /// Sets the line at the given index in the holder's line property vector, then re-adds the property as empty and writes the vector back.
    fn change_budget_item_line(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        index: i32,
        line: u32,
    ) {
        let h = property_holder.expect("cISCPropertyHolder null (the original crashes)");
        let mut v = Vec::new();
        prop_u32s(&**h, PROP_BUDGET_ITEM_LINE, &mut v);
        let i = i64::from(index).cast_unsigned();
        if (v.len() as u64) > i {
            v[i.wrap::<usize>()] = line;
            add_empty_property(&**h, PROP_BUDGET_ITEM_LINE);
            ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&**h, PROP_BUDGET_ITEM_LINE, &v);
        }
    }
    /// Same as `change_budget_item_line`, but for the cost vector, which holds 64-bit signed values.
    fn change_budget_item_cost(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        index: i32,
        cost: i64,
    ) {
        let h = property_holder.expect("cISCPropertyHolder null (the original crashes)");
        let mut v = Vec::new();
        prop_i64s(&**h, PROP_BUDGET_ITEM_COST, &mut v);
        let i = i64::from(index).cast_unsigned();
        if (v.len() as u64) > i {
            v[i.wrap::<usize>()] = cost;
            add_empty_property(&**h, PROP_BUDGET_ITEM_COST);
            ::av_lib::property::PropertyHelp::set_property_value_sint64_array(&**h, PROP_BUDGET_ITEM_COST, &v);
        }
    }
    /// Grows the local-funding float vector with zeros up to the index, sets the entry to the percentage times 100, and writes the vector back to the holder.
    fn change_budget_item_local_funding(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        index: i32,
        percentage: &Percentage,
    ) {
        let h = property_holder.expect("cISCPropertyHolder null (the original crashes)");
        let mut v = Vec::new();
        prop_f32s(&**h, PROP_BUDGET_ITEM_LOCAL_FUNDING, &mut v);
        if (i64::from(index).cast_unsigned()) >= v.len() as u64 {
            v.resize(i64::from(index.wrapping_add(1)).wrap::<usize>(), 0.0);
        }
        v[index.wrap::<usize>()] = percentage.0 * 100.0f32;
        add_empty_property(&**h, PROP_BUDGET_ITEM_LOCAL_FUNDING);
        ::av_lib::property::PropertyHelp::set_property_value_float32_array(&**h, PROP_BUDGET_ITEM_LOCAL_FUNDING, &v);
    }
    /// Looks up the budget item at the index and adds its cost to full expenses, using the item's department and line.
    fn add_budget_item_to_budget(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, index: i32) {
        let mut v = Vec::new();
        let ok = self.get_budget_item_info(property_holder, &mut v);
        let i = i64::from(index).cast_unsigned();
        if ok && (v.len() as u64) > i {
            let it = v[i.wrap::<usize>()];
            if let Some(d) = self.get_department_budget(it.department_id)
                && let Some(li) = d.get_line_item(it.line_item_id)
            {
                li.add_to_full_expenses(it.cost);
            }
        }
    }
    /// Same as `add_budget_item_to_budget`, but subtracts the cost instead of adding it.
    fn remove_budget_item_from_budget(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, index: i32) {
        let mut v = Vec::new();
        let ok = self.get_budget_item_info(property_holder, &mut v);
        let i = i64::from(index).cast_unsigned();
        if ok && (v.len() as u64) > i {
            let it = v[i.wrap::<usize>()];
            if let Some(d) = self.get_department_budget(it.department_id)
                && let Some(li) = d.get_line_item(it.line_item_id)
            {
                li.add_to_full_expenses(it.cost.wrapping_neg());
            }
        }
    }
    /// Returns the line item of the budget item's department, or `None`.
    fn get_line_item_from_budget_item(
        &self,
        budget_item: &mut BudgetSimulator_BudgetItem,
    ) -> Option<Rc<dyn LineItemInterface>> {
        let d = self.get_department_budget(budget_item.department_id)?;
        d.get_line_item(budget_item.line_item_id)
    }
    /// Copies each of the five budget item properties present on the source to the destination, in order. For each one, adds an empty property and then sets its value.
    fn copy_budget_item_properties(
        &self,
        source_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        destination_holder: Option<&Rc<dyn PropertyHolderInterface>>,
    ) {
        let src = source_holder.expect("cISCPropertyHolder null (the original crashes)");
        let dst = destination_holder.expect("cISCPropertyHolder null (the original crashes)");
        for id in [PROP_BUDGET_ITEM_DEPARTMENT, PROP_BUDGET_ITEM_LINE, PROP_BUDGET_ITEM_PURPOSE] {
            let mut v = Vec::new();
            if prop_u32s(&**src, id, &mut v) {
                add_empty_property(&**dst, id);
                ::av_lib::property::PropertyHelp::set_property_value_uint32_array(&**dst, id, &v);
            }
        }
        let mut c = Vec::new();
        if prop_i64s(&**src, PROP_BUDGET_ITEM_COST, &mut c) {
            add_empty_property(&**dst, PROP_BUDGET_ITEM_COST);
            ::av_lib::property::PropertyHelp::set_property_value_sint64_array(&**dst, PROP_BUDGET_ITEM_COST, &c);
        }
        let mut f = Vec::new();
        if prop_f32s(&**src, PROP_BUDGET_ITEM_LOCAL_FUNDING, &mut f) {
            add_empty_property(&**dst, PROP_BUDGET_ITEM_LOCAL_FUNDING);
            ::av_lib::property::PropertyHelp::set_property_value_float32_array(
                &**dst,
                PROP_BUDGET_ITEM_LOCAL_FUNDING,
                &f,
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Ficha R-O0-12
// ---------------------------------------------------------------------------------------------

// Frees the simulator's vectors, including the tax response-curve vectors, clears the bond list, and drops both maps. The fields are dropped automatically.

/// The context stored with the simulator's GDR entries: the simulator's address (`Rc::as_ptr`), supplied by whoever registers the entry during init.
///
/// The registry hands the context back as an untyped pointer, so this is the one place it is turned into a
/// reference again.
fn budget_from_context<'a>(p: *mut std::ffi::c_void) -> &'a BudgetSimulator {
    // SAFETY: both handlers call this only with a non-null context that `init` registered with the
    // simulator's own address, and `shutdown` removes the entries before the simulator dies, so the pointee
    // is alive for the duration of the call.
    unsafe { &*p.cast::<BudgetSimulator>() }
}

/// Static handler for the funds entry. With no context it returns true.
/// When reading, writes the total funds into the output variant as a sint64. When writing, reads a sint64 from the variant (defaulting to 0) and sets the total funds. Returns true.
pub fn s_exchange_funds(
    entry_data: *mut std::ffi::c_void,
    funds_variant: &dyn VariantInterface,
    set: bool,
    gdr: &dyn GameDataRegistryInterface,
) -> bool {
    let id = gdr.get_entry_id_value(entry_data);
    let ctx = gdr.get_entry_context(id);
    if ctx.is_null() {
        return true;
    }
    let sim = budget_from_context(ctx);
    let mut v: i64 = 0;
    if !set {
        v = sim.get_total_funds();
        funds_variant.set_val_sint64(v);
        return true;
    }
    funds_variant.get_val_sint64(&mut v);
    sim.set_total_funds(v);
    true
}

/// Static handler for the deposit command. Without parameter 0 it returns true. Otherwise it reads parameter 0 as a sint64 (defaulting to 0) and deposits it, then returns true.
/// The entry's context is used without a null check.
pub fn s_deposit_funds(
    entry_data: *mut std::ffi::c_void,
    params: &dyn CommandParameterSetInterface,
    _results: Option<&dyn CommandParameterSetInterface>,
    gdr: &dyn GameDataRegistryInterface,
) -> bool {
    let id = gdr.get_entry_id_value(entry_data);
    let ctx = gdr.get_entry_context(id);
    let Some(p) = params.get_parameter(0) else { return true };
    let mut v: i64 = 0;
    p.get_val_sint64(&mut v);
    assert!(!ctx.is_null(), "GDR context null (the original crashes)");
    let sim = budget_from_context(ctx);
    sim.deposit_funds(v);
    true
}

/// The tax type of a purpose and wealth; -1 (no tax) outside the table.
fn tax_type_of(purpose: usize, wealth: i64) -> i32 {
    let row = TAX_TYPE_BY_PURPOSE_AND_WEALTH.get(purpose);
    row.zip(usize::try_from(wealth).ok()).and_then(|(row, w)| row.get(w)).map_or(-1, |&ty| i32::from(ty))
}

/// The factor for a lot `difference` wealth levels below its building's: the nearest entry of the table, or 1 with
/// an empty one.
fn wealth_factor(table: &[f32], difference: i64) -> f32 {
    let i = usize::try_from(difference.max(0)).unwrap_or(usize::MAX);
    table.get(i).or_else(|| table.last()).copied().unwrap_or(1.0)
}

/// This exists only in Avenue: the most ledger transactions waiting for one monthly pass.
pub const MAX_PENDING_LEDGER: usize = 4096;

/// The version byte of the ledger record ([`BudgetSimulator::ledger_record`]).
const LEDGER_RECORD_VERSION: u8 = 1;

/// This exists only in Avenue: the mods' balanced ledger (`avenue_mod_api::ledger`). A transaction waits here from
/// the command until the next monthly pass, which applies the city's side of it once (income when positive, expense
/// otherwise) and adds it to the year to date of its (mod, line). The year to date is cleared with the budget's own
/// at the turn of the year.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModLedger {
    /// The city's side of each transaction waiting for the monthly pass: (mod, line, amount), in posting order.
    pub pending: Vec<(String, String, i64)>,
    /// The city's side of the year's applied transactions, by (mod, line).
    pub year_to_date: BTreeMap<(String, String), i64>,
}

thread_local! {
    /// The ledger record of the save being loaded, until its budget simulator is read ([`stash_ledger_record`]).
    static STASHED_LEDGER: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// This exists only in Avenue: hands the ledger record of the save being loaded (`None` for a save without one) to
/// the budget simulator that save reads next, which takes it in [`BudgetSimulator::read_checked`].
pub fn stash_ledger_record(record: Option<Vec<u8>>) {
    STASHED_LEDGER.set(record);
}

/// Lines as the record and the query carry them: (mod, line, amount).
fn ledger_lines_of<'a>(
    lines: impl Iterator<Item = (&'a String, &'a String, i64)>,
) -> Vec<avenue_mod_api::ledger::LedgerLine> {
    lines
        .map(|(owner, line, year_to_date)| avenue_mod_api::ledger::LedgerLine {
            owner: owner.clone(),
            line: line.clone(),
            year_to_date,
        })
        .collect()
}

impl BudgetSimulator {
    /// This exists only in Avenue: queues `transaction` of the mod `owner` for the next monthly pass.
    ///
    /// # Errors
    /// The transaction's own refusal ([`avenue_mod_api::ledger::LedgerTransaction::check`]), or a full queue.
    pub fn post_ledger(
        &self,
        owner: &str,
        transaction: &avenue_mod_api::ledger::LedgerTransaction,
    ) -> Result<(), String> {
        transaction.check()?;
        let mut ledger = self.ledger.borrow_mut();
        if ledger.pending.len() >= MAX_PENDING_LEDGER {
            return Err(format!("{MAX_PENDING_LEDGER} ledger transactions are already waiting for the month"));
        }
        ledger.pending.push((owner.to_owned(), transaction.line.clone(), transaction.city_amount()));
        Ok(())
    }

    /// Applies the waiting ledger transactions once: their year to date grows by the city's side of each, and the
    /// month gains it as (income, expense). (0, 0) when none waits.
    fn apply_ledger(&self) -> (i64, i64) {
        let mut ledger = self.ledger.borrow_mut();
        let (mut income, mut expense) = (0i64, 0i64);
        let ModLedger { pending, year_to_date } = &mut *ledger;
        for (owner, line, amount) in pending.drain(..) {
            let total = year_to_date.entry((owner, line)).or_insert(0);
            *total = total.wrapping_add(amount);
            if amount > 0 {
                income = income.wrapping_add(amount);
            } else {
                expense = expense.wrapping_sub(amount);
            }
        }
        (income, expense)
    }

    /// This exists only in Avenue: every ledger line with its year to date, by mod then line.
    #[must_use]
    pub fn ledger_lines(&self) -> Vec<avenue_mod_api::ledger::LedgerLine> {
        ledger_lines_of(self.ledger.borrow().year_to_date.iter().map(|((owner, line), ytd)| (owner, line, *ytd)))
    }

    /// This exists only in Avenue: the bytes of the `avenue.ledger` record (a version byte, the year-to-date lines,
    /// then the waiting transactions as lines); `None` when the ledger holds nothing, so a city no mod posted to
    /// saves no record.
    #[must_use]
    pub fn ledger_record(&self) -> Option<Vec<u8>> {
        use avenue_mod_api::wire::Wire as _;
        let ledger = self.ledger.borrow();
        if ledger.pending.is_empty() && ledger.year_to_date.is_empty() {
            return None;
        }
        let mut bytes = vec![LEDGER_RECORD_VERSION];
        ledger_lines_of(ledger.year_to_date.iter().map(|((owner, line), ytd)| (owner, line, *ytd))).encode(&mut bytes);
        ledger_lines_of(ledger.pending.iter().map(|(owner, line, amount)| (owner, line, *amount))).encode(&mut bytes);
        Some(bytes)
    }

    /// This exists only in Avenue: sets the ledger to the one `record` holds ([`Self::ledger_record`]); empty for
    /// no record, and for a record that does not read (reported on stderr).
    pub fn restore_ledger(&self, record: Option<&[u8]>) {
        let restored = record.map_or(Ok(ModLedger::default()), decode_ledger_record);
        *self.ledger.borrow_mut() = restored.unwrap_or_else(|why| {
            framework::av_error!("budget", "the mod ledger record was not read: {why}");
            ModLedger::default()
        });
    }
}

/// The ledger of an `avenue.ledger` record.
fn decode_ledger_record(record: &[u8]) -> Result<ModLedger, String> {
    use avenue_mod_api::ledger::LedgerLine;
    use avenue_mod_api::wire::Wire as _;
    let (&version, mut rest) = record.split_first().ok_or("the record is empty")?;
    if version != LEDGER_RECORD_VERSION {
        return Err(format!("version {version} is not {LEDGER_RECORD_VERSION}"));
    }
    let year: Vec<LedgerLine> = Vec::decode(&mut rest).map_err(|e| e.to_string())?;
    let pending: Vec<LedgerLine> = Vec::decode(&mut rest).map_err(|e| e.to_string())?;
    if !rest.is_empty() || pending.len() > MAX_PENDING_LEDGER {
        return Err("the record has trailing bytes or too many transactions".to_owned());
    }
    Ok(ModLedger {
        pending: pending.into_iter().map(|l| (l.owner, l.line, l.year_to_date)).collect(),
        year_to_date: year.into_iter().map(|l| ((l.owner, l.line), l.year_to_date)).collect(),
    })
}

#[cfg(test)]
mod tests_ledger;

#[cfg(test)]
mod tests_tax_bounds {
    use super::*;

    #[test]
    fn purposes_and_wealth_outside_the_table_pay_no_tax() {
        assert_eq!(tax_type_of(1, 2), 1);
        assert_eq!(tax_type_of(9, 1), -1);
        assert_eq!(tax_type_of(1, 4), -1);
        assert_eq!(tax_type_of(1, -1), -1);
    }

    #[test]
    fn wealth_differences_outside_the_factors_take_the_nearest() {
        let table = [1.0, 0.5];
        assert_eq!(wealth_factor(&table, 1), 0.5);
        assert_eq!(wealth_factor(&table, -2), 1.0);
        assert_eq!(wealth_factor(&table, 2), 0.5);
        assert_eq!(wealth_factor(&[], 0), 1.0);
    }
}

#[cfg(test)]
mod tests_compute_tax;

#[cfg(test)]
mod tests_funds;

#[cfg(test)]
mod tests_month_end;

#[cfg(test)]
mod tests_tax_sum;

#[cfg(test)]
mod tests_mod_recalc;

#[cfg(test)]
mod tests_bond_increment {
    use super::*;
    use av_testkit::{FakeSimulator, World};

    /// A tuning that sets the bond increment to zero must not divide by zero: the requested
    /// amount is then issued without rounding.
    #[test]
    fn zero_bond_increment_issues_the_requested_amount() {
        let _w = World::builder().bus().simulator(Rc::new(FakeSimulator::default())).build();
        let sim = BudgetSimulator::new();
        sim.set_bond_increment(0);
        sim.set_current_bond_limit(10_000);
        sim.set_current_max_outstanding_bonds_limit(5);
        sim.set_loan_time_in_months(120);
        assert!(sim.issue_bond(1500));
        assert_eq!(sim.get_total_borrowed(), 1500);
        assert!(!sim.issue_bond(20_000), "the per-bond limit still applies");
    }
}

#[cfg(test)]
mod tests_min_amount {
    use super::*;
    use av_testkit::{FakeSimulator, World};

    /// Depositing or withdrawing `i64::MIN` must return instead of recursing between the two calls.
    #[test]
    fn i64_min_amount_does_not_recurse() {
        let _w = World::builder().bus().simulator(Rc::new(FakeSimulator::default())).build();
        let sim = BudgetSimulator::new();
        sim.st.borrow_mut().total_funds = 0;
        assert!(!sim.deposit_funds(i64::MIN), "a withdrawal of i64::MAX from an empty treasury is refused");
        let _ = sim.withdraw_funds(i64::MIN);
    }
}

#[cfg(test)]
mod tests_plain_state {
    use super::*;
    use av_testkit::RamSegment;

    const KEY: (u32, u32, u32) = (0xe990_be01, 0, 1);

    fn assert_send_sync<T: Send + Sync>() {}

    /// Behaviour: the simulation state holds no `Cell`, `RefCell` or COM pointer. Why: the shell keeps all of it
    /// behind one cell, so the state can move between threads and be compared as plain data.
    #[test]
    fn budget_state_is_send_and_sync() {
        assert_send_sync::<BudgetState>();
    }

    fn sample() -> Rc<BudgetSimulator> {
        let s = BudgetSimulator::new();
        s.st.borrow_mut().total_funds = 123_456;
        s.set_total_funds_copy(123_000);
        s.set_total_borrowed(50_000);
        s.set_tax_income(777);
        s.set_tax_ytd(5);
        s.set_bond_payments_ytd(9);
        s.set_total_monthly_income(11);
        s.set_total_yearly_expense(12);
        s.st.borrow_mut().taxes[3].rate = 0.09;
        s.st.borrow_mut().taxes[3].monthly[2] = 42;
        s.st.borrow_mut().expense_history[4] = -8;
        s.st.borrow_mut().bonds.push(Bond {
            due_month: 3,
            due_year: 2030,
            amount: 10_000,
            full_cost: 12_000,
            remaining_cost: 11_000,
            total_paid: 1_000,
            monthly_payment: 100,
            balance: 9_900,
        });
        s
    }

    fn written() -> (Rc<RamSegment>, Vec<u8>) {
        let seg = RamSegment::new();
        assert!(seg.write(&*sample(), KEY.0, KEY.1, KEY.2));
        let record = seg.record(KEY.0, KEY.1, KEY.2).expect("the simulator record");
        (seg, record)
    }

    /// Reads a record through `read_checked` and keeps the typed result.
    struct Probe {
        sim: Rc<BudgetSimulator>,
        result: RefCell<Option<Result<(), LoadError>>>,
    }
    impl Object for Probe {}
    impl Serializable for Probe {
        fn write(&self, _s: &dyn OStream) -> bool {
            false
        }
        fn read(&self, s: &dyn IStream) -> bool {
            let r = self.sim.read_checked(s);
            let ok = r.is_ok();
            *self.result.borrow_mut() = Some(r);
            ok
        }
        fn get_gzclsid(&self) -> u32 {
            self.sim.get_gzclsid()
        }
    }

    fn probe(seg: &RamSegment, record: Vec<u8>) -> Result<(), LoadError> {
        seg.set_record(KEY.0, KEY.1, KEY.2, record);
        let p = Probe { sim: BudgetSimulator::new(), result: RefCell::new(None) };
        seg.read(&p, KEY.0, KEY.1, KEY.2);
        p.result.borrow_mut().take().expect("the probe was read")
    }

    /// Behaviour: a record older than version 4 is refused with the version it carries.
    /// Why: the original returns false before it reads anything else.
    #[test]
    fn old_version_is_a_typed_error() {
        let (seg, _) = written();
        assert_eq!(
            probe(&seg, 3u16.to_le_bytes().to_vec()),
            Err(LoadError::UnsupportedVersion { expected: 4, got: 3 })
        );
    }

    /// Behaviour: a department count above the limit is refused and reported with the count.
    /// Why: the original returns false for it instead of reading that many departments.
    #[test]
    fn oversized_department_count_is_a_typed_error() {
        let (seg, mut record) = written();
        // 2 bytes of version, then four 8-byte values, then the department count.
        record[34..38].copy_from_slice(&70_000u32.to_le_bytes());
        assert_eq!(probe(&seg, record), Err(LoadError::CountExceedsLimit { count: 70_000, max: MAX_SAVED_COUNT }));
    }

    /// Behaviour: a record cut short at any byte fails to load and never panics.
    /// Why: the original Read returns false when the stream cannot supply what the record announces.
    #[test]
    fn every_truncated_record_fails_without_panic() {
        let (seg, record) = written();
        for cut in 0..record.len() {
            let r = probe(&seg, record[..cut].to_vec());
            assert!(r.is_err(), "a record cut at {cut} of {} bytes must not load", record.len());
        }
        assert_eq!(probe(&seg, record), Ok(()));
    }

    /// Behaviour: writing a loaded simulator reproduces the bytes it was loaded from, and the plain fields
    /// come back as written. Why: the save format must stay identical to the original's whatever the layout.
    #[test]
    fn save_load_save_is_byte_identical() {
        let (seg, record) = written();
        let loaded = BudgetSimulator::new();
        assert!(seg.read(&*loaded, KEY.0, KEY.1, KEY.2));
        assert_eq!((loaded.total_funds(), loaded.total_borrowed(), loaded.tax_income()), (123_456, 50_000, 777));
        assert_eq!(loaded.st.borrow().taxes[3].monthly[2], 42);
        assert_eq!(loaded.st.borrow().bonds.len(), 1);
        let again = RamSegment::new();
        assert!(again.write(&*loaded, KEY.0, KEY.1, KEY.2));
        assert_eq!(again.record(KEY.0, KEY.1, KEY.2).unwrap(), record);
    }

    /// Behaviour: the getters and setters of the plain fields all act on the one shared state.
    #[test]
    fn accessors_share_the_single_state() {
        let s = BudgetSimulator::new();
        s.set_ytd_income(7);
        assert_eq!(s.st.borrow().ytd_income, 7);
        s.st.borrow_mut().ytd_income = 9;
        assert_eq!(s.ytd_income(), 9);
    }
}
