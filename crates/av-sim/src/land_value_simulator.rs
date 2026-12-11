//! Land value simulator: computes the per-tract land value map that development and growth read.
//! State: the intrinsic, total and working value maps; the slope map; a dirty flag; the idle state
//! machine and its tract iterators; the sum and count of the current pass; the altitude histogram
//! and its shift; the altitude effect curve; the average land value and average altitude; the
//! tunables; two response curves; a map from developer to weight; and the minimum, maximum and mode
//! altitudes.
//! The `DoIdle`'s local timer is not read by anyone, but its start is a clock read:
//! [`idle_rz_timer_start`].
//! Unlike the original game, a null pointer that is dereferenced without a test (grids, terrain,
//! zone manager, iterators, tunable properties, history warehouse) panics with the reason instead
//! of crashing. The null message sender only skips the call, as in the other simulators.
//! The inline dynamic limit timer's budget is the milliseconds times the limit timer's shared
//! milliseconds-to-cycles coefficient, in `mach_absolute_time` units.
//! The developers' map is a `BTreeMap` keyed by the `Rc`'s address, and the cursor keeps the node's key.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Bound;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicI32, Ordering};

use ::av_lib::map_utilities::{GridView, map_cells, process_two_grids_parallel};
use ::av_lib::response_curve::ResponseCurve as LibCurve;
use av_iface::*;
use framework::message2::{Message2 as Msg2, MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Returns this object's serializable sub-object when asked for `Serializable`.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;
/// Returns the message-target sub-object when asked for `MessageTarget2Interface`.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Returns this simulator's class ID.
pub const LAND_VALUE_SIMULATOR_CLSID: u32 = 0xe990c18e;
/// The three grids are read with the sim-grid IID, the float one included.
pub const IID_SIM_GRID_U8: u32 = 0xc9bd939a;
/// Init sets the instance ID on the grids.
pub const INTRINSIC_LAND_VALUE_MAP_ID: u32 = 0x89d5bb39;
pub const TOTAL_LAND_VALUE_MAP_ID: u32 = 0x89d5bb51;
pub const WORK_LAND_VALUE_MAP_ID: u32 = 0x89d5bb60;
pub const SLOPE_MAP_ID: u32 = 0x49d5bb6f;
/// Init: SetTractSize(8) do slopeMap.
pub const SLOPE_MAP_TRACT_SIZE: i32 = 8;
/// Init (`SetHistoryDataQueueLength`) e `DoIdle` 8 (RecordHistoryData): histórico do valor médio.
pub const HISTORY_AVERAGE_LAND_VALUE: u32 = 0x6a663ac8;
/// Subscribes to the message sender on init, unsubscribes on shutdown, and handles its messages in `do_message`.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
pub const MSG_0X678E6E3A: u32 = <msg::RectChangedB as MessageId>::ID;
pub const MSG_0X278E6003: u32 = <msg::TerrainEditA as MessageId>::ID;
pub const MSG_0X07699455: u32 = <msg::ZoneChange as MessageId>::ID;
/// `DoMessage`: messages from spSimulator (`AddAgent` in phases 0, 10, 4 and 6).
pub const MSG_SIM_0X66956814: u32 = <msg::Daily as MessageId>::ID;
pub const MSG_SIM_0X66956816: u32 = <msg::GraphsView as MessageId>::ID;
pub const MSG_SIM_0X6695681A: u32 = <msg::Idle as MessageId>::ID;
/// Sent at the end of each simulation cycle.
pub const MSG_LAND_VALUE_DONE: u32 = <msg::LandValueDone as MessageId>::ID;

/// Tunable values are read from the exemplar with this type ID and instance ID.
pub const EXEMPLAR_TYPE: u32 = 0x6534284a;
pub const TUNING_GROUP: u32 = 0xe7e2c2db;
pub const TUNING_INSTANCE: u32 = 0xe7e2c8d8;
pub const PROP_TRACT_SIZE: u32 = 0x47e2c200;
pub const PROP_BASE_VALUE: u32 = 0x47e2c300;
pub const PROP_TYPE_THRESHOLDS: u32 = 0x47e2c301;
pub const PROP_DISTANCE_EFFECT: u32 = 0x47e2c310;
pub const PROP_ALTITUDE_CURVE: u32 = 0x47e2c320;
pub const PROP_DEVELOPER_TYPES: u32 = 0x47e2c330;
pub const PROP_DEVELOPER_WEIGHTS: u32 = 0x47e2c331;
pub const PROP_DESIRABILITY_CURVE: u32 = 0x47e2c332;

thread_local! {
    /// Records whether the one-time static setup has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// Reports whether the one-time static setup has run.
pub fn static_initialized() -> bool {
    STATIC_INITIALIZED.with(std::cell::Cell::get)
}

/// The history of a `DynamicLimitTimer`, kept as a local in `DoIdle`: the cadence of the clock check
/// (the guard writes the u64 1024), then the trend.
pub struct TimerHistory {
    pub interval: AtomicI32,
    pub trend: AtomicI32,
}

impl TimerHistory {
    pub(crate) const fn new() -> Self {
        Self { interval: AtomicI32::new(1024), trend: AtomicI32::new(0) }
    }
}

/// `DoIdle(unsigned int)::sTimerHistoryInitIntrinsic` (estado 1).
pub static TIMER_HISTORY_INIT_INTRINSIC: TimerHistory = TimerHistory::new();
/// `sTimerHistoryAverageAltitude` (estado 3).
pub static TIMER_HISTORY_AVERAGE_ALTITUDE: TimerHistory = TimerHistory::new();
/// `sTimerHistoryAltitudeEffect` (estado 4).
pub static TIMER_HISTORY_ALTITUDE_EFFECT: TimerHistory = TimerHistory::new();
/// `sTimerHistorySlope` (estado 5).
pub static TIMER_HISTORY_SLOPE: TimerHistory = TimerHistory::new();
/// `sTimerHistoryAverage` (estado 8).
pub static TIMER_HISTORY_AVERAGE: TimerHistory = TimerHistory::new();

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

use framework::x86::cvttss2si as cvtt;

use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions =
    subscriptions![msg::OccupantInserted, msg::OccupantRemoved, msg::RectChangedB, msg::TerrainEditA, msg::ZoneChange];

/// A `DynamicLimitTimer` with the inline constructor from `DoIdle`: its deadline, its counter, its
/// step (the `interval` of the history), whether it overran, and the history.
pub struct DynamicLimitTimer {
    pub deadline: u64,
    pub count: i32,
    pub interval: i32,
    pub timed_out: bool,
    pub history: &'static TimerHistory,
}

impl DynamicLimitTimer {
    /// The inline constructor: deadline = now + `(float)ms * sMillisecsToCyclesCoeff` converted to
    /// u64 (above 2^63 it subtracts, converts and sets the top bit).
    fn start(ms: u32, history: &'static TimerHistory) -> Self {
        let now = mach_absolute_time();
        let scaled = ms.to_f32_lossy() * millisecs_to_cycles_coeff();
        let shifted = scaled - 9.223_372e18f32;
        let add = if scaled >= 9.223_372e18f32 {
            (cvtt64(shifted).cast_unsigned()) ^ 0x8000_0000_0000_0000
        } else {
            cvtt64(scaled).cast_unsigned()
        };
        Self {
            deadline: now.wrapping_add(add),
            count: 0,
            interval: history.interval.load(Ordering::Relaxed),
            timed_out: false,
            history,
        }
    }

    /// The inline head of each loop: adds the step and, with the low 10 bits zeroed, compares the
    /// deadline with the clock (signed); true to stop.
    fn out_of_time(&mut self) -> bool {
        self.count = self.count.wrapping_add(self.interval);
        if self.count.trunc::<u16>().trailing_zeros() >= 10
            && (self.deadline.wrapping_sub(mach_absolute_time()).cast_signed()) < 0
        {
            self.timed_out = true;
            return true;
        }
        self.timed_out
    }
}

/// Drop logic of the dynamic limit timer, over raw values: `count` is the u32 counter and `history` holds the cadence (index 0, u32) and the trend (index 1, i32).
/// Below 0x400 nothing happens. From 0x5400 on, the trend increments and, on reaching 16, resets to 0 and the cadence is halved if it is at least 2.
/// From 0x400 to 0x13ff, the trend decrements and, on reaching -4, resets to 0 and the cadence doubles if it is at most 0x3ff. From 0x1400 to 0x53ff nothing happens.
pub fn dynamic_limit_timer_dtor(count: u32, history: &mut [u32; 2]) {
    if count < 0x400 {
        return;
    }
    let interval = if count >= 0x5400 {
        history[1] = history[1].wrapping_add(1);
        if (history[1].cast_signed()) < 16 {
            return;
        }
        history[1] = 0;
        if history[0] < 2 {
            return;
        }
        history[0] >> 1
    } else {
        if count > 0x13ff {
            return;
        }
        history[1] = history[1].wrapping_sub(1);
        if (history[1].cast_signed()) > -4 {
            return;
        }
        history[1] = 0;
        if history[0] > 0x3ff {
            return;
        }
        history[0].wrapping_add(history[0])
    };
    history[0] = interval;
}

/// `DoIdle` starts a local clock timer first thing and drops it unread. The value is dead, but the read is not: each clock read advances the deterministic clock (`framework::clock::READ_NS`).
/// Without it, every later slice of the step (idle-time elapsed, dynamic limit timers) would start earlier, and the idle work of the agents would land in other steps. The same timer is started for the same reason in the other idle loops that start it.
pub fn idle_rz_timer_start() {
    let timer =
        ::av_win::controls::value_support::Timer::new(::av_win::controls::value_support::timer_units::MILLISECONDS);
    timer.start();
}

/// Drop for the inline timer: applies `dynamic_limit_timer_dtor` with its counter and its history.
/// The two integers of the shared history are atomics here, but they are accessed without a lock, since `DoIdle` runs on the game thread.
pub fn dynamic_limit_timer_drop(t: &mut DynamicLimitTimer) {
    let h = t.history;
    let mut v = [h.interval.load(Ordering::Relaxed).cast_unsigned(), h.trend.load(Ordering::Relaxed).cast_unsigned()];
    dynamic_limit_timer_dtor(t.count.cast_unsigned(), &mut v);
    h.interval.store(v[0].cast_signed(), Ordering::Relaxed);
    h.trend.store(v[1].cast_signed(), Ordering::Relaxed);
}

/// The tract iterator (`tract_iter` and `slope_iter` use it; both are created in Init): its state
/// (0 new, 1 walking, 2 end), x, z, step, and rectangle (x1, y1, x2, y2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TractIterator {
    pub state: u8,
    pub x: i32,
    pub z: i32,
    pub step: i32,
    pub rect: GridRect<i32>,
}

impl TractIterator {
    /// The inline constructor of Init: state 0, (0, 0), step 1, rectangle
    /// (`INT_MIN`, `INT_MIN`, `INT_MAX`, `INT_MAX`).
    pub fn new() -> Self {
        Self {
            state: 0,
            x: 0,
            z: 0,
            step: 1,
            rect: GridRect { x1: i32::MIN, y1: i32::MIN, x2: i32::MAX, y2: i32::MAX },
        }
    }

    /// Init: (0, 0)..(n - 1), each side 0 if the count is not positive.
    fn set_extent(&mut self, nx: i32, nz: i32) {
        self.rect.x1 = 0;
        self.rect.y1 = 0;
        self.rect.x2 = nx.wrapping_sub(1);
        self.rect.y2 = nz.wrapping_sub(1);
        if nx <= 0 {
            self.rect.x2 = 0;
        }
        if nz <= 0 {
            self.rect.y2 = 0;
        }
    }

    /// The inline restart: (0, 0), state 0, or 2 if the rectangle does not contain (0, 0).
    pub fn reset(&mut self) {
        self.x = 0;
        self.z = 0;
        self.state = 0;
        if self.rect.x1 > 0 || self.rect.y1 > 0 || self.rect.x2 < 0 || self.rect.y2 < 0 {
            self.state = 2;
        }
    }

    /// The inline step: 0 becomes 1 without moving; 2 is the end; otherwise x += step and, past x2, x = x1 and
    /// z += step (past y2, state 2 and the end).
    pub fn step(&mut self) -> Option<(i32, i32)> {
        match self.state {
            0 => {
                self.state = 1;
            }
            2 => return None,
            _ => {
                self.x = self.x.wrapping_add(self.step);
                if self.x > self.rect.x2 {
                    self.x = self.rect.x1;
                    self.z = self.z.wrapping_add(self.step);
                    if self.z > self.rect.y2 {
                        self.state = 2;
                        return None;
                    }
                }
            }
        }
        Some((self.x, self.z))
    }
}

impl Default for TractIterator {
    fn default() -> Self {
        Self::new()
    }
}

/// The data passed to `AddDesirability` as a raw pointer (built in `DoIdle`): the developer's
/// weight, then the curve.
pub struct DesirabilityData<'a> {
    pub weight: f32,
    pub curve: Option<&'a ResponseCurve>,
}

/// Builds the evaluable form of a curve from the points of the interface type, which cannot evaluate itself. It allocates, so grid passes build it once and share it between cells.
fn evaluator(c: &ResponseCurve) -> LibCurve {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = LibCurve::new();
    lc.set_data(&pts);
    lc
}

/// Adds a desirability value to a cell: the value is cast to float and, if a curve exists, passed through it. The cell becomes `(int)(v * weight + cell)`, clamped to at least 1 and at most 255.
pub fn add_desirability(cell: &mut u8, raw_value: i16, desirability: &DesirabilityData) {
    let curve = desirability.curve.map(evaluator);
    add_desirability_prepared(cell, raw_value, desirability.weight, curve.as_ref());
}

/// [`add_desirability`] with the curve already built.
fn add_desirability_prepared(cell: &mut u8, raw_value: i16, weight: f32, curve: Option<&LibCurve>) {
    let mut v = i32::from(raw_value).to_f32_lossy();
    if let Some(c) = curve {
        v = c.get_output_value(v);
    }
    let delta = cvtt(v * weight + f32::from(*cell));
    let clamped = if delta > 0 { delta } else { 1 };
    *cell = if clamped >= 255 { 255 } else { clamped.trunc::<u8>() };
}

/// Walks grid A (mutable u8) and grid B (const i16) with a callback: reads the shift, counts and data of A, then of B, and calls the core [`process_two_grids_raw`].
pub fn process_two_grids_with_callback(
    a: &dyn SimGridInterface<u8>,
    b: &dyn SimGridInterface<i16>,
    cb: &mut dyn FnMut(&mut u8, i16),
) {
    let shift_a = a.get_tract_shift();
    let nx = a.get_tract_count_x();
    let nz = a.get_tract_count_z();
    let da = a.get_grid_data();
    let shift_b = b.get_tract_shift();
    let nxb = b.get_tract_count_x();
    let nzb = b.get_tract_count_z();
    let db = b.get_grid_data();
    process_two_grids_raw(shift_a, nx, nz, &da, shift_b, nxb, nzb, &db, cb);
}

/// One developer's pass over the work map: the curve is built once and the tracts are computed on the thread pool,
/// with the same result as [`process_two_grids_with_callback`] with [`add_desirability`].
fn add_desirability_pass(
    work: &dyn SimGridInterface<u8>,
    map: &dyn SimGridInterface<i16>,
    weight: f32,
    curve: Option<&LibCurve>,
) {
    let shift_a = work.get_tract_shift();
    let nx = work.get_tract_count_x();
    let nz = work.get_tract_count_z();
    let da = work.get_grid_data();
    let shift_b = map.get_tract_shift();
    let nxb = map.get_tract_count_x();
    let nzb = map.get_tract_count_z();
    let db = map.get_grid_data();
    let add = |c: &mut u8, v: i16| add_desirability_prepared(c, v, weight, curve);
    let done = process_two_grids_parallel(
        &GridView { shift: shift_a, count_x: nx, count_z: nz, rows: &da },
        &GridView { shift: shift_b, count_x: nxb, count_z: nzb, rows: &db },
        i32::from,
        IntCast::trunc::<i16>,
        add,
    );
    if !done {
        process_two_grids_raw(shift_a, nx, nz, &da, shift_b, nxb, nzb, &db, &mut |c, v| add(c, v));
    }
}

/// Core of `process_two_grids_with_callback`. With the same shift, it goes cell by cell over A's count.
/// When A is finer (shift A <= shift B), each tract of B calls the callback with its value on each tract of A in the block `[b << d, (b + 1) << d)`.
/// When A is coarser, the block of B's values is summed as int, shifted right by d twice, and truncated to short. There is no bounds check; an out-of-range index panics.
#[allow(clippy::too_many_arguments)]
pub fn process_two_grids_raw(
    shift_a: i32,
    nx: i32,
    nz: i32,
    a: &[Vec<Cell<u8>>],
    shift_b: i32,
    nxb: i32,
    nzb: i32,
    b: &[Vec<Cell<i16>>],
    cb: &mut dyn FnMut(&mut u8, i16),
) {
    let mut cb = |cell: &Cell<u8>, v: i16| {
        let mut t = cell.get();
        cb(&mut t, v);
        cell.set(t);
    };
    let shift_diff = shift_a.wrapping_sub(shift_b);
    if shift_diff == 0 {
        for x in 0..nx.max(0).wrap::<usize>() {
            for z in 0..nz.max(0).wrap::<usize>() {
                cb(&a[x][z], b[x][z].get());
            }
        }
        return;
    }
    if shift_a <= shift_b {
        if nxb <= 0 {
            return;
        }
        let d = u32::from(shift_b.wrapping_sub(shift_a).trunc::<u8>() & 31);
        for bx in 0..nxb {
            if nzb > 0 {
                let x0 = bx.wrapping_shl(d);
                let x1 = bx.wrapping_add(1).wrapping_shl(d);
                for bz in 0..nzb {
                    let z0 = bz.wrapping_shl(d);
                    let z1 = bz.wrapping_add(1).wrapping_shl(d);
                    if x0 < x1 {
                        let v = b[bx.wrap::<usize>()][bz.wrap::<usize>()].get();
                        let mut ax = x0;
                        loop {
                            if z0 < z1 {
                                for az in z0..z1 {
                                    cb(&a[ax.wrap::<usize>()][az.wrap::<usize>()], v);
                                }
                            }
                            ax = ax.wrapping_add(1);
                            if ax == x1 {
                                break;
                            }
                        }
                    }
                }
            }
        }
        return;
    }
    let d = u32::from(shift_diff.trunc::<u8>() & 31);
    let sh = (shift_diff & 31).cast_unsigned();
    for ax in 0..nx.max(0) {
        for az in 0..nz.max(0) {
            let mut sum = 0i32;
            for bx in ax.wrapping_shl(d)..ax.wrapping_add(1).wrapping_shl(d) {
                for bz in az.wrapping_shl(d)..az.wrapping_add(1).wrapping_shl(d) {
                    sum = sum.wrapping_add(i32::from(b[bx.wrap::<usize>()][bz.wrap::<usize>()].get()));
                }
            }
            let v = ((sum >> sh) >> sh).trunc::<i16>();
            cb(&a[ax.wrap::<usize>()][az.wrap::<usize>()], v);
        }
    }
}

/// Returns false for a negative size. Otherwise checks the inclusive vertex range `[x << s, (x << s) + size]` by `[z << s, (z << s) + size]` (x in the outer loop) and returns true at the first land vertex.
pub fn tract_has_land_with(
    shift: i32,
    size: i32,
    x: i32,
    z: i32,
    mut is_land_vertex: impl FnMut(u32, u32) -> bool,
) -> bool {
    let mut vx = x.wrapping_shl(shift.cast_unsigned());
    let base_z = z.wrapping_shl(shift.cast_unsigned());
    if size < 0 {
        return false;
    }
    let x_end = size.wrapping_add(vx);
    loop {
        let mut vz = base_z;
        loop {
            if is_land_vertex(vx.cast_unsigned(), vz.cast_unsigned()) {
                return true;
            }
            let more = vz < size.wrapping_add(base_z);
            vz = vz.wrapping_add(1);
            if !more {
                break;
            }
        }
        let more = vx < x_end;
        vx = vx.wrapping_add(1);
        if !more {
            return false;
        }
    }
}

/// Returns false if `size <= 0`. Otherwise scans the cells `[x << s, (x << s) + size)` by `[z << s, ...)` (x in the outer loop) and returns true at the first nonzero zone type.
pub fn tract_is_zoned_with(shift: i32, size: i32, x: i32, z: i32, mut zone_type: impl FnMut(i32, i32) -> i32) -> bool {
    let mut cur_x = x.wrapping_shl(shift.cast_unsigned());
    let base_z = z.wrapping_shl(shift.cast_unsigned());
    if size <= 0 {
        return false;
    }
    let x_end = size.wrapping_add(cur_x);
    loop {
        let mut cur_z = base_z;
        loop {
            if zone_type(cur_x, cur_z) != 0 {
                return true;
            }
            cur_z = cur_z.wrapping_add(1);
            if cur_z >= size.wrapping_add(base_z) {
                break;
            }
        }
        cur_x = cur_x.wrapping_add(1);
        if cur_x >= x_end {
            return false;
        }
    }
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Looks up the exemplar resource in the resource manager (IID 0xa52160f5), then gets the
/// exemplar's property holder.
fn exemplar_holder(key: &PersistResourceKey) -> Option<Rc<dyn PropertyHolderInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
    let exemplar = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>())?;
    Some(exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder"))
}

/// Reads a property by id; a missing property yields `None` so callers can fall back to defaults.
fn property_variant(h: &dyn PropertyHolderInterface, id: u32) -> Option<Rc<dyn VariantInterface>> {
    h.get_property(id).map(|p| p.get_property_value())
}

/// The altitude statistics that [`LandValueSimulator::lookup_altitude_effect`] reads, as plain values.
#[derive(Clone, Copy)]
struct AltitudeBands {
    min: f32,
    mid: f32,
    low_range: f32,
    high_range: f32,
    high_input: i32,
}

impl AltitudeBands {
    /// The curve input for an altitude; `None` below the minimum, where the effect is 0.
    fn curve_input(&self, altitude: f32) -> Option<f32> {
        if self.min > altitude {
            return None;
        }
        let mapped = if self.mid > altitude {
            (altitude - self.min) * 50.0f32 / self.low_range
        } else {
            let k = self.high_input.wrapping_sub(50).to_f32_lossy();
            (altitude - self.mid) * k / self.high_range + 50.0f32
        };
        Some(cvtt(mapped).to_f32_lossy())
    }
}

/// The curve's output at `input`, truncated to int and then to its low byte.
fn altitude_curve_value(curve: &LibCurve, input: f32) -> i32 {
    i32::from(cvtt(curve.get_output_value(input)).trunc::<u8>())
}

/// Replaces each state 1 land flag (0 or 1) by the tract's starting value.
fn base_values(cells: &mut [u8], base: u8) {
    map_cells(cells, |_, c| *c = if *c != 0 { base } else { 0 });
}

/// State 4 over the tracts of one time slice: `source[i]` plus the effect of `altitude[i]`, saturated at 255.
fn altitude_effect_values(bands: AltitudeBands, curve: &LibCurve, altitudes: &[f32], values: &mut [u8]) {
    map_cells(values, |i, value| {
        let effect = bands.curve_input(altitudes[i]).map_or(0, |input| altitude_curve_value(curve, input));
        let v = u32::from(*value) + u32::from(effect.trunc::<u8>());
        *value = if v >= 255 { 255 } else { v.trunc::<u8>() };
    });
}

type DeveloperWeights = BTreeMap<usize, (Option<Rc<dyn GrowthDeveloperInterface>>, f32)>;

/// Plain-data members of [`LandValueSimulator`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LandValueSimulatorState {
    /// Whether Init has completed.
    pub initialized: bool,
    /// True when the values need recalculating (occupants, 0x678e6e3a...).
    pub dirty: bool,
    /// The state of `DoIdle`, from 0 to 9.
    pub state: i32,
    /// Sum: altitudes in state 3, values in state 8.
    pub sum: i32,
    /// Count of tracts summed.
    pub count: i32,
    /// Whether unzoned terrain is included.
    pub include_unzoned: bool,
    /// Shift applied to the histogram (5).
    pub histogram_shift: i32,
    /// The minimum of the mode altitude and the average altitude.
    pub altitude_mid: f32,
    /// Range below the middle (at least 1).
    pub altitude_low_range: f32,
    /// Range above the middle (at least 1).
    pub altitude_high_range: f32,
    /// Maximum input of the curve above the middle (100..150).
    pub altitude_high_input: i32,
    /// Cursor into the developers' map (the node's key; None means the end).
    pub developer_cursor: Option<usize>,
    /// `average_land_value`.
    pub average_land_value: u8,
    /// The average altitude.
    pub average_altitude: f32,
    /// Tract size of the u8 grids.
    pub tract_size: u8,
    /// The terrain's base value. The byte after it, `base_value_unused_d2`, has no reader.
    pub base_value: u8,
    /// `base_value_unused_d2`.
    pub base_value_unused_d2: u8,
    /// The limits of the types used by `GetLandValueType`; these are the low and high ones.
    pub type_threshold_low: u8,
    /// `type_threshold_high`.
    pub type_threshold_high: u8,
    /// The strength and distance used by `AddDistanceEffect`.
    pub distance_strength: u8,
    /// `distance`.
    pub distance: u8,
    /// Minimum altitude with land.
    pub min_altitude: f32,
    /// Maximum altitude with land.
    pub max_altitude: f32,
    /// Mode of the altitudes.
    pub mode_altitude: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<LandValueSimulatorState>();
};

plain_state_accessors!(LandValueSimulator, st, {
    initialized / put_initialized: bool,
    dirty / put_dirty: bool,
    state / put_state: i32,
    sum / put_sum: i32,
    count / put_count: i32,
    include_unzoned / put_include_unzoned: bool,
    histogram_shift / put_histogram_shift: i32,
    altitude_mid / put_altitude_mid: f32,
    altitude_low_range / put_altitude_low_range: f32,
    altitude_high_range / put_altitude_high_range: f32,
    altitude_high_input / put_altitude_high_input: i32,
    developer_cursor / put_developer_cursor: Option<usize>,
    average_land_value / put_average_land_value: u8,
    average_altitude / put_average_altitude: f32,
    tract_size / put_tract_size: u8,
    base_value / put_base_value: u8,
    base_value_unused_d2 / put_base_value_unused_d2: u8,
    type_threshold_low / put_type_threshold_low: u8,
    type_threshold_high / put_type_threshold_high: u8,
    distance_strength / put_distance_strength: u8,
    distance / put_distance: u8,
    min_altitude / put_min_altitude: f32,
    max_altitude / put_max_altitude: f32,
    mode_altitude / put_mode_altitude: f32,
});

/// LandValueSimulator (sizeof 0x110).
pub struct LandValueSimulator {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// The plain-data members, kept in one `Send + Sync` state struct.
    pub st: RefCell<LandValueSimulatorState>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    pub intrinsic_land_value_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub total_land_value_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// The scratch map that `DoIdle` works in.
    pub work_map: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    pub slope_map: RefCell<Option<Rc<dyn SimGridInterface<f32>>>>,
    /// Iterator over the tracts of the intrinsic map.
    pub tract_iter: RefCell<Option<TractIterator>>,
    /// Iterator over the tracts of the slope map.
    pub slope_iter: RefCell<Option<TractIterator>>,
    /// Histogram of the altitudes, a list of integers.
    pub altitude_histogram: RefCell<Vec<i32>>,
    /// Response curve for the effect of altitude.
    pub altitude_curve: RefCell<Option<ResponseCurve>>,
    /// Response curve for desirability.
    pub desirability_curve: RefCell<Option<ResponseCurve>>,
    /// A map from each growth developer to its weight, keyed by address: address -> (developer,
    /// weight).
    pub developer_weights: RefCell<DeveloperWeights>,
}

impl LandValueSimulator {
    /// O construtor (inline no COMDirector): tudo zero.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            ms2: RefCell::new(None),
            city: RefCell::new(None),
            terrain: RefCell::new(None),
            zone_manager: RefCell::new(None),
            intrinsic_land_value_map: RefCell::new(None),
            total_land_value_map: RefCell::new(None),
            work_map: RefCell::new(None),
            slope_map: RefCell::new(None),
            tract_iter: RefCell::new(None),
            slope_iter: RefCell::new(None),
            altitude_histogram: RefCell::new(Vec::new()),
            altitude_curve: RefCell::new(None),
            desirability_curve: RefCell::new(None),
            developer_weights: RefCell::new(BTreeMap::new()),
            st: RefCell::new(LandValueSimulatorState {
                initialized: false,
                dirty: false,
                state: 0,
                sum: 0,
                count: 0,
                include_unzoned: false,
                histogram_shift: 0,
                altitude_mid: 0.0,
                altitude_low_range: 0.0,
                altitude_high_range: 0.0,
                altitude_high_input: 0,
                developer_cursor: None,
                average_land_value: 0,
                average_altitude: 0.0,
                tract_size: 0,
                base_value: 0,
                base_value_unused_d2: 0,
                type_threshold_low: 0,
                type_threshold_high: 0,
                distance_strength: 0,
                distance: 0,
                min_altitude: 0.0,
                max_altitude: 0.0,
                mode_altitude: 0.0,
            }),
        })
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn intrinsic(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.intrinsic_land_value_map.borrow().clone().expect("intrinsicLandValueMap null (the original does not test)")
    }

    fn total(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.total_land_value_map.borrow().clone().expect("totalLandValueMap null (the original does not test)")
    }

    fn work(&self) -> Rc<dyn SimGridInterface<u8>> {
        self.work_map.borrow().clone().expect("map +0x50 null (the original does not test)")
    }

    fn slope(&self) -> Rc<dyn SimGridInterface<f32>> {
        self.slope_map.borrow().clone().expect("slopeMap null (the original does not test)")
    }

    fn terrain_rc(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("spTerrain of the member is null (the original does not test it)")
    }

    fn reset_iter(cell: &RefCell<Option<TractIterator>>) {
        cell.borrow_mut().as_mut().expect("tract iterator null (the original does not test)").reset();
    }

    fn step_iter(cell: &RefCell<Option<TractIterator>>) -> Option<(i32, i32)> {
        cell.borrow_mut().as_mut().expect("tract iterator null (the original does not test)").step()
    }

    /// The grid of u8 created inline in Init: its counter starts at 1, then it is initialized
    /// (add-ref and Init),
    /// sets the tract size (`tract_size`) and sets the instance ID.
    fn new_grid_u8(&self, id: u32) -> Rc<dyn SimGridInterface<u8>> {
        let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the grid; the last release shuts it down.
        g.init();
        let g: Rc<dyn SimGridInterface<u8>> = g;
        g.set_tract_size(i32::from(self.tract_size()));
        g.set_instance_id(id);
        g
    }

    /// Reads the tunables from the exemplar; without it, nothing happens.
    /// Reads the tract size (u8), then pairs of u8 properties (0x47e2c300, 0x47e2c301, 0x47e2c310) via `RefUint8`.
    /// The first curve is erased if its property is missing; otherwise it is created if needed and loaded with `SetResponseCurveData`.
    /// For each type in property 0x47e2c330 (`RefUint32`) paired with the weight from 0x47e2c331 (`RefFloat32`), sets map[GetDeveloper(type)] = weight, re-reading `GetCount` on each pass.
    /// The second curve is handled like the first.
    pub fn read_simulator_tunable_values(&self) {
        let key = PersistResourceKey { type_id: EXEMPLAR_TYPE, group_id: TUNING_GROUP, instance_id: TUNING_INSTANCE };
        let Some(holder) = exemplar_holder(&key) else { return };
        let h = &*holder;
        let mut ts = self.tract_size();
        if let Some(p) = h.get_property(PROP_TRACT_SIZE) {
            p.get_property_value().get_val_uint8(&mut ts);
        }
        self.put_tract_size(ts);
        type PutU8 = fn(&LandValueSimulator, u8);
        let pairs: [(u32, PutU8, PutU8); 3] = [
            (PROP_BASE_VALUE, Self::put_base_value, Self::put_base_value_unused_d2),
            (PROP_TYPE_THRESHOLDS, Self::put_type_threshold_low, Self::put_type_threshold_high),
            (PROP_DISTANCE_EFFECT, Self::put_distance_strength, Self::put_distance),
        ];
        for (id, put0, put1) in pairs {
            let p = property_variant(h, id).map(|v| v.uint8_values()).unwrap_or_default();
            // The count is not checked: a short array reads as 0.
            put0(self, p.first().copied().unwrap_or_default());
            put1(self, p.get(1).copied().unwrap_or_default());
        }
        Self::read_curve(h, PROP_ALTITUDE_CURVE, &self.altitude_curve);
        let types = property_variant(h, PROP_DEVELOPER_TYPES);
        let tp = types.as_ref().map(|v| v.uint32_values()).unwrap_or_default();
        let wp = property_variant(h, PROP_DEVELOPER_WEIGHTS).map(|v| v.float32_values()).unwrap_or_default();
        let type_count = types.as_ref().map_or(0, |v| v.get_count() as usize);
        if type_count != 0 {
            let bds = ctx().building_development_sim();
            let mut i = 0usize;
            loop {
                // The weights list is not checked against the count: a short list reads as 0.
                let t = tp.get(i).copied().unwrap_or_default();
                let w = wp.get(i).copied().unwrap_or_default();
                let dev = bds.get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(t));
                // A type without a developer is skipped instead of being stored under a null key.
                if let Some(d) = dev {
                    let k = Rc::as_ptr(&d).cast::<()>() as usize;
                    self.developer_weights.borrow_mut().insert(k, (Some(d), w));
                }
                i += 1;
                if type_count <= i {
                    break;
                }
            }
        }
        Self::read_curve(h, PROP_DESIRABILITY_CURVE, &self.desirability_curve);
    }

    fn read_curve(h: &dyn PropertyHolderInterface, id: u32, cell: &RefCell<Option<ResponseCurve>>) {
        match h.get_property(id) {
            None => *cell.borrow_mut() = None,
            Some(p) => {
                let mut c = cell.borrow_mut();
                c.get_or_insert_with(ResponseCurve::new).set_response_curve_data_from_property(Some(&*p));
            }
        }
    }

    /// Reports whether the tract at (x, z) has any zoned cell.
    pub fn tract_is_zoned(&self, x: i32, z: i32) -> bool {
        let g = self.intrinsic();
        let shift = g.get_tract_shift();
        let size = g.get_tract_size();
        let zm = self
            .zone_manager
            .borrow()
            .clone()
            .expect("spZoneManager of the member is null (the original does not test it)");
        tract_is_zoned_with(shift, size, x, z, |a, b| zm.get_zone_type(a, b))
    }

    /// Reports whether the tract at (x, z) contains land.
    pub fn tract_has_land(&self, x: i32, z: i32) -> bool {
        let g = self.intrinsic();
        let shift = g.get_tract_shift();
        let size = g.get_tract_size();
        let t = self.terrain_rc();
        tract_has_land_with(shift, size, x, z, |a, b| t.is_land_vertex(a, b))
    }

    /// Sets up the altitude effect curve from the current altitude statistics.
    pub fn setup_altitude_effect(&self) {
        let t = self.terrain_rc();
        self.setup_altitude_effect_with(|| t.max_allowed_height());
    }

    /// Sets up the altitude effect using the max allowed height supplied by the terrain. The middle is min(mode, average); the bands below and above it are at least 1.0 wide.
    /// The max entry is 100. If the upper band is above 100, the entry is `(int)((upper - 100) / (max - 100) * 100 + 100)`, up to 150.
    pub fn setup_altitude_effect_with(&self, max_allowed_height: impl FnOnce() -> f32) {
        let max_alt = self.max_altitude();
        let mode_alt = self.mode_altitude();
        let avg = self.average_altitude();
        let mid = if mode_alt < avg { mode_alt } else { avg };
        self.put_altitude_mid(mid);
        let upper_gap = max_alt - mid;
        let lower_gap = mid - self.min_altitude();
        let low_width = if 1.0f32 > lower_gap { 1.0f32 } else { lower_gap };
        self.put_altitude_low_range(low_width);
        let high_width = if 1.0f32 > upper_gap { 1.0f32 } else { upper_gap };
        self.put_altitude_high_range(high_width);
        self.put_altitude_high_input(100);
        if high_width > 100.0f32 {
            let excess = high_width + -100.0f32;
            let max_height = max_allowed_height();
            let input = cvtt(excess / (max_height + -100.0f32) * 100.0f32 + self.altitude_high_input().to_f32_lossy());
            self.put_altitude_high_input(if input < 151 { input } else { 150 });
        }
    }

    /// Returns the altitude effect for an altitude: 0 below the minimum; below the middle, `(a - min) * 50 / lower width`; otherwise `(a - middle) * (input - 50) / upper width + 50`.
    /// The result is passed through the first curve at `(float)(int)` of that value, then truncated to int and its low byte.
    pub fn lookup_altitude_effect(&self, altitude: f32) -> i32 {
        let bands = self.altitude_bands();
        let Some(mapped) = bands.curve_input(altitude) else { return 0 };
        let curve = self.altitude_curve.borrow();
        let c = curve.as_ref().expect("altitude curve missing");
        altitude_curve_value(&evaluator(c), mapped)
    }

    fn altitude_bands(&self) -> AltitudeBands {
        AltitudeBands {
            min: self.min_altitude(),
            mid: self.altitude_mid(),
            low_range: self.altitude_low_range(),
            high_range: self.altitude_high_range(),
            high_input: self.altitude_high_input(),
        }
    }

    /// Posts a cycle-end message of type 0x87cc75b3 through the message sender.
    pub fn do_end_of_simulation_cycle(&self) {
        let ms2 = self.ms2.borrow().clone();
        if let Some(ms2) = ms2 {
            ms2.post(&msg::LandValueDone {}, false);
        }
    }

    /// O fim do estado 3 a partir de L1000c6ac6: a moda (primeiro máximo do histograma, centro do
    /// bin) presa entre a mínima e a máxima, `SetupAltitudeEffect` e o iterador do slope reiniciado.
    fn finish_average_altitude(&self) {
        let (mut best_i, mut best) = (0i32, 0i32);
        {
            let hist = self.altitude_histogram.borrow();
            let n = hist.len().trunc::<i32>();
            for i in 0..n.max(0) {
                let v = hist[i.wrap::<usize>()];
                if v > best {
                    best_i = i;
                }
                if v >= best {
                    best = v;
                }
            }
        }
        let s = self.histogram_shift();
        let mode = best_i
            .wrapping_shl(s.cast_unsigned())
            .wrapping_add(1i32.wrapping_shl(s.wrapping_sub(1).cast_unsigned()))
            .to_f32_lossy();
        self.put_mode_altitude(mode);
        let mut cur = mode;
        let min = self.min_altitude();
        if min > cur {
            self.put_mode_altitude(min);
            cur = min;
        }
        let max = self.max_altitude();
        if cur > max {
            self.put_mode_altitude(max);
        }
        self.setup_altitude_effect();
        Self::reset_iter(&self.slope_iter);
    }

    /// Runs the land value state machine, with each call limited to `ms` milliseconds.
    /// State 0 restarts the iterator. State 1 sets the working map to the base value where there is land.
    /// State 2 adds the distance effect, sets the minimum and maximum allowed, and zeroes the sums and histogram.
    /// State 3 computes the altitudes (min and max over tracts with land, sum and histogram over tracts with land and zone, or only land on the second pass), then the average, the mode, and the altitude effect setup.
    /// State 5 computes the slope of each tract (area slope of the lot developer). State 4 sets intrinsic = working map + altitude effect. State 6 sets the working map = intrinsic.
    /// State 7 processes one developer per call with `ProcessTwoGridsWithCallback` and `AddDesirability`, then sets total = working map.
    /// State 8 averages the total, records history, and ends the cycle. State 9 is done.
    pub fn do_idle(&self, ms: u32) {
        idle_rz_timer_start();
        match self.state() {
            0 => {
                Self::reset_iter(&self.tract_iter);
                self.put_state(1);
            }
            1 => {
                let mut t = DynamicLimitTimer::start(ms, &TIMER_HISTORY_INIT_INTRINSIC);
                let work = self.work();
                let data = work.get_grid_data();
                // The timed loop picks the slice's tracts and reads the terrain; the values follow in one batch.
                let mut tracts = Vec::new();
                let mut values = Vec::new();
                loop {
                    if t.out_of_time() {
                        break;
                    }
                    let Some((x, z)) = Self::step_iter(&self.tract_iter) else {
                        self.put_state(2);
                        break;
                    };
                    tracts.push((x.wrap::<usize>(), z.wrap::<usize>()));
                    values.push(u8::from(self.tract_has_land(x, z)));
                }
                base_values(&mut values, self.base_value());
                for (&(x, z), v) in tracts.iter().zip(values) {
                    data[x][z].set(v);
                }
                dynamic_limit_timer_drop(&mut t);
            }
            2 => {
                let work = self.work();
                let data = work.get_grid_data();
                let g = self.intrinsic();
                let nx = g.get_tract_count_x();
                let nz = g.get_tract_count_z();
                // The grid is also the source.
                ::av_lib::map_utilities::MapUtilities::add_distance_effect(
                    &data,
                    nx,
                    nz,
                    &data,
                    0,
                    f32::from(self.distance()),
                    f32::from(self.distance_strength()),
                    0.0,
                );
                let t = self.terrain_rc();
                self.put_min_altitude(t.max_allowed_height());
                self.put_max_altitude(t.min_allowed_height());
                Self::reset_iter(&self.tract_iter);
                self.put_include_unzoned(false);
                self.put_sum(0);
                self.put_count(0);
                self.altitude_histogram.borrow_mut().iter_mut().for_each(|v| *v = 0);
                self.put_state(3);
            }
            3 => {
                let mut t = DynamicLimitTimer::start(ms, &TIMER_HISTORY_AVERAGE_ALTITUDE);
                loop {
                    if t.out_of_time() {
                        break;
                    }
                    let Some((x, z)) = Self::step_iter(&self.tract_iter) else {
                        // L1000c6a7b
                        self.put_average_altitude(0.0);
                        let n = self.count();
                        if n > 0 {
                            self.put_average_altitude(self.sum().to_f32_lossy() / n.to_f32_lossy());
                            self.finish_average_altitude();
                            self.put_state(5);
                        } else if !self.include_unzoned() {
                            Self::reset_iter(&self.tract_iter);
                            self.put_sum(0);
                            self.put_count(0);
                            self.put_include_unzoned(true);
                            self.altitude_histogram.borrow_mut().iter_mut().for_each(|v| *v = 0);
                            self.put_state(3);
                        } else {
                            self.finish_average_altitude();
                            self.put_state(5);
                        }
                        break;
                    };
                    let has_land = self.tract_has_land(x, z);
                    let (mut px, mut pz) = (0.0f32, 0.0f32);
                    self.intrinsic().tract_center_to_position(x, z, &mut px, &mut pz);
                    let alt = self.terrain_rc().get_altitude(px, pz);
                    if has_land {
                        if self.min_altitude() > alt {
                            self.put_min_altitude(alt);
                        }
                        if alt > self.max_altitude() {
                            self.put_max_altitude(alt);
                        }
                    }
                    let counted = if self.include_unzoned() { has_land } else { has_land & self.tract_is_zoned(x, z) };
                    if counted {
                        // L1000c62d5
                        self.put_sum(cvtt(self.sum().to_f32_lossy() + alt));
                        self.put_count(self.count().wrapping_add(1));
                        let mut bin = cvtt(alt) >> (self.histogram_shift().cast_unsigned() & 31);
                        if bin < 0 {
                            bin = 0;
                        }
                        let mut hist = self.altitude_histogram.borrow_mut();
                        let n = hist.len();
                        if n == 0 {
                            continue;
                        }
                        if bin.wrap::<u64>() >= n as u64 {
                            bin = (n.trunc::<i32>()).wrapping_sub(1);
                        }
                        let i = usize::try_from(bin).unwrap_or(0);
                        hist[i] = hist[i].wrapping_add(1);
                    }
                }
                dynamic_limit_timer_drop(&mut t);
            }
            4 => {
                let mut t = DynamicLimitTimer::start(ms, &TIMER_HISTORY_ALTITUDE_EFFECT);
                let src_grid = self.work();
                let src = src_grid.get_grid_data();
                let dst_grid = self.intrinsic();
                let dst = dst_grid.get_grid_data();
                // The timed loop picks the slice's tracts and copies their inputs; the effects follow in one batch.
                let mut tracts = Vec::new();
                let mut altitudes = Vec::new();
                let mut values = Vec::new();
                loop {
                    if t.out_of_time() {
                        break;
                    }
                    let step =
                        if self.altitude_curve.borrow().is_none() { None } else { Self::step_iter(&self.tract_iter) };
                    let Some((x, z)) = step else {
                        Self::reset_iter(&self.tract_iter);
                        self.put_state(6);
                        break;
                    };
                    let (mut px, mut pz) = (0.0f32, 0.0f32);
                    self.intrinsic().tract_center_to_position(x, z, &mut px, &mut pz);
                    altitudes.push(self.terrain_rc().get_altitude(px, pz));
                    let (x, z) = (x.wrap::<usize>(), z.wrap::<usize>());
                    values.push(src[x][z].get());
                    tracts.push((x, z));
                }
                if let Some(curve) = self.altitude_curve.borrow().as_ref() {
                    altitude_effect_values(self.altitude_bands(), &evaluator(curve), &altitudes, &mut values);
                    for (&(x, z), v) in tracts.iter().zip(values) {
                        dst[x][z].set(v);
                    }
                }
                dynamic_limit_timer_drop(&mut t);
            }
            5 => {
                let mut t = DynamicLimitTimer::start(ms, &TIMER_HISTORY_SLOPE);
                let slope = self.slope();
                let data = slope.get_grid_data();
                let shift = slope.get_tract_shift().cast_unsigned();
                let lot_dev = ctx().building_development_sim().get_lot_developer();
                loop {
                    if t.out_of_time() {
                        break;
                    }
                    let Some((x, z)) = Self::step_iter(&self.slope_iter) else {
                        // L1000c69c5
                        Self::reset_iter(&self.tract_iter);
                        self.put_state(4);
                        break;
                    };
                    let r = GridRect {
                        x1: x.wrapping_shl(shift),
                        y1: z.wrapping_shl(shift),
                        x2: x.wrapping_add(1).wrapping_shl(shift).wrapping_sub(1),
                        y2: z.wrapping_add(1).wrapping_shl(shift).wrapping_sub(1),
                    };
                    let v = lot_dev
                        .as_ref()
                        .expect("GetLotDeveloper null (the original does not test)")
                        .get_area_slope(&r, true);
                    data[x.wrap::<usize>()][z.wrap::<usize>()].set(v);
                }
                dynamic_limit_timer_drop(&mut t);
            }
            6 => {
                let src_grid = self.intrinsic();
                let dst_grid = self.work();
                if !Rc::ptr_eq(&dst_grid, &src_grid) {
                    dst_grid.assign_grid_data(&*src_grid);
                }
                self.put_developer_cursor(self.developer_weights.borrow().keys().next().copied());
                self.put_state(7);
            }
            7 => {
                if let Some(k) = self.developer_cursor() {
                    let entry = self.developer_weights.borrow().get(&k).cloned();
                    // A developer that is missing or has no desirability map contributes nothing.
                    if let Some((Some(dev), weight)) = entry
                        && let Some(grid) = dev.get_desirability_map()
                    {
                        let curve = self.desirability_curve.borrow();
                        let prepared = curve.as_ref().map(evaluator);
                        add_desirability_pass(&*self.work(), &*grid, weight, prepared.as_ref());
                    }
                    let next = self
                        .developer_weights
                        .borrow()
                        .range((Bound::Excluded(k), Bound::Unbounded))
                        .next()
                        .map(|(k, _)| *k);
                    self.put_developer_cursor(next);
                    return;
                }
                let src_grid = self.work();
                let dst_grid = self.total();
                if !Rc::ptr_eq(&dst_grid, &src_grid) {
                    dst_grid.assign_grid_data(&*src_grid);
                }
                Self::reset_iter(&self.tract_iter);
                self.put_sum(0);
                self.put_count(0);
                self.put_state(8);
            }
            8 => {
                let mut t = DynamicLimitTimer::start(ms, &TIMER_HISTORY_AVERAGE);
                let total = self.total();
                let data = total.get_grid_data();
                loop {
                    if t.out_of_time() {
                        break;
                    }
                    let Some((x, z)) = Self::step_iter(&self.tract_iter) else {
                        // L1000c69f5
                        let n = self.count();
                        let avg = if n > 0 { self.sum().wrapping_div(n).trunc::<u8>() } else { 0 };
                        self.put_average_land_value(avg);
                        ctx().history_warehouse().record_history_data(HISTORY_AVERAGE_LAND_VALUE, i32::from(avg));
                        self.put_state(9);
                        self.do_end_of_simulation_cycle();
                        break;
                    };
                    if !self.include_unzoned() && !self.tract_is_zoned(x, z) {
                        continue;
                    }
                    if !self.tract_has_land(x, z) {
                        continue;
                    }
                    let v = data[x.wrap::<usize>()][z.wrap::<usize>()].get();
                    self.put_sum(self.sum().wrapping_add(i32::from(v)));
                    self.put_count(self.count().wrapping_add(1));
                }
                dynamic_limit_timer_drop(&mut t);
            }
            _ => {}
        }
    }

    /// Handles a message by its type and its data3 value. Occupant inserted/removed and types 0x07699455, 0x278e6003 and 0x678e6e3a mark the state dirty.
    /// 0x66956816 clears dirty when in state 9 and resets to state 0. 0x6695681a runs `do_idle` with the data3 value; 0x66956814 runs it with 5 ms.
    /// Always returns true; the first comparison is signed.
    fn do_message_typed(&self, t: u32, get_data3: &dyn Fn() -> u64) -> bool {
        let ti = t.cast_signed();
        if ti < MSG_SIM_0X66956814.cast_signed() {
            if ti < MSG_0X07699455.cast_signed() {
                if t != MSG_OCCUPANT_INSERTED && t != MSG_OCCUPANT_REMOVED {
                    return true;
                }
            } else if t != MSG_0X07699455 && t != MSG_0X278E6003 {
                return true;
            }
            self.put_dirty(true);
            return true;
        }
        let ms = match t {
            MSG_SIM_0X66956816 => {
                if !self.dirty() || self.state() != 9 {
                    return true;
                }
                self.put_dirty(false);
                self.put_state(0);
                return true;
            }
            MSG_SIM_0X6695681A => get_data3().trunc::<u32>(),
            MSG_0X678E6E3A => {
                self.put_dirty(true);
                return true;
            }
            MSG_SIM_0X66956814 => 5,
            _ => return true,
        };
        self.do_idle(ms);
        true
    }

    /// Writes version 1 (u16), the three grids, the dirty flag (`dirty || state != 9`), the average land value and the average altitude. Returns whether the stream has no error.
    fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        for g in [self.intrinsic_land_value_map.borrow().clone(), self.total_land_value_map.borrow().clone()] {
            ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        }
        let g = self.slope_map.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        let dirty_flag = if self.dirty() { 1 } else { u8::from(self.state() != 9) };
        s.set_uint8(dirty_flag);
        s.set_uint8(self.average_land_value());
        s.set_float32(self.average_altitude());
        !s.get_error()
    }

    /// Reads the stream; returns false for any version other than 1.
    /// Reads the three grids with the sim-grid IID (the slope map too), the dirty flag, the average land value and the average altitude. Returns whether the stream has no error.
    fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(version) });
        }
        // Read everything into locals first so a rejected load leaves the live grids untouched.
        // A null grid is a legitimate record entry; only a decode error fails the load.
        let Ok(intrinsic) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<u8>>(s, false) else {
            return Err(LoadError::StreamError);
        };
        let Ok(total) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<u8>>(s, false) else {
            return Err(LoadError::StreamError);
        };
        let Ok(slope) = ::av_lib::load_save::read_serializable::<dyn SimGridInterface<f32>>(s, false) else {
            return Err(LoadError::StreamError);
        };
        // The work map defines the extent every grid must share; without one the first present grid does.
        let dims = |g: &dyn SimGridInterface<u8>| (g.get_tract_count_x(), g.get_tract_count_z(), g.get_tract_shift());
        let reference =
            self.work_map.borrow().as_ref().map(|w| dims(&**w)).or_else(|| intrinsic.as_ref().map(|g| dims(&**g)));
        for g in [&intrinsic, &total].into_iter().flatten() {
            if reference.is_some_and(|r| dims(&**g) != r) {
                return Err(LoadError::InvalidData("land value grid extent"));
            }
        }
        *self.intrinsic_land_value_map.borrow_mut() = intrinsic;
        *self.total_land_value_map.borrow_mut() = total;
        *self.slope_map.borrow_mut() = slope;
        let mut b = 0u8;
        s.get_uint8(&mut b);
        self.put_dirty(b != 0);
        let mut a = self.average_land_value();
        s.get_uint8(&mut a);
        self.put_average_land_value(a);
        let mut f = self.average_altitude();
        s.get_float32(&mut f);
        self.put_average_altitude(f);
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Drop for LandValueSimulator {
    /// Destroys the map's tree and frees the histogram, as the fields are dropped.
    fn drop(&mut self) {}
}

impl Object for LandValueSimulator {
    // Interface queries are matched in a fixed comparison order.
    // AddRef increments the reference count.
    // Release decrements the count while it is at least 2. Otherwise it shuts down and drops the object (the Rc's drop) and returns 0.
    framework::interfaces! { LandValueSimulator [ref_count => LandValueSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn LandValueSimulatorInterface,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl MessageTarget2Interface for LandValueSimulator {
    fn do_message(&self, msg: &MessageRef) -> bool {
        let m: &dyn Msg2 = &**msg;
        self.do_message_typed(m.get_type(), &|| m.get_data(3))
    }
}

impl Serializable for LandValueSimulator {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }
    framework::gzclsid! {
        /// Returns the class identifier, 0xe990c18e.
        return LAND_VALUE_SIMULATOR_CLSID
    }
}

impl LandValueSimulatorInterface for LandValueSimulator {
    /// Runs once, guarded by a static-initialized flag.
    /// Looks up the city, zone manager and terrain services if they are not already set.
    /// Sets the tunables.
    /// Allocates the u8 grids, sized by the tract size, and the float grid if they are not present.
    /// Resets the state to 0.
    /// Creates the iterators if missing, using the rectangle of the counts of the intrinsic and slope maps.
    /// Sets the shift to 5 and creates the histogram with `MaxAllowedHeight` >> 5 bins.
    /// Sets the history data queue length to 1 for its key.
    /// Adds the agent in phases 0, 10, 4 and 6.
    /// Creates the message service with its five notifications if none exists.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        STATIC_INITIALIZED.with(|c| c.set(true));
        if self.city.borrow().is_none() {
            let c = ctx().try_city();
            *self.city.borrow_mut() = c;
        }
        if self.zone_manager.borrow().is_none() {
            let z = ctx().try_zone_manager();
            *self.zone_manager.borrow_mut() = z;
        }
        if self.terrain.borrow().is_none() {
            let t = ctx().try_terrain();
            *self.terrain.borrow_mut() = t;
        }
        self.read_simulator_tunable_values();
        for (cell, id) in [
            (&self.intrinsic_land_value_map, INTRINSIC_LAND_VALUE_MAP_ID),
            (&self.total_land_value_map, TOTAL_LAND_VALUE_MAP_ID),
            (&self.work_map, WORK_LAND_VALUE_MAP_ID),
        ] {
            if cell.borrow().is_none() {
                let g = self.new_grid_u8(id);
                *cell.borrow_mut() = Some(g);
            }
        }
        if self.slope_map.borrow().is_none() {
            let g = ::av_lib::sim_grid::SimGrid::<f32>::new();
            framework::refcount::add_ref(&*g); // Takes an extra reference count for the object.
            g.init();
            let g: Rc<dyn SimGridInterface<f32>> = g;
            g.set_tract_size(SLOPE_MAP_TRACT_SIZE);
            g.set_instance_id(SLOPE_MAP_ID);
            *self.slope_map.borrow_mut() = Some(g);
        }
        self.put_state(0);
        {
            let g = self.intrinsic();
            let mut it = self.tract_iter.borrow_mut();
            let it = it.get_or_insert_with(TractIterator::new);
            let nx = g.get_tract_count_x();
            let nz = g.get_tract_count_z();
            it.set_extent(nx, nz);
        }
        {
            let g = self.slope();
            let mut it = self.slope_iter.borrow_mut();
            let it = it.get_or_insert_with(TractIterator::new);
            let nx = g.get_tract_count_x();
            let nz = g.get_tract_count_z();
            it.set_extent(nx, nz);
        }
        self.put_histogram_shift(5);
        let max_h = self.terrain_rc().max_allowed_height();
        let bins = cvtt(max_h) >> (self.histogram_shift().cast_unsigned() & 31);
        let bins = usize::try_from(bins).unwrap_or(1).max(1);
        self.altitude_histogram.borrow_mut().resize(bins, 0);
        ctx().history_warehouse().set_history_data_queue_length(HISTORY_AVERAGE_LAND_VALUE, 1);
        if let Some(sim) = ctx().try_simulator() {
            let name = EngineString::from_str("cSC4LandValueSimulator");
            let t = self.as_target();
            for phase in [0, 10, 4, 6] {
                sim.add_agent(t.as_ref(), phase, &name, 2);
            }
        }
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2();
            *self.ms2.borrow_mut() = ms2.clone();
            if let (Some(ms2), Some(t)) = (ms2, self.as_target()) {
                SUBSCRIPTIONS.add(&*ms2, &t);
            }
        }
        self.put_initialized(true);
        true
    }

    /// Runs once.
    /// Removes the simulator agent from the city's simulator.
    /// Removes the five notifications and releases the message service.
    /// Releases the terrain, zone manager and city.
    /// Shuts down and releases the four grids.
    /// Deletes the iterators and the two curves; the map itself is kept.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.put_initialized(false);
        if let Some(sim) = ctx().try_city().and_then(|c| c.get_simulator()) {
            sim.remove_agent_by_target(self.as_target().as_ref());
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let (Some(ms2), Some(t)) = (ms2, self.as_target()) {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        drop(self.terrain.borrow_mut().take());
        drop(self.zone_manager.borrow_mut().take());
        drop(self.city.borrow_mut().take());
        for cell in [&self.intrinsic_land_value_map, &self.total_land_value_map, &self.work_map] {
            let g = cell.borrow_mut().take();
            if let Some(g) = g {
                g.shutdown();
            }
        }
        let g = self.slope_map.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        *self.tract_iter.borrow_mut() = None;
        *self.slope_iter.borrow_mut() = None;
        *self.altitude_curve.borrow_mut() = None;
        *self.desirability_curve.borrow_mut() = None;
        true
    }

    /// Reads the cell value from the total land value map and classifies it: below `0xd3` gives 1, below `0xd4` gives 2, otherwise 3.
    fn get_land_value_type(&self, x: i32, z: i32) -> i32 {
        let v = self.get_land_value(x, z);
        if v < self.type_threshold_low() {
            return 1;
        }
        if v < self.type_threshold_high() { 2 } else { 3 }
    }
    /// Reads the cell value from the total land value map.
    fn get_land_value(&self, x: i32, z: i32) -> u8 {
        // Without a total map (not initialised or loaded yet) every cell reads 0.
        self.total_land_value_map.borrow().as_ref().map_or(0, |g| g.get_cell_value(x, z))
    }
    /// Returns the intrinsic land value map.
    fn get_intrinsic_land_value_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.intrinsic_land_value_map.borrow().clone()
    }
    /// Returns the total land value map.
    fn get_total_land_value_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.total_land_value_map.borrow().clone()
    }
    /// Returns the slope map.
    fn get_slope_map(&self) -> Option<Rc<dyn SimGridInterface<f32>>> {
        self.slope_map.borrow().clone()
    }
    /// Returns the stored average land value as a byte.
    fn get_average_land_value(&self) -> i32 {
        i32::from(self.average_land_value())
    }
    /// Returns the stored mode altitude.
    fn get_mode_altitude(&self) -> f32 {
        self.mode_altitude()
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        self.write_impl(ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }
    fn get_gzclsid(&self) -> i32 {
        LAND_VALUE_SIMULATOR_CLSID.cast_signed()
    }
    fn do_message(&self, incoming_message: Option<&Rc<dyn Message2>>) -> bool {
        let m = incoming_message.expect("DoMessage without a message (the original does not test it)");
        self.do_message_typed(m.get_type(), &|| m.get_data3())
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_logic;
#[cfg(test)]
mod tests_parallel {
    use super::*;
    use crate::aura_simulator::tests_support::{curve, grid};

    fn on_pool<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("thread pool").install(f)
    }

    /// Seeded xorshift stream, so that every run builds the same grids.
    fn stream(seed: u32) -> impl FnMut() -> u32 {
        let mut s = seed;
        move || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        }
    }

    fn byte(r: &mut impl FnMut() -> u32) -> u8 {
        [0, 1, 254, 255, r().to_le_bytes()[0]][(r() % 5) as usize]
    }

    fn short(r: &mut impl FnMut() -> u32) -> i16 {
        let [a, b, ..] = r().to_le_bytes();
        [i16::MIN, i16::MAX, 0, -1, 255, i16::from_le_bytes([a, b]), i16::from(a)][(r() % 7) as usize]
    }

    /// One developer pass over grids of the given tract sizes, sequentially (curve built per tract) or on the pool.
    fn desirability(cells: i32, work_size: i32, map_size: i32, with_curve: bool, parallel: bool) -> Vec<u8> {
        let work = grid::<u8>(work_size, cells, 0);
        let map = grid::<i16>(map_size, cells, 0);
        let mut r = stream(0x5eed_0001);
        work.get_grid_data().iter().flatten().for_each(|c| c.set(byte(&mut r)));
        map.get_grid_data().iter().flatten().for_each(|c| c.set(short(&mut r)));
        let points = curve(&[(-30000.0, -90.5), (0.0, 3.25), (200.0, 77.7), (30000.0, 400.0)]);
        let used = with_curve.then_some(&points);
        let weight = 0.37;
        if parallel {
            add_desirability_pass(&*work, &*map, weight, used.map(evaluator).as_ref());
        } else {
            let data = DesirabilityData { weight, curve: used };
            process_two_grids_with_callback(&*work, &*map, &mut |c, v| add_desirability(c, v, &data));
        }
        work.get_grid_data().iter().flatten().map(Cell::get).collect()
    }

    fn check_desirability(work_size: i32, map_size: i32) {
        for side in [256, 512] {
            let cells = side * work_size;
            for with_curve in [false, true] {
                let expected = desirability(cells, work_size, map_size, with_curve, false);
                assert_eq!(expected.len(), (side * side).wrap::<usize>());
                for threads in [1, 8] {
                    let got = on_pool(threads, || desirability(cells, work_size, map_size, with_curve, true));
                    assert_eq!(got, expected, "side {side}, {threads} threads, curve {with_curve}");
                }
            }
        }
    }

    #[test]
    fn same_shift_pass_is_identical_for_any_thread_count() {
        check_desirability(1, 1);
    }

    #[test]
    fn coarser_map_pass_is_identical_for_any_thread_count() {
        check_desirability(1, 4);
    }

    #[test]
    fn finer_map_pass_is_identical_for_any_thread_count() {
        check_desirability(4, 1);
    }

    #[test]
    fn base_values_are_identical_for_any_thread_count() {
        for side in [256usize, 512] {
            let mut r = stream(0x5eed_0002);
            let land: Vec<u8> = (0..side * side).map(|_| u8::from(r() % 3 != 0)).collect();
            for base in [0, 1, 255] {
                let expected: Vec<u8> = land.iter().map(|&l| if l == 1 { base } else { 0 }).collect();
                for threads in [1, 8] {
                    let mut got = land.clone();
                    on_pool(threads, || base_values(&mut got, base));
                    assert_eq!(got, expected);
                }
            }
        }
    }

    #[test]
    fn altitude_effect_is_identical_for_any_thread_count() {
        let sim = LandValueSimulator::new();
        sim.put_min_altitude(100.0);
        sim.put_altitude_mid(270.5);
        sim.put_altitude_low_range(170.5);
        sim.put_altitude_high_range(613.0);
        sim.put_altitude_high_input(137);
        let points = curve(&[(0.0, 0.0), (50.0, 90.9), (100.0, 300.0), (150.0, -7.0)]);
        *sim.altitude_curve.borrow_mut() = Some(points.clone());
        for side in [256usize, 512] {
            let mut r = stream(0x5eed_0003);
            let edges = [f32::MIN, -1.0, 0.0, 99.999, 100.0, 270.5, 883.5, f32::MAX];
            let altitudes: Vec<f32> = (0..side * side)
                .map(|i| edges.get(i % 16).copied().unwrap_or_else(|| (r() % 100_000).to_f32_lossy() / 97.0))
                .collect();
            let source: Vec<u8> = (0..side * side).map(|_| byte(&mut r)).collect();
            let expected: Vec<u8> = source
                .iter()
                .zip(&altitudes)
                .map(|(&s, &a)| s.saturating_add(sim.lookup_altitude_effect(a).trunc::<u8>()))
                .collect();
            for threads in [1, 8] {
                let (bands, lc) = (sim.altitude_bands(), evaluator(&points));
                let mut got = source.clone();
                on_pool(threads, || altitude_effect_values(bands, &lc, &altitudes, &mut got));
                assert_eq!(got, expected, "side {side}, {threads} threads");
            }
        }
    }
}
#[cfg(test)]
mod tests_state;
