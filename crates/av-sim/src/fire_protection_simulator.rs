//! Fields follow the layout of a derived simulator on top of the base: the base comes first, followed by the random source, city, budget data, station list, coverage values, strike state and fire-plane dispatch source.
//! The derived class implements the base's pure slots through [`ProtectionSimulatorHost`] and registers itself in `base.host` in the constructor.
//! Reference counting: as in the base, the flammability simulator and budget are held as `Rc` without mirroring AddRef/Release. The exception is the fire-plane dispatch source created here: it gains a reference in Init and is released in Shutdown, Read and the destructor, because its release is what performs the shutdown.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::property::PropertyHelp;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Ext, MessageTarget2Interface, TargetRef};

use crate::fire_plane_dispatch_source::FirePlaneDispatchSource;
use crate::protection_simulator::{ProtectionEffect, ProtectionSimulator, ProtectionSimulatorHost};

pub const FIRE_PROTECTION_SIMULATOR_CLSID: u32 = 0x2990_c05a;
/// Queries for `MessageTarget2Interface`, returning the message-target sub-object embedded in the base.
#[allow(dead_code, reason = "kept to document the value; Avenue resolves it through its own types")]
const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Budget purpose assigned to the stations, set during Init.
pub const K_BUDGET_PURPOSE: u32 = 0xea56_7bc3;
/// CreateDepartmentBudget(0x28f55a9f, 0x4a357b40) e SetDepartmentName(0x6a3ff01c, 0xaa4935fe) do Init.
pub const K_DEPARTMENT_ID: u32 = 0x28f5_5a9f;
pub const K_DEPARTMENT_ARG: u32 = 0x4a35_7b40;
pub const K_DEPARTMENT_NAME: (u32, u32) = (0x6a3f_f01c, 0xaa49_35fe);
/// Grids used in Init, looked up by instance ID: the adjusted grid and the unadjusted grid.
pub const K_GRID_INSTANCE_ADJUSTED: u32 = 0x49d5_b8f9;
pub const K_GRID_INSTANCE_UNADJUSTED: u32 = 0x89d5_b91a;

/// Day the station's strike started (0 = no strike): `UpdateStrikingState`, `IsStationOnStrike`.
pub const PROP_STRIKE_START_DAY: u32 = 0xeaa6_9f83;
/// Number of dispatches of the station (`GetDispatchesAtStation`, `GetTotalDispatchCount`).
pub const PROP_DISPATCH_COUNT: u32 = 0x08f5_5dc5;
/// Máscara de despachos disponíveis (`ProtectionSetStationAvailabilityFlags`).
pub const PROP_DISPATCH_MASK: u32 = 0x69b4_25de;
/// Base number of the calls.
pub const PROP_DISPATCH_BASE: u32 = 0x69b4_25dd;
/// Returns the station effect: an integer and a float radius. `IsFireStation` checks the radius.
pub const PROP_STATION_EFFECT: [u32; 3] = [0x08f5_5dc0, 0x08f5_5dc1, 0x08f5_5dc2];
/// Returns the dispatch effect: an integer and a float radius.
pub const PROP_DISPATCH_EFFECT: [u32; 3] = [0x2923_3e9a, 0x2923_3e9b, 0x2923_3e9c];

/// Resource key of the tuning exemplar read by `ReadSimulatorTunableValues`, fetched through the resource interface id below.
pub const K_TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0x68f5_524a };
const IID_ISC_RES_EXEMPLAR_QI: u32 = 0xa521_60f5;
/// Properties of the exemplar: the strike curve, the efficiency curve, maximum funding, efficiency
/// on strike, the funding that ends the strike, efficiency without road access and maximum duration.
pub const PROP_STRIKE_CURVE: u32 = 0x2923_3e98;
pub const PROP_EFFICIENCY_CURVE: u32 = 0x2923_3e8d;
pub const PROP_MAX_FUNDING: u32 = 0x2923_3e8f;
pub const PROP_STRIKE_EFFICIENCY: u32 = 0x2923_3e94;
pub const PROP_STRIKE_END_FUNDING: u32 = 0x2923_3e96;
pub const PROP_NO_ROAD_EFFICIENCY: u32 = 0x69b4_25db;
pub const PROP_MAX_STRIKE_DAYS: u32 = 0x2923_3e95;

/// Message type and data words that identify a tuning-changed message, which reloads the tuning values.
pub const MSG_TUNING_CHANGED: (u32, u32, u32) = (0xc53d_10aa, 0xe7e2_c2db, 0x68f5_524a);
/// Mensagens postadas: fim do ciclo (`ProtectionEndOfCycle`), início e fim da greve.
pub const MSG_END_OF_CYCLE: u32 = <msg::FireProtectionEndOfCycle as MessageId>::ID;
pub const MSG_BEGIN_STRIKE: u32 = <msg::FireBeginStrike as MessageId>::ID;
pub const MSG_END_STRIKE: u32 = <msg::FireEndStrike as MessageId>::ID;
/// `RecordHistoryData` of `ProtectionEndOfCycle`: covered fraction, average, average with police.
pub const HISTORY_IDS: [u32; 3] = [0x2a11_d203, 0x2a11_d204, 0xaaad_4d87];
/// Name of the occupant group that holds stations currently on strike.
pub const K_STRIKER_GROUP: &str = "striking_fire";

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_f32;

/// Reads a percentage property from a property holder through the shared property helper.
fn prop_percentage(h: &dyn PropertyHolderInterface, id: u32) -> Option<Percentage> {
    let mut out = Percentage::default();
    ::av_lib::property::PropertyHelp::get_property_value_percentage(h, id, &mut out).then_some(out)
}

/// Evaluates a response curve at the given input and returns its output value.
fn response_curve_output(curve: &ResponseCurve, input: f32) -> f32 {
    curve.get_output_value(input)
}

use framework::x86::cvttss2si as cvtt32;

use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

/// Gets the occupant's property-holder view. No null check is performed on the occupant.
fn holder_of(occ: &Rc<dyn OccupantInterface>) -> Rc<dyn PropertyHolderInterface> {
    occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)")
}

/// Casts the plane dispatch source to its concrete type so that Init and Shutdown are called directly, without going through the interface.
fn plane_concrete(src: &Rc<dyn DispatchSource>) -> Rc<FirePlaneDispatchSource> {
    FirePlaneDispatchSource::concrete_of(src)
        .expect("+0x120 is not a cSC4FirePlaneDispatchSource (the original calls the concrete method)")
}

/// Computes coverage for a station effect: `ef.fc` is the adjusted value, `f14` the unadjusted one and `pct` the requested percentage. Returns (coverage, radius).
/// The unadjusted value is converted to unsigned and multiplied by the percentage, truncated through 64 bits. Comparisons are unsigned and the fraction is computed in float.
pub fn occupant_coverage(ef: &ProtectionEffect, f14: i32, pct: f32) -> (f32, f32) {
    let radius = ef.radius;
    let fc = ef.value_c.cast_unsigned();
    let scaled = cvtt64((f14.cast_unsigned()).to_f32_lossy() * pct).trunc::<u32>();
    if fc < scaled {
        return (0.0, radius);
    }
    let d = fc - scaled;
    let f10 = ef.value_10.cast_unsigned();
    if f10 > scaled {
        return (radius, radius);
    }
    let cov = (d.to_f32_lossy()) * radius / (fc.wrapping_sub(f10).to_f32_lossy());
    (cov, radius)
}

/// The three history values written at the end of a cycle, in `HISTORY_IDS` order, each truncated to an integer: the covered fraction times 100, the average coverage, and the average of the police coverage and the covered fraction (both times 100). The police value is the police simulator's percent coverage.
pub fn end_of_cycle_history(fe0: f32, fdc: f32, police: f32) -> [i32; 3] {
    let a = fe0 * 100.0f32;
    let v = f32::midpoint(100.0f32 * police, a);
    [cvtt32(fe0 * 100.0f32), cvtt32(fdc), cvtt32(v)]
}

/// FireProtectionSimulator (sizeof 0x180).
pub struct FireProtectionSimulator {
    /// Self handle: `protection_end_of_cycle`, `as_message_target`, `as_dispatch_source` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// The base simulator this type extends.
    pub base: ProtectionSimulator,
    /// Whether Init has finished.
    pub initialized: Cell<bool>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// Set to 1 when Read runs; nothing reads it.
    pub loaded: Cell<bool>,
    /// The flammability simulator.
    pub flammability_sim: RefCell<Option<Rc<dyn FlammabilitySimulatorInterface>>>,
    /// The fire plane dispatch source, read as a dispatch source.
    pub plane_source: RefCell<Option<Rc<dyn DispatchSource>>>,
    /// Curve from funding to efficiency.
    pub efficiency_curve: RefCell<ResponseCurve>,
    /// The department's maximum funding.
    pub max_funding: Cell<Percentage>,
    /// Multiplier of the efficiency on strike.
    pub strike_efficiency: Cell<f32>,
    /// Local funding level at which the strike ends.
    pub strike_end_funding: Cell<Percentage>,
    /// Curve from funding to strike chance (0 to 100).
    pub strike_curve: RefCell<ResponseCurve>,
    /// Multiplier of the efficiency without road access.
    pub no_road_efficiency: Cell<f32>,
    /// Maximum duration of the strike, in days.
    pub max_strike_days: Cell<u32>,
}

impl FireProtectionSimulator {
    /// Constructs the simulator: the base is initialised, the counters and flags are zero, the flammability sim and plane source start empty, and both response curves start empty.
    /// Float defaults are 0.0 and 1.0 in one pair and 1.0 and 0.0 in the other.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me: &Weak<Self>| {
            let base = ProtectionSimulator::new();
            Self {
                me: me.clone(),
                base,
                initialized: Cell::new(false),
                ref_count: framework::refcount::RefCount::new(0),
                loaded: Cell::new(false),
                flammability_sim: RefCell::new(None),
                plane_source: RefCell::new(None),
                efficiency_curve: RefCell::new(ResponseCurve::new()),
                max_funding: Cell::new(Percentage(0.0)),
                strike_efficiency: Cell::new(f32::from_bits(0x3f80_0000)),
                strike_end_funding: Cell::new(Percentage(0.0)),
                strike_curve: RefCell::new(ResponseCurve::new()),
                no_road_efficiency: Cell::new(f32::from_bits(0x3f80_0000)),
                max_strike_days: Cell::new(0),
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

    /// Returns the current day number from the city's simulator date, without null checks.
    fn today(&self) -> u32 {
        let city = self.base.city.borrow().clone().expect("+0x88 null (the original crashes)");
        let sim = city.get_simulator().expect("GetSimulator null (the original crashes)");
        sim.get_sim_date().expect("GetSimDate null (the original crashes)").day_number()
    }

    /// Looks up the budget item for the occupant with the purpose of this simulator; the caller clears
    /// the item's field.
    fn budget_item(&self, occ: &Rc<dyn OccupantInterface>, item: &mut BudgetSimulator_BudgetItem) -> bool {
        let bs = self.budget_sim();
        let h = occ.as_property_holder();
        bs.get_budget_item_for_purpose(h.as_ref(), self.purpose(), item)
    }

    fn post<M: MessageId<Data = M>>(&self, msg: &M) {
        let ms2 = self.base.ms2.borrow().clone().expect("+0x90 null (the original crashes)");
        ms2.post(msg, false);
    }

    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        self.base.put_budget_purpose(K_BUDGET_PURPOSE);
        self.read_simulator_tunable_values();
        self.base.protection_init(self);
        if self.base.dept_budget.borrow().is_none() {
            let db = self
                .budget_sim()
                .create_department_budget(K_DEPARTMENT_ID, K_DEPARTMENT_ARG)
                .expect("CreateDepartmentBudget null (the original falls into AddRef)");
            *self.base.dept_budget.borrow_mut() = Some(db.clone());
            db.set_department_name(K_DEPARTMENT_NAME.0, K_DEPARTMENT_NAME.1);
            db.set_max_allowed_funding_percentage(&self.max_funding.get());
            db.create_line_item(1, true);
            let li = db.get_line_item(1).expect("GetLineItem(1) null (the original crashes)");
            li.set_display_flag(1, false);
        }
        if self.flammability_sim.borrow().is_none() {
            let f = ctx().try_flammability_sim();
            assert!(f.is_some(), "spFlammabilitySim null (the original falls into AddRef)");
            *self.flammability_sim.borrow_mut() = f;
        }
        let g = self.base.adjusted_grid.borrow().clone();
        if let Some(g) = g {
            g.set_instance_id(K_GRID_INSTANCE_ADJUSTED);
        }
        let g = self.base.unadjusted_grid.borrow().clone();
        if let Some(g) = g {
            g.set_instance_id(K_GRID_INSTANCE_UNADJUSTED);
        }
        let cur = self.plane_source.borrow().clone();
        let src = if let Some(s) = cur {
            s
        } else {
            let p = FirePlaneDispatchSource::new();
            framework::refcount::add_ref(&*p); // Adds a reference to the plane dispatch source, which is released in Shutdown.
            let p: Rc<dyn DispatchSource> = p;
            *self.plane_source.borrow_mut() = Some(p.clone());
            p
        };
        plane_concrete(&src).init();
        true
    }

    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let cur = self.plane_source.borrow().clone();
        if let Some(src) = cur {
            plane_concrete(&src).shutdown();
            let old = self.plane_source.borrow_mut().take();
            if let Some(old) = old {
                framework::refcount::release(&*old); // Releases the plane dispatch source reference taken in Init, which shuts it down.
            }
        }
        self.base.protection_shutdown(self);
        self.flammability_sim.borrow_mut().take();
        if self.base.dept_budget.borrow().is_none() {
            return true;
        }
        self.base.dept_budget.borrow_mut().take();
        true
    }

    /// Sets the defaults: tract 2 and a 50-day cycle; efficiency points (0,0), (100,100) and (120,110); maximum funding 1.2, efficiency on strike 0.5, end of strike 0.9 and no-road-access factor 0.8; strike points (0,20) and (100,100); and 60 days.
    /// Then overrides them from the tuning exemplar under `K_TUNING_KEY` when the resource manager has it.
    pub fn read_simulator_tunable_values(&self) {
        self.base.put_tract_size(2);
        self.base.put_cycle_days(50);
        let pts = [
            GridPoint { x: 0.0, y: 0.0 },
            GridPoint { x: f32::from_bits(0x42c8_0000), y: f32::from_bits(0x42c8_0000) },
            GridPoint { x: f32::from_bits(0x42f0_0000), y: f32::from_bits(0x42dc_0000) },
        ];
        self.efficiency_curve.borrow_mut().set_response_curve_data(&pts);
        self.max_funding.set(Percentage(f32::from_bits(0x3f99_999a)));
        self.strike_efficiency.set(f32::from_bits(0x3f00_0000));
        self.strike_end_funding.set(Percentage(f32::from_bits(0x3f66_6666)));
        self.no_road_efficiency.set(f32::from_bits(0x3f4c_cccd));
        let pts = [
            GridPoint { x: 0.0, y: f32::from_bits(0x41a0_0000) },
            GridPoint { x: f32::from_bits(0x42c8_0000), y: f32::from_bits(0x42c8_0000) },
        ];
        self.strike_curve.borrow_mut().set_response_curve_data(&pts);
        self.max_strike_days.set(60);
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(any) = rm.get_resource(&K_TUNING_KEY, IID_ISC_RES_EXEMPLAR_QI) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        self.strike_curve.borrow_mut().set_response_curve_data_from_key(&K_TUNING_KEY, PROP_STRIKE_CURVE);
        self.efficiency_curve.borrow_mut().set_response_curve_data_from_key(&K_TUNING_KEY, PROP_EFFICIENCY_CURVE);
        let mut p = self.max_funding.get();
        if let Some(v) = prop_percentage(&*h, PROP_MAX_FUNDING) {
            p = v;
        }
        self.max_funding.set(p);
        let mut f = self.strike_efficiency.get();
        prop_f32(&*h, PROP_STRIKE_EFFICIENCY, &mut f);
        self.strike_efficiency.set(f);
        let mut p = self.strike_end_funding.get();
        if let Some(v) = prop_percentage(&*h, PROP_STRIKE_END_FUNDING) {
            p = v;
        }
        self.strike_end_funding.set(p);
        let mut f = self.no_road_efficiency.get();
        prop_f32(&*h, PROP_NO_ROAD_EFFICIENCY, &mut f);
        self.no_road_efficiency.set(f);
        let mut i = self.max_strike_days.get().cast_signed();
        prop_i32(&*h, PROP_MAX_STRIKE_DAYS, &mut i);
        self.max_strike_days.set(i.cast_unsigned());
    }

    /// Writes version 3 as a 16-bit value, then the base, then the aircraft dispatcher as a serializable (null if there is none).
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        self.base.write(s);
        let src = self.plane_source.borrow().clone();
        write_serializable_rc(s, src.as_ref());
        !s.get_error()
    }

    /// Refuses versions above 3. Sets a flag to 1 and reads the base, failing if that fails. From version 3 on, reads the aircraft dispatcher, releasing the previous one first.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version > 3 {
            return false;
        }
        self.loaded.set(true);
        if !self.base.read(s) {
            return false;
        }
        if version >= 3 {
            let old = self.plane_source.borrow_mut().take();
            if let Some(old) = old {
                framework::refcount::release(&*old); // Releases the previously held dispatcher.
            }
            let out: Option<Rc<dyn DispatchSource>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            *self.plane_source.borrow_mut() = out;
        }
        !s.get_error()
    }

    /// Calls the base implementation first, then reloads the tuning data (type, `GetData1`, `GetData2`) from the exemplar on `MSG_TUNING_CHANGED`.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        if self.base.do_message(self, msg) {
            return true;
        }
        if msg.get_type() != MSG_TUNING_CHANGED.0 {
            return true;
        }
        let d1 = msg.get_data(1).trunc::<u32>();
        let d2 = msg.get_data(2).trunc::<u32>();
        if d1 != MSG_TUNING_CHANGED.1 || d2 != MSG_TUNING_CHANGED.2 {
            return true;
        }
        self.read_simulator_tunable_values();
        true
    }

    /// Without a strike, the curve's chance (local funding * 100, or 100 without an item) is compared against `RandomDoubleRangeUniform(0, 100)` as a float; a higher chance starts a strike today.
    /// On strike: the strike ends after more than 0x17c days. Otherwise it ends once the local funding (1.0 without an item) reaches 0x150.
    /// When the state changes, the property is stored and the occupant is added to or removed from the `striking_fire` group in the global city's `AutomataControllerManager`. Returns true when it changed.
    pub fn update_striking_state(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let today = self.today();
        let mut start = 0u32;
        prop_u32(&*holder_of(occ), PROP_STRIKE_START_DAY, &mut start);
        let new_start = if start == 0 {
            let mut item = BudgetSimulator_BudgetItem::default();
            let ok = self.budget_item(occ, &mut item);
            let x = if ok { 100.0f32 * item.local_funding } else { 100.0f32 };
            let chance = response_curve_output(&self.strike_curve.borrow(), x);
            let r = self.base.rng.borrow_mut().random_double_range_uniform(0.0, 100.0).to_f32_lossy();
            if chance > r { today } else { 0 }
        } else if today.wrapping_sub(start) > self.max_strike_days.get() {
            0
        } else {
            let mut item = BudgetSimulator_BudgetItem::default();
            let ok = self.budget_item(occ, &mut item);
            let f = if ok { item.local_funding } else { 1.0f32 };
            if f >= self.strike_end_funding.get().0 { 0 } else { start }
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

    /// Updates the strike state of each station. If any changed, begins a strike on the stations now on strike (from the first change), and ends the strike if none is on strike, then redoes the unadjusted grid.
    /// The station list is copied before the loop, because the called functions do not modify it.
    pub fn do_monthly_simulation(&self) {
        self.base.do_monthly_simulation();
        let stations = self.base.stations.borrow().clone();
        let mut changed = false;
        let mut striking = 0i32;
        for occ in &stations {
            let occ = occ.as_ref().expect("station null in the list (the original crashes)");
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
        if striking == 0 && self.base.flag_e8() {
            self.end_strike();
        }
        self.base.update_unadjusted_protection_grid(self);
    }

    /// Resets the grid multiplier to 1.0, then runs the base daily simulation.
    pub fn do_daily_simulation(&self, day: u32) {
        self.base.put_grid_multiplier(f32::from_bits(0x3f80_0000));
        self.base.do_daily_simulation(self, day);
    }

    /// Records the history: covered fraction * 100, the average, and `(100 * police + fraction * 100) * 0.5`, each truncated to an integer.
    /// Then posts message 0x68f54ce0 with this object set as `SetVoid1` and `SetUnknown`.
    pub fn protection_end_of_cycle(&self) {
        let hw = ctx().history_warehouse();
        hw.record_history_data(HISTORY_IDS[0], end_of_cycle_history(self.base.covered_fraction(), 0.0, 0.0)[0]);
        hw.record_history_data(HISTORY_IDS[1], end_of_cycle_history(0.0, self.base.average_value(), 0.0)[1]);
        let police = ctx().police_sim();
        let pc = police.get_percent_coverage().0;
        hw.record_history_data(HISTORY_IDS[2], end_of_cycle_history(self.base.covered_fraction(), 0.0, pc)[2]);
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn FireProtectionSimulatorInterface>);
        self.post(&msg::FireProtectionEndOfCycle { simulator_ptr: std::ptr::from_ref::<Self>(self) as u64, simulator });
    }

    /// Funding is 0 without an item and 1.0 without a department. Otherwise it is the local funding if the department funds the station locally, or the department's funding. That value goes through the curve and is divided by 100.
    /// The result is multiplied by the no-road-access factor if the lot has no road access, and by the on-strike factor if the station is on strike.
    pub fn get_station_efficiency(&self, occ: &Rc<dyn OccupantInterface>) -> f32 {
        let h = occ.as_property_holder();
        let mut item = BudgetSimulator_BudgetItem::default();
        let bs = self.budget_sim();
        let mut v = 0.0f32;
        if bs.get_budget_item_for_purpose(h.as_ref(), self.purpose(), &mut item) {
            v = match bs.get_department_budget(item.department_id) {
                None => f32::from_bits(0x3f80_0000),
                Some(db) => {
                    if db.is_locally_funded_object_in_department(h.as_ref(), self.purpose()) {
                        item.local_funding
                    } else {
                        db.get_funding_percentage().0
                    }
                }
            };
        }
        let mut eff = response_curve_output(&self.efficiency_curve.borrow(), v * 100.0f32) / 100.0f32;
        let lm = ctx().lot_manager();
        if let Some(lot) = lm.get_occupant_lot(Some(occ))
            && !lot.has_road_access()
        {
            eff *= self.no_road_efficiency.get();
        }
        if self.is_station_on_strike(occ) { eff * self.strike_efficiency.get() } else { eff }
    }

    /// Returns the dispatch effect's radius, or 0 if that lookup fails.
    pub fn get_station_dispatch_radius(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        let mut ef = ProtectionEffect::default();
        if self.protection_get_dispatch_effect(occ, &mut ef) { ef.radius } else { 0.0 }
    }

    /// Reads the station's local funding and cost (32 bits) from its budget item.
    pub fn get_station_funding(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        cost: Option<&mut i32>,
        pct: Option<&mut Percentage>,
    ) -> bool {
        let mut item = BudgetSimulator_BudgetItem::default();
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

    /// Sets the local funding percent on the station's department item.
    pub fn set_station_funding(&self, occ: &Rc<dyn OccupantInterface>, pct: &Percentage) -> bool {
        let mut item = BudgetSimulator_BudgetItem::default();
        if !self.budget_item(occ, &mut item) {
            return false;
        }
        let Some(db) = self.budget_sim().get_department_budget(item.department_id) else { return false };
        let h = occ.as_property_holder();
        db.set_local_funding_percent(h.as_ref(), pct, self.purpose());
        true
    }

    /// Returns whether the occupant has the protection radius property.
    pub fn is_fire_station(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        holder_of(occ).has_property(PROP_STATION_EFFECT[2])
    }

    /// Returns the sum of all dispatch quantities. A station missing the property contributes 0.
    pub fn get_total_dispatch_count(&self) -> i32 {
        let stations = self.base.stations.borrow().clone();
        let mut total = 0i32;
        for occ in &stations {
            let occ = occ.as_ref().expect("station null in the list (the original crashes)");
            let mut n = 0u32;
            let v = if prop_u32(&*holder_of(occ), PROP_DISPATCH_COUNT, &mut n) { n.cast_signed() } else { 0 };
            total = total.wrapping_add(v);
        }
        total
    }

    /// Returns the dispatch quantity at the station, masked with `((1 << n) - 1)` using a 32-bit shift, and the base number. Returns false if any requested property is missing.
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

    pub fn is_station_on_strike(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let mut v = 0u32;
        let ok = prop_u32(&*holder_of(occ), PROP_STRIKE_START_DAY, &mut v);
        ok && (v != 0)
    }

    /// Returns 1.0 while on strike. Otherwise returns the combined chance that some station enters a strike, accumulated as `acc = (acc + p) - p * acc` with `p = curve * 0.01`.
    pub fn get_chance_of_strike(&self) -> f32 {
        if self.base.flag_e8() {
            return f32::from_bits(0x3f80_0000);
        }
        let stations = self.base.stations.borrow().clone();
        let mut acc = 0.0f32;
        for occ in &stations {
            let occ = occ.as_ref().expect("station null in the list (the original crashes)");
            let mut item = BudgetSimulator_BudgetItem::default();
            let ok = self.budget_item(occ, &mut item);
            let x = if ok { item.local_funding * 100.0f32 } else { 100.0f32 };
            let p = response_curve_output(&self.strike_curve.borrow(), x) * f32::from_bits(0x3c23_d70a);
            acc = (acc + p) - p * acc;
        }
        acc
    }

    /// Returns false if the occupant is already on strike. Otherwise records today's day as the strike start and posts message 0x68f54ce1 with the occupant.
    pub fn begin_strike(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if self.base.flag_e8() {
            return false;
        }
        self.base.put_flag_e8(true);
        self.base.put_value_ec(self.today());
        self.post(&msg::FireBeginStrike {
            occupant_ptr: occ.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64),
            occupant: occ.cloned(),
        });
        true
    }

    /// Returns false if no strike is active. Otherwise clears the strike start date and flag, then posts message 0x68f54ce2.
    pub fn end_strike(&self) -> bool {
        if !self.base.flag_e8() {
            return false;
        }
        self.base.put_flag_e8(false);
        self.base.put_value_ec(0);
        self.post(&msg::FireEndStrike {});
        true
    }

    /// Returns -1 when no strike is in progress.
    pub fn get_strike_length(&self) -> i32 {
        let start = self.base.value_ec();
        if start == 0 {
            return -1;
        }
        self.today().wrapping_sub(start).cast_signed()
    }

    /// Appends the stations on strike to the end of the list, cloning their `Rc` handles. Returns how many were added.
    pub fn get_striking_stations(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        let stations = self.base.stations.borrow().clone();
        let mut n = 0i32;
        for occ in &stations {
            let occ = occ.as_ref().expect("station null in the list (the original crashes)");
            if self.is_station_on_strike(occ) {
                out.push(occ.clone());
                n += 1;
            }
        }
        n
    }

    /// Zeroes the outputs, then takes the station's effect and computes [`occupant_coverage`].
    pub fn get_occupant_coverage(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        pct: &Percentage,
        coverage: &mut f32,
        radius: &mut f32,
    ) -> bool {
        *coverage = 0.0;
        *radius = 0.0;
        let mut ef = ProtectionEffect::default();
        let mut f14 = 0i32;
        if !self.station_effect_ex(occ, &mut ef, &mut f14) {
            return false;
        }
        let (c, r) = occupant_coverage(&ef, f14, pct.0);
        *radius = r;
        *coverage = c;
        true
    }

    /// Copies the station list into the output list.
    pub fn get_fire_stations(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        let src = self.base.stations.borrow().clone();
        let mut tmp: Vec<Option<Rc<dyn OccupantInterface>>> = out.drain(..).map(Some).collect();
        let n = ProtectionSimulator::copy_occupant_list(&mut tmp, &src);
        out.extend(tmp.into_iter().flatten());
        n
    }

    pub fn protection_set_station_base_call_number(&self, occ: &Rc<dyn OccupantInterface>, n: u32) {
        PropertyHelp::set_property_value_uint32(&*holder_of(occ), PROP_DISPATCH_BASE, n);
    }

    pub fn protection_set_station_availability_flags(&self, occ: &Rc<dyn OccupantInterface>, flags: u32) {
        PropertyHelp::set_property_value_uint32(&*holder_of(occ), PROP_DISPATCH_MASK, flags);
    }

    /// Uses a temporary property holder, released on return. A null output returns true; otherwise the item's cost is written to it.
    pub fn protection_get_station_funding(&self, occ: &Rc<dyn OccupantInterface>, out: Option<&mut i32>) -> bool {
        let _ = occ.as_property_holder();
        let Some(out) = out else { return true };
        let mut item = BudgetSimulator_BudgetItem::default();
        if !self.budget_item(occ, &mut item) {
            return false;
        }
        *out = item.cost.trunc::<i32>();
        true
    }

    /// Zeroes x and z. Reads the dispatch-effect property; a missing or zero value returns false.
    /// Fills in the radius and the effect field, and copies the second field into the field at offset 0x14. The base `ProtectionEffect` has no such field and nothing reads it afterward.
    /// The efficiency is applied in `AdjustProtectionEffect`.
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

    /// Copies the second field into `f14` before adjustment. Zeroes the effect field, radius and second field, then reads them back.
    /// Sets the position into x and z. Without the second field or a radius, returns false.
    /// If the property interface is available, the effect is the curve applied to department funding. Otherwise it uses `GetStationEfficiency`.
    /// Then applies `AdjustProtectionEffect` and releases the property interface.
    pub fn station_effect_ex(&self, occ: &Rc<dyn OccupantInterface>, ef: &mut ProtectionEffect, f14: &mut i32) -> bool {
        let h = holder_of(occ);
        ef.value_10 = 0;
        ef.radius = 0.0;
        ef.value_c = 0;
        let ok1 = prop_i32(&*h, PROP_STATION_EFFECT[0], &mut ef.value_c);
        prop_i32(&*h, PROP_STATION_EFFECT[1], &mut ef.value_10);
        let ok2 = prop_f32(&*h, PROP_STATION_EFFECT[2], &mut ef.radius);
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        ef.x = pos[0];
        ef.z = pos[2];
        *f14 = ef.value_c;
        if !ok1 || !ok2 {
            return false;
        }
        let is_prop = occ.as_prop_occupant().is_some();
        let e = if is_prop {
            let db = self.base.dept_budget.borrow().clone().expect("+0xa8 null (the original crashes)");
            let pct = db.get_funding_percentage().0;
            response_curve_output(&self.efficiency_curve.borrow(), pct * 100.0f32) / 100.0f32
        } else {
            self.get_station_efficiency(occ)
        };
        self.base.adjust_protection_effect(ef, e);
        true
    }
}

impl Drop for FireProtectionSimulator {
    /// Drop: releases the curves and the held reference, then runs the base teardown.
    fn drop(&mut self) {
        if let Some(p) = self.plane_source.get_mut().take() {
            framework::refcount::release(&*p);
        }
        self.base.destroy();
    }
}

impl Object for FireProtectionSimulator {
    // Interface lookup checks the supported interfaces in comparison order.
    // `AddRef` increments the reference count.
    // `Release` decrements the count while it is 2 or more. Otherwise it shuts down and drops the object (the last `Rc`'s drop), returning 0.
    framework::interfaces! { FireProtectionSimulator [ref_count => FireProtectionSimulator::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn FireProtectionSimulatorInterface,
        dyn DispatchSource,
    } }
}

impl FireProtectionSimulatorInterface for FireProtectionSimulator {
    fn init(&self) -> bool {
        FireProtectionSimulator::init(self)
    }
    fn shutdown(&self) -> bool {
        FireProtectionSimulator::shutdown(self)
    }
    /// Returns the fire protection grid.
    fn get_fire_protection_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.base.adjusted_grid.borrow().clone()
    }
    /// Returns the department budget.
    fn get_department_budget(&self) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.base.dept_budget.borrow().clone()
    }
    fn is_fire_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        FireProtectionSimulator::is_fire_station(self, occupant.expect("occupant null (the original crashes)"))
    }
    fn get_station_funding(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_station_funding: Option<&mut i32>,
        out_percentage: Option<&mut Percentage>,
    ) -> bool {
        FireProtectionSimulator::get_station_funding(
            self,
            occupant.expect("occupant null (the original crashes)"),
            out_station_funding,
            out_percentage,
        )
    }
    fn set_station_funding(&self, occupant: Option<&Rc<dyn OccupantInterface>>, percentage: &Percentage) -> bool {
        FireProtectionSimulator::set_station_funding(
            self,
            occupant.expect("occupant null (the original crashes)"),
            percentage,
        )
    }
    fn get_station_efficiency(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        FireProtectionSimulator::get_station_efficiency(self, occupant.expect("occupant null (the original crashes)"))
    }
    /// Returns the on-strike flag.
    fn is_on_strike(&self) -> bool {
        self.base.flag_e8()
    }
    fn get_chance_of_strike(&self) -> f32 {
        FireProtectionSimulator::get_chance_of_strike(self)
    }
    fn begin_strike(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        FireProtectionSimulator::begin_strike(self, occupant)
    }
    fn end_strike(&self) -> bool {
        FireProtectionSimulator::end_strike(self)
    }
    /// Returns the strike start date.
    fn get_strike_start_date(&self) -> i32 {
        self.base.value_ec().cast_signed()
    }
    fn get_strike_length(&self) -> i32 {
        FireProtectionSimulator::get_strike_length(self)
    }
    fn get_striking_stations(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        FireProtectionSimulator::get_striking_stations(self, out_occupants)
    }
    fn is_station_on_strike(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        FireProtectionSimulator::is_station_on_strike(self, occupant.expect("occupant null (the original crashes)"))
    }
    /// Returns the average coverage as a float.
    fn get_average_coverage(&self) -> f32 {
        self.base.average_value()
    }
    /// Returns the percent coverage value.
    fn get_percent_coverage(&self) -> Percentage {
        Percentage(self.base.covered_fraction())
    }
    fn get_occupant_coverage(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        percentage: &Percentage,
        out_radius: &mut f32,
        out_coverage: &mut f32,
    ) -> bool {
        FireProtectionSimulator::get_occupant_coverage(
            self,
            occupant.expect("occupant null (the original crashes)"),
            percentage,
            out_radius,
            out_coverage,
        )
    }
    fn get_fire_stations(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 {
        FireProtectionSimulator::get_fire_stations(self, out_occupants)
    }
    /// Returns the number of fire stations, the length of the station list.
    fn get_fire_station_count(&self) -> i32 {
        self.base.stations.borrow().len().trunc::<i32>()
    }
    fn get_station_dispatch_radius(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        FireProtectionSimulator::get_station_dispatch_radius(self, occupant)
    }
    fn get_total_dispatch_count(&self) -> i32 {
        FireProtectionSimulator::get_total_dispatch_count(self)
    }
}

impl ProtectionSimulatorHost for FireProtectionSimulator {
    fn protection_base(&self) -> &ProtectionSimulator {
        &self.base
    }
    fn as_message_target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4FireProtectionSimulator without an Rc") as TargetRef
    }
    fn as_dispatch_source(&self) -> Rc<dyn DispatchSource> {
        self.me.upgrade().expect("cSC4FireProtectionSimulator without an Rc") as Rc<dyn DispatchSource>
    }
    fn protection_set_station_availability_flags(&self, occ: &Rc<dyn OccupantInterface>, flags: u32) {
        FireProtectionSimulator::protection_set_station_availability_flags(self, occ, flags);
    }
    fn protection_get_station_funding(&self, occ: &Rc<dyn OccupantInterface>, out: &mut i32) -> bool {
        FireProtectionSimulator::protection_get_station_funding(self, occ, Some(out))
    }
    fn protection_get_dispatch_effect(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        ef: &mut ProtectionEffect,
    ) -> bool {
        FireProtectionSimulator::protection_get_dispatch_effect(self, occ, ef)
    }
    /// Returns dispatch type 1.
    fn protection_get_dispatch_type(&self) -> u32 {
        1
    }
    fn protection_get_station_effect(&self, occ: &Rc<dyn OccupantInterface>, ef: &mut ProtectionEffect) -> bool {
        let mut f14 = 0i32;
        self.station_effect_ex(occ, ef, &mut f14)
    }
    fn protection_set_station_base_call_number(&self, occ: &Rc<dyn OccupantInterface>, n: u32) {
        FireProtectionSimulator::protection_set_station_base_call_number(self, occ, n);
    }
    /// Does nothing.
    fn protection_process_cell(&self, _x: i32, _z: i32, _value: i32) {}
    fn protection_end_of_cycle(&self) {
        FireProtectionSimulator::protection_end_of_cycle(self);
    }
    fn get_dispatches_at_station(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        mask: Option<&mut u32>,
        base: Option<&mut u32>,
        count: Option<&mut u32>,
    ) -> bool {
        FireProtectionSimulator::get_dispatches_at_station(self, occ, mask, base, count)
    }
    fn do_daily_simulation(&self, day: u32) {
        FireProtectionSimulator::do_daily_simulation(self, day);
    }
    fn do_monthly_simulation(&self) {
        FireProtectionSimulator::do_monthly_simulation(self);
    }
}

impl DispatchSource for FireProtectionSimulator {
    /// Returns true only for dispatch type 1.
    fn can_handle_dispatch_type(&self, handle_dispatch_type: u32) -> bool {
        handle_dispatch_type == 1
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
        out_second: Option<&mut u32>,
    ) -> bool {
        FireProtectionSimulator::get_dispatches_at_station(self, occupant, out_count, out_first, out_second)
    }
    fn dispatch_from_nearest_station(
        &self,
        x: f32,
        z: f32,
        out_dispatch_index: &mut u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        self.base.dispatch_from_nearest_station(self, x, z, out_dispatch_index)
    }
    fn dispatch_from_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>, out_index: &mut u32) -> bool {
        self.base.dispatch_from_station(self, occupant.expect("occupant null (the original crashes)"), Some(out_index))
    }
    fn revoke_dispatch_from_station(&self, occupant: Option<&Rc<dyn OccupantInterface>>, amount: u32) -> bool {
        self.base.revoke_dispatch_from_station(self, occupant, amount)
    }
    /// Sets the property id to 0x4202 and clears the resource key. Sets the second id to 0x11882, then returns true.
    fn get_dispatch_automata_properties(
        &self,
        _a0: Option<&Rc<dyn OccupantInterface>>,
        out_property: &mut u32,
        out_key: &mut PersistResourceKey,
        out_second: &mut u32,
        _a4: &Vector3,
    ) -> bool {
        *out_property = 0x4202;
        out_key.type_id = 0;
        out_key.group_id = 0;
        out_key.instance_id = 0;
        *out_second = 0x1_1882;
        true
    }
}

impl Serializable for FireProtectionSimulator {
    fn write(&self, ostream: &dyn OStream) -> bool {
        FireProtectionSimulator::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        FireProtectionSimulator::read(self, istream)
    }
    framework::gzclsid! {
        return FIRE_PROTECTION_SIMULATOR_CLSID
    }
}

impl MessageTarget2Interface for FireProtectionSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        FireProtectionSimulator::do_message(self, msg)
    }
}

#[cfg(test)]
mod tests_stations;
#[cfg(test)]
mod tests_strikes;
