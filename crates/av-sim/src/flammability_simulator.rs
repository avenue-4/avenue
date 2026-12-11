//! Two u8 tract grids: the raw flammability of what stands on each tract (kept current by occupant messages) and the flammability, recomputed for a few cells a day by the agent tick in a random order. Cells above a threshold become hotspots; at the end of each cycle the hotspots are merged into a list, and one random roll per cycle may start a fire on a random lot or on a hotspot.
//! Fields: the random generator, cached services, the two grids, the cycle's average, multiplier, sum and count, the new hotspots and the hotspot list, the tunables and the response curve.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ::av_lib::linear_random_iterator::LinearRandomIterator;
use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::RandomIterator;
use ::av_lib::occupant_filter::OccupantTypesFilter;
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
#[cfg(test)]
use framework::message2::Message2;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

/// COM class ID.
pub const CLSID_FLAMMABILITY_SIMULATOR: u32 = 0xe990_c045;
/// IID of the message target 2 interface, answered by the second interface sub-object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;

/// Occupant inserted; handled by `do_occupant_update` with add set to true.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
/// Occupant removed (DoOccupantUpdate(occ, false)).
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// The third occupant message `DoMessage` treats as an insertion.
pub const MSG_99EF1145: u32 = <msg::OccupantChanged as MessageId>::ID;
/// The two messages after which `DoMessage` rereads the ordinance factor (Init registers both).
pub const MSG_6716A4E5: u32 = <msg::SeasonChanged as MessageId>::ID;
pub const MSG_C2C09554: u32 = <msg::OrdinanceOn as MessageId>::ID;
/// Message with a LotInterface in its `Object`: the lot's building is recomputed.
pub const MSG_E99B3D4D: u32 = <msg::LotConditionChanged as MessageId>::ID;
/// The agent tick of SimulatorInterface (`DoMessage` -> `DoDailySimulation`).
pub const MSG_SIM_DAILY: u32 = <msg::Daily as MessageId>::ID;
/// The message `EndOfCycle` sends (`movl $0x8f415fe` into `SetType`).
pub const MSG_FLAMMABILITY_CYCLE: u32 = <msg::FlammabilityCycle as MessageId>::ID;

/// Occupant type ID for buildings; the simulator only considers three occupant types.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
pub const OCCUPANT_TYPE_A823821E: u32 = 0xa823_821e;
pub const OCCUPANT_TYPE_74758926: u32 = 0x7475_8926;

/// The magic of the original's float rounding: `bits(f + 12582912.0f) - 0x4b400000`.
const MAGIC: f32 = 12_582_912.0;
const MAGIC_BITS: i32 = 0x4b40_0000;

/// Hotspot: a tract and the number of cells merged into it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hotspot {
    pub x: i32,
    pub z: i32,
    pub count: i32,
}

/// Plain-data members of [`FlammabilitySimulator`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlammabilitySimulatorState {
    /// `initialized`.
    pub initialized: bool,
    /// The city's cell counts.
    pub cell_count_x: i32,
    /// `cell_count_z`.
    pub cell_count_z: i32,
    /// `average_flammability`.
    pub average_flammability: u8,
    /// The ordinance factor (times the season multiplier in season 2).
    pub multiplier: f32,
    /// Sum and count of the cycle (cells with a zone).
    pub sum: i32,
    /// `count`.
    pub count: i32,
    /// Multiplier in season 2.
    pub season_multiplier: f32,
    /// Multiplier of a lot with condition 4.
    pub condition_multiplier: f32,
    /// Multiplier of a cell without water.
    pub unwatered_multiplier: f32,
    /// Tract size of the grids.
    pub tract_size: u32,
    /// Days per cycle (cells per day = tracts / this).
    pub cycle_days: u32,
    /// Cells per day.
    pub cells_per_day: i32,
    /// Merge distance of the hotspots.
    pub hotspot_radius: i32,
    /// Threshold of a hotspot cell.
    pub hotspot_threshold: i32,
    /// Minimum count of a kept hotspot.
    pub hotspot_min_count: i32,
    /// Chance (percent) of the random lot fire.
    pub fire_chance: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<FlammabilitySimulatorState>();
};

plain_state_accessors!(FlammabilitySimulator, st, {
    initialized / put_initialized: bool,
    cell_count_x / put_cell_count_x: i32,
    cell_count_z / put_cell_count_z: i32,
    average_flammability / put_average_flammability: u8,
    multiplier / put_multiplier: f32,
    sum / put_sum: i32,
    count / put_count: i32,
    season_multiplier / put_season_multiplier: f32,
    condition_multiplier / put_condition_multiplier: f32,
    unwatered_multiplier / put_unwatered_multiplier: f32,
    tract_size / put_tract_size: u32,
    cycle_days / put_cycle_days: u32,
    cells_per_day / put_cells_per_day: i32,
    hotspot_radius / put_hotspot_radius: i32,
    hotspot_threshold / put_hotspot_threshold: i32,
    hotspot_min_count / put_hotspot_min_count: i32,
    fire_chance / put_fire_chance: f32,
});

/// Releases the random iterator and its vector, and clears and frees the hotspot list.
pub struct FlammabilitySimulator {
    /// Self handle: `target`, `end_of_cycle` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<FlammabilitySimulatorState>,
    ref_count: framework::refcount::RefCount,
    pub random: RefCell<Random>,
    /// A random iterator, created in the constructor.
    pub iterator: RefCell<RandomIterator>,
    city: RefCell<Option<Rc<dyn CityInterface>>>,
    ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    weather_sim: RefCell<Option<Rc<dyn WeatherSimulatorInterface>>>,
    plumbing_sim: RefCell<Option<Rc<dyn PlumbingSimulatorInterface>>>,
    ordinance_sim: RefCell<Option<Rc<dyn OrdinanceSimulatorInterface>>>,
    occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// Flammability values for the grid.
    pub flammability_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// The unprocessed flammability grid.
    pub raw_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A list of `Hotspot`: the cycle's cells above the threshold.
    pub new_hotspots: RefCell<Vec<Hotspot>>,
    /// A list of `Hotspot` (a Vec: the order is kept, nobody holds iterators).
    pub hotspots: RefCell<Vec<Hotspot>>,
    /// A `ResponseCurve`: hotspot count -> fire chance.
    pub response_curve: RefCell<Option<Box<ResponseCurve>>>,
}

framework::concrete_slot!(FlammabilitySimulator);

/// `SL::spMS2`: the framework's message server.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The occupant carried by the message in the occupant messages (see `AdvisorBase`).
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// The lot carried by the message, looked up for message 0xe818fced (`DoMessage`).
fn msg_lot(msg: &MessageRef) -> Option<Rc<dyn LotInterface>> {
    framework::message2::take_unknown::<dyn LotInterface>(&**msg)
}

// The av_lib has only the setters, so the property getter is inlined here as in
// `av_advisors::my_sim_pool`. The property lookup gives false when none is found
// and leaves the output alone.

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_i32;
use framework::cast::*;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::OccupantChanged,
    msg::SeasonChanged,
    msg::OrdinanceOn,
    msg::LotConditionChanged
];
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS_2: Subscriptions = subscriptions![
    msg::SeasonChanged,
    msg::OrdinanceOn,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::OccupantChanged,
    msg::LotConditionChanged
];

/// Reads a list of u32 values from the property holder: the vector is resized to the property's count and filled; returns true.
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

/// Evaluates the response curve at the given input, via the av_iface curve's `get_output_value`.
fn response_curve_output(curve: &ResponseCurve, input: f32) -> f32 {
    curve.get_output_value(input)
}

/// `bits(v + 12582912.0f) - 0x4b400000`: v rounded to nearest-even as the original does it.
fn magic_round(v: f32) -> i32 {
    ((v + MAGIC).to_bits().cast_signed()).wrapping_sub(MAGIC_BITS)
}

/// Scales a raw value to flammability: `round(raw * multiplier)`, floored at 0 and capped at 255.
fn scaled_raw(raw: u8, multiplier: f32) -> u8 {
    let v = magic_round(i32::from(raw).to_f32_lossy() * multiplier);
    let v = if v < 0 { 0 } else { v };
    if v >= 255 { 255 } else { v.trunc::<u8>() }
}

/// `new OccupantTypesFilter` with the types pushed in order (`ComputeTractRawFlammability`,
/// inline constructor; `AddRef` through the vtable, Release after the query: the Rc here).
fn new_types_filter(types: &[u32]) -> Rc<dyn OccupantFilterInterface> {
    let f = Rc::new(OccupantTypesFilter::default());
    f.types.borrow_mut().extend_from_slice(types);
    f
}

impl FlammabilitySimulator {
    /// Creates the simulator with the count and initialized flag at 0, a random generator seeded with 0, all other fields zeroed, the hotspot list empty, and a new random iterator in state 1, mode 1 (prime step), dirty, start 0, step 1.
    pub fn new() -> Rc<Self> {
        let it = RandomIterator { valid: 1, flags: 1, state: 1, current: 0, step: 1, ..Default::default() };
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                ref_count: framework::refcount::RefCount::new(0),
                random: RefCell::new(Random::new(0)),
                iterator: RefCell::new(it),
                city: RefCell::new(None),
                ms2: RefCell::new(None),
                weather_sim: RefCell::new(None),
                plumbing_sim: RefCell::new(None),
                ordinance_sim: RefCell::new(None),
                occupant_manager: RefCell::new(None),
                lot_manager: RefCell::new(None),
                flammability_grid: RefCell::new(None),
                raw_grid: RefCell::new(None),
                new_hotspots: RefCell::new(Vec::new()),
                hotspots: RefCell::new(Vec::new()),
                st: RefCell::new(FlammabilitySimulatorState {
                    initialized: false,
                    cell_count_x: 0,
                    cell_count_z: 0,
                    average_flammability: 0,
                    multiplier: 0.0,
                    sum: 0,
                    count: 0,
                    season_multiplier: 0.0,
                    condition_multiplier: 0.0,
                    unwatered_multiplier: 0.0,
                    tract_size: 0,
                    cycle_days: 0,
                    cells_per_day: 0,
                    hotspot_radius: 0,
                    hotspot_threshold: 0,
                    hotspot_min_count: 0,
                    fire_chance: 0.0,
                }),
                response_curve: RefCell::new(None),
            });
            FlammabilitySimulator::publish_concrete(&rc);
            rc
        }
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4FlammabilitySimulator outside its Rc") as TargetRef
    }

    fn flam_grid(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.flammability_grid.borrow().clone().expect("flammabilityGrid null (the original does not test)")
    }

    fn raw(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.raw_grid.borrow().clone().expect("this+0x88 null (the original does not test)")
    }

    /// The flammability grid itself (what `GetFlammabilityGrid`'s pointer is).
    pub fn flammability_grid_rc(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.flammability_grid.borrow().clone()
    }

    /// Sets the services Init takes from `SL` (from `city` through `lot_manager`), for callers that
    /// build the simulator outside the city (tests).
    pub fn set_services(
        &self,
        city: Option<Rc<dyn CityInterface>>,
        plumbing: Option<Rc<dyn PlumbingSimulatorInterface>>,
        lot_manager: Option<Rc<dyn LotManager>>,
    ) {
        *self.city.borrow_mut() = city;
        *self.plumbing_sim.borrow_mut() = plumbing;
        *self.lot_manager.borrow_mut() = lot_manager;
    }

    /// The u8 grid that Init creates inline: a new grid object with its vtables, CLSID 0x49b9e602, reference count 1, marked initialized, tract size set, instance ID set, and tract values reset to 0.
    fn new_grid(&self, instance: u32) -> Rc<dyn SimGridInterface<u8>> {
        let g = SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the grid.
        SimGridInterface::init(&*g);
        let g: Rc<dyn SimGridInterface<u8>> = g;
        g.set_tract_size(self.tract_size().cast_signed());
        g.set_instance_id(instance);
        g.set_tract_values(0);
        g
    }

    /// Reads the simulator's tunables from the exemplar 0x6534284a/0xe7e2c2db/0xa8f41ee3 in the resource manager (IID 0xa52160f5). Defaults are 40 days, multipliers 1.2/1.1/1.1, tract 1, radius 8, threshold 196, minimum 16 and chance 0.01. Floats come from properties 0xc9b40128, 0x29b40134 and 0x29b4013b; the three ints of 0x29b4013c (threshold, radius, minimum) are read when there are exactly 3; the chance comes from 0x29b4013e; and a new response curve from 0x29b4013d replaces (and deletes) the old one when present. Init ignores the lookup's result.
    pub fn read_simulator_tunable_values(&self) {
        self.put_cycle_days(40);
        self.put_season_multiplier(f32::from_bits(0x3f99_999a));
        self.put_condition_multiplier(f32::from_bits(0x3f8c_cccd));
        self.put_unwatered_multiplier(f32::from_bits(0x3f8c_cccd));
        self.put_tract_size(1);
        self.put_hotspot_radius(8);
        self.put_hotspot_threshold(196);
        self.put_hotspot_min_count(16);
        self.put_fire_chance(f32::from_bits(0x3c23_d70a));
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xa8f4_1ee3 };
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(any) = rm.get_resource(&key, 0xa521_60f5) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let mut f = self.season_multiplier();
        prop_f32(&*h, 0xc9b4_0128, &mut f);
        self.put_season_multiplier(f);
        let mut f = self.condition_multiplier();
        prop_f32(&*h, 0x29b4_0134, &mut f);
        self.put_condition_multiplier(f);
        let mut f = self.unwatered_multiplier();
        prop_f32(&*h, 0x29b4_013b, &mut f);
        self.put_unwatered_multiplier(f);
        let mut v: Vec<u32> = Vec::new();
        prop_u32s(&*h, 0x29b4_013c, &mut v);
        if v.len() == 3 {
            self.put_hotspot_threshold(v[0].cast_signed());
            self.put_hotspot_radius(v[1].cast_signed());
            self.put_hotspot_min_count(v[2].cast_signed());
        }
        let mut f = self.fire_chance();
        prop_f32(&*h, 0x29b4_013e, &mut f);
        self.put_fire_chance(f);
        *self.response_curve.borrow_mut() = None;
        if h.has_property(0x29b4_013d) {
            let mut c = Box::new(ResponseCurve::new());
            c.set_response_curve_data_from_key(&key, 0x29b4_013d);
            *self.response_curve.borrow_mut() = Some(c);
        }
    }

    /// Processes the cells for the day, as set by the per-day cell count. An exhausted iterator ends the cycle (end of cycle, then reset with true). A cell with raw 0 counts as 0 and its flammability is left alone; otherwise flammability is `round(raw * multiplier)`, multiplied again by the dry multiplier when the plumbing says the cell is not watered, capped at 255 (a negative value stays negative), stored, and a hotspot {x, z, 1} is recorded when above the threshold. Cells with a zone add to the cycle's sum and count. The day argument is unused.
    pub fn do_daily_simulation(&self, _day: u32) {
        let flam_grid = self.flam_grid();
        let flam = flam_grid.get_grid_data();
        let raw_grid = self.raw();
        let raw = raw_grid.get_grid_data();
        let mut n = self.cells_per_day();
        if n == 0 {
            return;
        }
        let zone_manager = ctx().try_zone_manager();
        while n != 0 {
            let (x, z) = loop {
                if let Some(c) = self.next_cell() {
                    break c;
                }
                self.end_of_cycle();
                self.iterator.borrow_mut().reset(true);
            };
            let r = raw[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()].get();
            let mut v = 0i32;
            if r != 0 {
                v = magic_round(i32::from(r).to_f32_lossy() * self.multiplier());
                let plumbing = self.plumbing_sim.borrow().clone().expect("this+0x60 null (the original does not test)");
                if !plumbing.is_cell_watered(x, z) {
                    v = magic_round(v.to_f32_lossy() * self.unwatered_multiplier());
                }
                if v >= 256 {
                    v = 255;
                }
                flam[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()].set(v.trunc::<u8>());
                if v > self.hotspot_threshold() {
                    self.new_hotspots.borrow_mut().push(Hotspot { x, z, count: 1 });
                }
            }
            let zm = zone_manager.as_ref().expect("SL::spZoneManager null (the original does not test)");
            if zm.get_zone_type(x, z) != 0 {
                self.put_count(self.count().wrapping_add(1));
                self.put_sum(self.sum().wrapping_add(v));
            }
            n -= 1;
        }
    }

    /// Steps the random cell iterator; in state 2 it is finished. Mode 1 (prime step): the index increments, and while below N, cur = (cur + step) % N, x = left + cur % width, z = top + cur / width. Mode 0: a stored cell the iterator packs into 16 bits, which holds only a city up to 256 cells wide (the simulator runs mode 1, so a wider city is walked by mode 1). The last cell sets state 2. Returns None once done, which makes the caller end the cycle.
    fn next_cell(&self) -> Option<(i32, i32)> {
        let mut it = self.iterator.borrow_mut();
        if it.valid == 2 {
            return None;
        }
        if it.flags != 0 {
            let n = it.modulus;
            let i = it.counter_30;
            it.counter_30 = i.wrapping_add(1);
            if i >= n {
                it.valid = 2;
                return None;
            }
            let left = it.rect.left;
            let cur = it.current.wrapping_add(it.step).wrapping_rem(n);
            it.current = cur;
            let w = 1i32.wrapping_sub(left).wrapping_add(it.rect.right);
            let x = cur.wrapping_rem(w).wrapping_add(left);
            let z = cur.wrapping_div(w).wrapping_add(it.rect.top);
            if i.wrapping_add(1) == n {
                it.valid = 2;
            }
            Some((x, z))
        } else {
            let size = (it.cells.len() as u64).trunc::<i32>();
            let i = it.counter_30;
            if i >= size {
                it.valid = 2;
                return None;
            }
            it.counter_30 = i + 1;
            let w = it.cells[i.wrap::<usize>()];
            if i + 1 == size {
                it.valid = 2;
            }
            Some((i32::from(w >> 8), i32::from(w & 0xff)))
        }
    }

    /// Handles only the three occupant types. Adding with raw 0 does nothing. The occupant's cell rect is shifted left by the raw grid's tract shift, and clipped to the city when it leaves it. Per cell, add keeps the larger raw, otherwise the tract's raw is recomputed; the flammability is the raw (the occupant's when adding) times the multiplier, clamped to 0..255.
    pub fn do_occupant_update(&self, occ: &Rc<dyn OccupantInterface>, add: bool) {
        match occ.get_type() {
            OCCUPANT_TYPE_A823821E | OCCUPANT_TYPE_74758926 | OCCUPANT_TYPE_BUILDING => {}
            _ => return,
        }
        let mut raw_flam = self.get_occupant_raw_flammability(occ);
        if raw_flam == 0 && add {
            return;
        }
        let raw_grid = self.raw();
        let raw = raw_grid.get_grid_data();
        let flam_grid = self.flam_grid();
        let flam = flam_grid.get_grid_data();
        let mut b = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
        occ.get_bounding_city_cells(&mut b);
        let shift = self.raw().get_tract_shift().cast_unsigned();
        let sh = |v: i32| if shift > 31 { 0 } else { ((v.cast_unsigned()) << shift).cast_signed() };
        let mut r = GridRect::<i32> { x1: sh(b.x1), y1: sh(b.y1), x2: sh(b.x2), y2: sh(b.y2) };
        let cx = self.cell_count_x();
        if r.x1 < 0 || r.y1 < 0 || r.x2 >= cx || r.y2 >= self.cell_count_z() {
            let clip = GridRect::<i32> { x1: 0, y1: 0, x2: cx - 1, y2: self.cell_count_z() - 1 };
            let a = GridRect::<i32> { x1: r.x1, y1: r.y1, x2: r.x2, y2: r.y2 };
            r.intersect_rect(&a, &clip);
        }
        if r.x1 > r.x2 {
            return;
        }
        let mut x = i64::from(r.x1);
        loop {
            let mut z = r.y1;
            if z <= r.y2 {
                let mut zi = i64::from(z) - 1;
                loop {
                    let cell = (zi + 1).wrap::<usize>();
                    if add {
                        let c = &raw[x.wrap::<usize>()][cell];
                        if c.get() < raw_flam {
                            c.set(raw_flam);
                        }
                    } else {
                        raw_flam = self.compute_tract_raw_flammability(x.trunc::<i32>(), z);
                        raw[x.wrap::<usize>()][cell].set(raw_flam);
                    }
                    let f = scaled_raw(raw_flam, self.multiplier());
                    flam[x.wrap::<usize>()][cell].set(f);
                    zi += 1;
                    z = z.wrapping_add(1);
                    if zi >= i64::from(r.y2) {
                        break;
                    }
                }
            }
            let more = x < i64::from(r.x2);
            x += 1;
            if !more {
                break;
            }
        }
    }

    /// Ends a cycle: the average is sum / count (integer division, 0 when there were no cells), and sum and count are reset. A standard message 0x8f415fe carrying this simulator and its unknown interface is sent to the message server. The history warehouse records the average (0x2a11cb48). Then the hotspot list is recomputed, the new hotspots are cleared, and a random firestart is tried.
    pub fn end_of_cycle(&self) {
        let c = self.count();
        let avg = if c == 0 { 0 } else { self.sum().wrapping_div(c).trunc::<u8>() };
        self.put_average_flammability(avg);
        self.put_sum(0);
        self.put_count(0);
        let ms2 = self.ms2.borrow().clone().expect("this+0x50 null (the original does not test)");
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn FlammabilitySimulatorInterface>);
        ms2.send(&msg::FlammabilityCycle { simulator_ptr: std::ptr::from_ref::<Self>(self) as u64, simulator });
        let hw = ctx().history_warehouse();
        hw.record_history_data(0x2a11_cb48, i32::from(avg));
        self.compute_hotspot_list();
        self.new_hotspots.borrow_mut().clear();
        self.try_random_firestart();
    }

    /// Clears the list. Each new hotspot merges into the first node closer than the radius, where the distance is |dx| + |dz| computed as `max_x - min_x - min_z + max_z`. The node's x and z become the count-weighted average (integer division) and its count rises by 1; otherwise the hotspot is appended. Afterwards, nodes below the minimum count are removed.
    pub fn compute_hotspot_list(&self) {
        let new = self.new_hotspots.borrow();
        let n = new.len().trunc::<i32>();
        let mut list = self.hotspots.borrow_mut();
        list.clear();
        let radius = self.hotspot_radius();
        for i in 0..n {
            let h = new[i.wrap::<usize>()];
            match list.iter_mut().find(|node| {
                let (min_x, max_x) = if h.x >= node.x { (node.x, h.x) } else { (h.x, node.x) };
                let (min_z, max_z) = if h.z >= node.z { (node.z, h.z) } else { (h.z, node.z) };
                let d = max_x.wrapping_sub(min_x).wrapping_sub(min_z).wrapping_add(max_z);
                d < radius
            }) {
                Some(node) => {
                    let c = node.count;
                    let c1 = c.wrapping_add(1);
                    node.x = node.x.wrapping_mul(c).wrapping_add(h.x).wrapping_div(c1);
                    node.z = node.z.wrapping_mul(c).wrapping_add(h.z).wrapping_div(c1);
                    node.count = c1;
                }
                None => {
                    list.push(h);
                }
            }
        }
        let min = self.hotspot_min_count();
        list.retain(|h| h.count >= min);
    }

    /// Does nothing in a tutorial. Rolls a uniform random value from 0 to 100 as a float. Below the chance tunable, a random lot's building burns at its position (flag 1). Otherwise, with hotspots and a curve, the hotspots are tried in a linearly random order (shuffled vector) until the curve's value for a hotspot's count passes the roll, and the center of that tract burns (flag 0). The fire is started through the disaster layer's fire manager (0x621cda33) by igniting the cell at x, z with the flag, and the cause is set to 5.
    pub fn try_random_firestart(&self) {
        let city = ctx().city();
        if let Some(t) = city.get_tutorial_system()
            && t.is_tutorial()
        {
            return;
        }
        let roll = self.random.borrow_mut().random_double_range_uniform(0.0, 100.0).to_f32_lossy();
        let mut cell_x = 0i32;
        let mut cell_z = 0i32;
        let mut by_lot = false;
        if self.fire_chance() > roll {
            let lm = ctx().lot_manager();
            if let Some(lot) = lm.get_random_lot()
                && let Some(b) = lot.get_building()
            {
                let occ = b.as_occupant();
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let c = self.city.borrow().clone().expect("this+0x40 null (the original does not test)");
                c.position_to_cell(pos[0], pos[2], &mut cell_x, &mut cell_z);
                by_lot = true;
            }
        }
        let flag = if by_lot {
            true
        } else {
            let n = self.hotspots.borrow().len();
            if n == 0 || self.response_curve.borrow().is_none() {
                return;
            }
            let mut it = LinearRandomIterator {
                state: 1,
                mode: 0,
                needs_rebuild: 1,
                vector_8: Vec::new(),
                count: n.trunc::<u32>(),
                position: 0,
                start: 0,
                step: 1,
            };
            it.reset(true);
            let mut flag = true;
            let mut found = false;
            if it.state != 2 {
                loop {
                    let idx: i32;
                    if it.mode == 0 {
                        let i = it.position.cast_signed();
                        if i >= it.vector_8.len().trunc::<i32>() {
                            it.state = 2;
                            break;
                        }
                        it.position = (i + 1).cast_unsigned();
                        idx = it.vector_8[i.wrap::<usize>()].cast_signed();
                    } else {
                        let i = it.position.cast_signed();
                        if i >= it.count.cast_signed() {
                            it.state = 2;
                            break;
                        }
                        let s = it.step.wrapping_add(it.start);
                        idx = s.wrapping_rem(it.count.cast_signed());
                        it.start = idx;
                        it.position = (i + 1).cast_unsigned();
                    }
                    if found {
                        break;
                    }
                    let h = self.hotspots.borrow()[idx.wrap::<usize>()];
                    let out = {
                        let curve = self.response_curve.borrow();
                        response_curve_output(curve.as_ref().unwrap(), h.count.to_f32_lossy())
                    };
                    if out > roll {
                        let ts = self.flam_grid().get_tract_size();
                        cell_x = h.x.wrapping_mul(ts).wrapping_add(ts / 2);
                        cell_z = h.z.wrapping_mul(ts).wrapping_add(ts / 2);
                        flag = false;
                        found = true;
                    }
                    if it.state == 2 {
                        break;
                    }
                }
            }
            if !found {
                return;
            }
            flag
        };
        let Some(layer) = city.get_disaster_layer() else { return };
        let mgr = layer.get_disaster_manager(0x621c_da33);
        let fire = mgr
            .and_then(|m| m.as_fire_manager())
            .expect("GZCOM_Interface<cISC4DisasterManagerFire> null (the original does not test)");
        fire.ignite_cell(cell_x.cast_unsigned(), cell_z.cast_unsigned(), flag, false, 0);
        fire.set_cause(5);
    }

    /// Raw flammability of an occupant. Buildings and 0xa823821e occupants use the lot's condition (when the condition is 4, the multiplier; otherwise 1.0); 0x74758926 uses 1.0; others use 0. The occupant's int property 0x29244db5 is multiplied by that factor and rounded, capped at 255, and is 0 unless the float bits pass the 0x4b400000 check.
    pub fn get_occupant_raw_flammability(&self, occ: &Rc<dyn OccupantInterface>) -> u8 {
        let mult: f32 = match occ.get_type() {
            OCCUPANT_TYPE_A823821E | OCCUPANT_TYPE_BUILDING => {
                let mut m = 1.0f32;
                let lm = self.lot_manager.borrow().clone().expect("this+0x78 null (the original does not test)");
                if let Some(lot) = lm.get_occupant_lot(Some(occ))
                    && lot.get_condition().0 == 4
                {
                    m = self.condition_multiplier();
                }
                m
            }
            OCCUPANT_TYPE_74758926 => 1.0,
            _ => return 0,
        };
        let mut value = 0i32;
        let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
        prop_i32(&*h, 0x2924_4db5, &mut value);
        let bits = (value.to_f32_lossy() * mult + MAGIC).to_bits().cast_signed();
        let diff = bits.wrapping_sub(MAGIC_BITS);
        let capped = if diff < 256 { diff } else { 255 };
        (if bits > MAGIC_BITS { capped } else { 0 }).trunc::<u8>()
    }

    /// Computes the raw flammability of a tract from the occupants of its cells, filtered to the three occupant types. The largest building raw wins; otherwise the largest 0xa823821e raw is used (considered only while no building was seen); otherwise the largest of the rest (while neither of the two was seen). Capped at 255, and 0 when not positive.
    pub fn compute_tract_raw_flammability(&self, x: i32, z: i32) -> u8 {
        let ts = self.tract_size().cast_signed();
        let x0 = x.wrapping_mul(ts);
        let z0 = z.wrapping_mul(ts);
        let lo = [x0, z0];
        let hi = [ts.wrapping_add(x0).wrapping_sub(1), ts.wrapping_add(z0).wrapping_sub(1)];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let filter = new_types_filter(&[OCCUPANT_TYPE_BUILDING, OCCUPANT_TYPE_74758926, OCCUPANT_TYPE_A823821E]);
        let om = self.occupant_manager.borrow().clone().expect("this+0x70 null (the original does not test)");
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), Some(&filter), 0xffff_ffff);
        drop(filter);
        let tract_raw = if list.is_empty() {
            0
        } else {
            let (mut b, mut p, mut o) = (0i32, 0i32, 0i32);
            for occ in &list {
                if occ.get_type() == OCCUPANT_TYPE_BUILDING {
                    let v = i32::from(self.get_occupant_raw_flammability(occ));
                    if b < v {
                        b = v;
                    }
                } else if occ.get_type() == OCCUPANT_TYPE_A823821E {
                    if b == 0 {
                        let v = i32::from(self.get_occupant_raw_flammability(occ));
                        if p < v {
                            p = v;
                        }
                    }
                } else if (p | b) == 0 {
                    let v = i32::from(self.get_occupant_raw_flammability(occ));
                    if o < v {
                        o = v;
                    }
                }
            }
            let other_max = if p > 0 { p } else { o };
            if b > 0 { b } else { other_max }
        };
        let r = if tract_raw > 254 { 255 } else { tract_raw.trunc::<u8>() };
        if tract_raw <= 0 { 0 } else { r }
    }

    /// Handles a message; always returns true.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            msg::LotConditionChanged(_) => {
                let Some(lot) = msg_lot(msg) else { return true };
                if let Some(b) = lot.get_building() {
                    let occ = b.as_occupant();
                    self.do_occupant_update(&occ, false);
                }
                true
            }
            msg::OccupantInserted(_) | msg::OccupantChanged(_) | msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1 null (the original does not test)");
                let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
                if h.has_property(0x0292_44db) {
                    return true;
                }
                self.do_occupant_update(&occ, t != MSG_OCCUPANT_REMOVED);
                true
            }
            msg::Daily(_) => {
                let day = msg.get_data(1).trunc::<u32>();
                self.do_daily_simulation(day);
                true
            }
            msg::SeasonChanged(_) | msg::OrdinanceOn(_) => {
                let ord = self.ordinance_sim.borrow().clone().expect("this+0x68 null (the original does not test)");
                let f = ord.get_cumulative_factor(0x28f4_2aa0, 0);
                let w = self.weather_sim.borrow().clone().expect("this+0x58 null (the original does not test)");
                let m = if w.get_current_season() == 2 { f * self.season_multiplier() } else { f };
                self.put_multiplier(m);
                true
            }
            _ => true,
        })
    }
}

impl Object for FlammabilitySimulator {
    // COM interface plumbing: interface answers the supported interface IDs, and AddRef and Release manage the reference count. Release decrements the count while it is 2 or more; at the last reference it shuts down and deletes the object (the last Rc's drop happens here) and returns 0.
    framework::interfaces! { FlammabilitySimulator [ref_count => FlammabilitySimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn FlammabilitySimulatorInterface,
        struct FlammabilitySimulator,
    } }
}

/// Exists only in Avenue, not in the original binary: the IID of the concrete
/// `FlammabilitySimulator` face (see its interface lookup).
/// Code that reads the class's own state asks for it by `query`
/// (the original holds the concrete pointer).
pub const IID_PORT_FLAMMABILITY_SIMULATOR: u32 = 0xffff_0d45;
impl framework::object::InterfaceId for FlammabilitySimulator {
    const IID: u32 = IID_PORT_FLAMMABILITY_SIMULATOR;
}
framework::role_slot!(FlammabilitySimulator);

impl FlammabilitySimulatorInterface for FlammabilitySimulator {
    /// Runs once. Sets up the tunables; registers the simulator's agent with the parameters target, 4, the simulator's name and 2; creates the message server with its six notifications; acquires the services; creates the two grids (instances 0x49d5b953 and 0x49d5b964); sets cells per day to tracts / days (integer division); sets the iterator's rect to the grid (0 when empty) and marks it dirty; and resets sum and count to 0.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.put_initialized(true);
        self.read_simulator_tunable_values();
        let sim = ctx().simulator();
        let target = self.target();
        sim.add_agent(Some(&target), 4, &EngineString::from("cSC4FlammabilitySimulator"), 2);
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            SUBSCRIPTIONS.add(&*ms2, &target);
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        let city = self.city.borrow().clone().expect("SL::spCity null (the original does not test)");
        self.put_cell_count_x(city.cell_count_x());
        self.put_cell_count_z(city.cell_count_z());
        if self.ordinance_sim.borrow().is_none() {
            *self.ordinance_sim.borrow_mut() = ctx().try_ordinance_sim();
        }
        if self.weather_sim.borrow().is_none() {
            *self.weather_sim.borrow_mut() = ctx().try_weather_sim();
        }
        if self.plumbing_sim.borrow().is_none() {
            *self.plumbing_sim.borrow_mut() = ctx().try_plumbing_sim();
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = ctx().try_lot_manager();
        }
        if self.flammability_grid.borrow().is_none() {
            let g = self.new_grid(0x49d5_b953);
            *self.flammability_grid.borrow_mut() = Some(g);
        }
        if self.raw_grid.borrow().is_none() {
            let g = self.new_grid(0x49d5_b964);
            *self.raw_grid.borrow_mut() = Some(g);
        }
        let g = self.flam_grid();
        let tracts = g.get_tract_count_x().wrapping_mul(g.get_tract_count_z());
        self.put_cells_per_day(tracts.wrapping_div(self.cycle_days().cast_signed()));
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        let mut it = self.iterator.borrow_mut();
        it.rect.left = 0;
        it.rect.top = 0;
        it.rect.right = if cx <= 0 { 0 } else { cx - 1 };
        it.rect.bottom = if cz <= 0 { 0 } else { cz - 1 };
        it.state = 1;
        drop(it);
        self.put_sum(0);
        self.put_count(0);
        true
    }

    /// Runs once. Deletes the curve; shuts down and releases each grid; releases the services; removes the six notifications; and removes the agent from the city's simulator.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        *self.response_curve.borrow_mut() = None;
        for slot in [&self.flammability_grid, &self.raw_grid] {
            let g = slot.borrow_mut().take();
            if let Some(g) = g {
                g.shutdown();
                framework::refcount::release(&*g); // Releases the grid.
            }
        }
        self.ordinance_sim.borrow_mut().take();
        self.weather_sim.borrow_mut().take();
        self.plumbing_sim.borrow_mut().take();
        self.city.borrow_mut().take();
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let target = self.target();
            SUBSCRIPTIONS_2.remove(&*ms2, &target);
        }
        self.occupant_manager.borrow_mut().take();
        self.lot_manager.borrow_mut().take();
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        true
    }

    /// Returns the flammability grid.
    fn get_flammability_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.flammability_grid.borrow().clone()
    }

    /// True when the cell is inside the city and its flammability is not 0.
    fn is_cell_flammable(&self, x: i32, z: i32) -> bool {
        if (z | x) < 0 || self.cell_count_x() <= x || self.cell_count_z() <= z {
            return false;
        }
        self.flam_grid().get_cell_value(x, z) != 0
    }

    /// Finds the hotspot with the largest count (the first one wins ties). If its tract value is 0, returns false. Otherwise outputs the value, and the x and z positions multiplied by the tract size, and returns true.
    fn get_flammability_hotspot(
        &self,
        out_value: Option<&mut u8>,
        out_x: Option<&mut i32>,
        out_z: Option<&mut i32>,
    ) -> bool {
        let list = self.hotspots.borrow();
        if list.is_empty() {
            return false;
        }
        let (mut best, mut value, mut bx, mut bz) = (0i32, 0u8, 0i32, 0i32);
        for h in list.iter() {
            if h.count > best {
                bx = h.x;
                bz = h.z;
                value = self.flam_grid().get_tract_value(bx, bz);
                best = h.count;
            }
        }
        if value == 0 {
            return false;
        }
        if let Some(a) = out_value {
            *a = value;
        }
        if let Some(a) = out_x {
            *a = self.flam_grid().get_tract_size().wrapping_mul(bx);
        }
        if let Some(a) = out_z {
            *a = self.flam_grid().get_tract_size().wrapping_mul(bz);
        }
        true
    }

    /// The average flammability, zero-extended to i32.
    fn get_average_flammability(&self) -> i32 {
        i32::from(self.average_flammability())
    }
}

impl MessageTarget2Interface for FlammabilitySimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl FlammabilitySimulator {
    /// Deserializes: accepts only version 2 (otherwise returns false). Reads the two grids through the serializable interface (IID 0xc9bd939a) without adding a reference, then the multiplier and average, then `count` nodes appended to the list (not cleared). A node the record cannot supply ends the read with false, so a corrupt count adds nothing past the record's end.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(version) });
        }
        let unk = s;
        // A null grid is a legitimate record entry; only a decode error fails the load.
        let Ok(fg) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<u8>>(unk, false) else {
            return Err(LoadError::StreamError);
        };
        let Ok(rg) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<u8>>(unk, false) else {
            return Err(LoadError::StreamError);
        };
        // The grids created by init define the extent the iterator walks: grids that disagree on it are refused.
        let extent = |g: &Rc<dyn SimGridInterface<u8>>| (g.get_tract_count_x(), g.get_tract_count_z());
        let current = self.flammability_grid.borrow().as_ref().map(extent);
        for g in [&fg, &rg].into_iter().flatten() {
            if current.is_some_and(|c| c != extent(g)) {
                return Err(LoadError::StreamError);
            }
        }
        if let (Some(fg), Some(rg)) = (&fg, &rg)
            && extent(fg) != extent(rg)
        {
            return Err(LoadError::StreamError);
        }
        *self.flammability_grid.borrow_mut() = fg;
        *self.raw_grid.borrow_mut() = rg;
        let mut f = self.multiplier();
        s.get_float32(&mut f);
        self.put_multiplier(f);
        let mut a = self.average_flammability();
        s.get_uint8(&mut a);
        self.put_average_flammability(a);
        let mut n = 0u32;
        s.get_uint32(&mut n);
        let mut h = Hotspot::default();
        // No pre-allocation from the stored count: a corrupt count stops at the end of the record,
        // and the loop never runs past the maximum vector size.
        for i in 0..n {
            if i >= ::av_lib::load_save_help::MAX_VECTOR_COUNT || s.get_error() {
                return Err(LoadError::StreamError);
            }
            if !(s.get_sint32(&mut h.x) && s.get_sint32(&mut h.z) && s.get_sint32(&mut h.count)) {
                return Err(LoadError::StreamError);
            }
            self.hotspots.borrow_mut().push(h);
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for FlammabilitySimulator {
    /// Serializes: version as u16 2, the two grids, the multiplier, the average, the hotspot list's size, and each node's x, z and count as signed 32-bit. The stream's error state is not checked.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let unk = s;
        let g = self.flammability_grid.borrow().clone();
        write_serializable_rc(unk, g.as_ref());
        let g = self.raw_grid.borrow().clone();
        write_serializable_rc(unk, g.as_ref());
        s.set_float32(self.multiplier());
        s.set_uint8(self.average_flammability());
        let list = self.hotspots.borrow();
        s.set_uint32(list.len().trunc::<u32>());
        for h in list.iter() {
            s.set_sint32(h.x);
            s.set_sint32(h.z);
            s.set_sint32(h.count);
        }
        !s.get_error()
    }

    /// Boolean form of `FlammabilitySimulator::read_checked` for the stream contract.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns the COM class ID.
        return CLSID_FLAMMABILITY_SIMULATOR
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_hotspots;
#[cfg(test)]
mod tests_save;
