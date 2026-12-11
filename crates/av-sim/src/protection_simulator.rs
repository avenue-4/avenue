//! Abstract base for the police and fire protection simulators.
//! Lays out 0x100 bytes, with vtable pointers at offsets 0x0 (message target), 0x8 (dispatch source) and 0x10 (serializable).
//! Derived classes implement [`ProtectionSimulatorHost`]. Methods that call the derived class's hooks take the host as a parameter instead of storing a back-pointer, and the trait supplies the base implementation as its default.

use av_iface::msg::{self, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{
    RandomIterator, read_occupant_list, read_random_iterator, write_occupant_list, write_random_iterator,
};
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, TargetRef};
use framework::random::Random;

/// Occupant type value that identifies station occupants.
pub const K_STATION_OCCUPANT_TYPE: u32 = 0x2781_28a0;
/// Property that excludes an occupant from message handling: an occupant that has it is skipped.
pub const K_PROP_EXCLUDED: u32 = 0x0292_44db;
/// Magic addend (1.5 × 2^23): adding it to a float rounds the value to an integer held in the float's low mantissa bits.
const K_ROUND_MAGIC: f32 = 12_582_912.0;
const K_ROUND_MAGIC_BITS: i32 = 0x4b40_0000;
/// Grid CLSIDs `f18 = 1236919810` and `1236919813`, assigned during initialization.
pub const CLSID_SIM_GRID_U8: u32 = 0x49b9_e602;
pub const CLSID_SIM_GRID_I16: u32 = 0x49b9_e605;

/// Messages subscribed to on the spMS2 message service during initialization, in this order.
pub const K_INIT_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::Msgc8dac052,
    msg::FundingPercentageChanged,
    msg::DispatchBegun,
    msg::DispatchEnded,
    msg::DispatchState5,
    msg::DispatchDeactivated,
    msg::ExemplarChanged
];
/// The same messages, unsubscribed in this order during shutdown.
pub const K_SHUTDOWN_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::Msgc8dac052,
    msg::FundingPercentageChanged,
    msg::DispatchBegun,
    msg::DispatchState5,
    msg::DispatchDeactivated,
    msg::DispatchEnded,
    msg::ExemplarChanged
];

/// Protection effect: x, z and radius stored as f32, followed by two i32 fields at byte offsets 12 and 16 that are converted to float and back when the effect is adjusted. 20 bytes in total.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProtectionEffect {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub value_c: i32,
    pub value_10: i32,
}

/// The slots that the base leaves to the derived class, and the virtuals that the base calls through the vtable.
pub trait ProtectionSimulatorHost {
    fn protection_base(&self) -> &ProtectionSimulator;
    /// Returns `self` as the message target, used to add notifications and agents.
    fn as_message_target(&self) -> TargetRef;
    /// Used by the register and unregister dispatch source operations, which act on the dispatch
    /// source.
    fn as_dispatch_source(&self) -> Rc<dyn DispatchSource>;

    /// Sets the availability flags of a station occupant. Pure virtual.
    fn protection_set_station_availability_flags(&self, occ: &Rc<dyn OccupantInterface>, flags: u32);
    /// Reads the funding of a station occupant. Pure virtual, and does not modify the simulator.
    fn protection_get_station_funding(&self, occ: &Rc<dyn OccupantInterface>, out: &mut i32) -> bool;
    /// Gets the dispatch effect for an occupant. Pure virtual.
    fn protection_get_dispatch_effect(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        ef: &mut ProtectionEffect,
    ) -> bool;
    /// Returns the dispatch type. Pure virtual.
    fn protection_get_dispatch_type(&self) -> u32;
    /// Gets the station effect for an occupant. Pure virtual.
    fn protection_get_station_effect(&self, occ: &Rc<dyn OccupantInterface>, ef: &mut ProtectionEffect) -> bool;
    /// Sets the base call number of a station occupant. Pure virtual.
    fn protection_set_station_base_call_number(&self, occ: &Rc<dyn OccupantInterface>, n: u32);
    /// Processes one cell at x and z with the given value. Pure virtual.
    fn protection_process_cell(&self, x: i32, z: i32, value: i32);
    /// Runs the end-of-cycle processing. Pure virtual.
    fn protection_end_of_cycle(&self);
    /// Gets the dispatches at a station occupant. Pure virtual: the mask of available dispatches,
    /// the base number, and the count.
    fn get_dispatches_at_station(
        &self,
        occ: Option<&Rc<dyn OccupantInterface>>,
        mask: Option<&mut u32>,
        base: Option<&mut u32>,
        count: Option<&mut u32>,
    ) -> bool;

    /// Virtual call made by `CanDispatch`.
    fn get_max_possible_dispatch_count(&self) -> i32 {
        self.protection_base().get_max_possible_dispatch_count(self)
    }
    /// Virtual call made by `DispatchFromNearestStation`.
    fn dispatch_from_station(&self, occ: &Rc<dyn OccupantInterface>, call: &mut u32) -> bool {
        self.protection_base().dispatch_from_station(self, occ, Some(call))
    }
    framework::delegate! { to self.protection_base();
        fn do_monthly_simulation(&self);
    }
    framework::delegate! { to self.protection_base(), hooks self;
        fn do_daily_simulation(&self, day: u32);
        fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>);
        fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>);
        fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>);
    }
}

/// Plain-data members of [`ProtectionSimulator`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProtectionSimulatorState {
    /// Number of cells per day (`ProtectionInit`: cx * cz / `cycle_days`).
    pub cells_per_day: i32,
    /// Size of the grids' tract. The derived class writes it.
    pub tract_size: i32,
    /// Days in the cycle. The derived class writes it; `ProtectionInit` divides by it.
    pub cycle_days: i32,
    /// Zoned cells, sum of the values, and cells with a value (in the cycle).
    pub zoned_cell_count: i32,
    /// `value_sum`.
    pub value_sum: i32,
    /// `covered_cell_count`.
    pub covered_cell_count: i32,
    /// Average of the values, and covered fraction (of the last cycle).
    pub average_value: f32,
    /// `covered_fraction`.
    pub covered_fraction: f32,
    /// Grid multiplier (the constructor sets it to 1.0f, 0x3f800000).
    pub grid_multiplier: f32,
    /// A flag (bool), a value, the next free call number, and the budget purpose.
    pub flag_e8: bool,
    /// `value_ec`.
    pub value_ec: u32,
    /// `next_free_call_number`.
    pub next_free_call_number: u32,
    /// `budget_purpose`.
    pub budget_purpose: u32,
    /// `unused_f8`.
    pub unused_f8: u32,
    /// `unused_fc`.
    pub unused_fc: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ProtectionSimulatorState>();
};

plain_state_accessors!(ProtectionSimulator, st, {
    cells_per_day / put_cells_per_day: i32,
    tract_size / put_tract_size: i32,
    cycle_days / put_cycle_days: i32,
    zoned_cell_count / put_zoned_cell_count: i32,
    value_sum / put_value_sum: i32,
    covered_cell_count / put_covered_cell_count: i32,
    average_value / put_average_value: f32,
    covered_fraction / put_covered_fraction: f32,
    grid_multiplier / put_grid_multiplier: f32,
    flag_e8 / put_flag_e8: bool,
    value_ec / put_value_ec: u32,
    next_free_call_number / put_next_free_call_number: u32,
    budget_purpose / put_budget_purpose: u32,
    unused_f8 / put_unused_f8: u32,
    unused_fc / put_unused_fc: u32,
});

/// ProtectionSimulator (sizeof 0x100).
pub struct ProtectionSimulator {
    /// Random number generator, constructed with -1. The base class only constructs it.
    pub rng: RefCell<Random>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<ProtectionSimulatorState>,
    /// Random iterator (`RandomIterator`).
    pub iter: RefCell<RandomIterator>,
    /// The city, held as a shared reference.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server (`MessageServer2Interface`).
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The budget simulator (`BudgetSimulatorInterface`).
    pub budget_sim: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The zone manager (`ZoneManagerInterface`).
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// The department budget (`DepartmentBudgetInterface`). The derived class writes it and Read reads
    /// it.
    pub dept_budget: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// Adjusted grid of u8 values.
    pub adjusted_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// Unadjusted grid of i16 values.
    pub unadjusted_grid: RefCell<Option<Rc<dyn SimGridInterface<i16>>>>,
    /// The list of station occupants; its size is kept separately.
    pub stations: RefCell<Vec<Option<Rc<dyn OccupantInterface>>>>,
}

use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// Computes `(v as f32) * mult + 12_582_912.0` and reads the rounded integer from the float's low bits, clamped to 0..=255. Returns that integer, which is what is passed to `ProtectionProcessCell`.
/// Same result as the per-cell grid path.
fn adjust_cell(v: i16, mult: f32) -> i32 {
    let bits = (i32::from(v).to_f32_lossy() * mult + K_ROUND_MAGIC).to_bits().cast_signed();
    let mut r = bits.wrapping_sub(K_ROUND_MAGIC_BITS);
    if r < 0 {
        r = 0;
    }
    if bits > 0x4b40_00ff {
        r = 255;
    }
    r
}

/// Applies a radius-based effect to a 2D grid of i16 values.
#[allow(clippy::too_many_arguments)]
fn add_radius_effect(d: &[Vec<std::cell::Cell<i16>>], w: i32, h: i32, x: i32, z: i32, r: f32, a: f32, b: f32) {
    ::av_lib::map_utilities::MapUtilities::add_radius_effect_i16(d, w, h, x, z, r, a, b);
}

/// `SL::spMS2` (`ctx().try_ms2()`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The occupant (`OccupantInterface`) in a message's `Object` slot.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

fn same_occ(a: Option<&Rc<dyn OccupantInterface>>, b: &Rc<dyn OccupantInterface>) -> bool {
    a.is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)))
}

impl Default for ProtectionSimulator {
    fn default() -> Self {
        Self::new()
    }
}

impl ProtectionSimulator {
    /// Creates the simulator in its initial state: random source seeded with -1; the cell iterator starts with f0 = f1 = f2 = 1 and step 1, with its vector, rectangle and cursors zeroed; pointer fields null; the station list empty; fe4 = 1.0; fe8, fec, ff8 and ffc = 0; ff0 = 1; ff4 is left as zero.
    pub fn new() -> Self {
        let iter = RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..Default::default() };
        Self {
            rng: RefCell::new(Random::new(u32::MAX)),
            iter: RefCell::new(iter),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            budget_sim: RefCell::new(None),
            zone_manager: RefCell::new(None),
            dept_budget: RefCell::new(None),
            adjusted_grid: RefCell::new(None),
            unadjusted_grid: RefCell::new(None),
            stations: RefCell::new(Vec::new()),
            st: RefCell::new(ProtectionSimulatorState {
                cells_per_day: 0,
                tract_size: 0,
                cycle_days: 0,
                zoned_cell_count: 0,
                value_sum: 0,
                covered_cell_count: 0,
                average_value: 0.0,
                covered_fraction: 0.0,
                grid_multiplier: f32::from_bits(0x3f80_0000),
                flag_e8: false,
                value_ec: 0,
                next_free_call_number: 1,
                budget_purpose: 0,
                unused_f8: 0,
                unused_fc: 0,
            }),
        }
    }

    fn grid_u8(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.adjusted_grid.borrow().clone().expect("cSC4ProtectionSimulator+0xa8 null (the original crashes)")
    }

    fn grid_i16(&self) -> Rc<dyn SimGridInterface<i16>> {
        self.unadjusted_grid.borrow().clone().expect("cSC4ProtectionSimulator+0xb0 null (the original crashes)")
    }

    /// Clears the station list (dropping its references) and frees the iterator's vector.
    pub fn destroy(&self) {
        self.stations.borrow_mut().clear();
        self.iter.borrow_mut().drop_d1();
    }

    pub fn protection_init(&self, this: &(impl ProtectionSimulatorHost + ?Sized)) -> bool {
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        if self.budget_sim.borrow().is_none() {
            let city = self.city.borrow().clone().expect("spCity null (the original crashes)");
            let b = city.get_budget_simulator();
            assert!(b.is_some(), "GetBudgetSimulator null (the original falls into AddRef)");
            *self.budget_sim.borrow_mut() = b;
        }
        if self.zone_manager.borrow().is_none() {
            let z = ctx().try_zone_manager();
            assert!(z.is_some(), "spZoneManager null (the original falls into AddRef)");
            *self.zone_manager.borrow_mut() = z;
        }
        if self.adjusted_grid.borrow().is_none() {
            // Inline new: CLSID, size 0, empty vector, ref 1, and a flag set to 1 (the same flag as
            // Init).
            let g = SimGrid::<u8>::new();
            g.init();
            let g: Rc<dyn SimGridInterface<u8>> = g;
            *self.adjusted_grid.borrow_mut() = Some(g.clone());
            g.set_tract_size(self.tract_size());
            g.set_tract_values(0);
        }
        if self.unadjusted_grid.borrow().is_none() {
            let g = SimGrid::<i16>::new();
            g.init();
            let g: Rc<dyn SimGridInterface<i16>> = g;
            *self.unadjusted_grid.borrow_mut() = Some(g.clone());
            g.set_tract_size(self.tract_size());
            g.set_tract_values(0);
        }
        let grid = self.grid_u8();
        let cx = grid.get_tract_count_x();
        let cz = grid.get_tract_count_z();
        {
            let mut it = self.iter.borrow_mut();
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = cx.wrapping_sub(1);
            it.rect.bottom = cz.wrapping_sub(1);
            if cx <= 0 {
                it.rect.right = 0;
            }
            if cz <= 0 {
                it.rect.bottom = 0;
            }
            it.state = 1;
        }
        if let Some(sim) = ctx().try_simulator() {
            let name = EngineString::from_str("cSC4ProtectionSimulator");
            let target = this.as_message_target();
            sim.add_agent(Some(&target), 4, &name, 2);
            sim.add_agent(Some(&target), 6, &name, 2);
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("spMS2 null (the original falls into AddRef)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            let target = this.as_message_target();
            K_INIT_NOTIFICATIONS.add(&*ms2, &target);
        }
        let dm = ctx().dispatch_manager();
        dm.register_dispatch_source(Some(&this.as_dispatch_source()));
        let cx = grid.get_tract_count_x();
        let cz = grid.get_tract_count_z();
        // idivl: divisor 0 is SIGFPE in the original, a panic here
        self.put_cells_per_day(cx.wrapping_mul(cz).wrapping_div(self.cycle_days()));
        true
    }

    /// Shuts the simulator down. Looks up the city through the global city handle, not the cached city field.
    pub fn protection_shutdown(&self, this: &(impl ProtectionSimulatorHost + ?Sized)) -> bool {
        let city = ctx().city();
        let dm = city.get_dispatch_manager().expect("GetDispatchManager null (the original crashes)");
        dm.unregister_dispatch_source(Some(&this.as_dispatch_source()));
        let om = city.get_occupant_manager().expect("GetOccupantManager null (the original crashes)");
        {
            let mut list: Vec<Rc<dyn OccupantInterface>> = self.stations.borrow_mut().drain(..).flatten().collect();
            om.release_occupant_list(&mut list);
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let target = this.as_message_target();
            K_SHUTDOWN_NOTIFICATIONS.remove(&*ms2, &target);
        }
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&this.as_message_target()));
        }
        let g = self.adjusted_grid.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        let g = self.unadjusted_grid.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        self.zone_manager.borrow_mut().take();
        self.budget_sim.borrow_mut().take();
        self.city.borrow_mut().take();
        true
    }

    /// Writes the state as format version 3, stored as a 16-bit unsigned integer.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        let db = self.dept_budget.borrow().clone();
        write_serializable_rc(s, db.as_ref());
        write_random_iterator(s, &self.iter.borrow());
        let g = self.adjusted_grid.borrow().clone();
        write_serializable_rc(s, g.as_ref());
        let g = self.unadjusted_grid.borrow().clone();
        write_serializable_rc(s, g.as_ref());
        write_occupant_list(s, &self.stations.borrow());
        s.set_sint32(self.zoned_cell_count());
        s.set_sint32(self.value_sum());
        s.set_sint32(self.covered_cell_count());
        s.set_float32(self.average_value());
        s.set_float32(self.covered_fraction());
        s.set_uint8(u8::from(self.flag_e8()));
        s.set_uint32(self.value_ec());
        s.set_uint32(self.next_free_call_number());
        !s.get_error()
    }

    /// Reads the state from the stream. Versions above 3 are refused. Before version 3, the value at offset 0xe0 was a percentage, converted with `* 0.01`. Locals start at zero.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version > 3 {
            return Err(LoadError::UnsupportedVersion { expected: 3, got: u32::from(version) });
        }
        *self.dept_budget.borrow_mut() = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        if !read_random_iterator(s, &mut self.iter.borrow_mut()) {
            return Err(LoadError::StreamError);
        }
        *self.adjusted_grid.borrow_mut() = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.unadjusted_grid.borrow_mut() = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        if !read_occupant_list(s, &mut self.stations.borrow_mut()) {
            return Err(LoadError::StreamError);
        }
        let mut v = 0i32;
        s.get_sint32(&mut v);
        self.put_zoned_cell_count(v);
        s.get_sint32(&mut v);
        self.put_value_sum(v);
        s.get_sint32(&mut v);
        self.put_covered_cell_count(v);
        let mut f = 0f32;
        s.get_float32(&mut f);
        self.put_average_value(f);
        let mut f = 0f32;
        s.get_float32(&mut f);
        if version >= 3 {
            self.put_covered_fraction(f);
        } else {
            self.put_covered_fraction(f * 0.01f32);
        }
        let mut b = 0u8;
        s.get_uint8(&mut b);
        self.put_flag_e8(b != 0);
        let mut u = 0u32;
        s.get_uint32(&mut u);
        self.put_value_ec(u);
        s.get_uint32(&mut u);
        self.put_next_free_call_number(u);
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Boolean form of [`Self::read_checked`] for the stream contract.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    pub fn do_message(&self, this: &(impl ProtectionSimulatorHost + ?Sized), msg: &MessageRef) -> bool {
        let data1 = || msg.get_data(1).trunc::<u32>();
        let data2 = || msg.get_data(2).trunc::<u32>();
        match_msg!(msg {
            msg::FundingPercentageChanged(_) => {
                let v4 = data2();
                let db = self.dept_budget.borrow().clone().expect("+0xa0 null (the original crashes)");
                let v5 = db.get_department_id().cast_unsigned();
                if v4 != v5 || self.stations.borrow().is_empty() {
                    return true;
                }
                self.update_unadjusted_protection_grid(this);
                true
            }
            msg::DispatchState5(_) | msg::DispatchDeactivated(_) => {
                if data1() != this.protection_get_dispatch_type() {
                    return true;
                }
                self.do_dispatch_activated(this, data2(), false);
                true
            }
            msg::GraphsView(_) => {
                this.do_monthly_simulation();
                true
            }
            msg::Daily(_) => {
                this.do_daily_simulation(data1());
                true
            }
            msg::IntervalBase(_) => true,
            msg::DispatchBegun(_) => {
                if data1() != this.protection_get_dispatch_type() {
                    return true;
                }
                let _ = data2();
                true
            }
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) | msg::Msgc8dac052(_) => {
                let t = msg.get_type();
                let occ = msg_occupant(msg).expect("GetVoid1 null: the original falls over");
                let ph = occ.as_property_holder().expect("AsPropertyHolder null: the original falls over");
                if ph.has_property(K_PROP_EXCLUDED) {
                    return true;
                }
                match t {
                    0x99ef_1142 => this.do_occupant_inserted(&occ),
                    0x99ef_1143 => this.do_occupant_removed(&occ),
                    _ => this.do_occupant_changed(&occ),
                }
                true
            }
            msg::DispatchEnded(_) => {
                if data1() != this.protection_get_dispatch_type() {
                    return true;
                }
                self.do_dispatch_end(this, data2());
                true
            }
            _ => false,
        })
    }

    pub fn do_dispatch_activated(&self, this: &(impl ProtectionSimulatorHost + ?Sized), id: u32, _b: bool) {
        let Some(dm) = ctx().try_dispatch_manager() else { return };
        let mut info = DispatchManager_DispatchInfo::default();
        if !dm.get_dispatch_info(id, &mut info) {
            return;
        }
        let mut ef = ProtectionEffect::default();
        this.protection_get_dispatch_effect(info.occupant.as_ref(), &mut ef);
        self.update_both_grids_by_position(this, info.target_x, info.target_z, ef.radius);
    }

    pub fn do_dispatch_end(&self, this: &(impl ProtectionSimulatorHost + ?Sized), id: u32) {
        let Some(dm) = ctx().try_dispatch_manager() else { return };
        let mut info = DispatchManager_DispatchInfo::default();
        if !dm.get_dispatch_info(id, &mut info) {
            return;
        }
        self.return_dispatch_to_station(this, info.occupant.as_ref(), info.reserved_8);
    }

    /// Intentionally empty: the monthly simulation does nothing.
    pub fn do_monthly_simulation(&self) {}

    /// Processes 48 cells of the iterator per day. When the cycle ends it writes the averages, calls the end-of-cycle handler, then resets the random iterator with `true`, which uses `rand()`.
    pub fn do_daily_simulation(&self, this: &(impl ProtectionSimulatorHost + ?Sized), _day: u32) {
        let mut n = self.cells_per_day();
        let dst_grid = self.grid_u8();
        let dst = dst_grid.get_grid_data();
        let src_grid = self.grid_i16();
        let src = src_grid.get_grid_data();
        let zm = self.zone_manager.borrow().clone().expect("+0x98 null (the original crashes)");
        let zone_grid = zm.get_zone_grid().expect("GetZoneGrid null (the original crashes)");
        let zone = zone_grid.get_grid_data();
        while n != 0 {
            let (x, z) = loop {
                {
                    let mut it = self.iter.borrow_mut();
                    if it.valid != 2 {
                        if it.flags == 0 {
                            let len = (it.cells.len().wrap::<i64>()).trunc::<i32>();
                            let idx = it.counter_30;
                            if idx < len {
                                it.counter_30 = idx + 1;
                                let cell = it.cells[idx.wrap::<usize>()];
                                if idx + 1 == len {
                                    it.valid = 2;
                                }
                                break (i32::from(cell >> 8), i32::from(cell & 0xff));
                            }
                        } else {
                            let total = it.modulus;
                            let i = it.counter_30;
                            it.counter_30 = i.wrapping_add(1);
                            if i < total {
                                let left = it.rect.left;
                                let pos = it.step.wrapping_add(it.current).wrapping_rem(total);
                                it.current = pos;
                                let width = 1i32.wrapping_sub(left).wrapping_add(it.rect.right);
                                let x = pos.wrapping_rem(width).wrapping_add(left);
                                let z = pos.wrapping_div(width).wrapping_add(it.rect.top);
                                if i.wrapping_add(1) == total {
                                    it.valid = 2;
                                }
                                break (x, z);
                            }
                        }
                        it.valid = 2;
                    }
                }
                let fd0 = self.zoned_cell_count();
                if fd0 > 0 {
                    let cnt = fd0.to_f32_lossy();
                    self.put_average_value(self.value_sum().to_f32_lossy() / cnt);
                    self.put_covered_fraction(self.covered_cell_count().to_f32_lossy() / cnt);
                } else {
                    self.put_average_value(0.0);
                    self.put_covered_fraction(0.0);
                }
                self.put_zoned_cell_count(0);
                self.put_value_sum(0);
                self.put_covered_cell_count(0);
                this.protection_end_of_cycle();
                self.iter.borrow_mut().reset(true);
            };
            let v = adjust_cell(src[x.wrap::<usize>()][z.wrap::<usize>()].get(), self.grid_multiplier());
            dst[x.wrap::<usize>()][z.wrap::<usize>()].set(v.trunc::<u8>());
            this.protection_process_cell(x, z, v);
            if self.is_protection_grid_cell_zoned(x, z, &zone) {
                self.put_zoned_cell_count(self.zoned_cell_count().wrapping_add(1));
                self.put_value_sum(self.value_sum().wrapping_add(v));
                if v != 0 {
                    self.put_covered_cell_count(self.covered_cell_count().wrapping_add(1));
                }
            }
            n = n.wrapping_sub(1);
        }
    }

    /// Returns true if any cell in the tract at (x, z) has a non-zero zone value.
    pub fn is_protection_grid_cell_zoned(&self, x: i32, z: i32, zone: &[Vec<std::cell::Cell<i8>>]) -> bool {
        let ts = self.tract_size();
        let mut i = ts.wrapping_mul(x);
        while i < x.wrapping_add(1).wrapping_mul(ts) {
            let row = &zone[i64::from(i).wrap::<usize>()];
            let mut j = ts.wrapping_mul(z);
            while j < z.wrapping_add(1).wrapping_mul(ts) {
                if row[i64::from(j).wrap::<usize>()].get() != 0 {
                    return true;
                }
                j += 1;
            }
            i += 1;
        }
        false
    }

    /// With `*call == 0` it takes the first free bit (or the last index); otherwise the index is `*call - base`, and values above the quantity are refused.
    /// When `*call` is 0 and the quantity is 0, the mask is not cleared.
    pub fn dispatch_from_station(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        occ: &Rc<dyn OccupantInterface>,
        call: Option<&mut u32>,
    ) -> bool {
        let mut mask = 0u32;
        let mut base = 0u32;
        let mut count = 0u32;
        this.get_dispatches_at_station(Some(occ), Some(&mut mask), Some(&mut base), Some(&mut count));
        let call = call.expect("a3 is null: the original reads *a3 before the test");
        let mut bit = 0u32;
        let idx;
        if *call == 0 {
            let mut i = 0u32;
            if count != 0 {
                loop {
                    bit = 1u32.wrapping_shl(i);
                    if (mask.wrapping_shr(i)) & 1 != 0 {
                        break;
                    }
                    i += 1;
                    if i >= count {
                        break;
                    }
                }
            }
            idx = i;
        } else {
            idx = call.wrapping_sub(base);
            if idx > count {
                return false;
            }
            bit = 1u32.wrapping_shl(idx);
        }
        let mask = !bit & mask;
        this.protection_set_station_availability_flags(occ, mask);
        *call = base.wrapping_add(idx);
        true
    }

    /// Refused if every dispatch has already returned (count at or above the quantity) or if the given bit is already free.
    pub fn return_dispatch_to_station(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        occ: Option<&Rc<dyn OccupantInterface>>,
        call: u32,
    ) -> bool {
        let mut mask = 0u32;
        let mut base = 0u32;
        let mut count = 0u32;
        this.get_dispatches_at_station(occ, Some(&mut mask), Some(&mut base), Some(&mut count));
        if mask.count_ones() >= count {
            return false;
        }
        let idx = call.wrapping_sub(base);
        if (mask.wrapping_shr(idx)) & 1 != 0 {
            return false;
        }
        let mask = 1u32.wrapping_shl(idx) | mask;
        let occ = occ.expect("occupant null (the derived class uses it)");
        this.protection_set_station_availability_flags(occ, mask);
        true
    }

    /// Revokes a dispatch by passing it on to the return routine.
    pub fn revoke_dispatch_from_station(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        occ: Option<&Rc<dyn OccupantInterface>>,
        call: u32,
    ) -> bool {
        self.return_dispatch_to_station(this, occ, call)
    }

    pub fn adjust_protection_effect(&self, ef: &mut ProtectionEffect, f: f32) {
        ef.radius *= f;
        ef.value_c = cvtt(ef.value_c.to_f32_lossy() * f);
        ef.value_10 = cvtt(ef.value_10.to_f32_lossy() * f);
    }

    pub fn update_both_grids_by_position(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        x: f32,
        z: f32,
        radius: f32,
    ) {
        let adj = self.grid_u8();
        let (mut tx, mut tz) = (0i32, 0i32);
        adj.position_to_tract(x, z, &mut tx, &mut tz);
        let r = cvtt(adj.get_one_over_tract_width_x() * radius);
        self.update_unadjusted_protection_grid(this);
        let src_grid = self.grid_i16();
        let src = src_grid.get_grid_data();
        let dst = adj.get_grid_data();
        self.calculate_and_write_adjusted_grid_data_by_cell(tx, tz, r, &src, &dst);
    }

    /// Covers the square of radius `r` around (x, z), clamped to zero and to the grid's dimension counts.
    pub fn calculate_and_write_adjusted_grid_data_by_cell(
        &self,
        x: i32,
        z: i32,
        r: i32,
        src: &[Vec<std::cell::Cell<i16>>],
        dst: &[Vec<std::cell::Cell<u8>>],
    ) {
        let grid = self.grid_u8();
        let mut xmax = r.wrapping_add(x);
        let mut zmax = r.wrapping_add(z);
        let xmin = x.wrapping_sub(r).max(0);
        let zmin = z.wrapping_sub(r).max(0);
        if xmax >= grid.get_tract_count_x() {
            xmax = grid.get_tract_count_x().wrapping_sub(1);
        }
        if zmax >= grid.get_tract_count_z() {
            zmax = grid.get_tract_count_z().wrapping_sub(1);
        }
        if xmin > xmax {
            return;
        }
        let mult = self.grid_multiplier();
        let mut i = i64::from(xmin);
        loop {
            if zmin <= zmax {
                for j in i64::from(zmin)..=i64::from(zmax) {
                    dst[i.wrap::<usize>()][j.wrap::<usize>()]
                        .set(adjust_cell(src[i.wrap::<usize>()][j.wrap::<usize>()].get(), mult).trunc::<u8>());
                }
            }
            if i >= i64::from(xmax) {
                break;
            }
            i += 1;
        }
    }

    pub fn can_dispatch(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        x: f32,
        z: f32,
        full: &mut bool,
    ) -> bool {
        let max = this.get_max_possible_dispatch_count();
        if max <= 0 {
            return false;
        }
        let Some(terrain) = ctx().try_terrain() else { return false };
        let alt = terrain.get_altitude(x, z);
        let sea = terrain.get_sea_level();
        if alt > sea {
            let Some(dm) = ctx().try_dispatch_manager() else { return false };
            let t = DispatchManagerDispatchType(this.protection_get_dispatch_type());
            let n = dm.get_dispatch_count(t).cast_unsigned();
            *full = n >= max.cast_unsigned();
            return true;
        }
        false
    }

    pub fn get_stations(&self, out: &mut Vec<Option<Rc<dyn OccupantInterface>>>) -> bool {
        let src = self.stations.borrow().clone();
        Self::copy_occupant_list(out, &src) != 0
    }

    /// Clears the destination (dropping its references) and copies the source, adding a reference to each entry.
    pub fn copy_occupant_list(
        dst: &mut Vec<Option<Rc<dyn OccupantInterface>>>,
        src: &[Option<Rc<dyn OccupantInterface>>],
    ) -> i32 {
        dst.clear();
        let mut n = 0i32;
        for o in src {
            dst.push(o.clone());
            n += 1;
        }
        n
    }

    /// Returns the sum of the quantities across stations. The running sum is not reset between stations.
    pub fn get_max_possible_dispatch_count(&self, this: &(impl ProtectionSimulatorHost + ?Sized)) -> i32 {
        let list = self.stations.borrow().clone();
        let mut count = 0u32;
        let mut sum = 0i32;
        for o in &list {
            this.get_dispatches_at_station(o.as_ref(), None, None, Some(&mut count));
            sum = sum.wrapping_add(count.cast_signed());
        }
        sum
    }

    /// Dispatches from the station nearest in 2D that has a free mask; if that station has a lot, the lot must have road access.
    pub fn dispatch_from_nearest_station(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        x: f32,
        z: f32,
        call: &mut u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let list = self.stations.borrow().clone();
        if list.is_empty() {
            *call = 0;
            return None;
        }
        let target = [x, z];
        let mut best_dist = f32::from_bits(0x7f7f_ffff);
        let mut best: Option<Rc<dyn OccupantInterface>> = None;
        for o in &list {
            let mut mask = 0u32;
            this.get_dispatches_at_station(o.as_ref(), Some(&mut mask), None, None);
            if mask == 0 {
                continue;
            }
            let occ = o.as_ref().expect("station null (the original crashes)");
            let lm = ctx().lot_manager();
            let lot = lm.get_occupant_lot(Some(occ));
            if let Some(lot) = lot
                && !lot.has_road_access()
            {
                continue;
            }
            let mut pos = [0f32; 3];
            occ.get_position(&mut pos);
            let p = [pos[0], pos[2]];
            let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_2d(&p, &target);
            if best_dist > d {
                best = Some(occ.clone());
            }
            best_dist = if d < best_dist { d } else { best_dist };
        }
        *call = 0;
        let best = best?;
        this.dispatch_from_station(&best, call);
        Some(best)
    }

    pub fn do_occupant_inserted(
        &self,
        this: &(impl ProtectionSimulatorHost + ?Sized),
        occ: &Rc<dyn OccupantInterface>,
    ) {
        if occ.get_type() != K_STATION_OCCUPANT_TYPE {
            return;
        }
        let mut ef = ProtectionEffect::default();
        if !this.protection_get_station_effect(occ, &mut ef) {
            return;
        }
        self.stations.borrow_mut().push(Some(occ.clone()));
        let mut count = 0u32;
        this.get_dispatches_at_station(Some(occ), None, None, Some(&mut count));
        let shift = u32::from(count.trunc::<u8>());
        this.protection_set_station_availability_flags(occ, 1u32.wrapping_shl(shift).wrapping_sub(1));
        // vector<bool>(ff0) in 64-bit words; the original writes outside the vector when base + i >= ff0, here the vector grows
        // (a memory-only divergence).
        let ff0 = self.next_free_call_number();
        let mut bits: Vec<u64> = vec![0; (ff0 as usize).div_ceil(64)];
        let mut base = 0u32;
        let list = self.stations.borrow().clone();
        for o in &list {
            if same_occ(o.as_ref(), occ) {
                continue;
            }
            let mut n = 0u32;
            this.get_dispatches_at_station(o.as_ref(), None, Some(&mut base), Some(&mut n));
            for i in 0..n {
                let k = u64::from(i) + u64::from(base);
                let w = (k >> 6) as usize;
                if w >= bits.len() {
                    bits.resize(w + 1, 0);
                }
                bits[w] |= 1u64 << (k & 63);
            }
        }
        let test = |k: u64| -> bool { bits.get((k >> 6) as usize).is_some_and(|w| (w >> (k & 63)) & 1 != 0) };
        let first: u32;
        if ff0 >= 2 {
            let mut start = 1u32;
            'outer: loop {
                let mut offset = 0u32;
                let mut candidate = 1u32;
                while offset < count {
                    if test(u64::from(offset) + u64::from(start)) {
                        let next_start = start.wrapping_add(offset).wrapping_add(1);
                        if next_start < ff0 {
                            start = next_start;
                            continue 'outer;
                        }
                        first = next_start;
                        break 'outer;
                    }
                    offset += 1;
                    candidate = start;
                }
                first = candidate;
                break;
            }
        } else {
            first = 1;
        }
        this.protection_set_station_base_call_number(occ, first);
        let end = first.wrapping_add(count);
        self.put_next_free_call_number(if ff0 >= end { ff0 } else { end });
        let budget = self.budget_sim.borrow().clone().expect("+0x90 null (the original crashes)");
        let mut item = BudgetSimulator_BudgetItem { department_id: base, local_funding: 0.0, ..Default::default() };
        if budget.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), self.budget_purpose(), &mut item)
            && let Some(dept) = budget.get_department_budget(item.department_id)
        {
            dept.add_locally_funded_object(occ.as_property_holder().as_ref(), self.budget_purpose());
        }
        self.update_both_grids_by_position(this, ef.x, ef.z, ef.radius);
    }

    /// The reference held by the list is released by dropping the `Rc` removed from the list.
    pub fn do_occupant_removed(&self, this: &(impl ProtectionSimulatorHost + ?Sized), occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() != K_STATION_OCCUPANT_TYPE {
            return;
        }
        let pos = self.stations.borrow().iter().position(|o| same_occ(o.as_ref(), occ));
        let Some(pos) = pos else { return };
        let removed = self.stations.borrow_mut().remove(pos);
        let budget = self.budget_sim.borrow().clone().expect("+0x90 null (the original crashes)");
        let mut item = BudgetSimulator_BudgetItem { local_funding: 0.0, ..Default::default() };
        if budget.get_budget_item_for_purpose(occ.as_property_holder().as_ref(), self.budget_purpose(), &mut item)
            && let Some(dept) = budget.get_department_budget(item.department_id)
        {
            dept.remove_locally_funded_object(occ.as_property_holder().as_ref(), self.budget_purpose());
        }
        let mut ef = ProtectionEffect::default();
        this.protection_get_station_effect(occ, &mut ef);
        self.update_both_grids_by_position(this, ef.x, ef.z, ef.radius);
        drop(removed);
    }

    pub fn do_occupant_changed(&self, this: &(impl ProtectionSimulatorHost + ?Sized), occ: &Rc<dyn OccupantInterface>) {
        if occ.get_type() != K_STATION_OCCUPANT_TYPE {
            return;
        }
        if !self.stations.borrow().iter().any(|o| same_occ(o.as_ref(), occ)) {
            return;
        }
        let mut ef = ProtectionEffect::default();
        this.protection_get_station_effect(occ, &mut ef);
        self.update_both_grids_by_position(this, ef.x, ef.z, ef.radius);
    }

    /// Zeroes the unadjusted protection grid and adds the effect of each station and each active dispatch (those whose dispatch info is available and whose `f10` is set).
    pub fn update_unadjusted_protection_grid(&self, this: &(impl ProtectionSimulatorHost + ?Sized)) {
        let grid = self.grid_i16();
        let k = grid.get_one_over_tract_width_x();
        let w = grid.get_tract_count_x();
        let h = grid.get_tract_count_z();
        grid.set_tract_values(0);
        let data = grid.get_grid_data();
        let mut ef = ProtectionEffect::default();
        let list = self.stations.borrow().clone();
        for o in &list {
            let occ = o.as_ref().expect("station null (the original crashes)");
            this.protection_get_station_effect(occ, &mut ef);
            add_radius_effect(
                &data,
                w,
                h,
                cvtt(ef.x * k),
                cvtt(ef.z * k),
                ef.radius * k,
                ef.value_c.to_f32_lossy(),
                ef.value_10.to_f32_lossy(),
            );
        }
        let Some(dm) = ctx().try_dispatch_manager() else { return };
        let t = DispatchManagerDispatchType(this.protection_get_dispatch_type());
        let n = dm.get_dispatch_count(t).cast_unsigned();
        // Stack allocator for unsigned ints (template arguments 64 and 1): only the memory changes.
        let mut ids = vec![0u32; n as usize];
        if n == 0 {
            return;
        }
        let mut got = n;
        dm.get_dispatch_id_array(t, &mut ids, &mut got);
        let mut info = DispatchManager_DispatchInfo::default();
        #[allow(
            clippy::needless_range_loop,
            reason = "the bound is the count the call returned, not the length of ids"
        )]
        for i in 0..got as usize {
            let ok = dm.get_dispatch_info(ids[i], &mut info);
            if info.state_is_5 && ok {
                this.protection_get_dispatch_effect(info.occupant.as_ref(), &mut ef);
                add_radius_effect(
                    &data,
                    w,
                    h,
                    cvtt(info.target_x * k),
                    cvtt(info.target_z * k),
                    ef.radius * k,
                    ef.value_c.to_f32_lossy(),
                    ef.value_10.to_f32_lossy(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test for the rounding and clamping in `adjust_cell`.
    #[test]
    fn adjust_cell_clamps_like_the_movd_trick() {
        assert_eq!(adjust_cell(0, 1.0), 0);
        assert_eq!(adjust_cell(100, 1.0), 100);
        assert_eq!(adjust_cell(300, 1.0), 255);
        assert_eq!(adjust_cell(-5, 1.0), 0);
    }
}

#[cfg(test)]
mod tests_daily;
#[cfg(test)]
mod tests_dispatch;
#[cfg(test)]
mod tests_support;
