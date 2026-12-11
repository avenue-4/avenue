//! `SpiralIterator` lives in av_lib and is re-exported here; every domain crate uses it.

pub use ::av_lib::spiral_iterator::SpiralIterator;
use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;

// Watercraft (sheet R-O0-05a; R-O0-05b..e add the rest of the class). The struct embeds the
// automaton base (`base`) and keeps the members past it at their own positions. Methods that make
// virtual calls on this take `this: &dyn WatercraftClass`, like the traffic automaton in
// traffic_automata.rs.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;
use framework::random::RandomSuper;
use framework::string::EngineString;

use crate::automata::{Automaton, AutomatonClass};
use crate::compressed_route_reader::{CompressedRouteReader, UncompressedData};
use crate::thread_state::THREAD_STATE;

/// The class ID of the watercraft. `GetCLSID` returns it, and the interface lookup also answers with this ID.
pub const CLSID_WATERCRAFT: u32 = 0x096e_75f5;
/// Occupant type the constructor stores.
pub const OCCUPANT_TYPE_WATERCRAFT: u32 = 0x897f_7ec2;
/// Message Init registers on `SL::spMS2` and `DoMessage` handles (-1405089231).
pub const MSG_WATERCRAFT_TOW: u32 = <msg::WatercraftTow as MessageId>::ID;
/// Message that makes `DoMessage` reload the drive parameters (651370177).
pub const MSG_RELOAD_DRIVE_PARAMETERS: u32 = <msg::CityPostInit as MessageId>::ID;
/// Occupant groups that count as neighbouring travel boats, in order.
pub const NEIGHBOR_TRAVEL_BOAT_GROUPS: [u32; 3] = [0x440f, 0x440a, 0x4411];
/// Occupant group `DoMessage` asks of the boat it found (17431).
pub const OCCUPANT_GROUP_TOWABLE: u32 = 0x4417;
/// The six effect names that init creates for the watercraft.
pub const WATERCRAFT_EFFECT_NAMES: [&str; 6] =
    ["SMLmushroomcloud", "boat_grounding", "boat_splash", "tugropethrow", "tugropeconnection", "waterski"];
/// The wake effects stopped together, in order.
pub const REGULAR_EFFECT_NAMES: [&str; 6] = ["SMLWake", "SMLWash", "MEDWake", "MEDWash", "LargeWake", "LargeWash"];

/// Default drive parameters (40 floats), used when no group template up the chain provides them.
/// The entry at index 37 is 0x42b40000.
pub const DEFAULT_DRIVE_PARAMETERS: [f32; 40] = [
    0.1, 0.001, 1.0, 0.05, 0.2, 5.0, -0.1, 0.3, -2.0, 2.0, 0.001, 50.0, 5.0, 0.001, 0.001, 0.1, 0.5, 1.0471976,
    0.31415927, 0.1308997, 0.2617994, 8000.0, 0.7853975, 0.95, 2.1816616, 1.0471976, 10.0, 0.5, 0.25, 0.75, -2000.0,
    3000.0, 150.0, 0.0, 2.0, 100.0, 300.0, 90.0, 1.0, 1.0,
];

/// x86's default NaN (0xffc00000) when an SSE op makes a NaN out of non-NaN operands (`AArch64` would
/// give 0x7fc00000).
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}
fn mulss(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}
fn addss(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}
fn subss(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}
fn divss(a: f32, b: f32) -> f32 {
    x86_nan(a / b, a, b)
}

/// `FerryStationInformation`; three of them are in the watercraft: `first_station`,
/// `second_station` and `current_station`.
#[derive(Clone, Default)]
pub struct FerryStationInformation {
    /// A shared, reference-counted handle to the `LotInterface`.
    pub lot: Option<Rc<dyn LotInterface>>,
    /// A vector of unsigned bytes holding the compressed route.
    pub route: Vec<u8>,
    /// Six dwords copied as they are.
    pub position_and_direction: [u32; 6],
    /// Set to 1 when the current route is initialized.
    pub docked: u8,
    /// Route initialization sets this to 2 when it is 0.
    pub route_cells_taken: i32,
    /// Route initialization sets this to 0.
    pub route_skipped: u8,
    /// Whether the boat is queueing or docking at the station. Init and Shutdown clear it;
    /// Shutdown runs the done-queueing and done-docking steps when it is set.
    pub queueing_or_docking: u8,
}

impl FerryStationInformation {
    /// Copy-assignment: copies the lot reference, the route vector, the six dwords and the 10 bytes from `docked` to
    /// `queueing_or_docking`.
    pub fn assign(&mut self, o: &FerryStationInformation) {
        self.lot = o.lot.clone();
        self.route.clear();
        self.route.extend_from_slice(&o.route);
        self.position_and_direction = o.position_and_direction;
        self.docked = o.docked;
        self.route_cells_taken = o.route_cells_taken;
        self.route_skipped = o.route_skipped;
        self.queueing_or_docking = o.queueing_or_docking;
    }
}

/// A compressed route reader, used over the current route and over the neighbor route.
/// The reader does not keep a pointer to the watercraft's vector; the vector is handed in on each
/// call instead.
#[derive(Clone, Copy, Debug, Default)]
pub struct RouteReaderState {
    pub pos: usize,
    pub count: u8,
    pub phase: u8,
    pub bits: u8,
    pub done: u8,
    pub cur: UncompressedData,
}

impl RouteReaderState {
    fn with_reader<'a, R>(&mut self, route_data: &'a [u8], f: impl FnOnce(&mut CompressedRouteReader<'a>) -> R) -> R {
        let mut r = CompressedRouteReader {
            data: route_data,
            pos: self.pos,
            count: self.count,
            phase: self.phase,
            bits: self.bits,
            done: self.done,
            cur: self.cur,
        };
        let out = f(&mut r);
        self.pos = r.pos;
        self.count = r.count;
        self.phase = r.phase;
        self.bits = r.bits;
        self.done = r.done;
        self.cur = r.cur;
        out
    }
    /// Sets the data of the compressed route reader.
    pub fn set_data(&mut self, route_data: &[u8]) {
        self.with_reader(route_data, |r| r.set_data(route_data));
    }
    /// Advances the compressed route reader to the next cell.
    pub fn get_next(&mut self, route_data: &[u8], out: &mut UncompressedData) -> bool {
        self.with_reader(route_data, |r| r.get_next(out))
    }
}

/// Walk over the neighbour route once an occupant is set. Threshold = `GetRadius` * 3. For each route cell (via `get_next` on the reader; false at the end): take the sea level, the occupant's position and the cell center at sea level, in that order. The distance from the cell center (cx, sea, cz) to the occupant's position is sqrt(dz^2 + (dy^2 + dx^2)), which is NaN for a negative sum. A cell beyond the threshold ends the walk with false; NaN never counts as beyond. The walk returns true only if the occupant is null after a cell (`while (neighbor_occupant != 0)`).
pub fn nbr_route_walk(
    radius: f32,
    mut next: impl FnMut(&mut UncompressedData) -> bool,
    mut sea_level: impl FnMut() -> f32,
    mut occ_position: impl FnMut() -> [f32; 3],
    mut cell_center: impl FnMut(i32, i32) -> (f32, f32),
    has_occ: impl Fn() -> bool,
) -> bool {
    let threshold = mulss(radius, 3.0);
    loop {
        let mut l96 = UncompressedData::default();
        if !next(&mut l96) {
            return false;
        }
        let sea = sea_level();
        let l80 = occ_position();
        let (cx, cz) = cell_center(i32::from(l96.x), i32::from(l96.z));
        let dx = subss(cx, l80[0]);
        let dz = subss(cz, l80[2]);
        let dy = subss(sea, l80[1]);
        let dist2 = addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx)));
        let dist = if dist2 < 0.0 { f32::from_bits(0xffc0_0000) } else { dist2.sqrt() };
        if dist > threshold {
            return false;
        }
        if !has_occ() {
            return true;
        }
    }
}

/// A travel point: cell x and cell z (integers), the blocked-direction bits, and the direction
/// the boat took into the cell (-1 on route points).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TravelPoint {
    pub x: i32,
    pub z: i32,
    pub flags: u8,
    pub dir: i32,
}

/// Vector of travel points, with `buf` as the allocation and `len` as the end. Clearing (setting
/// the end to the beginning) keeps the old elements, because `assist_dir_lookup` reads one past
/// the end when there are fewer than two points (its unsigned `size - 2` wraps).
#[derive(Clone, Debug, Default)]
pub struct TravelPoints {
    pub buf: Vec<TravelPoint>,
    pub len: usize,
}

impl TravelPoints {
    /// `vector<TravelPoint>(n)` (the constructor makes 11, zeroed).
    pub fn with_len(n: usize) -> Self {
        Self { buf: vec![TravelPoint::default(); n], len: n }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// `end = begin`.
    pub fn clear(&mut self) {
        self.len = 0;
    }
    /// `push_back`: appends in place while there is capacity; otherwise reallocates with capacity max(2 * cap, size + 1). Stale elements past the end are not carried over.
    pub fn push_back(&mut self, p: TravelPoint) {
        if self.len < self.buf.len() {
            self.buf[self.len] = p;
        } else {
            let cap = std::cmp::max(2 * self.buf.len(), self.len + 1);
            self.buf.truncate(self.len);
            self.buf.push(p);
            self.buf.resize(cap, TravelPoint::default());
        }
        self.len += 1;
    }
    pub fn as_slice(&self) -> &[TravelPoint] {
        &self.buf[..self.len]
    }
    /// The element at `i` of the allocation (past `len` it is the stale one the original reads).
    fn raw(&self, i: usize) -> TravelPoint {
        *self.buf.get(i).expect("cSC4Watercraft::TravelPoint read past the allocation (UB in the original)")
    }

    /// `assist_dir_lookup(i)`: the direction from point `i` to point `i + 1` (1 = -z, then clockwise to 7 = -x; 0 for (-1,-1), for no move and for any jump). Returns 0 unless `size - 2 > i` as unsigned 64-bit numbers.
    pub fn assist_dir_lookup(&self, i: i32) -> i32 {
        let idx = i64::from(i).cast_unsigned();
        if (self.len as u64).wrapping_sub(2) <= idx {
            return 0;
        }
        let a = self.raw(idx.wrap::<usize>());
        let b = self.raw(idx.wrap::<usize>() + 1);
        let dx = b.x.wrapping_sub(a.x);
        let dz = b.z.wrapping_sub(a.z);
        if dz & dx == -1 {
            return 0;
        }
        match (dx, dz) {
            (0, -1) => 1,
            (1, -1) => 2,
            (1, 0) => 3,
            (1, 1) => 4,
            (0, 1) => 5,
            (-1, 1) => 6,
            (-1, 0) => 7,
            _ => 0,
        }
    }

    /// `invalidate_lookahead_cell(i)`: for `i` in `[0, size)`, sets the bit of its `assist_dir_lookup` direction in point `i` and drops the points after it; returns true. Out of range, it returns false and changes nothing.
    pub fn invalidate_lookahead_cell(&mut self, i: i32) -> bool {
        if i < 0 {
            return false;
        }
        if i.wrap::<u64>() >= self.len as u64 {
            return false;
        }
        let d = self.assist_dir_lookup(i);
        let p = &mut self.buf[i.wrap::<usize>()];
        p.flags |= (1u32 << d).trunc::<u8>();
        if i.wrap::<usize>() + 1 != self.len {
            self.len = i.wrap::<usize>() + 1;
        }
        true
    }
}

/// The watercraft struct (0xf88 bytes in the original layout): the automaton base and the members past it. Names are offsets where the meaning is not certain.
pub struct Watercraft {
    pub docking_flag: Cell<u8>,
    pub queueing_flag: Cell<u8>,
    pub flag_430: Cell<u8>,
    pub turning_to_next_leg: Cell<u8>,
    /// Set by the state change to 4.
    pub exploding: Cell<u8>,
    pub lifetime_limit: Cell<f32>,
    pub lifetime_elapsed: Cell<f32>,
    pub age: Cell<f32>,
    pub being_towed: Cell<u8>,
    pub tow_boat_flag: Cell<u8>,
    pub still_time: Cell<f32>,
    pub reverse_time: Cell<f32>,
    /// Waiting for `MSG_WATERCRAFT_TOW` (handled in the message handler).
    pub waiting_for_tow: Cell<u8>,
    pub dword_464: Cell<u32>,
    pub throttle_state: Cell<u32>,
    /// The automaton base.
    pub base: Automaton,
    /// A ferry station record (the first of the route's stations).
    pub first_station: RefCell<FerryStationInformation>,
    /// A ferry station record (the second of the route's stations).
    pub second_station: RefCell<FerryStationInformation>,
    /// The ferry station record of the current route.
    pub current_station: RefCell<FerryStationInformation>,
    /// The boat this one tows, held as a shared reference.
    pub towed_boat: RefCell<Option<Rc<dyn WatercraftClass>>>,
    /// The boat towing this one, held as a shared reference.
    pub tower_boat: RefCell<Option<Rc<dyn WatercraftClass>>>,
    /// A compressed route reader over the current route.
    pub route_reader: RefCell<RouteReaderState>,
    /// A vector of `TravelPoint`.
    pub travel_points: RefCell<TravelPoints>,
    /// The time in the crash sequence (the crash tick adds dt to it; a float).
    pub crash_time: Cell<f32>,
    /// The crash angle/progress that the crash sequence functions advance (a float).
    pub crash_angle: Cell<f32>,
    pub pitch_flag_448: Cell<u8>,
    pub pitch_flag_449: Cell<u8>,
    pub still_moving: Cell<u8>,
    /// The current speed, as updated by the pitch movement.
    pub speed: Cell<f32>,
    pub turn_rate: Cell<f32>,
    /// The position from the previous step.
    pub prev_position: Cell<[f32; 3]>,
    /// Where the boat is, as set when it moves.
    pub position: Cell<[f32; 3]>,
    /// The heading, set at init from the normalized orientation.
    pub prev_facing: Cell<[f32; 3]>,
    /// The facing, as set when the boat moves; it is the axis used by the pitch movement.
    pub facing: Cell<[f32; 3]>,
    /// The neighbor connection occupant, held as a shared reference.
    pub neighbor_occupant: RefCell<Option<Rc<dyn OccupantInterface>>>,
    /// The route to the neighbor.
    pub neighbor_route: RefCell<Vec<u8>>,
    /// A compressed route reader over the neighbor route.
    pub neighbor_route_reader: RefCell<RouteReaderState>,
    /// Set when a neighbor route is set.
    pub has_neighbor_route: Cell<u8>,
    /// The drive parameters, one float per index, filled by the load step.
    pub drive_parameters: Cell<[f32; 40]>,
    /// A random number source, constructed with -1.
    pub random: RefCell<RandomSuper>,
    /// The effects named in `WATERCRAFT_EFFECT_NAMES`.
    pub effects: [RefCell<Option<Rc<dyn VisualEffectInterface>>>; 6],
}

/// The virtual slots Watercraft's functions need on `this` beyond `AutomatonClass`.
pub trait WatercraftClass: AutomatonClass {
    /// The embedded class.
    fn watercraft(&self) -> &Watercraft;
    /// This boat as an `Rc`, the way the original adds a reference (the message handler stores it
    /// in the other boat's field; the interface lookup hands it out).
    fn me_watercraft(&self) -> Option<Rc<dyn WatercraftClass>>;
    /// The message target subobject (see `message_target`) that Init and Shutdown register with
    /// the message service.
    fn message_target(&self) -> framework::message2::TargetRef;
}

// ---- functions of other fichas, called with the signature they will have ----

/// Automaton constructor: takes the optional manager and the persist resource key.
fn automaton_ctor(mgr: Option<Rc<dyn AutomataManagerInterface>>, key: PersistResourceKey) -> Automaton {
    Automaton::new(mgr, key)
}
/// Initializes the automaton base.
fn automaton_init(this: &dyn AutomatonClass) -> bool {
    this.automaton().init(this)
}
/// Writes the automaton base to the output stream.
fn automaton_write(this: &dyn AutomatonClass, os: &dyn OStream) -> bool {
    this.automaton().write(this, os)
}
/// Reads the automaton base from the input stream.
fn automaton_read(this: &dyn AutomatonClass, is: &dyn IStream) -> bool {
    this.automaton().read(this, is)
}
/// Answers interface queries for the automaton base, returning the matching face if it supports the ID.
fn automaton_query_face(this: &dyn AutomatonClass, iid: u32) -> Option<framework::DynObj> {
    crate::automata::Automaton::query_face(this, iid)
}
/// Notifies the manager behind `m` that the watercraft has finished queueing at the lot.
fn watercraft_manager_done_queueing(
    m: &Rc<dyn AutomataManagerInterface>,
    lot: Option<&Rc<dyn LotInterface>>,
    w: &dyn WatercraftClass,
) {
    let m = watercraft_manager_of(m).expect("cSC4WatercraftManager (static cast in the original)");
    m.done_queueing(lot, Some(w));
}
/// Notifies the manager behind `m` that the watercraft has finished docking at the lot.
fn watercraft_manager_done_docking(
    m: &Rc<dyn AutomataManagerInterface>,
    lot: Option<&Rc<dyn LotInterface>>,
    w: &dyn WatercraftClass,
) {
    let m = watercraft_manager_of(m).expect("cSC4WatercraftManager (static cast in the original)");
    m.done_docking(lot, Some(w));
}
/// Looks for boats at the given position.
fn watercraft_manager_look_for_boats_at_position(
    mgr: &Rc<dyn AutomataManagerInterface>,
    pos: &Vector3,
    w: &dyn WatercraftClass,
) -> Option<Rc<dyn WatercraftClass>> {
    let m = watercraft_manager_of(mgr).expect("cSC4WatercraftManager (static cast in the original)");
    let a = m.look_for_boats_at_position(pos, Some(w))?;
    Some(
        crate::automata::automaton_class_of(&a)
            .and_then(|c| c.as_watercraft())
            .expect("cSC4Watercraft (static cast in the original)"),
    )
}
/// Sets bit 0x10 of the occupant flags byte with a direct OR, not a virtual call. The occupant flag accessors read and write that byte without dispatch.
fn occupant_or_flags_byte(occ: &::av_lib::occupant::Occupant, bits: u8) {
    let f = occ.get_flags();
    occ.set_all_flags(f | u32::from(bits));
}
/// Message handler. The payload is an `VisualEffectInterface`. The handler calls the effect's source-transform query with an identity transform, then checks whether the transform's translation flag (bit 0 of its flags) is set. No code posts this message except Init's notification registration, so a payload that is not a visual effect is ignored.
fn message_object_transform(e: &dyn VisualEffectInterface, t: &mut Transform, _f: f32) {
    e.get_source_transform(t);
}

/// Builds the drive parameters from the 40 floats of the first group template up the chain
/// that has them: each nonzero value wins, and a zero (or -0.0) takes the default.
/// One default is the negative of another parameter, one is a parameter divided by another,
/// one is a parameter divided by another (the values just chosen), and one keeps only nonzero
/// values (-0.0 gives +0.0). Without parameters, `DEFAULT_DRIVE_PARAMETERS`.
// The loops cover fixed sub-ranges of the 40 parameters and call `pick(i)` with the same index.
pub fn drive_parameters_from(p: Option<&[f32; 40]>) -> [f32; 40] {
    let Some(p) = p else {
        return DEFAULT_DRIVE_PARAMETERS;
    };
    let d = &DEFAULT_DRIVE_PARAMETERS;
    let pick = |i: usize| if p[i] == 0.0 { d[i] } else { p[i] };
    let mut o = [0f32; 40];
    for (i, x) in o.iter_mut().enumerate().take(7) {
        *x = pick(i);
    }
    let roll_default = pick(7);
    o[7] = roll_default;
    let speed_default = pick(9);
    o[9] = speed_default;
    o[8] = if p[8] == 0.0 { -speed_default } else { p[8] };
    for (i, x) in o.iter_mut().enumerate().skip(10).take(7) {
        *x = pick(i);
    }
    let accel_value = pick(18);
    o[18] = accel_value;
    o[17] = if p[17] == 0.0 { divss(accel_value, roll_default) } else { p[17] };
    let brake_value = pick(20);
    o[20] = brake_value;
    o[19] = if p[19] == 0.0 { divss(brake_value, speed_default) } else { p[19] };
    for (i, x) in o.iter_mut().enumerate().skip(21).take(12) {
        *x = pick(i);
    }
    o[33] = if p[33] == 0.0 { 0.0 } else { p[33] };
    for (i, x) in o.iter_mut().enumerate().skip(34).take(6) {
        *x = pick(i);
    }
    o
}

/// Computes pitch rotation. When speed `f45c > 0`, the pitch
/// `clamp(f45c / p7 * turn_rate * p19, -p20, p20) * 0.5` (NaN passes through the clamp) becomes
/// the quaternion (axis = the normalized facing, sin/cos of the angle) and its matrix. The
/// transform's flags gain bit 4 and its counter increments. `p7`, `p19`, `p20` are drive parameters.
pub fn movement_pitch_with(f45c: f32, f460: f32, p7: f32, p19: f32, p20: f32, facing: [f32; 3], t: &mut Transform) {
    let speed = f45c;
    if !(speed > 0.0) {
        return;
    }
    let angle_raw = mulss(mulss(divss(speed, p7), f460), p19);
    let neg_max = -p20;
    let m = if p20 < angle_raw { p20 } else { angle_raw };
    let angle = mulss(if angle_raw < neg_max { neg_max } else { m }, 0.5);
    let [fx, fy, fz] = facing;
    let s = addss(mulss(fz, fz), addss(mulss(fy, fy), mulss(fx, fx)));
    let sq = if s < 0.0 { f32::from_bits(0xffc0_0000) } else { s.sqrt() };
    let inv_len = divss(1.0, sq);
    let axis_x = mulss(fx, inv_len);
    let axis_y = mulss(fy, inv_len);
    let axis_z = mulss(inv_len, fz);
    // __sincosf_stret
    let (sin, cos_a) = (angle.sin(), angle.cos());
    let sx = mulss(axis_x, sin);
    let sy = mulss(axis_y, sin);
    let sz = mulss(axis_z, sin);
    let sy2 = mulss(sy, sy);
    let sy2x2 = addss(sy2, sy2);
    let sx2 = mulss(sx, sx);
    let sx2x2 = addss(sx2, sx2);
    let sz2 = mulss(sz, sz);
    let sz2x2 = addss(sz2, sz2);
    let diag_base = subss(1.0, sx2x2);
    t.rot.rows[2].z = subss(diag_base, sy2x2);
    t.rot.rows[1].y = subss(diag_base, sz2x2);
    t.rot.rows[0].x = subss(subss(1.0, sy2x2), sz2x2);
    let xz = mulss(sx, sz);
    let xz2 = addss(xz, xz);
    let cx_sx = mulss(cos_a, sx);
    let xy = mulss(sx, sy);
    let xy2 = addss(xy, xy);
    let cx_sx2 = addss(cx_sx, cx_sx);
    let cx_sy = mulss(cos_a, sy);
    let yz = mulss(sy, sz);
    let yz2 = addss(yz, yz);
    let cx_sy2 = addss(cx_sy, cx_sy);
    let cos_sz = mulss(sz, cos_a);
    let cos_sz2 = addss(cos_sz, cos_sz);
    t.rot.rows[0].y = addss(xy2, cos_sz2);
    t.rot.rows[0].z = subss(xz2, cx_sy2);
    t.rot.rows[1].x = subss(xy2, cos_sz2);
    t.rot.rows[1].z = addss(yz2, cx_sx2);
    t.rot.rows[2].x = addss(cx_sy2, xz2);
    t.rot.rows[2].y = subss(yz2, cx_sx2);
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
}

fn same_watercraft(a: &Rc<dyn WatercraftClass>, this: &dyn WatercraftClass) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), std::ptr::from_ref::<dyn WatercraftClass>(this))
}

fn city() -> Rc<dyn CityInterface> {
    ctx().city()
}

/// `SL::spMS2` as the message server (automata.rs:3585).
fn ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// One lot property entry of the manager: the lot and its occupant.
type LotProp = (Option<Rc<dyn LotInterface>>, Option<Rc<dyn OccupantInterface>>);

impl Default for Watercraft {
    fn default() -> Self {
        Self::new()
    }
}

impl Watercraft {
    /// Constructor: the base with no manager and a zero key, the three stations, the boats and
    /// the effects empty, 11 zeroed travel points, a range of fields zeroed, a random generator seeded
    /// with -1, the occupant type 0x897f7ec2 and bit 0x10 of the occupant flags byte.
    pub fn new() -> Self {
        let base = automaton_ctor(None, PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
        let w = Self::with_base(base);
        w.base.occ.set_type(OCCUPANT_TYPE_WATERCRAFT);
        occupant_or_flags_byte(&w.base.occ, 0x10);
        w
    }

    /// The members past the base as the constructor leaves them (see `new`).
    pub fn with_base(base: Automaton) -> Self {
        Self {
            base,
            docking_flag: Cell::new(0),
            queueing_flag: Cell::new(0),
            flag_430: Cell::new(0),
            turning_to_next_leg: Cell::new(0),
            exploding: Cell::new(0),
            lifetime_limit: Cell::new(0.0),
            lifetime_elapsed: Cell::new(0.0),
            age: Cell::new(0.0),
            being_towed: Cell::new(0),
            tow_boat_flag: Cell::new(0),
            still_time: Cell::new(0.0),
            reverse_time: Cell::new(0.0),
            waiting_for_tow: Cell::new(0),
            dword_464: Cell::new(0),
            throttle_state: Cell::new(0),
            first_station: RefCell::new(FerryStationInformation::default()),
            second_station: RefCell::new(FerryStationInformation::default()),
            current_station: RefCell::new(FerryStationInformation::default()),
            towed_boat: RefCell::new(None),
            tower_boat: RefCell::new(None),
            route_reader: RefCell::new(RouteReaderState::default()),
            travel_points: RefCell::new(TravelPoints::with_len(11)),
            crash_time: Cell::new(0.0),
            crash_angle: Cell::new(0.0),
            pitch_flag_448: Cell::new(0),
            pitch_flag_449: Cell::new(0),
            still_moving: Cell::new(0),
            speed: Cell::new(0.0),
            turn_rate: Cell::new(0.0),
            prev_position: Cell::new([0.0; 3]),
            position: Cell::new([0.0; 3]),
            prev_facing: Cell::new([0.0; 3]),
            facing: Cell::new([0.0; 3]),
            neighbor_occupant: RefCell::new(None),
            neighbor_route: RefCell::new(Vec::new()),
            neighbor_route_reader: RefCell::new(RouteReaderState::default()),
            has_neighbor_route: Cell::new(0),
            drive_parameters: Cell::new([0.0; 40]),
            random: RefCell::new(RandomSuper::new(u32::MAX)),
            effects: Default::default(),
        }
    }

    /// Interface query: `CLSID_WATERCRAFT` returns this (with a reference added). Every other ID is forwarded to the automaton base's query.
    pub fn query_face(this: &dyn WatercraftClass, iid: u32) -> Option<framework::DynObj> {
        if iid == CLSID_WATERCRAFT {
            return this.me_watercraft().map(|o| framework::answer!(dyn WatercraftClass, o));
        }
        automaton_query_face(this.as_class(), iid)
    }

    /// Internal state change: 0 and 1 push states 72 and 73 (timer -1). 2 and 3 send callback event 11
    /// and push 70 and 71 with the timer set from the drive parameters and the remove flag. 4 sets one
    /// of the watercraft's fields and then behaves as 3. Other values do nothing.
    pub fn set_state_internal(this: &dyn WatercraftClass, state: i32) {
        let w = this.watercraft();
        let p534 = || w.drive_parameters.get()[(0x534 - 0x4e0) / 4];
        match state {
            0 => {
                this.push_state(72, None, -1.0, false, 0, 0, None);
            }
            1 => {
                this.push_state(73, None, -1.0, false, 0, 0, None);
            }
            2 => {
                this.send_callback_msg(11, 0);
                this.push_state(70, None, p534(), true, 0, 0, None);
            }
            3 | 4 => {
                if state == 4 {
                    w.exploding.set(1);
                }
                this.send_callback_msg(11, 0);
                this.push_state(71, None, p534(), true, 0, 0, None);
            }
            _ => {}
        }
    }

    /// Starts a ferry route: stores the station in `current_station`, sets one field to 1, sets another
    /// to 2 when it was 0, sets a third to 0, points the reader to its route, and clears the travel
    /// points.
    pub fn ferry_initialize_current_route(&self, info: &FerryStationInformation) {
        let mut cur = self.current_station.borrow_mut();
        cur.assign(info);
        cur.docked = 1;
        if cur.route_cells_taken == 0 {
            cur.route_cells_taken = 2;
        }
        cur.route_skipped = 0;
        self.route_reader.borrow_mut().set_data(&cur.route);
        self.travel_points.borrow_mut().clear();
    }

    /// Sets the two stations, `first_station` and `second_station`. If `start` is set, a copy of the first
    /// station starts the current route and sets the related flag to 1.
    pub fn ferry_set_station_information(&self, a: &FerryStationInformation, b: &FerryStationInformation, start: bool) {
        self.first_station.borrow_mut().assign(a);
        self.second_station.borrow_mut().assign(b);
        if !start {
            return;
        }
        let copy = self.first_station.borrow().clone();
        self.ferry_initialize_current_route(&copy);
        self.flag_430.set(1);
    }

    /// True if the occupant is in one of the groups 0x440f, 0x440a or 0x4411, checked in that order.
    pub fn is_neighbor_travel_boat(this: &dyn WatercraftClass) -> bool {
        NEIGHBOR_TRAVEL_BOAT_GROUPS
            .iter()
            .any(|&g| this.as_occupant().expect("cSC4Watercraft+0x8").is_occupant_group(g))
    }

    /// Sets the neighbour occupant, sets a related flag to 1, stores the route, and points the reader to it.
    /// With an occupant, walks the route while every cell center (at sea level) is within 3 * `GetRadius` of the
    /// occupant's position: returns false at the end of the route or at the first cell too far. Returns false
    /// when there is no occupant or a cell is too far.
    pub fn set_nbr_route_data(
        this: &dyn WatercraftClass,
        route: &[u8],
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let w = this.watercraft();
        {
            let mut cur = w.neighbor_occupant.borrow_mut();
            let same = match (cur.as_ref(), occ) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                let old = std::mem::replace(&mut *cur, occ.cloned());
                drop(cur);
                drop(old);
            }
        }
        w.has_neighbor_route.set(1);
        {
            let mut v = w.neighbor_route.borrow_mut();
            v.clear();
            v.extend_from_slice(route);
        }
        w.neighbor_route_reader.borrow_mut().set_data(&w.neighbor_route.borrow());
        let radius = this.get_radius();
        let Some(_) = w.neighbor_occupant.borrow().clone() else {
            return false;
        };
        nbr_route_walk(
            radius,
            |d| w.neighbor_route_reader.borrow_mut().get_next(&w.neighbor_route.borrow(), d),
            || ctx().terrain().get_sea_level(),
            || {
                let mut l80 = [0f32; 3];
                let occ = w.neighbor_occupant.borrow().clone().expect("+0x498");
                occ.get_position(&mut l80);
                l80
            },
            |x, z| {
                let (mut cx, mut cz) = (0f32, 0f32);
                city().cell_center_to_position(x, z, &mut cx, &mut cz);
                (cx, cz)
            },
            || w.neighbor_occupant.borrow().is_some(),
        )
    }

    /// See [`TravelPoints::assist_dir_lookup`].
    pub fn assist_dir_lookup(&self, i: i32) -> i32 {
        self.travel_points.borrow().assist_dir_lookup(i)
    }

    /// See [`TravelPoints::invalidate_lookahead_cell`].
    pub fn invalidate_lookahead_cell(&self, i: i32) -> bool {
        self.travel_points.borrow_mut().invalidate_lookahead_cell(i)
    }

    /// Loads the drive parameters from the first group template up the chain (via the group lookup, then the
    /// parent link) whose flag is set, through `drive_parameters_from`.
    pub fn load_drive_parameters(this: &dyn WatercraftClass) {
        let mut g = this.get_automata_group_template();
        let mut params: Option<[f32; 40]> = None;
        while let Some(t) = g {
            let b = t.buffer_e0.borrow();
            if !b.is_empty() {
                let mut p = [0f32; 40];
                for (i, v) in p.iter_mut().enumerate() {
                    let o = 4 * i;
                    *v = f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
                }
                params = Some(p);
                break;
            }
            drop(b);
            g = t.parent.borrow().clone();
        }
        this.watercraft().drive_parameters.set(drive_parameters_from(params.as_ref()));
    }

    /// Initializes the watercraft. If already initialized (the occupant's initialized flag), returns true.
    /// Otherwise it: runs the base init (its result is ignored); loads the drive parameters; releases the boats;
    /// creates the six effects by name through the city's effects manager, releasing each old one first;
    /// sets automata flags 0x8000, 0x2000, 0x20000 and 4; registers `MSG_WATERCRAFT_TOW` with the message service;
    /// releases the stations' lots and clears their flag; clears the travel points; zeroes the state members;
    /// sets the stored position and a related flag to 1; sets the stored orientation to the normalized
    /// orientation; enables active sound. Returns true.
    pub fn init(this: &dyn WatercraftClass) -> bool {
        if this.as_occupant().expect("cSC4Watercraft+0x8").is_initialized() {
            return true;
        }
        automaton_init(this.as_class());
        Self::load_drive_parameters(this);
        let w = this.watercraft();
        let old = w.towed_boat.borrow_mut().take();
        drop(old);
        let old = w.tower_boat.borrow_mut().take();
        drop(old);
        let fx = city().get_effects_manager().expect("cISC4City::GetEffectsManager");
        for (slot, name) in w.effects.iter().zip(WATERCRAFT_EFFECT_NAMES) {
            let s = EngineString::from_str(name);
            let old = slot.borrow_mut().take();
            drop(old);
            let mut out = None;
            fx.create_visual_effect_by_name(s.as_str(), &mut out);
            *slot.borrow_mut() = out;
        }
        this.set_automata_flag(0x8000, true);
        this.set_automata_flag(0x2000, true);
        this.set_automata_flag(0x20000, true);
        this.set_automata_flag(4, true);
        if let Some(ms) = ms2() {
            ms.subscribe::<msg::WatercraftTow>(&this.message_target());
        }
        w.waiting_for_tow.set(0);
        for st in [&w.first_station, &w.second_station, &w.current_station] {
            let mut s = st.borrow_mut();
            s.queueing_or_docking = 0;
            let old = s.lot.take();
            drop(s);
            drop(old);
        }
        w.travel_points.borrow_mut().clear();
        w.throttle_state.set(0);
        w.docking_flag.set(0);
        w.queueing_flag.set(0);
        w.flag_430.set(0);
        w.turning_to_next_leg.set(0);
        w.exploding.set(0);
        w.being_towed.set(0);
        w.tow_boat_flag.set(0);
        w.has_neighbor_route.set(0);
        let old = w.neighbor_occupant.borrow_mut().take();
        drop(old);
        w.lifetime_limit.set(0.0);
        w.lifetime_elapsed.set(0.0);
        w.still_time.set(0.0);
        w.reverse_time.set(0.0);
        w.speed.set(0.0);
        w.turn_rate.set(0.0);
        w.dword_464.set(0);
        w.crash_time.set(0.0);
        w.crash_angle.set(0.0);
        let o = w.base.orientation.get();
        let p = w.base.position.get();
        w.prev_position.set([p.x, p.y, p.z]);
        w.position.set([p.x, p.y, p.z]);
        w.still_moving.set(1);
        let (pos_x, pos_y, pos_z) = (o.x, o.y, o.z);
        let s = addss(addss(mulss(pos_x, pos_x), mulss(pos_y, pos_y)), mulss(pos_z, pos_z));
        let orient_x = if s < 0.0 { f32::from_bits(0xffc0_0000) } else { s.sqrt() };
        let orient_y = divss(1.0, orient_x);
        let n = [mulss(pos_x, orient_y), mulss(pos_y, orient_y), mulss(orient_y, pos_z)];
        w.prev_facing.set(n);
        w.facing.set(n);
        w.age.set(0.0);
        // `enable_active_sound(true)` is a virtual method, so the call dispatches to the concrete watercraft type.
        this.enable_active_sound(true);
        true
    }

    /// Shuts the watercraft down. When initialized, the towed boat is set to state 73 with timer -1 and
    /// released, and the tower is released.
    /// The watercraft manager is told DoneQueueing/DoneDocking for each station whose flag is set. The
    /// `MSG_WATERCRAFT_TOW` registration is removed, the stations' lots and the neighbor occupant are released,
    /// and each effect is stopped (transition 1) and released.
    /// Then the base shutdown runs.
    pub fn shutdown(this: &dyn WatercraftClass) -> bool {
        let w = this.watercraft();
        if this.as_occupant().expect("cSC4Watercraft+0x8").is_initialized() {
            let towed = w.towed_boat.borrow().clone();
            if let Some(t) = towed {
                t.push_state(73, None, -1.0, false, 0, 0, None);
                let old = w.towed_boat.borrow_mut().take();
                drop(old);
            }
            let old = w.tower_boat.borrow_mut().take();
            drop(old);
            if let Some(m) = city().get_watercraft_manager() {
                for st in [&w.first_station, &w.second_station] {
                    if st.borrow().queueing_or_docking != 0 {
                        let lot = st.borrow().lot.clone();
                        watercraft_manager_done_queueing(&m, lot.as_ref(), this);
                        watercraft_manager_done_docking(&m, lot.as_ref(), this);
                    }
                }
            }
            if let Some(ms) = ms2() {
                ms.unsubscribe::<msg::WatercraftTow>(&this.message_target());
            }
            for st in [&w.first_station, &w.second_station, &w.current_station] {
                let mut s = st.borrow_mut();
                s.queueing_or_docking = 0;
                let old = s.lot.take();
                drop(s);
                drop(old);
            }
            let old = w.neighbor_occupant.borrow_mut().take();
            drop(old);
            for slot in &w.effects {
                let e = slot.borrow().clone();
                if let Some(e) = e {
                    e.stop(VisualEffectTransitionType(1));
                    let old = slot.borrow_mut().take();
                    drop(old);
                }
            }
        }
        w.base.shutdown(this.as_class())
    }

    /// Writes the state as version 2 (a uint16), then runs the base write.
    pub fn write(this: &dyn WatercraftClass, os: &dyn OStream) -> bool {
        os.set_uint16(2);
        automaton_write(this.as_class(), os)
    }

    /// Reads the state. Returns false unless the stored version is 2, then runs the base read.
    /// The version is read into a local that starts at 0.
    pub fn read(this: &dyn WatercraftClass, is: &dyn IStream) -> bool {
        let mut v: u16 = 0;
        is.get_uint16(&mut v);
        if v != 2 {
            return false;
        }
        automaton_read(this.as_class(), is)
    }

    /// `MSG_RELOAD_DRIVE_PARAMETERS` reloads the drive parameters and returns true.
    /// `MSG_WATERCRAFT_TOW` while a related flag is set clears it. If the message's object gives a position in the
    /// transform, the watercraft manager is asked for a boat there. Another boat in group 0x4417, not in states
    /// 70, 71, 73 or 72, becomes the towed boat and takes this boat as its tower. It leaves states 74/75/76
    /// (`PopState`) and enters state 77 with timer -1. This boat's tower is then released.
    /// The base `do_message` always runs. Its result is returned, or true for a reload.
    pub fn do_message(this: &dyn WatercraftClass, msg: &framework::message2::MessageRef) -> bool {
        let w = this.watercraft();
        let mut handled = false;
        msg::match_msg!(msg {
        msg::CityPostInit(_) => {
            Self::load_drive_parameters(this);
            handled = true;
        }
        msg::WatercraftTow(_) if w.waiting_for_tow.get() != 0 => {
            w.waiting_for_tow.set(0);
            if let Some(obj) = framework::message2::take_unknown::<dyn VisualEffectInterface>(&**msg) {
                let mut t = Transform::default();
                t.rot.rows[0].x = 1.0;
                t.rot.rows[1].y = 1.0;
                t.rot.rows[2].z = 1.0;
                t.trans_scale = [0.0, 0.0, 0.0, 1.0];
                message_object_transform(&*obj, &mut t, 1.0);
                if t.flags & 1 != 0 {
                    let pos = Vector3 { x: t.trans_scale[0], y: t.trans_scale[1], z: t.trans_scale[2] };
                    if let Some(m) = city().get_watercraft_manager() {
                        let found = watercraft_manager_look_for_boats_at_position(&m, &pos, this);
                        if let Some(v11) = found.filter(|b| !same_watercraft(b, this)) {
                            Self::take_in_tow(this, &v11);
                        }
                    }
                }
            }
        }
        _ => {}
        });
        let r = w.base.do_message(this.as_class(), msg);
        r | handled
    }

    /// The towing branch of `do_message`, keeping the order of its virtual calls.
    fn take_in_tow(this: &dyn WatercraftClass, other: &Rc<dyn WatercraftClass>) {
        let w = this.watercraft();
        if !other.as_occupant().expect("cSC4Watercraft+0x8").is_occupant_group(OCCUPANT_GROUP_TOWABLE) {
            return;
        }
        if other.get_behavior() == 70
            || other.get_behavior() == 71
            || other.get_behavior() == 73
            || other.get_behavior() == 72
        {
            return;
        }
        let same = w.towed_boat.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, other));
        if !same {
            let old = w.towed_boat.borrow_mut().replace(other.clone());
            drop(old);
        }
        let towed = w.towed_boat.borrow().clone().expect("+0x3e0");
        {
            let tower = towed.watercraft().tower_boat.borrow().clone();
            let is_this = tower.as_ref().is_some_and(|t| same_watercraft(t, this));
            if !is_this {
                let me = this.me_watercraft();
                let old = std::mem::replace(&mut *towed.watercraft().tower_boat.borrow_mut(), me);
                drop(old);
            }
        }
        let b = towed.get_behavior();
        if b == 74 || towed.get_behavior() == 75 || towed.get_behavior() == 76 {
            towed.pop_state();
        }
        towed.push_state(77, None, -1.0, false, 0, 0, None);
        let old = w.tower_boat.borrow_mut().take();
        drop(old);
    }

    /// Stores the position and, when given, the facing. Then runs the base move, `update_effects` and `update_lighting`.
    /// `update_lighting` is a tail call with no meaningful return value, so this method always returns true.
    pub fn move_to(this: &dyn WatercraftClass, pos: Option<&[f32; 3]>, dir: Option<&[f32; 3]>) -> bool {
        let w = this.watercraft();
        if let Some(p) = pos {
            w.position.set(*p);
        }
        if let Some(d) = dir {
            w.facing.set(*d);
        }
        w.base.move_to(this.as_class(), pos, dir);
        this.update_effects();
        this.update_lighting();
        true
    }

    /// Unless forced or in behavior 16 (player drive), sets state 73 with timer -1. Otherwise performs the normal state change.
    pub fn crash_set_state_internal(this: &dyn WatercraftClass, state: i32, force: bool) {
        if !force && this.get_behavior() != 16 {
            this.push_state(73, None, -1.0, false, 0, 0, None);
            return;
        }
        Self::set_state_internal(this, state);
    }

    /// Stops each wake in `REGULAR_EFFECT_NAMES` by name (transition 0).
    pub fn stop_regular_effects(this: &dyn WatercraftClass) {
        for name in REGULAR_EFFECT_NAMES {
            this.stop_named_effects(&EngineString::from_str(name), VisualEffectTransitionType(0));
        }
    }

    /// True when a corner of the occupant's bounding city cells is outside the city. The corners checked are (x1,y1), (x1,y2), (x2,y1) and (x2,y2).
    pub fn out_of_bounds(this: &dyn WatercraftClass) -> bool {
        let mut r = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
        this.as_occupant().expect("cSC4Watercraft+0x8").get_bounding_city_cells(&mut r);
        let c = city();
        if !c.cell_is_in_bounds(r.x1, r.y1) {
            return true;
        }
        for (x, z) in [(r.x1, r.y2), (r.x2, r.y1), (r.x2, r.y2)] {
            if !c.cell_is_in_bounds(x, z) {
                return true;
            }
        }
        false
    }

    /// See `movement_pitch_with`, which uses speed and the facing.
    pub fn movement_pitch(&self, t: &mut Transform) {
        let p = self.drive_parameters.get();
        movement_pitch_with(
            self.speed.get(),
            self.turn_rate.get(),
            p[(0x4fc - 0x4e0) / 4],
            p[(0x52c - 0x4e0) / 4],
            p[(0x530 - 0x4e0) / 4],
            self.facing.get(),
            t,
        );
    }
}

// Covers the crash sequences (`do_crash_sequence_tick`, `crash_sequence_run_aground`, `crash_sequence_sink`), `ferry_other_station_information`, `on_land`, `helper_orientation_close_enough`, and the AI cell picker (`engine_ai_pick_location` with `assist_pick_initial_dir`, `assist_pick_new_dir` and `assist_dir_into_cell`).
// What they ask of the world (city, terrain, surface water, watercraft manager) and of this boat's virtual slots goes through `WatercraftEnv`, in call order. `LiveWatercraftEnv` is the live game environment. The tests in tests_assist_and_orientation answer with fakes.

/// Collision check for the watercraft manager. Returns the boat in the way, or null.
fn watercraft_manager_collision_detection(
    m: &Rc<dyn AutomataManagerInterface>,
    w: &dyn WatercraftClass,
    v: Vector3,
    radius: f32,
) -> Option<Rc<dyn WatercraftClass>> {
    let m = watercraft_manager_of(m).expect("cSC4WatercraftManager (static cast in the original)");
    m.collision_detection(w, v, radius)
}

/// `sqrtss`: x86 gives the default NaN (0xffc00000) for a negative operand.
fn sqrtss(x: f32) -> f32 {
    if x < 0.0 { f32::from_bits(0xffc0_0000) } else { x.sqrt() }
}

/// `rsqrtss` as the original's libm runs it inside acosf (refined by the polynomial after it):
/// the exact reciprocal square root rounded to float, as av_scene3d's `asinf_x86` (`animated_model.rs`).
fn rsqrtss(d: f32) -> f32 {
    (1.0 / f64::from(d).sqrt()).to_f32_lossy()
}

/// Arccosine that matches the macOS `x86_64` libm rather than a correctly rounded result. acosf(-1) = 0x40490FDA. About 58 of the 315 test arguments differ from the double acos rounded to float, and `f32::acos` also differs.
/// Computed as: for |x| <= 0.62, an odd polynomial in double around pi/2. For 0.62 < |x| < 1, from sqrt(1 -+ x) refined with rsqrt, plus pi when x is negative. x = 1 gives 0 and x = -1 gives (float)pi. |x| > 1 gives NaN, and a NaN input comes back quieted.
fn acosf(v: f32) -> f32 {
    let k = f64::from_bits;
    let (c740, c748, c750, c758) =
        (k(0x3FF9_21FB_5444_2D18), k(0x4009_21FB_5444_2D18), k(0xBFB1_F1B8_1164_C324), k(0x3F58_2BAA_BF9A_AC5E));
    let (c768, c770, pi_f) = (k(0x4013_FFFF_ED40_0007), k(0xC00A_AAAA_BC2A_AAAF), k(0x4009_21FB_3FA6_DEFC));
    let (a780, a788, a790, a798) =
        (k(0x3FF9_249F_14B9_7277), k(0xBFF8_99ED_2105_5CD3), k(0x3FF4_08A2_1C01_FB5A), k(0x3FFE_6388_36E9_888E));
    let (a7a0, a7a8, a7b0, a7b8) =
        (k(0x402D_75F3_135B_1D17), k(0x403B_17BE_5D0D_ECD9), k(0x4005_BF7E_F31D_03E9), k(0xC021_36F5_A328_AFC8));
    let t = k(0x3FE3_D70A_4000_0000);
    let x = f64::from(v);
    let tail = |d: f64, lo: f64, hi: f64, c: f64| {
        let r = f64::from(rsqrtss(d.to_f32_lossy()));
        let d2 = d * r;
        let r2 = r * d2;
        (lo * d2) * (hi * c) * ((c770 + r2) * r2 + c768)
    };
    if x > t {
        if x >= 1.0 {
            return if x == 1.0 { 0.0 } else { f32::from_bits(0xffc0_0000) };
        }
        return tail(1.0 - x, (a7b0 + x) * x + a7a0, (a7b8 + x) * x + a7a8, c758).to_f32_lossy();
    }
    if !(x >= -t) {
        if x > -1.0 {
            return (tail(1.0 + x, (a7b0 - x) * x - a7a0, (a7b8 - x) * x - a7a8, -c758) + c748).to_f32_lossy();
        }
        if x.is_nan() {
            return f32::from_bits(v.to_bits() | 0x0040_0000);
        }
        return if x == -1.0 { pi_f.to_f32_lossy() } else { f32::from_bits(0xffc0_0000) };
    }
    let x2 = x * x;
    let lo = ((a780 + x2) * x2 + a790) * (c750 * x);
    let hi = ((a788 + x2) * x2 + a798) * x2;
    (lo * hi - (x - c740)).to_f32_lossy()
}

/// Returns (sin, cos), evaluated in double and rounded to float. Matches the platform libm except on infinities.
fn sincosf(a: f32) -> (f32, f32) {
    let d = f64::from(a);
    (d.sin().to_f32_lossy(), d.cos().to_f32_lossy())
}

/// The transform built before the pitch call: identity rotation, zero translation, one
/// component set to 1.0 and two components set to 0.
fn identity_transform() -> Transform {
    let mut t = Transform::default();
    t.rot.rows[0].x = 1.0;
    t.rot.rows[1].y = 1.0;
    t.rot.rows[2].z = 1.0;
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

/// The rotation matrix of the quaternion (x, y, z, w) as the original inlines it (the same
/// sequence as `Movement_Pitch)`: rows of (1-2y²-2z², 2xy+2zw, 2xz-2wy), ...
fn quat_matrix(x: f32, y: f32, z: f32, w: f32) -> [[f32; 3]; 3] {
    let yy = mulss(y, y);
    let yy2 = addss(yy, yy);
    let xx = mulss(x, x);
    let xx2 = addss(xx, xx);
    let zz = mulss(z, z);
    let zz2 = addss(zz, zz);
    let a = subss(1.0, xx2);
    let m22 = subss(a, yy2);
    let m11 = subss(a, zz2);
    let m00 = subss(subss(1.0, yy2), zz2);
    let xz = mulss(x, z);
    let xz2 = addss(xz, xz);
    let wx = mulss(w, x);
    let xy = mulss(x, y);
    let xy2 = addss(xy, xy);
    let wx2 = addss(wx, wx);
    let wy = mulss(w, y);
    let yz = mulss(y, z);
    let yz2 = addss(yz, yz);
    let wy2 = addss(wy, wy);
    let zw = mulss(z, w);
    let zw2 = addss(zw, zw);
    [
        [m00, addss(xy2, zw2), subss(xz2, wy2)],
        [subss(xy2, zw2), m11, addss(yz2, wx2)],
        [addss(wy2, xz2), subss(yz2, wx2), m22],
    ]
}

/// Row `r` of `m` times `v` as the original sums it: `(m0 * v0 + m1 * v1) + m2 * v2`.
fn mat_row(m: &[[f32; 3]; 3], r: usize, v: [f32; 3]) -> f32 {
    addss(addss(mulss(m[r][0], v[0]), mulss(m[r][1], v[1])), mulss(m[r][2], v[2]))
}

/// `(a0² + a1²) + a2²`.
fn len2(a: [f32; 3]) -> f32 {
    addss(addss(mulss(a[0], a[0]), mulss(a[1], a[1])), mulss(a[2], a[2]))
}

/// `a * (1 / sqrt(|a|²))`, component by component.
fn normalized(a: [f32; 3]) -> [f32; 3] {
    let inv = divss(1.0, sqrtss(len2(a)));
    [mulss(a[0], inv), mulss(a[1], inv), mulss(inv, a[2])]
}

/// The rotation the crash functions store from an up vector and a unit facing `f`: right =
/// normalized(up x f), then f x right; the matrix columns are (right, f x right, f).
fn basis_into(up: [f32; 3], f: [f32; 3], t: &mut Transform) {
    let r = normalized([
        subss(mulss(up[1], f[2]), mulss(up[2], f[1])),
        subss(mulss(up[2], f[0]), mulss(f[2], up[0])),
        subss(mulss(up[0], f[1]), mulss(up[1], f[0])),
    ]);
    let u = [
        subss(mulss(f[1], r[2]), mulss(f[2], r[1])),
        subss(mulss(f[2], r[0]), mulss(f[0], r[2])),
        subss(mulss(f[0], r[1]), mulss(f[1], r[0])),
    ];
    for i in 0..3 {
        t.rot.rows[i].x = r[i];
        t.rot.rows[i].y = u[i];
        t.rot.rows[i].z = f[i];
    }
}

/// What the R-O0-05b functions ask of the world and of this boat's virtual slots.
pub trait WatercraftEnv {
    /// The automaton's `GetTransform`.
    fn get_transform(&self, t: &mut Transform) -> bool;
    /// The automaton's `SetTransform`.
    fn set_transform(&self, t: &Transform);
    /// The automaton's `FinishMove`.
    fn finish_move(&self, moved: bool, turned: bool);
    /// The automaton's `UpdateEffects`.
    fn update_effects(&self);
    /// The automaton's `UpdateLighting`.
    fn update_lighting(&self);
    /// The automaton's PushState(state, null, -1.0, false, 0, 0, null).
    fn push_state(&self, state: u32);
    /// The automaton's `AsOccupant`, then the occupant's `IsOccupantGroup`.
    fn is_occupant_group(&self, group: u32) -> bool;
    /// `SL::spTerrain` GetLerpedNormal(x, z, out).
    fn lerped_normal(&self, x: f32, z: f32, out: &mut Vector3);
    /// `SL::spTerrain` GetMaxSurfaceLevel(x, z).
    fn max_surface_level(&self, x: u32, z: u32) -> f32;
    /// `SL::spTerrain` GetAltitude(x, z).
    fn altitude(&self, x: f32, z: f32) -> f32;
    /// `SL::spTerrain` `GetSeaLevel`.
    fn sea_level(&self) -> f32;
    /// `SL::spCity` `CellCountX`.
    fn cell_count_x(&self) -> i32;
    /// `SL::spCity` `CellCountZ`.
    fn cell_count_z(&self) -> i32;
    /// `SL::spCity` `PositionToCell`.
    fn position_to_cell(&self, x: f32, z: f32, cx: &mut i32, cz: &mut i32);
    /// `SL::spCity` `LocationIsInBounds`.
    fn location_is_in_bounds(&self, x: f32, z: f32) -> bool;
    /// `SL::spCity` `CellIsInBounds`.
    fn cell_is_in_bounds(&self, x: i32, z: i32) -> bool;
    /// `SL::spSurfaceWater` IsNavigable(x, z, draft, null).
    fn is_navigable(&self, x: i32, z: i32, draft: i32) -> bool;
    /// `SL::spWatercraftManager->CollisionDetection(this`, v, radius) is not null.
    fn collision_detection(&self, v: Vector3, radius: f32) -> bool;
}

/// The game's `WatercraftEnv`: this boat's slots and the SL globals, read at each call.
pub struct LiveWatercraftEnv<'a> {
    pub this: &'a dyn WatercraftClass,
}

fn terrain() -> Rc<dyn TerrainInterface> {
    ctx().terrain()
}

impl WatercraftEnv for LiveWatercraftEnv<'_> {
    fn get_transform(&self, t: &mut Transform) -> bool {
        self.this.get_transform(t)
    }
    fn set_transform(&self, t: &Transform) {
        self.this.set_transform(t);
    }
    fn finish_move(&self, moved: bool, turned: bool) {
        self.this.finish_move(moved, turned);
    }
    fn update_effects(&self) {
        self.this.update_effects();
    }
    fn update_lighting(&self) {
        self.this.update_lighting();
    }
    fn push_state(&self, state: u32) {
        self.this.push_state(state, None, -1.0, false, 0, 0, None);
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.this.as_occupant().expect("cSC4Watercraft+0x8").is_occupant_group(group)
    }
    fn lerped_normal(&self, x: f32, z: f32, out: &mut Vector3) {
        terrain().get_lerped_normal(x, z, out);
    }
    fn max_surface_level(&self, x: u32, z: u32) -> f32 {
        terrain().get_max_surface_level(x, z)
    }
    fn altitude(&self, x: f32, z: f32) -> f32 {
        terrain().get_altitude(x, z)
    }
    fn sea_level(&self) -> f32 {
        terrain().get_sea_level()
    }
    fn cell_count_x(&self) -> i32 {
        city().cell_count_x()
    }
    fn cell_count_z(&self) -> i32 {
        city().cell_count_z()
    }
    fn position_to_cell(&self, x: f32, z: f32, cx: &mut i32, cz: &mut i32) {
        city().position_to_cell(x, z, cx, cz);
    }
    fn location_is_in_bounds(&self, x: f32, z: f32) -> bool {
        city().location_is_in_bounds(x, z)
    }
    fn cell_is_in_bounds(&self, x: i32, z: i32) -> bool {
        city().cell_is_in_bounds(x, z)
    }
    fn is_navigable(&self, x: i32, z: i32, draft: i32) -> bool {
        ctx().surface_water().is_navigable(x, z, draft, None)
    }
    fn collision_detection(&self, v: Vector3, radius: f32) -> bool {
        let m = ctx().watercraft_manager();
        watercraft_manager_collision_detection(&m, self.this, v, radius).is_some()
    }
}

/// The members of the watercraft (and of its automaton base: `base_position` and
/// `base_orientation`) the R-O0-05b functions read and write, borrowed
/// (`Watercraft::view`), so the tests can run them on their own cells.
pub struct WcView<'a> {
    pub first_station: &'a RefCell<FerryStationInformation>,
    pub second_station: &'a RefCell<FerryStationInformation>,
    pub current_station: &'a RefCell<FerryStationInformation>,
    pub route_reader: &'a RefCell<RouteReaderState>,
    pub travel_points: &'a RefCell<TravelPoints>,
    pub crash_time: &'a Cell<f32>,
    pub crash_angle: &'a Cell<f32>,
    pub pitch_flag_448: &'a Cell<u8>,
    pub pitch_flag_449: &'a Cell<u8>,
    pub still_moving: &'a Cell<u8>,
    pub speed: &'a Cell<f32>,
    pub turn_rate: &'a Cell<f32>,
    pub prev_position: &'a Cell<[f32; 3]>,
    pub position: &'a Cell<[f32; 3]>,
    pub prev_facing: &'a Cell<[f32; 3]>,
    pub facing: &'a Cell<[f32; 3]>,
    pub neighbor_route: &'a RefCell<Vec<u8>>,
    pub neighbor_route_reader: &'a RefCell<RouteReaderState>,
    pub has_neighbor_route: &'a Cell<u8>,
    pub drive_parameters: &'a Cell<[f32; 40]>,
    /// The base's position.
    pub base_position: &'a Cell<Vector3>,
    /// The base's orientation.
    pub base_orientation: &'a Cell<Vector3>,
}

impl Watercraft {
    /// The R-O0-05b view of this boat's members.
    pub fn view(&self) -> WcView<'_> {
        WcView {
            first_station: &self.first_station,
            second_station: &self.second_station,
            current_station: &self.current_station,
            route_reader: &self.route_reader,
            travel_points: &self.travel_points,
            crash_time: &self.crash_time,
            crash_angle: &self.crash_angle,
            pitch_flag_448: &self.pitch_flag_448,
            pitch_flag_449: &self.pitch_flag_449,
            still_moving: &self.still_moving,
            speed: &self.speed,
            turn_rate: &self.turn_rate,
            prev_position: &self.prev_position,
            position: &self.position,
            prev_facing: &self.prev_facing,
            facing: &self.facing,
            neighbor_route: &self.neighbor_route,
            neighbor_route_reader: &self.neighbor_route_reader,
            has_neighbor_route: &self.has_neighbor_route,
            drive_parameters: &self.drive_parameters,
            base_position: &self.base.position,
            base_orientation: &self.base.orientation,
        }
    }

    /// The `attempt`-th direction to try from `dir`: 0 is straight, then +1, -1, +2, -2, +3, -3, +4, computed with C-style `% 8` (a negative stays negative). Other attempts keep `out` (mod 8).
    pub fn assist_pick_new_dir(attempt: i32, dir: i32, out: &mut i32) {
        match attempt {
            0 => *out = dir,
            1 => *out = dir.wrapping_add(1),
            2 => *out = dir.wrapping_sub(1),
            3 => *out = dir.wrapping_add(2),
            4 => *out = dir.wrapping_sub(2),
            5 => *out = dir.wrapping_add(3),
            6 => *out = dir.wrapping_sub(3),
            7 => *out = dir.wrapping_add(4),
            _ => {}
        }
        *out %= 8;
    }

    /// Steps the cell one way: 0 = -x-z, 1 = -z, clockwise through to 7 = -x. Other values do nothing.
    pub fn assist_dir_into_cell(dir: i32, x: &mut i32, z: &mut i32) {
        let (dx, dz) = match dir {
            0 => (-1, -1),
            1 => (0, -1),
            2 => (1, -1),
            3 => (1, 0),
            4 => (1, 1),
            5 => (0, 1),
            6 => (-1, 1),
            7 => (-1, 0),
            _ => return,
        };
        *x = x.wrapping_add(dx);
        *z = z.wrapping_add(dz);
    }

    /// See `on_land_with`.
    pub fn on_land(this: &dyn WatercraftClass) -> bool {
        this.watercraft().view().on_land_with(&LiveWatercraftEnv { this })
    }

    /// See `crash_sequence_run_aground_with`.
    pub fn crash_sequence_run_aground(this: &dyn WatercraftClass, dt: f32) -> bool {
        this.watercraft().view().crash_sequence_run_aground_with(&LiveWatercraftEnv { this }, dt)
    }

    /// See `crash_sequence_sink_with`.
    pub fn crash_sequence_sink(this: &dyn WatercraftClass) -> bool {
        this.watercraft().view().crash_sequence_sink_with(&LiveWatercraftEnv { this })
    }

    /// Outside the city: sets state 72 with timer -1 and returns false.
    /// Behavior 71 (sinking): adds dt to time, stops the wakes and tweens speed to 0. Places and starts
    /// the mushroom cloud effect when the watercraft is exploding, and places and starts the splash
    /// if it is not already running. Then runs `crash_sequence_sink`.
    /// Behavior 70 (aground): the same, using the grounding effect, then runs
    /// `crash_sequence_run_aground(dt)`.
    /// Other behaviors return the low byte of `get_behavior`.
    pub fn do_crash_sequence_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
        let w = this.watercraft();
        if Self::out_of_bounds(this) {
            this.push_state(72, None, -1.0, false, 0, 0, None);
            return false;
        }
        let mut l96 = identity_transform();
        let b = this.get_behavior();
        let stop_speed = || {
            let mut t = w.base.rd(|s| s.speed_tween);
            crate::automata::tween_set_desired(&mut t, 0.0, 0.0);
            w.base.put_speed_tween(t);
        };
        let start = VisualEffectTransitionType(0);
        if b == 71 {
            w.crash_time.set(addss(dt, w.crash_time.get()));
            Self::stop_regular_effects(this);
            stop_speed();
            if w.exploding.get() != 0 {
                this.get_transform(&mut l96);
                let e = w.effects[0].borrow().clone().expect("+0xf58 (the original does not test it)");
                let started = e.is_started();
                e.set_source_transform(&l96);
                if !started {
                    e.start(start);
                }
            }
            this.get_transform(&mut l96);
            let e = w.effects[2].borrow().clone();
            if let Some(e) = e
                && !e.is_started()
            {
                e.set_source_transform(&l96);
                e.start(start);
            }
            return Self::crash_sequence_sink(this);
        }
        if b != 70 {
            return b & 0xff != 0;
        }
        w.crash_time.set(addss(w.crash_time.get(), dt));
        Self::stop_regular_effects(this);
        stop_speed();
        this.get_transform(&mut l96);
        let e = w.effects[1].borrow().clone().expect("+0xf60 (the original does not test it)");
        let started = e.is_started();
        e.set_source_transform(&l96);
        if !started {
            e.start(start);
        }
        Self::crash_sequence_run_aground(this, dt)
    }

    /// See `engine_ai_pick_location_with`.
    pub fn engine_ai_pick_location(this: &dyn WatercraftClass) -> bool {
        this.watercraft().view().engine_ai_pick_location_with(&LiveWatercraftEnv { this })
    }

    /// See `WcView::assist_pick_initial_dir`.
    pub fn assist_pick_initial_dir(&self) -> i32 {
        self.view().assist_pick_initial_dir()
    }

    /// See `WcView::helper_orientation_close_enough`.
    pub fn helper_orientation_close_enough(&self, v: Vector3) -> bool {
        self.view().helper_orientation_close_enough(v)
    }

    /// See `WcView::ferry_other_station_information`.
    pub fn ferry_other_station_information(&self) -> FerryStationInformation {
        self.view().ferry_other_station_information()
    }
}

impl WcView<'_> {
    /// The drive parameter at offset `off`.
    fn drive_param(&self, off: usize) -> f32 {
        self.drive_parameters.get()[(off - 0x4e0) / 4]
    }

    /// The direction (0..7) closest to the facing.
    /// Judged by the angles to +x and -x (arccos, in degrees, thresholds 22.5 and 67.5) and the sign of z.
    pub fn assist_pick_initial_dir(&self) -> i32 {
        let [fx, x0, x1] = self.facing.get();
        let xy_sq = addss(mulss(fx, fx), mulss(x0, x0));
        let fz = x1;
        let inv_len = divss(1.0, sqrtss(addss(mulss(fz, fz), xy_sq)));
        let nx = mulss(fx, inv_len);
        let ny = mulss(inv_len, x0);
        let nz = mulss(inv_len, fz);
        let cross_t = mulss(0.0, ny);
        let cross_u = mulss(0.0, nz);
        let dot_x = addss(addss(nx, cross_t), cross_u);
        let dot_z = addss(nz, addss(mulss(nx, 0.0), cross_t));
        let angle_x = acosf(dot_x);
        let angle_neg = acosf(subss(subss(mulss(ny, -0.0), nx), cross_u));
        if dot_x == 0.0 {
            return if dot_z > 0.0 { 5 } else { 1 };
        }
        if dot_x > 0.0 {
            if dot_z == 0.0 {
                return 3;
            }
            let deg_x = mulss(angle_x, 57.29578);
            if dot_z > 0.0 {
                if !(deg_x < 22.5) {
                    return if deg_x < 67.5 { 4 } else { 5 };
                }
                return 3;
            }
            if !(deg_x < 22.5) {
                return if deg_x < 67.5 { 2 } else { 1 };
            }
            return 3;
        }
        if dot_z == 0.0 {
            return 7;
        }
        let deg_neg = mulss(angle_neg, 57.29578);
        if dot_z > 0.0 {
            if !(deg_neg < 22.5) {
                return if deg_neg < 67.5 { 6 } else { 5 };
            }
            return 7;
        }
        if !(deg_neg < 22.5) {
            return i32::from(!(deg_neg < 67.5));
        }
        7
    }

    /// Normalizes the base orientation (`base_orientation`, in place) and `v`. Returns true when the angle
    /// between them (arccos of the dot product, clamped to [-1, 1]) is under 2 degrees.
    pub fn helper_orientation_close_enough(&self, v: Vector3) -> bool {
        let (vx, vy) = (v.x, v.y);
        let inv_len = divss(1.0, sqrtss(addss(addss(mulss(vx, vx), mulss(vy, vy)), mulss(v.z, v.z))));
        let a = [mulss(vx, inv_len), mulss(vy, inv_len), mulss(inv_len, v.z)];
        let o = self.base_orientation.get();
        let ox_sq = mulss(o.x, o.x);
        let (v7x, oz) = (o.y, o.z);
        let inv_o = divss(1.0, sqrtss(addss(mulss(oz, oz), addss(ox_sq, mulss(v7x, v7x)))));
        let new_x = mulss(o.x, inv_o);
        let new_z = mulss(inv_o, oz);
        let new_y = mulss(inv_o, v7x);
        self.base_orientation.set(Vector3 { x: new_x, y: new_y, z: new_z });
        let prod_x = mulss(new_x, a[0]);
        let dot = addss(mulss(a[2], new_z), addss(prod_x, mulss(a[1], new_y)));
        let c = if dot < -1.0 {
            -1.0
        } else if 1.0 < dot {
            1.0
        } else {
            dot
        };
        mulss(acosf(c), 57.29578) < 2.0
    }

    /// A copy of the second station when the current route's position (its first three floats) is
    /// within 0.0001 of the first station's position. Otherwise a copy of the first station.
    pub fn ferry_other_station_information(&self) -> FerryStationInformation {
        let cur = self.current_station.borrow().position_and_direction;
        let first = self.first_station.borrow().position_and_direction;
        let close = |i: usize| {
            let d = subss(f32::from_bits(cur[i]), f32::from_bits(first[i]));
            (if d < 0.0 { -d } else { d }) < 0.0001
        };
        if close(0) && close(1) && close(2) {
            self.second_station.borrow().clone()
        } else {
            self.first_station.borrow().clone()
        }
    }

    /// True when the cell containing the position is inside the city and its max surface level
    /// is above sea level.
    /// The cell is set from the position before use, and starts at 0.
    pub fn on_land_with(&self, env: &dyn WatercraftEnv) -> bool {
        let p = self.position.get();
        let (mut cx, mut cz) = (0, 0);
        env.position_to_cell(p[0], p[2], &mut cx, &mut cz);
        if env.cell_is_in_bounds(cx, cz) {
            let alt = env.max_surface_level(cx.cast_unsigned(), cz.cast_unsigned());
            if alt > env.sea_level() {
                return true;
            }
        }
        false
    }

    /// Returns false once the crash time reaches the limit `drive_param(0x534)`.
    /// In the first half, while `still_moving` is set: if the facing makes more than `drive_param(0x544)`
    /// with the terrain normal (arccos), the speed is scaled by `drive_param(0x53c)`. The boat pitches
    /// (`movement_pitch`) and moves `dt * speed * a step factor` along its facing, when the new spot
    /// is in the city and within a set distance of its height (max surface level), aligned to the
    /// pitched terrain normal. Any failure clears `still_moving`.
    /// Before the limit: the roll value eases toward `time / drive_param(0x534) * k`, where k is
    /// `drive_param(0x540)`, or 2.5 times that when stopped or past half time.
    /// While under `drive_param(0x540)`, the boat rolls by -0.5 * roll value around its heading
    /// and yaws by -0.5 times the step around +y. Returns true.
    pub fn crash_sequence_run_aground_with(&self, env: &dyn WatercraftEnv, dt: f32) -> bool {
        let crash_t = self.crash_time.get();
        let time_limit = self.drive_param(0x534);
        if crash_t >= time_limit {
            return false;
        }
        let half_limit = mulss(0.5, time_limit);
        if half_limit > crash_t && self.still_moving.get() != 0 {
            let f = self.facing.get();
            let mut n = Vector3::default();
            let p = self.position.get();
            env.lerped_normal(p[0], p[2], &mut n);
            let sq1 = sqrtss(addss(addss(mulss(f[1], f[1]), mulss(f[0], f[0])), mulss(f[2], f[2])));
            let sq2 = sqrtss(addss(addss(mulss(n.y, n.y), mulss(n.x, n.x)), mulss(n.z, n.z)));
            let inv1 = divss(1.0, sq1);
            let inv2 = divss(1.0, sq2);
            let (fx, fy, fz) = (mulss(inv1, f[0]), mulss(inv1, f[1]), mulss(f[2], inv1));
            let (nx, ny, nz) = (mulss(inv2, n.x), mulss(inv2, n.y), mulss(n.z, inv2));
            let dot = subss(subss(-mulss(ny, fy), mulss(nx, fx)), mulss(fz, nz));
            if acosf(dot) > self.drive_param(0x544) && self.run_aground_move(env, dt) {
                // The move went through: `still_moving` stays set.
            } else {
                self.still_moving.set(0);
            }
        }
        let crash_t2 = self.crash_time.get();
        let time_limit2 = self.drive_param(0x534);
        if !(time_limit2 > crash_t2) {
            return false;
        }
        let time_frac = divss(crash_t2, time_limit2);
        let half_limit2 = mulss(time_limit2, 0.5);
        let angle_prev = self.crash_angle.get();
        let k_roll = self.drive_param(0x540);
        let k_roll_stop = mulss(2.5, k_roll);
        let k_roll_moving = if self.still_moving.get() != 0 { k_roll } else { k_roll_stop };
        let k_roll_sel = if crash_t2 < half_limit2 { k_roll_moving } else { k_roll_stop };
        let roll_delta = subss(mulss(time_frac, k_roll_sel), angle_prev);
        let angle_next = addss(angle_prev, roll_delta);
        self.crash_angle.set(angle_next);
        if !(k_roll > angle_next) {
            return false;
        }
        let mut l256 = identity_transform();
        env.get_transform(&mut l256);
        let face = self.facing.get();
        let mut nrm = Vector3::default();
        let p = self.position.get();
        env.lerped_normal(p[0], p[2], &mut nrm);
        let half_angle = mulss(self.crash_angle.get(), -0.5);
        let h = normalized(self.prev_facing.get());
        let (s, c) = sincosf(half_angle);
        let m = quat_matrix(mulss(h[0], s), mulss(h[1], s), mulss(h[2], s), c);
        let nv = [nrm.x, nrm.y, nrm.z];
        let up = normalized([mat_row(&m, 0, nv), mat_row(&m, 1, nv), mat_row(&m, 2, nv)]);
        let (s2, c2) = sincosf(mulss(roll_delta, -0.5));
        let y0 = mulss(0.0, s2);
        let m2 = quat_matrix(y0, s2, y0, c2);
        let nf = normalized([mat_row(&m2, 0, face), mat_row(&m2, 1, face), mat_row(&m2, 2, face)]);
        let p = self.position.get();
        l256.trans_scale[0] = p[0];
        l256.trans_scale[1] = p[1];
        l256.trans_scale[2] = p[2];
        basis_into(up, normalized(nf), &mut l256);
        l256.flags |= 5;
        l256.generation = l256.generation.wrapping_add(2);
        env.set_transform(&l256);
        self.facing.set(nf);
        self.base_orientation.set(Vector3 { x: nf[0], y: nf[1], z: nf[2] });
        env.finish_move(true, true);
        env.update_effects();
        env.update_lighting();
        true
    }

    /// The move of the aground crash's first half. Returns false where the move clears
    /// `still_moving`.
    fn run_aground_move(&self, env: &dyn WatercraftEnv, dt: f32) -> bool {
        self.speed.set(mulss(self.drive_param(0x53c), self.speed.get()));
        let mut l256 = identity_transform();
        movement_pitch_with(
            self.speed.get(),
            self.turn_rate.get(),
            self.drive_param(0x4fc),
            self.drive_param(0x52c),
            self.drive_param(0x530),
            self.facing.get(),
            &mut l256,
        );
        let mut l120 = Vector3::default();
        let p = self.position.get();
        env.lerped_normal(p[0], p[2], &mut l120);
        let m = [
            [l256.rot.rows[0].x, l256.rot.rows[0].y, l256.rot.rows[0].z],
            [l256.rot.rows[1].x, l256.rot.rows[1].y, l256.rot.rows[1].z],
            [l256.rot.rows[2].x, l256.rot.rows[2].y, l256.rot.rows[2].z],
        ];
        let nv = [l120.x, l120.y, l120.z];
        let up = [mat_row(&m, 0, nv), mat_row(&m, 1, nv), mat_row(&m, 2, nv)];
        let step = mulss(mulss(dt, self.speed.get()), self.drive_param(0x4f0));
        let f = self.facing.get();
        let new_x = addss(mulss(f[0], step), p[0]);
        let new_z = addss(mulss(step, f[2]), p[2]);
        if !env.location_is_in_bounds(new_x, new_z) {
            return false;
        }
        let (mut cx, mut cz) = (-1, -1);
        env.position_to_cell(new_x, new_z, &mut cx, &mut cz);
        let surface = env.max_surface_level(cx.cast_unsigned(), cz.cast_unsigned());
        let d = subss(surface, p[1]).abs();
        if !(self.drive_param(0x548) > d) {
            return false;
        }
        let mut l200 = identity_transform();
        env.get_transform(&mut l200);
        l200.trans_scale[0] = new_x;
        l200.trans_scale[1] = surface;
        l200.trans_scale[2] = new_z;
        basis_into(up, normalized(self.facing.get()), &mut l200);
        l200.flags |= 5;
        l200.generation = l200.generation.wrapping_add(2);
        env.set_transform(&l200);
        self.prev_position.set(self.position.get());
        self.position.set([new_x, surface, new_z]);
        let f = self.facing.get();
        self.base_orientation.set(Vector3 { x: f[0], y: f[1], z: f[2] });
        env.finish_move(true, true);
        env.update_effects();
        env.update_lighting();
        true
    }

    /// `crash_angle` is time divided by one duration value and multiplied by another (written as `x - a + a`). Past that second value, returns false.
    /// Otherwise the transform tilts. Up is +y rolled by ±0.5 * `crash_angle` around the heading
    /// (sign from a separate flag). Facing is the heading pitched by ±0.5 * `crash_angle` (sign from
    /// a second flag) around heading cross +y. The facing turns with it.
    /// Past 0.6 of the second value the boat sinks below sea level, in both the transform and position
    /// heights. Then sets the transform, sets `base_orientation` to the facing, calls `finish_move(1, 1)`,
    /// `update_effects` and `update_lighting`, and returns true.
    pub fn crash_sequence_sink_with(&self, env: &dyn WatercraftEnv) -> bool {
        let hd = self.prev_facing.get();
        let y_zero = mulss(hd[1], 0.0);
        let (hx, hz) = (hd[0], hd[2]);
        let mut l184 = identity_transform();
        env.get_transform(&mut l184);
        let time = self.crash_time.get();
        let angle = self.crash_angle.get();
        let ratio = divss(time, self.drive_param(0x534));
        let limit = self.drive_param(0x538);
        let next_angle = addss(subss(mulss(ratio, limit), angle), angle);
        self.crash_angle.set(next_angle);
        if !(limit > next_angle) {
            return false;
        }
        let z_zero = mulss(hz, 0.0);
        let x_zero = mulss(0.0, hx);
        let roll_sign: f32 = if self.pitch_flag_449.get() == 0 { 0.5 } else { -0.5 };
        let roll_angle = mulss(roll_sign, next_angle);
        let h = self.prev_facing.get();
        let hn = normalized(h);
        let (s, c) = sincosf(roll_angle);
        let m = quat_matrix(mulss(hn[0], s), mulss(hn[1], s), mulss(hn[2], s), c);
        let up = normalized([
            mat_row(&m, 0, [0.0, 1.0, 0.0]),
            mat_row(&m, 1, [0.0, 1.0, 0.0]),
            mat_row(&m, 2, [0.0, 1.0, 0.0]),
        ]);
        let axis = [subss(y_zero, hz), subss(z_zero, x_zero), subss(hx, y_zero)];
        let pitch_sign: f32 = if self.pitch_flag_448.get() == 0 { -0.5 } else { 0.5 };
        let pitch_angle = mulss(pitch_sign, next_angle);
        let an = {
            let inv = divss(
                1.0,
                sqrtss(addss(addss(mulss(axis[0], axis[0]), mulss(axis[1], axis[1])), mulss(axis[2], axis[2]))),
            );
            [mulss(axis[0], inv), mulss(axis[1], inv), mulss(inv, axis[2])]
        };
        let (s2, c2) = sincosf(pitch_angle);
        let m2 = quat_matrix(mulss(an[0], s2), mulss(an[1], s2), mulss(an[2], s2), c2);
        let fwd = normalized(normalized([mat_row(&m2, 0, h), mat_row(&m2, 1, h), mat_row(&m2, 2, h)]));
        basis_into(up, fwd, &mut l184);
        l184.flags |= 4;
        l184.generation = l184.generation.wrapping_add(1);
        let m3 = [
            [l184.rot.rows[0].x, l184.rot.rows[0].y, l184.rot.rows[0].z],
            [l184.rot.rows[1].x, l184.rot.rows[1].y, l184.rot.rows[1].z],
            [l184.rot.rows[2].x, l184.rot.rows[2].y, l184.rot.rows[2].z],
        ];
        let face = self.facing.get();
        let nf = normalized([mat_row(&m3, 0, face), mat_row(&m3, 1, face), mat_row(&m3, 2, face)]);
        let sink_threshold = mulss(limit, 0.6);
        self.facing.set(nf);
        if next_angle > sink_threshold {
            let p = self.position.get();
            let sea1 = env.sea_level();
            let alt = env.altitude(p[0], p[2]);
            let sink_amount = mulss(subss(sea1, alt), 0.5);
            let sink = if 0.0 <= sink_amount { 0.0 } else { sink_amount };
            let sea2 = env.sea_level();
            let drop = mulss(self.drive_param(0x538), 0.6);
            let level = mulss(divss(subss(self.crash_angle.get(), drop), drop), sink);
            let ty = subss(sea2, level);
            let sea3 = env.sea_level();
            let q = mulss(ratio, sink);
            l184.trans_scale[1] = ty;
            l184.flags |= 1;
            l184.generation = l184.generation.wrapping_add(1);
            let y = subss(sea3, q);
            self.prev_position.set(p);
            self.position.set([p[0], y, p[2]]);
        }
        env.set_transform(&l184);
        self.base_orientation.set(Vector3 { x: nf[0], y: nf[1], z: nf[2] });
        env.finish_move(true, true);
        env.update_effects();
        env.update_lighting();
        true
    }

    /// Fills the travel points (`travel_points`) up to 10, extending from the last one. When empty,
    /// starts from the position's cell and `assist_pick_initial_dir`. Returns true when the start is
    /// outside the city or nothing is left to add.
    /// Each step takes the neighbor route (reaching its end sets state 73), the ferry route, skipping the
    /// cells already taken once and counting them, or, when roaming, the first of the 8
    /// `assist_pick_new_dir` directions that is not back, not blocked at the last point, navigable for the
    /// draft (3 for the first group, else 1 plus the second group's value) and free of other boats
    /// (`collision_detection` with a zero vector and the draft as radius).
    /// On the first pass a failed direction backtracks instead. 5 points are dropped (3 when there are 4
    /// or 5, and all when there are 3 or fewer), the new last point gets its direction blocked, and the
    /// pass continues. A step that adds nothing on the first pass returns false.
    /// After a backtrack the whole fill starts again, at most 15 times.
    pub fn engine_ai_pick_location_with(&self, env: &dyn WatercraftEnv) -> bool {
        let mut new_dir: i32 = -1;
        let mut outer: u32 = 0;
        loop {
            let (mut cx, mut cz, mut cur_dir);
            let len = self.travel_points.borrow().len;
            if len == 0 {
                cur_dir = self.assist_pick_initial_dir();
                let p = self.base_position.get();
                cx = 0;
                cz = 0;
                env.position_to_cell(p.x, p.z, &mut cx, &mut cz);
            } else {
                let last = self.travel_points.borrow().raw(len - 1);
                cx = last.x;
                cur_dir = last.dir;
                cz = last.z;
            }
            if cx < 0 || cx >= env.cell_count_x() || cz < 0 || cz >= env.cell_count_z() {
                return true;
            }
            let count = 10i32.wrapping_sub((len.trunc::<u32>()).cast_signed());
            if count <= 0 {
                return true;
            }
            let mut first_pass = true;
            let mut i = 0;
            loop {
                if self.has_neighbor_route.get() != 0 {
                    let mut d = UncompressedData::default();
                    let ok = {
                        let route = self.neighbor_route.borrow();
                        self.neighbor_route_reader.borrow_mut().get_next(&route, &mut d)
                    };
                    if ok {
                        self.travel_points.borrow_mut().push_back(TravelPoint {
                            x: i32::from(d.x),
                            z: i32::from(d.z),
                            flags: 0,
                            dir: -1,
                        });
                    } else {
                        env.push_state(73);
                    }
                } else {
                    let added = if self.current_station.borrow().queueing_or_docking == 0 {
                        self.ai_step(env, &mut cx, &mut cz, &mut cur_dir, &mut new_dir, &mut first_pass)
                    } else {
                        self.ferry_step()
                    };
                    if first_pass && !added {
                        return false;
                    }
                }
                i += 1;
                if i >= count {
                    break;
                }
            }
            if outer > 13 || first_pass {
                return true;
            }
            outer += 1;
        }
    }

    /// One roaming step. Returns whether a point was added. A backtrack adds none and ends the first pass.
    fn ai_step(
        &self,
        env: &dyn WatercraftEnv,
        cx: &mut i32,
        cz: &mut i32,
        cur_dir: &mut i32,
        new_dir: &mut i32,
        first_pass: &mut bool,
    ) -> bool {
        let draft = if env.is_occupant_group(0x4414) { 3 } else { i32::from(env.is_occupant_group(0x4413)) + 1 };
        let radius = draft.to_f32_lossy();
        let mut attempt = -1;
        loop {
            attempt += 1;
            Watercraft::assist_pick_new_dir(attempt, *cur_dir, new_dir);
            let nd = *new_dir;
            let mut skip = *cur_dir == nd.wrapping_add(4) % 8;
            if !skip {
                let tp = self.travel_points.borrow();
                if tp.len != 0 && tp.raw(tp.len - 1).flags & (1u32 << (nd.cast_unsigned() & 31)).trunc::<u8>() != 0 {
                    skip = true;
                }
            }
            if !skip {
                let (mut nx, mut nz) = (*cx, *cz);
                Watercraft::assist_dir_into_cell(nd, &mut nx, &mut nz);
                if env.is_navigable(nx, nz, draft) && !env.collision_detection(Vector3::default(), radius) {
                    *cx = nx;
                    *cz = nz;
                    self.travel_points.borrow_mut().push_back(TravelPoint { x: nx, z: nz, flags: 0, dir: nd });
                    *cur_dir = nd;
                    return true;
                }
                if *first_pass {
                    let mut tp = self.travel_points.borrow_mut();
                    let n = tp.len;
                    let k = if n > 5 {
                        5
                    } else if n > 3 {
                        3
                    } else {
                        n
                    };
                    tp.len = n - k;
                    if k != n && tp.len != 0 {
                        let i = tp.len - 1;
                        let last = &mut tp.buf[i];
                        last.flags |= (1u32 << (last.dir.cast_unsigned() & 31)).trunc::<u8>();
                        *cx = last.x;
                        *cz = last.z;
                    }
                    *first_pass = false;
                    return false;
                }
            }
            if attempt >= 7 {
                return false;
            }
        }
    }

    /// One ferry step. The first time, skips the cells already taken. The next route cell becomes a point,
    /// and the count of cells taken goes up.
    /// Without one, returns whether there are any points at all.
    fn ferry_step(&self) -> bool {
        let skip = {
            let mut cur = self.current_station.borrow_mut();
            if cur.route_skipped == 0 {
                cur.route_skipped = 1;
                cur.route_cells_taken
            } else {
                0
            }
        };
        if skip > 0 {
            let mut k = 0;
            loop {
                let mut d = UncompressedData::default();
                let route = self.current_station.borrow().route.clone();
                self.route_reader.borrow_mut().get_next(&route, &mut d);
                k += 1;
                if k >= self.current_station.borrow().route_cells_taken {
                    break;
                }
            }
        }
        let mut d = UncompressedData::default();
        let ok = {
            let cur = self.current_station.borrow();
            self.route_reader.borrow_mut().get_next(&cur.route, &mut d)
        };
        if !ok {
            return self.travel_points.borrow().len != 0;
        }
        self.travel_points.borrow_mut().push_back(TravelPoint {
            x: i32::from(d.x),
            z: i32::from(d.z),
            flags: 0,
            dir: -1,
        });
        self.current_station.borrow_mut().route_cells_taken += 1;
        true
    }
}

// Covers the AI boat motion, position update (with its turning, straight and rotation parts), and collisions (`engine_detect_collision`, `engine_movement_possible`, boat size and the crash helpers).
// What they ask of the world and of this boat's slots goes through `WatercraftMotionEnv`, which is layered over `WatercraftEnv`, in call order. The other boat in a collision is passed to a callback as another env. The tests in tests_engine_motion_and_crash answer with fakes.

thread_local! {
    /// When set, `engine_detect_collision` skips boat-to-boat collisions and checks only inanimate objects.
    pub static AI_TEST_ENABLED: Cell<bool> = const { Cell::new(false) };
}

/// Sign table indexed by whether the cross product is negative (0 gives 1.0, 1 gives -1.0), for the AI boat motion.
const AI_TURN_SIGNS: [f32; 2] = [1.0, -1.0];

/// What the R-O0-05c functions ask beyond `WatercraftEnv`.
pub trait WatercraftMotionEnv: WatercraftEnv {
    /// The boat's members.
    fn wc(&self) -> WcView<'_>;
    /// Flag bytes: the first one, the one turning toward the next leg, and `exploding`, set when
    /// the boat collided while driven.
    fn flags430(&self) -> [&Cell<u8>; 3];
    /// The automaton's MoveTo(pos, dir).
    fn move_to(&self, pos: [f32; 3], dir: [f32; 3]);
    /// The automaton's `CheckAutomataFlag`.
    fn check_automata_flag(&self, automata_flag: u32) -> bool;
    /// The automaton's `GetBehavior`.
    fn get_behavior(&self) -> u32;
    /// The automaton's `FindState` (the result is not used).
    fn find_state(&self, state: u32);
    /// The automaton's PushState(state, null, f, b, 0, 0, null).
    fn push_state_with(&self, state: u32, f: f32, b: bool);
    /// The automaton's `SendCallbackMessage`.
    fn send_callback_message(&self, event: u32, event_data: u32);
    fn out_of_bounds(&self) -> bool;
    fn crash_set_state_internal(&self, state: i32, force: bool);
    fn engine_ai_pick_location(&self) -> bool;
    /// `SL::spCity` `CellCenterToPosition`.
    fn cell_center_to_position(&self, x: i32, z: i32, fx: &mut f32, fz: &mut f32);
    /// The occupant subobject; this asks it for its bounding city cells.
    fn bounding_city_cells(&self, r: &mut GridRect<i32>);
    /// `SL::spCity` `GetLotManager`, then its slot 5 GetLot(x, z, false) is not null.
    fn lot_at(&self, x: i32, z: i32) -> bool;
    /// `SL::spSurfaceWater` `HasDraftClearance`.
    fn has_draft_clearance(&self, x: i32, z: i32) -> bool;
    fn ai_test_enabled(&self) -> bool;
    /// `SL::AEMS()` EndSound(ev).
    fn aems_end_sound(&self, ev: u32);
    /// `SL::AEMS()` StartSound(ev).
    fn aems_start_sound(&self, ev: u32);
    /// Fetches the city's watercraft manager and runs collision detection for `this` and `v` within `radius`. The closure `f` runs on the boat found, and is skipped when there is none.
    fn collision_boat(
        &self,
        v: Vector3,
        radius: f32,
        f: &mut dyn FnMut(&dyn WatercraftMotionEnv) -> Option<bool>,
    ) -> Option<bool>;
}

impl WatercraftMotionEnv for LiveWatercraftEnv<'_> {
    fn wc(&self) -> WcView<'_> {
        self.this.watercraft().view()
    }
    fn flags430(&self) -> [&Cell<u8>; 3] {
        let w = self.this.watercraft();
        [&w.flag_430, &w.turning_to_next_leg, &w.exploding]
    }
    fn move_to(&self, pos: [f32; 3], dir: [f32; 3]) {
        self.this.move_to(Some(&pos), Some(&dir));
    }
    framework::delegate! { to self.this;
        fn check_automata_flag(&self, automata_flag: u32) -> bool;
        fn get_behavior(&self) -> u32;
    }
    fn find_state(&self, state: u32) {
        self.this.find_state(state);
    }
    fn push_state_with(&self, state: u32, f: f32, b: bool) {
        self.this.push_state(state, None, f, b, 0, 0, None);
    }
    fn send_callback_message(&self, event: u32, event_data: u32) {
        self.this.send_callback_msg(event, event_data);
    }
    fn out_of_bounds(&self) -> bool {
        Watercraft::out_of_bounds(self.this)
    }
    fn crash_set_state_internal(&self, state: i32, force: bool) {
        Watercraft::crash_set_state_internal(self.this, state, force);
    }
    fn engine_ai_pick_location(&self) -> bool {
        Watercraft::engine_ai_pick_location(self.this)
    }
    fn cell_center_to_position(&self, x: i32, z: i32, fx: &mut f32, fz: &mut f32) {
        city().cell_center_to_position(x, z, fx, fz);
    }
    fn bounding_city_cells(&self, r: &mut GridRect<i32>) {
        self.this.as_occupant().expect("cSC4Watercraft+0x8").get_bounding_city_cells(r);
    }
    fn lot_at(&self, x: i32, z: i32) -> bool {
        city().get_lot_manager().expect("cSC4City::GetLotManager (not tested)").get_lot(x, z, false).is_some()
    }
    fn has_draft_clearance(&self, x: i32, z: i32) -> bool {
        ctx().surface_water().has_draft_clearance(x, z)
    }
    fn ai_test_enabled(&self) -> bool {
        AI_TEST_ENABLED.with(std::cell::Cell::get)
    }
    /// Ends the sound for event `ev` through the audio event manager.
    fn aems_end_sound(&self, ev: u32) {
        ::av_lib::sl_accessor::aems()
            .expect("SL::AEMS() null: the original crashes")
            .end_sound(AEMSEvents_AEMSEventType(ev));
    }
    /// Starts the sound for event `ev` through the audio event manager.
    fn aems_start_sound(&self, ev: u32) {
        ::av_lib::sl_accessor::aems()
            .expect("SL::AEMS() null: the original crashes")
            .start_sound(AEMSEvents_AEMSEventType(ev));
    }
    fn collision_boat(
        &self,
        v: Vector3,
        radius: f32,
        f: &mut dyn FnMut(&dyn WatercraftMotionEnv) -> Option<bool>,
    ) -> Option<bool> {
        let m = city().get_watercraft_manager().expect("cSC4City::GetWatercraftManager (not tested)");
        let o = watercraft_manager_collision_detection(&m, self.this, v, radius)?;
        f(&LiveWatercraftEnv { this: &*o })
    }
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

/// The yaw `Engine_AIBoatMotion` applies to the orientation `o` (sin `s`, cos `c` around +y), with
/// the zero terms of the inlined quaternion product kept (they turn an infinity into NaN).
fn ai_yaw(o: Vector3, s: f32, c: f32) -> Vector3 {
    let c_zero = mulss(c, 0.0);
    let s_zero = mulss(s, 0.0);
    let mxx = subss(c, s_zero);
    let mxy = subss(c_zero, s_zero);
    let mzx = subss(c_zero, s);
    let sum_s = addss(s, c_zero);
    let sum_c = addss(c_zero, s_zero);
    let mzz = addss(s_zero, c);
    let oy_zero = mulss(o.y, 0.0);
    Vector3 {
        x: addss(addss(mulss(mxx, o.x), oy_zero), mulss(sum_s, o.z)),
        y: addss(addss(mulss(mxy, o.x), o.y), mulss(sum_c, o.z)),
        z: addss(addss(mulss(mzx, o.x), oy_zero), mulss(mzz, o.z)),
    }
}

/// `v` is the position moved by `dt * speed * speed factor` along the facing, flattened to the xz plane. It is also the transform's translation.
pub fn movement_position_straight_with(w: &WcView, dt: f32, t: &mut Transform, v: &mut Vector3) {
    let f = w.facing.get();
    let (fx, fz) = (f[0], f[2]);
    let inv_len = divss(1.0, sqrtss(addss(addss(mulss(fx, fx), 0.0), mulss(fz, fz))));
    let (dir_x, dir_y, dir_z) = (mulss(fx, inv_len), mulss(0.0, inv_len), mulss(inv_len, fz));
    let step = mulss(mulss(dt, w.speed.get()), w.drive_param(0x4f0));
    let p = w.position.get();
    v.x = addss(mulss(dir_x, step), p[0]);
    v.y = addss(mulss(dir_y, step), p[1]);
    v.z = addss(mulss(step, dir_z), p[2]);
    t.trans_scale[0] = v.x;
    t.trans_scale[1] = v.y;
    t.trans_scale[2] = v.z;
    t.flags |= 1;
    t.generation = t.generation.wrapping_add(1);
}

/// The boat turns on a circle. The radius is `((1 - |turn|/max) + |speed|/max + 0.5)` times the forward or backward radius factor. The center lies beside the boat, to the right or left by the sign of the turn rate, at sea level (`GetSeaLevel`).
/// `d` (identity when its flag is set) is rotated about +y by the arc `dt * speed * speed factor / radius`. `v` becomes the center plus the rotated radius, and the translation of `t`. A vertical move over 1e-5 asks `GetSeaLevel` again, ignoring the answer.
pub fn movement_position_turning_with(
    e: &dyn WatercraftMotionEnv,
    dt: f32,
    t: &mut Transform,
    v: &mut Vector3,
    d: &mut Transform,
) {
    let w = e.wc();
    let f = w.facing.get();
    let fz = f[2];
    let fy0 = mulss(f[1], 0.0);
    let rx = subss(fz, fy0);
    let spd = w.speed.get();
    let fx0 = mulss(f[0], 0.0);
    let ax = subss(fy0, f[0]);
    let bx = subss(f[0], fy0);
    let bz = subss(fy0, fz);
    let z0 = mulss(fz, 0.0);
    let dx = subss(fx0, z0);
    let dz = subss(z0, fx0);
    let inv_a = divss(1.0, sqrtss(addss(addss(mulss(rx, rx), mulss(dx, dx)), mulss(ax, ax))));
    let nx_a = mulss(ax, inv_a);
    let len_b = sqrtss(addss(addss(mulss(bz, bz), mulss(dz, dz)), mulss(bx, bx)));
    let inv_b = divss(1.0, len_b);
    let nx_b = mulss(bx, inv_b);
    let arc_step = mulss(mulss(dt, spd), w.drive_param(0x4f0));
    let (p, speed_ratio, turn_ratio) = if spd > 0.0 {
        (w.drive_param(0x50c), divss(spd, w.drive_param(0x4fc)), divss(w.turn_rate.get().abs(), w.drive_param(0x504)))
    } else {
        (
            w.drive_param(0x510),
            divss(spd.abs(), w.drive_param(0x4f8).abs()),
            divss(w.turn_rate.get().abs(), w.drive_param(0x500).abs()),
        )
    };
    let half_ratio = addss(speed_ratio, 0.5);
    let radius = mulss(addss(subss(1.0, turn_ratio), half_ratio), p);
    let pos = w.position.get();
    let sea = e.sea_level();
    let turn = w.turn_rate.get();
    let nz_sel = if 0.0 < turn { nx_a } else { nx_b };
    let tdir = if turn > 0.0 { mulss(rx, inv_a) } else { mulss(bz, inv_b) };
    let cen_x = addss(pos[0], mulss(tdir, radius));
    let cen_z = addss(pos[2], mulss(nz_sel, radius));
    let rx_c = subss(pos[0], cen_x);
    let ry_c = subss(pos[1], sea);
    let rz_c = subss(pos[2], cen_z);
    let inv_r = divss(1.0, sqrtss(addss(addss(mulss(rx_c, rx_c), mulss(ry_c, ry_c)), mulss(rz_c, rz_c))));
    let (ux, uy, uz) = (mulss(rx_c, inv_r), mulss(ry_c, inv_r), mulss(inv_r, rz_c));
    let arc = divss(arc_step, radius);
    let signed_arc = if 0.0 < turn { arc } else { -arc };
    if d.flags != 0 {
        d.rot.rows[0] = Vector3 { x: 1.0, y: 0.0, z: 0.0 };
        d.rot.rows[1] = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
        d.rot.rows[2] = Vector3 { x: 0.0, y: 0.0, z: 1.0 };
        d.trans_scale = [0.0, 0.0, 0.0, 1.0];
        d.flags = 0;
        d.generation = d.generation.wrapping_add(1);
    }
    let r = d.rot.rows;
    let (m00, m01, m02) = (r[0].x, r[0].y, r[0].z);
    let (m10, m11, m12) = (r[1].x, r[1].y, r[1].z);
    let (m20, m21, m22) = (r[2].x, r[2].y, r[2].z);
    let tscale = d.trans_scale[3];
    let generation = d.generation;
    let (s, c) = sincosf(signed_arc);
    let cos_a = subss(mulss(c, m00), mulss(s, m02));
    let sin_a = subss(mulss(c, m10), mulss(s, m12));
    let rxx = subss(mulss(c, m20), mulss(m22, s));
    let rxy = mulss(m02, c);
    let rxz = addss(mulss(c, m12), mulss(m10, s));
    let ryx = addss(rxy, mulss(m00, s));
    d.rot.rows[0].x = cos_a;
    d.rot.rows[1].x = sin_a;
    d.rot.rows[2].x = rxx;
    let ryy = mulss(rxx, ux);
    let ryz = mulss(m20, s);
    let rzx = mulss(c, m22);
    let rzy = addss(mulss(uy, m21), ryy);
    let rzz = addss(rzx, ryz);
    let nxx = addss(mulss(cos_a, ux), mulss(m01, uy));
    let nxy = addss(mulss(sin_a, ux), mulss(m11, uy));
    d.rot.rows[0].z = ryx;
    d.rot.rows[1].z = rxz;
    let nxz = addss(mulss(rxz, uz), nxy);
    let nyx = mulss(rzz, uz);
    let nyy = mulss(ryx, uz);
    d.rot.rows[2].z = rzz;
    let nzx = addss(rzy, nyx);
    let nzy = addss(nxx, nyy);
    let nzz = mulss(nxz, tscale);
    let tx = mulss(tscale, nzx);
    let tz = mulss(tscale, nzy);
    let vx = divss(1.0, sqrtss(addss(mulss(tx, tx), addss(mulss(nzz, nzz), mulss(tz, tz)))));
    let (vz, vy, wy) = (mulss(nzz, vx), mulss(tz, vx), mulss(tx, vx));
    let out_x = addss(cen_x, mulss(vy, radius));
    let out_y = addss(sea, mulss(vz, radius));
    let out_z = addss(mulss(wy, radius), cen_z);
    let trans_y = subss(out_z, cen_z);
    d.flags = 4;
    d.generation = generation.wrapping_add(1);
    *v = Vector3 { x: out_x, y: out_y, z: out_z };
    if f64::from(trans_y.abs()) > 1e-5 {
        e.sea_level();
    }
    let pos = w.position.get();
    t.trans_scale[0] = addss(subss(v.x, pos[0]), pos[0]);
    t.trans_scale[1] = addss(subss(v.y, pos[1]), pos[1]);
    t.trans_scale[2] = addss(subss(v.z, pos[2]), pos[2]);
    t.flags |= 1;
    t.generation = t.generation.wrapping_add(1);
}

/// Does nothing at speed 0. Otherwise it pitches, then rolls the facing by `-0.5 * clamp(roll rate * speed, 0, max roll)` around the horizontal axis beside it. The resulting forward vector and the transform's scaled up vector form the new basis. While moving, the translation's y rises by `max roll / 2`.
pub fn movement_rotation_with(w: &WcView, t: &mut Transform) {
    if w.speed.get() == 0.0 {
        return;
    }
    let f = w.facing.get();
    let fy0 = mulss(f[1], 0.0);
    let fz = f[2];
    let ax = subss(f[0], fy0);
    let ay = subss(fy0, fz);
    let az = subss(mulss(fz, 0.0), mulss(f[0], 0.0));
    let p = w.drive_parameters.get();
    movement_pitch_with(
        w.speed.get(),
        w.turn_rate.get(),
        p[(0x4fc - 0x4e0) / 4],
        p[(0x52c - 0x4e0) / 4],
        p[(0x530 - 0x4e0) / 4],
        f,
        t,
    );
    let r = t.rot.rows;
    let ux = addss(addss(mulss(r[0].x, 0.0), r[0].y), mulss(r[0].z, 0.0));
    let uy = addss(addss(mulss(r[1].x, 0.0), r[1].y), mulss(r[1].z, 0.0));
    let uz = addss(addss(mulss(r[2].x, 0.0), r[2].y), mulss(r[2].z, 0.0));
    let sc = t.trans_scale[3];
    let up = normalized([mulss(ux, sc), mulss(uy, sc), mulss(uz, sc)]);
    let spd = w.speed.get();
    let roll_raw = mulss(w.drive_param(0x524), spd);
    let max_roll = w.drive_param(0x528);
    let m = if max_roll < roll_raw { max_roll } else { roll_raw };
    let roll_angle = if roll_raw < 0.0 { -0.0 } else { mulss(m, -0.5) };
    let axis = normalized([ay, az, ax]);
    let (s, c) = sincosf(roll_angle);
    let q = quat_matrix(mulss(axis[0], s), mulss(axis[1], s), mulss(axis[2], s), c);
    let f = w.facing.get();
    let n = normalized([mat_row(&q, 0, f), mat_row(&q, 1, f), mat_row(&q, 2, f)]);
    let mut ty = t.trans_scale[1];
    if spd != 0.0 {
        ty = addss(mulss(max_roll, 0.5), ty);
    }
    basis_into(up, normalized(n), t);
    t.trans_scale[1] = ty;
    t.flags |= 5;
    t.generation = t.generation.wrapping_add(2);
}

/// Clamps the turn rate and the speed to their limits. Turning rotates the facing by the turn's delta and keeps the old facing as the previous one. Going straight, speed 0 only triggers state 16. The old position is kept as the previous position. Unless stopped, the boat rolls and pitches, then pushes the transform, position and facing to the base.
pub fn movement_position_new_with(e: &dyn WatercraftMotionEnv, dt: f32) {
    let w = e.wc();
    let mut l104 = identity_transform();
    e.get_transform(&mut l104);
    let mut l48 = v3(w.position.get());
    let v3_ = w.speed.get();
    let turn = w.turn_rate.get();
    let (p500, p504) = (w.drive_param(0x500), w.drive_param(0x504));
    let clamped_turn = if turn < p500 {
        p500
    } else if p504 < turn {
        p504
    } else {
        turn
    };
    w.turn_rate.set(clamped_turn);
    let min_speed = w.drive_param(0x4f8);
    let p4fc = w.drive_param(0x4fc);
    let capped_speed = if p4fc < v3_ { p4fc } else { v3_ };
    let speed = if v3_ < min_speed { min_speed } else { capped_speed };
    w.speed.set(speed);
    if clamped_turn != 0.0 && speed != 0.0 {
        let mut l160 = identity_transform();
        movement_position_turning_with(e, dt, &mut l104, &mut l48, &mut l160);
        let f = w.facing.get();
        w.prev_facing.set(f);
        let r = l160.rot.rows;
        let m = [[r[0].x, r[0].y, r[0].z], [r[1].x, r[1].y, r[1].z], [r[2].x, r[2].y, r[2].z]];
        w.facing.set(normalized([mat_row(&m, 0, f), mat_row(&m, 1, f), mat_row(&m, 2, f)]));
    } else if speed == 0.0 {
        e.find_state(16);
    } else {
        movement_position_straight_with(&w, dt, &mut l104, &mut l48);
    }
    w.prev_position.set(w.position.get());
    w.position.set([l48.x, l48.y, l48.z]);
    if w.speed.get() != 0.0 || w.turn_rate.get() != 0.0 {
        movement_rotation_with(&w, &mut l104);
    }
    e.set_transform(&l104);
    w.base_position.set(v3(w.position.get()));
    w.base_orientation.set(v3(w.facing.get()));
    e.finish_move(true, true);
    e.update_effects();
    e.update_lighting();
}

/// False if the automaton flag 1 is set, the position is out of bounds (after pushing state 72), or the behavior is 70 or 71.
pub fn engine_movement_possible_with(e: &dyn WatercraftMotionEnv) -> bool {
    if e.check_automata_flag(1) {
        return false;
    }
    if e.out_of_bounds() {
        e.push_state(72);
        return false;
    }
    if e.get_behavior() == 70 {
        return false;
    }
    e.get_behavior() != 71
}

/// Returns 3 for occupant group 0x4414, 2 for 0x4413, and 1 otherwise.
pub fn boat_size_with(e: &dyn WatercraftEnv) -> i32 {
    if e.is_occupant_group(0x4414) {
        return 3;
    }
    i32::from(e.is_occupant_group(0x4413)) + 1
}

/// Reverts the position to the previous position, writing it into the transform and the base.
pub fn crash_regress_to_previous_location_with(e: &dyn WatercraftMotionEnv) {
    let w = e.wc();
    w.position.set(w.prev_position.get());
    let mut t = identity_transform();
    e.get_transform(&mut t);
    let p = w.position.get();
    t.trans_scale[0] = p[0];
    t.trans_scale[1] = p[1];
    t.trans_scale[2] = p[2];
    t.flags |= 1;
    t.generation = t.generation.wrapping_add(1);
    e.set_transform(&t);
    w.base_position.set(v3(p));
    e.finish_move(true, true);
    e.update_effects();
    e.update_lighting();
}

/// The octant of the base orientation's xz components decides how the two corner flags map onto the two pitch flags.
pub fn crash_pitch_determination_with(w: &WcView, corner_a: bool, corner_b: bool) {
    let o = w.base_orientation.get();
    let (ox, oz) = (o.x, o.z);
    let neg = u8::from(oz < 0.0);
    let octant: u8 = if ox.abs() > oz.abs() {
        if ox > 0.0 { 1 - neg } else { 3 - neg }
    } else if ox > 0.0 {
        5 - neg
    } else {
        neg ^ 7
    };
    let (corner_a, corner_b) = (u8::from(corner_a), u8::from(corner_b));
    let (f448, f449) = match octant & 7 {
        2 | 3 => (corner_b ^ 1, corner_a),
        5 | 7 => (u8::from(corner_a != 0), corner_b),
        4 | 6 => (u8::from(corner_a == 0), corner_b ^ 1),
        _ => (corner_b, corner_a ^ 1),
    };
    w.pitch_flag_448.set(f448);
    w.pitch_flag_449.set(f449);
}

/// Checks the occupant's four corner cells (x1,z1), (x1,z2), (x2,z1), (x2,z2) in order. The first corner with a lot, or unless the flag is set the first one that is not navigable, sets the pitch flags for that corner, and the function returns true. If no corner matches, it returns false.
pub fn crash_inanimate_collision_detection_with(e: &dyn WatercraftMotionEnv) -> bool {
    let mut r = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
    e.bounding_city_cells(&mut r);
    let xs = [r.x1, r.x2, r.x2];
    let zs = [r.y2, r.y1, r.y2];
    let mut corner: i32 = -1;
    if e.lot_at(r.x1, r.y1) {
        corner = 0;
    } else {
        for k in 0..3 {
            if e.lot_at(xs[k], zs[k]) {
                corner = k.trunc::<i32>() + 1;
                break;
            }
        }
    }
    if corner == -1 && e.flags430()[0].get() == 0 {
        if e.is_navigable(r.x1, r.y1, 0) {
            for k in 0..3 {
                if !e.is_navigable(xs[k], zs[k], 0) {
                    corner = k.trunc::<i32>() + 1;
                    break;
                }
            }
            if corner == -1 {
                return false;
            }
        } else {
            corner = 0;
        }
    }
    let w = e.wc();
    match corner {
        -1 => return false,
        0 => crash_pitch_determination_with(&w, true, true),
        1 => crash_pitch_determination_with(&w, false, true),
        2 => crash_pitch_determination_with(&w, true, false),
        _ => crash_pitch_determination_with(&w, false, false),
    }
    true
}

/// If all four corner cells have draft clearance, sets state 3. Otherwise sets state 2 (run aground) when the angle between the facing and the terrain normal under the position is over the threshold, and state 3 when it is not. The angle is acos(-(n . f)).
pub fn crash_determine_case_with(e: &dyn WatercraftMotionEnv) {
    let mut r = GridRect::<i32> { x1: 0, y1: 0, x2: 0, y2: 0 };
    e.bounding_city_cells(&mut r);
    let xs = [r.x1, r.x1, r.x2, r.x2];
    let zs = [r.y1, r.y2, r.y1, r.y2];
    let mut any_missing = !e.has_draft_clearance(xs[0], zs[0]);
    for k in 1..4 {
        if !e.has_draft_clearance(xs[k], zs[k]) {
            any_missing = true;
        }
    }
    if !any_missing {
        e.crash_set_state_internal(3, false);
        return;
    }
    let w = e.wc();
    let f = w.facing.get();
    let p = w.position.get();
    let mut n = Vector3::default();
    e.lerped_normal(p[0], p[2], &mut n);
    let s1 = sqrtss(addss(addss(mulss(f[1], f[1]), mulss(f[0], f[0])), mulss(f[2], f[2])));
    let s2 = sqrtss(addss(addss(mulss(n.y, n.y), mulss(n.x, n.x)), mulss(n.z, n.z)));
    let (i1, i2) = (divss(1.0, s1), divss(1.0, s2));
    let (f0, f1, f2) = (mulss(i1, f[0]), mulss(i1, f[1]), mulss(f[2], i1));
    let (n0, n1, n2) = (mulss(i2, n.x), mulss(i2, n.y), mulss(n.z, i2));
    let arg = subss(subss(-mulss(n1, f1), mulss(n0, f0)), mulss(f2, n2));
    let st = if acosf(arg) > w.drive_param(0x544) { 2 } else { 3 };
    e.crash_set_state_internal(st, false);
}

/// The boat-against-boat part of `Engine_DetectCollision` with `o`, the boat `CollisionDetection`
/// found: Some(result) when it decides, None to go on with the inanimate checks.
fn detect_boat_collision(e: &dyn WatercraftMotionEnv, o: &dyn WatercraftMotionEnv) -> Option<bool> {
    let (w, ow) = (e.wc(), o.wc());
    let rel_speed = divss(subss(w.speed.get(), ow.speed.get()).abs(), w.drive_param(0x4fc));
    let thr = if e.get_behavior() == 16 { w.drive_param(0x54c) } else { w.drive_param(0x51c) };
    if rel_speed > thr {
        if e.get_behavior() == 16 {
            e.aems_end_sound(7);
            e.aems_start_sound(7);
        }
        if e.get_behavior() != 16 && o.get_behavior() != 16 {
            if boat_size_with(e) <= boat_size_with(o) {
                e.crash_set_state_internal(3, false);
            }
            if boat_size_with(e) < boat_size_with(o) {
                return Some(true);
            }
            o.crash_set_state_internal(3, false);
            return Some(true);
        }
        let behavior = e.get_behavior();
        let size_e = boat_size_with(e);
        let size_o = boat_size_with(o);
        if behavior == 16 {
            if size_e <= size_o {
                e.flags430()[2].set(1);
                e.send_callback_message(11, 0);
                e.push_state_with(71, w.drive_param(0x534), true);
            }
            if boat_size_with(e) < boat_size_with(o) {
                return Some(true);
            }
        } else {
            if size_e <= size_o {
                e.send_callback_message(11, 0);
                e.push_state_with(71, w.drive_param(0x534), true);
            }
            if boat_size_with(e) < boat_size_with(o) {
                return Some(true);
            }
            o.flags430()[2].set(1);
        }
        o.send_callback_message(11, 0);
        o.push_state_with(71, ow.drive_param(0x534), true);
        return Some(true);
    }
    crash_regress_to_previous_location_with(e);
    let saved_speed = w.speed.get();
    if engine_movement_possible_with(o) {
        ow.speed.set(saved_speed);
    }
    w.speed.set(mulss(w.drive_param(0x554), w.speed.get()));
    None
}

/// Out of bounds: pushes state 72 and returns true. Unless AI test is enabled (outside behavior 16), a boat found by the manager within radius 1 collides when the speed difference over the speed range exceeds the threshold (a higher threshold in behavior 16). The smaller boat, or both, crashes. Under player control (16) the boats get event 11 and push state 71 with a parameter. A slower contact regresses this boat, gives the other boat this speed if it can move, and scales this speed by a factor.
/// Then the inanimate check: a speed hit over its threshold is a crash (determines the case, returns true). A slower hit regresses the boat (returns false).
pub fn engine_detect_collision_with(e: &dyn WatercraftMotionEnv) -> bool {
    if e.out_of_bounds() {
        e.push_state(72);
        return true;
    }
    let boats = e.get_behavior() == 16 || !(e.get_behavior() == 16 || e.ai_test_enabled());
    if boats && let Some(r) = e.collision_boat(Vector3::default(), 1.0, &mut |o| detect_boat_collision(e, o)) {
        return r;
    }
    if !crash_inanimate_collision_detection_with(e) {
        return false;
    }
    let w = e.wc();
    let thr = if e.get_behavior() == 16 { w.drive_param(0x550) } else { w.drive_param(0x520) };
    if divss(w.speed.get().abs(), w.drive_param(0x4fc)) > thr {
        if e.get_behavior() == 16 {
            e.aems_end_sound(7);
            e.aems_start_sound(7);
        }
        crash_determine_case_with(e);
        return true;
    }
    crash_regress_to_previous_location_with(e);
    false
}

/// With 9 or fewer travel points, asks `Engine_AIPickLocation` and zeroes speed and turn. If that fails, nothing more happens. With 3 or more points, steers between the midpoints of the first two legs (cell centers).
/// Within 0.1 of either route end, pushes state 72. Near the first point (under 7) and already facing the second, drops the first point. Otherwise turns toward the first point by at most 0.1 * dt degrees, or toward the second when near (flag set). Failing that, moves toward the first point at 0.0025 * dt at sea level, renormalizes the base orientation and calls `MoveTo`. Finally, speed and turn rate ease toward their wanted values (per second) within their limits.
pub fn engine_ai_boat_motion_with(e: &dyn WatercraftMotionEnv, dt: f32) {
    let w = e.wc();
    let f431 = e.flags430()[1];
    if w.travel_points.borrow().len() <= 9 {
        let r = e.engine_ai_pick_location();
        w.speed.set(0.0);
        w.turn_rate.set(0.0);
        if !r {
            return;
        }
    }
    let n = w.travel_points.borrow().len();
    if n == 0 {
        return;
    }
    let ccp = |i: usize| {
        let p = w.travel_points.borrow().raw(i);
        let (mut fx, mut fz) = (0.0, 0.0);
        e.cell_center_to_position(p.x, p.z, &mut fx, &mut fz);
        (fx, fz)
    };
    ccp(n - 1);
    if n == 1 {
        return;
    }
    // The half steps between consecutive points it computes here are never read.
    let mut i = 0;
    loop {
        ccp(i);
        i += 1;
        ccp(i);
        if w.travel_points.borrow().len() - 1 <= i {
            break;
        }
    }
    if w.travel_points.borrow().len() < 3 {
        return;
    }
    let (x0, z0) = ccp(0);
    let (x1, z1) = ccp(1);
    let (x2, z2) = ccp(2);
    let mx = addss(mulss(subss(x1, x0), 0.5), x0);
    let mz = addss(mulss(subss(z1, z0), 0.5), z0);
    let pos = w.base_position.get();
    let dx = subss(mx, pos.x);
    let dz = subss(mz, pos.z);
    let dist_mid = sqrtss(addss(addss(mulss(dx, dx), 0.0), mulss(dz, dz)));
    let end_route = || {
        w.travel_points.borrow_mut().clear();
        e.push_state(72);
    };
    if 0.1 > dist_mid {
        end_route();
        return;
    }
    let ex = subss(addss(mulss(subss(x2, x1), 0.5), x1), pos.x);
    let ez = subss(addss(mulss(subss(z2, z1), 0.5), z1), pos.z);
    let dist_next = sqrtss(addss(mulss(ez, ez), addss(0.0, mulss(ex, ex))));
    if 0.1 > dist_next {
        end_route();
        return;
    }
    let inv = divss(1.0, dist_next);
    let seg_len = mulss(0.0, inv);
    let (heading, turn_angle) = (mulss(ex, inv), mulss(ez, inv));
    let to12 = Vector3 { x: heading, y: seg_len, z: turn_angle };
    let (mut speed_cur, mut speed_wanted) = (0.0f32, 0.0f32);
    if 7.0 > dist_mid && w.helper_orientation_close_enough(to12) {
        f431.set(0);
        let mut tp = w.travel_points.borrow_mut();
        let len = tp.len;
        tp.buf.copy_within(1..len, 0);
        tp.len = len - 1;
    } else {
        let mut o = w.base_orientation.get();
        let b = o.y.to_bits();
        if b & 0x7f80_0000 == 0x7f80_0000 && b & 0x7f_ffff != 0 {
            o.y = 0.0;
        }
        let inv = divss(1.0, sqrtss(addss(addss(mulss(o.x, o.x), mulss(o.y, o.y)), mulss(o.z, o.z))));
        w.base_orientation.set(Vector3 { x: mulss(o.x, inv), y: mulss(o.y, inv), z: mulss(inv, o.z) });
        let mut turn01 = None;
        if f431.get() == 0 {
            let inv = divss(1.0, dist_mid);
            let step = mulss(0.0, inv);
            let (step_len, speed_step) = (mulss(dx, inv), mulss(dz, inv));
            if !w.helper_orientation_close_enough(Vector3 { x: step_len, y: step, z: speed_step }) {
                turn01 = Some((step, step_len, speed_step));
            }
        }
        if let Some((step, step_len, speed_step)) = turn01 {
            let turn_step = mulss(0.1, dt);
            let o = w.base_orientation.get();
            let arg = addss(mulss(o.z, speed_step), addss(mulss(step, o.y), mulss(o.x, step_len)));
            let deg = mulss(acosf(arg), 57.29578);
            let m = if turn_step < deg { turn_step } else { deg };
            let c = if deg < 0.0 { 0.0 } else { m };
            let sign = if subss(mulss(o.z, step_len), mulss(o.x, speed_step)) < 0.0 { -1.0 } else { 1.0 };
            let lim = mulss(sign, c);
            let (s, cs) = sincosf(mulss(0.017453292, lim));
            w.base_orientation.set(ai_yaw(o, s, cs));
            let sign2 = if lim < 0.0 { -1.0 } else { 1.0 };
            speed_wanted = mulss(sign2, divss(mulss(w.drive_param(0x504), lim), turn_step));
        } else if 7.0 > dist_mid {
            if !w.helper_orientation_close_enough(to12) {
                f431.set(1);
                let turn_wanted = mulss(0.1, dt);
                let o = w.base_orientation.get();
                let arg = addss(mulss(o.z, turn_angle), addss(mulss(seg_len, o.y), mulss(o.x, heading)));
                let deg = mulss(acosf(arg), 57.29578);
                let m = if turn_wanted < deg { turn_wanted } else { deg };
                let c = if deg < 0.0 { 0.0 } else { m };
                let neg = subss(mulss(o.z, heading), mulss(o.x, turn_angle)) < 0.0;
                let turn_cur = mulss(c, AI_TURN_SIGNS[usize::from(neg)]);
                let (s, cs) = sincosf(mulss(0.017453292, turn_cur));
                w.base_orientation.set(ai_yaw(o, s, cs));
                speed_wanted = divss(mulss(turn_cur, w.drive_param(0x504)), turn_wanted);
            }
        } else {
            let dir_x = mulss(0.0025, dt);
            let sea = e.sea_level();
            let p = w.base_position.get();
            let dir_z = subss(sea, p.y);
            let (dir_len, dir_inv) = (subss(mx, p.x), subss(mz, p.z));
            let yaw_delta = sqrtss(addss(mulss(dir_inv, dir_inv), addss(mulss(dir_z, dir_z), mulss(dir_len, dir_len))));
            let m = if dir_x < yaw_delta { dir_x } else { yaw_delta };
            let i = divss(1.0, yaw_delta);
            let yaw_sin = if yaw_delta < 0.0 { 0.0 } else { m };
            let (yaw_cos, yaw_new, yaw_clamped) = (mulss(dir_z, i), mulss(dir_len, i), mulss(dir_inv, i));
            w.base_position.set(Vector3 {
                x: addss(mulss(yaw_new, yaw_sin), p.x),
                y: addss(mulss(yaw_cos, yaw_sin), p.y),
                z: addss(mulss(yaw_clamped, yaw_sin), p.z),
            });
            speed_cur = divss(mulss(w.drive_param(0x4fc), yaw_sin), dir_x);
        }
        let o = w.base_orientation.get();
        let inv = divss(1.0, sqrtss(addss(mulss(o.z, o.z), addss(mulss(o.y, o.y), mulss(o.x, o.x)))));
        let o = Vector3 { x: mulss(o.x, inv), y: mulss(o.y, inv), z: mulss(inv, o.z) };
        w.base_orientation.set(o);
        let p = w.base_position.get();
        e.move_to([p.x, p.y, p.z], [o.x, o.y, o.z]);
        w.prev_position.set(w.position.get());
        let p = w.base_position.get();
        w.position.set([p.x, p.y, p.z]);
        w.prev_facing.set(w.facing.get());
        let o = w.base_orientation.get();
        w.facing.set([o.x, o.y, o.z]);
    }
    let move_x = mulss(w.drive_param(0x514), dt);
    let move_z = w.speed.get();
    if subss(speed_cur, move_z).abs() > move_x {
        speed_cur = addss(if speed_cur < move_z { -move_x } else { move_x }, move_z);
    }
    let move_len = w.turn_rate.get();
    let (lo, hi) = (w.drive_param(0x4f8), w.drive_param(0x4fc));
    w.speed.set(if speed_cur < lo {
        lo
    } else if hi < speed_cur {
        hi
    } else {
        speed_cur
    });
    let move_scale = mulss(dt, w.drive_param(0x518));
    if subss(speed_wanted, move_len).abs() > move_scale {
        speed_wanted = addss(if speed_wanted < move_len { -move_scale } else { move_scale }, move_len);
    }
    let (lo, hi) = (w.drive_param(0x500), w.drive_param(0x504));
    w.turn_rate.set(if speed_wanted < lo {
        lo
    } else if hi < speed_wanted {
        hi
    } else {
        speed_wanted
    });
}

impl Watercraft {
    /// See `engine_ai_boat_motion_with`.
    pub fn engine_ai_boat_motion(this: &dyn WatercraftClass, dt: f32) {
        engine_ai_boat_motion_with(&LiveWatercraftEnv { this }, dt);
    }
    /// See `movement_position_turning_with`.
    pub fn movement_position_turning(
        this: &dyn WatercraftClass,
        dt: f32,
        t: &mut Transform,
        v: &mut Vector3,
        d: &mut Transform,
    ) {
        movement_position_turning_with(&LiveWatercraftEnv { this }, dt, t, v, d);
    }
    /// See `movement_position_straight_with`.
    pub fn movement_position_straight(&self, dt: f32, t: &mut Transform, v: &mut Vector3) {
        movement_position_straight_with(&self.view(), dt, t, v);
    }
    /// See `movement_rotation_with`.
    pub fn movement_rotation(&self, t: &mut Transform) {
        movement_rotation_with(&self.view(), t);
    }
    /// See `movement_position_new_with`.
    pub fn movement_position_new(this: &dyn WatercraftClass, dt: f32) {
        movement_position_new_with(&LiveWatercraftEnv { this }, dt);
    }
    /// See `engine_movement_possible_with`.
    pub fn engine_movement_possible(this: &dyn WatercraftClass) -> bool {
        engine_movement_possible_with(&LiveWatercraftEnv { this })
    }
    /// See `boat_size_with`.
    pub fn boat_size(this: &dyn WatercraftClass) -> i32 {
        boat_size_with(&LiveWatercraftEnv { this })
    }
    /// See `crash_regress_to_previous_location_with`.
    pub fn crash_regress_to_previous_location(this: &dyn WatercraftClass) {
        crash_regress_to_previous_location_with(&LiveWatercraftEnv { this });
    }
    /// See `crash_pitch_determination_with`.
    pub fn crash_pitch_determination(&self, a: bool, b: bool) {
        crash_pitch_determination_with(&self.view(), a, b);
    }
    /// See `crash_inanimate_collision_detection_with`.
    pub fn crash_inanimate_collision_detection(this: &dyn WatercraftClass) -> bool {
        crash_inanimate_collision_detection_with(&LiveWatercraftEnv { this })
    }
    /// See `crash_determine_case_with`.
    pub fn crash_determine_case(this: &dyn WatercraftClass) {
        crash_determine_case_with(&LiveWatercraftEnv { this });
    }
    /// See `engine_detect_collision_with`.
    pub fn engine_detect_collision(this: &dyn WatercraftClass) -> bool {
        engine_detect_collision_with(&LiveWatercraftEnv { this })
    }
}

// The state ticks (DoStateTick and the docking, following, undocking, player-drive and animation ticks), HandleEnterState/HandleExitState, ferry dock requests, EndTowing, EndDocking, Ferry_SwitchActiveStation, StartRegularEffects and AccelerationFunction(Inverse). Anything they need beyond `WatercraftMotionEnv` goes through `WatercraftTickEnv`, in call order.
// The motion functions they call (OnLand, DoCrashSequenceTick, Engine_AIBoatMotion, Movement_PositionNew, Engine_DetectCollision, Engine_MovementPossible, StopRegularEffects) are also env slots. So tests_acceleration_function checks these bodies on their own, with fakes replacing those functions.

/// Runs the player-drive tick directly, not through virtual dispatch.
fn automaton_do_player_drive_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
    this.automaton().do_player_drive_tick(this.as_class(), dt)
}
/// Not implemented yet.
fn automaton_handle_enter_state(this: &dyn WatercraftClass, s: &Rc<RefCell<tAutomataState>>) -> bool {
    crate::automata::Automaton::handle_enter_state(this.as_class(), Some(s))
}
/// Requests dock permission from the watercraft manager behind `m` for the given lot and boat.
fn watercraft_manager_request_permission_to_dock(
    m: &Rc<dyn AutomataManagerInterface>,
    lot: Option<&Rc<dyn LotInterface>>,
    w: &dyn WatercraftClass,
) -> bool {
    let m = watercraft_manager_of(m).expect("cSC4WatercraftManager (static cast in the original)");
    m.request_permission_to_dock(lot, Some(w))
}
/// Requests permission to wait from the watercraft manager behind `m` for the given lot and boat.
fn watercraft_manager_request_permission_to_wait(
    m: &Rc<dyn AutomataManagerInterface>,
    lot: Option<&Rc<dyn LotInterface>>,
    w: &dyn WatercraftClass,
) -> bool {
    let m = watercraft_manager_of(m).expect("cSC4WatercraftManager (static cast in the original)");
    m.request_permission_to_wait(lot, Some(w))
}

/// Drive command value meaning inactive. Read by the player-drive tick.
pub const DRIVE_COMMAND_INACTIVE: f32 = -1.0;
/// AccelerationFunction(Inverse)'s static xMinRangeCap (0xbee8f5c3).
const ACC_X_MIN: f32 = -0.455;
/// AccelerationFunction(Inverse)'s static yMaxRangeCap (0x40e0d809).
const ACC_Y_MAX: f32 = f32::from_bits(0x40e0_d809);
/// The pi/2 constant that both functions scale by.
const ACC_HALF_PI: f32 = 1.570_796_4;

/// `minss a, b`: `a < b ? a : b` (b when either is NaN).
fn minss_(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}
/// The clamp the ticks inline (`minss` + `cmpltss`/`andnps`): `v < lo ? lo : minss(hi, v)`.
fn clamp_ss(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo { lo } else { minss_(hi, v) }
}
/// The step the ticks hand `Movement_PositionNew`: `dt < 0 ? 0 : minss(cap, dt)`.
fn clamp_step(cap: f32, dt: f32) -> f32 {
    if dt < 0.0 { 0.0 } else { minss_(cap, dt) }
}
/// `atanf` evaluated in double precision and rounded to float.
fn atanf_(x: f32) -> f32 {
    f64::from(x).atan().to_f32_lossy()
}
/// `tanf` as the `x86_64` system math library implements it (see `tanf_x86`), which is not correctly rounded.
fn tanf_(x: f32) -> f32 {
    tanf_x86(x)
}
/// Copied from the av_networks crate's `tanf_x86`, since that crate depends on this one and cannot be imported. `tests_acceleration_function` checks it through `AccelerationFunction`.
/// This is intentional emulation. The arm64 `f32::tan` is correctly rounded and the x86 version is not: it is 1 ULP high at 30 degrees (in radians).
/// The x86 code works in double precision. The index is float bits 24..30 (shift right 20, mask 0x7f0) into a table of {2/pi hi, lo} pairs. Entries 0..75 are equal, and 76..127 are below. Index 0 (|x| < 2^-125, zero, denormals) returns `x * 1.0000000099999999`. NaN returns itself, quieted. Round-to-nearest conversion gives the quadrant n (`i64::MIN` when out of range). With r = (x*hi - n) + x*lo and r2 = r*r, tan = r * ((r2 + c50)*r2 + c60) * ((r2 + c70)*r2 + c80) * ((r2 + c58)*r2 + c68) * (c78*r2 + c88), and -1/tan when n is odd. ±inf gives the x86 default NaN (0xffc00000). The same IEEE double operations run in the same order with no FMA, so the bits match.
fn tanf_x86(x: f32) -> f32 {
    const C40: u64 = 0xbff0_0000_0000_0000; // -1.0 (numerator of the odd quadrant)
    const C48: u64 = 0x3ff0_0000_02af_31dc; // tiny inputs: x * 1.00000001
    const C50: u64 = 0xbfd6_0939_4a49_adf1;
    const C58: u64 = 0xbff8_8f85_6cde_0b64;
    const C60: u64 = 0x3fe8_1ba4_203c_502d;
    const C68: u64 = 0x3fed_b0d5_be6b_368b;
    const C70: u64 = 0x3fed_3764_8114_81d2;
    const C78: u64 = 0x4015_1d4a_0140_05d8;
    const C80: u64 = 0x3fe2_d17a_5cc6_b70b;
    const C88: u64 = 0x400e_91f7_4c2e_eaab;
    /// Entries 0 to 75 of the table (all equal).
    const LOW: [u64; 2] = [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b];
    /// Entries 76 to 127 of the table.
    const HIGH: [[u64; 2]; 52] = [
        [0x3fc1_7cc1_b700_0000, 0x3dd3_9105_4a7f_09d6], // 76
        [0x3f87_cc1b_7200_0000, 0x3dac_882a_53f8_4eb0], // 77
        [0x3f87_cc1b_7200_0000, 0x3dac_882a_53f8_4eb0], // 78
        [0x3f6f_306d_ca00_0000, 0xbd7b_bead_603d_8a83], // 79
        [0xbf19_f246_c700_0000, 0x3d10_54a7_f09d_5f48], // 80
        [0xbf19_f246_c700_0000, 0x3d10_54a7_f09d_5f48], // 81
        [0x3ef8_36e4_e400_0000, 0x3d10_54a7_f09d_5f48], // 82
        [0xbedf_246c_6f00_0000, 0x3cb5_29fc_2757_d1f5], // 83
        [0x3e8b_7272_2100_0000, 0xbca5_ac07_b150_5c16], // 84
        [0x3e8b_7272_2100_0000, 0xbca5_ac07_b150_5c16], // 85
        [0x3e8b_7272_2100_0000, 0xbca5_ac07_b150_5c16], // 86
        [0xbe62_3637_7d00_0000, 0xbc86_b01e_c541_7056], // 87
        [0xbe31_b1bb_eb00_0000, 0x3c44_fe13_abe8_fa9a], // 88
        [0x3e2c_9c88_2a00_0000, 0x3c44_fe13_abe8_fa9a], // 89
        [0xbdfb_1bbe_ad00_0000, 0xbc18_0f62_a0b8_2b2d], // 90
        [0x3dd3_9105_4a00_0000, 0x3bff_c275_7d1f_534e], // 91
        [0xbdc8_ddf5_6b00_0000, 0xbb8e_c541_7056_5912], // 92
        [0x3dac_882a_5400_0000, 0xbb8e_c541_7056_5912], // 93
        [0xbd7b_bead_6000_0000, 0xbb8e_c541_7056_5912], // 94
        [0x3d51_054a_7f00_0000, 0x3b43_abe8_fa9a_6ee0], // 95
        [0xbd4d_f56b_0200_0000, 0x3b43_abe8_fa9a_6ee0], // 96
        [0x3d10_54a7_f100_0000, 0xbb38_a82e_0acb_223f], // 97
        [0xbd0f_56b0_1f00_0000, 0x3b1d_5f47_d4d3_7703], // 98
        [0x3cb5_29fc_2700_0000, 0x3ad5_f47d_4d37_7037], // 99
        [0x3cb5_29fc_2700_0000, 0x3ad5_f47d_4d37_7037], // 100
        [0xbca5_ac07_b100_0000, 0xbac4_1705_6591_1f92], // 101
        [0xbc86_b01e_c500_0000, 0xbaa0_5c15_9644_7e49], // 102
        [0xbc6a_c07b_1500_0000, 0xba47_0565_911f_924f], // 103
        [0x3c44_fe13_ac00_0000, 0xba47_0565_911f_924f], // 104
        [0x3c23_f84e_b000_0000, 0xba47_0565_911f_924f], // 105
        [0x3bff_c275_7d00_0000, 0x39ff_534d_dc0d_b629], // 106
        [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 107
        [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 108
        [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 109
        [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 110
        [0x3b43_abe8_fb00_0000, 0xb969_6447_e493_ad4d], // 111
        [0x3b43_abe8_fb00_0000, 0xb969_6447_e493_ad4d], // 112
        [0x3b1d_5f47_d500_0000, 0xb926_447e_493a_d4ce], // 113
        [0xbae5_05c1_5900_0000, 0xb909_11f9_24eb_5336], // 114
        [0xbae5_05c1_5900_0000, 0xb909_11f9_24eb_5336], // 115
        [0xbac4_1705_6600_0000, 0x38eb_b81b_6c52_b328], // 116
        [0xbaa0_5c15_9600_0000, 0xb8c1_1f92_4eb5_3362], // 117
        [0xba47_0565_9100_0000, 0xb84f_924e_b533_61de], // 118
        [0xba47_0565_9100_0000, 0xb84f_924e_b533_61de], // 119
        [0xba47_0565_9100_0000, 0xb84f_924e_b533_61de], // 120
        [0xba2c_1596_4400_0000, 0xb84f_924e_b533_61de], // 121
        [0x39ff_534d_dc00_0000, 0x37eb_6c52_b327_8872], // 122
        [0xb9a5_9644_7e00_0000, 0xb7c2_4eb5_3361_de38], // 123
        [0xb9a5_9644_7e00_0000, 0xb7c2_4eb5_3361_de38], // 124
        [0xb9a5_9644_7e00_0000, 0xb7c2_4eb5_3361_de38], // 125
        [0xb986_5911_f900_0000, 0xb792_75a9_9b0e_f1bf], // 126
        [0xb969_6447_e500_0000, 0x378b_14ac_c9e2_1c82], // 127
    ];
    let d = |b: u64| f64::from_bits(b);
    let xd = f64::from(x);
    let idx = ((x.to_bits() >> 20) & 0x7f0) as usize / 16;
    if idx == 0 {
        return (xd * d(C48)).to_f32_lossy();
    }
    if x.is_nan() {
        // cvtss2sd quiets a signaling NaN and cvtsd2ss keeps the payload.
        return f32::from_bits(x.to_bits() | 0x0040_0000);
    }
    if xd.is_infinite() {
        // inf * hi - indefinite + inf * lo is inf - inf: the x86 default NaN is negative
        // (0xfff8...) and it propagates to the cvtsd2ss; the arm64 one would be positive.
        return f32::from_bits(0xffc0_0000);
    }
    let pair = if idx < 76 { LOW } else { HIGH[idx - 76] };
    let a = xd * d(pair[0]);
    let b = xd * d(pair[1]);
    // cvtsd2si: round to nearest even; NaN or out of range gives the integer indefinite.
    let rounded = a.round_ties_even();
    let n: i64 = if rounded.is_nan() || rounded >= 9.223_372_036_854_776e18 || rounded < -9.223_372_036_854_776e18 {
        i64::MIN
    } else {
        rounded.trunc_sat::<i64>()
    };
    let r = (a - n.to_f64_lossy()) + b;
    let r2 = r * r;
    let p0 = ((r2 + d(C50)) * r2 + d(C60)) * ((d(C70) + r2) * r2 + d(C80));
    let p1 = ((r2 + d(C58)) * r2 + d(C68)) * (d(C78) * r2 + d(C88));
    let t = (p0 * r) * p1;
    if n & 1 != 0 { (d(C40) / t).to_f32_lossy() } else { t.to_f32_lossy() }
}
/// acosf(dot) in degrees (`* 57.29578`), a NaN made 0 (the `& 0x7fffff` / `0x7f800000` test).
fn angle_deg(dot: f32) -> f32 {
    let a = mulss(acosf(dot), 57.295_78);
    if a.is_nan() { 0.0 } else { a }
}
/// The yaw by `turn` degrees around +y `DoDockingTick` and `DoFollowingTick` inline after
/// sincosf(turn * 0.017453292): the quaternion-to-matrix products of the facing `n`, zero terms
/// kept (they matter for NaN and -0.0), in the original's order.
fn yaw_facing(turn: f32, n: [f32; 3]) -> [f32; 3] {
    let (s, c) = sincosf(mulss(turn, 0.017_453_292));
    let c0 = mulss(c, 0.0);
    let s0 = mulss(s, 0.0);
    let (m00, m10, m20) = (subss(c, s0), subss(c0, s0), subss(c0, s));
    let (m01, m11, m21) = (addss(s, c0), addss(c0, s0), addss(s0, c));
    let z0 = mulss(0.0, n[1]);
    let x = addss(mulss(m01, n[2]), addss(mulss(m00, n[0]), z0));
    let y = addss(mulss(m11, n[2]), addss(mulss(m10, n[0]), n[1]));
    let z = addss(mulss(m21, n[2]), addss(mulss(m20, n[0]), z0));
    [x, y, z]
}
fn v3a(v: Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}
fn a3v(v: [f32; 3]) -> Vector3 {
    Vector3 { x: v[0], y: v[1], z: v[2] }
}
/// `|d|` as the ticks inline it: `sqrtss(dz² + (dy² + dx²))`.
fn len_zyx(dx: f32, dy: f32, dz: f32) -> f32 {
    sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))))
}

/// The members of Watercraft the R-O0-05d functions use beyond `WcView`.
pub struct TickView<'a> {
    pub docking_flag: &'a Cell<u8>,
    pub queueing_flag: &'a Cell<u8>,
    pub lifetime_limit: &'a Cell<f32>,
    pub lifetime_elapsed: &'a Cell<f32>,
    pub age: &'a Cell<f32>,
    pub being_towed: &'a Cell<u8>,
    pub tow_boat_flag: &'a Cell<u8>,
    pub still_time: &'a Cell<f32>,
    pub reverse_time: &'a Cell<f32>,
    pub throttle_state: &'a Cell<u32>,
}

impl Watercraft {
    /// The R-O0-05d view of this boat's members.
    pub fn tick_view(&self) -> TickView<'_> {
        TickView {
            docking_flag: &self.docking_flag,
            queueing_flag: &self.queueing_flag,
            lifetime_limit: &self.lifetime_limit,
            lifetime_elapsed: &self.lifetime_elapsed,
            age: &self.age,
            being_towed: &self.being_towed,
            tow_boat_flag: &self.tow_boat_flag,
            still_time: &self.still_time,
            reverse_time: &self.reverse_time,
            throttle_state: &self.throttle_state,
        }
    }
}

/// What the R-O0-05d functions ask beyond `WatercraftMotionEnv`, as the original asks it.
pub trait WatercraftTickEnv: WatercraftMotionEnv {
    /// The boat's members beyond `WcView`.
    fn tick(&self) -> TickView<'_>;
    /// The automaton's Remove(bool).
    fn remove(&self, immediate: bool);
    /// The automaton's `SetAutomataFlag`.
    fn set_automata_flag(&self, automata_flag: u32, on: bool);
    /// The automaton's `PopState`.
    fn pop_state(&self);
    /// The automaton's `FindState` is not null.
    fn find_state_found(&self, state: u32) -> bool;
    /// The automaton's `GetRadius`.
    fn get_radius(&self) -> f32;
    /// The automaton's `GetSpeedModifier`.
    fn get_speed_modifier(&self) -> f32;
    /// The automaton's `EnableActiveSound`.
    fn enable_active_sound(&self, on: bool);
    /// The automaton's `UpdateActiveSound`.
    fn update_active_sound(&self, dt: f32);
    /// The automaton's StartNamedEffects(name, 0, false).
    fn start_named_effect(&self, name: &str);
    /// Reads the drive commands of this boat's state (None without a state).
    fn drive_commands(&self) -> Option<[f32; 2]>;
    /// Runs the automaton's state tick.
    fn base_do_state_tick(&self, dt: f32) -> bool;
    fn base_do_animation_tick(&self, ticks: u32, dt: f32) -> bool;
    fn base_do_player_drive_tick(&self, dt: f32) -> bool;
    /// Walks the automata group chain: the drive speed in the first group's block, 1.0 when the
    /// chain ends without one, None without a group.
    fn group_drive_speed(&self) -> Option<f32>;
    fn on_land(&self) -> bool;
    fn do_crash_sequence_tick(&self, dt: f32) -> bool;
    fn engine_ai_boat_motion(&self, dt: f32);
    fn movement_position_new(&self, dt: f32);
    fn engine_detect_collision(&self) -> bool;
    fn engine_movement_possible(&self) -> bool;
    fn stop_regular_effects(&self);
    /// The other station's information: six floats, position then direction.
    fn other_station_f20(&self) -> [f32; 6];
    /// `Ferry_OtherStationInformation`'s lot: `GetCenter` into (0, 0, 0); None without one.
    fn other_station_lot_center(&self) -> Option<[f32; 3]>;
    /// The current station (`current_station`) has a lot and its `docked` flag is set.
    fn station_docked(&self) -> bool;
    /// `GetCenter` of the current station's lot, into (0, 0, 0).
    fn station_lot_center(&self) -> [f32; 3];
    /// Clears the `docked` flag.
    fn clear_station_docked(&self);
    /// Both stations' `queueing_or_docking` flags are set.
    fn both_stations_active(&self) -> bool;
    /// Sets the current route to the other station's information.
    fn ferry_initialize_other_route(&self);
    /// `SL::spCity` `GetWatercraftManager` is not null.
    fn has_watercraft_manager(&self) -> bool;
    /// Asks the watercraft manager for permission to dock at the other station's lot.
    fn request_permission_to_dock(&self) -> bool;
    /// Asks the watercraft manager for permission to wait at the other station's lot.
    fn request_permission_to_wait(&self) -> bool;
    /// Tells the watercraft manager that docking at the current lot is finished.
    fn done_docking(&self);
    /// The manager's IsAutomatonOnscreen(this).
    fn is_automaton_onscreen(&self) -> bool;
    /// Gets the position of the neighbor connection (`neighbor_occupant`), into (0, 0, 0); None
    /// without one.
    fn neighbor_position(&self) -> Option<[f32; 3]>;
    /// `SL::spSurfaceWater` IsNavigable(v, draft, lot): the lot is `SL::spCity`
    /// `GetLotManager`'s `GetLot`(`lot_at`), null without `lot_at`.
    fn is_navigable_vec(&self, v: [f32; 3], draft: i32, lot_at: Option<[f32; 3]>) -> bool;
    /// `towed_boat` (the boat in tow) is set.
    fn has_towed(&self) -> bool;
    /// The base position (`base_position`) of the boat in tow.
    fn towed_position(&self) -> Option<[f32; 3]>;
    /// The boat in tow's `PopState`.
    fn towed_pop_state(&self);
    /// Clears `towed_boat` to null and releases it, when set.
    fn release_towed(&self);
    /// `tower_boat` (the boat towing this one) is set.
    fn has_tower(&self) -> bool;
    /// The tower's `GetRadius`.
    fn tower_radius(&self) -> f32;
    /// The tower's position and facing.
    fn tower_pose(&self) -> ([f32; 3], [f32; 3]);
    /// Clears `tower_boat` to null and releases it, when set.
    fn release_tower(&self);
    /// Exit handler for state 77: clears the tower's `towed_boat` to null (releasing it) when set,
    /// then clears this `tower_boat` to null (releasing it) when still set.
    fn untow_from_tower(&self);
    /// The tow rope connection effect (`tugropeconnection`) is set.
    fn has_tow_effect(&self) -> bool;
    /// Sets the source transform of the tow rope effect.
    fn tow_effect_set_source_transform(&self, t: &Transform);
    /// Whether the tow rope effect is started.
    fn tow_effect_is_started(&self) -> bool;
    /// Starts the tow rope effect.
    fn tow_effect_start(&self);
    /// Stops the tow rope effect.
    fn tow_effect_stop(&self);
    /// The noticeable distance: the city's cell width in X divided by 5, computed on the first call.
    fn noticeable_distance(&self) -> f32;
}

thread_local! {
    /// Cached noticeable distance, computed once on first use.
    static NOTICEABLE_DISTANCE: Cell<Option<f32>> = const { Cell::new(None) };
}

impl WatercraftTickEnv for LiveWatercraftEnv<'_> {
    fn tick(&self) -> TickView<'_> {
        self.this.watercraft().tick_view()
    }
    fn remove(&self, immediate: bool) {
        AutomatonInterface::remove(self.this, immediate);
    }
    fn set_automata_flag(&self, automata_flag: u32, on: bool) {
        AutomatonInterface::set_automata_flag(self.this, automata_flag, on);
    }
    fn pop_state(&self) {
        AutomatonInterface::pop_state(self.this);
    }
    fn find_state_found(&self, state: u32) -> bool {
        AutomatonInterface::find_state(self.this, state).is_some()
    }
    fn get_radius(&self) -> f32 {
        AutomatonInterface::get_radius(self.this)
    }
    fn get_speed_modifier(&self) -> f32 {
        AutomatonClass::get_speed_modifier(self.this)
    }
    fn enable_active_sound(&self, on: bool) {
        AutomatonClass::enable_active_sound(self.this, on);
    }
    fn update_active_sound(&self, dt: f32) {
        AutomatonClass::update_active_sound(self.this, dt);
    }
    fn start_named_effect(&self, name: &str) {
        self.this.start_named_effects(&EngineString::from_str(name), VisualEffectTransitionType(0), false);
    }
    fn drive_commands(&self) -> Option<[f32; 2]> {
        AutomatonInterface::get_state(self.this).map(|s| {
            let b = s.borrow();
            let pd = b
                .as_state::<crate::automata::AutomataStatePlayerDrive>()
                .expect("DoPlayerDriveTick runs in state 16 (tAutomataStatePlayerDrive)");
            [pd.command_press_times[0], pd.command_press_times[1]]
        })
    }
    fn base_do_state_tick(&self, dt: f32) -> bool {
        self.this.automaton().do_state_tick(self.this.as_class(), dt)
    }
    fn base_do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.this.automaton().do_animation_tick(self.this.as_class(), ticks, dt)
    }
    fn base_do_player_drive_tick(&self, dt: f32) -> bool {
        automaton_do_player_drive_tick(self.this, dt)
    }
    fn group_drive_speed(&self) -> Option<f32> {
        let mut g = Some(self.this.get_automata_group_template()?);
        while let Some(t) = g {
            let b = t.buffer_e8.borrow();
            if !b.is_empty() {
                return Some(f32::from_le_bytes([b[8], b[9], b[10], b[11]]));
            }
            drop(b);
            g = t.parent.borrow().clone();
        }
        Some(1.0)
    }
    fn on_land(&self) -> bool {
        self.this.watercraft().view().on_land_with(self)
    }
    fn do_crash_sequence_tick(&self, dt: f32) -> bool {
        Watercraft::do_crash_sequence_tick(self.this, dt)
    }
    fn engine_ai_boat_motion(&self, dt: f32) {
        engine_ai_boat_motion_with(self, dt);
    }
    fn movement_position_new(&self, dt: f32) {
        movement_position_new_with(self, dt);
    }
    fn engine_detect_collision(&self) -> bool {
        engine_detect_collision_with(self)
    }
    fn engine_movement_possible(&self) -> bool {
        engine_movement_possible_with(self)
    }
    fn stop_regular_effects(&self) {
        Watercraft::stop_regular_effects(self.this);
    }
    fn other_station_f20(&self) -> [f32; 6] {
        self.this.watercraft().view().ferry_other_station_information().position_and_direction.map(f32::from_bits)
    }
    fn other_station_lot_center(&self) -> Option<[f32; 3]> {
        let lot = self.this.watercraft().view().ferry_other_station_information().lot;
        lot.map(|l| {
            let mut v = [0.0; 3];
            l.get_center(&mut v);
            v
        })
    }
    fn station_docked(&self) -> bool {
        let s = self.this.watercraft().current_station.borrow();
        s.lot.is_some() && s.docked != 0
    }
    fn station_lot_center(&self) -> [f32; 3] {
        let lot = self.this.watercraft().current_station.borrow().lot.clone().expect("cSC4Watercraft+0x398 lot");
        let mut v = [0.0; 3];
        lot.get_center(&mut v);
        v
    }
    fn clear_station_docked(&self) {
        self.this.watercraft().current_station.borrow_mut().docked = 0;
    }
    fn both_stations_active(&self) -> bool {
        let w = self.this.watercraft();
        w.first_station.borrow().queueing_or_docking != 0 && w.second_station.borrow().queueing_or_docking != 0
    }
    fn ferry_initialize_other_route(&self) {
        let w = self.this.watercraft();
        let info = w.view().ferry_other_station_information();
        w.ferry_initialize_current_route(&info);
    }
    fn has_watercraft_manager(&self) -> bool {
        city().get_watercraft_manager().is_some()
    }
    fn request_permission_to_dock(&self) -> bool {
        let m = city().get_watercraft_manager().expect("SL::spCity->GetWatercraftManager()");
        let lot = self.this.watercraft().view().ferry_other_station_information().lot;
        watercraft_manager_request_permission_to_dock(&m, lot.as_ref(), self.this)
    }
    fn request_permission_to_wait(&self) -> bool {
        let m = city().get_watercraft_manager().expect("SL::spCity->GetWatercraftManager()");
        let lot = self.this.watercraft().view().ferry_other_station_information().lot;
        watercraft_manager_request_permission_to_wait(&m, lot.as_ref(), self.this)
    }
    fn done_docking(&self) {
        let m = city().get_watercraft_manager().expect("SL::spCity->GetWatercraftManager()");
        let lot = self.this.watercraft().current_station.borrow().lot.clone();
        watercraft_manager_done_docking(&m, lot.as_ref(), self.this);
    }
    fn is_automaton_onscreen(&self) -> bool {
        let m = city().get_watercraft_manager().expect("SL::spCity->GetWatercraftManager()");
        m.is_automaton_onscreen(self.this.me_automaton().as_ref())
    }
    fn neighbor_position(&self) -> Option<[f32; 3]> {
        let o = self.this.watercraft().neighbor_occupant.borrow().clone()?;
        let mut v = [0.0; 3];
        o.get_position(&mut v);
        Some(v)
    }
    fn is_navigable_vec(&self, v: [f32; 3], draft: i32, lot_at: Option<[f32; 3]>) -> bool {
        let lot = lot_at
            .and_then(|p| city().get_lot_manager().expect("SL::spCity->GetLotManager()").get_lot_by_position(&a3v(p)));
        ctx().surface_water().is_navigable_at(a3v(v), draft, lot.as_ref())
    }
    fn has_towed(&self) -> bool {
        self.this.watercraft().towed_boat.borrow().is_some()
    }
    fn towed_position(&self) -> Option<[f32; 3]> {
        self.this.watercraft().towed_boat.borrow().as_ref().map(|t| v3a(t.watercraft().base.position.get()))
    }
    fn towed_pop_state(&self) {
        let t = self.this.watercraft().towed_boat.borrow().clone();
        if let Some(t) = t {
            AutomatonInterface::pop_state(&*t);
        }
    }
    fn release_towed(&self) {
        let t = self.this.watercraft().towed_boat.borrow_mut().take();
        drop(t);
    }
    fn has_tower(&self) -> bool {
        self.this.watercraft().tower_boat.borrow().is_some()
    }
    fn tower_radius(&self) -> f32 {
        let t = self.this.watercraft().tower_boat.borrow().clone().expect("cSC4Watercraft+0x3e8");
        AutomatonInterface::get_radius(&*t)
    }
    fn tower_pose(&self) -> ([f32; 3], [f32; 3]) {
        let t = self.this.watercraft().tower_boat.borrow().clone().expect("cSC4Watercraft+0x3e8");
        let w = t.watercraft();
        (w.position.get(), w.facing.get())
    }
    fn release_tower(&self) {
        let t = self.this.watercraft().tower_boat.borrow_mut().take();
        drop(t);
    }
    fn untow_from_tower(&self) {
        let t = self.this.watercraft().tower_boat.borrow().clone();
        if let Some(t) = t {
            let mine = t.watercraft().towed_boat.borrow_mut().take();
            drop(mine);
            drop(t);
            self.release_tower();
        }
    }
    fn has_tow_effect(&self) -> bool {
        self.this.watercraft().effects[4].borrow().is_some()
    }
    fn tow_effect_set_source_transform(&self, t: &Transform) {
        tow_effect(self.this).set_source_transform(t);
    }
    fn tow_effect_is_started(&self) -> bool {
        tow_effect(self.this).is_started()
    }
    fn tow_effect_start(&self) {
        tow_effect(self.this).start(VisualEffectTransitionType(0));
    }
    fn tow_effect_stop(&self) {
        tow_effect(self.this).stop(VisualEffectTransitionType(0));
    }
    fn noticeable_distance(&self) -> f32 {
        NOTICEABLE_DISTANCE.with(|n| {
            if let Some(v) = n.get() {
                v
            } else {
                let v = divss(city().cell_width_x(), 5.0);
                n.set(Some(v));
                v
            }
        })
    }
}

/// The tow rope effect (`WATERCRAFT_EFFECT_NAMES`[4], `tugropeconnection`): the original does not
/// test it.
fn tow_effect(this: &dyn WatercraftClass) -> Rc<dyn VisualEffectInterface> {
    this.watercraft().effects[4].borrow().clone().expect("cSC4Watercraft+0xf78 (the original does not test it)")
}

/// A drive parameter, looked up by its byte offset.
fn wc_param(w: &WcView, off: usize) -> f32 {
    w.drive_parameters.get()[(off - 0x4e0) / 4]
}
/// The history the ticks keep after `MoveTo`: the previous position takes the current position, the
/// position takes the base position (`base_position`), the previous orientation takes the current
/// orientation, and the orientation takes the base orientation (`base_orientation`).
fn push_history(w: &WcView) {
    w.prev_position.set(w.position.get());
    w.position.set(v3a(w.base_position.get()));
    w.prev_facing.set(w.facing.get());
    w.facing.set(v3a(w.base_orientation.get()));
}

/// Steers toward the other station, reading its position and then its direction. Pushes state 72 when on land. A zero y component of the facing is flattened first.
/// Farther than a fixed threshold, runs the AI motion with `dt` capped, and returns true.
/// Within 1 of the dock and 1 degree of its direction, returns false (docked).
/// Otherwise steps toward the dock by up to `dt * speed`, yaws toward the dock's direction by up to `turn_rate * dt` degrees (sign from the cross product), moves, records history, and returns true.
pub fn do_docking_tick_with(e: &dyn WatercraftTickEnv, dt: f32) -> bool {
    let w = e.wc();
    let a = e.other_station_f20();
    let p = [a[0], a[1], a[2]];
    let b = e.other_station_f20();
    let d = [b[3], b[4], b[5]];
    let pos = w.base_position.get();
    let dx = subss(pos.x, p[0]);
    let dy = subss(pos.y, p[1]);
    let dz = subss(pos.z, p[2]);
    let dist2 = addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx)));
    if e.on_land() {
        e.push_state(72);
    }
    let dist = sqrtss(dist2);
    let f = w.base_orientation.get();
    if f.y != 0.0 {
        let len = sqrtss(addss(mulss(f.z, f.z), addss(mulss(f.x, f.x), 0.0)));
        let inv = divss(1.0, len);
        w.base_orientation.set(Vector3 { x: mulss(f.x, inv), y: mulss(0.0, inv), z: mulss(inv, f.z) });
    }
    if dist > wc_param(&w, 0x574) {
        let l = clamp_step(wc_param(&w, 0x56c), dt);
        e.engine_ai_boat_motion(l);
        e.movement_position_new(l);
        e.engine_detect_collision();
        return true;
    }
    let max_turn = mulss(wc_param(&w, 0x578), dt);
    let max_step = mulss(dt, wc_param(&w, 0x57c));
    let f = w.base_orientation.get();
    let len_f = len_zyx(f.x, f.y, f.z);
    let len_d = len_zyx(d[0], d[1], d[2]);
    let (inv_f, inv_d) = (divss(1.0, len_f), divss(1.0, len_d));
    let (nx, ny, nz) = (mulss(inv_f, f.x), mulss(inv_f, f.y), mulss(f.z, inv_f));
    let (e0, e1, e2) = (mulss(inv_d, d[0]), mulss(inv_d, d[1]), mulss(d[2], inv_d));
    w.base_orientation.set(Vector3 { x: nx, y: ny, z: nz });
    let angle = angle_deg(addss(mulss(nz, e2), addss(mulss(ny, e1), mulss(nx, e0))));
    let pos = w.base_position.get();
    let (gx, gy, gz) = (subss(p[0], pos.x), subss(p[1], pos.y), subss(p[2], pos.z));
    let g = sqrtss(addss(mulss(gz, gz), addss(mulss(gx, gx), mulss(gy, gy))));
    if 1.0 > g && 1.0 > angle {
        return false;
    }
    let turn = if angle < 0.0 { 0.0 } else { minss_(max_turn, angle) };
    let cross = subss(mulss(e0, nz), mulss(e2, nx));
    let turn = mulss(turn, AI_TURN_SIGNS[usize::from(0.0 > cross)]);
    if g != 0.0 {
        let step = if g < 0.0 { 0.0 } else { minss_(max_step, g) };
        let inv = divss(1.0, g);
        w.base_position.set(Vector3 {
            x: addss(pos.x, mulss(mulss(gx, inv), step)),
            y: addss(mulss(mulss(gy, inv), step), pos.y),
            z: addss(pos.z, mulss(mulss(gz, inv), step)),
        });
    }
    let nf = yaw_facing(turn, [nx, ny, nz]);
    w.base_orientation.set(a3v(nf));
    e.move_to(v3a(w.base_position.get()), nf);
    push_history(&w);
    true
}

/// Follows the boat towing this one; returns false without a tower.
/// The base y is set to sea level. The target is the tower's stern (its position minus its radius along the axis) and this boat's bow (plus radius).
/// Within 1 of the target and 1 degree of it, does nothing. Past radius + 10, moves the excess toward it, yaws by up to `dt * turn_rate` degrees, moves, and records history. Returns true whenever there is a tower.
pub fn do_following_tick_with(e: &dyn WatercraftTickEnv, dt: f32) -> bool {
    if !e.has_tower() {
        return false;
    }
    let w = e.wc();
    let sea = e.sea_level();
    let mut p = w.base_position.get();
    p.y = sea;
    w.base_position.set(p);
    let r_a = e.get_radius();
    let r_t = e.tower_radius();
    let (tp, tf) = e.tower_pose();
    let c50 = [mulss(tf[0], r_t), mulss(tf[2], r_t)];
    let c40 = [tp[0], tp[2]];
    let sea2 = e.sea_level();
    let r_t2 = e.tower_radius();
    let (tp, tf) = e.tower_pose();
    let bx = subss(tp[0], mulss(tf[0], r_t2));
    let bz = subss(tp[2], mulss(tf[2], r_t2));
    let pos = w.base_position.get();
    let (ux, uz) = (subss(bx, pos.x), subss(bz, pos.z));
    let len_u = sqrtss(addss(mulss(uz, uz), addss(mulss(ux, ux), 0.0)));
    let f = w.base_orientation.get();
    let len_f = len_zyx(f.x, f.y, f.z);
    let (inv_f, inv_u) = (divss(1.0, len_f), divss(1.0, len_u));
    let (vx, vz) = (mulss(inv_u, ux), mulss(inv_u, uz));
    let max_turn = mulss(dt, wc_param(&w, 0x578));
    let vy = mulss(0.0, inv_u);
    let (nfx, nfy, nfz) = (mulss(f.x, inv_f), mulss(f.y, inv_f), mulss(inv_f, f.z));
    w.base_orientation.set(Vector3 { x: nfx, y: nfy, z: nfz });
    let len_v = len_zyx(vx, vy, vz);
    let k = divss(1.0, len_v);
    let (wx, wz) = (mulss(k, vx), mulss(k, vz));
    let dot = addss(mulss(wz, nfz), addss(mulss(mulss(k, vy), nfy), mulss(wx, nfx)));
    let angle = angle_deg(dot);
    let (cx, cz) = (subss(c40[0], c50[0]), subss(c40[1], c50[1]));
    let r_a2 = e.get_radius();
    let (p474, p48c) = (w.position.get(), w.facing.get());
    let hy = addss(mulss(r_a2, p48c[1]), p474[1]);
    let hx = addss(p474[0], mulss(p48c[0], r_a2));
    let hz = addss(p474[2], mulss(p48c[2], r_a2));
    let (gx, gy, gz) = (subss(cx, hx), subss(sea2, hy), subss(cz, hz));
    let g = len_zyx(gx, gy, gz);
    if 1.0 > angle && 1.0 > g {
        return true;
    }
    let excess = subss(g, addss(r_a, 10.0));
    if !(excess > 0.0) {
        return true;
    }
    let f = w.base_orientation.get();
    let cross = subss(mulss(wx, f.z), mulss(wz, f.x));
    let turn = if angle < 0.0 { 0.0 } else { minss_(max_turn, angle) };
    let turn = mulss(turn, AI_TURN_SIGNS[usize::from(0.0 > cross)]);
    let inv = divss(1.0, g);
    let pos = w.base_position.get();
    w.base_position.set(Vector3 {
        x: addss(mulss(mulss(gx, inv), excess), pos.x),
        y: addss(mulss(mulss(gy, inv), excess), pos.y),
        z: addss(mulss(mulss(gz, inv), excess), pos.z),
    });
    let nf = yaw_facing(turn, v3a(f));
    w.base_orientation.set(a3v(nf));
    e.move_to(v3a(w.base_position.get()), nf);
    push_history(&w);
    true
}

/// Returns false unless movement is possible, the spot is navigable with draft 2 (checked at the neighbor connection's lot when that flag is set), and a neighbor connection exists.
/// Compares the sea-level position with the base position. Pushes state 72 when on land, after a sea-level lookup whose result is discarded.
/// Within twice the radius, heads for the point that far out along the flat offset, moving up to `dt * speed` on the water plane with y set back to sea level. Saves the old position and heading, moves, and returns true.
/// Returns false when that point is within 1 or the boat is outside the radius.
pub fn do_undocking_tick_with(e: &dyn WatercraftTickEnv, dt: f32) -> bool {
    if !e.engine_movement_possible() {
        return false;
    }
    let w = e.wc();
    let lot_at = if w.has_neighbor_route.get() != 0 { e.neighbor_position() } else { None };
    if !e.is_navigable_vec(v3a(w.base_position.get()), 2, lot_at) {
        return false;
    }
    let Some(mut q) = e.neighbor_position() else {
        return false;
    };
    let sea = e.sea_level();
    q[1] = sea;
    let pos = w.base_position.get();
    let (dx, dz) = (subss(pos.x, q[0]), subss(pos.z, q[2]));
    let (dx2, dz2) = (mulss(dx, dx), mulss(dz, dz));
    let dy = subss(pos.y, sea);
    let dist = sqrtss(addss(addss(mulss(dy, dy), dx2), dz2));
    let r = e.get_radius();
    let r2 = addss(r, r);
    let _ = e.sea_level();
    if e.on_land() {
        e.push_state(72);
    }
    if !(r2 > dist) {
        return false;
    }
    let inv = divss(1.0, sqrtss(addss(addss(dx2, 0.0), dz2)));
    let tx = addss(q[0], mulss(r2, mulss(dx, inv)));
    let tz = addss(q[2], mulss(r2, mulss(dz, inv)));
    let pos = w.base_position.get();
    let (ex, ez) = (subss(tx, pos.x), subss(tz, pos.z));
    let el = sqrtss(addss(addss(mulss(ex, ex), 0.0), mulss(ez, ez)));
    if 1.0 > el {
        return false;
    }
    if el != 0.0 {
        let step = if el < 0.0 { 0.0 } else { minss_(mulss(dt, wc_param(&w, 0x57c)), el) };
        let inv = divss(1.0, el);
        w.base_position.set(Vector3 {
            x: addss(pos.x, mulss(mulss(ex, inv), step)),
            y: addss(mulss(mulss(0.0, inv), step), pos.y),
            z: addss(pos.z, mulss(mulss(ez, inv), step)),
        });
        let sea3 = e.sea_level();
        let mut p = w.base_position.get();
        p.y = sea3;
        w.base_position.set(p);
    }
    w.prev_position.set(w.position.get());
    w.prev_facing.set(w.facing.get());
    e.move_to(v3a(w.base_position.get()), v3a(w.base_orientation.get()));
    true
}

/// With a lot at the other station closer than a threshold to its centre and a watercraft manager: gets the behaviour, then asks permission to dock.
/// While waiting (state 75), a yes pops the state and pushes 74 (docking). Otherwise a yes pushes 74; a no asks permission to wait, pushing 75 (wait) or 73 (go away).
pub fn ferry_dock_requests_with(e: &dyn WatercraftTickEnv) {
    let Some(c) = e.other_station_lot_center() else {
        return;
    };
    let w = e.wc();
    let pos = w.base_position.get();
    let dist = len_zyx(subss(pos.x, c[0]), subss(pos.y, c[1]), subss(pos.z, c[2]));
    if !(wc_param(&w, 0x570) > dist) {
        return;
    }
    if !e.has_watercraft_manager() {
        return;
    }
    let beh = e.get_behavior();
    let ok = e.request_permission_to_dock();
    if beh == 75 {
        if !ok {
            return;
        }
        e.pop_state();
        e.push_state(74);
    } else if ok {
        e.push_state(74);
    } else if e.request_permission_to_wait() {
        e.push_state(75);
    } else {
        e.push_state(73);
    }
}

/// Clears a ferry's dock requests. Applies when the ferry is docked at the current station (lot and dock fields) and is farther than a threshold distance from the station's center. It then resets the dock-request field to 0 (after fetching the watercraft manager). If a manager exists, it calls `DoneDocking`, clears the docked field, and clears the automata flag `0x1000_0000`.
pub fn ferry_clear_dock_requests_with(e: &dyn WatercraftTickEnv) {
    if !e.station_docked() {
        return;
    }
    let c = e.station_lot_center();
    let w = e.wc();
    let pos = w.base_position.get();
    let d = len_zyx(subss(pos.x, c[0]), subss(pos.y, c[1]), subss(pos.z, c[2])).abs();
    if !(d > wc_param(&w, 0x570)) {
        return;
    }
    let has = e.has_watercraft_manager();
    e.flags430()[0].set(0);
    if !has {
        return;
    }
    e.done_docking();
    e.clear_station_docked();
    e.set_automata_flag(0x1000_0000, false);
}

/// Ends docking. If the watercraft is docked at the current station (lot and dock fields), it resets the dock-request field to 0. If a watercraft manager exists, it calls `DoneDocking`, clears the docked field, and clears the automata flag `0x1000_0000`.
pub fn end_docking_with(e: &dyn WatercraftTickEnv) {
    if !e.station_docked() {
        return;
    }
    e.flags430()[0].set(0);
    if !e.has_watercraft_manager() {
        return;
    }
    e.done_docking();
    e.clear_station_docked();
    e.set_automata_flag(0x1000_0000, false);
}

/// The boat in tow pops its state and is released; the tower is released.
pub fn end_towing_with(e: &dyn WatercraftTickEnv) {
    if e.has_towed() {
        e.towed_pop_state();
        e.release_towed();
    }
    e.release_tower();
}

/// Without both stations active, removes the boat. Otherwise the current route becomes the other station's.
pub fn ferry_switch_active_station_with(e: &dyn WatercraftTickEnv) {
    if !e.both_stations_active() {
        e.remove(true);
        return;
    }
    e.ferry_initialize_other_route();
}

/// Starts the named wake and wash effects: `SMLWake`, `SMLWash`, `MEDWake`, `MEDWash`, `LargeWake`, `LargeWash`.
pub fn start_regular_effects_with(e: &dyn WatercraftTickEnv) {
    for name in REGULAR_EFFECT_NAMES {
        e.start_named_effect(name);
    }
}

/// Ticks by behaviour. States 70 and 71 advance the crash timer and run the crash sequence. State 7 accumulates time and, past 60000, pushes 73 and runs the crash.
/// States 72 and 73 remove the boat (true for 72, false for 73) and return true without the base tick. States 74 and 78 run the docking/undocking tick and pop the state when it ends. State 75 handles dock requests; state 77 runs the following tick.
/// Otherwise runs the base tick.
pub fn do_state_tick_with(e: &dyn WatercraftTickEnv, dt: f32) -> bool {
    let w = e.wc();
    let crash = || {
        w.crash_time.set(addss(w.crash_time.get(), dt));
        e.do_crash_sequence_tick(dt);
    };
    match e.get_behavior() {
        70 | 71 => crash(),
        7 => {
            let t = e.tick();
            let v = addss(t.age.get(), dt);
            t.age.set(v);
            if v > 60000.0 {
                e.push_state(73);
                crash();
            }
        }
        72 => {
            e.remove(true);
            return true;
        }
        73 => {
            e.remove(false);
            return true;
        }
        74 => {
            if !do_docking_tick_with(e, dt) {
                e.pop_state();
            }
        }
        75 => ferry_dock_requests_with(e),
        77 => {
            do_following_tick_with(e, dt);
        }
        78 if !do_undocking_tick_with(e, dt) => {
            e.pop_state();
        }
        _ => {}
    }
    e.base_do_state_tick(dt)
}

/// Handles leaving a state, keyed on the state's id. 74 clears a flag field and switches the active
/// station. 16 calls `EnableActiveSound(true)` and `EndTowing`. 75 clears automata flag `0x1000_0000`
/// and a second flag field. 77 clears the same flag and releases the tower. Afterwards the base
/// automaton exit handler (`base`) runs, including when no state is given.
pub fn handle_exit_state_with(e: &dyn WatercraftTickEnv, id: Option<u32>, base: &dyn Fn() -> bool) -> bool {
    match id {
        Some(74) => {
            e.tick().docking_flag.set(0);
            ferry_switch_active_station_with(e);
        }
        Some(16) => {
            e.enable_active_sound(true);
            end_towing_with(e);
        }
        Some(75) => {
            e.set_automata_flag(0x1000_0000, false);
            e.tick().queueing_flag.set(0);
        }
        Some(77) => {
            e.set_automata_flag(0x1000_0000, false);
            e.untow_from_tower();
        }
        _ => {}
    }
    base()
}

/// Fields written when entering the player-drive state (16): an int field set to 0, the boat's flag bits, the group drive speed (only with a group), command 7's repeat limit 15, repeat count 0, and repeat delay 2000.0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerDriveEnter {
    pub state_40_bits: u32,
    pub group_drive_speed: Option<f32>,
    pub command7_repeat_limit: u32,
    pub command7_repeat_count: u32,
    pub command7_repeat_delay: f32,
    pub param_530_bits: u32,
}

/// Writes the player-drive entry fields into the entered state: an int field set to 0, the boat's flag bits, the group speed (only with a group), command 7's repeat limit 15, repeat count 0 and repeat delay 2000.0.
/// Other state types are rejected with a panic, since they would be overrun.
pub fn apply_player_drive_enter(s: &RefCell<tAutomataState>, pd: &PlayerDriveEnter) {
    let mut st = s.borrow_mut();
    let p = st
        .as_state_mut::<crate::automata::AutomataStatePlayerDrive>()
        .expect("cSC4Watercraft::HandleEnterState(16): tAutomataStatePlayerDrive");
    p.value_40 = f32::from_bits(pd.state_40_bits);
    p.angle_260 = f32::from_bits(pd.param_530_bits);
    if let Some(v) = pd.group_drive_speed {
        p.value_44 = v;
    }
    p.cmds.repeat_limit[7] = pd.command7_repeat_limit.cast_signed();
    p.cmds.repeat_count[7] = pd.command7_repeat_count.cast_signed();
    p.cmds.repeat_delay[7] = pd.command7_repeat_delay;
}

/// Handles entering a state. The base automaton enter handler (`base`) runs first and its result is
/// returned. Then, by state id:
/// - 70/71: set flags `0x1000_0000` and 0x8000000, send callback message (11, 0), set `crash_time` = 0,
///   call `EndTowing`.
/// - 16: `EnableActiveSound(false)`, set the player-drive state's fields (`player_drive_enter` with the
///   group speed), call `EndTowing`.
/// - 72/73: set the two flags, call Remove(true/false), call `EndTowing`.
/// - 74: set flag `0x1000_0000`, set the first flag field and the first flag byte to 1, call `EndTowing`
///   (no `EndDocking`).
/// - 75: set the flag, set the second flag field to 1, set `speed` and the second speed to 0, call
///   `EndTowing` (no `EndDocking`).
/// - 76: zero the speeds and call `EndTowing`.
/// - 77: set one more flag to 1 and set the flag.
///   `EndDocking` runs after 70..73, 76 and 77.
pub fn handle_enter_state_with(
    e: &dyn WatercraftTickEnv,
    id: Option<u32>,
    base: &dyn Fn() -> bool,
    player_drive_enter: &dyn Fn(&PlayerDriveEnter),
) -> bool {
    let r = base();
    let Some(id) = id else {
        return r;
    };
    let w = e.wc();
    let t = e.tick();
    match id {
        70 | 71 => {
            e.set_automata_flag(0x1000_0000, true);
            e.set_automata_flag(0x0800_0000, true);
            e.send_callback_message(11, 0);
            w.crash_time.set(0.0);
            end_towing_with(e);
        }
        16 => {
            e.enable_active_sound(false);
            let f260 = wc_param(&w, 0x530).to_bits();
            let f44 = e.group_drive_speed();
            player_drive_enter(&PlayerDriveEnter {
                state_40_bits: 0,
                group_drive_speed: f44,
                command7_repeat_limit: 15,
                command7_repeat_count: 0,
                command7_repeat_delay: 2000.0,
                param_530_bits: f260,
            });
            end_towing_with(e);
        }
        72 | 73 => {
            e.set_automata_flag(0x1000_0000, true);
            e.set_automata_flag(0x0800_0000, true);
            e.remove(id == 72);
            end_towing_with(e);
        }
        74 => {
            e.set_automata_flag(0x1000_0000, true);
            t.docking_flag.set(1);
            e.flags430()[0].set(1);
            end_towing_with(e);
            return r;
        }
        75 => {
            e.set_automata_flag(0x1000_0000, true);
            t.queueing_flag.set(1);
            w.speed.set(0.0);
            w.turn_rate.set(0.0);
            end_towing_with(e);
            return r;
        }
        76 => {
            w.speed.set(0.0);
            w.turn_rate.set(0.0);
            end_towing_with(e);
        }
        77 => {
            t.being_towed.set(1);
            e.set_automata_flag(0x1000_0000, true);
        }
        _ => return r,
    }
    end_docking_with(e);
    r
}

/// Runs the base tick. A boat in tow ahead of the facing is released.
/// With both drive commands inactive, a nonzero speed decays by `dt / -1000 * decay` toward 0, never crossing it.
/// Then, when movement is possible, moves with `dt` capped and detects collisions. Returns true.
pub fn do_player_drive_tick_with(e: &dyn WatercraftTickEnv, dt: f32) -> bool {
    e.base_do_player_drive_tick(dt);
    let w = e.wc();
    if let Some(tp) = e.towed_position() {
        let p = w.base_position.get();
        let (dx, dy, dz) = (subss(tp[0], p.x), subss(tp[1], p.y), subss(tp[2], p.z));
        let inv = divss(1.0, len_zyx(dx, dy, dz));
        let f = w.base_orientation.get();
        let a = mulss(mulss(dx, inv), f.x);
        let b = mulss(f.y, mulss(inv, dy));
        let c = mulss(f.z, mulss(inv, dz));
        if addss(c, addss(a, b)) > 0.0 {
            end_towing_with(e);
        }
    }
    if let Some([c0, c1]) = e.drive_commands()
        && c0 == DRIVE_COMMAND_INACTIVE
        && c1 == DRIVE_COMMAND_INACTIVE
    {
        let v = w.speed.get();
        if v != 0.0 {
            let sgn = if v < 0.0 { -1.0f32 } else { 1.0 };
            let nv = addss(mulss(mulss(divss(dt, -1000.0), wc_param(&w, 0x4ec)), sgn), v);
            let nsgn = if nv < 0.0 { -1.0f32 } else { 1.0 };
            w.speed.set(if (nsgn > 0.0) == (sgn > 0.0) { nv } else { 0.0 });
        }
    }
    if e.engine_movement_possible() {
        let l = clamp_step(wc_param(&w, 0x56c), dt);
        e.movement_position_new(l);
        e.engine_detect_collision();
    }
    true
}

/// Returns true straight away below a speed modifier of 1e-5. The age counter runs while a flag is set and past 60000 pushes state 73. A moving boat updates its sound. The tow-rope effect follows the transform while towing and stops otherwise.
/// Then runs the base tick. If it continues: the reverse timer counts, and wakes start (resetting the reverse timer) unless the boat is still (heading and position changes under 0.01 and within the noticeable distance, speed zero). When still, a stillness timer counts up, wakes stop past 250, and past 5000 without any of states 7, 77, 76, 75, 78 or 16, returns false at once.
/// Without states 16, 75, 74, 78 or 77 and the two flags, an expired timer clears flag `0x1_0000` (when on screen and not in 76) or pushes 73. Otherwise, outside 76 and behaviour 7, the timer advances and the AI drive runs (AI motion, movement, collision detection and dock requests), or the boat, stuck on land, pushes 72.
/// Then runs the effect and lighting updates and returns the base's result.
pub fn do_animation_tick_with(e: &dyn WatercraftTickEnv, ticks: u32, dt: f32) -> bool {
    let w = e.wc();
    let t = e.tick();
    if 1e-5 > e.get_speed_modifier() {
        return true;
    }
    if t.tow_boat_flag.get() != 0 {
        t.age.set(addss(t.age.get(), dt));
    }
    if t.age.get() > 60000.0 {
        e.push_state(73);
    }
    if w.speed.get() != 0.0 {
        e.update_active_sound(dt);
    }
    if e.has_towed() {
        let mut tr = identity_transform();
        e.get_transform(&mut tr);
        if e.has_tow_effect() {
            e.tow_effect_set_source_transform(&tr);
            if !e.tow_effect_is_started() {
                e.tow_effect_start();
            }
        }
    } else if e.tow_effect_is_started() {
        e.tow_effect_stop();
    }
    let r = e.base_do_animation_tick(ticks, dt);
    if r {
        t.reverse_time.set(if 0.0 > w.speed.get() { addss(t.reverse_time.get(), dt) } else { 0.0 });
        let nd = e.noticeable_distance();
        let (h, hp) = (w.facing.get(), w.prev_facing.get());
        let dh = len_zyx(subss(h[0], hp[0]), subss(h[1], hp[1]), subss(h[2], hp[2]));
        let mut still = false;
        if 0.01 > dh && w.speed.get() == 0.0 {
            let (p, pp) = (w.position.get(), w.prev_position.get());
            let dp = len_zyx(subss(p[0], pp[0]), subss(p[1], pp[1]), subss(p[2], pp[2]));
            if nd > dp {
                still = true;
                t.still_time.set(addss(t.still_time.get(), dt));
                if t.still_time.get() > 250.0 {
                    e.stop_regular_effects();
                }
                if t.still_time.get() > 5000.0 && ![7, 77, 76, 75, 78, 16].iter().any(|&s| e.find_state_found(s)) {
                    // Returns false, not the base tick's result, and skips the effect and lighting updates.
                    return false;
                }
            }
        }
        if !still {
            start_regular_effects_with(e);
            t.still_time.set(0.0);
        }
        if ![16, 75, 74, 78, 77].iter().any(|&s| e.find_state_found(s))
            && t.being_towed.get() == 0
            && t.tow_boat_flag.get() == 0
        {
            let f434 = t.lifetime_limit.get();
            if f434 != 0.0 && t.lifetime_elapsed.get() > f434 {
                if e.has_watercraft_manager() && e.is_automaton_onscreen() && !e.find_state_found(76) {
                    e.set_automata_flag(0x1_0000, false);
                    t.lifetime_limit.set(0.0);
                } else {
                    e.push_state(73);
                }
            } else if !e.find_state_found(76) && e.get_behavior() != 7 {
                t.lifetime_elapsed.set(addss(t.lifetime_elapsed.get(), dt));
                if e.engine_movement_possible() {
                    let l = clamp_step(wc_param(&w, 0x56c), dt);
                    e.engine_ai_boat_motion(l);
                    e.movement_position_new(l);
                    e.engine_detect_collision();
                    ferry_dock_requests_with(e);
                    ferry_clear_dock_requests_with(e);
                } else if e.on_land() {
                    e.push_state(72);
                }
            }
        }
    }
    e.update_effects();
    e.update_lighting();
    r
}

impl Watercraft {
    /// Delegates to [`do_docking_tick_with`].
    pub fn do_docking_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
        do_docking_tick_with(&LiveWatercraftEnv { this }, dt)
    }
    /// Delegates to [`do_following_tick_with`].
    pub fn do_following_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
        do_following_tick_with(&LiveWatercraftEnv { this }, dt)
    }
    /// Delegates to [`do_undocking_tick_with`].
    pub fn do_undocking_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
        do_undocking_tick_with(&LiveWatercraftEnv { this }, dt)
    }
    /// Delegates to [`ferry_dock_requests_with`].
    pub fn ferry_dock_requests(this: &dyn WatercraftClass) {
        ferry_dock_requests_with(&LiveWatercraftEnv { this });
    }
    /// Delegates to [`do_state_tick_with`].
    pub fn do_state_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
        do_state_tick_with(&LiveWatercraftEnv { this }, dt)
    }
    /// Delegates to [`end_towing_with`].
    pub fn end_towing(this: &dyn WatercraftClass) {
        end_towing_with(&LiveWatercraftEnv { this });
    }
    /// Delegates to [`ferry_switch_active_station_with`].
    pub fn ferry_switch_active_station(this: &dyn WatercraftClass) {
        ferry_switch_active_station_with(&LiveWatercraftEnv { this });
    }
    /// Handles leaving an automata state; see `handle_exit_state_with`.
    pub fn handle_exit_state(this: &dyn WatercraftClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let id = s.map(|s| s.borrow().base().qword_8.trunc::<u32>());
        handle_exit_state_with(&LiveWatercraftEnv { this }, id, &|| {
            this.automaton().handle_exit_state(this.as_class(), s)
        })
    }
    /// Ends docking; see `end_docking_with`.
    pub fn end_docking(this: &dyn WatercraftClass) {
        end_docking_with(&LiveWatercraftEnv { this });
    }
    /// Handles entering an automata state; see `handle_enter_state_with`. The player-drive fields are written into `s` through `apply_player_drive_enter`.
    pub fn handle_enter_state(this: &dyn WatercraftClass, s: &Rc<RefCell<tAutomataState>>) -> bool {
        let id = s.borrow().base().qword_8.trunc::<u32>();
        handle_enter_state_with(
            &LiveWatercraftEnv { this },
            Some(id),
            &|| automaton_handle_enter_state(this, s),
            &|pd: &PlayerDriveEnter| {
                apply_player_drive_enter(s, pd);
            },
        )
    }
    /// Starts the regular effects; see `start_regular_effects_with`.
    pub fn start_regular_effects(this: &dyn WatercraftClass) {
        start_regular_effects_with(&LiveWatercraftEnv { this });
    }
    /// Clears the ferry's dock requests; see `ferry_clear_dock_requests_with`.
    pub fn ferry_clear_dock_requests(this: &dyn WatercraftClass) {
        ferry_clear_dock_requests_with(&LiveWatercraftEnv { this });
    }
    /// Advances the animation by the given ticks; see `do_animation_tick_with`.
    pub fn do_animation_tick(this: &dyn WatercraftClass, ticks: u32, dt: f32) -> bool {
        do_animation_tick_with(&LiveWatercraftEnv { this }, ticks, dt)
    }
    /// Advances player-driven movement by `dt`; see `do_player_drive_tick_with`.
    pub fn do_player_drive_tick(this: &dyn WatercraftClass, dt: f32) -> bool {
        do_player_drive_tick_with(&LiveWatercraftEnv { this }, dt)
    }

    /// `x` is clamped to the drive's input range. It is scaled by 0.91 when above zero, or by the min range cap (-0.455) when not, divided by the bound on its side.
    /// That value is multiplied by pi/2 and passed through `tanf` when the mode flag is 2, or `atanf` otherwise.
    /// The result is scaled by the output cap on its side (the upper cap above zero, the lower cap otherwise), divided by the matching range cap. The min range cap is atan(-0.455 * pi/2), computed here because it is a pure constant.
    /// The final result is clamped to the output cap bounds.
    pub fn acceleration_function(&self, x: &f32) -> f32 {
        acceleration_function_of(&self.drive_parameters.get(), self.throttle_state.get(), *x)
    }
    /// Inverse of the acceleration function; see `acceleration_function_inverse_of`.
    pub fn acceleration_function_inverse(&self, x: &f32) -> f32 {
        acceleration_function_inverse_of(&self.drive_parameters.get(), *x)
    }
}

/// Evaluates the acceleration function on the drive parameters `p` and the mode value `ff50`.
pub fn acceleration_function_of(p: &[f32; 40], ff50: u32, x: f32) -> f32 {
    let prm = |off: usize| p[(off - 0x4e0) / 4];
    let y_min = atanf_(mulss(ACC_X_MIN, ACC_HALF_PI));
    let (lo, hi) = (prm(0x558), prm(0x55c));
    let c = clamp_ss(x, lo, hi);
    let d = if 0.0 < c { hi } else { lo };
    let k = if c > 0.0 { 0.91 } else { ACC_X_MIN };
    let arg = mulss(divss(mulss(c, k), d), ACC_HALF_PI);
    let r = if ff50 == 2 { tanf_(arg) } else { atanf_(arg) };
    let v = divss(mulss(r, if r > 0.0 { prm(0x4fc) } else { prm(0x4f8) }), if r > 0.0 { ACC_Y_MAX } else { y_min });
    clamp_ss(v, prm(0x4f8), prm(0x4fc))
}

/// Evaluates the inverse acceleration function on the drive parameters `p`.
pub fn acceleration_function_inverse_of(p: &[f32; 40], x: f32) -> f32 {
    let prm = |off: usize| p[(off - 0x4e0) / 4];
    let y_min = tanf_(mulss(ACC_X_MIN, ACC_HALF_PI));
    let (lo, hi) = (prm(0x4f8), prm(0x4fc));
    let c = clamp_ss(x, lo, hi);
    let d = if 0.0 < c { hi } else { lo };
    let y = if c > 0.0 { ACC_Y_MAX } else { y_min };
    let v = mulss(atanf_(divss(mulss(y, c), d)), 0.636_619_75);
    let a = mulss(v, if v > 0.0 { prm(0x55c) } else { prm(0x558) });
    let b = divss(a, if v > 0.0 { 0.91 } else { ACC_X_MIN });
    clamp_ss(b, prm(0x558), prm(0x55c))
}

// =============================================================================================
// R-O0-05e: WatercraftManager (constructor, Init, Shutdown, the interface lookup, DoMessage,
// HandleOccupantInserted/Removed, GetPropPositionAndOrientation, LookForBoatsAtPosition,
// AddAutomaton, HandleTuningParametersChanged and the ferry structs) and Watercraft's
// GetCLSID, GetDebugExtraText and destructor. The manager follows AircraftManager
// (aircraft.rs): the base part is `automata`, the virtual calls on `this` go through the
// `&dyn AutomataManagerInterface` the methods take.
// =============================================================================================

/// The manager's class ID. Querying for it returns the manager itself (`watercraft_manager_of` is the cast of the interface pointer).
pub const CLSID_WATERCRAFT_MANAGER: u32 = 0xa98f_9d28;
/// The message Init subscribes to on the message service. `DoMessage` handles it by setting the ferry-routes-done flag to 1.
pub const MSG_WATERCRAFT_MANAGER_B08: u32 = <msg::FerryRoutesDone as MessageId>::ID;
/// The property ID that marks a ferry terminal prop.
pub const PROP_FERRY_TERMINAL: u32 = 0xec39_dd14;
/// The ten properties that put an occupant in the source boat map, in the order
/// `HandleOccupantInserted`
/// and `HandleOccupantRemoved` test them (1276654445, -1407700192, 1813528571, -1944567744,
/// -1407700212, 1276654325, -333958425, 1813525201, -868608221, 1815488572).
pub const PROPS_WATERCRAFT_SOURCE: [u32; 10] = [
    0x4c18_336d,
    0xac18_3320,
    0x6c18_3ffb,
    0x8c18_4040,
    0xac18_330c,
    0x4c18_32f5,
    0xec18_32e7,
    0x6c18_32d1,
    0xcc3a_1723,
    0x6c36_283c,
];
/// The property of the props that go in the lot prop map (-1942409927).
pub const PROP_WATERCRAFT_LOT_PROP: u32 = 0x8c39_2d39;
/// u8 tuning property: the minimum zoom + 1.
pub const PROP_WATERCRAFT_MIN_ZOOM: u32 = 0x4998_c91b;
/// The state `HandleOccupantRemoved` pushes on the boats of a removed terminal or source (73).
const WM_STATE_REMOVED: u32 = 73;
/// Fixed orientation table used by `get_prop_position_and_orientation`, indexed by the prop's orientation.
pub const K_POSSIBLE_ORIENTATIONS: [[f32; 3]; 4] =
    [[0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]];

/// AutoRefCount<T> as a key of the manager's `unordered_maps`: equal by address.
pub struct WcRef<T: ?Sized>(pub Option<Rc<T>>);

impl<T: ?Sized> WcRef<T> {
    /// The pointer (0 for null).
    pub fn addr(&self) -> usize {
        self.0.as_ref().map_or(0, |r| Rc::as_ptr(r).cast::<()>() as usize)
    }
}
impl<T: ?Sized> PartialEq for WcRef<T> {
    fn eq(&self, o: &Self) -> bool {
        self.addr() == o.addr()
    }
}
impl<T: ?Sized> Eq for WcRef<T> {}

/// Hashes a void pointer by the pointer value itself. This port's addresses differ from the game's, so map iteration order follows libc++ over these addresses.
pub struct VoidPtrHash;
impl<T: ?Sized> framework::libcxx::LibcxxHash<WcRef<T>> for VoidPtrHash {
    fn hash(k: &WcRef<T>) -> usize {
        k.addr()
    }
}

/// One ferry route: the ferry, its route info (whose lot references and vectors are released when the route is dropped), and a flag `next_starts_at_other`.
pub struct FerryRouteInformation {
    /// A shared, reference-counted pointer to the watercraft.
    pub ferry: Option<Rc<dyn WatercraftClass>>,
    pub info: TrafficSimulator_FerryRouteInfo,
    /// Which station the next ferry on this route starts at. `CreateFerry` tests and flips it, and reading a route sets it to 1.
    pub next_starts_at_other: u8,
}

impl Clone for FerryRouteInformation {
    /// Cloning a route adds a reference to its ferry and clones its route info.
    fn clone(&self) -> Self {
        Self { ferry: self.ferry.clone(), info: self.info.clone(), next_starts_at_other: self.next_starts_at_other }
    }
}

impl Drop for FerryRouteInformation {
    /// Dropping a route frees its two vectors, then releases the route info's two lot references and the ferry, in that order.
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.info.bytes_40));
        drop(std::mem::take(&mut self.info.route));
        drop(self.info.lot_b.take());
        drop(self.info.lot_a.take());
        drop(self.ferry.take());
    }
}

/// A ferry terminal record, stored as the value of the terminal map keyed by lot.
pub struct FerryTerminalInformation {
    /// Reference-counted handles, null when the terminal is created and when read. `CreateFerry` puts the new ferry in the first one, and the animation tick reads a non-null value as 'this terminal has its ferry'.
    pub docked_boat: Option<Rc<dyn Object>>,
    pub queued_boat: Option<Rc<dyn Object>>,
    /// A list of the ferry routes.
    pub routes: Vec<FerryRouteInformation>,
    /// A shared reference to the terminal prop.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
}

impl Clone for FerryTerminalInformation {
    /// Cloning adds references to the two handles and the last field, and copies the route list element by element.
    fn clone(&self) -> Self {
        Self {
            docked_boat: self.docked_boat.clone(),
            queued_boat: self.queued_boat.clone(),
            routes: self.routes.clone(),
            occupant: self.occupant.clone(),
        }
    }
}

/// Map from lot references to ferry terminal information, hashed with `VoidPtrHash`.
pub type FerryTerminalMap =
    framework::libcxx::UnorderedMap<WcRef<dyn LotInterface>, FerryTerminalInformation, VoidPtrHash>;
/// Map from lot references to a shared occupant, hashed with `VoidPtrHash`.
pub type LotPropMap =
    framework::libcxx::UnorderedMap<WcRef<dyn LotInterface>, Option<Rc<dyn OccupantInterface>>, VoidPtrHash>;
/// Map from occupant references to their watercraft, hashed with `VoidPtrHash`.
pub type SourceBoatMap =
    framework::libcxx::UnorderedMap<WcRef<dyn OccupantInterface>, Option<Rc<dyn WatercraftClass>>, VoidPtrHash>;

thread_local! {
    /// The random source of the most recently initialized manager. Init stores it and Shutdown clears it. It is held as the manager's base part, whose `random` is this member.
    static WATERCRAFT_MP_RANDOM: RefCell<Option<std::rc::Weak<crate::automata::AutomataManager>>> =
        const { RefCell::new(None) };
}

/// Draws use the watercraft manager's random source. If none is set, this panics.
pub fn with_watercraft_manager_random<R>(f: impl FnOnce(&mut RandomSuper) -> R) -> R {
    let m = WATERCRAFT_MP_RANDOM.with(|p| p.borrow().as_ref().and_then(std::rc::Weak::upgrade));
    let m = m.expect("cSC4WatercraftManager::mpRandom null: the original crashes");
    let mut r = m.random.borrow_mut();
    f(&mut r)
}

/// Returns the watercraft manager behind a generic automata manager, or None for any other manager.
/// In this port the object is the COM wrapper `manager_leaves::WatercraftManagerCom`, which holds the class as `m` and derefs to it. The cast goes through that class face, identified by `CLSID_WATERCRAFT_MANAGER`, which the wrapper's query answers with itself.
pub fn watercraft_manager_of(
    m: &Rc<dyn AutomataManagerInterface>,
) -> Option<Rc<crate::manager_leaves::WatercraftManagerCom>> {
    crate::manager_leaves::watercraft_manager_behind(m)
}

/// The occupant a 0x99ef1142/0x99ef1143 message carries (`GetVoid1`, The port's
/// `Object` convention of the base's `DoMessage`, as in aircraft.rs).
fn wm_message_occupant(msg: &framework::message2::MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// Reads a u8 property. If the holder has no such property, returns false and leaves `out` untouched. Otherwise stores the value in `out` and returns true.
fn wm_prop_u8(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint8(out) & 0xff != 0,
        None => false,
    }
}

/// Pushes the removed state (73, with no state data) on a boat of a removed occupant.
fn wm_push_removed_state(w: &dyn WatercraftClass) {
    let a = w.me_automaton().expect("cSC4Watercraft as cISC4Automaton");
    a.push_state(WM_STATE_REMOVED, None, -1.0, false, 0, 0, None);
}

/// Creates a new watercraft automaton: the COM leaf `SC4WatercraftCom` from `automata_leaves.rs`, with its members and base automaton set up. The COM director's watercraft creator uses this.
fn new_watercraft() -> Rc<dyn AutomatonInterface> {
    crate::automata_leaves::SC4WatercraftCom::new() as Rc<dyn AutomatonInterface>
}

/// Computes the position and orientation of a prop occupant. The receiver is not read.
/// Returns false if the occupant is null or is not a prop occupant.
/// The position starts at the occupant's position with y set to the terrain's sea level. The orientation is the table entry for the prop's orientation, normalized.
/// The extent is the prop's bounding box along x when |o.x| > |o.z|, otherwise along z (and along z for NaN).
/// The position moves half the extent along the orientation. With `side`, it moves a third of the extent along the orientation turned 90 degrees, with y left at zero and z negated.
/// Returns true. An orientation past 3 would index past the table and panic.
pub fn get_prop_position_and_orientation(
    occ: Option<&Rc<dyn OccupantInterface>>,
    pos: &mut Vector3,
    orient: &mut Vector3,
    side: bool,
) -> bool {
    let Some(occ) = occ else { return false };
    let mut p = [pos.x, pos.y, pos.z];
    occ.get_position(&mut p);
    pos.x = p[0];
    pos.z = p[2];
    pos.y = terrain().get_sea_level();
    let Some(prop) = occ.as_prop_occupant() else { return false };
    let facing = prop.get_orientation().cast_signed() as isize;
    let o = prop.as_occupant().expect("cISC4PropOccupant slot 3 (no test in the original)");
    let (mut b0, mut b1) = ([0f32; 3], [0f32; 3]);
    o.get_bounding_box(&mut b0, &mut b1);
    prop_offset_with(facing, &b0, &b1, side, pos, orient);
    true
}

/// The float part of the position and orientation computation. It derives the offset from the prop's orientation and bounding box (min `b0`, max `b1`).
pub fn prop_offset_with(
    facing: isize,
    b0: &[f32; 3],
    b1: &[f32; 3],
    side: bool,
    pos: &mut Vector3,
    orient: &mut Vector3,
) {
    let [ox, oy, oz] = K_POSSIBLE_ORIENTATIONS[usize::try_from(facing).expect("orientation past the table")];
    // Uses the x extent only when |ox| > |oz|; otherwise uses the z extent.
    let k = if ox.abs() > oz.abs() { 0 } else { 2 };
    let ext = subss(b1[k], b0[k]);
    let len = sqrtss(addss(mulss(oz, oz), addss(mulss(oy, oy), mulss(ox, ox))));
    let inv = divss(1.0, len);
    let (nx, ny, nz) = (mulss(ox, inv), mulss(oy, inv), mulss(inv, oz));
    orient.x = nx;
    orient.y = ny;
    orient.z = nz;
    let (dx, dy, dz) = if side {
        let l = sqrtss(addss(mulss(nx, nx), addss(0.0, mulss(nz, nz))));
        let r = divss(1.0, l);
        let a = mulss(nz, r);
        let b = mulss(nx, r);
        let c = mulss(r, -0.0);
        let t = divss(ext, 3.0);
        (mulss(a, t), mulss(c, t), f32::from_bits(mulss(t, b).to_bits() ^ 0x8000_0000))
    } else {
        let h = mulss(ext, 0.5);
        (mulss(nx, h), mulss(ny, h), mulss(h, nz))
    };
    pos.x = addss(dx, pos.x);
    pos.y = addss(dy, pos.y);
    pos.z = addss(dz, pos.z);
}

/// The watercraft manager: the automata manager plus ferry terminals keyed by lot, lot props, boat sources, and a list of boats.
pub struct WatercraftManager {
    /// The class of the automata it makes (the watercraft's class ID).
    pub automata_clsid: Cell<u32>,
    pub(crate) st: RefCell<WatercraftManagerState>,
    /// The base automata manager part of the struct, held through a shared reference.
    pub automata: Rc<crate::automata::AutomataManager>,
    pub ferry_terminals: RefCell<FerryTerminalMap>,
    pub lot_props: RefCell<LotPropMap>,
    pub source_boats: RefCell<SourceBoatMap>,
    /// A list of the watercraft, each held as a reference-counted pointer.
    pub boats: RefCell<Vec<Option<Rc<dyn WatercraftClass>>>>,
}

/// Plain-data state of [`WatercraftManager`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct WatercraftManagerState {
    /// Set by a message to the watercraft manager; the animation tick reads it.
    pub routes_refresh_pending: u8,
}

impl WatercraftManager {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&WatercraftManagerState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `routes_refresh_pending` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_routes_refresh_pending(&self, v: u8) {
        self.st.borrow_mut().routes_refresh_pending = v;
    }
}

impl WatercraftManager {
    /// Creates an empty manager around the given automata manager, with no terminals, props, sources or boats, and maps with a max load factor of 1.0. Sets the flag to 0 and three initial values: 25, 17426 and 0x96e75f5.
    pub fn new(automata: Rc<crate::automata::AutomataManager>) -> Self {
        automata.put_exemplar_type(25);
        automata.put_default_group(0x4412);
        Self {
            automata,
            st: RefCell::new(WatercraftManagerState { routes_refresh_pending: 0 }),
            automata_clsid: Cell::new(CLSID_WATERCRAFT),
            ferry_terminals: RefCell::new(framework::libcxx::UnorderedMap::new()),
            lot_props: RefCell::new(framework::libcxx::UnorderedMap::new()),
            source_boats: RefCell::new(framework::libcxx::UnorderedMap::new()),
            boats: RefCell::new(Vec::new()),
        }
    }

    /// Answers the manager's own class ID with itself, adding a reference. Other IDs are passed to the automata manager's query. The returned pointer uses the base's convention: the subobject offset.
    pub fn query_interface(&self, iid: u32) -> Option<usize> {
        if iid == CLSID_WATERCRAFT_MANAGER {
            self.automata.add_ref();
            return Some(0);
        }
        self.automata.query_interface(iid)
    }

    /// Initializes the manager once; later calls do nothing. Runs the automata manager's init, subscribes the ferry-routes message on the message service for the target, and sets the random source to this manager's. If the flag is set, destroys all automata. Sets max count to 500, applies tuning parameters, and marks the manager initialized. Returns true.
    pub fn init(&self, this: &dyn AutomataManagerInterface, target: &framework::message2::TargetRef) -> bool {
        if self.automata.rd(|s| s.initialized) {
            return true;
        }
        self.automata.init(this, target);
        if let Some(ms) = ms2() {
            ms.subscribe::<msg::FerryRoutesDone>(target);
        }
        WATERCRAFT_MP_RANDOM.with(|p| *p.borrow_mut() = Some(Rc::downgrade(&self.automata)));
        if self.automata.rd(|s| s.read_flag) != 0 {
            this.destroy_automata();
        }
        this.set_max_count(500);
        this.handle_tuning_parameters_changed();
        self.automata.put_initialized(true);
        true
    }

    /// If not initialized, does nothing and returns true. Otherwise unsubscribes the message, clears the terminal, source and prop maps (keeping their bucket capacity), and releases the boats from the back of the list. Then runs the automata manager's shutdown, clears the random source, and returns true.
    pub fn shutdown(&self, this: &dyn AutomataManagerInterface, target: &framework::message2::TargetRef) -> bool {
        if !self.automata.rd(|s| s.initialized) {
            return true;
        }
        if let Some(ms) = ms2() {
            ms.unsubscribe::<msg::FerryRoutesDone>(target);
        }
        self.ferry_terminals.borrow_mut().clear();
        self.source_boats.borrow_mut().clear();
        self.lot_props.borrow_mut().clear();
        loop {
            let w = self.boats.borrow_mut().pop();
            match w {
                Some(w) => drop(w),
                None => break,
            }
        }
        self.automata.shutdown(this, target);
        WATERCRAFT_MP_RANDOM.with(|p| *p.borrow_mut() = None);
        true
    }

    /// An occupant-inserted message (0x99ef1142) with a non-null occupant that lacks property 0x029244db calls `handle_occupant_inserted`. An occupant-removed message (0x99ef1143) does the same with `handle_occupant_removed`, but a null occupant is not skipped and causes a crash.
    /// The ferry-routes-done message sets the ferry-routes-done flag.
    /// These three messages are handled and return true; others are not. The automata manager's message handling always runs, and its result is `ORed` into the return value.
    pub fn do_message_2(&self, this: &dyn AutomataManagerInterface, msg: &framework::message2::MessageRef) -> bool {
        let skip = |o: &Rc<dyn OccupantInterface>| {
            let h = o.as_property_holder().expect("cISC4Occupant::AsPropertyHolder (no test in the original)");
            h.has_property(crate::automata::PROP_SKIP_AUTOMATA_TRACKING)
        };
        let handled = msg::match_msg!(msg {
            msg::OccupantInserted(_) => {
                if let Some(o) = wm_message_occupant(msg)
                    && !skip(&o)
                {
                    self.handle_occupant_inserted(&o);
                }
                true
            }
            msg::FerryRoutesDone(_) => {
                self.put_routes_refresh_pending(1);
                true
            }
            msg::OccupantRemoved(_) => {
                let o = wm_message_occupant(msg).expect("GetVoid1 null: the original crashes");
                if !skip(&o) {
                    self.handle_occupant_removed(&o);
                }
                true
            }
            _ => false,
        });
        self.automata.do_message_2(this, msg) | handled
    }

    /// The lot under an occupant: its `GetPosition` into a zeroed vector, then
    /// `spCity->GetLotManager()` ->GetLot(Vector3 const&).
    fn lot_of(occ: &dyn OccupantInterface) -> Option<Rc<dyn LotInterface>> {
        let mut p = [0f32; 3];
        occ.get_position(&mut p);
        let lm = city().get_lot_manager().expect("spCity->GetLotManager (no test in the original)");
        lm.get_lot_by_position(&Vector3 { x: p[0], y: p[1], z: p[2] })
    }

    /// Called when an occupant is inserted. The property holder is queried for each property in turn:
    /// - Ferry terminal property: if the occupant's lot is not yet a terminal and its prop position and orientation can be computed, adds a terminal record for the lot with no ferry and no boat, holding a copy of the occupant.
    /// - Any watercraft source property (checked in order; the first match ends the tests): if the occupant is not yet a boat source, adds it with no boat.
    /// - Lot prop property: computes the position and orientation (result unused), then records the occupant for its lot. An existing entry keeps its occupant.
    ///   The return value is never used. Map insertion, including rehashing, is handled by `framework::libcxx`.
    pub fn handle_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>) {
        let holder = || occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder (no test in the original)");
        if holder().has_property(PROP_FERRY_TERMINAL) {
            let key = WcRef(Self::lot_of(&**occ));
            let found = self.ferry_terminals.borrow().contains(&key);
            if !found {
                let (mut l216, mut l232) = (Vector3::default(), Vector3::default());
                if get_prop_position_and_orientation(Some(occ), &mut l216, &mut l232, false) {
                    let fti = FerryTerminalInformation {
                        docked_boat: None,
                        queued_boat: None,
                        routes: Vec::new(),
                        occupant: Some(occ.clone()),
                    };
                    let pair = fti.clone();
                    self.ferry_terminals.borrow_mut().insert(key, pair);
                }
            }
        }
        if PROPS_WATERCRAFT_SOURCE.iter().any(|&id| holder().has_property(id)) {
            let k = WcRef(Some(occ.clone()));
            let found = self.source_boats.borrow().contains(&k);
            if !found {
                self.source_boats.borrow_mut().insert(k, None);
            }
        }
        if holder().has_property(PROP_WATERCRAFT_LOT_PROP) {
            let (mut l200, mut l216) = (Vector3::default(), Vector3::default());
            get_prop_position_and_orientation(Some(occ), &mut l200, &mut l216, false);
            let key = WcRef(Self::lot_of(&**occ));
            self.lot_props.borrow_mut().insert(key, Some(occ.clone()));
        }
    }

    /// Called when an occupant is removed.
    /// First, finds the first terminal record in map order whose terminal occupant is this one. Each route's ferry is sent state 73, in order. The routes are dropped from the back, the record is erased, and nothing else is done.
    /// Otherwise, if any watercraft source property applies (same order as insert) and the occupant is a boat source, its boat if any is sent state 73, and the record is erased.
    /// Then, if the lot prop property applies, the first lot prop record whose occupant is this one is erased.
    /// The return value is never used.
    pub fn handle_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>) {
        let me = Rc::as_ptr(occ).cast::<()>() as usize;
        let addr_of =
            |o: &Option<Rc<dyn OccupantInterface>>| o.as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize);
        let key = self
            .ferry_terminals
            .borrow()
            .iter()
            .find(|(_, v)| addr_of(&v.occupant) == me)
            .map(|(k, _)| WcRef(k.0.clone()));
        if let Some(key) = key {
            let ferries: Vec<Option<Rc<dyn WatercraftClass>>> = self
                .ferry_terminals
                .borrow()
                .get(&key)
                .map_or(Vec::new(), |v| v.routes.iter().map(|r| r.ferry.clone()).collect());
            for f in ferries.iter().flatten() {
                wm_push_removed_state(&**f);
            }
            drop(ferries);
            loop {
                let r = self.ferry_terminals.borrow_mut().get_mut(&key).and_then(|v| v.routes.pop());
                match r {
                    Some(r) => drop(r),
                    None => break,
                }
            }
            let v = self.ferry_terminals.borrow_mut().remove(&key);
            drop(v);
            return;
        }
        let holder = || occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder (no test in the original)");
        if PROPS_WATERCRAFT_SOURCE.iter().any(|&id| holder().has_property(id)) {
            let k = WcRef(Some(occ.clone()));
            let found = self.source_boats.borrow().get(&k).cloned();
            if let Some(w) = found {
                if let Some(w) = &w {
                    wm_push_removed_state(&**w);
                }
                let v = self.source_boats.borrow_mut().remove(&k);
                drop(v);
            }
        }
        if holder().has_property(PROP_WATERCRAFT_LOT_PROP) {
            let key = self.lot_props.borrow().iter().find(|(_, v)| addr_of(v) == me).map(|(k, _)| WcRef(k.0.clone()));
            if let Some(k) = key {
                let v = self.lot_props.borrow_mut().remove(&k);
                drop(v);
            }
        }
    }

    /// Returns the first boat in the automata list, skipping `except`, whose radius doubled is above its distance from `pos`. The distance is sqrt(dz² + (dy² + dx²)), and NaN never counts as above. Returns None if no boat qualifies.
    pub fn look_for_boats_at_position(
        &self,
        pos: &Vector3,
        except: Option<&dyn WatercraftClass>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let skip = except.map_or(0, |w| std::ptr::from_ref::<dyn WatercraftClass>(w).cast::<()>() as usize);
        let list: Vec<Rc<dyn AutomatonInterface>> = self.automata.automata.borrow().clone();
        for a in list {
            if Rc::as_ptr(&a).cast::<()>() as usize == skip {
                continue;
            }
            let mut p = [0f32; 3];
            a.get_position(&mut p);
            let dy = subss(pos.y, p[1]);
            let dz = subss(pos.z, p[2]);
            let dx = subss(pos.x, p[0]);
            let s = addss(mulss(dy, dy), mulss(dx, dx));
            let d = sqrtss(addss(mulss(dz, dz), s));
            let r = a.get_radius();
            if addss(r, r) > d {
                return Some(a);
            }
        }
        None
    }

    /// Without an automaton, a new watercraft is created first; the base automata manager then adds it.
    pub fn add_automaton(&self, this: &dyn AutomataManagerInterface, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let a = match a {
            Some(a) => a.clone(),
            None => new_watercraft(),
        };
        self.automata.add_automaton(this, Some(&a))
    }

    /// Before the base removal (which always runs), the manager drops its own reference to the boat, in the first place that holds it:
    /// - a ferry (group 0x4400 or 0x4402, checked fresh each test): each route of each ferry terminal is scanned in map order; the matching route's ferry is cleared.
    /// - an occupant in groups 0x4416, 0x4411, 0x440f or 0x440a: the occupant entries are scanned in map order and the matching boat is cleared. A ferry not found among the terminals falls into these tests too.
    /// - if none of those found it and the group is 0x4418: the boat list is searched, the slot is cleared and erased, and every other reference count is unchanged.
    ///   A null automaton goes straight to the base. Pointers compare by address.
    pub fn remove_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        immediate: bool,
    ) -> bool {
        let Some(a2) = a else { return self.automata.remove_automaton(this, None, immediate) };
        let me = Rc::as_ptr(a2).cast::<()>() as usize;
        let addr = |w: &Option<Rc<dyn WatercraftClass>>| w.as_ref().map_or(0, |w| Rc::as_ptr(w).cast::<()>() as usize);
        let class = crate::automata::automaton_class(a2);
        let group =
            || class.get_automata_group_template().expect("GetAutomataGroup (no test in the original)").group_id.get();
        if group() == WM_GROUP_FERRY[0] || group() == WM_GROUP_FERRY[1] {
            let mut found = None;
            for (_, v) in self.ferry_terminals.borrow_mut().iter_mut() {
                if let Some(r) = v.routes.iter_mut().find(|r| addr(&r.ferry) == me) {
                    found = Some(r.ferry.take());
                    break;
                }
            }
            if let Some(w) = found {
                drop(w);
                return self.automata.remove_automaton(this, Some(a2), immediate);
            }
        }
        let in_group = |g: u32| {
            a2.as_occupant().expect("cISC4Automaton::AsOccupant (no test in the original)").is_occupant_group(g)
        };
        if in_group(0x4416) || in_group(0x4411) || in_group(0x440f) || in_group(0x440a) {
            let found = self.source_boats.borrow_mut().iter_mut().find(|(_, v)| addr(v) == me).map(|(_, v)| v.take());
            if let Some(w) = found {
                drop(w);
                return self.automata.remove_automaton(this, Some(a2), immediate);
            }
        }
        if in_group(0x4418) {
            let i = self.boats.borrow().iter().position(|w| addr(w) == me);
            if let Some(i) = i {
                let w = self.boats.borrow_mut()[i].take();
                drop(w);
                self.boats.borrow_mut().remove(i);
                return self.automata.remove_automaton(this, Some(a2), immediate);
            }
        }
        self.automata.remove_automaton(this, Some(a2), immediate)
    }

    /// Sets the max count from the tuning parameters. Without the RM service, returns true. Otherwise finds the tuning exemplar and stores its byte value minus 1 (the byte defaults to 1 when the exemplar is absent). Returns true.
    pub fn handle_tuning_parameters_changed(&self, this: &dyn AutomataManagerInterface) -> bool {
        this.set_max_count(crate::automata::with_tuning_params(|tp| tp.int_params[10]).cast_signed());
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return true };
        let Some(res) = rm.get_resource(&crate::automata::TUNING_EXEMPLAR_KEY, crate::automata::IID_TUNING_EXEMPLAR)
        else {
            return true;
        };
        let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return true };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar slot 6");
        let mut v = 1u8;
        wm_prop_u8(&*h, PROP_WATERCRAFT_MIN_ZOOM, &mut v);
        self.automata.put_min_zoom(v.wrapping_sub(1));
        true
    }
}

/// The C `%3.2f` of the Sprintf in `GetDebugExtraText` (macOS libc: exact decimal, "nan"/"inf").
fn c_fmt_3_2f(v: f64) -> String {
    if v.is_nan() {
        "nan".to_string()
    } else if v.is_infinite() {
        if v < 0.0 { "-inf".to_string() } else { "inf".to_string() }
    } else {
        format!("{v:3.2}")
    }
}

impl Watercraft {
    /// The watercraft's CLSID.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_WATERCRAFT
    }

    /// Builds the debug text: the tow flag, the sizes of the ferry and marina maps, the cell containing the position (starting from -1, -1), then the turn, speed, position and facing. Integers use their low 32 bits and values appear in that order.
    pub fn get_debug_extra_text(&self) -> String {
        let c = city();
        let m = c.get_watercraft_manager().expect("spCity->GetWatercraftManager (no test in the original)");
        let m = watercraft_manager_of(&m).expect("cSC4WatercraftManager (static cast in the original)");
        let (ft, mt) = (
            (m.ferry_terminals.borrow().len().trunc::<u32>()).cast_signed(),
            (m.source_boats.borrow().len().trunc::<u32>()).cast_signed(),
        );
        let (mut cx, mut cz) = (-1i32, -1i32);
        let p = self.position.get();
        c.position_to_cell(p[0], p[2], &mut cx, &mut cz);
        let tow = i32::from(self.towed_boat.borrow().is_some());
        let o = self.facing.get();
        format!(
            "Tow: {}, (FT,MT): ({},{}), (Q,D): ({},{}), Turn: {}, Speed: {}, Cell({:3},{:3}), Pos({},{},{}), Ornt<{},{},{}>",
            tow,
            ft,
            mt,
            i32::from(self.queueing_flag.get()),
            i32::from(self.docking_flag.get()),
            c_fmt_3_2f(f64::from(self.turn_rate.get())),
            c_fmt_3_2f(f64::from(self.speed.get())),
            cx,
            cz,
            c_fmt_3_2f(f64::from(p[0])),
            c_fmt_3_2f(f64::from(p[1])),
            c_fmt_3_2f(f64::from(p[2])),
            c_fmt_3_2f(f64::from(o[0])),
            c_fmt_3_2f(f64::from(o[1])),
            c_fmt_3_2f(f64::from(o[2])),
        )
    }
}

impl Drop for Watercraft {
    /// Releases the owned effects, then the ferry stations from last to first (each route freed and its lot released). The base automaton is dropped last.
    fn drop(&mut self) {
        for e in self.effects.iter_mut().rev() {
            drop(e.get_mut().take());
        }
        drop(std::mem::take(self.neighbor_route.get_mut()));
        drop(self.neighbor_occupant.get_mut().take());
        drop(self.tower_boat.get_mut().take());
        drop(self.towed_boat.get_mut().take());
        for s in [&mut self.current_station, &mut self.second_station, &mut self.first_station] {
            let s = s.get_mut();
            drop(std::mem::take(&mut s.route));
            drop(s.lot.take());
        }
    }
}

/// The drive effect started on command 7 is named "whalefire".
pub const WC_DRIVE_EFFECT_NAME: &str = "whalefire";
/// Group id of the horn effect's occupant group, tested by the drive translation.
pub const WC_GROUP_HORN: u32 = 0x4409;
pub const WC_GROUP_TUG: u32 = 0x4410;

/// What the drive translation asks of its environment, in the order it asks.
pub trait WatercraftDriveEnv {
    /// The speed (`speed`) and the turn rate.
    fn speed(&self) -> &Cell<f32>;
    fn turn(&self) -> &Cell<f32>;
    /// The drive parameters, running up to `random`.
    fn params(&self) -> [f32; 40];
    /// The throttle state (0 idle, 1 reverse, 2 forward).
    fn throttle(&self) -> &Cell<u32>;
    /// Waiting for the tow (`waiting_for_tow`).
    fn f458(&self) -> &Cell<u8>;
    /// The orientation (`base_orientation`).
    fn orientation(&self) -> Vector3;
    /// Gets the automata group, then walks up through parents until one has drive parameters:
    /// found.
    fn group_has_drive_params(&self) -> bool;
    /// Gets the automata group and follows its pointer (the original does not test the pointer).
    fn group_id(&self) -> u32;
    fn acceleration_function(&self, x: f32) -> f32;
    fn acceleration_function_inverse(&self, x: f32) -> f32;
    fn model_effects_update(&self);
    fn model_effects_start(&self, name: &str) -> bool;
    /// `AsOccupant`, then the occupant's `IsOccupantGroup`.
    fn pd_is_occupant_group(&self, group: u32) -> bool;
    /// `GetTransform`.
    fn pd_get_transform(&self, t: &mut Transform);
    /// The effects of `WATERCRAFT_EFFECT_NAMES`, each at base + 0xf58 + 8*i (3 at base + 0xf70, 5
    /// at base + 0xf80).
    fn effect(&self, i: usize) -> Option<Rc<dyn VisualEffectInterface>>;
    /// `towed_boat` is set (the boat in tow).
    fn has_tow(&self) -> bool;
    /// Ends towing.
    fn end_towing(&self);
    /// Sets the desired value and the delta on the speed tween.
    fn speed_tween_set_desired(&self, x: f32, d: f32);
    /// Calls the base automaton's drive-command handling directly, bypassing the watercraft override.
    fn base_translate_player_drive_commands(&self, pd: &mut dyn crate::helicopter::HeliPlayerDrive, dt: f32) -> bool;
}

/// Returns -1 when x is negative, otherwise 1.
fn wc_sign(x: f32) -> f32 {
    if x < 0.0 { -1.0 } else { 1.0 }
}

/// The horn effect block of the drive translation.
fn wc_horn_effect(e: &dyn WatercraftDriveEnv, pd: &dyn crate::helicopter::HeliPlayerDrive) {
    let horn = || e.effect(5);
    if pd.u8_at(0x117) != 0 {
        let fx = horn().expect("+0xf80 tested above");
        if fx.is_started() {
            fx.stop(VisualEffectTransitionType(1));
        } else if e.speed().get() > 0.0 {
            let mut t = identity_transform();
            e.pd_get_transform(&mut t);
            fx.set_source_transform(&t);
            horn().expect("+0xf80").start(VisualEffectTransitionType(0));
        }
    }
    let mut s = e.speed().get();
    // Runs the block below only when s <= 0; NaN does not qualify.
    if !(0.0 < s || s.is_nan())
        && let Some(fx) = horn()
    {
        if fx.is_started() {
            fx.stop(VisualEffectTransitionType(1));
            return;
        }
        s = e.speed().get();
    }
    if s > 0.0
        && let Some(fx) = horn()
        && fx.is_started()
    {
        let mut t = identity_transform();
        e.pd_get_transform(&mut t);
        fx.set_source_transform(&t);
    }
}

/// Translates the player's drive commands into motion. Returns false when no group in the chain has drive parameters.
/// The throttle and drive value come from the forward command (against the forward limit) and the reverse command (against the reverse limit). Speed moves toward the clamped acceleration curve by the acceleration rate times dt, with braking using a multiple of that, or the commands are set from the inverse curve.
/// Command 7 updates the model effects and starts the "whalefire" effect once. The horn effect follows command 7's short press for occupant group 0x4409.
/// Commands 2 and 3 steer the heading by the turn parameters (scaled by dt/1000 per second), clamped to the configured range and copied to the turn value. The tug (group 0x4410), stopped with command 9, ends its tow or waits for one, setting the tow flag and starting the tug effect.
/// Camera values come from the turn (scaled by -0.125), zero, 2π, and the heading derived from the orientation via arccos. The speed tween is set from the absolute speed, and then the base translation gives the result.
pub fn translate_player_drive_commands_with(
    e: &dyn WatercraftDriveEnv,
    pd: &mut dyn crate::helicopter::HeliPlayerDrive,
    dt: f32,
) -> bool {
    if !e.group_has_drive_params() {
        return false;
    }
    let p = e.params();
    let prm = |off: usize| p[(off - 0x4e0) / 4];
    let throttle_value = if pd.f32_at(0xa8) >= prm(0x564) {
        e.throttle().set(2);
        pd.f32_at(0xa8)
    } else if pd.f32_at(0xac) >= prm(0x560) {
        e.throttle().set(1);
        -pd.f32_at(0xac)
    } else {
        e.throttle().set(0);
        0.0
    };
    pd.set_f32_at(0x38, throttle_value);
    if throttle_value != 0.0 {
        let accel_step = mulss(prm(0x508), dt);
        let brake_step = mulss(prm(0x4e0), accel_step);
        let target_speed = e.acceleration_function(pd.f32_at(0x38));
        let cur_speed = e.speed().get();
        let clamped_target = clamp_ss(target_speed, prm(0x4f8), prm(0x4fc));
        if cur_speed != 0.0 && wc_sign(clamped_target) != wc_sign(cur_speed) {
            if cur_speed > 0.0 {
                let d = subss(clamped_target, cur_speed).abs();
                e.speed().set(if d < brake_step { clamped_target } else { subss(cur_speed, brake_step) });
                pd.set_f32_at(0xac, prm(0x560));
            } else {
                let d = addss(cur_speed.abs(), clamped_target.abs());
                e.speed().set(if d < brake_step { clamped_target } else { addss(cur_speed, brake_step) });
                pd.set_f32_at(0xa8, prm(0x564));
            }
        } else {
            let drive_value = pd.f32_at(0x38);
            let s = wc_sign(drive_value);
            if s == wc_sign(cur_speed) {
                if clamped_target.abs() > cur_speed.abs() {
                    let d = subss(clamped_target, cur_speed).abs();
                    e.speed().set(if d < accel_step { clamped_target } else { addss(mulss(s, accel_step), cur_speed) });
                } else if drive_value != 0.0 {
                    let inv_value = e.acceleration_function_inverse(e.speed().get());
                    if cur_speed > 0.0 {
                        pd.set_f32_at(0xa8, inv_value);
                    } else {
                        pd.set_f32_at(0xac, inv_value);
                    }
                }
            } else {
                let step_size = if drive_value < 0.0 { brake_step } else { accel_step };
                let d = subss(clamped_target, cur_speed).abs();
                e.speed().set(if d < step_size { clamped_target } else { addss(mulss(s, step_size), cur_speed) });
            }
        }
    }
    if pd.f32_at(0xc4) >= 0.0 {
        e.model_effects_update();
        if pd.u8_at(0x22b) != 0 && e.model_effects_start(WC_DRIVE_EFFECT_NAME) {
            pd.set_u32_at(0x20c, 0);
            pd.set_u8_at(0x22b, 0);
            pd.set_u32_at(0x1a4, pd.u32_at(0x1a4).wrapping_add(1));
        }
    }
    if e.pd_is_occupant_group(WC_GROUP_HORN) && e.effect(5).is_some() {
        wc_horn_effect(e, pd);
    }
    // Commands 3 and then 2 adjust the turn value; the delta is dt divided by 1000.
    let dts = divss(dt, 1000.0);
    let mut h = pd.f32_at(0x6c);
    let r = pd.f32_at(0xb4);
    if r >= 0.0 && h <= 0.0 {
        let k = prm(0x4e4);
        let mut r = r;
        if -mulss(r, k) > h {
            r = subss(divss(-h, k), dt);
            pd.set_f32_at(0xb4, r);
        }
        h = -mulss(prm(0x4e4), r);
        pd.set_f32_at(0x6c, h);
    } else if h < 0.0 {
        let mut x = mulss(dts, prm(0x4e8));
        if pd.f32_at(0xb0) > 0.0 {
            x = mulss(x, prm(0x4f4));
            pd.set_f32_at(0xb0, 0.0);
        }
        let y = mulss(prm(0x4e8), dts);
        let m = if y > x { y } else { x };
        let h2 = addss(h, m);
        h = if 0.0 < h2 { 0.0 } else { h2 };
        pd.set_f32_at(0x6c, h);
    }
    let r0 = pd.f32_at(0xb0);
    if r0 >= 0.0 && h >= 0.0 {
        let k = prm(0x4e4);
        let mut r0 = r0;
        if h > mulss(r0, k) {
            r0 = addss(divss(h, k), dt);
            pd.set_f32_at(0xb0, r0);
        }
        pd.set_f32_at(0x6c, mulss(prm(0x4e4), r0));
    } else if h > 0.0 {
        let mut x = mulss(dts, prm(0x4e8));
        if pd.f32_at(0xb4) > 0.0 {
            x = mulss(x, prm(0x4f4));
            pd.set_f32_at(0xb4, 0.0);
        }
        let y = mulss(dts, prm(0x4e8));
        let m = if y > x { y } else { x };
        let h2 = subss(h, m);
        pd.set_f32_at(0x6c, if 0.0 > h2 { 0.0 } else { h2 });
    }
    let mut t = identity_transform();
    e.pd_get_transform(&mut t);
    if e.group_id() == WC_GROUP_TUG && e.speed().get() == 0.0 && pd.u8_at(0x119) != 0 {
        if e.has_tow() {
            e.end_towing();
        } else {
            e.f458().set(1);
            if let Some(fx) = e.effect(3)
                && !fx.is_started()
            {
                fx.set_source_transform(&t);
                e.effect(3).expect("+0xf70").start(VisualEffectTransitionType(0));
            }
        }
    }
    if let Some(fx) = e.effect(3)
        && fx.is_started()
    {
        e.effect(3).expect("+0xf70").set_source_transform(&t);
    }
    let turn = clamp_ss(pd.f32_at(0x6c), prm(0x500), prm(0x504));
    pd.set_f32_at(0x6c, turn);
    e.turn().set(turn);
    pd.set_f32_at(0x264, mulss(pd.f32_at(0x6c), -0.125));
    pd.set_f32_at(0x268, 0.0);
    pd.set_u32_at(0x26c, 0x40c9_0fdb);
    let o = e.orientation();
    let c = subss(addss(mulss(o.x, 0.0), mulss(o.y, 0.0)), o.z);
    let s = subss(-o.x, mulss(o.z, 0.0));
    let a = acosf(c);
    const TWO_PI: f32 = f32::from_bits(0x40c9_0fdb);
    pd.set_f32_at(0x270, subss(TWO_PI, if 0.0 < s { a } else { subss(TWO_PI, a) }));
    e.speed_tween_set_desired(e.speed().get().abs(), 0.0);
    e.base_translate_player_drive_commands(pd, dt)
}

impl WatercraftDriveEnv for LiveWatercraftEnv<'_> {
    fn speed(&self) -> &Cell<f32> {
        &self.this.watercraft().speed
    }
    fn turn(&self) -> &Cell<f32> {
        &self.this.watercraft().turn_rate
    }
    fn params(&self) -> [f32; 40] {
        self.this.watercraft().drive_parameters.get()
    }
    fn throttle(&self) -> &Cell<u32> {
        &self.this.watercraft().throttle_state
    }
    fn f458(&self) -> &Cell<u8> {
        &self.this.watercraft().waiting_for_tow
    }
    fn orientation(&self) -> Vector3 {
        self.this.automaton().orientation.get()
    }
    fn group_has_drive_params(&self) -> bool {
        let mut g = self.this.get_automata_group_template();
        while let Some(t) = g {
            if !t.buffer_e8.borrow().is_empty() {
                return true;
            }
            g = t.parent.borrow().clone();
        }
        false
    }
    fn group_id(&self) -> u32 {
        self.this
            .get_automata_group_template()
            .expect("GetAutomataGroup (the original does not test it)")
            .group_id
            .get()
    }
    fn acceleration_function(&self, x: f32) -> f32 {
        self.this.watercraft().acceleration_function(&x)
    }
    fn acceleration_function_inverse(&self, x: f32) -> f32 {
        self.this.watercraft().acceleration_function_inverse(&x)
    }
    fn model_effects_update(&self) {
        self.this.automaton().reg_effects.borrow_mut().update();
    }
    fn model_effects_start(&self, name: &str) -> bool {
        self.this.automaton().reg_effects.borrow_mut().start_named_effects(
            &EngineString::from_str(name),
            VisualEffectTransitionType(0),
            false,
        )
    }
    fn pd_is_occupant_group(&self, group: u32) -> bool {
        WatercraftEnv::is_occupant_group(self, group)
    }
    fn pd_get_transform(&self, t: &mut Transform) {
        WatercraftEnv::get_transform(self, t);
    }
    fn effect(&self, i: usize) -> Option<Rc<dyn VisualEffectInterface>> {
        self.this.watercraft().effects[i].borrow().clone()
    }
    fn has_tow(&self) -> bool {
        self.this.watercraft().towed_boat.borrow().is_some()
    }
    fn end_towing(&self) {
        Watercraft::end_towing(self.this);
    }
    fn speed_tween_set_desired(&self, x: f32, d: f32) {
        let a = self.this.automaton();
        let mut t = a.rd(|s| s.speed_tween);
        crate::automata::tween_set_desired(&mut t, x, d);
        a.put_speed_tween(t);
    }
    fn base_translate_player_drive_commands(&self, pd: &mut dyn crate::helicopter::HeliPlayerDrive, dt: f32) -> bool {
        Automaton::translate_player_drive_commands(pd.commands(), dt)
    }
}

impl Watercraft {
    /// Entry point of the drive translation; delegates to the environment-taking variant.
    pub fn translate_player_drive_commands(
        this: &dyn WatercraftClass,
        pd: &mut dyn crate::helicopter::HeliPlayerDrive,
        dt: f32,
    ) -> bool {
        translate_player_drive_commands_with(&LiveWatercraftEnv { this }, pd, dt)
    }
}

// Terminals are keyed by their lot here, and a route is identified by its index within its terminal. No borrow of the maps is held across a virtual call.

/// Ferry radius used when the route has no ferry.
const WM_FERRY_DEFAULT_RADIUS: f32 = 1.0;
/// Automaton group for a ferry: 0x4400 when the route's kind is 1, otherwise 0x4402.
const WM_FERRY_GROUP: u32 = 0x4400;
/// Spawn position for a ferry: (1, 1, 1), passed with the creation flags `0x1_0002`.
const WM_FERRY_SPAWN_POS: Vector3 = Vector3 { x: 1.0, y: 1.0, z: 1.0 };
const WM_FERRY_CREATE_FLAGS: u32 = 0x1_0002;
/// The version Write puts first and Read accepts whole (older ones go to `ReadInternal`).
const WM_SAVE_VERSION: u16 = 6;

/// Checks that no boat in the list is in the way of cell center `c`. Returns false at the first automaton whose radius is larger than its distance to `c` (the distance is sqrt(dz² + (dy² + dx²)), and NaN is not larger). Returns true if none is.
pub fn boats_clear_of(list: &[Rc<dyn AutomatonInterface>], c: [f32; 3]) -> bool {
    for a in list {
        let mut p = [0f32; 3];
        a.get_position(&mut p);
        let dy = subss(p[1], c[1]);
        let dx = subss(p[0], c[0]);
        let dz = subss(p[2], c[2]);
        let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
        if a.get_radius() > d {
            return false;
        }
    }
    true
}

/// A cell is clear to launch a boat only if the surface water there is navigable at this draft. The cell center, at sea level, must then pass the boat-clearance check.
pub fn clear_to_launch_boat_with(list: &[Rc<dyn AutomatonInterface>], x: i32, z: i32, draft: i32) -> bool {
    let sw = ctx().surface_water();
    if !sw.is_navigable(x, z, draft, None) {
        return false;
    }
    let sea = terrain().get_sea_level();
    let (mut cx, mut cz) = (0f32, 0f32);
    city().cell_center_to_position(x, z, &mut cx, &mut cz);
    boats_clear_of(list, [cx, sea, cz])
}

/// Pushes `pos` out by `radius` along `dir`: each lane is radius times dir, then added to pos.
fn wm_push_out(radius: f32, pos: &Vector3, dir: &Vector3) -> Vector3 {
    Vector3 {
        x: addss(mulss(radius, dir.x), pos.x),
        y: addss(mulss(radius, dir.y), pos.y),
        z: addss(mulss(radius, dir.z), pos.z),
    }
}

/// A station's position, then the orientation, running up to `docked`.
fn wm_station_place(st: &mut FerryStationInformation, pos: &Vector3, dir: &Vector3) {
    st.position_and_direction =
        [pos.x.to_bits(), pos.y.to_bits(), pos.z.to_bits(), dir.x.to_bits(), dir.y.to_bits(), dir.z.to_bits()];
}

/// A station's position and orientation, the two pointers a move call takes.
fn wm_station_pos_dir(st: &FerryStationInformation) -> ([f32; 3], [f32; 3]) {
    let f = |i: usize| f32::from_bits(st.position_and_direction[i]);
    ([f(0), f(1), f(2)], [f(3), f(4), f(5)])
}

impl WatercraftManager {
    /// Writes the manager's state as version 6. Only if the base write succeeds, it writes, in key order:
    /// - the lot/occupant map: its size, then each lot and occupant;
    /// - the occupant set: its size, then each occupant (the boat is not written);
    /// - the ferry terminal map: its size, then for each terminal its lot, occupant, and route count. Each route writes its two lots, a kind value of 0, 1 or -1 (anything else becomes -1), four u16 fields, a byte, two i16 fields and two vectors.
    ///   Returns true if the stream has no error. Keys are this port's addresses, so the iteration order differs from the original's.
    pub fn write(&self, os: &dyn OStream) -> bool {
        use crate::automata::write_gz_serializable;
        use ::av_lib::load_save_help::write_vec_u8;
        os.set_uint16(WM_SAVE_VERSION);
        if self.automata.write(os) {
            let props: Vec<LotProp> = self.lot_props.borrow().iter().map(|(k, v)| (k.0.clone(), v.clone())).collect();
            os.set_sint32(props.len().trunc::<i32>());
            for (lot, occ) in &props {
                write_gz_serializable(os, lot.as_ref());
                write_gz_serializable(os, occ.as_ref());
            }
            let sources: Vec<Option<Rc<dyn OccupantInterface>>> =
                self.source_boats.borrow().keys().map(|k| k.0.clone()).collect();
            os.set_sint32(sources.len().trunc::<i32>());
            for occ in &sources {
                write_gz_serializable(os, occ.as_ref());
            }
            let terminals: Vec<(Option<Rc<dyn LotInterface>>, FerryTerminalInformation)> =
                self.ferry_terminals.borrow().iter().map(|(k, v)| (k.0.clone(), v.clone())).collect();
            os.set_sint32(terminals.len().trunc::<i32>());
            for (lot, t) in &terminals {
                write_gz_serializable(os, lot.as_ref());
                write_gz_serializable(os, t.occupant.as_ref());
                os.set_sint32((t.routes.len().trunc::<u32>()).cast_signed());
                for r in &t.routes {
                    let i = &r.info;
                    write_gz_serializable(os, i.lot_a.as_ref());
                    write_gz_serializable(os, i.lot_b.as_ref());
                    os.set_sint32(match i.int_10 {
                        0 => 0,
                        1 => 1,
                        _ => -1,
                    });
                    os.set_uint16(i.int_14.cast_unsigned().trunc::<u16>());
                    os.set_uint16((i.int_14.cast_unsigned() >> 16) as u16);
                    os.set_uint16(i.int_18.cast_unsigned().trunc::<u16>());
                    os.set_uint16((i.int_18.cast_unsigned() >> 16) as u16);
                    os.set_uint8(i.value_1c.trunc::<u8>());
                    os.set_sint16(i.pair_1e[0]);
                    os.set_sint16(i.pair_1e[1]);
                    write_vec_u8(os, &i.route);
                    write_vec_u8(os, &i.bytes_40);
                }
            }
        }
        !os.get_error()
    }

    /// Reads the manager's state. Reads the version; versions up to 5 go to the base's legacy reader, and any other version except 6 fails.
    /// Version 6: the base reads, and on success the boat list is released from the back. Each map is then cleared and refilled from a shared count (0 before the first) using insert, so a repeated key keeps its first entry. Lots and occupants are read as serializable objects without adding references.
    /// Per route, the kind int is kept only when it is 0 or 1. The u16 and i16 fields are read into the route's block, which is not reset, so an unread value keeps the previous route's. The flag byte is read into a discarded copy, so that field is never set. The block starts zeroed here, and the version defaults to 0 when reading fails.
    /// A negative count or one above the vector limit, or a record cut inside an entry, ends the read with false; only
    /// whole entries are added.
    /// Returns true if the stream has no error.
    pub fn read(&self, this: &dyn AutomataManagerInterface, is: &dyn IStream) -> bool {
        use ::av_lib::load_save_help::{MAX_VECTOR_COUNT, read_vec_u8};
        let refused = |n: i32| n.cast_unsigned() > MAX_VECTOR_COUNT;
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version <= 5 {
            return self.automata.read_internal(this, is, version);
        }
        if version != WM_SAVE_VERSION {
            return false;
        }
        if self.automata.read(this, is) {
            loop {
                let w = self.boats.borrow_mut().pop();
                match w {
                    Some(w) => drop(w),
                    None => break,
                }
            }
            let mut n = 0i32;
            self.lot_props.borrow_mut().clear();
            is.get_sint32(&mut n);
            if refused(n) {
                return false;
            }
            for _ in 0..n {
                let lot: Option<Rc<dyn LotInterface>> =
                    ::av_lib::load_save::read_serializable_as(is, IID_LOT, false).ok().flatten();
                let occ: Option<Rc<dyn OccupantInterface>> =
                    ::av_lib::load_save::read_serializable_as(is, IID_OCCUPANT, false).ok().flatten();
                if is.get_error() {
                    return false;
                }
                self.lot_props.borrow_mut().insert(WcRef(lot), occ);
            }
            self.source_boats.borrow_mut().clear();
            is.get_sint32(&mut n);
            if refused(n) {
                return false;
            }
            for _ in 0..n {
                let occ: Option<Rc<dyn OccupantInterface>> =
                    ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                if is.get_error() {
                    return false;
                }
                self.source_boats.borrow_mut().insert(WcRef(occ), None);
            }
            self.ferry_terminals.borrow_mut().clear();
            is.get_sint32(&mut n);
            if refused(n) {
                return false;
            }
            // The route's data block.
            let (mut f10, mut u, f1c, mut f1e) = (0i32, [0u16; 4], 0u16, [0i16; 2]);
            for _ in 0..n {
                let lot: Option<Rc<dyn LotInterface>> =
                    ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                let mut t = FerryTerminalInformation {
                    docked_boat: None,
                    queued_boat: None,
                    routes: Vec::new(),
                    occupant: None,
                };
                t.occupant = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                let mut nr = 0i32;
                is.get_sint32(&mut nr);
                if refused(nr) || is.get_error() {
                    return false;
                }
                for _ in 0..nr {
                    let mut info = TrafficSimulator_FerryRouteInfo {
                        lot_a: ::av_lib::load_save::read_serializable(is, false).ok().flatten(),
                        lot_b: ::av_lib::load_save::read_serializable(is, false).ok().flatten(),
                        ..Default::default()
                    };
                    let mut k = -1i32;
                    is.get_sint32(&mut k);
                    if (k.cast_unsigned()) < 2 {
                        f10 = k;
                    }
                    for v in &mut u {
                        is.get_uint16(v);
                    }
                    let mut dropped = f1c.trunc::<u8>();
                    is.get_uint8(&mut dropped);
                    is.get_sint16(&mut f1e[0]);
                    is.get_sint16(&mut f1e[1]);
                    if !read_vec_u8(is, &mut info.route) || !read_vec_u8(is, &mut info.bytes_40) {
                        return false;
                    }
                    info.int_10 = f10;
                    info.int_14 = (u32::from(u[0]) | u32::from(u[1]) << 16).cast_signed();
                    info.int_18 = (u32::from(u[2]) | u32::from(u[3]) << 16).cast_signed();
                    info.value_1c = f1c;
                    info.pair_1e = f1e;
                    t.routes.push(FerryRouteInformation { ferry: None, info, next_starts_at_other: 1 });
                }
                let pair = t.clone();
                drop(t);
                self.ferry_terminals.borrow_mut().insert(WcRef(lot), pair);
            }
        }
        !is.get_error()
    }

    /// Checks whether a boat may launch at the given position with the given draft, by checking every automaton in the list with `clear_to_launch_boat_with`.
    pub fn clear_to_launch_boat(&self, x: i32, z: i32, draft: i32) -> bool {
        let list: Vec<Rc<dyn AutomatonInterface>> = self.automata.automata.borrow().clone();
        clear_to_launch_boat_with(&list, x, z, draft)
    }

    /// Creates an automaton at `pos`. Returns none if a boat already sits at that position (checked on a copy, without raising an error) or if the cell is out of bounds. Otherwise creates it through the automata manager with the orientation dropped (passed as 0). The cell is filled in by the position-to-cell conversion before the bounds check.
    #[allow(clippy::too_many_arguments)]
    pub fn create_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        group: u32,
        pos: &Vector3,
        flags: u32,
        key: &PersistResourceKey,
        target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>,
        flags_byte: u8,
        _orientation: Option<&Vector3>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let at = Vector3 { x: pos.x, y: pos.y, z: pos.z };
        if self.look_for_boats_at_position(&at, None).is_some() {
            return None;
        }
        let (mut cx, mut cz) = (0i32, 0i32);
        city().position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        if !city().cell_is_in_bounds(cx, cz) {
            return None;
        }
        self.automata.create_automaton(this, group, pos, flags, key, target, flags_byte, None)
    }

    /// Builds the two stations of a ferry. The radius is the route ferry's radius (1.0 without one). Station `a` is the terminal's prop position pushed out by the radius along its orientation, with the route's first lot and route, flag set to 1, and three fields zeroed. Station `b` starts with its flag at 0, then: if the route's byte is zero, the route's second lot is looked up among the terminals; if not found, `b` is a copy of `a`; if found, `b` takes that terminal's prop placed the same way as `a`. Otherwise the compressed route is read: the first cell where `clear_to_launch_boat` holds with draft 2, together with the cell after it, gives `b` (no lot, the route) at the first cell's centre, with y set to sea level (queried twice) and orientation equal to the difference of the centres with y = 0 (not normalised), and a field set to 2 plus the number of cells passed. Without such a pair, `b` keeps its zeroed fields.
    pub fn create_ferry_struct(
        &self,
        term: &WcRef<dyn LotInterface>,
        route: usize,
        a: &mut FerryStationInformation,
        b: &mut FerryStationInformation,
    ) {
        let (term_occ, ferry, lot_a, lot_b, route_a, route_b, packed) = {
            let m = self.ferry_terminals.borrow();
            let t = m.get(term).expect("hash_map_iterator past the end: the original crashes");
            let r = &t.routes[route];
            (
                t.occupant.clone(),
                r.ferry.clone(),
                r.info.lot_a.clone(),
                r.info.lot_b.clone(),
                r.info.route.clone(),
                r.info.bytes_40.clone(),
                r.info.value_1c.trunc::<u8>() != 0,
            )
        };
        let radius = match &ferry {
            Some(f) => f.me_automaton().expect("cSC4Watercraft as cISC4Automaton").get_radius(),
            None => WM_FERRY_DEFAULT_RADIUS,
        };
        let (mut pos, mut dir) = (Vector3::default(), Vector3::default());
        get_prop_position_and_orientation(term_occ.as_ref(), &mut pos, &mut dir, false);
        let p = wm_push_out(radius, &pos, &dir);
        a.queueing_or_docking = 1;
        a.lot = lot_a;
        a.route.clear();
        a.route.extend_from_slice(&route_a);
        wm_station_place(a, &p, &dir);
        a.docked = 0;
        a.route_skipped = 0;
        a.route_cells_taken = 0;
        b.queueing_or_docking = 0;
        if !packed {
            let other = self.ferry_terminals.borrow().get(&WcRef(lot_b.clone())).map(|t| t.occupant.clone());
            match other {
                None => b.assign(a),
                Some(occ) => {
                    let (mut pos, mut dir) = (Vector3::default(), Vector3::default());
                    get_prop_position_and_orientation(occ.as_ref(), &mut pos, &mut dir, false);
                    let p = wm_push_out(radius, &pos, &dir);
                    b.queueing_or_docking = 1;
                    b.lot = lot_b;
                    b.route.clear();
                    b.route.extend_from_slice(&route_b);
                    wm_station_place(b, &p, &dir);
                    b.docked = 0;
                    b.route_skipped = 0;
                    b.route_cells_taken = 0;
                }
            }
            return;
        }
        let mut rd = RouteReaderState::default();
        rd.set_data(&route_b);
        let mut c0 = UncompressedData::default();
        if !rd.get_next(&route_b, &mut c0) {
            return;
        }
        let mut k = 2i32;
        loop {
            if self.clear_to_launch_boat(i32::from(c0.x), i32::from(c0.z), 2) {
                let mut c1 = UncompressedData::default();
                if !rd.get_next(&route_b, &mut c1) {
                    return;
                }
                let c = city();
                let (mut p0, mut p1) = ([0f32; 3], [0f32; 3]);
                {
                    let [x, _, z] = &mut p0;
                    c.cell_center_to_position(i32::from(c0.x), i32::from(c0.z), x, z);
                }
                {
                    let [x, _, z] = &mut p1;
                    c.cell_center_to_position(i32::from(c1.x), i32::from(c1.z), x, z);
                }
                let d = Vector3 { x: subss(p1[0], p0[0]), y: subss(p1[1], p0[1]), z: subss(p1[2], p0[2]) };
                p0[1] = terrain().get_sea_level();
                // The original also stores this into p1.y, which nothing reads after.
                let _ = terrain().get_sea_level();
                b.queueing_or_docking = 1;
                b.lot = None;
                b.route.clear();
                b.route.extend_from_slice(&route_b);
                wm_station_place(b, &Vector3 { x: p0[0], y: p0[1], z: p0[2] }, &d);
                b.docked = 0;
                b.route_skipped = 0;
                b.route_cells_taken = k;
                return;
            }
            let more = rd.get_next(&route_b, &mut c0);
            k = k.wrapping_add(1);
            if !more {
                return;
            }
        }
    }

    /// Creates a ferry at a terminal. If the terminal has a prop, its cell must lie at least 3 cells inside the city in both x and z, otherwise returns false. Creates an automaton of group 0x4400 if the route's flag is 1, else 0x4402, at (1, 1, 1), with flags `0x1_0002`, no key or target, 0 and no orientation; if creation fails, returns false. A nonzero behaviour gets `push_state(0, None, -1.0, 0, 0, 0, None)`. The boat becomes the route's ferry, and the two stations come from `create_ferry_struct`. If the route's flag is zero, the ferry moves to station `b` and receives station information (`b`, `a`, true), and the other terminal (if any) gets the boat; otherwise it uses station `a`, the pair (`a`, `b`), and this terminal's boat. The route's flag is flipped either way. Returns true. The boat is obtained by querying its interface for the watercraft class ID.
    pub fn create_ferry(
        &self,
        this: &dyn AutomataManagerInterface,
        term: &WcRef<dyn LotInterface>,
        other: Option<&WcRef<dyn LotInterface>>,
        route: usize,
    ) -> bool {
        let (occ, f10) = {
            let m = self.ferry_terminals.borrow();
            let t = m.get(term).expect("hash_map_iterator past the end: the original crashes");
            (t.occupant.clone(), t.routes[route].info.int_10)
        };
        if let Some(o) = &occ {
            let mut p = [0f32; 3];
            o.get_position(&mut p);
            let c = city();
            let (mut cx, mut cz) = (0i32, 0i32);
            c.position_to_cell(p[0], p[2], &mut cx, &mut cz);
            if cx < 3 || cx > c.cell_count_x().wrapping_sub(3) {
                return false;
            }
            if cz < 3 || cz > c.cell_count_z().wrapping_sub(3) {
                return false;
            }
        }
        let group = WM_FERRY_GROUP + if f10 == 1 { 0 } else { 2 };
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let Some(a) = this.create_automaton(group, &WM_FERRY_SPAWN_POS, WM_FERRY_CREATE_FLAGS, &key, None, 0, None)
        else {
            return false;
        };
        if a.get_behavior() != 0 {
            a.push_state(0, None, -1.0, false, 0, 0, None);
        }
        let w = crate::automata::automaton_class_of(&a)
            .and_then(|c| c.as_watercraft())
            .expect("cSC4Watercraft (static cast in the original)");
        if let Some(t) = self.ferry_terminals.borrow_mut().get_mut(term) {
            t.routes[route].ferry = Some(w.clone());
        }
        let (mut sa, mut sb) = (FerryStationInformation::default(), FerryStationInformation::default());
        self.create_ferry_struct(term, route, &mut sa, &mut sb);
        let (ferry, f60) = {
            let m = self.ferry_terminals.borrow();
            let r = &m.get(term).expect("terminal").routes[route];
            (r.ferry.clone(), r.next_starts_at_other)
        };
        if let Some(f) = ferry {
            let fa = f.me_automaton().expect("cSC4Watercraft as cISC4Automaton");
            let boat: Rc<dyn Object> = a.clone();
            if f60 == 0 {
                let (p, d) = wm_station_pos_dir(&sb);
                fa.move_to(Some(&p), Some(&d));
                f.watercraft().ferry_set_station_information(&sb, &sa, true);
                if let Some(o) = other
                    && let Some(t) = self.ferry_terminals.borrow_mut().get_mut(o)
                {
                    t.docked_boat = Some(boat);
                }
            } else {
                let (p, d) = wm_station_pos_dir(&sa);
                fa.move_to(Some(&p), Some(&d));
                f.watercraft().ferry_set_station_information(&sa, &sb, true);
                if let Some(t) = self.ferry_terminals.borrow_mut().get_mut(term) {
                    t.docked_boat = Some(boat);
                }
            }
        }
        if let Some(t) = self.ferry_terminals.borrow_mut().get_mut(term) {
            t.routes[route].next_starts_at_other ^= 1;
        }
        true
    }
}

/// `BoatPriority`'s ferry groups (17408, 17410): priority 0.
const WM_GROUP_FERRY: [u32; 2] = [0x4400, 0x4402];
/// `BoatPriority`'s groups of priority 1 (17428) and 2 (17427); any other boat is 3.
const WM_GROUP_PRIORITY_1: u32 = 0x4414;
const WM_GROUP_PRIORITY_2: u32 = 0x4413;
/// `CreateMarinaBoat`'s moored boat (17430), the only group placed along the prop instead of
/// beside it; `DoAnimationTick` also asks for 17425 (prop `PROPS_WATERCRAFT_SOURCE`[9]) and 17433
/// (`PROPS_WATERCRAFT_SOURCE`[8]).
const WM_GROUP_MARINA: u32 = 0x4416;
const WM_GROUP_MARINA_9: u32 = 0x4411;
const WM_GROUP_MARINA_8: u32 = 0x4419;
/// `PopulateVisibleArea`'s groups: 17432, or 17431 (the towing pair of the driving mode).
const WM_GROUP_VISIBLE: u32 = 0x4418;
const WM_GROUP_VISIBLE_TOW: u32 = 0x4417;
/// `CreateMarinaBoat`'s states: 76 moored, 78 the trip to a neighbor.
const WM_STATE_MOORED: u32 = 76;
const WM_STATE_NEIGHBOR_TRIP: u32 = 78;
/// Neighbour connection type 9 (water), which marina boats look for.
const WM_NEIGHBOR_CONNECTION_WATER: u32 = 9;
/// Bit pattern of 60000.0 stored in a new marina boat's timer field; the following 4 bytes are zeroed. Visible-area boats use 45000.0 instead.
const WM_MARINA_F434: u32 = 0x476a_6000;
const WM_VISIBLE_F434: u32 = 0x472f_c800;

thread_local! {
    /// Time since the last visible-area launch. It starts at 10001.0, above the 10000 threshold, so a first launch is not delayed.
    static WM_TIME_SINCE_LAST_LAUNCH: Cell<f32> = const { Cell::new(10001.0) };
    /// PopulateVisibleArea's siLastEdgeChecked.
    static WM_LAST_EDGE_CHECKED: Cell<i32> = const { Cell::new(0) };
    /// Last-check timestamps for docking-rights cleanup and ferry instantiation; both start at 0.0.
    static WM_DOCKING_RIGHTS_CLEANUP_LAST_CHECK: Cell<f32> = const { Cell::new(0.0) };
}

/// cvttss2si: NaN and out of range give 0x80000000.
fn wm_cvttss2si(f: f32) -> i32 {
    if f.is_nan() || !(-2_147_483_648.0..2_147_483_648.0).contains(&f) { i32::MIN } else { f.trunc_sat::<i32>() }
}

/// Draws a uniform random double from the watercraft manager's random source; returns none when there is no source.
fn wm_random_double() -> Option<f64> {
    let m = WATERCRAFT_MP_RANDOM.with(|p| p.borrow().as_ref().and_then(std::rc::Weak::upgrade))?;
    let mut r = m.random.borrow_mut();
    Some(r.random_double_uniform())
}

/// The identity of a boat as the original compares it (the Watercraft pointer is the
/// AutomatonInterface one): the address of its AutomatonInterface object.
fn wm_boat_addr(w: &dyn WatercraftClass) -> usize {
    match w.me_automaton() {
        Some(a) => Rc::as_ptr(&a).cast::<()>() as usize,
        None => std::ptr::from_ref::<dyn WatercraftClass>(w).cast::<()>() as usize,
    }
}
fn wm_ferry_addr(f: Option<&Rc<dyn WatercraftClass>>) -> usize {
    f.map_or(0, |f| wm_boat_addr(&**f))
}
fn wm_unknown_addr(u: Option<&Rc<dyn Object>>) -> usize {
    u.map_or(0, |u| Rc::as_ptr(u).cast::<()>() as usize)
}
fn wm_lot_addr(l: Option<&Rc<dyn LotInterface>>) -> usize {
    l.map_or(0, |l| Rc::as_ptr(l).cast::<()>() as usize)
}
/// The watercraft behind an automaton of the manager's list, or None when it is not one.
fn wm_watercraft_of(a: &Rc<dyn AutomatonInterface>) -> Option<Rc<dyn WatercraftClass>> {
    crate::automata::automaton_class_of(a).and_then(|c| c.as_watercraft())
}
/// The boat as the `Object` the terminal keeps (reference-counted).
fn wm_boat_unknown(w: &dyn WatercraftClass) -> Rc<dyn Object> {
    (w.me_automaton().expect("cSC4Watercraft as cISC4Automaton")) as _
}

/// The center cell of a cell rect as `GetEdgeCells` and `PopulateVisibleArea` compute it:
/// `(int)(((float)x2 - (float)x1) * 0.5f + (float)x1)`, the same with y.
fn wm_rect_center(r: &GridRect<i32>) -> (i32, i32) {
    let (x1, y1) = (r.x1.to_f32_lossy(), r.y1.to_f32_lossy());
    let cx = wm_cvttss2si(addss(mulss(subss(r.x2.to_f32_lossy(), x1), 0.5), x1));
    let cz = wm_cvttss2si(addss(mulss(subss(r.y2.to_f32_lossy(), y1), 0.5), y1));
    (cx, cz)
}

/// Tests whether a terminal's route `r` matches a route `e` already in use: the first lots must match and, when `e`'s flag is zero, so must the second lots; otherwise the two 16-bit values must match.
fn wm_route_matches(r: &FerryRouteInformation, e: &TrafficSimulator_FerryRouteInfo) -> bool {
    if wm_lot_addr(r.info.lot_a.as_ref()) != wm_lot_addr(e.lot_a.as_ref()) {
        return false;
    }
    if e.value_1c.trunc::<u8>() == 0 {
        wm_lot_addr(r.info.lot_b.as_ref()) == wm_lot_addr(e.lot_b.as_ref())
    } else {
        r.info.pair_1e[0] == e.pair_1e[0] && r.info.pair_1e[1] == e.pair_1e[1]
    }
}

impl WatercraftManager {
    /// The watercraft manager's class ID, 0xa98f9d28.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_WATERCRAFT_MANAGER
    }

    /// A boat's priority for lookahead conflicts. A missing boat gives 3. Ferry groups give 0; the group is re-read for each test. Occupant group 0x4414 gives 1 and 0x4413 gives 2; anything else gives 3.
    pub fn boat_priority(w: Option<&dyn WatercraftClass>) -> i32 {
        let Some(w) = w else { return 3 };
        let group =
            || w.get_automata_group_template().expect("GetAutomataGroup (no test in the original)").group_id.get();
        if group() == WM_GROUP_FERRY[0] {
            return 0;
        }
        if group() == WM_GROUP_FERRY[1] {
            return 0;
        }
        let occ = || w.as_occupant().expect("cSC4Watercraft slot 6 (no test in the original)");
        if occ().is_occupant_group(WM_GROUP_PRIORITY_1) {
            return 1;
        }
        if occ().is_occupant_group(WM_GROUP_PRIORITY_2) {
            return 2;
        }
        3
    }

    /// Fills `out` with the cells along one side of the visible rect's edge. The edge is reduced modulo 4 (C-style remainder). Side 0 runs x1..x2 at y1, side 1 runs y1..y2 at x2, side 2 runs x1..x2 at y2, and side 3 runs y1..y2 at x1, with the far end excluded. A negative remainder adds nothing, because the side is matched as unsigned.
    pub fn get_edge_cells(edge: &mut i32, out: &mut Vec<(i32, i32)>) {
        *edge = edge.wrapping_rem(4);
        let r = ctx().traffic_network_map().get_visible_cell_rect();
        let (cx, cz) = wm_rect_center(&r);
        let _sea = terrain().get_sea_level();
        let (mut px, mut pz) = (0f32, 0f32);
        city().cell_center_to_position(cx, cz, &mut px, &mut pz);
        let (x1, y1, x2, y2) = (r.x1, r.y1, r.x2, r.y2);
        let run = |from: i32, to: i32, out: &mut Vec<(i32, i32)>, cell: &dyn Fn(i32) -> (i32, i32)| {
            let mut v = from;
            while to.wrapping_sub(v) > 0 {
                out.push(cell(v));
                v = v.wrapping_add(1);
            }
        };
        match (*edge).cast_unsigned() {
            0 => run(x1, x2, out, &|x| (x, y1)),
            1 => run(y1, y2, out, &|z| (x2, z)),
            2 => run(x1, x2, out, &|x| (x, y2)),
            3 => run(y1, y2, out, &|z| (x1, z)),
            _ => {}
        }
    }

    /// Returns the body-of-water value for a lot, or 0 if the lot is missing or there is no body-of-water map. Otherwise it reads the map at the corners of the lot's bounding rect, in the order (y1, x1), (y1, x2), (y2, x1), (y2, x2), and returns the first nonzero value, or 0.
    pub fn get_lot_body_of_water(lot: Option<&Rc<dyn LotInterface>>) -> u16 {
        let Some(lot) = lot else { return 0 };
        let sw = ctx().surface_water();
        let Some(g) = sw.get_body_of_water_map() else { return 0 };
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        for (a, b) in [(r.y1, r.x1), (r.y1, r.x2), (r.y2, r.x1), (r.y2, r.x2)] {
            let v = g.get_cell_value(a, b);
            if v != 0 {
                return v;
            }
        }
        0
    }

    /// Lets a boat take a lot's terminal if its boat slot is free. A null boat leaves the slot free. Takes a reference and returns true; if there is no terminal or the slot is taken, returns false.
    pub fn request_permission_to_dock(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        w: Option<&dyn WatercraftClass>,
    ) -> bool {
        let key = WcRef(lot.cloned());
        let mut m = self.ferry_terminals.borrow_mut();
        let Some(t) = m.get_mut(&key) else { return false };
        if t.docked_boat.is_some() {
            return false;
        }
        if let Some(w) = w {
            t.docked_boat = Some(wm_boat_unknown(w));
        }
        true
    }

    /// Asks for the lot's waiting slot in the same way, applying the dock check to the terminal's second boat slot.
    pub fn request_permission_to_wait(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        w: Option<&dyn WatercraftClass>,
    ) -> bool {
        let key = WcRef(lot.cloned());
        let mut m = self.ferry_terminals.borrow_mut();
        let Some(t) = m.get_mut(&key) else { return false };
        if t.queued_boat.is_some() {
            return false;
        }
        if let Some(w) = w {
            t.queued_boat = Some(wm_boat_unknown(w));
        }
        true
    }

    /// Frees the lot's terminal slot holding this (non-null) boat. The reference is released after the map is let go.
    pub fn done_docking(&self, lot: Option<&Rc<dyn LotInterface>>, w: Option<&dyn WatercraftClass>) {
        let me = w.map_or(0, wm_boat_addr);
        let key = WcRef(lot.cloned());
        let old = {
            let mut m = self.ferry_terminals.borrow_mut();
            let Some(t) = m.get_mut(&key) else { return };
            if wm_unknown_addr(t.docked_boat.as_ref()) != me || t.docked_boat.is_none() {
                return;
            }
            t.docked_boat.take()
        };
        drop(old);
    }

    /// Frees the lot's waiting slot in the same way, applying `done_docking` to the terminal's second boat slot.
    pub fn done_queueing(&self, lot: Option<&Rc<dyn LotInterface>>, w: Option<&dyn WatercraftClass>) {
        let me = w.map_or(0, wm_boat_addr);
        let key = WcRef(lot.cloned());
        let old = {
            let mut m = self.ferry_terminals.borrow_mut();
            let Some(t) = m.get_mut(&key) else { return };
            if wm_unknown_addr(t.queued_boat.as_ref()) != me || t.queued_boat.is_none() {
                return;
            }
            t.queued_boat.take()
        };
        drop(old);
    }

    /// Checks whether boat `w`, placed at `v` and scaled by `scale`, collides with any other boat in the automata list, in order. For each other boat, compares the distance between positions, sqrt(dx² + dy² + dz²), with the largest bounding-box extent, computed as max(max(dx, dy), dz). When the larger boat's extent exceeds the distance (`w` wins a tie only if strictly larger), tests the other boat's oriented box at the origin with scale 1.0. Returns the first collision found.
    pub fn collision_detection(
        &self,
        w: &dyn WatercraftClass,
        v: Vector3,
        scale: f32,
    ) -> Option<Rc<dyn WatercraftClass>> {
        let wa: &dyn AutomatonClass = w;
        let obb = crate::automata::AutomataOBB::new(wa, &v, scale);
        let me = wm_boat_addr(w);
        let ext = |b: &dyn WatercraftClass| -> f32 {
            let (mut lo, mut hi) = ([0f32; 3], [0f32; 3]);
            b.as_occupant().expect("cSC4Automaton slot 6").get_bounding_box(&mut lo, &mut hi);
            let (ex, ey, ez) = (subss(hi[0], lo[0]), subss(hi[1], lo[1]), subss(hi[2], lo[2]));
            let m = if ex > ey { ex } else { ey };
            if m > ez { m } else { ez }
        };
        let list: Vec<Rc<dyn AutomatonInterface>> = self.automata.automata.borrow().clone();
        for a in &list {
            if Rc::as_ptr(a).cast::<()>() as usize == me {
                continue;
            }
            let Some(o) = wm_watercraft_of(a) else { continue };
            let (p, q) = (w.watercraft().position.get(), o.watercraft().position.get());
            let dy = subss(p[1], q[1]);
            let dz = subss(p[2], q[2]);
            let dx = subss(p[0], q[0]);
            let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
            let e_this = ext(w);
            let e_other = ext(&*o);
            let big: &dyn WatercraftClass = if e_this > e_other { w } else { &*o };
            if ext(big) > d {
                let oa: &dyn AutomatonClass = &*o;
                let ob = crate::automata::AutomataOBB::new(oa, &Vector3 { x: 0.0, y: 0.0, z: 0.0 }, 1.0);
                if obb.test_for_collision(&ob) {
                    return Some(o);
                }
            }
        }
        None
    }

    /// Creates a marina boat next to a source prop. Returns false if the source's position cannot be read or its cell is not at least 3 cells inside the city in both directions. The position moves half the orientation. The boat is created there (flags `0x1_0002`, no key or target), or 32 units to the side for any group other than 0x4416; if creation fails, returns false. The boat then moves along the orientation by 1.5 times the radius for 0x4416, or else by the radius to the side, and becomes the source's boat. A neighbour-travel boat leaves its behaviour (`push_state` 0 when the behaviour is nonzero), gets states 78 and 76 with time 30000 + 30000 times a random draw (30000 without a random source), and searches for a water route from its cell to each water neighbour connection (the connection cell pulled inside the city). The first route found sets the neighbour route data and returns true. Otherwise, a boat not in state 76 gets its timer set to 60000 with the following field 0, and its last positions set to its current ones. Returns true.
    pub fn create_marina_boat(
        &self,
        this: &dyn AutomataManagerInterface,
        src: &WcRef<dyn OccupantInterface>,
        group: u32,
    ) -> bool {
        let (mut pos, mut dir) = (Vector3::default(), Vector3::default());
        if !get_prop_position_and_orientation(src.0.as_ref(), &mut pos, &mut dir, false) {
            return false;
        }
        let c = city();
        let (mut cx, mut cz) = (0i32, 0i32);
        c.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        if cx < 3 || cx > c.cell_count_x().wrapping_sub(3) {
            return false;
        }
        if cz < 3 || cz > c.cell_count_z().wrapping_sub(3) {
            return false;
        }
        pos.x = addss(mulss(dir.x, 0.5), pos.x);
        pos.y = addss(mulss(0.5, dir.y), pos.y);
        pos.z = addss(mulss(dir.z, 0.5), pos.z);
        let mut at = Vector3 { x: pos.x, y: pos.y, z: pos.z };
        if group != WM_GROUP_MARINA {
            let inv = divss(1.0, sqrtss(addss(addss(0.0, mulss(dir.z, dir.z)), mulss(dir.x, dir.x))));
            let sz = mulss(mulss(dir.z, inv), 32.0);
            let sy = mulss(mulss(inv, -0.0), 32.0);
            let sx = mulss(mulss(dir.x, inv), 32.0);
            at.x = addss(pos.x, sz);
            at.y = addss(sy, pos.y);
            at.z = subss(pos.z, sx);
        }
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let Some(a) = this.create_automaton(group, &at, WM_FERRY_CREATE_FLAGS, &key, None, 0, None) else {
            return false;
        };
        if group == WM_GROUP_MARINA {
            let r = a.get_radius();
            pos.x = addss(mulss(mulss(dir.x, r), 1.5), pos.x);
            pos.y = addss(mulss(mulss(dir.y, r), 1.5), pos.y);
            pos.z = addss(mulss(mulss(r, dir.z), 1.5), pos.z);
        } else {
            let inv = divss(1.0, sqrtss(addss(addss(0.0, mulss(dir.z, dir.z)), mulss(dir.x, dir.x))));
            let sz = mulss(dir.z, inv);
            let sx = mulss(dir.x, inv);
            let sy = mulss(inv, -0.0);
            let r = a.get_radius();
            pos.x = addss(mulss(sz, r), pos.x);
            pos.y = addss(mulss(sy, r), pos.y);
            pos.z = subss(pos.z, mulss(sx, r));
        }
        a.move_to(Some(&[pos.x, pos.y, pos.z]), Some(&[dir.x, dir.y, dir.z]));
        let w = wm_watercraft_of(&a).expect("cSC4Watercraft (static cast in the original)");
        let old = {
            let mut m = self.source_boats.borrow_mut();
            let slot = m.get_mut(src).expect("hash_map_iterator past the end: the original crashes");
            if wm_ferry_addr(slot.as_ref()) == wm_boat_addr(&*w) { None } else { slot.replace(w.clone()) }
        };
        drop(old);
        if Watercraft::is_neighbor_travel_boat(&*w) {
            if a.get_behavior() != 0 {
                a.push_state(0, None, -1.0, false, 0, 0, None);
            }
            a.push_state(WM_STATE_NEIGHBOR_TRIP, None, -1.0, false, 0, 0, None);
            let t = match wm_random_double() {
                None => 30000.0,
                Some(d) => addss(mulss(d.to_f32_lossy(), 30000.0), 30000.0),
            };
            a.push_state(WM_STATE_MOORED, None, t, false, 0, 0, None);
            let (mut nx, mut nz) = (0i32, 0i32);
            c.position_to_cell(pos.x, pos.z, &mut nx, &mut nz);
            let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
            ctx()
                .neighbors_sim()
                .get_connections_of_type(NeighborsSimulator_ConnectionType(WM_NEIGHBOR_CONNECTION_WATER), &mut conns);
            let mut routed = false;
            for conn in &conns {
                let mut route: Vec<u8> = Vec::new();
                let (mut ex, mut ez) = (0i32, 0i32);
                conn.get_connection_cell(&mut ex, &mut ez);
                if ex < 0 {
                    ex += 1;
                }
                if ex == c.cell_count_x() {
                    ex -= 1;
                }
                if ez < 0 {
                    ez += 1;
                }
                if ez == c.cell_count_z() {
                    ez -= 1;
                }
                let boat = self.source_boats.borrow().get(src).cloned().flatten();
                if let Some(b) = boat {
                    let ts = ctx().traffic_sim();
                    if ts.get_water_route(nx, nz, ex, ez, &mut route) {
                        let copy = route.clone();
                        Watercraft::set_nbr_route_data(&*b, &copy, src.0.as_ref());
                        routed = true;
                    }
                }
                drop(route);
                if routed {
                    break;
                }
            }
            drop(conns);
            if routed {
                return true;
            }
        }
        if a.get_behavior() != WM_STATE_MOORED {
            a.push_state(WM_STATE_MOORED, None, -1.0, false, 0, 0, None);
            let boat = self.source_boats.borrow().get(src).cloned().flatten();
            if let Some(b) = boat {
                let wc = b.watercraft();
                wc.lifetime_limit.set(f32::from_bits(WM_MARINA_F434));
                wc.lifetime_elapsed.set(0.0);
                wc.prev_position.set(wc.position.get());
                wc.prev_facing.set(wc.facing.get());
            }
        }
        true
    }

    /// Populates the visible area. If the time since the last launch is below 10000, it only adds `dt`. Otherwise, if there are at most 5 boats in the visible list and the tow list is not empty: outside driving mode, a random draw above 0.1 gives up; in driving mode, a draw above 0.05 gives up, and a second draw above 0.5 makes the boat a tow (group 0x4417, else 0x4418). The target is the visible rect's centre, found as in `get_edge_cells`, with its centre cell at sea level. It scans the edge from the last edge checked, then the next one. For the first edge cell that is in bounds and clear to launch (draft 2) and where creation succeeds (centre at sea level, flags `0x1_0002`), it resets the time since launch to 0, faces the boat towards the target using the offset normalised as ((dx² + dy²) + dz²), sets the timer to 45000 with the following field 0, sets the tow flag (stored as one byte), and appends the boat to the visible list.
    pub fn populate_visible_area(&self, this: &dyn AutomataManagerInterface, dt: f32) {
        let t = WM_TIME_SINCE_LAST_LAUNCH.with(std::cell::Cell::get);
        if t < 10000.0 {
            WM_TIME_SINCE_LAST_LAUNCH.with(|c| c.set(addss(t, dt)));
            return;
        }
        if self.boats.borrow().len() > 5 || self.lot_props.borrow().is_empty() {
            return;
        }
        // Driving mode is read through the manager interface.
        let tow = if this.is_driving_mode() {
            match wm_random_double() {
                None => false,
                Some(d) => {
                    if d > f64::from(0.05f32) {
                        return;
                    }
                    wm_random_double().is_some_and(|d| d > 0.5)
                }
            }
        } else {
            if let Some(d) = wm_random_double()
                && d > f64::from(0.1f32)
            {
                return;
            }
            false
        };
        let r = ctx().traffic_network_map().get_visible_cell_rect();
        let (cx, cz) = wm_rect_center(&r);
        let sea = terrain().get_sea_level();
        let c = city();
        let (mut ox, mut oz) = (0f32, 0f32);
        c.cell_center_to_position(cx, cz, &mut ox, &mut oz);
        let mut cells: Vec<(i32, i32)> = Vec::new();
        let mut e = WM_LAST_EDGE_CHECKED.with(std::cell::Cell::get);
        Self::get_edge_cells(&mut e, &mut cells);
        WM_LAST_EDGE_CHECKED.with(|c| c.set(e.wrapping_add(1)));
        for &(x, z) in &cells {
            if !c.cell_is_in_bounds(x, z) || !self.clear_to_launch_boat(x, z, 2) {
                continue;
            }
            let (mut px, mut pz) = (0f32, 0f32);
            c.cell_center_to_position(x, z, &mut px, &mut pz);
            let py = terrain().get_sea_level();
            let pos = Vector3 { x: px, y: py, z: pz };
            let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            let group = if tow { WM_GROUP_VISIBLE_TOW } else { WM_GROUP_VISIBLE };
            let Some(a) = this.create_automaton(group, &pos, WM_FERRY_CREATE_FLAGS, &key, None, 0, None) else {
                continue;
            };
            WM_TIME_SINCE_LAST_LAUNCH.with(|c| c.set(0.0));
            let dx = subss(ox, px);
            let dy = subss(sea, py);
            let dz = subss(oz, pz);
            let inv = divss(1.0, sqrtss(addss(addss(mulss(dx, dx), mulss(dy, dy)), mulss(dz, dz))));
            let dir = [mulss(dx, inv), mulss(dy, inv), mulss(inv, dz)];
            a.move_to(Some(&[px, py, pz]), Some(&dir));
            let w = wm_watercraft_of(&a).expect("cSC4Watercraft (static cast in the original)");
            let wc = w.watercraft();
            wc.lifetime_limit.set(f32::from_bits(WM_VISIBLE_F434));
            wc.lifetime_elapsed.set(0.0);
            wc.tow_boat_flag.set(u8::from(tow));
            self.boats.borrow_mut().push(Some(w.clone()));
            break;
        }
    }

    /// Finds a creation point for a group at a centre position. Returns false if the manager cannot create the group. Takes the body-of-water map, then the lot at the centre. If the lot has a terminal or a lot prop, the point is the prop position pushed out by twice its orientation times the cell width, provided that cell is clear to launch (draft 2); the point is that cell's centre at sea level, and the orientation goes to `dir_out`. Otherwise it spirals outward from the centre's cell over the city, clamped at 0. Without a lot, cells nearer than the radius (distance to the cell centre at y 0) are skipped. An in-bounds cell takes the body of water (the lot's, else the first nonzero map value met, queried twice). If it is clear to launch and its body matches, the search ends there. The first clear cell of a different body is kept as a fallback. The point found must pass the in-bounds check with the cell numbers as floats, and is the cell centre at sea level.
    #[allow(clippy::too_many_arguments)]
    pub fn get_random_creation_point(
        &self,
        group: u32,
        center: &Vector3,
        radius: f32,
        _a3: f32,
        out: &mut Vector3,
        _flags: u32,
        dir_out: Option<&mut Vector3>,
    ) -> bool {
        // Checks the group through the automaton's own implementation; the watercraft manager does not override it.
        if !self.automata.can_create_group(group) {
            return false;
        }
        let grid = ctx().surface_water().get_body_of_water_map();
        let c = city();
        let lot = c.get_lot_manager().expect("spCity->GetLotManager (not tested)").get_lot_by_position(center);
        let mut body: u16 = 0;
        if let Some(l) = &lot {
            let key = WcRef(Some(l.clone()));
            let terminal = self.ferry_terminals.borrow().get(&key).map(|t| t.occupant.clone());
            let occ = match terminal {
                Some(o) => Some(o),
                None => self.lot_props.borrow().get(&key).cloned(),
            };
            if let Some(occ) = occ {
                let (mut pos, mut dir) = (Vector3::default(), Vector3::default());
                get_prop_position_and_orientation(occ.as_ref(), &mut pos, &mut dir, false);
                let (dx, dy, dz) = (addss(dir.x, dir.x), addss(dir.y, dir.y), addss(dir.z, dir.z));
                let cw = c.cell_width_x();
                pos.x = addss(mulss(dx, cw), pos.x);
                pos.y = addss(mulss(dy, cw), pos.y);
                pos.z = addss(mulss(dz, cw), pos.z);
                body = Self::get_lot_body_of_water(Some(l));
                let (mut cx, mut cz) = (0i32, 0i32);
                c.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
                if self.clear_to_launch_boat(cx, cz, 2) {
                    c.cell_center_to_position(cx, cz, &mut out.x, &mut out.z);
                    out.y = terrain().get_sea_level();
                    if let Some(d) = dir_out {
                        d.x = dir.x;
                        d.y = dir.y;
                        d.z = dir.z;
                    }
                    return true;
                }
            }
        }
        let (mut cx, mut cz) = (0i32, 0i32);
        c.position_to_cell(center.x, center.z, &mut cx, &mut cz);
        let ccx = c.cell_count_x();
        let ccz = c.cell_count_z();
        let mut it = SpiralIterator {
            cur_x: cx,
            cur_z: cz,
            leg_end_x: cx.wrapping_add(1),
            leg_end_z: cz,
            min_x: 0,
            min_z: 0,
            max_x: ccx.max(0),
            max_z: ccz.max(0),
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
        };
        let (mut x, mut z) = (cx, cz);
        if !it.get_next(&mut x, &mut z) {
            return false;
        }
        let cell_body =
            |x: i32, z: i32| grid.as_ref().expect("GetBodyOfWaterMap null: the original crashes").get_cell_value(x, z);
        let (mut bx, mut bz) = (-1i32, -1i32);
        loop {
            let mut p = [0f32; 3];
            {
                let [px, _, pz] = &mut p;
                c.cell_center_to_position(x, z, px, pz);
            }
            let check = if lot.is_none() {
                let dy = subss(p[1], center.y);
                let dz = subss(p[2], center.z);
                let dx = subss(p[0], center.x);
                let d = sqrtss(addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx))));
                !(radius > d)
            } else {
                true
            };
            if check && c.cell_is_in_bounds(x, z) {
                if body == 0 {
                    body = if cell_body(x, z) == 0 { 0 } else { cell_body(x, z) };
                }
                if self.clear_to_launch_boat(x, z, 2) {
                    if body == cell_body(x, z) {
                        return Self::finish_creation_point(&*c, x, z).map(|p| *out = p).is_some();
                    }
                    if bx == -1 {
                        bx = x;
                        bz = z;
                    }
                }
            }
            if !it.get_next(&mut x, &mut z) {
                break;
            }
        }
        if bx == -1 {
            return false;
        }
        Self::finish_creation_point(&*c, bx, bz).map(|p| *out = p).is_some()
    }

    /// Final step of the creation-point search: if the cell numbers, converted to float, fail the in-bounds check, returns none. Otherwise returns the cell centre at sea level.
    fn finish_creation_point(c: &dyn CityInterface, x: i32, z: i32) -> Option<Vector3> {
        if !c.location_is_in_bounds(x.to_f32_lossy(), z.to_f32_lossy()) {
            return None;
        }
        let (mut px, mut pz) = (0f32, 0f32);
        c.cell_center_to_position(x, z, &mut px, &mut pz);
        Some(Vector3 { x: px, y: terrain().get_sea_level(), z: pz })
    }

    /// Runs one animation tick. The simulation speed modifier is recalculated first. If paused, only the base tick runs. Otherwise, in order: docking-rights cleanup (every 60000 ms), lookahead conflicts (outside driving mode), the visible-area population for `dt`, the ferry routes refresh (when its flag is set), ferry instantiation (every 35000 ms, outside driving mode), marina boats, and the base automaton tick, whose result is returned. The maps are walked over a snapshot of their keys, so nothing is inserted or erased while they run.
    pub fn do_animation_tick(&self, this: &dyn AutomataManagerInterface, ticks: u32, dt: f32) -> bool {
        crate::automata::calculate_sim_speed_modifier();
        if crate::automata::sim_speed_paused() {
            return self.automata.do_animation_tick(this, ticks, dt);
        }
        let t = WM_DOCKING_RIGHTS_CLEANUP_LAST_CHECK.with(std::cell::Cell::get);
        if t < 60000.0 {
            WM_DOCKING_RIGHTS_CLEANUP_LAST_CHECK.with(|c| c.set(addss(t, dt)));
        } else {
            WM_DOCKING_RIGHTS_CLEANUP_LAST_CHECK.with(|c| c.set(0.0));
            self.clean_up_docking_rights();
        }
        // Driving mode is read through the manager interface.
        if !this.is_driving_mode() {
            self.resolve_lookahead_conflicts();
        }
        self.populate_visible_area(this, dt);
        if self.rd(|s| s.routes_refresh_pending) != 0 {
            self.put_routes_refresh_pending(0);
            self.refresh_ferry_routes();
        }
        let t = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.wm_ferry_instantiation_last_check));
        if t < 35000.0 {
            THREAD_STATE.with(|tls| tls.wm_ferry_instantiation_last_check.set(addss(t, dt)));
        } else {
            THREAD_STATE.with(|tls| tls.wm_ferry_instantiation_last_check.set(0.0));
            if !this.is_driving_mode() {
                self.instantiate_ferries(this);
            }
        }
        self.launch_marina_boats(this);
        self.automata.do_animation_tick(this, ticks, dt)
    }

    fn terminal_keys(&self) -> Vec<WcRef<dyn LotInterface>> {
        self.ferry_terminals.borrow().keys().map(|k| WcRef(k.0.clone())).collect()
    }

    /// Releases docking rights held by terminals whose boat (in either slot) is no route's ferry in any terminal.
    fn clean_up_docking_rights(&self) {
        for k in &self.terminal_keys() {
            let (f0, f8) = match self.ferry_terminals.borrow().get(k) {
                Some(t) => (wm_unknown_addr(t.docked_boat.as_ref()), wm_unknown_addr(t.queued_boat.as_ref())),
                None => continue,
            };
            if f0 == 0 && f8 == 0 {
                continue;
            }
            let (mut docked, mut queued) = (false, false);
            for (_, u) in self.ferry_terminals.borrow().iter() {
                for r in &u.routes {
                    let a = wm_ferry_addr(r.ferry.as_ref());
                    if f0 == a {
                        docked = true;
                    }
                    if f8 == a {
                        queued = true;
                    }
                }
            }
            if f0 != 0 && !docked {
                let old = self.ferry_terminals.borrow_mut().get_mut(k).and_then(|t| t.docked_boat.take());
                drop(old);
            }
            if !queued {
                let old = self.ferry_terminals.borrow_mut().get_mut(k).and_then(|t| t.queued_boat.take());
                drop(old);
            }
        }
    }

    /// Resolves lookahead conflicts. For each boat with lookahead cells, it compares against every other boat with lookahead cells. When the first boat has at least two cells, it checks every pair of cells except the last of each list. If the same cell (x, z) is shared and either boat has a nonzero priority, the lookahead cell is invalidated on the boat with the larger priority number (the other boat on a tie), and the search moves on to the next boat. Two priority-0 boats instead push state 73 on the first boat and continue.
    fn resolve_lookahead_conflicts(&self) {
        let list: Vec<Rc<dyn AutomatonInterface>> = self.automata.automata.borrow().clone();
        let boats: Vec<Option<Rc<dyn WatercraftClass>>> = list.iter().map(wm_watercraft_of).collect();
        for o in boats.iter().flatten() {
            if o.watercraft().travel_points.borrow().is_empty() {
                continue;
            }
            let p19 = Self::boat_priority(Some(&**o));
            'inner: for n in boats.iter().flatten() {
                if wm_boat_addr(&**n) == wm_boat_addr(&**o) {
                    continue;
                }
                let nc = n.watercraft().travel_points.borrow().len().wrap::<i64>();
                if nc == 0 {
                    continue;
                }
                let oc = (o.watercraft().travel_points.borrow().len().wrap::<i64>()).trunc::<i32>();
                let p27 = Self::boat_priority(Some(&**n));
                if oc < 2 {
                    continue;
                }
                let either = p27 | p19;
                let n_last = i64::from((nc - 1).trunc::<i32>());
                let o_last = i64::from(oc - 1);
                let mut i = 0i64;
                loop {
                    if nc.trunc::<i32>() >= 2 {
                        let mut j = 0i64;
                        loop {
                            let same = {
                                let (ov, nv) =
                                    (o.watercraft().travel_points.borrow(), n.watercraft().travel_points.borrow());
                                match (ov.buf.get(i.wrap::<usize>()), nv.buf.get(j.wrap::<usize>())) {
                                    (Some(a), Some(b)) => a.x == b.x && a.z == b.z,
                                    _ => false,
                                }
                            };
                            if same {
                                if either != 0 {
                                    if p19 > p27 {
                                        o.watercraft().invalidate_lookahead_cell(i.trunc::<i32>());
                                    } else {
                                        n.watercraft().invalidate_lookahead_cell(j.trunc::<i32>());
                                    }
                                    continue 'inner;
                                }
                                o.me_automaton().expect("cSC4Watercraft as cISC4Automaton").push_state(
                                    WM_STATE_REMOVED,
                                    None,
                                    -1.0,
                                    false,
                                    0,
                                    0,
                                    None,
                                );
                            }
                            j += 1;
                            if j >= n_last {
                                break;
                            }
                        }
                    }
                    i += 1;
                    if i >= o_last {
                        break;
                    }
                }
            }
        }
    }

    /// Refreshes the ferry routes from the traffic simulator's routes in use. Each route whose first lot has a terminal updates the terminal's matching route with the lots (18 bytes of lot and route data and two vectors). If there is a ferry, it sets the station information (`a`, `b`, false) from a new station pair. Without a match, the route is appended with no ferry and a zero flag. Afterwards, each terminal route that matches no route in use pushes state 73 on its ferry and is removed.
    fn refresh_ferry_routes(&self) {
        let ts = city().get_traffic_simulator().expect("spCity->GetTrafficSimulator (not tested)");
        let mut routes: Vec<TrafficSimulator_FerryRouteInfo> = Vec::new();
        ts.get_ferry_routes_in_use(&mut routes);
        for e in &routes {
            let key = WcRef(e.lot_a.clone());
            let found = match self.ferry_terminals.borrow().get(&key) {
                None => continue,
                Some(t) => t.routes.iter().position(|r| wm_route_matches(r, e)),
            };
            match found {
                None => {
                    let fri = FerryRouteInformation { ferry: None, info: e.clone(), next_starts_at_other: 0 };
                    if let Some(t) = self.ferry_terminals.borrow_mut().get_mut(&key) {
                        t.routes.push(fri);
                    }
                }
                Some(i) => {
                    let ferry = {
                        let mut m = self.ferry_terminals.borrow_mut();
                        let r = &mut m.get_mut(&key).expect("terminal").routes[i];
                        r.info.lot_a = e.lot_a.clone();
                        r.info.lot_b = e.lot_b.clone();
                        r.info.int_10 = e.int_10;
                        r.info.int_14 = e.int_14;
                        r.info.int_18 = e.int_18;
                        r.info.value_1c = e.value_1c;
                        r.info.pair_1e = e.pair_1e;
                        r.info.route = e.route.clone();
                        r.info.bytes_40 = e.bytes_40.clone();
                        r.ferry.clone()
                    };
                    if let Some(f) = ferry {
                        let (mut sa, mut sb) = (FerryStationInformation::default(), FerryStationInformation::default());
                        self.create_ferry_struct(&key, i, &mut sa, &mut sb);
                        f.watercraft().ferry_set_station_information(&sa, &sb, false);
                    }
                }
            }
        }
        for k in &self.terminal_keys() {
            let mut i = 0usize;
            loop {
                let (keep, ferry) = {
                    let m = self.ferry_terminals.borrow();
                    let Some(t) = m.get(k) else { break };
                    let Some(r) = t.routes.get(i) else { break };
                    (routes.iter().any(|e| wm_route_matches(r, e)), r.ferry.clone())
                };
                if keep {
                    i += 1;
                    continue;
                }
                if let Some(f) = &ferry {
                    wm_push_removed_state(&**f);
                }
                drop(ferry);
                let removed = self.ferry_terminals.borrow_mut().get_mut(k).map(|t| t.routes.remove(i));
                drop(removed);
            }
        }
        drop(routes);
    }

    /// Instantiates ferries. Each terminal without a boat whose lot condition is 0 gets a ferry for each route that has none, unless the route's second lot has a terminal whose lot condition is nonzero.
    fn instantiate_ferries(&self, this: &dyn AutomataManagerInterface) {
        for k in &self.terminal_keys() {
            let docked = self.ferry_terminals.borrow().get(k).is_none_or(|t| t.docked_boat.is_some());
            if docked {
                continue;
            }
            let Some(lot) = k.0.clone() else { continue };
            if lot.get_condition().0 != 0 {
                continue;
            }
            let mut i = 0usize;
            loop {
                let r = {
                    let m = self.ferry_terminals.borrow();
                    m.get(k).and_then(|t| t.routes.get(i).map(|r| (r.ferry.is_none(), r.info.lot_b.clone())))
                };
                let Some((no_ferry, other)) = r else { break };
                if no_ferry {
                    let ok = WcRef(other);
                    let found = self.ferry_terminals.borrow().contains(&ok);
                    let busy =
                        found && ok.0.as_ref().expect("null terminal lot: the original crashes").get_condition().0 != 0;
                    if !busy {
                        self.create_ferry(this, k, if found { Some(&ok) } else { None }, i);
                    }
                }
                i += 1;
            }
        }
    }

    /// Launches marina boats. Each source without a boat gets a marina boat with group 0x4411 when its holder's ID is 0x6c36283c, 0x4419 when it is 0xcc3a1723, and 0x4416 otherwise.
    fn launch_marina_boats(&self, this: &dyn AutomataManagerInterface) {
        let keys: Vec<WcRef<dyn OccupantInterface>> =
            self.source_boats.borrow().keys().map(|k| WcRef(k.0.clone())).collect();
        for k in &keys {
            let Some(occ) = k.0.clone() else { continue };
            let empty = self.source_boats.borrow().get(k).is_some_and(std::option::Option::is_none);
            if !empty {
                continue;
            }
            let holder =
                || occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder (no test in the original)");
            let group = if holder().has_property(PROPS_WATERCRAFT_SOURCE[9]) {
                WM_GROUP_MARINA_9
            } else if holder().has_property(PROPS_WATERCRAFT_SOURCE[8]) {
                WM_GROUP_MARINA_8
            } else {
                WM_GROUP_MARINA
            };
            self.create_marina_boat(this, k, group);
        }
    }
}

impl Drop for WatercraftManager {
    /// Releases the visible-area boats from the back, then the terminal, prop and marina maps in chain order. The automaton manager's own fields are dropped afterwards.
    fn drop(&mut self) {
        let v = self.boats.get_mut();
        while let Some(w) = v.pop() {
            drop(w);
        }
        self.source_boats.get_mut().clear();
        self.lot_props.get_mut().clear();
        self.ferry_terminals.get_mut().clear();
    }
}

#[cfg(test)]
mod tests_r_o0_05g {
    //! The rect centre is the midpoint of the two ends, computed in f32 as (end - start) * 0.5 + start and truncated toward zero to an integer; the same is used in `get_edge_cells` and `populate_visible_area`. The route match compares the first lots, then the second lots when the route's flag is zero, and otherwise the two 16-bit values.
    use super::*;

    #[test]
    fn watercraft_r_o0_05g_rect_center_truncates_like_cvttss2si() {
        let r = GridRect { x1: 3, y1: -7, x2: 10, y2: -2 };
        // (10 - 3) * 0.5 + 3 = 6.5 -> 6; (-2 - -7) * 0.5 + -7 = -4.5 -> -4 (toward zero).
        assert_eq!(wm_rect_center(&r), (6, -4));
        assert_eq!(wm_cvttss2si(f32::NAN), i32::MIN);
        assert_eq!(wm_cvttss2si(3.0e9), i32::MIN);
        assert_eq!(wm_cvttss2si(-2.9), -2);
    }

    #[test]
    fn watercraft_r_o0_05g_route_match_by_lots_or_by_cells() {
        let mut e = TrafficSimulator_FerryRouteInfo::default();
        let r = FerryRouteInformation {
            ferry: None,
            info: TrafficSimulator_FerryRouteInfo::default(),
            next_starts_at_other: 0,
        };
        assert!(wm_route_matches(&r, &e));
        e.value_1c = 1;
        e.pair_1e = [4, -5];
        assert!(!wm_route_matches(&r, &e));
        let mut r2 = FerryRouteInformation {
            ferry: None,
            info: TrafficSimulator_FerryRouteInfo::default(),
            next_starts_at_other: 0,
        };
        r2.info.pair_1e = [4, -5];
        assert!(wm_route_matches(&r2, &e));
    }
}

#[cfg(test)]
mod tests_ferry_route_read;
#[cfg(test)]
mod tests_player_drive_enter;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<WatercraftManagerState>();
    };

    #[test]
    fn manager_accessor_round_trip() {
        let m = WatercraftManager::new(Rc::new(crate::automata::AutomataManager::new()));
        assert_eq!(m.rd(|s| s.routes_refresh_pending), 0);
        m.put_routes_refresh_pending(1);
        assert_eq!(m.rd(|s| s.routes_refresh_pending), 1);
    }
}
