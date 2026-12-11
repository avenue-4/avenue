//! Plumbing (water network) simulator.
//! Where this port departs from the original behaviour:
//! A null pointer that would be dereferenced without a check (the city, the Init services, the budget department, an occupant's holder) panics with the reason.
//! Memory that is not initialized starts at zero: the new object's allocation, the producer fields read from a save, and the int local in the producer reader.
//! A cell map or bitmap already allocated smaller than the new size panics on an out-of-range index instead of writing past its end.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

use ::av_automata::watercraft::SpiralIterator;
use ::av_lib::load_save_help::{
    LoadError, MAX_VECTOR_COUNT, ScanningIterator, read_bounded_count, read_i32_checked, read_u32_checked,
};

/// Querying the message-target interface returns this object's message-target part.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Class ID reported for the plumbing simulator.
pub const CLSID_PLUMBING_SIMULATOR: u32 = 0x0990c075;
/// Interface ID used when reading the two u8 grids back from a save.
pub const IID_SIM_GRID_U8: u32 = 0xc9bd939a;
/// Init creates the u8 sim grid and assigns it an instance ID.
pub const SIM_GRID_U8_CLSID: u32 = 0x49b9e602;
pub const GRID_58_ID: u32 = 0x49d5bb8c;
pub const WATERED_GRID_ID: u32 = 0x49d5bba1;
/// Init: `AddAgent` no spSimulator, nesta ordem de fases.
pub const AGENT_PHASES: [i32; 3] = [6, 4, 10];
/// Notifications sent to the message service during Init and Shutdown, in order.
pub const MESSAGES: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::ReloadTunables,
    msg::PipeBurst,
    msg::UtilityStatus,
    msg::SymmetricConnectionsDone
];
/// Init: `CreateDepartmentBudget`, `SetDepartmentName`, CreateLineItem(2) e `SetName`.
pub const DEPARTMENT_ID: (u32, u32) = (0xaa4014b4, 0x4a357eaf);
pub const DEPARTMENT_NAME: (u32, u32) = (0x6a3ff01c, 0x2a4937d3);
pub const LINE_ITEM_ID: u32 = 2;
pub const LINE_ITEM_NAME: (u32, u32) = (0x6a3ff01c, 0x8a75f61e);
/// Key of the tunables exemplar, looked up through the resource manager.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534284a, group_id: 0xe7e2c2db, instance_id: 0xc911e35b };
pub const PROP_FF8: u32 = 0x68f5436a;
pub const PROP_FFC: u32 = 0x68f5436b;
pub const PROP_F100: u32 = 0x68f5436c;
pub const PROP_F104: u32 = 0x68f5436d;
pub const PROP_F108: u32 = 0xaa161f81;
pub const PROP_F228: u32 = 0x8a235c56;
pub const PROP_F240: u32 = 0xea4025a9;
pub const PROP_F288: u32 = 0x8a84778f;
pub const PROP_CURVE_248: u32 = 0x6a410bf2;
pub const PROP_CURVE_1C0: u32 = 0x0911e2e8;
pub const PROP_CURVE_1E0: u32 = 0x0911e2e9;
pub const PROP_CURVE_268: u32 = 0xca7138c4;
/// Read: IIDs of the `WaterProducer`'s occupant, of the pipes (NetworkOccupantInterface) and of the department.
pub const IID_OCCUPANT: u32 = 0x26bb767e;
pub const IID_PIPE: u32 = 0x49c05b9f;
pub const IID_DEPARTMENT: u32 = 0x223e2b67;
/// Version of Write/Read (Uint16).
pub const SAVE_VERSION: u16 = 4;
/// Occupant type and property used for building consumption.
pub const BUILDING_OCCUPANT_TYPE: u32 = 0x278128a0;
pub const PROP_WATER_CONSUMPTION: u32 = 0xc8ed2d84;
/// Water-source type property, read as a u8, plus the curve and age used when updating production.
pub const PROP_WATER_SOURCE_TYPE: u32 = 0x48f23a7e;
pub const PROP_PRODUCTION_CURVE: u32 = 0x8a1e07ee;
pub const PROP_AGE: u32 = 0xc910b4cf;
/// Property that holds a water producer's age rate, used when aging producers.
pub const PROP_AGE_RATE: u32 = 0xea1cf220;
pub const PROP_AGE_CAPACITY: u32 = 0x08d9763d;
pub const PROP_AGE_WARN: u32 = 0xea1cf221;
pub const PROP_AGE_FAIL: u32 = 0xea1cf222;
/// Connection type used to find water connections to the city: 5.
pub const WATER_CONNECTION_TYPE: u32 = 5;

/// Kind of water source to look for. In the nearest-water lookup, 2 means do not search.
pub type WaterSourceType = i32;

/// One entry in the producer list: the producer's capacity, output and efficiency, and its occupant.
/// Written to and read from saves, and updated when production is recalculated and as the producer ages.
#[derive(Clone, Default)]
pub struct WaterProducer {
    pub x: i32,
    pub z: i32,
    pub lot_min_x: i32,
    pub lot_min_z: i32,
    pub lot_max_x: i32,
    pub lot_max_z: i32,
    /// Set when the water flood reaches this producer (idle states 2 to 4).
    /// The companion flag, set once water has been delivered (state 4), is also runtime-only and not saved.
    pub reached: u8,
    pub water_delivered: u8,
    /// Capacity of the producer, as an unsigned value in the original save format.
    /// The signed comparison in `UpdateWaterProduction` treats it as a signed value.
    pub capacity: i32,
    /// Production, stored as an unsigned 32-bit value in the save.
    pub production: u32,
    /// Efficiency, stored as a float; `UpdateWaterProduction` writes its bits directly.
    pub efficiency: f32,
    /// Whether the producer is polluted, stored as a byte.
    pub polluted: u8,
    /// Not saved.
    pub unused_2c: i32,
    /// The occupant building of this producer.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
}

pub type WaterProducerRef = Rc<RefCell<WaterProducer>>;

/// A point in the flood queue used by the idle step's pipe flood.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueuePoint {
    /// Cell coordinates, wide enough for cities up to 65536 cells a side (vanilla cities use 0..=255).
    pub x: u16,
    pub z: u16,
}

thread_local! {
    /// Set once the one-time static initialization has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Gets the exemplar property holder for a resource key, through the resource manager
/// and the exemplar's property holder interface.
fn exemplar_holder(key: &PersistResourceKey) -> Option<Rc<dyn PropertyHolderInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
    let exemplar = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>())?;
    Some(exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder"))
}

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_f32;

/// Reads a percentage property from a holder, returning whether it was found.
fn prop_percentage(h: &dyn PropertyHolderInterface, id: u32) -> Option<Percentage> {
    let mut out = Percentage::default();
    ::av_lib::property::PropertyHelp::get_property_value_percentage(h, id, &mut out).then_some(out)
}

/// Evaluates a response curve at an input value.
/// The curve type does not provide this yet, so it is computed here from the stored points.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

use framework::x86::cvttss2si as cvtt32;

fn pt(x: f32, y: f32) -> GridPoint<f32> {
    GridPoint { x, y }
}

/// Creates a new scanning iterator, with the frame counter set to 1, the left edge set to
/// the smallest i32, and the other bounds set to the limits of i32.
fn new_scanning_iterator() -> ScanningIterator {
    let mut it = ScanningIterator { value_c: 1, ..Default::default() };
    it.rect.left = i32::MIN;
    it.rect.top = i32::MIN;
    it.rect.right = i32::MAX;
    it.rect.bottom = i32::MAX;
    it
}

/// Searches the square of cells within `range` of (x, z), clamped to the map (the upper bound is never below the lower), walking outward in rings from the centre and stopping once it leaves the square.
/// The first cell with water returns its ring number; if none, -1. Index arithmetic wraps at 32 bits.
pub fn nearest_water_in(
    x: i32,
    z: i32,
    range: i32,
    size_x: i32,
    size_z: i32,
    mut has_water: impl FnMut(u32, u32) -> bool,
) -> i32 {
    let x1 = range.wrapping_add(x);
    let z1 = range.wrapping_add(z);
    let x0 = x.wrapping_sub(range).max(0);
    let z0 = z.wrapping_sub(range).max(0);
    let mut x1c = if x1 < size_x { x1 } else { size_x.wrapping_sub(1) };
    let mut z1c = if z1 < size_z { z1 } else { size_z.wrapping_sub(1) };
    let mut it = SpiralIterator { min_x: x0, min_z: z0, max_x: x1c, max_z: z1c, ..SpiralIterator::default() };
    if x1c < x0 {
        it.max_x = x0;
        x1c = x0;
    }
    if z1c < z0 {
        it.max_z = z0;
        z1c = z0;
    }
    it.cur_x = x;
    it.cur_z = z;
    it.ring_counter = 0;
    it.leg_end_x = x.wrapping_add(1);
    it.leg_end_z = z;
    it.mode = 1;
    it.leg_len = 1;
    it.blocked_mask = 0;
    it.state = 0;
    it.axis = 1;
    if x0 > x || z0 > z || x1c < x || z1c < z {
        it.state = 2;
        it.blocked_mask = 15;
    }
    let (mut cx, mut cz) = (0i32, 0i32);
    while it.get_next(&mut cx, &mut cz) {
        if has_water(cx.cast_unsigned(), cz.cast_unsigned()) {
            return it.ring_counter;
        }
    }
    -1
}

/// Plain-data core of [`PlumbingSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct PlumbingState {
    /// Set once initialization is done.
    pub initialized: bool,
    /// Set once the grids, map and bitmap are ready. Init sets it, and the read also turns it on.
    pub grids_ready: bool,
    /// Enabled flag, checked by `DoMessage` and `DoIdle`.
    pub enabled: u8,
    /// The random number generator.
    pub random: Option<Random>,
    /// Queues of points waiting to be processed.
    pub queue_68: VecDeque<QueuePoint>,
    pub queue_98: VecDeque<QueuePoint>,
    /// Map of cells, allocated as `cell_count_x * cell_count_z` bytes; None means null.
    pub cells: Option<Vec<u8>>,
    /// Cell counts along the X and Z axes.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    /// One-bit-per-cell bitmap, sized from `bitmap_size`; None means null.
    pub bitmap: Option<Vec<u32>>,
    /// Side length of the bitmap, the larger of the two cell counts.
    pub bitmap_size: i32,
    /// Cycle counter, stored as a signed 32-bit value in the save.
    pub cycle_count: i32,
    /// Average water pollution at the producers, computed by `UpdateWaterProduction`.
    pub average_pollution: u32,
    /// Tunable values: 7, 2, 1, 20 and 100.
    pub max_flood_rings: u32,
    pub nearest_water_range: u32,
    pub source_water_range: u32,
    pub far_water_percent: u32,
    pub pollution_threshold: u32,
    /// Idle state: 9 when constructed, 0 after Init and Read.
    pub idle_state: i32,
    /// Byte flags used by the simulator.
    pub dirty_flag: u8,
    pub age_producers_flag: u8,
    /// Water totals updated in `DoIdle`.
    pub source_water: u64,
    pub water_used_by_flood: u64,
    pub import_surplus: u64,
    pub ring_remaining: i32,
    pub ring_count: u32,
    pub ordinance_water_factor: f32,
    /// Cycle totals updated in `DoIdle`.
    pub cycle_capacity: u64,
    pub cycle_consumed: u64,
    pub cycle_imported: u64,
    pub cycle_exported: u64,
    /// Production capacity, consumed, imported, exported and demand totals; signed 64-bit, not
    /// saved.
    pub water_production_capacity: i64,
    pub water_consumed: i64,
    pub water_imported: i64,
    pub water_exported: i64,
    pub water_demand: i64,
    /// Pipe counts updated in `DoIdle`.
    pub watered_pipe_count: u32,
    pub unwatered_pipe_count: u32,
    /// Scanning iterator; None means null.
    pub scanning_iterator: Option<Box<ScanningIterator>>,
    /// Sint64, not saved with the game.
    pub upkeep_total: i64,
    /// Aging curve by funding, and aging curve by load.
    pub curve_1c0: ResponseCurve,
    pub curve_1e0: ResponseCurve,
    /// Number of pipes, number of distressed pipes, and number of burst pipes.
    pub num_pipes: u32,
    pub num_distressed_pipes: u32,
    pub num_burst_pipes: u32,
    /// Fraction of pipes in danger. `ApplyPipeFunding` subtracts the output of the
    /// `curve_268` curve and clamps the result to [0, 1].
    pub pipe_danger_fraction: f32,
    /// Burst factor, default 0.3.
    pub burst_factor: f32,
    /// Count of watered buildings, and the cycle buildings counter.
    pub num_buildings_total: i32,
    pub num_watered_buildings: i32,
    pub cycle_buildings: i32,
    pub cycle_watered_buildings: i32,
    /// Number of polluted water sources.
    pub num_polluted_water_sources: i32,
    /// Maximum funding, default 1.2.
    pub max_funding: Percentage,
    /// Funding to production curve, and the `curve_268` curve.
    pub curve_248: ResponseCurve,
    pub curve_268: ResponseCurve,
    pub pipe_upkeep_cost: f32,
}

impl PlumbingState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            grids_ready: false,
            enabled: 0,
            random: None,
            queue_68: VecDeque::new(),
            queue_98: VecDeque::new(),
            cells: None,
            cell_count_x: 0,
            cell_count_z: 0,
            bitmap: None,
            bitmap_size: 0,
            cycle_count: 0,
            average_pollution: 0,
            max_flood_rings: 7,
            nearest_water_range: 2,
            source_water_range: 1,
            far_water_percent: 20,
            pollution_threshold: 100,
            idle_state: 9,
            dirty_flag: 0,
            age_producers_flag: 0,
            source_water: 0,
            water_used_by_flood: 0,
            import_surplus: 0,
            ring_remaining: 0,
            ring_count: 0,
            ordinance_water_factor: 0.0,
            cycle_capacity: 0,
            cycle_consumed: 0,
            cycle_imported: 0,
            cycle_exported: 0,
            water_production_capacity: 0,
            water_consumed: 0,
            water_imported: 0,
            water_exported: 0,
            water_demand: 0,
            watered_pipe_count: 0,
            unwatered_pipe_count: 0,
            scanning_iterator: None,
            upkeep_total: 0,
            curve_1c0: ResponseCurve::new(),
            curve_1e0: ResponseCurve::new(),
            num_pipes: 0,
            num_distressed_pipes: 0,
            num_burst_pipes: 0,
            pipe_danger_fraction: 0.0,
            burst_factor: f32::from_bits(0x3e99_999a),
            num_buildings_total: 0,
            num_watered_buildings: 0,
            cycle_buildings: 0,
            cycle_watered_buildings: 0,
            num_polluted_water_sources: 0,
            max_funding: Percentage(f32::from_bits(0x3f99_999a)),
            curve_248: ResponseCurve::new(),
            curve_268: ResponseCurve::new(),
            pipe_upkeep_cost: 0.0,
        }
    }
}

/// PlumbingSimulator (sizeof 0x290). The plain data lives in [`PlumbingState`]; what holds service pointers, occupants or producers stays here behind its own cell.
pub struct PlumbingSimulator {
    /// Self handle: `as_target`, `idle_end_cycle` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// Reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The city this simulator belongs to.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The message server this simulator is registered with.
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    /// The occupant manager, obtained from the city through `GetOccupantManager`.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The pollution simulator, obtained from the city through `GetPollutionSimulator`.
    pub pollution_simulator: RefCell<Option<Rc<dyn PollutionSimulatorInterface>>>,
    /// The neighbors simulator, obtained from the city through `GetNeighborsSimulator`.
    pub neighbors_simulator: RefCell<Option<Rc<dyn NeighborsSimulatorInterface>>>,
    /// Grid of u8 values, keyed by the grade tag 0x49d5bb8c.
    pub grid_58: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// The watered grid, keyed by the tag 0x49d5bba1.
    pub watered_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// The budget department.
    pub department: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// List of water producers. Its length is the number of water sources, kept in `idle_state`'s
    /// neighbor count.
    pub producers: RefCell<Vec<WaterProducerRef>>,
    /// The water producer currently being scanned, a node of the producer list.
    pub current_producer: RefCell<Option<WaterProducerRef>>,
    /// A list of pipe occupants (may hold null entries).
    pub pipes: RefCell<Vec<Option<Rc<dyn NetworkOccupantInterface>>>>,
    /// Where each pipe sits in [`Self::pipes`], so adding or removing a pipe needs no walk of the list.
    /// Kept in step with the list by [`Self::append_pipe`] and the removal in [`Self::do_pipe_changed`].
    pipe_index: RefCell<PipeIndex>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<PlumbingState>,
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

impl PlumbingSimulator {
    state_accessors! {
        initialized, set_initialized: bool;
        grids_ready, set_grids_ready: bool;
        enabled, set_enabled: u8;
        cell_count_x, set_cell_count_x: i32;
        cell_count_z, set_cell_count_z: i32;
        bitmap_size, set_bitmap_size: i32;
        cycle_count, set_cycle_count: i32;
        average_pollution, set_average_pollution: u32;
        max_flood_rings, set_max_flood_rings: u32;
        nearest_water_range, set_nearest_water_range: u32;
        source_water_range, set_source_water_range: u32;
        far_water_percent, set_far_water_percent: u32;
        pollution_threshold, set_pollution_threshold: u32;
        idle_state, set_idle_state: i32;
        dirty_flag, set_dirty_flag: u8;
        age_producers_flag, set_age_producers_flag: u8;
        source_water, set_source_water: u64;
        water_used_by_flood, set_water_used_by_flood: u64;
        import_surplus, set_import_surplus: u64;
        ring_remaining, set_ring_remaining: i32;
        ring_count, set_ring_count: u32;
        ordinance_water_factor, set_ordinance_water_factor: f32;
        cycle_capacity, set_cycle_capacity: u64;
        cycle_consumed, set_cycle_consumed: u64;
        cycle_imported, set_cycle_imported: u64;
        cycle_exported, set_cycle_exported: u64;
        water_production_capacity, set_water_production_capacity: i64;
        water_consumed, set_water_consumed: i64;
        water_imported, set_water_imported: i64;
        water_exported, set_water_exported: i64;
        water_demand, set_water_demand: i64;
        watered_pipe_count, set_watered_pipe_count: u32;
        unwatered_pipe_count, set_unwatered_pipe_count: u32;
        upkeep_total, set_upkeep_total: i64;
        num_pipes, set_num_pipes: u32;
        num_distressed_pipes, set_num_distressed_pipes: u32;
        num_burst_pipes, set_num_burst_pipes: u32;
        pipe_danger_fraction, set_pipe_danger_fraction: f32;
        burst_factor, set_burst_factor: f32;
        num_buildings_total, set_num_buildings_total: i32;
        num_watered_buildings, set_num_watered_buildings: i32;
        cycle_buildings, set_cycle_buildings: i32;
        cycle_watered_buildings, set_cycle_watered_buildings: i32;
        num_polluted_water_sources, set_num_polluted_water_sources: i32;
        max_funding, set_max_funding: Percentage;
        pipe_upkeep_cost, set_pipe_upkeep_cost: f32;
    }
}

impl PlumbingSimulator {
    /// Creates the simulator with every field zeroed, then sets the default tunables (7, 2, 1, 20 and 100).
    /// The idle state machine starts at state 9 with a zero wait counter; two float defaults are 0.3 and 1.2. Lists and curves start empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(PlumbingState::new()),
            ref_count: framework::refcount::RefCount::new(0),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            pollution_simulator: RefCell::new(None),
            neighbors_simulator: RefCell::new(None),
            grid_58: RefCell::new(None),
            watered_grid: RefCell::new(None),
            department: RefCell::new(None),
            producers: RefCell::new(Vec::new()),
            current_producer: RefCell::new(None),
            pipes: RefCell::new(Vec::new()),
            pipe_index: RefCell::new(PipeIndex::default()),
        })
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// Steps the scanning iterator once; the state is borrowed only for the step.
    fn scan_next_state(&self) -> Option<(i32, i32)> {
        scan_next(self.st.borrow_mut().scanning_iterator.as_mut().expect(SCANNING_ITERATOR_NULL))
    }

    /// Restarts the scanning iterator; the state is borrowed only for the reset.
    fn scan_reset_state(&self) {
        scan_reset(self.st.borrow_mut().scanning_iterator.as_mut().expect(SCANNING_ITERATOR_NULL));
    }

    fn city_ref(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("spCity (+0x28) null (the original does not test)")
    }

    fn department_ref(&self) -> Rc<dyn DepartmentBudgetInterface> {
        self.department.borrow().clone().expect("department (+0xf0) null (the original does not test)")
    }

    /// The inline sim grid built by Init (88 bytes). Its tract size and tract values are set
    /// to 1 and 0, and its instance ID is set after creation.
    fn new_grid(id: u32) -> Rc<dyn SimGridInterface<u8>> {
        let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Takes an extra reference to a sim grid; the grid is shut down when its last reference is released.
        g.init();
        let g: Rc<dyn SimGridInterface<u8>> = g;
        g.set_tract_size(1);
        g.set_instance_id(id);
        g.set_tract_values(0);
        g
    }

    /// Curves start with default points: (0,1),(1,1) for the first two and (0,-0.02),(120,0.01) for the third.
    /// Then tunables are read from properties and curves from the exemplar by key; a curve left empty goes back to (0,0),(100,100).
    /// Always returns 0, since the local list is never empty at the end.
    pub fn read_simulator_tunable_values(&self) -> i32 {
        let one = [pt(0.0, 1.0), pt(1.0, 1.0)];
        self.st.borrow_mut().curve_1c0.set_response_curve_data(&one);
        self.st.borrow_mut().curve_1e0.set_response_curve_data(&one);
        self.st.borrow_mut().curve_268.set_response_curve_data(&[pt(0.0, -0.02), pt(120.0, 0.01)]);
        let Some(holder) = exemplar_holder(&TUNING_KEY) else { return 0 };
        let h = &*holder;
        let ranges: [(u32, u32, fn(&Self, u32)); 5] = [
            (PROP_FF8, self.max_flood_rings(), Self::set_max_flood_rings),
            (PROP_FFC, self.nearest_water_range(), Self::set_nearest_water_range),
            (PROP_F100, self.source_water_range(), Self::set_source_water_range),
            (PROP_F104, self.far_water_percent(), Self::set_far_water_percent),
            (PROP_F108, self.pollution_threshold(), Self::set_pollution_threshold),
        ];
        for (id, mut v, set) in ranges {
            prop_u32(h, id, &mut v);
            set(self, v);
        }
        let mut f = self.burst_factor();
        prop_f32(h, PROP_F228, &mut f);
        self.set_burst_factor(f);
        let mut p = self.max_funding();
        if let Some(v) = prop_percentage(h, PROP_F240) {
            p = v;
        }
        self.set_max_funding(p);
        let mut f = self.pipe_upkeep_cost();
        prop_f32(h, PROP_F288, &mut f);
        self.set_pipe_upkeep_cost(f);
        let fallback = [pt(0.0, 0.0), pt(100.0, 100.0)];
        for (which, id) in [(0, PROP_CURVE_248), (1, PROP_CURVE_1C0), (2, PROP_CURVE_1E0)] {
            let mut st = self.st.borrow_mut();
            let c = match which {
                0 => &mut st.curve_248,
                1 => &mut st.curve_1c0,
                _ => &mut st.curve_1e0,
            };
            c.set_response_curve_data_from_key(&TUNING_KEY, id);
            if c.data.is_empty() {
                c.set_response_curve_data(&fallback);
            }
        }
        self.st.borrow_mut().curve_268.set_response_curve_data_from_key(&TUNING_KEY, PROP_CURVE_268);
        0
    }

    /// Writes a water producer to the stream: six signed 32-bit fields, two unsigned 32-bit fields, then the occupant via its serializer. Returns true.
    pub fn write_water_producer(&self, s: &dyn OStream, wp: &WaterProducer) -> bool {
        s.set_sint32(wp.x);
        s.set_sint32(wp.z);
        s.set_sint32(wp.lot_min_x);
        s.set_sint32(wp.lot_min_z);
        s.set_sint32(wp.lot_max_x);
        s.set_sint32(wp.lot_max_z);
        s.set_uint32(wp.capacity.cast_unsigned());
        s.set_uint32(wp.production);
        ::av_lib::load_save::write_serializable_rc(s, wp.occupant.as_ref());
        true
    }

    /// Reads a water producer, mirroring the writer; some fields are read through a scratch int between reads.
    /// The occupant is read with interface ID 0x26bb767e. Returns true.
    pub fn read_water_producer(&self, s: &dyn IStream, wp: &mut WaterProducer) -> bool {
        s.get_sint32(&mut wp.x);
        s.get_sint32(&mut wp.z);
        let mut l36 = 0i32;
        s.get_sint32(&mut l36);
        wp.lot_min_x = l36;
        s.get_sint32(&mut l36);
        wp.lot_min_z = l36;
        s.get_sint32(&mut l36);
        wp.lot_max_x = l36;
        s.get_sint32(&mut l36);
        wp.lot_max_z = l36;
        let mut cap = wp.capacity.cast_unsigned();
        s.get_uint32(&mut cap);
        wp.capacity = cap.cast_signed();
        s.get_uint32(&mut wp.production);
        wp.occupant = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        true
    }

    /// Nearest-water lookup. Type 2 does not search and returns 0. Without a city terrain it returns -1.
    /// Otherwise it runs [`nearest_water_in`] over the city's grid size, using the water check on each cell.
    pub fn nearest_water(&self, x: i32, z: i32, ty: WaterSourceType, range: i32) -> i32 {
        if ty == 2 {
            return 0;
        }
        let Some(terrain) = self.city_ref().get_terrain() else { return -1 };
        let w = terrain.cell_count_x();
        let h = terrain.cell_count_z();
        nearest_water_in(x, z, range, w, h, |cx, cz| terrain.cell_has_water(cx, cz))
    }

    /// Recalculates every water producer's output and efficiency, in list order, and the total water.
    /// The total starts at zero and each producer's cell water value is added to it; at the end it is divided by the number of producers.
    /// The funding percentage times 100 is read from a response curve to give a base factor.
    /// A producer whose lot needs power but has none produces 0 with efficiency 0.
    /// Otherwise its capacity depends on the source type: type 1 uses the nearest-water search within its range (capacity if water is found, else 0); any other nonzero type uses its capacity; type 0 scales it: -1 gives 0, below 2 keeps it, otherwise capacity times a stored percentage divided by 100 (unsigned).
    /// If capacity is positive and pollution is above a stored threshold (compared unsigned), the producer is counted as polluted, flagged, and gets efficiency 0.
    /// Otherwise efficiency is the base factor times 0.01, further multiplied by an age curve if that property is present.
    /// Production is capacity times efficiency, truncated to an integer.
    pub fn update_water_production(&self) {
        self.set_average_pollution(0);
        let pct = self.department_ref().get_funding_percentage().0;
        let out = curve_output(&self.st.borrow().curve_248, pct * 100.0f32);
        let lot_manager = ctx().try_lot_manager();
        self.set_num_polluted_water_sources(0);
        let producers = self.producers.borrow().clone();
        if producers.is_empty() {
            return;
        }
        let eff = out * 0.01f32;
        let mut counter: i32 = 0;
        for node in &producers {
            let (cap, x, z, occupant) = {
                let wp = node.borrow();
                (
                    wp.capacity,
                    wp.x,
                    wp.z,
                    wp.occupant.clone().expect("WaterProducer without an occupant (the original does not test it)"),
                )
            };
            let holder = occupant.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let mut pollution = 0i32;
            self.pollution_simulator.borrow().clone().expect("pollution simulator (+0x40) is null").get_water_value(
                x.cast_unsigned(),
                z.cast_unsigned(),
                &mut pollution,
            );
            self.set_average_pollution(self.average_pollution().wrapping_add(pollution.cast_unsigned()));
            let lot = lot_manager.as_ref().expect("SL::spLotManager null").get_occupant_lot(Some(&occupant));
            let unpowered = lot.as_ref().is_some_and(|l| l.get_needs_power() && !l.get_has_power());
            let (production, efficiency) = if unpowered {
                (0i32, 0.0f32)
            } else {
                let mut ty = 0u32;
                let mut decided: Option<i32> = None;
                if let Some(p) = holder.get_property(PROP_WATER_SOURCE_TYPE) {
                    let t = p.get_property_value_mut().as_uint8_2();
                    ty = u32::from(t);
                    if t == 1 {
                        let r = self.nearest_water(x, z, 1, self.source_water_range().cast_signed());
                        decided = Some(if r == -1 { 0 } else { cap });
                    } else if t != 0 {
                        decided = Some(cap);
                    }
                }
                let usable = if let Some(v) = decided {
                    v
                } else {
                    let r = self.nearest_water(x, z, ty.cast_signed(), self.nearest_water_range().cast_signed());
                    if r == -1 {
                        0
                    } else if r < 2 {
                        cap
                    } else {
                        (self.far_water_percent().wrapping_mul(cap.cast_unsigned()) / 100).cast_signed()
                    }
                };
                node.borrow_mut().polluted = 0;
                let mut f = eff;
                if cap > 0 && pollution.cast_unsigned() > self.pollution_threshold() {
                    self.set_num_polluted_water_sources(self.num_polluted_water_sources() + 1);
                    node.borrow_mut().polluted = 1;
                    f = 0.0;
                }
                if let Some(p) = holder.get_property(PROP_PRODUCTION_CURVE) {
                    let mut curve = ResponseCurve::new();
                    curve.set_response_curve_data_from_property(Some(&*p));
                    let mut age = 0.0f32;
                    prop_f32(&*holder, PROP_AGE, &mut age);
                    let o = curve_output(&curve, age);
                    f *= o;
                }
                (cvtt32(usable.to_f32_lossy() * f), f)
            };
            {
                let mut wp = node.borrow_mut();
                wp.production = production.cast_unsigned();
                wp.efficiency = efficiency;
            }
            counter = counter.wrapping_sub(1);
        }
        if counter != 0 {
            let n = counter.wrapping_neg().cast_unsigned();
            self.set_average_pollution(self.average_pollution() / n);
        }
    }

    /// Sets x and z to the cell of a neighbor connection, clamped to the city's valid range (0 up to the cell count minus one). Does nothing if the connection is missing.
    pub fn get_connection_cell(&self, conn: Option<&Rc<dyn NeighborConnectionInterface>>, x: &mut i32, z: &mut i32) {
        let Some(conn) = conn else { return };
        let city = self.city_ref();
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        conn.get_connection_cell(x, z);
        if *x < 0 {
            *x = 0;
        }
        if *z < 0 {
            *z = 0;
        }
        if *x >= w {
            *x = w.wrapping_sub(1);
        }
        if *z >= h {
            *z = h.wrapping_sub(1);
        }
    }

    /// Checks whether any water connection to the city lies on the current network.
    /// The first connection whose cell is set in the network bitmap returns true; when mark is set, that connection is marked as visited this cycle. Returns false if none match.
    /// The city's cell counts are queried but not used.
    pub fn is_neighbor_connected_to_current_network(
        &self,
        region_city: Option<&Rc<dyn RegionalCityInterface>>,
        mark: bool,
    ) -> bool {
        let city = self.city_ref();
        city.cell_count_x();
        city.cell_count_z();
        let mut list: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        self.neighbors_simulator
            .borrow()
            .clone()
            .expect("neighbors simulator (+0x48) null")
            .get_connections_of_type_to_city(
                NeighborsSimulator_ConnectionType(WATER_CONNECTION_TYPE),
                region_city,
                &mut list,
            );
        for conn in &list {
            let (mut x, mut z) = (0i32, 0i32);
            self.get_connection_cell(Some(conn), &mut x, &mut z);
            let hit = {
                let side = self.bitmap_size();
                let st = self.st.borrow();
                ::av_lib::su_bitmaps::bit1_pixel_test(st.bitmap.as_deref().expect("bitmap (+0xd8) null"), side, x, z)
            };
            if hit {
                if mark {
                    conn.set_visited_this_cycle(true);
                }
                return true;
            }
        }
        false
    }

    /// Returns the total consumption of the building occupants in the cell at (x, z): for each occupant of the building type, its consumption property is added when present.
    /// Occupant references are released after reading.
    pub fn building_consumption(&self, x: i32, z: i32) -> i32 {
        let cell = [x, z];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        self.occupant_manager
            .borrow()
            .clone()
            .expect("occupant manager (+0x38) null")
            .get_occupants_by_standard_city_cells(
                &mut list,
                Some(&cell),
                Some(&cell),
                BUILDING_OCCUPANT_TYPE,
                0xffff_ffff,
            );
        let mut sum = 0i32;
        for occ in &list {
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let mut v = 0u32;
            let ok = prop_u32(&*holder, PROP_WATER_CONSUMPTION, &mut v);
            sum = sum.wrapping_add(if ok { v.cast_signed() } else { 0 });
        }
        sum
    }

    /// ORs `value` into every grid cell covered by the occupant.
    /// The area runs from the tract of the bounding box's minimum corner to an exclusive end: the lot's bounding rectangle end plus one when a lot exists at the occupant's position, otherwise the tract of the maximum corner.
    pub fn fill_grid_at_occupant(&self, grid: &dyn SimGridInterface<u8>, occupant: &dyn OccupantInterface, value: u8) {
        let data = grid.get_grid_data();
        let mut min = [0.0f32; 3];
        let mut max = [0.0f32; 3];
        occupant.get_bounding_box(&mut min, &mut max);
        let (mut x0, mut z0) = (0i32, 0i32);
        grid.position_to_tract(min[0], min[2], &mut x0, &mut z0);
        let lot = ctx().lot_manager().get_lot(x0, z0, false);
        let (mut x1, mut z1) = (0i32, 0i32);
        match lot {
            None => grid.position_to_tract(max[0], max[2], &mut x1, &mut z1),
            Some(lot) => {
                let mut r = GridRect::<i32>::default();
                lot.get_bounding_rect(&mut r);
                x0 = r.x1;
                z0 = r.y1;
                x1 = r.x2.wrapping_add(1);
                z1 = r.y2.wrapping_add(1);
            }
        }
        let rows = &data;
        let mut x = x0;
        while x < x1 {
            let mut z = z0;
            while z < z1 {
                rows[x.wrap::<usize>()][z.wrap::<usize>()]
                    .set(rows[x.wrap::<usize>()][z.wrap::<usize>()].get() | value);
                z += 1;
            }
            x += 1;
        }
    }

    /// Ages a water producer. Its load is capacity divided by production when both are positive, otherwise 0.
    /// Reads age, rate, capacity and the warning and failure levels (both defaulting to 99.0) from the occupant's holder.
    /// The new age is the load curve at the load, times the funding curve at the funding value times the rate, plus the old age; it is stored in the age property.
    /// If the new age reaches the failure level, the occupant's lot gets condition 4; otherwise if it reaches the warning level, condition 2. NaN never triggers either.
    pub fn age_water_producer(&self, wp: &WaterProducer) {
        let mut age = 0.0f32;
        let mut rate = 0.0f32;
        let production = wp.production.cast_signed();
        let mut capacity = 0i32;
        let mut warn = 99.0f32;
        let mut fail = 99.0f32;
        let pct = self.department_ref().get_funding_percentage().0;
        let occupant = wp.occupant.clone().expect("WaterProducer without an occupant (the original does not test it)");
        let holder = occupant.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let h = &*holder;
        prop_f32(h, PROP_AGE, &mut age);
        prop_f32(h, PROP_AGE_RATE, &mut rate);
        prop_i32(h, PROP_AGE_CAPACITY, &mut capacity);
        prop_f32(h, PROP_AGE_WARN, &mut warn);
        prop_f32(h, PROP_AGE_FAIL, &mut fail);
        let load =
            if production > 0 && capacity > 0 { capacity.to_f32_lossy() / production.to_f32_lossy() } else { 0.0f32 };
        let a = curve_output(&self.st.borrow().curve_1c0, pct) * rate;
        let b = curve_output(&self.st.borrow().curve_1e0, load) * a + age;
        age = b;
        ::av_lib::property::PropertyHelp::set_property_value_float32(h, PROP_AGE, b);
        if !(age >= fail) && !(age >= warn) {
            return;
        }
        let lot_manager = ctx().try_lot_manager();
        let mut pos = [0.0f32; 3];
        occupant.get_position(&mut pos);
        let (mut x, mut z) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut x, &mut z);
        let Some(lot) = lot_manager.expect("SL::spLotManager null").get_lot(x, z, false) else { return };
        let condition = if age >= fail {
            4
        } else if age >= warn {
            2
        } else {
            return;
        };
        lot.set_condition(Lot_BuildingCondition(condition));
    }
}

/// `DoIdle` calls `FindDeals` on the neighbors simulator for the water deals. The import
/// deal adds to `imported`, and the export deal adds to `exported`.
pub const DEAL_WATER_IMPORT: u32 = 0x4773_ffe2;
pub const DEAL_WATER_EXPORT: u32 = 0x4773_ffe3;
/// `DoIdle` state 0: the cumulative water ordinance factor goes to `curve_1c0`.
pub const ORDINANCE_WATER_FACTOR: u32 = 0xa8f4_eb0c;
/// `DoIdle` state 4: SetPropertyValue(uint) of the water delivered to each producer (state 8 reads it back).
pub const PROP_WATER_DELIVERED: u32 = 0x08d9_763d;
/// `DoIdle` state 8: cost per unit (float), maintenance cost (long long; `DoBuildingChanged` also writes it),
/// the cost curve by age and the purpose of the budget item.
pub const PROP_UPKEEP_PER_UNIT: u32 = 0xea1e_3c53;
pub const PROP_UPKEEP_COST: u32 = 0x2a58_d350;
pub const PROP_UPKEEP_CURVE: u32 = 0x0911_e2e7;
pub const BUDGET_PURPOSE_WATER: u32 = 0xca58_c9d5;
/// `DoIdle` state 8: the message type of the message posted on `ms2`.
pub const MSG_WATER_UPDATED: u32 = <msg::WaterUpdated as MessageId>::ID;
/// `DoIdle` state 8: `RecordHistoryData` on the history warehouse, in this order: capacity,
/// consumed, imported, exported, and the next two counters, then buildings with water and
/// buildings without water.
pub const HISTORY_IDS: [u32; 8] =
    [0x0a14_ebb4, 0xca14_ebd0, 0xcab2_f27b, 0x8ab2_f280, 0xca14_ebfe, 0xca14_ec19, 0xca78_a955, 0x8a78_ab06];
/// `DoIdle` estado 8: PostMessage2(0xea418d8f, 8, 0, 0, 0, 0) no fim.
pub const MSG_PLUMBING_CYCLE_DONE: u32 = <msg::UtilityStatus as MessageId>::ID;
/// `DoBuildingChanged`: the property that makes the building a producer. The value's
/// `AsUint32` goes to `WaterProducer.capacity`.
pub const PROP_WATER_PRODUCER: u32 = 0x88ed_3303;
/// `DoOccupantInserted` and `DoOccupantRemoved`: the type of each network occupant (pipes).
pub const NETWORK_OCCUPANT_TYPE: u32 = 0xc772_bf98;
/// DoOccupantInserted/Removed: HasNetworkFlag(0x80000000) pula o cano.
pub const PIPE_SKIP_FLAG: u32 = 0x8000_0000;
/// `DoPipeChanged`: ConnectsToNeighbor(dir, 4) (rede de canos) -> bit da célula.
pub const PIPE_NEIGHBOR_BITS: [(i32, u8); 4] = [(2, 4), (1, 2), (0, 1), (3, 8)];

thread_local! {
    /// Timer history for the idle step's marking pass, starting as [0x400, 0] (set on first use).
    static TIMER_HISTORY_MARK_MAP: Cell<[u32; 2]> = const { Cell::new([0x400, 0]) };
    static TIMER_HISTORY_REFRESH_TERRAIN: Cell<[u32; 2]> = const { Cell::new([0x400, 0]) };
}

/// Millisecond-to-cycle conversion coefficient shared by the limit timer; the simulator sets it after calibration.
fn millisecs_to_cycles_coeff() -> f32 {
    ::av_lib::limit_timer::limit_timer_coeffs().1
}

/// `mach_absolute_time()` (libSystem), o relógio do DynamicLimitTimer.
fn mach_time() -> u64 {
    // The platform clock (framework::clock, virtual in the test kernel's deterministic mode).
    framework::clock::mach_absolute_time()
}

use framework::x86::cvttss2si64 as cvtt64;

/// The timer that `DoIdle` builds on the stack in states 6 and 7. It holds a deadline in
/// `mach_absolute_time` units, a counter, a step (the first word of the history), and the
/// history itself (the mark map or the refresh terrain history).
struct DynamicLimitTimer {
    deadline: u64,
    count: u32,
    step: u32,
    history: &'static std::thread::LocalKey<Cell<[u32; 2]>>,
}

impl DynamicLimitTimer {
    /// `ms * sMillisecsToCyclesCoeff` (float -> unsigned long with the 2^63 trick) + now.
    fn start(ms: u32, history: &'static std::thread::LocalKey<Cell<[u32; 2]>>) -> Self {
        let now = mach_time();
        let cycles = ms.to_f32_lossy() * millisecs_to_cycles_coeff();
        let two63 = 9_223_372_036_854_775_808.0f32;
        let c = if cycles >= two63 {
            (cvtt64(cycles - two63).cast_unsigned()) ^ 0x8000_0000_0000_0000
        } else {
            cvtt64(cycles).cast_unsigned()
        };
        Self { deadline: c.wrapping_add(now), count: 0, step: history.with(|h| h.get()[0]), history }
    }

    /// `count += step`; when `(u16)count & 0x3ff == 0`, reads the clock: true = the deadline has passed.
    fn tick(&mut self) -> bool {
        self.count = self.count.wrapping_add(self.step);
        if self.count.trunc::<u16>().trailing_zeros() >= 10 {
            return (self.deadline.wrapping_sub(mach_time()).cast_signed()) < 0;
        }
        false
    }
}

/// Drops a dynamic limit timer: its counter is checked against the timer history.
/// The same implementation is shared with the land value simulator.
fn dynamic_limit_timer_drop(t: &mut DynamicLimitTimer) {
    t.history.with(|h| {
        let mut v = h.get();
        crate::land_value_simulator::dynamic_limit_timer_dtor(t.count, &mut v);
        h.set(v);
    });
}

/// Sets the watered state of a pipe occupant from the producer list.
/// The implementation is in the pipe occupant module, reached through the pipe cast.
fn pipe_set_watered_state(pipe: &Rc<dyn NetworkOccupantInterface>, watered: bool) {
    ::av_networks::pipe_occupant::set_watered_state_of(pipe, watered);
}

use av_iface::get_property_value as prop_i64;
use framework::cast::*;

/// Whether two handles point at the same object (the original compares pointers).
fn same_obj<T: ?Sized, U: ?Sized>(a: &Rc<T>, b: &Rc<U>) -> bool {
    Rc::as_ptr(a).cast::<u8>() == Rc::as_ptr(b).cast::<u8>()
}

/// The inline step of the `scanning_iterator` in `DoIdle`: state 0 starts, 2 is done, and the
/// rest moves. Then the cell, the step, and the rectangle are compared with signed comparisons.
/// Message of the panic when the scanning iterator is used before Init or Read created it.
const SCANNING_ITERATOR_NULL: &str = "ScanningIterator (+0x1b0) null";

fn scan_next(it: &mut ScanningIterator) -> Option<(i32, i32)> {
    match it.byte_0 {
        0 => it.byte_0 = 1,
        2 => return None,
        _ => {
            it.value_4 = (it.value_c.cast_signed()).wrapping_add(it.value_4);
            if it.value_4 > it.rect.right {
                it.value_4 = it.rect.left;
                it.value_8 = it.value_8.wrapping_add(it.value_c.cast_signed());
                if it.value_8 > it.rect.bottom {
                    it.byte_0 = 2;
                    return None;
                }
            }
        }
    }
    Some((it.value_4, it.value_8))
}

/// Idle state 2's walk: resets the scanning iterator, then for each cell it visits sets `rows[x][z]` to the cell
/// map's `(map >> 1) & 8` (the pipe bit 0x10 as 8), where the map is row-major by z with `cell_count_x` cells a row.
/// The state is borrowed once by the caller for the whole walk; the map is needed (and its absence panics) only once
/// a cell is visited.
fn copy_pipe_bits(it: &mut ScanningIterator, map: Option<&[u8]>, cell_count_x: i32, rows: &[Vec<Cell<u8>>]) {
    scan_reset(it);
    while let Some((x, z)) = scan_next(it) {
        let map = map.expect("cell map (+0xc8) null");
        let i = (cell_count_x.cast_unsigned()).wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize;
        rows[x.wrap::<usize>()][z.wrap::<usize>()].set(map[i] >> 1 & 8);
    }
}

/// The inline reset of the `ScanningIterator`: cell (0, 0), state 0, or 2 if (0, 0) is outside the rectangle.
fn scan_reset(it: &mut ScanningIterator) {
    it.value_4 = 0;
    it.value_8 = 0;
    it.byte_0 = 0;
    if it.rect.left > 0 || it.rect.top > 0 || it.rect.right < 0 || it.rect.bottom < 0 {
        it.byte_0 = 2;
    }
}

/// Posts a message through the message service.
fn post_message2(msg_type: u32, d1: u32) {
    let ms2 = sl_ms2();
    let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    ::av_lib::utility::broadcast_message2(msg_type, d1, 0, 0, 0, None, &svc);
}

impl PlumbingSimulator {
    fn grid58(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.grid_58.borrow().clone().expect("grid +0x58 null (the original does not test)")
    }

    fn watered(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.watered_grid.borrow().clone().expect("wateredGrid (+0x60) null (the original does not test)")
    }

    fn neighbors(&self) -> Rc<dyn NeighborsSimulatorInterface> {
        self.neighbors_simulator.borrow().clone().expect("neighbors simulator (+0x48) null")
    }

    /// Unsigned 32-bit index into the cell map: `z` times the cell count in x, plus `x`.
    fn map_index(&self, x: u32, z: u32) -> usize {
        (self.cell_count_x().cast_unsigned()).wrapping_mul(z).wrapping_add(x) as usize
    }

    fn map_cell(&self, x: u32, z: u32) -> u8 {
        let i = self.map_index(x, z);
        self.st.borrow().cells.as_ref().expect("cell map (+0xc8) null")[i]
    }

    fn map_update(&self, x: u32, z: u32, f: impl FnOnce(u8) -> u8) {
        let i = self.map_index(x, z);
        let mut st = self.st.borrow_mut();
        let map = st.cells.as_mut().expect("cell map (+0xc8) null");
        map[i] = f(map[i]);
    }

    /// Tests the bit in the bitmap, and if it is clear, sets it. Returns true if the bit was new.
    fn bitmap_claim(&self, x: u16, z: u16) -> bool {
        let side = self.bitmap_size();
        let mut st = self.st.borrow_mut();
        let bits = st.bitmap.as_mut().expect("bitmap (+0xd8) null");
        if ::av_lib::su_bitmaps::bit1_pixel_test(bits, side, i32::from(x), i32::from(z)) {
            return false;
        }
        ::av_lib::su_bitmaps::bit1_pixel_set(bits, side, i32::from(x), i32::from(z));
        true
    }

    /// Runs one step of the idle state machine and returns whether to continue; it returns false only when time runs out in the time-limited states. Does nothing without the active flag.
    /// State 9 waits on a counter and then falls into 0; 0 opens the month; 1 updates water production; 2 copies the pipes to the grid; 3 floods the pipe network from an import deal or a producer; 4 distributes water to buildings; 5 marks pipes and connections, then falls into 6; 6 marks buildings within the time limit and swaps the grids; 7 redraws changed terrain within the time limit; 8 closes the month. Other states return true.
    pub fn do_idle(&self, ms: u32) -> bool {
        if self.enabled() == 0 {
            return true;
        }
        let mut state = self.idle_state().cast_unsigned();
        loop {
            match state {
                9 => {
                    if self.dirty_flag() == 0 {
                        return true;
                    }
                    self.set_dirty_flag(0);
                    self.set_idle_state(0);
                    state = 0;
                }
                0 => {
                    self.idle_begin_cycle();
                    return true;
                }
                1 => {
                    self.update_water_production();
                    self.set_idle_state(2);
                    return true;
                }
                2 => {
                    self.idle_copy_pipes_to_grid();
                    return true;
                }
                3 => {
                    self.idle_flood_pipes();
                    return true;
                }
                4 => {
                    self.idle_distribute();
                    return true;
                }
                5 => {
                    self.idle_mark_pipes_and_connections();
                    state = 6;
                }
                6 => return self.idle_mark_buildings(ms),
                7 => return self.idle_refresh_terrain(ms),
                8 => {
                    self.idle_end_cycle();
                    return true;
                }
                _ => return true,
            }
        }
    }

    /// Starts a cycle: increments the cycle counter, stores the cumulative factor for a fixed key from the ordinance simulator, and clears the amount used on the import and export deals.
    /// Clears the visited mark on the water connections, zeroes several counters and accumulators, and moves to state 1.
    fn idle_begin_cycle(&self) {
        self.set_cycle_count(self.cycle_count().wrapping_add(1));
        let factor = ctx().ordinance_sim().get_cumulative_factor(ORDINANCE_WATER_FACTOR, 0);
        self.set_ordinance_water_factor(factor);
        let ns = self.neighbors();
        let mut imports: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        ns.find_deals_of_type(NeighborsSimulator_DealType(DEAL_WATER_IMPORT), &mut imports);
        for d in &imports {
            d.set_amount_used(0);
        }
        let mut exports: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        ns.find_deals_of_type(NeighborsSimulator_DealType(DEAL_WATER_EXPORT), &mut exports);
        for d in &exports {
            d.set_amount_used(0);
        }
        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        ns.get_connections_of_type(NeighborsSimulator_ConnectionType(WATER_CONNECTION_TYPE), &mut conns);
        for c in &conns {
            c.set_visited_this_cycle(false);
        }
        drop(conns);
        drop(exports);
        drop(imports);
        self.set_cycle_buildings(0);
        self.set_cycle_watered_buildings(0);
        self.set_cycle_exported(0);
        self.set_cycle_imported(0);
        self.set_cycle_consumed(0);
        self.set_cycle_capacity(0);
        self.set_idle_state(1);
    }

    /// Idle state 2: fetches the grid data of the pipe grid and resets the scanning iterator. In each cell it sets `grid[x][z] = (map >> 1) & 8`, so the pipe bit 0x10 becomes 8. Clears the two flags on all producers, clears the current producer, and moves to state 3.
    fn idle_copy_pipes_to_grid(&self) {
        let grid = self.grid58();
        let data = grid.get_grid_data();
        {
            let cell_count_x = self.cell_count_x();
            let mut st = self.st.borrow_mut();
            let st = &mut *st;
            let it = st.scanning_iterator.as_mut().expect(SCANNING_ITERATOR_NULL);
            copy_pipe_bits(it, st.cells.as_deref(), cell_count_x, &data);
        }
        for wp in self.producers.borrow().iter() {
            let mut w = wp.borrow_mut();
            w.reached = 0;
            w.water_delivered = 0;
        }
        *self.current_producer.borrow_mut() = None;
        self.set_idle_state(3);
    }

    /// Idle state 3: clears the source's amount. Without a current producer, finds the flood's source. First choice: an import deal with surplus whose unvisited connection (from `FindUnvisitedConnection(5, city)`, then marked visited) has its far side active, with that cell's surplus equal to the source amount. Otherwise, the first producer not yet reached, which is marked reached, becomes the current producer, and takes its production as the source amount.
    /// With no source, resets the iterator and moves to state 5. With a source, clears both deques and the bitmap, then floods from the source cell (x, z as u8) with its amount set to 0. The flood runs to completion. It follows pipes through the neighbor bits of each cell (1 = x-1, 4 = x+1, 2 = z-1, 8 = z+1) into cells with a pipe (0x10) not yet marked, queuing into both deques. On a producer cell (0x20), the first unreached producer at that x, z adds its production to the flood total and is marked reached. At the end, moves to state 4, sets the ring count to the size of the deque, and resets the ring index to 0.
    fn idle_flood_pipes(&self) {
        self.set_import_surplus(0);
        if self.current_producer.borrow().is_none() {
            let mut start: Option<(i32, i32, i32)> = None;
            let ns = self.neighbors();
            let mut deals: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
            ns.find_deals_of_type(NeighborsSimulator_DealType(DEAL_WATER_IMPORT), &mut deals);
            for deal in &deals {
                let city = deal.get_city_on_other_side_of_connection();
                let used = deal.get_amount_used();
                let amount = deal.get_amount();
                if used >= amount {
                    continue;
                }
                let Some(conn) = ns
                    .find_unvisited_connection(NeighborsSimulator_ConnectionType(WATER_CONNECTION_TYPE), city.as_ref())
                else {
                    continue;
                };
                conn.set_visited_this_cycle(true);
                let Some(other) = ns.find_connection_on_other_side_by_connection(Some(&conn)) else {
                    continue;
                };
                if !other.get_is_active() {
                    continue;
                }
                let (mut x, mut z) = (0i32, 0i32);
                self.get_connection_cell(Some(&conn), &mut x, &mut z);
                let left = deal.get_amount().wrapping_sub(deal.get_amount_used());
                self.set_import_surplus(i64::from(left).cast_unsigned());
                start = Some((x, z, left));
                break;
            }
            if start.is_none() {
                let producers = self.producers.borrow().clone();
                let (cw, ch) = (self.cell_count_x(), self.cell_count_z());
                for wp in &producers {
                    let mut w = wp.borrow_mut();
                    if w.reached == 0 {
                        w.reached = 1;
                        // A producer outside the map (corrupt save) cannot start a flood.
                        if w.x < 0 || w.z < 0 || w.x >= cw || w.z >= ch {
                            continue;
                        }
                        start = Some((w.x, w.z, w.production.cast_signed()));
                        drop(w);
                        *self.current_producer.borrow_mut() = Some(wp.clone());
                        break;
                    }
                }
            }
            let Some((x, z, amount)) = start else {
                self.scan_reset_state();
                self.set_idle_state(5);
                return;
            };
            self.st.borrow_mut().queue_68.clear();
            self.st.borrow_mut().queue_98.clear();
            {
                let side = self.bitmap_size();
                let mut st = self.st.borrow_mut();
                ::av_lib::su_bitmaps::bit1_clear(st.bitmap.as_mut().expect("bitmap (+0xd8) null"), side);
            }
            let p = QueuePoint { x: x.trunc::<u16>(), z: z.trunc::<u16>() };
            self.st.borrow_mut().queue_68.push_back(p);
            self.st.borrow_mut().queue_98.push_back(p);
            self.bitmap_claim(p.x, p.z);
            self.set_source_water(i64::from(amount).cast_unsigned());
            self.set_water_used_by_flood(0);
        }
        let w = self.cell_count_x().cast_unsigned();
        let h = self.cell_count_z().cast_unsigned();
        loop {
            let Some(p) = self.st.borrow_mut().queue_68.pop_front() else { break };
            let (x, z) = (u32::from(p.x), u32::from(p.z));
            let cell = self.map_cell(x, z);
            if cell & 0x20 != 0 {
                for wp in self.producers.borrow().iter() {
                    let mut wpm = wp.borrow_mut();
                    if wpm.x == x.cast_signed() && wpm.z == z.cast_signed() {
                        if wpm.reached == 0 {
                            if wpm.production != 0 {
                                self.set_source_water(self.source_water().wrapping_add(u64::from(wpm.production)));
                            }
                            wpm.reached = 1;
                        }
                        break;
                    }
                }
            }
            let visit = |nx: u16, nz: u16| {
                if self.map_cell(u32::from(nx), u32::from(nz)) & 0x10 != 0 && self.bitmap_claim(nx, nz) {
                    let q = QueuePoint { x: nx, z: nz };
                    self.st.borrow_mut().queue_68.push_back(q);
                    self.st.borrow_mut().queue_98.push_back(q);
                }
            };
            if p.x != 0 && cell & 1 != 0 {
                visit(p.x - 1, p.z);
            }
            if cell & 4 != 0 && w.wrapping_sub(1) > x {
                visit(p.x.wrapping_add(1), p.z);
            }
            if p.z != 0 && cell & 2 != 0 {
                visit(p.x, p.z - 1);
            }
            if cell & 8 != 0 && h.wrapping_sub(1) > z {
                visit(p.x, p.z.wrapping_add(1));
            }
        }
        self.set_idle_state(4);
        let ring_len = self.st.borrow().queue_98.len().trunc::<i32>();
        self.set_ring_remaining(ring_len);
        self.set_ring_count(0);
    }

    /// Idle state 4: distributes the source's water. The water (the source amount minus what was already consumed, added to the water total) goes first to export deals connected to the network, up to the source amount. Disconnected export deals get flag 8 set to 1.
    /// Then it works outward in rings from the source, counting the ring index up to the ring limit. Diagonal neighbours are used only in the first half of the rings. A cell with a consumer (0x40) adds `(int)(BuildingConsumption * rate)` to its consumed amount, capped at the source amount, and stops once the cap would be exceeded. The cell also gets bit 1 on the grid. The consumed total is added to the water total. If source water is left over, what remains (exported plus consumed) is subtracted from the connected import deals.
    /// Each reached producer that has not been paid gets its payment set to production * (distributed / source). At the end, clears the ring deque, sets the current producer to null, and returns to state 3.
    fn idle_distribute(&self) {
        let origin = (self.source_water().cast_signed()).wrapping_sub(self.import_surplus().cast_signed());
        self.set_cycle_capacity(self.cycle_capacity().wrapping_add(origin.cast_unsigned()));
        let ns = self.neighbors();
        let mut exports: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        ns.find_deals_of_type(NeighborsSimulator_DealType(DEAL_WATER_EXPORT), &mut exports);
        let mut exported = 0i32;
        for deal in &exports {
            let city = deal.get_city_on_other_side_of_connection();
            let amount = deal.get_amount();
            let used = deal.get_amount_used();
            let mut give = i64::from(amount.wrapping_sub(used));
            let avail = self.source_water().cast_signed();
            if avail <= give {
                give = avail;
            }
            let give32 = give.trunc::<i32>();
            if give > 0 {
                if self.is_neighbor_connected_to_current_network(city.as_ref(), false) {
                    self.set_cycle_exported(self.cycle_exported().wrapping_add(give.cast_unsigned()));
                    self.set_source_water((self.source_water().cast_signed()).wrapping_sub(give).cast_unsigned());
                    let used = deal.get_amount_used();
                    deal.set_amount_used(used.wrapping_add(give32));
                    exported = give32.wrapping_add(exported);
                } else {
                    deal.set_flags(8, true);
                }
            }
        }
        let grid = self.grid58();
        let data = grid.get_grid_data();
        if exported > 0 || (self.source_water().cast_signed()) > 0 {
            let w = self.cell_count_x().cast_unsigned();
            let h = self.cell_count_z().cast_unsigned();
            loop {
                let len = self.st.borrow().queue_98.len();
                if len == 0 {
                    break;
                }
                let mut left = self.ring_remaining();
                if left <= 0 {
                    self.set_ring_remaining(len.trunc::<i32>());
                    let rings = self.ring_count().wrapping_add(1);
                    self.set_ring_count(rings);
                    if rings >= self.max_flood_rings() {
                        break;
                    }
                    left = len.trunc::<i32>();
                }
                self.set_ring_remaining(left.wrapping_sub(1));
                let p = self.st.borrow_mut().queue_98.pop_front().expect("deque +0x98 empty");
                let (x, z) = (u32::from(p.x), u32::from(p.z));
                if self.map_cell(x, z) & 0x40 != 0 {
                    let c = self.building_consumption(x.cast_signed(), z.cast_signed());
                    let f = c.to_f32_lossy() * self.ordinance_water_factor();
                    let sum = i64::from(cvtt32(f)).wrapping_add(self.water_used_by_flood().cast_signed());
                    let cap = self.source_water().cast_signed();
                    self.set_water_used_by_flood((if sum > cap { cap } else { sum }).cast_unsigned());
                    if sum > cap {
                        break;
                    }
                }
                (data[p.x as usize][p.z as usize].set(data[p.x as usize][p.z as usize].get() | 1));
                let push = |nx: u16, nz: u16| {
                    if self.bitmap_claim(nx, nz) {
                        self.st.borrow_mut().queue_98.push_back(QueuePoint { x: nx, z: nz });
                    }
                };
                if p.x != 0 {
                    push(p.x - 1, p.z);
                }
                if w.wrapping_sub(1) > x {
                    push(p.x.wrapping_add(1), p.z);
                }
                if p.z != 0 {
                    push(p.x, p.z - 1);
                }
                if h.wrapping_sub(1) > z {
                    push(p.x, p.z.wrapping_add(1));
                }
                if self.ring_count() < self.max_flood_rings() >> 1 {
                    if p.x != 0 && p.z != 0 {
                        push(p.x - 1, p.z - 1);
                    }
                    if p.z != 0 && w.wrapping_sub(1) > x {
                        push(p.x.wrapping_add(1), p.z - 1);
                    }
                    if p.x != 0 && h.wrapping_sub(1) > z {
                        push(p.x - 1, p.z.wrapping_add(1));
                    }
                    if w.wrapping_sub(1) > x && h.wrapping_sub(1) > z {
                        push(p.x.wrapping_add(1), p.z.wrapping_add(1));
                    }
                }
            }
        }
        let consumed = self.water_used_by_flood();
        self.set_cycle_consumed(self.cycle_consumed().wrapping_add(consumed));
        self.set_water_used_by_flood(i64::from(exported).wrapping_add(consumed.cast_signed()).cast_unsigned());
        if (self.import_surplus().cast_signed()) > 0 {
            let mut imports: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
            ns.find_deals_of_type(NeighborsSimulator_DealType(DEAL_WATER_IMPORT), &mut imports);
            for deal in &imports {
                let city = deal.get_city_on_other_side_of_connection();
                let amount = deal.get_amount();
                let used = deal.get_amount_used();
                let left = i64::from(amount.wrapping_sub(used));
                let mut take = self.water_used_by_flood().cast_signed();
                if take > left {
                    take = left;
                }
                if take > 0 && self.is_neighbor_connected_to_current_network(city.as_ref(), false) {
                    self.set_cycle_imported(self.cycle_imported().wrapping_add(take.cast_unsigned()));
                    self.set_water_used_by_flood(
                        (self.water_used_by_flood().cast_signed()).wrapping_sub(take).cast_unsigned(),
                    );
                    let used = deal.get_amount_used();
                    deal.set_amount_used((take.trunc::<i32>()).wrapping_add(used));
                }
            }
        }
        let ratio: f32 = if origin > 0 {
            ((self.water_used_by_flood().cast_signed()).to_f64_lossy() / origin.to_f64_lossy()).to_f32_lossy()
        } else {
            0.0
        };
        let producers = self.producers.borrow().clone();
        for wp in &producers {
            let (pay, production, occ) = {
                let w = wp.borrow();
                (w.reached != 0 && w.water_delivered == 0, w.production, w.occupant.clone())
            };
            if !pay {
                continue;
            }
            let occ = occ.expect("producer's occupant is null (the original does not test it)");
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let v = cvtt64(production.to_f32_lossy() * ratio).trunc::<u32>();
            ::av_lib::property::PropertyHelp::set_property_value_uint32(&*holder, PROP_WATER_DELIVERED, v);
            wp.borrow_mut().water_delivered = 1;
        }
        self.st.borrow_mut().queue_98.clear();
        *self.current_producer.borrow_mut() = None;
        self.set_idle_state(3);
    }

    /// Idle state 5: resets the two pipe counters. Each pipe in the pipe list gets its watered state set from grid bit 1 at its cell, and is counted in the first counter; the second counter stays 0. Each water connection gets its active state set from grid bit 1 at its cell. Then falls through to state 6.
    fn idle_mark_pipes_and_connections(&self) {
        self.set_watered_pipe_count(0);
        self.set_unwatered_pipe_count(0);
        let grid = self.grid58();
        let pipes = self.pipes.borrow().clone();
        for pipe in &pipes {
            let pipe = pipe.as_ref().expect("null pipe in list +0x200 (the original does not test it)");
            let (mut x, mut z) = (0u32, 0u32);
            pipe.get_occupied_cell(&mut x, &mut z);
            let v = grid.get_cell_value(x.cast_signed(), z.cast_signed());
            pipe_set_watered_state(pipe, v & 1 != 0);
            self.set_watered_pipe_count(self.watered_pipe_count().wrapping_add(1));
        }
        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        self.neighbors().get_connections_of_type(NeighborsSimulator_ConnectionType(WATER_CONNECTION_TYPE), &mut conns);
        for c in &conns {
            let (mut x, mut z) = (0i32, 0i32);
            self.get_connection_cell(Some(c), &mut x, &mut z);
            let v = grid.get_cell_value(x, z);
            c.set_is_active(v & 1 != 0);
        }
        self.set_idle_state(6);
    }

    /// Idle state 6, time-sliced: each cell of the iterator with `0x60` in the map paints its buildings onto the grid. Buildings without consumption get bit 1 | 6; buildings with consumption get | 2, and the buildings with water are counted. When finished, resets the iterator, swaps the two grids, moves to state 7 and returns true. If time runs out, returns false.
    fn idle_mark_buildings(&self, ms: u32) -> bool {
        let mut timer = DynamicLimitTimer::start(ms, &TIMER_HISTORY_MARK_MAP);
        let grid = self.grid58();
        let data = grid.get_grid_data();
        loop {
            let next = self.scan_next_state();
            let Some((x, z)) = next else {
                self.scan_reset_state();
                std::mem::swap(&mut *self.grid_58.borrow_mut(), &mut *self.watered_grid.borrow_mut());
                self.set_idle_state(7);
                dynamic_limit_timer_drop(&mut timer);
                return true;
            };
            let cell = self.map_cell(x.cast_unsigned(), z.cast_unsigned());
            if cell & 0x60 != 0 {
                let wet = data[x.wrap::<usize>()][z.wrap::<usize>()].get() & 1;
                let value = if cell & 0x40 == 0 {
                    wet | 6
                } else {
                    self.set_cycle_buildings(self.cycle_buildings().wrapping_add(1));
                    if wet != 0 {
                        self.set_cycle_watered_buildings(self.cycle_watered_buildings().wrapping_add(1));
                    }
                    wet | 2
                };
                let c = [x, z];
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                self.occupant_manager
                    .borrow()
                    .clone()
                    .expect("occupant manager (+0x38) null")
                    .get_occupants_by_standard_city_cells(
                        &mut list,
                        Some(&c),
                        Some(&c),
                        BUILDING_OCCUPANT_TYPE,
                        0xffff_ffff,
                    );
                for occ in &list {
                    self.fill_grid_at_occupant(&*grid, &**occ, value);
                }
            }
            if timer.tick() {
                break;
            }
        }
        dynamic_limit_timer_drop(&mut timer);
        false
    }

    /// Idle state 7, time-sliced: grows the rectangle of cells where the old grid and the new grid differ, starting from an empty rectangle. When finished, if the rectangle is non-empty, redisplays the terrain over it, moves to state 8 and returns true. If time runs out, redraws what was collected (if non-empty) and returns false.
    fn idle_refresh_terrain(&self, ms: u32) -> bool {
        let mut timer = DynamicLimitTimer::start(ms, &TIMER_HISTORY_REFRESH_TERRAIN);
        let city = self.city_ref();
        let mut lo = GridPoint::<i32> { x: city.cell_count_x(), y: city.cell_count_z() };
        let mut hi = GridPoint::<i32> { x: 0, y: 0 };
        let old_grid = self.grid58();
        let new_grid = self.watered();
        let old = old_grid.get_grid_data();
        let new = new_grid.get_grid_data();
        loop {
            let next = self.scan_next_state();
            let Some((x, z)) = next else {
                if lo.x <= hi.x {
                    city.get_terrain()
                        .expect("GetTerrain null (the original does not test)")
                        .redisplay_terrain_points(false, false, &lo, &hi, 0);
                }
                self.set_idle_state(8);
                dynamic_limit_timer_drop(&mut timer);
                return true;
            };
            let a = old[x.wrap::<usize>()][z.wrap::<usize>()].get();
            let b = new[x.wrap::<usize>()][z.wrap::<usize>()].get();
            if a != b {
                lo.x = if lo.x > x { x } else { lo.x };
                lo.y = if lo.y > z { z } else { lo.y };
                hi.x = if x < hi.x { hi.x } else { x };
                hi.y = if z < hi.y { hi.y } else { z };
            }
            if timer.tick() {
                break;
            }
        }
        if lo.x > hi.x {
            dynamic_limit_timer_drop(&mut timer);
            return false;
        }
        city.get_terrain()
            .expect("GetTerrain null (the original does not test)")
            .redisplay_terrain_points(false, false, &lo, &hi, 0);
        dynamic_limit_timer_drop(&mut timer);
        false
    }

    /// Idle state 8: computes the maintenance cost of each producer as its unit cost times an age-based curve, and updates its budget line when the cost changes. The maintenance total is the sum of `(long)(delivered * cost per unit)`. Copies the per-cycle counters into the history fields. When the building-age flag is set, ages the producers. Posts the cycle-done message to this object, and copies the water totals into the history fields. Sets the export flag on export deals that are not exhausted, marks the neighbour deals dirty, moves to state 9, and posts the plumbing cycle-done message with 8.
    fn idle_end_cycle(&self) {
        let producers = self.producers.borrow().clone();
        let mut total = 0i64;
        for wp in &producers {
            let occ =
                wp.borrow().occupant.clone().expect("producer's occupant is null (the original does not test it)");
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let mut per_unit = 0.0f32;
            let mut delivered = 0i32;
            let mut age = 0.0f32;
            let mut cost = 0i64;
            prop_f32(&*holder, PROP_UPKEEP_PER_UNIT, &mut per_unit);
            prop_i32(&*holder, PROP_WATER_DELIVERED, &mut delivered);
            prop_f32(&*holder, PROP_AGE, &mut age);
            prop_i64(&*holder, PROP_UPKEEP_COST, &mut cost);
            let upkeep = delivered.to_f32_lossy() * per_unit;
            if let Some(prop) = holder.get_property(PROP_UPKEEP_CURVE) {
                let mut curve = ResponseCurve::new();
                curve.set_response_curve_data_from_property(Some(&*prop));
                let out = curve_output(&curve, age);
                cost = cvtt64(out * cost.to_f32_lossy());
                let bs = ctx().budget_sim();
                let mut item = BudgetSimulator_BudgetItem::default();
                if bs.get_budget_item_for_purpose(Some(&holder), BUDGET_PURPOSE_WATER, &mut item)
                    && cost != item.cost
                    && let Some(li) = bs.get_line_item_from_budget_item(&mut item)
                {
                    li.add_to_full_expenses(cost.wrapping_sub(item.cost));
                    bs.change_budget_item_cost(Some(&holder), item.index.cast_signed(), cost);
                }
            }
            total = total.wrapping_add(cvtt64(upkeep));
        }
        self.set_num_buildings_total(self.cycle_buildings());
        self.set_num_watered_buildings(self.cycle_watered_buildings());
        self.set_upkeep_total(total);
        if self.age_producers_flag() != 0 {
            self.set_age_producers_flag(0);
            for wp in &producers {
                self.age_water_producer(&wp.borrow());
            }
        }
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn PlumbingSimulatorInterface>);
        self.ms2
            .borrow()
            .clone()
            .expect("spMS2 (+0x30) null (the original does not test)")
            .post(&msg::WaterUpdated { simulator_ptr: std::ptr::from_ref::<Self>(self) as u64, simulator }, false);
        self.set_water_production_capacity(self.cycle_capacity().cast_signed());
        self.set_water_consumed(self.cycle_consumed().cast_signed());
        self.set_water_imported(self.cycle_imported().cast_signed());
        self.set_water_exported(self.cycle_exported().cast_signed());
        let hw = ctx().history_warehouse();
        hw.record_history_data(HISTORY_IDS[0], self.cycle_capacity().trunc::<i32>());
        hw.record_history_data(HISTORY_IDS[1], self.water_consumed().trunc::<i32>());
        hw.record_history_data(HISTORY_IDS[2], self.water_imported().trunc::<i32>());
        hw.record_history_data(HISTORY_IDS[3], self.water_exported().trunc::<i32>());
        hw.record_history_data(HISTORY_IDS[4], self.watered_pipe_count().cast_signed());
        hw.record_history_data(HISTORY_IDS[5], self.unwatered_pipe_count().cast_signed());
        hw.record_history_data(HISTORY_IDS[6], self.num_watered_buildings());
        hw.record_history_data(HISTORY_IDS[7], self.num_buildings_total().wrapping_sub(self.num_watered_buildings()));
        let mut exports: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        self.neighbors().find_deals_of_type(NeighborsSimulator_DealType(DEAL_WATER_EXPORT), &mut exports);
        for d in &exports {
            if d.get_amount_used() < d.get_amount() {
                d.set_flags(32, true);
            }
        }
        drop(exports);
        ctx().neighbors_sim().mark_deals_dirty();
        self.set_idle_state(9);
        post_message2(MSG_PLUMBING_CYCLE_DONE, 8);
    }

    /// Rebuilds the pipe index from the pipe list.
    fn reindex_pipes(&self) {
        self.pipe_index.borrow_mut().clear();
        let pipes = std::mem::take(&mut *self.pipes.borrow_mut());
        for p in pipes {
            self.append_pipe(p);
        }
    }

    /// Appends an entry (a pipe, or a null entry read from a save) to the end of the pipe list and indexes it.
    fn append_pipe(&self, p: Option<Rc<dyn NetworkOccupantInterface>>) {
        self.pipe_index.borrow_mut().push(p.as_ref().map(pipe_key));
        self.pipes.borrow_mut().push(p);
    }

    /// Updates the grid cells covered by the pipe's occupant. When the pipe turns off, clears all bits except the top three (keeps 0xe0). When it turns on, sets the pipe bit 0x10 and a neighbor bit for each connected direction, mapped as 0 -> 1, 1 -> 2, 2 -> 4, 3 -> 8.
    /// Turning on a pipe that is not in the list: takes a reference, appends it to the end of the list, and increments the pipe count. Turning off a pipe that is in the list: reads its distressed and burst flags and decrements the matching counters, removes it from the list, releases it, and decrements the pipe count.
    /// Then fetches the occupant's property holder (result discarded), sets the full expense of budget line 2 to the pipe count times the per-pipe cost, rounded to the nearest integer, and marks the simulator as needing a refresh.
    pub fn do_pipe_changed(&self, pipe: &Rc<dyn NetworkOccupantInterface>, on: bool) {
        let occ = pipe.as_occupant().expect("cISC4Occupant of the pipe (+0x8) null");
        let mut r = GridRect::<i32>::default();
        occ.get_bounding_city_cells(&mut r);
        let mut x = r.x1;
        while x <= r.x2 {
            let mut z = r.y1;
            if z <= r.y2 {
                loop {
                    let (xu, zu) = (x.cast_unsigned(), z.cast_unsigned());
                    if on {
                        self.map_update(xu, zu, |c| c | 0x10);
                        for (dir, bit) in PIPE_NEIGHBOR_BITS {
                            if pipe.connects_to_neighbor(dir, NetworkManager_eNetworkType(4)) {
                                self.map_update(xu, zu, |c| c | bit);
                            }
                        }
                    } else {
                        self.map_update(xu, zu, |c| c & 0xe0);
                    }
                    if z >= r.y2 {
                        break;
                    }
                    z += 1;
                }
            }
            x = x.wrapping_add(1);
            if x == i32::MIN {
                break;
            }
        }
        // The first entry holding this pipe, as the original's front-to-back search of the list finds it.
        let key = pipe_key(pipe);
        let pos = self.pipe_index.borrow().first(key);
        if !on {
            if let Some(i) = pos {
                if pipe.get_network_flag() & 0x1_0000 != 0 {
                    self.set_num_distressed_pipes(self.num_distressed_pipes().wrapping_sub(1));
                }
                if pipe.get_network_flag() & 0x20000 != 0 {
                    self.set_num_burst_pipes(self.num_burst_pipes().wrapping_sub(1));
                }
                self.pipes.borrow_mut().remove(i);
                self.pipe_index.borrow_mut().remove_first(key, i);
                // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
                framework::refcount::release(&**pipe); // Releases the pipe's reference.
                self.set_num_pipes(self.num_pipes().wrapping_sub(1));
            }
        } else if pos.is_none() {
            // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
            framework::refcount::add_ref(&**pipe); // Takes a reference on the pipe.
            self.append_pipe(Some(pipe.clone()));
            self.set_num_pipes(self.num_pipes().wrapping_add(1));
        }
        let _ = occ.as_property_holder();
        let v = self.num_pipes().to_f32_lossy() * self.pipe_upkeep_cost() + 12_582_912.0f32;
        let cost = (v.to_bits().cast_signed()).wrapping_sub(0x4b40_0000);
        self.department_ref()
            .get_line_item(2)
            .expect("item 2 of the department is null (the original does not test it)")
            .set_full_expenses(i64::from(cost));
        self.set_dirty_flag(1);
    }

    /// Looks up the cell at the occupant's position. With a water-consumption property, sets or clears the consumer bit 0x40 in that cell and adds or subtracts the consumption from the water-demand total. Occupants that are not buildings stop here.
    /// Budget line for the building's purpose: if no line exists, one is created for the building type. Otherwise the cost is added or subtracted, the secondary count is changed by 1, and the item is created with display flag 2 if missing. The cost is recorded in the cost property.
    /// Water producers: when turned on, takes a reference, looks up the lot (if none, stops), and inserts a new producer at the front of the list with its id from the property. Marks the lot rectangle with 0x20 and sets its age to 0. When turned off, removes the occupant's producer: clears 0x20 in the rectangle, releases the current producer if it is this one, and releases the producer. Any producer change marks the simulator as needing a refresh.
    pub fn do_building_changed(&self, occ: &Rc<dyn OccupantInterface>, on: bool) {
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let (mut x, mut z) = (0i32, 0i32);
        self.grid58().position_to_tract(pos[0], pos[2], &mut x, &mut z);
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let mut consumption = 0i32;
        if prop_i32(&*holder, PROP_WATER_CONSUMPTION, &mut consumption) {
            if on {
                self.map_update(x.cast_unsigned(), z.cast_unsigned(), |c| c | 0x40);
                self.set_water_demand(self.water_demand().wrapping_add(i64::from(consumption)));
            } else {
                self.map_update(x.cast_unsigned(), z.cast_unsigned(), |c| c & 0xbf);
                self.set_water_demand(self.water_demand().wrapping_sub(i64::from(consumption)));
            }
        }
        let Some(building) = occ.as_building_occupant() else {
            return;
        };
        let bs = ctx().budget_sim();
        let mut item = BudgetSimulator_BudgetItem::default();
        if bs.get_budget_item_for_purpose(Some(&holder), BUDGET_PURPOSE_WATER, &mut item) {
            let dept = bs.get_department_budget(item.department_id);
            let mut line = item.line_item_id;
            let has_line = if line == 0 {
                let t = building.get_building_type().cast_unsigned();
                item.line_item_id = t;
                bs.change_budget_item_line(Some(&holder), item.index.cast_signed(), t);
                line = item.line_item_id;
                line != 0
            } else {
                true
            };
            if has_line {
                let dept = dept.expect("GetDepartmentBudget null (the original does not test)");
                let li = if let Some(li) = dept.get_line_item(line) {
                    Some(li)
                } else {
                    let li = dept.create_line_item_for_building_type(item.line_item_id, false);
                    li.as_ref()
                        .expect(
                            "CreateLineItemForBuildingType is null (the original calls SetDisplayFlag without testing)",
                        )
                        .set_display_flag(2, true);
                    li
                };
                if let Some(li) = li {
                    li.add_to_full_expenses(if on { item.cost } else { item.cost.wrapping_neg() });
                    let n = li.get_secondary_info_field();
                    li.set_secondary_info_field(n.wrapping_add(i64::from(on) * 2 - 1));
                }
                ::av_lib::property::PropertyHelp::set_property_value_sint64(&*holder, PROP_UPKEEP_COST, item.cost);
            }
        }
        let Some(prop) = holder.get_property(PROP_WATER_PRODUCER) else { return };
        if on {
            // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
            framework::refcount::add_ref(&**occ); // Takes a reference on the occupant.
            let Some(lot) = ctx().lot_manager().get_lot(x, z, false) else {
                return;
            };
            let mut r = GridRect::<i32>::default();
            lot.get_bounding_rect(&mut r);
            let capacity = prop.get_property_value_mut().as_uint32_2();
            let wp = WaterProducer {
                x,
                z,
                lot_min_x: r.x1,
                lot_min_z: r.y1,
                lot_max_x: r.x2,
                lot_max_z: r.y2,
                capacity: capacity.cast_signed(),
                occupant: Some(occ.clone()),
                ..WaterProducer::default()
            };
            self.producers.borrow_mut().insert(0, Rc::new(RefCell::new(wp)));
            let mut cx = r.x1;
            if cx <= r.x2 {
                loop {
                    let mut cz = r.y1;
                    while cz <= r.y2 {
                        self.map_update(cx.cast_unsigned(), cz.cast_unsigned(), |c| c | 0x20);
                        if cz == i32::MAX {
                            break;
                        }
                        cz += 1;
                    }
                    if cx >= r.x2 {
                        break;
                    }
                    cx += 1;
                }
            }
            ::av_lib::property::PropertyHelp::set_property_value_float32(&*holder, PROP_AGE, 0.0);
        } else {
            let found = self
                .producers
                .borrow()
                .iter()
                .position(|wp| wp.borrow().occupant.as_ref().is_some_and(|o| same_obj(o, occ)));
            if let Some(i) = found {
                let wp = self.producers.borrow()[i].clone();
                let (x0, z0, x1, z1) = {
                    let w = wp.borrow();
                    (w.lot_min_x, w.lot_min_z, w.lot_max_x, w.lot_max_z)
                };
                let mut cx = x0;
                if cx <= x1 {
                    loop {
                        let mut cz = z0;
                        if cz <= z1 {
                            loop {
                                self.map_update(cx.cast_unsigned(), cz.cast_unsigned(), |c| c & 0xdf);
                                if cz >= z1 {
                                    break;
                                }
                                cz += 1;
                            }
                        }
                        if cx >= x1 {
                            break;
                        }
                        cx += 1;
                    }
                }
                let is_current = self
                    .current_producer
                    .borrow()
                    .as_ref()
                    .is_some_and(|c| c.borrow().occupant.as_ref().is_some_and(|o| same_obj(o, occ)));
                if is_current {
                    *self.current_producer.borrow_mut() = None;
                }
                self.producers.borrow_mut().remove(i);
                // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
                framework::refcount::release(&**occ); // Releases the occupant's reference.
            }
        }
        self.set_dirty_flag(1);
    }

    /// Inserting an occupant is handled as a change with on set to true.
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        self.do_occupant_changed(occ, true);
    }

    /// Removing an occupant is handled as a change with on set to false.
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        self.do_occupant_changed(occ, false);
    }

    /// Shared body for insertion and removal: a network occupant of pipe type, without the network flag
    /// 0x80000000, is treated as a pipe. A building is treated as a building.
    /// The queried interface is released when the Rc is dropped.
    fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>, on: bool) {
        let t = occ.get_type();
        if t == NETWORK_OCCUPANT_TYPE {
            if let Some(pipe) = occ.as_pipe_occupant()
                && !pipe.has_network_flag(PIPE_SKIP_FLAG)
            {
                self.do_pipe_changed(&pipe, on);
            }
        } else if t == BUILDING_OCCUPANT_TYPE {
            self.do_building_changed(occ, on);
        }
    }
}

/// Network signal bit for a pipe in distress, set and cleared by the pipe funding
/// (`ApplyPipeFunding`). The bit `0x20000` marks burst pipes.
pub const PIPE_FLAG_DISTRESSED: u32 = 0x1_0000;
pub const PIPE_FLAG_BURST: u32 = 0x20000;
/// Identifier of the pipe burst disaster manager, used to obtain the disaster manager
/// from the city's disaster layer.
pub const DISASTER_PIPE_BURST: u32 = 0x4a13_32e8;
/// Message types handled by the message handler. The plumbing cycle done message is
/// `MSG_PLUMBING_CYCLE_DONE`.
pub const MSG_SIM_ENABLE: u32 = <msg::SymmetricConnectionsDone as MessageId>::ID;
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_RELOAD_TUNABLES: u32 = <msg::ReloadTunables as MessageId>::ID;
pub const MSG_CELL_CHANGED: u32 = <msg::PipeBurst as MessageId>::ID;
pub const MSG_IDLE_5MS: u32 = <msg::Daily as MessageId>::ID;
pub const MSG_PIPE_FUNDING: u32 = <msg::GraphsView as MessageId>::ID;
pub const MSG_IDLE: u32 = <msg::Idle as MessageId>::ID;

/// `DoMessage`: an occupant whose holder has this property does not go through
/// `DoOccupantInserted` or `DoOccupantRemoved`.
pub const PROP_SKIP_OCCUPANT_MESSAGE: u32 = 0x0292_44db;

fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// Queries the unknown interface of the message and looks up the requested interface. The
/// drop of the returned pointer releases it.
fn msg_unknown_qi<T: framework::object::InterfaceId + framework::concrete_slot::Role + ?Sized>(
    msg: &MessageRef,
) -> Option<Rc<T>> {
    framework::message2::take_unknown::<T>(&**msg)
}

/// `producer->occupant == a`: pointer comparison (null == null).
fn occ_eq(a: Option<&Rc<dyn OccupantInterface>>, b: Option<&Rc<dyn OccupantInterface>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same_obj(a, b),
        _ => false,
    }
}

/// Swaps the stored occupant for a new one. The new occupant gains a reference, and the previous occupant (if any) releases its reference. If it is the same occupant, nothing happens.
fn swap_ref(cur: &mut Option<Rc<dyn OccupantInterface>>, new: &Rc<dyn OccupantInterface>) {
    if cur.as_ref().is_some_and(|c| same_obj(c, new)) {
        return;
    }
    // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
    framework::refcount::add_ref(&**new); // Takes a reference on the new occupant.
    if let Some(old) = cur.take() {
        framework::refcount::release(&*old); // Releases the previous occupant's reference.
    }
    *cur = Some(new.clone());
}

impl PlumbingSimulator {
    /// Subtracts the curve value for the funding percentage from the pipe-danger fraction, clamped to the range 0 to 1. With no pipes the fraction becomes 0. NaN passes through unchanged.
    /// Target number of pipes in danger is the pipe count times the fraction, truncated. The number of bursts is a fast Gaussian-random value in the range 0 to 2 times (target times the burst fraction). With no bursts and the danger count already at target, nothing more is done.
    /// Otherwise, shuffles a copy of the pipe list with the default random source. From the start: below target, sets the distressed flag on pipes that lack it until the count reaches target. Above target, clears the flag on pipes that have it.
    /// Finally, from the end of the shuffled list, while bursts remain: a pipe in danger that has not burst asks the city's disaster layer for its pipe-burst manager. If a manager exists, it starts a disaster at the pipe's cell. The pipe is then marked as burst and the burst count is incremented. A pipe list longer than the pipe count panics here.
    pub fn apply_pipe_funding(&self, funding: &Percentage) {
        let out = curve_output(&self.st.borrow().curve_268, funding.0 * 100.0);
        let mut level = self.pipe_danger_fraction() - out;
        self.set_pipe_danger_fraction(level);
        if level > 1.0 {
            level = 1.0;
            self.set_pipe_danger_fraction(level);
        } else if 0.0 > level || self.num_pipes() == 0 {
            level = 0.0;
            self.set_pipe_danger_fraction(level);
        }
        let target = cvtt32(self.num_pipes().to_f32_lossy() * level).cast_unsigned();
        let scaled = target.cast_signed().to_f32_lossy() * self.burst_factor();
        let max = cvtt32(scaled + scaled);
        let mut bursts = self
            .st
            .borrow_mut()
            .random
            .as_mut()
            .expect("cRZRandom (+0x50) null (the original does not test)")
            .random_sint32_range_gaussian_fast(0, max);
        if bursts == 0 && self.num_distressed_pipes() == target {
            return;
        }
        let mut v: Vec<Option<Rc<dyn NetworkOccupantInterface>>> = vec![None; self.num_pipes() as usize];
        for (i, p) in self.pipes.borrow().iter().enumerate() {
            v[i] = p.clone();
        }
        framework::libcxx::random_shuffle(&mut v);
        let pipe = |p: &Option<Rc<dyn NetworkOccupantInterface>>| {
            p.clone().expect("null pipe in the vector (the original does not test it)")
        };
        let mut i = 0;
        if self.num_distressed_pipes() < target {
            while i < v.len() && self.num_distressed_pipes() < target {
                let p = pipe(&v[i]);
                if p.get_network_flag() & PIPE_FLAG_DISTRESSED == 0 {
                    p.set_network_flag(PIPE_FLAG_DISTRESSED);
                    self.set_num_distressed_pipes(self.num_distressed_pipes().wrapping_add(1));
                }
                i += 1;
            }
        } else {
            while i < v.len() && self.num_distressed_pipes() > target {
                let p = pipe(&v[i]);
                if p.get_network_flag() & PIPE_FLAG_DISTRESSED != 0 {
                    p.clear_network_flag(PIPE_FLAG_DISTRESSED);
                    self.set_num_distressed_pipes(self.num_distressed_pipes().wrapping_sub(1));
                }
                i += 1;
            }
        }
        let mut j = v.len();
        while bursts != 0 && j > 0 {
            j -= 1;
            let p = pipe(&v[j]);
            if p.get_network_flag() & PIPE_FLAG_DISTRESSED != 0 && p.get_network_flag() & PIPE_FLAG_BURST == 0 {
                let layer = self
                    .city_ref()
                    .get_disaster_layer()
                    .expect("GetDisasterLayer (+0x240) null (the original does not test)");
                if let Some(mgr) = layer.get_disaster_manager(DISASTER_PIPE_BURST) {
                    let (mut x, mut z) = (0u32, 0u32);
                    p.get_occupied_cell(&mut x, &mut z);
                    mgr.attempt_disaster_start_at(x.cast_signed(), z.cast_signed());
                }
                p.set_network_flag(PIPE_FLAG_BURST);
                self.set_num_burst_pipes(self.num_burst_pipes().wrapping_add(1));
                bursts = bursts.wrapping_sub(1);
            }
        }
    }
}

impl Drop for PlumbingSimulator {
    /// Frees the curves, lists and deques through their fields' drop. Releases the department reference if there is one.
    fn drop(&mut self) {
        drop(self.department.get_mut().take());
    }
}

impl Object for PlumbingSimulator {
    // Reference counting: adding a reference increments the count. Releasing decrements it while the count is at least 2. On the last release, the simulator shuts down and is freed through the Rc drop, and returns 0. Interface queries are dispatched through the COM class table below.
    framework::interfaces! { PlumbingSimulator [ref_count => PlumbingSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn PlumbingSimulatorInterface,
    } }
}

impl MessageTarget2Interface for PlumbingSimulator {
    /// Handles messages by type. Occupant insertion and removal go to the insert and remove handlers, unless the holder has the excluded flag. The tunables message re-reads the tunables. The idle message runs `DoIdle` with 5, and the data-carrying idle message runs `DoIdle` with the message's third value and returns its result. The refresh message sets the refresh flags and applies the department's funding percentage through `ApplyPipeFunding`.
    /// The cell-enable message keeps only the top three bits (0xe0) of the cell at `data1 + data2 * CellCountX`, computed in 32 bits, and sets the refresh flag. It and the cycle-done message then continue: when data1 is 0 and the attached deal is a water import or export neighbor deal (the second check runs only if the first is not export), the state is set to 9 and the refresh flag is set. All other messages return true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            msg::SymmetricConnectionsDone(_) => {
                self.set_enabled(1);
                return true;
            }
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1 (+0x50) null (the original does not test)");
                let holder =
                    occ.as_property_holder().expect("AsPropertyHolder (+0x30) null (the original does not test)");
                if holder.has_property(PROP_SKIP_OCCUPANT_MESSAGE) {
                    return true;
                }
                if t == MSG_OCCUPANT_INSERTED {
                    self.do_occupant_inserted(&occ);
                } else {
                    self.do_occupant_removed(&occ);
                }
                return true;
            }
            msg::PipeBurst(_) => {
                let x = msg.get_data(1).trunc::<u32>();
                let z = msg.get_data(2).trunc::<u32>();
                let i = z.wrapping_mul(self.cell_count_x().cast_unsigned()).wrapping_add(x);
                self.st.borrow_mut().cells.as_mut().expect("cell map (+0xc8) null (the original does not test)")
                    [i as usize] &= 0xe0;
                self.set_dirty_flag(1);
            }
            msg::UtilityStatus(_) => {}
            msg::Daily(_) => return self.do_idle(5),
            msg::GraphsView(_) => {
                self.set_dirty_flag(1);
                self.set_age_producers_flag(1);
                let funding = self.department_ref().get_funding_percentage();
                self.apply_pipe_funding(&funding);
                return true;
            }
            msg::Idle(_) => return self.do_idle(msg.get_data(3).trunc::<u32>()),
            msg::ReloadTunables(_) => {
                self.read_simulator_tunable_values();
                return true;
            }
            _ => return true,
        });
        if msg.get_data(1) != 0 {
            return true;
        }
        if let Some(deal) = msg_unknown_qi::<dyn NeighborDealInterface>(msg)
            && (deal.get_type().cast_unsigned() == DEAL_WATER_EXPORT
                || deal.get_type().cast_unsigned() == DEAL_WATER_IMPORT)
        {
            self.set_idle_state(9);
            self.set_dirty_flag(1);
        }
        true
    }
}

/// Reads an unsigned 8-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u8_checked(s: &dyn IStream) -> Result<u8, LoadError> {
    let mut v = 0u8;
    if s.get_uint8(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads an unsigned 16-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_u16_checked(s: &dyn IStream) -> Result<u16, LoadError> {
    let mut v = 0u16;
    if s.get_uint16(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads a signed 64-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
fn read_i64_checked(s: &dyn IStream) -> Result<i64, LoadError> {
    let mut v = 0i64;
    if s.get_sint64(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

impl PlumbingSimulator {
    /// The typed form of `read`: each failure is reported as the [`LoadError`] naming its cause.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let version = read_u16_checked(s)?;
        if version != SAVE_VERSION {
            return Err(LoadError::UnsupportedVersion { expected: u32::from(SAVE_VERSION), got: u32::from(version) });
        }
        let g = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.grid_58.borrow_mut() = g;
        let g = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.watered_grid.borrow_mut() = g;
        let cx = read_u32_checked(s)?;
        self.set_cell_count_x(cx.cast_signed());
        let cz = read_u32_checked(s)?;
        self.set_cell_count_z(cz.cast_signed());
        let (w, h) = (cx.cast_signed(), cz.cast_signed());
        let side = if w < h { h } else { w };
        if w < 0 || h < 0 || u64::from(side.cast_unsigned()).pow(2) > u64::from(MAX_VECTOR_COUNT) {
            return Err(LoadError::InvalidDimension { width: w, height: h });
        }
        self.set_bitmap_size(side);
        if self.st.borrow().bitmap.is_none() {
            let bytes = ((side.wrapping_mul(side).cast_unsigned()) >> 3) & 0x1fff_fffc;
            self.st.borrow_mut().bitmap = Some(vec![0u32; (bytes / 4) as usize]);
        }
        let n = (h.cast_unsigned()).wrapping_mul(w.cast_unsigned());
        if self.st.borrow().cells.is_none() {
            self.st.borrow_mut().cells = Some(vec![0u8; n as usize]);
        }
        if n != 0 {
            let mut st = self.st.borrow_mut();
            let cells = st.cells.as_mut().expect("cell map (+0xc8)");
            if cells.len() < n as usize {
                return Err(LoadError::InvalidDimension { width: w, height: h });
            }
            for cell in &mut cells[..n as usize] {
                *cell = read_u8_checked(s)?;
            }
        }
        self.set_cycle_count(read_i32_checked(s)?);
        self.set_average_pollution(read_u32_checked(s)?);
        self.set_upkeep_total(read_i64_checked(s)?);
        let mut count = read_bounded_count(s, MAX_VECTOR_COUNT)?;
        self.set_num_polluted_water_sources(read_u32_checked(s)?.cast_signed());
        let mut local = WaterProducer::default();
        while count != 0 {
            count -= 1;
            local.efficiency = 0.0;
            local.polluted = 0;
            self.read_water_producer(s, &mut local);
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            self.producers.borrow_mut().push(Rc::new(RefCell::new(local.clone())));
        }
        local.efficiency = 0.0;
        local.occupant = None;
        self.read_water_producer(s, &mut local);
        *self.current_producer.borrow_mut() = None;
        if let Some(occ) = &local.occupant {
            let found = self
                .producers
                .borrow()
                .iter()
                .find(|p| p.borrow().occupant.as_ref().is_some_and(|o| Rc::ptr_eq(o, occ)))
                .cloned();
            *self.current_producer.borrow_mut() = found;
        } else {
            let found = self.producers.borrow().iter().find(|p| p.borrow().occupant.is_none()).cloned();
            *self.current_producer.borrow_mut() = found;
        }
        drop(local.occupant.take());
        let mut it = Box::new(new_scanning_iterator());
        ::av_lib::load_save_help::read_scanning_iterator(s, &mut it);
        self.st.borrow_mut().scanning_iterator = Some(it);
        self.set_water_demand(read_i64_checked(s)?);
        self.set_num_pipes(read_bounded_count(s, MAX_VECTOR_COUNT)?);
        self.set_num_distressed_pipes(read_u32_checked(s)?);
        self.set_num_burst_pipes(read_u32_checked(s)?);
        self.reindex_pipes();
        for _ in 0..self.num_pipes() {
            let p: Option<Rc<dyn NetworkOccupantInterface>> =
                ::av_lib::load_save::read_serializable_as(s, IID_PIPE, false).ok().flatten();
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            self.append_pipe(p);
        }
        let d = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.department.borrow_mut() = d;
        self.set_grids_ready(true);
        self.set_idle_state(0);
        self.set_water_production_capacity(read_i64_checked(s)?);
        self.set_water_consumed(read_i64_checked(s)?);
        self.set_water_imported(read_i64_checked(s)?);
        self.set_water_exported(read_i64_checked(s)?);
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for PlumbingSimulator {
    /// Writes the state in version 4: both grids, the cell counts, the map bytes, and the counters (including the 64-bit total and the water-source and polluted counts). Then writes each producer, the current producer (a zeroed producer when none), the scanning iterator, the water demand, the three pipe counters, each pipe, the department, and the capacity, consumption, import and export totals. Returns true.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(SAVE_VERSION);
        let g = self.grid_58.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        let g = self.watered_grid.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        s.set_uint32(self.cell_count_x().cast_unsigned());
        s.set_uint32(self.cell_count_z().cast_unsigned());
        let n = (self.cell_count_x().cast_unsigned()).wrapping_mul(self.cell_count_z().cast_unsigned());
        {
            let st = self.st.borrow();
            for i in 0..n as usize {
                s.set_uint8(st.cells.as_ref().expect("cell map (+0xc8) null")[i]);
            }
        }
        s.set_sint32(self.cycle_count());
        s.set_uint32(self.average_pollution());
        s.set_sint64(self.upkeep_total());
        let producers = self.producers.borrow().clone();
        s.set_uint32(producers.len().trunc::<u32>());
        s.set_uint32(self.num_polluted_water_sources().cast_unsigned());
        for p in &producers {
            self.write_water_producer(s, &p.borrow());
        }
        let current = self.current_producer.borrow().clone();
        match current {
            Some(p) => self.write_water_producer(s, &p.borrow()),
            None => self.write_water_producer(s, &WaterProducer::default()),
        };
        {
            let st = self.st.borrow();
            ::av_lib::load_save_help::write_scanning_iterator(
                s,
                st.scanning_iterator.as_ref().expect(SCANNING_ITERATOR_NULL),
            );
        }
        s.set_sint64(self.water_demand());
        s.set_uint32(self.num_pipes());
        s.set_uint32(self.num_distressed_pipes());
        s.set_uint32(self.num_burst_pipes());
        let pipes = self.pipes.borrow().clone();
        for p in &pipes {
            ::av_lib::load_save::write_serializable_rc(s, p.as_ref());
        }
        let d = self.department.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, d.as_ref());
        s.set_sint64(self.water_production_capacity());
        s.set_sint64(self.water_consumed());
        s.set_sint64(self.water_imported());
        s.set_sint64(self.water_exported());
        true
    }

    /// Reads the state. Only version 4 is accepted, otherwise returns false. This mirrors Write: the max cell dimension is set from the two cell counts, and the grids and map are allocated only if missing. Producers are appended in order. The current producer is restored as the first node with the same occupant (or none). A new scanning iterator is created, and the previous one is not released. Pipes are read, with null entries also added, then the department. Sets the grids-ready flag, resets the idle state to 0, and returns true.
    /// A record that cannot be what Write produced fails the read: cell counts that are negative or whose square side exceeds [`MAX_VECTOR_COUNT`] cells (before anything is allocated), a map already allocated smaller than the counts, and a stream error in the producer or pipe lists (nothing more is added) or at the end.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns the simulator's class identifier (CLSID).
        return CLSID_PLUMBING_SIMULATOR
    }
}

impl PlumbingSimulatorInterface for PlumbingSimulator {
    /// Sets up the simulator once, guarded by a static-initialized flag.
    /// Each dependency is created or acquired only if it is still null: the city handle, a random generator seeded from the current time, the occupant manager, and the pollution and neighbors simulators taken from the city (each with an added reference).
    /// On first use, sets the tunables and registers this agent with the simulator in phases 6, 4 and 10 under a fixed name. Ensures the notification handler exists and registers its six notifications.
    /// Creates the department budget (name, maximum funding, one line item with name), or on an existing department removes line item 1.
    /// If the grids are already ready, sets the ready flag and returns true. Otherwise creates the two grids if missing, sets their dimensions and maximum value, zeroes the map, clears the bitmap, and creates the scanning iterator over the rectangle (0, 0, width-1, height-1), with negative bounds clamped to zero. Resets the two iterator fields to 0 and 1, then returns true.
    fn init(&self) -> bool {
        STATIC_INITIALIZED.with(|c| {
            if !c.get() {
                c.set(true);
            }
        });
        if self.city.borrow().is_none() {
            let c = ctx().city();
            framework::refcount::add_ref(&*c); // Takes an extra reference on the city.
            *self.city.borrow_mut() = Some(c);
        }
        if self.st.borrow().random.is_none() {
            self.st.borrow_mut().random = Some(Random::new(u32::MAX));
        }
        if self.occupant_manager.borrow().is_none() {
            let om =
                self.city_ref().get_occupant_manager().expect("GetOccupantManager null (the original calls AddRef)");
            framework::refcount::add_ref(&*om); // Takes an extra reference on the occupant manager.
            *self.occupant_manager.borrow_mut() = Some(om);
        }
        if self.pollution_simulator.borrow().is_none() {
            let p = self
                .city_ref()
                .get_pollution_simulator()
                .expect("GetPollutionSimulator null (the original calls AddRef)");
            framework::refcount::add_ref(&*p); // Takes an extra reference on the pollution simulator.
            *self.pollution_simulator.borrow_mut() = Some(p);
        }
        if self.neighbors_simulator.borrow().is_none() {
            let n = self
                .city_ref()
                .get_neighbors_simulator()
                .expect("GetNeighborsSimulator null (the original calls AddRef)");
            framework::refcount::add_ref(&*n); // Takes an extra reference on the neighbors simulator.
            *self.neighbors_simulator.borrow_mut() = Some(n);
        }
        if !self.initialized() {
            self.set_initialized(true);
            self.read_simulator_tunable_values();
            let sim = ctx().simulator();
            let name = EngineString::from_str("cSC4PlumbingSimulator");
            let t = self.as_target();
            for phase in AGENT_PHASES {
                sim.add_agent(t.as_ref(), phase, &name, 2);
            }
            if self.ms2.borrow().is_none() {
                // The original's AddRef has no pair: the message2::MessageServer2Interface does not expose a refcount.
                let ms2 = sl_ms2().expect("SL::spMS2 null (the original calls AddRef)");
                *self.ms2.borrow_mut() = Some(ms2.clone());
                if let Some(t) = &t {
                    MESSAGES.add(&*ms2, t);
                }
            }
            let existing = self.department.borrow().clone();
            match existing {
                None => {
                    let bs = ctx().budget_sim();
                    let d = bs.create_department_budget(DEPARTMENT_ID.0, DEPARTMENT_ID.1);
                    *self.department.borrow_mut() = d;
                    let d = self.department_ref();
                    d.set_department_name(DEPARTMENT_NAME.0, DEPARTMENT_NAME.1);
                    d.set_max_allowed_funding_percentage(&self.max_funding());
                    let li = d
                        .create_line_item(LINE_ITEM_ID, false)
                        .expect("CreateLineItem null (the original does not test)");
                    li.set_name(LINE_ITEM_NAME.0, LINE_ITEM_NAME.1);
                }
                Some(d) => d.remove_line_item(1),
            }
        }
        if self.grids_ready() {
            return true;
        }
        self.set_grids_ready(true);
        if self.grid_58.borrow().is_none() {
            *self.grid_58.borrow_mut() = Some(Self::new_grid(GRID_58_ID));
        }
        if self.watered_grid.borrow().is_none() {
            *self.watered_grid.borrow_mut() = Some(Self::new_grid(WATERED_GRID_ID));
        }
        let city = self.city_ref();
        let w = city.cell_count_x();
        self.set_cell_count_x(w);
        let h = city.cell_count_z();
        self.set_cell_count_z(h);
        let side = if w < h { h } else { w };
        self.set_bitmap_size(side);
        let n = (w.cast_unsigned()).wrapping_mul(h.cast_unsigned()) as usize;
        {
            let mut st = self.st.borrow_mut();
            let cells = st.cells.get_or_insert_with(|| vec![0u8; n]);
            cells[..n].fill(0);
        }
        {
            let mut st = self.st.borrow_mut();
            let bits = st.bitmap.get_or_insert_with(|| {
                let bytes = ((side.wrapping_mul(side).cast_unsigned()) >> 3) & 0x1fff_fffc;
                vec![0u32; (bytes / 4) as usize]
            });
            ::av_lib::su_bitmaps::bit1_clear(bits, side);
        }
        if self.st.borrow().scanning_iterator.is_none() {
            self.st.borrow_mut().scanning_iterator = Some(Box::new(new_scanning_iterator()));
        }
        let w = city.cell_count_x();
        let h = city.cell_count_z();
        {
            let mut st = self.st.borrow_mut();
            let it = st.scanning_iterator.as_mut().expect("ScanningIterator (+0x1b0)");
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = w.wrapping_sub(1);
            it.rect.bottom = h.wrapping_sub(1);
            if w <= 0 {
                it.rect.right = 0;
            }
            if h <= 0 {
                it.rect.bottom = 0;
            }
        }
        self.set_idle_state(0);
        self.set_dirty_flag(1);
        true
    }

    /// Shuts the simulator down, once. Deletes the random generator and releases the city, occupant manager, pollution, neighbors and department handles.
    /// Removes the six notifications, releases the notification handler, and removes this agent from the city's simulator.
    /// Shuts down and releases the grids, then deletes the map, bitmap, producers (releasing each occupant), scanning iterator, current iterator and pipes (releasing each one).
    /// Resets the pipe-related counters to zero and returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        self.st.borrow_mut().random = None;
        if let Some(c) = self.city.borrow_mut().take() {
            framework::refcount::release(&*c); // Releases the city reference.
        }
        if let Some(om) = self.occupant_manager.borrow_mut().take() {
            framework::refcount::release(&*om); // Releases the occupant manager reference.
        }
        if let Some(p) = self.pollution_simulator.borrow_mut().take() {
            framework::refcount::release(&*p); // Releases the pollution simulator reference.
        }
        if let Some(n) = self.neighbors_simulator.borrow_mut().take() {
            framework::refcount::release(&*n); // Releases the neighbors simulator reference.
        }
        drop(self.department.borrow_mut().take());
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            if let Some(t) = self.as_target() {
                MESSAGES.remove(&*ms2, &t);
            }
            // Releasing the message's pointer is the drop of the Rc, since the trait
            //             has no refcount.
            drop(ms2);
        }
        if let Some(sim) = ctx().city().get_simulator() {
            sim.remove_agent_by_target(self.as_target().as_ref());
        }
        for g in [&self.grid_58, &self.watered_grid] {
            let g = g.borrow_mut().take();
            if let Some(g) = g {
                g.shutdown();
                framework::refcount::release(&*g); // Releases the grid reference.
            }
        }
        drop(self.st.borrow_mut().cells.take());
        drop(self.st.borrow_mut().bitmap.take());
        let producers = std::mem::take(&mut *self.producers.borrow_mut());
        for p in &producers {
            // the original's Release through the pointer (a null one crashes); the reference is the Rc's
            let _ = p
                .borrow()
                .occupant
                .as_ref()
                .expect("WaterProducer without an occupant (the original does not test it)");
        }
        drop(producers);
        drop(self.st.borrow_mut().scanning_iterator.take());
        *self.current_producer.borrow_mut() = None;
        self.pipe_index.borrow_mut().clear();
        let pipes = std::mem::take(&mut *self.pipes.borrow_mut());
        for p in &pipes {
            // the original's Release through the pointer (a null one crashes); the reference is the Rc's
            let _ = p.as_ref().expect("null pipe in list +0x200 (the original does not test it)");
        }
        // The pipe and distressed-pipe counts share one 64-bit field in the original, cleared together.
        self.set_num_pipes(0);
        self.set_num_distressed_pipes(0);
        self.set_num_burst_pipes(0);
        self.set_num_polluted_water_sources(0);
        true
    }

    /// Returns the tract value of the watered grid at (x, z).
    fn get_supply_value(&self, x: i32, z: i32) -> u8 {
        self.watered().get_tract_value(x, z)
    }
    /// Outputs the watered grid, adding a reference to it.
    fn get_supply_value_map_ptr(&self, out_watered_grid: &mut Option<Rc<dyn SimGridInterface<u8>>>) {
        *out_watered_grid = self.watered_grid.borrow().clone();
    }
    /// Returns the watered grid, if any.
    fn get_watered_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.watered_grid.borrow().clone()
    }
    /// Returns whether the cell at (x, z) has watered buildings, i.e. its grid data masked with 3 equals 3.
    /// Coordinates outside the grid cause a panic rather than reading past the data.
    fn are_watered_buildings_in_cell(&self, x: i32, z: i32) -> bool {
        let grid = self.watered();
        let data = grid.get_grid_data();
        let v = data[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()].get();
        v & 3 == 3
    }
    /// Returns whether the building is watered. Its position is read into a zeroed buffer, converted to a tract on the watered grid, and that cell is checked for watered buildings.
    fn is_building_watered(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let (mut x, mut z) = (0i32, 0i32);
        self.watered().position_to_tract(pos[0], pos[2], &mut x, &mut z);
        PlumbingSimulatorInterface::are_watered_buildings_in_cell(self, x, z)
    }
    /// Returns the production of the first producer matching this occupant, or 0 if none matches.
    fn get_water_production(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        for wp in self.producers.borrow().iter() {
            let w = wp.borrow();
            if occ_eq(occupant, w.occupant.as_ref()) {
                return w.production.cast_signed();
            }
        }
        0
    }
    /// Returns whether the cell at (x, z) is watered, taken from bit 0 of the watered grid's cell value.
    fn is_cell_watered(&self, x: i32, z: i32) -> bool {
        self.watered().get_cell_value(x, z) & 1 != 0
    }
    /// Returns the number of water sources.
    fn get_num_water_sources(&self) -> i32 {
        self.producers.borrow().len().trunc::<i32>()
    }
    /// Returns the number of polluted water sources.
    fn get_num_polluted_water_sources(&self) -> i32 {
        self.num_polluted_water_sources()
    }
    /// Returns the water production capacity, truncated to 32 bits.
    fn get_water_production_capacity(&self) -> i32 {
        self.water_production_capacity().trunc::<i32>()
    }
    /// Returns the water consumed, truncated to 32 bits.
    fn get_water_consumed(&self) -> i32 {
        self.water_consumed().trunc::<i32>()
    }
    /// Returns the water imported, truncated to 32 bits.
    fn get_water_imported(&self) -> i32 {
        self.water_imported().trunc::<i32>()
    }
    /// Returns the water exported, truncated to 32 bits.
    fn get_water_exported(&self) -> i32 {
        self.water_exported().trunc::<i32>()
    }
    /// Returns the number of pipes.
    fn get_num_pipes(&self) -> i32 {
        self.num_pipes().cast_signed()
    }
    /// Returns the number of distressed pipes.
    fn get_num_distressed_pipes(&self) -> i32 {
        self.num_distressed_pipes().cast_signed()
    }
    /// Returns the number of burst pipes.
    fn get_num_burst_pipes(&self) -> i32 {
        self.num_burst_pipes().cast_signed()
    }
    /// Returns the number of watered buildings.
    fn get_num_watered_buildings(&self) -> i32 {
        self.num_watered_buildings()
    }
    /// Returns the number of unwatered buildings, computed as a 32-bit total minus the watered count.
    fn get_num_unwatered_buildings(&self) -> i32 {
        self.num_buildings_total().wrapping_sub(self.num_watered_buildings())
    }
    /// Returns the water demand, truncated to 32 bits.
    fn get_water_demand(&self) -> i32 {
        self.water_demand().trunc::<i32>()
    }
    /// Finds the first producer matching this occupant. For each non-null output, writes its production, capacity, efficiency and polluted flag.
    /// The final output is filled from a property lookup on the occupant's property holder, and that lookup's result is not checked.
    /// Returns false if no producer matches.
    fn get_water_producer_info(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_production: Option<&mut u32>,
        out_capacity: Option<&mut u32>,
        out_efficiency: Option<&mut Percentage>,
        out_polluted: Option<&mut bool>,
        out_age_capacity: Option<&mut u32>,
    ) -> bool {
        let node = self.producers.borrow().iter().find(|wp| occ_eq(occupant, wp.borrow().occupant.as_ref())).cloned();
        let Some(node) = node else { return false };
        let w = node.borrow().clone();
        if let Some(p) = out_production {
            *p = w.production;
        }
        if let Some(p) = out_capacity {
            *p = w.capacity.cast_unsigned();
        }
        if let Some(p) = out_efficiency {
            *p = Percentage(w.efficiency);
        }
        if let Some(p) = out_polluted {
            *p = w.polluted != 0;
        }
        if let Some(p) = out_age_capacity {
            let occ = occupant.expect("occupant null (the original does not test)");
            let holder = occ.as_property_holder().expect("AsPropertyHolder (+0x30) null (the original does not test)");
            prop_u32(&*holder, PROP_AGE_CAPACITY, p);
        }
        true
    }
    /// Computes the producer's condition as a percentage. Reads the occupant's age from its property holder and returns false if it is absent.
    /// Looks up a response curve from the holder's property (returns false if absent), evaluates it at the age, and writes the result to the output. Returns true.
    fn get_water_producer_condition_percent(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_percentage: &mut Percentage,
    ) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder (+0x30) null (the original does not test)");
        let mut age = 0.0f32;
        if !prop_f32(&*holder, PROP_AGE, &mut age) {
            return false;
        }
        let holder = occ.as_property_holder().expect("AsPropertyHolder (+0x30) null (the original does not test)");
        let Some(p) = holder.get_property(PROP_PRODUCTION_CURVE) else { return false };
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_property(Some(&*p));
        *out_percentage = Percentage(curve_output(&curve, age));
        true
    }
    /// Looks up the occupant's water budget item in the budget simulator and writes its cost to the output. Returns true only when the item is found.
    /// The temporary budget item starts fully zeroed.
    fn get_occupant_monthly_upkeep_cost(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_cost: &mut i64,
    ) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder();
        let mut item = BudgetSimulator_BudgetItem::default();
        let bsim = ctx().budget_sim();
        if !bsim.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_WATER, &mut item) {
            return false;
        }
        *out_cost = item.cost;
        true
    }
    /// Scans the water producers for the lowest-funded candidate and the most-spent candidate. Outputs change only when a candidate is found.
    /// Only producers with a water budget item are considered. The department's local-funding check is called for each one, and a producer replaces the current lowest-funded candidate when its funding is lower than the best so far (starting at 2.0).
    /// Age is read as a float, defaulting to 0 when absent. The spend ratio is the age divided by the larger of the warning and failure thresholds, which defaults to 99 when absent. A producer whose ratio exceeds the running maximum (starting at 0) becomes the most-spent candidate.
    /// Reference counts are adjusted whenever a candidate changes.
    /// At the end, the most-spent occupant and its ratio times 100, truncated to an integer, go to one output. The lowest-funded occupant and its funding value go to the other.
    /// Null output pointers cannot occur here because outputs are references.
    fn find_water_buildings(
        &self,
        out_funding_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        out_funding: &mut Percentage,
        out_age_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        out_spend_percent: &mut i32,
    ) {
        let producers: Vec<WaterProducerRef> = self.producers.borrow().clone();
        if producers.is_empty() {
            return;
        }
        let bsim = ctx().try_budget_sim();
        let mut best_funding = 2.0f32;
        let mut best_age = 0.0f32;
        let mut funding_occ: Option<Rc<dyn OccupantInterface>> = None;
        let mut age_occ: Option<Rc<dyn OccupantInterface>> = None;
        for node in &producers {
            let occ =
                node.borrow().occupant.clone().expect("null occupant in the producer (the original does not test it)");
            let holder = occ.as_property_holder();
            let mut item = BudgetSimulator_BudgetItem::default();
            let bs = bsim.as_ref().expect("SL::spBudgetSim null (the original does not test)");
            if bs.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_WATER, &mut item) {
                let local =
                    self.department_ref().is_locally_funded_object_in_department(holder.as_ref(), BUDGET_PURPOSE_WATER);
                if local && best_funding > item.local_funding {
                    swap_ref(&mut funding_occ, &occ);
                    best_funding = item.local_funding;
                }
            }
            let h = holder.expect("AsPropertyHolder (+0x30) null (the original does not test)");
            let (mut age, mut warn, mut fail) = (0.0f32, 99.0f32, 99.0f32);
            prop_f32(&*h, PROP_AGE, &mut age);
            prop_f32(&*h, PROP_AGE_WARN, &mut warn);
            prop_f32(&*h, PROP_AGE_FAIL, &mut fail);
            let ratio = age / if warn > fail { warn } else { fail };
            if ratio > best_age {
                swap_ref(&mut age_occ, &occ);
                best_age = ratio;
            }
        }
        if let Some(o) = &age_occ {
            *out_age_occupant = Some(o.clone());
            // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
            framework::refcount::add_ref(&**o); // Takes a reference on the replacement candidate.
            *out_spend_percent = cvtt32(best_age * 100.0);
        }
        if let Some(o) = &funding_occ {
            *out_funding_occupant = Some(o.clone());
            framework::refcount::add_ref(&**o); // Takes a reference on the occupant handed to the caller.
            *out_funding = Percentage(best_funding);
        }
        if let Some(o) = age_occ {
            framework::refcount::release(&*o); // Releases the occupant being replaced.
        }
        if let Some(o) = funding_occ {
            framework::refcount::release(&*o); // Releases the previous candidate once it has been replaced.
        }
    }
    /// Appends every water producer occupant to the list, taking a reference on each.
    fn get_water_producers(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        for wp in self.producers.borrow().iter() {
            let occ =
                wp.borrow().occupant.clone().expect("null occupant in the producer (the original does not test it)");
            // Kept as a real count (observable): the plumbing fixtures (r_o0_07b/07c) log each AddRef/Release.
            framework::refcount::add_ref(&*occ); // Increments the reference count of the occupant.
            out_occupants.push(occ);
        }
    }
}

mod pipe_index;
#[cfg(test)]
mod tests_copy_pipes;
#[cfg(test)]
mod tests_cycle;
#[cfg(test)]
mod tests_network;
use pipe_index::PipeIndex;

/// The identity a pipe is indexed by: its address.
fn pipe_key(p: &Rc<dyn NetworkOccupantInterface>) -> usize {
    Rc::as_ptr(p).cast::<()>().addr()
}

#[cfg(test)]
mod tests_pipe_index;
#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_production;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_support;
