//! The game data registry service is a thread-local that the creator installs, because there is no service lookup yet (the same approach as the civic building simulator).
//! The developer-type-to-base-aura map and the static-initialized flag are thread-locals, since the game runs on one thread.
//! Response curves are `Option<Box<ResponseCurve>>` rather than raw heap pointers.

use av_iface::msg::{self, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, LinkedList};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::load_save::write_serializable_rc;
use ::av_lib::load_save_help::{LoadError, read_bounded_count, read_i32_checked, read_u32_checked};
use ::av_lib::map_utilities::{GridView, process_two_grids_parallel};
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

use crate::safe_list::SafeListIterator;

/// The CLSID this simulator reports for itself.
pub const CLSID_AURA_SIMULATOR: u32 = 0x0990_bdd8;

/// The five messages registered on Init and removed on Shutdown, in order.
const MESSAGES: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::OrdinanceOn,
    msg::ExemplarChanged,
    msg::CityPostInit
];

/// The exemplar that the tunable-values reader loads, keyed by type/group 0xe7e2c2db6534284a and instance 0xaa023079, fetched with interface ID 0xa52160f5.
const TUNABLES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xe7e2_c2db, instance_id: 0xaa02_3079 };

/// A hotspot: three ints, 12 bytes, copied as a block when read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hotspot {
    pub x: i32,
    pub z: i32,
    pub value: i32,
}

/// One 20-byte row of the developer-type-to-base-aura map; a row with type 0 ends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeveloperBaseAura {
    /// The developer type (0x1010 R, 0x1020 C, 0x1030 I).
    pub developer_type: u32,
    /// Which tunable sets the base: 0 -> 0xea02327c, 1 -> 0xea02327d, 2 -> 0xea02327e.
    pub kind: u32,
    /// The tax rate index whose change moves `current`.
    pub tax_index: u32,
    /// The base aura.
    pub base: i32,
    /// The aura with the tax effect (what `GetLotBaseAura` uses).
    pub current: i32,
}

/// The developer-type-to-base-aura map's initial contents: 4 rows of 20 bytes.
pub const DEVELOPER_TYPE_TO_BASE_AURA_INIT: [DeveloperBaseAura; 4] = [
    DeveloperBaseAura { developer_type: 0x1010, kind: 0, tax_index: 0, base: 0, current: 0 },
    DeveloperBaseAura { developer_type: 0x1020, kind: 1, tax_index: 1, base: 0, current: 0 },
    DeveloperBaseAura { developer_type: 0x1030, kind: 2, tax_index: 2, base: 0, current: 0 },
    DeveloperBaseAura { developer_type: 0, kind: 0, tax_index: 0, base: 0, current: 0 },
];

thread_local! {
    /// The static-initialized flag.
    pub static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

/// The game data registry, looked up on Init and Shutdown through the framework's system-service lookup. Returns None when the service is absent; callers then pass a null registry to AddNode/AddValue.
fn game_data_registry() -> Option<Rc<dyn GameDataRegistryInterface>> {
    ctx().try_game_data_registry()
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

use framework::x86::cvttss2si;

// The av_lib has only the setters; local copies as in flammability_simulator.rs.
// If no property is found, the getter returns false and leaves the output alone.

use av_iface::get_property_value as prop_f32;

use crate::thread_state::THREAD_STATE;
use av_iface::get_property_value as prop_i32;
use framework::cast::*;

/// The simulator grids by instance ID; an entry can be present without a grid.
type GridMap = RefCell<BTreeMap<u32, Option<Rc<dyn SimGridInterface<i16>>>>>;

/// Reads a u32 property list into the vector, resized to the property's count; returns true.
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

/// Reads an f32 property list the same way as the u32 version, but with f32 values.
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

/// Evaluates the response curve at the given input and returns the output value.
fn response_curve_output(curve: &ResponseCurve, input: f32) -> f32 {
    curve.get_output_value(input)
}

/// Removes the iterator from its list's iterator list, then frees it; with no list, it only frees it ([`SafeListIterator::release`]).
// The iterator is consumed: dropping it is the "free" of the original.
#[allow(clippy::needless_pass_by_value, reason = "the call consumes the iterator: dropping it frees it")]
fn safe_list_iterator_release(it: Rc<SafeListIterator>) {
    it.release();
}

/// Largest number of extra grids accepted from a save.
const MAX_SAVED_GRIDS: u32 = 4096;
/// Largest number of hotspots accepted from a save.
const MAX_SAVED_HOTSPOTS: u32 = 1 << 20;

/// Reads the curve property `id`. If the property is absent, drops any existing curve and sets it to None. Otherwise creates a curve if there is none, then loads the property's data into it.
fn read_curve_property(h: &dyn PropertyHolderInterface, id: u32, curve: &mut Option<Box<ResponseCurve>>) {
    match h.get_property(id) {
        None => *curve = None,
        Some(p) => {
            let c = curve.get_or_insert_with(|| Box::new(ResponseCurve::new()));
            c.set_response_curve_data_from_property(Some(&*p));
        }
    }
}

/// Assigns `v` to `dst` as a float, multiplied by `factor` only when `v > 0`, then truncated toward zero into the short.
pub fn assign_with_factor(dst: &mut i16, v: i16, factor: &f32) {
    let mut f = f32::from(v);
    if v > 0 {
        f *= *factor;
    }
    *dst = cvttss2si(f).trunc::<i16>();
}

/// Like `assign_with_factor`, but the result is added to the current `dst` value before truncation.
pub fn add_with_factor(dst: &mut i16, v: i16, factor: &f32) {
    let mut f = f32::from(v);
    if v > 0 {
        f *= *factor;
    }
    *dst = cvttss2si(f32::from(*dst) + f).trunc::<i16>();
}

/// The clamp of `AddCurve` and `GetLotBaseAura`: -128 (the "no aura" mark) and below give -127, 127
/// at most.
fn clamp_aura(v: i32) -> i8 {
    let v = if v > -128 { v } else { -127 };
    if v >= 127 { 127 } else { v.trunc::<i8>() }
}

/// A -128 destination stays unchanged. Without a curve, adds `v` as an integer; with one, the result is `(int)(dst + curve(v))`. The result is clamped to the byte's range.
pub fn add_curve_i16(dst: &mut i8, v: i16, curve: Option<&ResponseCurve>) {
    if *dst == -128 {
        return;
    }
    let r = match curve {
        None => i32::from(v).wrapping_add(i32::from(*dst)),
        Some(c) => cvttss2si(f32::from(*dst) + response_curve_output(c, f32::from(v))),
    };
    *dst = clamp_aura(r);
}

/// A -128 destination stays unchanged. Without a curve, the result is `(int)(v + dst)`; with one, `(int)(dst + curve(v))`. The result is clamped to the byte's range.
pub fn add_curve_f32(dst: &mut i8, v: f32, curve: Option<&ResponseCurve>) {
    if *dst == -128 {
        return;
    }
    let r = match curve {
        None => cvttss2si(v + f32::from(*dst)),
        Some(c) => cvttss2si(f32::from(*dst) + response_curve_output(c, v)),
    };
    *dst = clamp_aura(r);
}

/// Same as the i16 version, with `v` zero-extended from a byte.
pub fn add_curve_u8(dst: &mut i8, v: u8, curve: Option<&ResponseCurve>) {
    if *dst == -128 {
        return;
    }
    let r = match curve {
        None => i32::from(v).wrapping_add(i32::from(*dst)),
        Some(c) => cvttss2si(f32::from(*dst) + response_curve_output(c, f32::from(v))),
    };
    *dst = clamp_aura(r);
}

/// Does nothing without a curve or when `dst` is -128. A trip length of 0 is treated as 255.0. Then the result is `(int)(dst + curve(len))`, clamped as in the other curve adders.
pub fn add_trip_length_curve(dst: &mut i8, v: u8, curve: Option<&ResponseCurve>) {
    let Some(c) = curve else { return };
    if *dst == -128 {
        return;
    }
    let len = if v == 0 { 255.0 } else { f32::from(v) };
    *dst = clamp_aura(cvttss2si(f32::from(*dst) + response_curve_output(c, len)));
}

/// Same as the i16 version, with `v` sign-extended from a byte.
pub fn add_curve_i8(dst: &mut i8, v: i8, curve: Option<&ResponseCurve>) {
    if *dst == -128 {
        return;
    }
    let r = match curve {
        None => i32::from(v).wrapping_add(i32::from(*dst)),
        Some(c) => cvttss2si(f32::from(*dst) + response_curve_output(c, f32::from(v))),
    };
    *dst = clamp_aura(r);
}

#[allow(clippy::too_many_arguments)]
fn add_radius_effect_i16(
    grid: &[Vec<std::cell::Cell<i16>>],
    cx: i32,
    cz: i32,
    x: i32,
    z: i32,
    radius: f32,
    magnitude: f32,
    fade: f32,
) {
    ::av_lib::map_utilities::MapUtilities::add_radius_effect_i16(grid, cx, cz, x, z, radius, magnitude, fade);
}

#[allow(clippy::too_many_arguments)]
fn add_radius_effect_i8(
    grid: &[Vec<std::cell::Cell<i8>>],
    cx: i32,
    cz: i32,
    x: i32,
    z: i32,
    radius: f32,
    magnitude: f32,
    fade: f32,
) {
    ::av_lib::map_utilities::MapUtilities::add_radius_effect_i8(grid, cx, cz, x, z, radius, magnitude, fade);
}

/// The milliseconds-to-cycles coefficient, set by the simulator after calibration through `av_lib::limit_timer::set_limit_timer_coeffs`.
fn millisecs_to_cycles_coeff() -> f32 {
    ::av_lib::limit_timer::limit_timer_coeffs().1
}

/// The dynamic limit timer, built on the idle step's stack: `deadline` in `mach_absolute_time` units, `count`, `step` (the history's first word), a `timed_out` flag, and `history` (the timer history baseline).
struct DynamicLimitTimer {
    deadline: u64,
    count: u32,
    step: u32,
    timed_out: bool,
}

/// Drop for the dynamic limit timer, run at the end of the idle step's fifth state: it compares the count against the timer history baseline. Shared with the land value simulator.
fn dynamic_limit_timer_drop(t: &mut DynamicLimitTimer) {
    THREAD_STATE.with(|tls| {
        let h = &tls.timer_history_aura_baseline;
        let mut v = h.get();
        crate::land_value_simulator::dynamic_limit_timer_dtor(t.count, &mut v);
        h.set(v);
    });
}

/// `mach_absolute_time()` (libSystem), the clock of DynamicLimitTimer.
fn mach_time() -> u64 {
    // The platform clock (framework::clock, virtual in the test kernel's deterministic mode).
    framework::clock::mach_absolute_time()
}

/// Converts a float to u64. Values below 2^63 truncate directly; larger ones subtract 2^63, truncate, and set the top bit back. NaN takes the direct path.
fn f32_to_u64(v: f32) -> u64 {
    const TWO63: f32 = 9_223_372_036_854_775_808.0;
    fn cvt(v: f32) -> i64 {
        if v.is_nan() || v >= TWO63 || v < -TWO63 { i64::MIN } else { v.trunc_sat::<i64>() }
    }
    if v >= TWO63 { (cvt(v - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000 } else { cvt(v).cast_unsigned() }
}

/// The negative-step case of the idle step: computes floor(x) for small values with the float-magic trick. It adds -0.5 and 12582912.0 so the low bits hold the nearest even integer of x - 0.5, subtracts 0x4b400000 to get the integer, and adds one when x equals that value plus one. NaN keeps the first value.
fn floor_magic(x: f32) -> i32 {
    let b = ((x + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let r = b.wrapping_sub(0x4b40_0000);
    let r1 = b.wrapping_sub(0x4b3f_ffff);
    if x == r1.to_f32_lossy() { r1 } else { r }
}

/// The positive counterpart: `(x + 0.5f) + 12582912.0f`, one less when x equals that minus one
/// (ceil for the small values of state 14).
fn ceil_magic(x: f32) -> i32 {
    let b = ((x + 0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
    let r = b.wrapping_sub(0x4b40_0000);
    let r1 = b.wrapping_sub(0x4b40_0001);
    if x == r1.to_f32_lossy() { r1 } else { r }
}

/// Returns a safe iterator over the lot manager's lot list.
fn safe_lot_iterator(lm: &dyn LotManager) -> Rc<SafeListIterator> {
    lm.get_safe_lot_iterator()
}

/// Resets the iterator to the start of its list, if it has one ([`SafeListIterator::reset`]).
fn lot_iterator_reset(it: &SafeListIterator) {
    it.reset();
}

/// Steps the iterator: returns None when the list is absent or at its end; otherwise returns the current node's lot and advances to the next node ([`SafeListIterator::next_value`]).
fn lot_iterator_next(it: &SafeListIterator) -> Option<Rc<dyn LotInterface>> {
    it.next_value().map(|b| b.0)
}

/// The occupant of a message (`GetVoid1`), as in `protection_simulator.rs`.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// The grid cell on one side of a lot that the occupant-change handler targets. With width `w = hi - lo + 1`: an odd width gives `w / 2 + lo`; an even width gives `w / 2 + lo`, minus one when the far edge is farther from `pos` than the near one, i.e. `((w as f32 * cw + lo as f32 * cw) - pos > pos - lo as f32 * cw)` (NaN gives false). The cell width is only read for an even width.
fn lot_side_cell(lo: i32, hi: i32, pos: f32, cell_width: impl FnOnce() -> f32) -> i32 {
    let w = hi.wrapping_sub(lo).wrapping_add(1);
    if w % 2 == 1 {
        return (w / 2).wrapping_add(lo);
    }
    let cw = cell_width();
    let near = lo.to_f32_lossy() * cw;
    let far = w.to_f32_lossy() * cw + near;
    let nearer_low = i32::from(far - pos > pos - near);
    (w / 2).wrapping_add(lo).wrapping_sub(nearer_low)
}

/// The value and radius ints of an effect property (`get_property_value_mut`, `ref_sint32`):
/// the value negated on removal.
fn effect_ints(p: &dyn PropertyInterface) -> (i32, i32) {
    let var = p.get_property_value_mut();
    let v = var.sint32_values();
    // The count is not checked: a short array reads as 0.
    let first = v.first().copied().unwrap_or_default();
    let second = v.get(1).copied().unwrap_or_default();
    (first, second)
}

/// The source cells of the `ProcessTwoGrids` templates: widened to int (`movswl`, `movsbl`,
/// `movzbl`) and the coarse sum, after the two `sarl`, truncated back to the cell.
pub trait GridCell: Copy + Send + Sync + 'static {
    fn to_i32(self) -> i32;
    fn from_i32(v: i32) -> Self;
}

impl GridCell for i16 {
    fn to_i32(self) -> i32 {
        i32::from(self)
    }
    fn from_i32(v: i32) -> Self {
        v.trunc::<i16>()
    }
}

impl GridCell for i8 {
    fn to_i32(self) -> i32 {
        i32::from(self)
    }
    fn from_i32(v: i32) -> Self {
        v.trunc::<i8>()
    }
}

impl GridCell for u8 {
    fn to_i32(self) -> i32 {
        i32::from(self)
    }
    fn from_i32(v: i32) -> Self {
        v.trunc::<u8>()
    }
}

/// Shared body of the four `process_two_grids_with_callback` instances. Calls `cb(&mut dst[x][z], value)` for every tract of `dst`, with `src`'s value brought to dst's resolution. Grid fields are read in this order: dst's shift, count X, count Z and data, then src's shift, count X, count Z and data.
/// - same shift: the tract at the same (x, z), over dst's counts;
/// - dst finer (shift below src's): every src tract (over src's counts) is handed to each of the `1 << d` by `1 << d` dst tracts it covers;
/// - dst coarser: the integer sum of the `1 << d` by `1 << d` src tracts, arithmetic-shifted right by `d` twice and truncated to short, over dst's counts.
///   Shifts are 32-bit with the count masked to 5 bits, as `wrapping_shl`. The callback's user data is captured by the closure.
fn process_two_grids_with_callback<D: Copy + 'static, S: GridCell>(
    dst: &dyn SimGridInterface<D>,
    src: &dyn SimGridInterface<S>,
    cb: &mut dyn FnMut(&mut D, S),
) {
    let dst_shift = dst.get_tract_shift();
    let dst_cx = dst.get_tract_count_x();
    let dst_cz = dst.get_tract_count_z();
    let dst_data = dst.get_grid_data();
    let src_shift = src.get_tract_shift();
    let src_cx = src.get_tract_count_x();
    let src_cz = src.get_tract_count_z();
    let src_data = src.get_grid_data();
    let d_rows = &dst_data;
    let s_rows = &src_data;
    let d = dst_shift.wrapping_sub(src_shift);
    if d == 0 {
        // Grids of different sizes only overlap on their common cells.
        for x in 0..dst_cx.min(src_cx) {
            for z in 0..dst_cz.min(src_cz) {
                let v = s_rows[x.wrap::<usize>()][z.wrap::<usize>()].get();
                apply_cell_cb(&d_rows[x.wrap::<usize>()][z.wrap::<usize>()], cb, v);
            }
        }
        return;
    }
    if dst_shift <= src_shift {
        if src_cx <= 0 {
            return;
        }
        let s = src_shift.wrapping_sub(dst_shift).cast_unsigned();
        for x in 0..src_cx {
            if src_cz > 0 {
                let x0 = x.wrapping_shl(s);
                let x1 = (x + 1).wrapping_shl(s);
                for z in 0..src_cz {
                    let z0 = z.wrapping_shl(s);
                    let z1 = (z + 1).wrapping_shl(s);
                    if x0 < x1 {
                        let v = s_rows[x.wrap::<usize>()][z.wrap::<usize>()].get();
                        let mut xx = x0;
                        loop {
                            if z0 < z1 {
                                for zz in z0..z1 {
                                    apply_cell_cb(&d_rows[xx.wrap::<usize>()][zz.wrap::<usize>()], cb, v);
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
        return;
    }
    let s = d.cast_unsigned();
    for x in 0..dst_cx {
        for z in 0..dst_cz {
            let x0 = x.wrapping_shl(s);
            let x1 = (x + 1).wrapping_shl(s);
            let z0 = z.wrapping_shl(s);
            let z1 = (z + 1).wrapping_shl(s);
            let mut sum = 0i32;
            let mut xx = x0;
            while xx < x1 {
                let row = &s_rows[xx.wrap::<usize>()];
                for zz in z0..z1 {
                    sum = sum.wrapping_add(row[zz.wrap::<usize>()].get().to_i32());
                }
                xx += 1;
            }
            let v = S::from_i32((sum.wrapping_shr(s)).wrapping_shr(s));
            apply_cell_cb(&d_rows[x.wrap::<usize>()][z.wrap::<usize>()], cb, v);
        }
    }
}

/// Decays the transient aura grid: each nonzero tract becomes `(int)((float)v * decay)`. Tracts are independent, so large grids run on the thread pool with the same result.
fn decay_transient_grid(rows: &[Vec<std::cell::Cell<i8>>], cx: i32, cz: i32, decay: f32) {
    let decayed = |v: i8| if v != 0 { cvttss2si(f32::from(v) * decay).trunc::<i8>() } else { v };
    if !::av_lib::map_utilities::map_grid_cells(rows, cx, cz, |_, _, v| decayed(v)) {
        for x in 0..cx {
            for z in 0..cz {
                let c = &rows[x.wrap::<usize>()][z.wrap::<usize>()];
                c.set(decayed(c.get()));
            }
        }
    }
}

/// [`process_two_grids_with_callback`] for a callback that only depends on its two values: the tracts are computed
/// on the thread pool, with the same result.
fn process_two_grids_on_pool<D: Copy + Send + 'static, S: GridCell>(
    dst: &dyn SimGridInterface<D>,
    src: &dyn SimGridInterface<S>,
    cb: impl Fn(&mut D, S) + Sync,
) {
    let shift = dst.get_tract_shift();
    let count_x = dst.get_tract_count_x();
    let count_z = dst.get_tract_count_z();
    let rows = dst.get_grid_data();
    let dst_view = GridView { shift, count_x, count_z, rows: &rows };
    let shift = src.get_tract_shift();
    let count_x = src.get_tract_count_x();
    let count_z = src.get_tract_count_z();
    let rows = src.get_grid_data();
    let src_view = GridView { shift, count_x, count_z, rows: &rows };
    if !process_two_grids_parallel(&dst_view, &src_view, S::to_i32, S::from_i32, &cb) {
        process_two_grids_with_callback(dst, src, &mut |d, v| cb(d, v));
    }
}

/// Applies the callback to a grid cell: reads it, lets the callback change the copy, stores it back.
fn apply_cell_cb<D: Copy, V>(cell: &std::cell::Cell<D>, cb: &mut dyn FnMut(&mut D, V), v: V) {
    let mut t = cell.get();
    cb(&mut t, v);
    cell.set(t);
}

/// The i16-to-i16 instance of [`process_two_grids_with_callback`].
pub fn process_two_grids_with_callback_i16(
    dst: &dyn SimGridInterface<i16>,
    src: &dyn SimGridInterface<i16>,
    cb: &mut dyn FnMut(&mut i16, i16),
) {
    process_two_grids_with_callback(dst, src, cb);
}

/// The same as the i16 instance, with an `i8` destination.
pub fn process_two_grids_with_callback_i8(
    dst: &dyn SimGridInterface<i8>,
    src: &dyn SimGridInterface<i16>,
    cb: &mut dyn FnMut(&mut i8, i16),
) {
    process_two_grids_with_callback(dst, src, cb);
}

/// The same body with `u8` sources, zero-extended.
pub fn process_two_grids_with_callback_i8_u8(
    dst: &dyn SimGridInterface<i8>,
    src: &dyn SimGridInterface<u8>,
    cb: &mut dyn FnMut(&mut i8, u8),
) {
    process_two_grids_with_callback(dst, src, cb);
}

/// The same body with `i8` sources, sign-extended.
pub fn process_two_grids_with_callback_i8_i8(
    dst: &dyn SimGridInterface<i8>,
    src: &dyn SimGridInterface<i8>,
    cb: &mut dyn FnMut(&mut i8, i8),
) {
    process_two_grids_with_callback(dst, src, cb);
}

/// Like [`process_two_grids_with_callback`] but only for residential tracts. Reads the lot manager, then dst's count X, count Z and data (dst's shift is never read), then src's shift, count X, count Z and data. A dst tract gets `cb` only when the lot at (x, z) exists and its zone type is 1 to 3 (residential).
/// - src shift 0: over dst's counts, with src's value at the same (x, z);
/// - otherwise: every src tract (over src's counts) is handed to each of the `1 << s` by `1 << s` dst tracts it covers.
pub fn process_two_grids_for_r_only_f32(
    dst: &dyn SimGridInterface<i8>,
    src: &dyn SimGridInterface<f32>,
    cb: &mut dyn FnMut(&mut i8, f32),
) {
    process_two_grids_for_r_only(dst, src, cb);
}

/// The same as the f32 version, with `u8` sources, in the same call order and loops.
pub fn process_two_grids_for_r_only_u8(
    dst: &dyn SimGridInterface<i8>,
    src: &dyn SimGridInterface<u8>,
    cb: &mut dyn FnMut(&mut i8, u8),
) {
    process_two_grids_for_r_only(dst, src, cb);
}

/// The body of both `ProcessTwoGridsForROnly` instances (see `process_two_grids_for_r_only_f32`).
fn process_two_grids_for_r_only<S: Copy + 'static>(
    dst: &dyn SimGridInterface<i8>,
    src: &dyn SimGridInterface<S>,
    cb: &mut dyn FnMut(&mut i8, S),
) {
    let lot_manager = ctx().try_lot_manager();
    let dst_cx = dst.get_tract_count_x();
    let dst_cz = dst.get_tract_count_z();
    let dst_data = dst.get_grid_data();
    let shift = src.get_tract_shift();
    let src_cx = src.get_tract_count_x();
    let src_cz = src.get_tract_count_z();
    let src_data = src.get_grid_data();
    let d_rows = &dst_data;
    let s_rows = &src_data;
    let is_residential = |x: i32, z: i32| -> bool {
        let lm = lot_manager.as_ref().expect("SL::spLotManager null (the original does not test)");
        match lm.get_lot(x, z, false) {
            Some(lot) => (lot.get_zone_type().wrapping_sub(1).cast_unsigned()) <= 2,
            None => false,
        }
    };
    if shift == 0 {
        for x in 0..dst_cx {
            for z in 0..dst_cz {
                if is_residential(x, z) {
                    apply_cell_cb(
                        &d_rows[x.wrap::<usize>()][z.wrap::<usize>()],
                        cb,
                        s_rows[x.wrap::<usize>()][z.wrap::<usize>()].get(),
                    );
                }
            }
        }
        return;
    }
    let s = shift.cast_unsigned();
    for x in 0..src_cx {
        if src_cz <= 0 {
            continue;
        }
        let x0 = x.wrapping_shl(s);
        let x1 = (x + 1).wrapping_shl(s);
        for z in 0..src_cz {
            let z0 = z.wrapping_shl(s);
            let z1 = (z + 1).wrapping_shl(s);
            if x0 >= x1 {
                continue;
            }
            let v = s_rows[x.wrap::<usize>()][z.wrap::<usize>()].get();
            let mut xx = x0;
            loop {
                if z0 < z1 {
                    let mut zz = z0;
                    loop {
                        if is_residential(xx, zz) {
                            apply_cell_cb(&d_rows[xx.wrap::<usize>()][zz.wrap::<usize>()], cb, v);
                        }
                        zz += 1;
                        if zz == z1 {
                            break;
                        }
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

type Grid8 = RefCell<Option<Rc<dyn SimGridInterface<i8>>>>;
type Grid16 = RefCell<Option<Rc<dyn SimGridInterface<i16>>>>;

/// Plain-data core of [`AuraSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct AuraState {
    pub initialized: bool,
    /// A random number generator constructed with -1.
    pub random: Random,
    /// The tract size of the grids (4).
    pub tract_size: i32,
    pub idle_state: i32,
    pub start_sim_date: i32,
    /// (-1).
    pub budget_map_key: i32,
    pub value_d0: i32,
    /// The mayor rating, a 4-byte integer.
    pub mayor_rating: i32,
    pub ordinance_offset: i32,
    /// Zeroed by the constructor only.
    pub zeroed_e0: u64,
    /// Twelve floats: the last tax rates (-1 = none yet).
    pub tax_rates: [f32; 12],
    /// A list of hotspots.
    pub hotspots: Vec<Hotspot>,
    /// A linked list of hotspots.
    pub hotspot_list: LinkedList<Hotspot>,
    pub loaded_version8: bool,
    /// Curve 0xea023270.
    pub curve_150: Option<Box<ResponseCurve>>,
    /// A list of response curves, resized to 4 by Init (curves 0xea023271..74).
    pub curves_158: Vec<Option<Box<ResponseCurve>>>,
    /// Curves 0xea023275 .. 0xea023279.
    pub curve_170: Option<Box<ResponseCurve>>,
    pub curve_178: Option<Box<ResponseCurve>>,
    pub curve_180: Option<Box<ResponseCurve>>,
    pub curve_188: Option<Box<ResponseCurve>>,
    pub curve_190: Option<Box<ResponseCurve>>,
    /// Curve 0xea02327f: the tax rate change effect.
    pub tax_curve: Option<Box<ResponseCurve>>,
    /// Curve 0xea023280: the land value effect of `GetLotBaseAura`.
    pub land_value_curve: Option<Box<ResponseCurve>>,
    /// (0.6), (0.4).
    pub blend_weight: f32,
    pub transient_decay: f32,
    /// The base auras of kinds 0, 1, 2.
    pub base_aura_kind0: i32,
    pub base_aura_kind1: i32,
    pub base_aura_kind2: i32,
    /// Four floats each: the two values of each `TransientAuraEffect`.
    pub transient_a: [f32; 4],
    pub transient_b: [f32; 4],
    pub hotspot_merge_distance: i32,
    pub hotspot_aura_threshold: i32,
    pub hotspot_min_count: i32,
    /// Curve 0xea0232a1.
    pub curve_1e8: Option<Box<ResponseCurve>>,
    /// A point of ints, then a short.
    pub max_rating_point: GridPoint<i32>,
    pub max_rating: i16,
    /// An `GridPoint`<int>, and a short.
    pub min_rating_point: GridPoint<i32>,
    pub min_rating: i16,
}

impl AuraState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            random: Random::new(0xffff_ffff),
            tract_size: 4,
            idle_state: 0,
            start_sim_date: 0,
            budget_map_key: -1,
            value_d0: 0,
            mayor_rating: 0,
            ordinance_offset: 0,
            zeroed_e0: 0,
            tax_rates: [-1.0; 12],
            hotspots: Vec::new(),
            hotspot_list: LinkedList::new(),
            loaded_version8: false,
            curve_150: None,
            curves_158: Vec::new(),
            curve_170: None,
            curve_178: None,
            curve_180: None,
            curve_188: None,
            curve_190: None,
            tax_curve: None,
            land_value_curve: None,
            blend_weight: f32::from_bits(0x3f19_999a),
            transient_decay: f32::from_bits(0x3ecc_cccd),
            base_aura_kind0: 0,
            base_aura_kind1: 0,
            base_aura_kind2: 0,
            transient_a: [0.0; 4],
            transient_b: [0.0; 4],
            hotspot_merge_distance: 0,
            hotspot_aura_threshold: 0,
            hotspot_min_count: 0,
            curve_1e8: None,
            max_rating_point: GridPoint { x: 0, y: 0 },
            max_rating: 0,
            min_rating_point: GridPoint { x: 0, y: 0 },
            min_rating: 0,
        }
    }
}

/// AuraSimulator (sizeof 0x208). Members in the original's order; offsets in the comments.
pub struct AuraSimulator {
    /// Self handle: `rc`, `do_end_of_simulation_cycle` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    pub ref_count: framework::refcount::RefCount,
    /// The city, with its reference count raised by Init.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub building_development_sim: RefCell<Option<Rc<dyn BuildingDevelopmentSimulatorInterface>>>,
    /// Instance 0x69d5b600.
    pub aura_grid: Grid8,
    /// Instance 0x69d5b606, tract size 1.
    pub grid_60: Grid8,
    /// Instance 0x69d5b604, filled with -128.
    pub grid_68: Grid8,
    /// Instance 0x69d5b605.
    pub transient_aura_grid: Grid8,
    /// Instance 0x49d5b607.
    pub grid_78: Grid8,
    /// Instance 0x2a674ca5.
    pub grid_80: Grid16,
    /// Instance 0x49d5b602.
    pub park_map: Grid16,
    /// A map from unsigned int to a grid of shorts.
    pub grid_map: GridMap,
    /// Instance 0x8a674caf.
    pub landmark_map: Grid16,
    /// Instance 0x8a674caf too.
    pub grid_b0: Grid16,
    /// A safe list iterator over lots.
    pub lot_iterator: RefCell<Option<Rc<SafeListIterator>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<AuraState>,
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

impl AuraSimulator {
    state_accessors! {
        initialized, set_initialized: bool;
        tract_size, set_tract_size: i32;
        idle_state, set_idle_state: i32;
        start_sim_date, set_start_sim_date: i32;
        budget_map_key, set_budget_map_key: i32;
        value_d0, set_value_d0: i32;
        mayor_rating, set_mayor_rating: i32;
        ordinance_offset, set_ordinance_offset: i32;
        loaded_version8, set_loaded_version8: bool;
        blend_weight, set_blend_weight: f32;
        transient_decay, set_transient_decay: f32;
        base_aura_kind0, set_base_aura_kind0: i32;
        base_aura_kind1, set_base_aura_kind1: i32;
        base_aura_kind2, set_base_aura_kind2: i32;
        transient_a, set_transient_a: [f32; 4];
        transient_b, set_transient_b: [f32; 4];
        hotspot_merge_distance, set_hotspot_merge_distance: i32;
        hotspot_aura_threshold, set_hotspot_aura_threshold: i32;
        hotspot_min_count, set_hotspot_min_count: i32;
        max_rating, set_max_rating: i16;
        min_rating, set_min_rating: i16;
    }
}

impl AuraSimulator {
    /// Starts the flag and count at 0 and the random generator seeded with -1. Every pointer is null,
    /// the tract size is 4, and the map and list are empty. The curves are null. The two thresholds are
    /// 0.6 and 0.4, the twelve tax rates are -1, the remaining fields are zero, and `budget_map_key` is -1.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(AuraState::new()),
            ref_count: framework::refcount::RefCount::new(0),
            city: RefCell::new(None),
            ms2: RefCell::new(None),
            building_development_sim: RefCell::new(None),
            aura_grid: RefCell::new(None),
            grid_60: RefCell::new(None),
            grid_68: RefCell::new(None),
            transient_aura_grid: RefCell::new(None),
            grid_78: RefCell::new(None),
            grid_80: RefCell::new(None),
            park_map: RefCell::new(None),
            grid_map: RefCell::new(BTreeMap::new()),
            landmark_map: RefCell::new(None),
            grid_b0: RefCell::new(None),
            lot_iterator: RefCell::new(None),
        })
    }

    fn rc(&self) -> Rc<Self> {
        self.me.upgrade().expect("cSC4AuraSimulator outside its Rc")
    }

    fn target(&self) -> TargetRef {
        self.rc() as TargetRef
    }

    fn unknown(&self) -> Rc<dyn Object> {
        self.rc() as Rc<dyn Object>
    }

    /// The i8 grids created inline here (reference count 1, initialized 1), with the tract size set,
    /// the instance ID set and, when given, the tract values set.
    fn new_grid_i8(size: i32, instance: u32, fill: Option<i8>) -> Rc<dyn SimGridInterface<i8>> {
        let g = SimGrid::<i8>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the grid. The grid is shut down when its last reference is released.
        SimGridInterface::init(&*g);
        let g: Rc<dyn SimGridInterface<i8>> = g;
        g.set_tract_size(size);
        g.set_instance_id(instance);
        if let Some(v) = fill {
            g.set_tract_values(v);
        }
        g
    }

    /// The short grids of Init (SimGrid<short>, CLSID 0x49b9e605), as `new_grid_i8`.
    fn new_grid_i16(size: i32, instance: u32, fill: Option<i16>) -> Rc<dyn SimGridInterface<i16>> {
        let g = SimGrid::<i16>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the grid. The grid is shut down when its last reference is released.
        SimGridInterface::init(&*g);
        let g: Rc<dyn SimGridInterface<i16>> = g;
        g.set_tract_size(size);
        g.set_instance_id(instance);
        if let Some(v) = fill {
            g.set_tract_values(v);
        }
        g
    }

    /// Reads the tunable values from the game's data holder. Nothing is read if the exemplar is missing. Reads the curves, resets the two thresholds to 0.6 and 0.4 and then reads them, and reads the integer parameters, deriving each row of the developer-type base aura table from its kind. For each of the four effects, both values are zeroed, then the first two elements of the matching float list are used when it exists. The list length is not checked, so a shorter list panics when it is read past its end. The defaults 8, 196 and 16 are replaced by three values from a list only when it has exactly three entries, in a fixed order. The existing aura-cutoff curve is deleted, and a new one is built from its key and a list value when the holder has that property.
    pub fn read_simulator_tunable_values(&self) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(any) = rm.get_resource(&TUNABLES_KEY, 0xa521_60f5) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let Some(h) = ex.as_isc_property_holder() else { return };
        let h: &dyn PropertyHolderInterface = &*h;
        read_curve_property(h, 0xea02_3270, &mut self.st.borrow_mut().curve_150);
        read_curve_property(h, 0xea02_3275, &mut self.st.borrow_mut().curve_170);
        read_curve_property(h, 0xea02_3276, &mut self.st.borrow_mut().curve_178);
        read_curve_property(h, 0xea02_3277, &mut self.st.borrow_mut().curve_180);
        read_curve_property(h, 0xea02_3278, &mut self.st.borrow_mut().curve_188);
        read_curve_property(h, 0xea02_3279, &mut self.st.borrow_mut().curve_190);
        read_curve_property(h, 0xea02_327f, &mut self.st.borrow_mut().tax_curve);
        read_curve_property(h, 0xea02_3280, &mut self.st.borrow_mut().land_value_curve);
        for i in 0..4u32 {
            read_curve_property(h, 0xea02_3271 + i, &mut self.st.borrow_mut().curves_158[i as usize]);
        }
        self.set_blend_weight(f32::from_bits(0x3f19_999a));
        self.set_transient_decay(f32::from_bits(0x3ecc_cccd));
        let mut f = self.blend_weight();
        prop_f32(h, 0xea02_327a, &mut f);
        self.set_blend_weight(f);
        let mut f = self.transient_decay();
        prop_f32(h, 0xea02_327b, &mut f);
        self.set_transient_decay(f);
        let mut base_kinds = [self.base_aura_kind0(), self.base_aura_kind1(), self.base_aura_kind2()];
        for (v, id) in base_kinds.iter_mut().zip([0xea02_327c, 0xea02_327d, 0xea02_327e]) {
            prop_i32(h, id, v);
        }
        self.set_base_aura_kind0(base_kinds[0]);
        self.set_base_aura_kind1(base_kinds[1]);
        self.set_base_aura_kind2(base_kinds[2]);
        THREAD_STATE.with(|tls| {
            let t = &tls.developer_type_to_base_aura;
            for e in t.borrow_mut().iter_mut() {
                if e.developer_type == 0 {
                    break;
                }
                match e.kind {
                    0 => e.base = self.base_aura_kind0(),
                    2 => e.base = self.base_aura_kind2(),
                    1 => e.base = self.base_aura_kind1(),
                    _ => {}
                }
            }
        });
        let (mut a, mut b) = (self.transient_a(), self.transient_b());
        for i in 0..4usize {
            a[i] = 0.0;
            b[i] = 0.0;
            let mut v: Vec<f32> = Vec::new();
            if prop_f32s(h, 0xea02_3290 + i.trunc::<u32>(), &mut v) {
                a[i] = v.first().copied().unwrap_or(0.0);
                b[i] = v.get(1).copied().unwrap_or(0.0);
            }
        }
        self.set_transient_a(a);
        self.set_transient_b(b);
        self.set_hotspot_merge_distance(8);
        self.set_hotspot_aura_threshold(196);
        self.set_hotspot_min_count(16);
        let mut v: Vec<u32> = Vec::new();
        prop_u32s(h, 0xea02_32a0, &mut v);
        if v.len() == 3 {
            self.set_hotspot_aura_threshold(v[0].cast_signed());
            self.set_hotspot_merge_distance(v[1].cast_signed());
            self.set_hotspot_min_count(v[2].cast_signed());
        }
        self.st.borrow_mut().curve_1e8 = None;
        if h.has_property(0xea02_32a1) {
            let mut c = Box::new(ResponseCurve::new());
            c.set_response_curve_data_from_key(&TUNABLES_KEY, 0xea02_32a1);
            self.st.borrow_mut().curve_1e8 = Some(c);
        }
    }

    /// The simulator a game-data-registry command entry points at.
    ///
    /// The entry context is an untyped pointer by the registry's contract, so this is the one place the
    /// crate turns it back into a reference.
    fn from_registry_context<'a>(ctx: *mut c_void) -> &'a AuraSimulator {
        // SAFETY: the context is the `this` that `init` gave `AddValue` (a pointer into the `Rc` allocation of a
        // live simulator, never null here because both callers return early on null); `shutdown` removes the
        // entry before the simulator dies, so the pointee outlives every command handler call.
        unsafe { &*ctx.cast::<AuraSimulator>() }
    }

    /// Command handler that adds a transient effect. The simulator comes from the entry's context; if there is none, returns true. Otherwise reads the first four parameters as floats, passes them to `AddTransientEffect`, and returns true.
    pub fn s_add_transient_effect(
        key: *mut c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        _output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        let entry = reg.get_entry_id_value(key);
        let ctx = reg.get_entry_context(entry);
        if ctx.is_null() {
            return true;
        }
        let sim = Self::from_registry_context(ctx);
        let input = input.expect("cIGZCommandParameterSet null (the original does not test)");
        let mut p = [0f32; 4];
        for (i, out) in p.iter_mut().enumerate() {
            let var = input.get_parameter(i.trunc::<u32>()).expect("GetParameter null (the original does not test)");
            var.get_val_float32(out);
        }
        AuraSimulatorInterface::add_transient_effect(sim, p[0], p[1], p[2], p[3]);
        true
    }

    /// Command handler that ends a strike. It finds the simulator the same way as the transient-effect handler and passes the first parameter, read as a u32, to `BustStrike`. A failed read uses 0.
    pub fn s_end_strike(
        key: *mut c_void,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        _output: Option<&Rc<dyn CommandParameterSetInterface>>,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        let entry = reg.get_entry_id_value(key);
        let ctx = reg.get_entry_context(entry);
        if ctx.is_null() {
            return true;
        }
        let sim = Self::from_registry_context(ctx);
        let input = input.expect("cIGZCommandParameterSet null (the original does not test)");
        let var = input.get_parameter(0).expect("GetParameter null (the original does not test)");
        let mut v = 0u32;
        var.get_val_uint32(&mut v);
        AuraSimulatorInterface::bust_strike(sim, AuraSimulator_eStrikeBuster(v));
        true
    }

    /// Initializes the simulator.
    fn init_impl(&self) -> bool {
        if self.initialized() {
            return true;
        }
        STATIC_INITIALIZED.with(|s| {
            if !s.get() {
                s.set(true);
            }
        });
        // vector<ResponseCurve*>::resize(4, nullptr).
        self.st.borrow_mut().curves_158.resize_with(4, || None);
        self.set_idle_state(0);
        // The original nulls `lot_iterator` without releasing it.
        std::mem::forget(self.lot_iterator.borrow_mut().take());
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = Some(av_iface::prelude::ctx().city());
        }
        if self.building_development_sim.borrow().is_none() {
            let b = av_iface::prelude::ctx().building_development_sim();
            *self.building_development_sim.borrow_mut() = Some(b);
        }
        let ts = self.tract_size();
        let grids8: [(&Grid8, i32, u32, Option<i8>); 4] = [
            (&self.aura_grid, ts, 0x69d5_b600, Some(0)),
            (&self.grid_68, ts, 0x69d5_b604, Some(-128)),
            (&self.transient_aura_grid, ts, 0x69d5_b605, Some(0)),
            (&self.grid_60, 1, 0x69d5_b606, None),
        ];
        for (slot, size, id, fill) in grids8 {
            if slot.borrow().is_none() {
                let g = Self::new_grid_i8(size, id, fill);
                *slot.borrow_mut() = Some(g);
            }
        }
        let grids16: [(&Grid16, u32, Option<i16>); 4] = [
            (&self.park_map, 0x49d5_b602, None),
            (&self.grid_80, 0x2a67_4ca5, Some(0)),
            (&self.landmark_map, 0x8a67_4caf, Some(0)),
            (&self.grid_b0, 0x8a67_4caf, Some(0)),
        ];
        for (slot, id, fill) in grids16 {
            if slot.borrow().is_none() {
                let g = Self::new_grid_i16(ts, id, fill);
                *slot.borrow_mut() = Some(g);
            }
        }
        if self.grid_78.borrow().is_none() {
            let g = Self::new_grid_i8(ts, 0x49d5_b607, Some(0));
            *self.grid_78.borrow_mut() = Some(g);
        }
        self.set_idle_state(1);
        self.read_simulator_tunable_values();
        if self.ms2.borrow().is_none() {
            let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            let t = self.target();
            MESSAGES.add(&*ms2, &t);
        }
        if let Some(sim) = av_iface::prelude::ctx().try_simulator() {
            let name = EngineString::from_str("cSC4AuraSimulator");
            let t = self.target();
            for phase in [0, 10, 4, 6] {
                sim.add_agent(Some(&t), phase, &name, 2);
            }
        }
        let me = self.unknown();
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_node_c_aura_simulator(
            Some(&me),
            "aura",
            None,
            0,
            std::ptr::null_mut(),
            reg.as_ref(),
        );
        let ctx = std::ptr::from_ref::<Self>(self) as *mut c_void;
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_value_c_aura_simulator(
            Self::s_add_transient_effect as *mut c_void,
            "add_transient_effect",
            Self::s_add_transient_effect,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        let reg = game_data_registry();
        ::av_effects::ns_game_data_registry::add_value_c_aura_simulator(
            Self::s_end_strike as *mut c_void,
            "end_strike",
            Self::s_end_strike,
            Some(&me),
            0,
            ctx,
            reg.as_ref(),
        );
        self.set_initialized(true);
        true
    }

    /// Shuts the simulator down.
    fn shutdown_impl(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        if let Some(reg) = game_data_registry() {
            // The interface lookup of the object, remove_child_entry, then release it.
            let me = self.unknown();
            reg.remove_child_entry(Some(&me));
        }
        self.st.borrow_mut().curve_1e8 = None;
        let city = ctx().city();
        if let Some(sim) = city.get_simulator() {
            sim.remove_agent_by_target(Some(&self.target()));
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let t = self.target();
            MESSAGES.remove(&*ms2, &t);
        }
        for slot in [&self.aura_grid, &self.grid_68, &self.grid_60, &self.transient_aura_grid] {
            let g = slot.borrow_mut().take();
            if let Some(g) = g {
                g.shutdown();
                framework::refcount::release(&*g);
            }
        }
        for slot in [&self.park_map, &self.grid_80, &self.landmark_map, &self.grid_b0] {
            let g = slot.borrow_mut().take();
            if let Some(g) = g {
                g.shutdown();
                framework::refcount::release(&*g);
            }
        }
        let map = std::mem::take(&mut *self.grid_map.borrow_mut());
        for g in map.into_values().flatten() {
            g.shutdown();
            framework::refcount::release(&*g);
        }
        let g = self.grid_78.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
            framework::refcount::release(&*g);
        }
        let it = self.lot_iterator.borrow_mut().take();
        if let Some(it) = it {
            safe_list_iterator_release(it);
        }
        self.building_development_sim.borrow_mut().take();
        self.city.borrow_mut().take();
        for c in self.st.borrow_mut().curves_158.iter_mut() {
            *c = None;
        }
        {
            let st = &mut *self.st.borrow_mut();
            for c in [
                &mut st.curve_150,
                &mut st.curve_170,
                &mut st.curve_178,
                &mut st.curve_180,
                &mut st.curve_188,
                &mut st.curve_190,
                &mut st.tax_curve,
                &mut st.land_value_curve,
                &mut st.curve_1e8,
            ] {
                *c = None;
            }
        }
        true
    }

    /// Writes the simulator as version 9. Writes the grids in a fixed order, then the map's size and each key and grid, then the integer and short fields, then the hotspot list's size and each hotspot's three integers. Returns false if the stream has an error.
    fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(9);
        let unk = s;
        let w8 = |slot: &Grid8| {
            let g = slot.borrow().clone();
            write_serializable_rc(unk, g.as_ref());
        };
        let w16 = |slot: &Grid16| {
            let g = slot.borrow().clone();
            write_serializable_rc(unk, g.as_ref());
        };
        w8(&self.aura_grid);
        w16(&self.park_map);
        w16(&self.grid_80);
        w8(&self.grid_68);
        w8(&self.transient_aura_grid);
        w8(&self.grid_78);
        w16(&self.landmark_map);
        let map = self.grid_map.borrow().clone();
        s.set_uint32(map.len().trunc::<u32>());
        for (k, g) in &map {
            s.set_uint32(*k);
            write_serializable_rc(unk, g.as_ref());
        }
        s.set_sint32(self.value_d0());
        s.set_sint32(self.mayor_rating());
        let (x, y) = {
            let p = self.st.borrow().max_rating_point;
            (p.x, p.y)
        };
        s.set_sint32(x);
        s.set_sint32(y);
        s.set_sint16(self.max_rating());
        let (x, y) = {
            let p = self.st.borrow().min_rating_point;
            (p.x, p.y)
        };
        s.set_sint32(x);
        s.set_sint32(y);
        s.set_sint16(self.min_rating());
        let st = self.st.borrow();
        let list = &st.hotspot_list;
        s.set_uint32(list.len().trunc::<u32>());
        for h in list.iter() {
            s.set_sint32(h.x);
            s.set_sint32(h.z);
            s.set_sint32(h.value);
        }
        !s.get_error()
    }

    /// Reads the simulator. Versions below 8 are rejected with false. Reads the seven grids in the same order as writing. Version 8 has one extra grid, which is shut down and released and sets a flag. Later versions read the map: a count, then each key and grid, with entries overwritten. Then reads the integer and short fields and the hotspots, which are appended to the list. Returns false if the stream has an error. A null version-8 grid is skipped rather than shut down.
    fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_state_checked(s).is_ok()
    }

    /// Reads the saved simulator (version 8 or 9). Each failure is reported as the [`LoadError`] naming its
    /// cause; the stream layout and the order of the side effects are the original's, so a failed load leaves
    /// exactly the state the bool-returning reader left.
    pub fn read_state_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version < 8 {
            return Err(LoadError::UnsupportedVersion { expected: 8, got: u32::from(version) });
        }
        let unk = s;
        let r8 = |slot: &Grid8| {
            let g: Option<Rc<dyn SimGridInterface<i8>>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            *slot.borrow_mut() = g;
        };
        let r16 = |slot: &Grid16| {
            let g: Option<Rc<dyn SimGridInterface<i16>>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            *slot.borrow_mut() = g;
        };
        r8(&self.aura_grid);
        r16(&self.park_map);
        r16(&self.grid_80);
        r8(&self.grid_68);
        r8(&self.transient_aura_grid);
        r8(&self.grid_78);
        r16(&self.landmark_map);
        if version <= 8 {
            let g: Option<Rc<dyn SimGridInterface<i16>>> =
                ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
            if let Some(g) = g {
                g.shutdown();
                framework::refcount::release(&*g);
            }
            self.set_loaded_version8(true);
        } else {
            let n = read_bounded_count(s, MAX_SAVED_GRIDS)?;
            for _ in 0..n {
                let key = read_u32_checked(s)?;
                let g: Option<Rc<dyn SimGridInterface<i16>>> =
                    ::av_lib::load_save::read_serializable(unk, false).ok().flatten();
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                self.grid_map.borrow_mut().insert(key, g);
            }
        }
        self.set_value_d0(read_i32_checked(s)?);
        self.set_mayor_rating(read_i32_checked(s)?);
        let max_point = GridPoint { x: read_i32_checked(s)?, y: read_i32_checked(s)? };
        self.st.borrow_mut().max_rating_point = max_point;
        let mut v = self.max_rating();
        s.get_sint16(&mut v);
        self.set_max_rating(v);
        let min_point = GridPoint { x: read_i32_checked(s)?, y: read_i32_checked(s)? };
        self.st.borrow_mut().min_rating_point = min_point;
        let mut v = self.min_rating();
        s.get_sint16(&mut v);
        self.set_min_rating(v);
        let n = read_bounded_count(s, MAX_SAVED_HOTSPOTS)?;
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        for _ in 0..n {
            let x = read_i32_checked(s)?;
            let z = read_i32_checked(s)?;
            let value = read_i32_checked(s)?;
            self.st.borrow_mut().hotspot_list.push_back(Hotspot { x, z, value });
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Clears `value_d0`, then posts a new standard message of type `0x2a09b21a` with this simulator as
    /// its void and Object payloads to the owner (not urgent), and releases it.
    pub fn do_end_of_simulation_cycle(&self) {
        self.set_value_d0(0);
        // SetVoid1(this): a stable handle (the object's address in the Rc), never dereferenced.
        let simulator_ptr = std::ptr::from_ref::<Self>(self) as u64;
        let simulator = self.me.upgrade().map(|r| r as Rc<dyn AuraSimulatorInterface>);
        let ms2 = self.ms2.borrow().clone().expect("this+0x40 null (the original does not test)");
        ms2.post(&msg::AuraEndOfCycle { simulator_ptr, simulator }, false);
    }

    /// Resets every row of the developer-to-base-aura map to its base value. Without a tax-rate curve, nothing more happens.
    /// Otherwise, for each tax index 0..12, reads the current tax rate from the budget simulator once. A stored rate of -1 takes the current rate. Otherwise, if `rate - stored` (f32) is nonzero, it is run through the curve and every row with that tax index gets `(int)curve + base`. The stored rate is not updated.
    pub fn compute_tax_rate_change_effect(&self) {
        THREAD_STATE.with(|tls| {
            let t = &tls.developer_type_to_base_aura;
            for e in t.borrow_mut().iter_mut() {
                if e.developer_type == 0 {
                    break;
                }
                e.current = e.base;
            }
        });
        // The curve is moved out while the rates are updated, so no borrow of the state is held across the
        // budget simulator calls below.
        let curve_box = self.st.borrow_mut().tax_curve.take();
        let Some(curve) = curve_box.as_deref() else { return };
        let budget = ctx().try_budget_sim();
        for i in 0..12usize {
            let old = self.st.borrow().tax_rates[i];
            let rate = budget
                .as_ref()
                .expect("SL::spBudgetSim null (the original does not test)")
                .get_tax_rate(i.trunc::<i32>());
            if old == -1.0 {
                self.st.borrow_mut().tax_rates[i] = rate;
                continue;
            }
            let d = rate - self.st.borrow().tax_rates[i];
            if d == 0.0 {
                continue;
            }
            let effect = cvttss2si(response_curve_output(curve, d));
            THREAD_STATE.with(|tls| {
                let t = &tls.developer_type_to_base_aura;
                for e in t.borrow_mut().iter_mut() {
                    if e.developer_type == 0 {
                        break;
                    }
                    if e.tax_index as usize == i {
                        e.current = effect.wrapping_add(e.base);
                    }
                }
            });
        }
        self.st.borrow_mut().tax_curve = curve_box;
    }

    /// Returns -128 for a lot without a building.
    /// Otherwise averages the base aura over the lot's populations: for each (developer type, count) in each group, the matching map row gives the base aura. Rows whose tax index is below 3 mark the lot as known. Sums `aura * count` and the counts (int). If the lot is unknown or the count sum is <= 0, returns -128. Else returns `sum / count` (integer division), clamped to -127 at or below -128 and to 127 from 128.
    /// Without a curve, that is the result. Otherwise it uses the bounding rect's center `(x1 + x2) / 2`, the lot's wealth, and the land value type at that center. The curve of `(float)(land value - wealth)`, truncated and plus the base, is clamped as in `AddCurve`.
    /// The result is returned sign-extended from a byte.
    pub fn get_lot_base_aura(&self, lot: &dyn LotInterface) -> i32 {
        if lot.get_building().is_none() {
            return -128;
        }
        let pops = lot.get_populations();
        let (mut sum, mut total, mut known) = (0i32, 0i32, false);
        THREAD_STATE.with(|tls| {
            let t = &tls.developer_type_to_base_aura;
            let t = t.borrow();
            for group in &pops {
                for (&dev, &count) in group {
                    let count = i32::from(count);
                    let mut aura = 0;
                    for e in t.iter() {
                        if e.developer_type == 0 {
                            break;
                        }
                        if e.developer_type == dev {
                            aura = e.current;
                            if e.tax_index < 3 {
                                known = true;
                            }
                            break;
                        }
                    }
                    sum = sum.wrapping_add(aura.wrapping_mul(count));
                    total = total.wrapping_add(count);
                }
            }
        });
        if !known || total <= 0 {
            return -128;
        }
        let q = sum / total;
        let q = if q <= -128 { -127 } else { q };
        let base: i8 = if q < 128 { q.trunc::<i8>() } else { 127 };
        let st = self.st.borrow();
        let Some(curve) = st.land_value_curve.as_deref() else { return i32::from(base) };
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let cx = r.x2.wrapping_add(r.x1) / 2;
        let cz = r.y2.wrapping_add(r.y1) / 2;
        let wealth = lot.get_occupant_wealth().0.cast_signed();
        let lvs = ctx().land_value_sim();
        let lv = lvs.get_land_value_type(cx, cz);
        let out = response_curve_output(curve, lv.wrapping_sub(wealth).to_f32_lossy());
        i32::from(clamp_aura(cvttss2si(out).wrapping_add(i32::from(base))))
    }

    fn g8(slot: &Grid8, what: &str) -> Rc<dyn SimGridInterface<i8>> {
        slot.borrow().clone().unwrap_or_else(|| panic!("{what} null (the original does not test)"))
    }

    fn g16(slot: &Grid16, what: &str) -> Rc<dyn SimGridInterface<i16>> {
        slot.borrow().clone().unwrap_or_else(|| panic!("{what} null (the original does not test)"))
    }

    /// Rebuilds the aura grid from the three population grids and their data, using the tract size and the X
    /// and Z counts of the first grid. Clears the hotspot vector; max rating starts at -128 and min at 127.
    /// Per tract: a -128 value in the first grid gives 0. Otherwise `grid_68` + `transient_aura_grid`
    /// (int, clamped to -127..127) is the aura. An aura below the min (or above the max) becomes the new
    /// min (max), recording the tract center `x * size + size / 2`. An aura below the hotspot threshold
    /// adds hotspot `{x, z, 1}`. The three populations (int sum) weight it.
    /// The grids are released. The mayor rating is `weighted / population` (integer division, 0 when
    /// population is not positive), recorded in the history warehouse under `0xa5cbf37`.
    pub fn update_aura_grid(&self) {
        let aura = Self::g8(&self.aura_grid, "+0x58");
        let g68 = Self::g8(&self.grid_68, "+0x68");
        let tr = Self::g8(&self.transient_aura_grid, "+0x70");
        let (a_rows, b_rows, t_rows) = (aura.get_grid_data(), g68.get_grid_data(), tr.get_grid_data());
        let (mut p0, mut p1, mut p2) = (None, None, None);
        let res = ctx().residential_sim();
        res.get_population_grids(&mut p0, &mut p1, &mut p2);
        let pops: [Rc<dyn SimGridInterface<u16>>; 3] =
            [p0, p1, p2].map(|g| g.expect("GetPopulationGrids null (the original does not test)"));
        let pop_rows = [pops[0].get_grid_data(), pops[1].get_grid_data(), pops[2].get_grid_data()];
        let size = aura.get_tract_size();
        let cx = aura.get_tract_count_x();
        let cz = aura.get_tract_count_z();
        self.st.borrow_mut().hotspots.clear();
        self.set_max_rating(-128);
        self.set_min_rating(127);
        let (mut weighted, mut population) = (0i32, 0i32);
        let half = size / 2;
        for x in 0..cx {
            let (xi, px) = (x.wrap::<usize>(), x.wrapping_mul(size).wrapping_add(half));
            let mut pz = half;
            for z in 0..cz {
                let zi = z.wrap::<usize>();
                if b_rows[xi][zi].get() == -128 {
                    a_rows[xi][zi].set(0);
                } else {
                    let s = i32::from(b_rows[xi][zi].get()) + i32::from(t_rows[xi][zi].get());
                    let s = if s <= -128 { -127 } else { s };
                    let v: i8 = if s >= 128 { 127 } else { s.trunc::<i8>() };
                    a_rows[xi][zi].set(v);
                    let vi = i32::from(v);
                    if vi < i32::from(self.min_rating()) {
                        self.set_min_rating(i16::from(v));
                        self.st.borrow_mut().min_rating_point = GridPoint { x: px, y: pz };
                    }
                    if vi > i32::from(self.max_rating()) {
                        self.set_max_rating(i16::from(v));
                        self.st.borrow_mut().max_rating_point = GridPoint { x: px, y: pz };
                    }
                    if self.hotspot_aura_threshold() > vi {
                        self.st.borrow_mut().hotspots.push(Hotspot { x, z, value: 1 });
                    }
                    let pop = i32::from(pop_rows[0][xi][zi].get())
                        + i32::from(pop_rows[1][xi][zi].get())
                        + i32::from(pop_rows[2][xi][zi].get());
                    population = population.wrapping_add(pop);
                    weighted = weighted.wrapping_add(pop.wrapping_mul(vi));
                }
                pz = pz.wrapping_add(size);
            }
        }
        drop(pop_rows);
        for g in pops {
            framework::refcount::release(&*g);
        }
        let rating = if population > 0 { weighted / population } else { 0 };
        self.set_mayor_rating(rating);
        let hw = ctx().history_warehouse();
        hw.record_history_data(0x0a5c_bf37, rating);
    }

    /// Clears the list. Each hotspot, in order, merges into the first entry closer than the threshold, where distance is `max x - min x - min z + max z` (ints). The merge sets `x = (x * n + hx) / (n + 1)`, and the same for z, with `n + 1` as the new count (integer division). If no entry is close, the hotspot is appended.
    /// Finally, entries with a count below the minimum-count threshold are removed.
    pub fn compute_hotspot_list(&self) {
        let hs = self.st.borrow().hotspots.clone();
        let mut list: LinkedList<Hotspot> = LinkedList::new();
        let near = self.hotspot_merge_distance();
        for h in hs {
            let found = list.iter_mut().position(|e| {
                let (mx, nx) = if h.x >= e.x { (h.x, e.x) } else { (e.x, h.x) };
                let (mz, nz) = if h.z >= e.z { (h.z, e.z) } else { (e.z, h.z) };
                if mx.wrapping_sub(nx).wrapping_sub(nz).wrapping_add(mz) < near {
                    let n = e.value;
                    let n1 = n.wrapping_add(1);
                    e.x = e.x.wrapping_mul(n).wrapping_add(h.x) / n1;
                    e.z = e.z.wrapping_mul(n).wrapping_add(h.z) / n1;
                    e.value = n1;
                    true
                } else {
                    false
                }
            });
            match found {
                Some(_) => {}
                None => {
                    list.push_back(h);
                }
            }
        }
        let min = self.hotspot_min_count();
        list = list.into_iter().filter(|e| e.value >= min).collect();
        self.st.borrow_mut().hotspot_list = list;
    }

    /// Draws a uniform random value in 0..100 first. Does nothing more with an empty list or without a riot curve.
    /// Otherwise picks a random list entry with a uniform draw over the list size. If the curve value of its count (float) is above the draw (as float), starts a riot disaster in the city's disaster layer at that entry's tract center.
    pub fn check_for_starting_riot(&self) {
        let draw = self.st.borrow_mut().random.random_double_range_uniform(0.0, 100.0);
        let n = self.st.borrow().hotspot_list.len();
        if self.st.borrow().curve_1e8.is_none() || n == 0 {
            return;
        }
        let draw = draw.to_f32_lossy();
        let i = self.st.borrow_mut().random.random_uint32_uniform(n.trunc::<u32>()).cast_signed();
        let e =
            self.st.borrow().hotspot_list.iter().nth(i.max(0).wrap::<usize>()).copied().expect("the list's i-th entry");
        let riot = {
            let st = self.st.borrow();
            let curve = st.curve_1e8.as_deref().expect("riot curve checked above");
            response_curve_output(curve, e.value.to_f32_lossy()) > draw
        };
        if riot {
            let size = Self::g8(&self.aura_grid, "+0x58").get_tract_size();
            let city = ctx().city();
            let layer = city.get_disaster_layer().expect("GetDisasterLayer null (the original does not test)");
            let Some(mgr) = layer.get_disaster_manager(0xca38_0b06) else { return };
            let half = size / 2;
            mgr.attempt_disaster_start_at(
                e.x.wrapping_mul(size).wrapping_add(half),
                e.z.wrapping_mul(size).wrapping_add(half),
            );
        }
    }

    /// Advances the idle state machine by one step per call; state 0 is idle.
    pub fn do_idle(&self, idle_ticks: u32) {
        match self.idle_state() {
            // The start day (the simulation date number), once initialized.
            1 => {
                if !self.initialized() {
                    return;
                }
                let sim = ctx().simulator();
                self.set_start_sim_date(sim.get_sim_date_number());
                self.set_idle_state(2);
            }
            // The park map from `grid_80` with AssignWithFactor, the factor being the funding of
            // department 0x8a4260a6 (the department budget lookup and its funding percentage).
            2 => {
                let budget = ctx().budget_sim();
                let dept = budget
                    .get_department_budget(0x8a42_60a6)
                    .expect("GetDepartmentBudget null (the original does not test)");
                let factor = dept.get_funding_percentage().0;
                let park = Self::g16(&self.park_map, "+0x88");
                let src = Self::g16(&self.grid_80, "+0x80");
                process_two_grids_on_pool(&*park, &*src, |d, v| assign_with_factor(d, v, &factor));
                self.set_idle_state(3);
            }
            // One grid of the map per call into `grid_b0`: the first assigned, the next ones added,
            // each times its department's funding (1 for key 0 or no budget); past the last (or a
            // key no longer there) the landmark map takes `grid_b0`'s cells.
            3 => {
                let key = self.budget_map_key().cast_unsigned();
                let next = {
                    let map = self.grid_map.borrow();
                    if map.is_empty() {
                        self.set_idle_state(4);
                        return;
                    }
                    if key == u32::MAX {
                        map.iter().next().map(|(k, g)| (*k, g.clone()))
                    } else {
                        if !map.contains_key(&key) {
                            self.set_budget_map_key(-1);
                            self.set_idle_state(4);
                            return;
                        }
                        map.range((std::ops::Bound::Excluded(key), std::ops::Bound::Unbounded))
                            .next()
                            .map(|(k, g)| (*k, g.clone()))
                    }
                };
                let Some((k, grid)) = next else {
                    let src_grid = Self::g16(&self.grid_b0, "+0xb0");
                    let dst_grid = Self::g16(&self.landmark_map, "+0xa8");
                    if !Rc::ptr_eq(&dst_grid, &src_grid) {
                        dst_grid.assign_grid_data(&*src_grid);
                    }
                    self.set_budget_map_key(-1);
                    self.set_idle_state(4);
                    return;
                };
                self.set_budget_map_key(k.cast_signed());
                let mut factor = 1.0f32;
                if k != 0 {
                    let budget = ctx().budget_sim();
                    if let Some(d) = budget.get_department_budget(k) {
                        factor = d.get_funding_percentage().0;
                    }
                }
                let src = grid.expect("the map's grid null (the original does not test)");
                let dst = Self::g16(&self.grid_b0, "+0xb0");
                if key == u32::MAX {
                    process_two_grids_on_pool(&*dst, &*src, |d, v| assign_with_factor(d, v, &factor));
                } else {
                    process_two_grids_on_pool(&*dst, &*src, |d, v| add_with_factor(d, v, &factor));
                }
            }
            // `grid_60` to -128, the lot iterator (new, or back to the list's begin), and the tax
            // effect when there are lots (else back to idle).
            4 => {
                Self::g8(&self.grid_60, "+0x60").set_tract_values(-128);
                let lm = ctx().lot_manager();
                let it = self.lot_iterator.borrow().clone();
                match it {
                    None => *self.lot_iterator.borrow_mut() = Some(safe_lot_iterator(&*lm)),
                    Some(it) => lot_iterator_reset(&it),
                }
                if lm.get_lot_count() == 0 {
                    self.set_idle_state(0);
                } else {
                    self.compute_tax_rate_change_effect();
                    self.set_idle_state(5);
                }
            }
            // Lots until the time budget (a2 ms) runs out: each lot's base aura raises every
            // tract of `grid_60` under its bounding rect (`>> shift`, inclusive) that is below it.
            5 => {
                let g60 = Self::g8(&self.grid_60, "+0x60");
                let shift = g60.get_tract_shift().cast_unsigned();
                let rows = g60.get_grid_data();
                let step = THREAD_STATE.with(|tls| tls.timer_history_aura_baseline.get()[0]);
                let now = mach_time();
                let budget = f32_to_u64((idle_ticks.cast_signed()).to_f32_lossy() * millisecs_to_cycles_coeff());
                let mut t = DynamicLimitTimer { deadline: budget.wrapping_add(now), count: 0, step, timed_out: false };
                let it = self.lot_iterator.borrow().clone().expect("+0xc0 null (the original does not test)");
                loop {
                    t.count = t.count.wrapping_add(t.step);
                    if t.count.trailing_zeros() >= 10 && (t.deadline.wrapping_sub(mach_time()).cast_signed()) < 0 {
                        t.timed_out = true;
                        break;
                    }
                    if t.timed_out {
                        break;
                    }
                    let Some(lot) = lot_iterator_next(&it) else {
                        self.set_idle_state(6);
                        break;
                    };
                    let aura = self.get_lot_base_aura(&*lot).trunc::<i8>();
                    let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                    lot.get_bounding_rect(&mut r);
                    let (x1, z1) = (r.x1.wrapping_shr(shift), r.y1.wrapping_shr(shift));
                    let (x2, z2) = (r.x2.wrapping_shr(shift), r.y2.wrapping_shr(shift));
                    if x1 <= x2 {
                        for x in x1..=x2 {
                            for z in z1..=z2 {
                                let c = &rows[x.wrap::<usize>()][z.wrap::<usize>()];
                                if aura > c.get() {
                                    c.set(aura);
                                }
                            }
                        }
                    }
                }
                dynamic_limit_timer_drop(&mut t);
            }
            // The park map through the curve `curve_150` (no curve: the state stays).
            6 => {
                let st = self.st.borrow();
                let Some(c) = st.curve_150.as_deref() else { return };
                let g60 = Self::g8(&self.grid_60, "+0x60");
                let park = Self::g16(&self.park_map, "+0x88");
                process_two_grids_on_pool(&*g60, &*park, |d, v| add_curve_i16(d, v, Some(c)));
                drop(st);
                self.set_idle_state(7);
            }
            // Each pollution grid i (the pollution grid lookup) whose curve `curves_158`[i] exists.
            7 => {
                let n = self.st.borrow().curves_158.len();
                if n != 0 {
                    let pol = ctx().try_pollution_sim();
                    let g60 = Self::g8(&self.grid_60, "+0x60");
                    for i in 0..n {
                        let st = self.st.borrow();
                        let Some(c) = st.curves_158[i].as_deref() else { continue };
                        let pol = pol.as_ref().expect("SL::spPollutionSim null (the original does not test)");
                        let grid = pol
                            .get_pollution_grid(PollutionSimulator_PollutionType(i.trunc::<u32>()))
                            .expect("GetPollutionGrid null (the original does not test)");
                        process_two_grids_on_pool(&*g60, &*grid, |d, v| add_curve_i16(d, v, Some(c)));
                    }
                }
                self.set_idle_state(8);
            }
            // School grades (from the residential simulator), residential tracts, curve
            // `curve_170`.
            8 => {
                if let Some(c) = self.st.borrow().curve_170.as_deref() {
                    let res = ctx().residential_sim();
                    let grid = res
                        .get_school_average_grade_map()
                        .expect("GetSchoolAverageGradeMap null (the original does not test)");
                    let g60 = Self::g8(&self.grid_60, "+0x60");
                    process_two_grids_for_r_only_f32(&*g60, &*grid, &mut |d, v| add_curve_f32(d, v, Some(c)));
                }
                self.set_idle_state(9);
            }
            // Hospital grades, curve `curve_178`.
            9 => {
                if let Some(c) = self.st.borrow().curve_178.as_deref() {
                    let res = ctx().residential_sim();
                    let grid = res
                        .get_hospital_average_grade_map()
                        .expect("GetHospitalAverageGradeMap null (the original does not test)");
                    let g60 = Self::g8(&self.grid_60, "+0x60");
                    process_two_grids_for_r_only_f32(&*g60, &*grid, &mut |d, v| add_curve_f32(d, v, Some(c)));
                }
                self.set_idle_state(10);
            }
            // Crime (the crime grid lookup on the crime simulator), every tract, curve `curve_180`.
            10 => {
                if let Some(c) = self.st.borrow().curve_180.as_deref() {
                    let crime = ctx().crime_sim();
                    let grid = crime.get_crime_grid().expect("GetCrimeGrid null (the original does not test)");
                    let g60 = Self::g8(&self.grid_60, "+0x60");
                    process_two_grids_on_pool(&*g60, &*grid, |d, v| add_curve_u8(d, v, Some(c)));
                }
                self.set_idle_state(11);
            }
            // Trip length (from the traffic simulator), residential tracts, curve `curve_188`.
            11 => {
                if let Some(c) = self.st.borrow().curve_188.as_deref() {
                    let traffic = ctx().traffic_sim();
                    let grid =
                        traffic.get_trip_length_map().expect("GetTripLengthMap null (the original does not test)");
                    let g60 = Self::g8(&self.grid_60, "+0x60");
                    process_two_grids_for_r_only_u8(&*g60, &*grid, &mut |d, v| add_trip_length_curve(d, v, Some(c)));
                }
                self.set_idle_state(12);
            }
            // Congestion, residential tracts, curve `curve_190`.
            12 => {
                if let Some(c) = self.st.borrow().curve_190.as_deref() {
                    let traffic = ctx().traffic_sim();
                    let grid =
                        traffic.get_congestion_map().expect("GetCongestionMap null (the original does not test)");
                    let g60 = Self::g8(&self.grid_60, "+0x60");
                    process_two_grids_for_r_only_u8(&*g60, &*grid, &mut |d, v| add_curve_u8(d, v, Some(c)));
                }
                self.set_idle_state(13);
            }
            // `grid_78` added as is (AddCurve over signed chars, no curve).
            13 => {
                let g60 = Self::g8(&self.grid_60, "+0x60");
                let g78 = Self::g8(&self.grid_78, "+0x78");
                process_two_grids_on_pool(&*g60, &*g78, |d, v| add_curve_i8(d, v, None));
                self.set_idle_state(14);
            }
            14 => self.idle_blend_into_68(),
            15 => {
                self.update_aura_grid();
                self.set_idle_state(16);
            }
            16 => {
                self.compute_hotspot_list();
                self.check_for_starting_riot();
                self.set_idle_state(17);
            }
            // The transient grid decays (each nonzero tract becomes `(int)((float)v * decay
            // factor)`), then the end of the cycle.
            17 => {
                let tr = Self::g8(&self.transient_aura_grid, "+0x70");
                let rows = tr.get_grid_data();
                let cx = tr.get_tract_count_x();
                let cz = tr.get_tract_count_z();
                decay_transient_grid(&rows, cx, cz, self.transient_decay());
                self.do_end_of_simulation_cycle();
                self.set_idle_state(0);
            }
            _ => {}
        }
    }

    /// State 14 blends the aura grids. It reads the data of both grids and the counts of the second grid, plus the cumulative offset for key `0xaa5b8407` from the ordinance simulator. It computes `keep = 1 - field` and shifts the second grid, then the first.
    /// Per tract of the second grid, it sums and counts the first-grid cells under it that are not -128. If there are none, the value is -128. Otherwise it is `sum / count + offset` (integer division). Unless the old value is -128, the step from the old value is scaled by `keep` and rounded away from zero (floor below zero, ceil above). The result is clamped to -127..127.
    fn idle_blend_into_68(&self) {
        let g60 = Self::g8(&self.grid_60, "+0x60");
        let g68 = Self::g8(&self.grid_68, "+0x68");
        let src = g60.get_grid_data();
        let dst = g68.get_grid_data();
        let cx = g68.get_tract_count_x();
        let cz = g68.get_tract_count_z();
        let ord = ctx().ordinance_sim();
        self.set_ordinance_offset(ord.get_cumulative_offset(0xaa5b_8407, 0));
        let keep = 1.0f32 - self.blend_weight();
        let s68 = g68.get_tract_shift();
        let s60 = g60.get_tract_shift();
        if cx > 0 {
            let d = u32::from(s68.wrapping_sub(s60).trunc::<u8>());
            for x in 0..cx {
                for z in 0..cz {
                    let (x0, x1) = (x.wrapping_shl(d), (x + 1).wrapping_shl(d));
                    let (z0, z1) = (z.wrapping_shl(d), (z + 1).wrapping_shl(d));
                    let old = dst[x.wrap::<usize>()][z.wrap::<usize>()].get();
                    let mut out: i8 = -128;
                    if x0 < x1 {
                        let (mut sum, mut n) = (0i32, 0i32);
                        let mut xx = x0;
                        loop {
                            for zz in z0..z1 {
                                let v = src[xx.wrap::<usize>()][zz.wrap::<usize>()].get();
                                if v != -128 {
                                    n += 1;
                                    sum = sum.wrapping_add(i32::from(v));
                                }
                            }
                            xx += 1;
                            if xx == x1 {
                                break;
                            }
                        }
                        if n != 0 {
                            let mut v = (sum / n).wrapping_add(self.ordinance_offset());
                            if old != -128 {
                                let diff = v.wrapping_sub(i32::from(old));
                                if diff < 0 {
                                    v = floor_magic(diff.to_f32_lossy() * keep).wrapping_add(i32::from(old));
                                } else if diff != 0 {
                                    v = ceil_magic(diff.to_f32_lossy() * keep).wrapping_add(i32::from(old));
                                }
                            }
                            out = if v > 127 {
                                127
                            } else if v <= -127 {
                                -127
                            } else {
                                v.trunc::<i8>()
                            };
                        }
                    }
                    dst[x.wrap::<usize>()][z.wrap::<usize>()].set(out);
                }
            }
        }
        self.set_idle_state(15);
    }

    /// Handles an occupant being inserted or removed. An inserted occupant of type `0xc772bf98` adds transient effect 3 at its position.
    /// Then, for the property holder and its properties `0x27812850` (park effect, on the park grid) and `0x2781284f` (budget effect, on a grid of the map): if either applies, it uses the occupant's cell, moved to the middle of its lot when it has one (see `lot_side_cell`). Each effect uses value and radius ints (`effect_ints`), divides the radius by the grid's tract size, shifts the cell right by the shift, and adds a radius effect.
    /// The budget effect finds its grid via the budget item for purpose `0xaa59670c` (department 0 when there is none). A missing grid is created the same way as at initialization, with the instance set to the key, but only on insertion.
    /// Last, property `0xca5b9305` on the holder is applied at the tract containing the occupant's position.
    pub fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>, inserted: bool) {
        if inserted && occ.get_type() == 0xc772_bf98 {
            let mut p = [0f32; 3];
            occ.get_position(&mut p);
            AuraSimulatorInterface::add_transient_effect_kind(self, p[0], p[2], AuraSimulator_TransientAuraEffect(3));
        }
        let h = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let park = h.get_property(0x2781_2850);
        let budget_effect = h.get_property(0x2781_284f);
        // l120 / l116: uninitialized in the original when neither property exists (then unused).
        let (mut cell_x, mut cell_z) = (0i32, 0i32);
        if park.is_some() || budget_effect.is_some() {
            let mut pos = [0f32; 3];
            occ.get_position(&mut pos);
            let city = self.city.borrow().clone().expect("+0x38 null (the original does not test)");
            city.position_to_cell(pos[0], pos[2], &mut cell_x, &mut cell_z);
            let lm = ctx().lot_manager();
            if let Some(lot) = lm.get_lot(cell_x, cell_z, false) {
                let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                lot.get_bounding_rect(&mut r);
                cell_x = lot_side_cell(r.x1, r.x2, pos[0], || city.cell_width_x());
                cell_z = lot_side_cell(r.y1, r.y2, pos[2], || city.cell_width_z());
            }
        }
        if let Some(p) = park {
            let (v, r) = effect_ints(&*p);
            let magnitude = if inserted { v.to_f32_lossy() } else { v.wrapping_neg().to_f32_lossy() };
            let g = Self::g16(&self.grid_80, "+0x80");
            let radius = r.to_f32_lossy() / g.get_tract_size().to_f32_lossy();
            let shift = g.get_tract_shift().cast_unsigned();
            let (x, z) = (cell_x.wrapping_shr(shift), cell_z.wrapping_shr(shift));
            let data = g.get_grid_data();
            add_radius_effect_i16(&data, g.get_tract_count_x(), g.get_tract_count_z(), x, z, radius, magnitude, 0.0);
        }
        if let Some(p) = budget_effect {
            let (v, r) = effect_ints(&*p);
            let value = if inserted { v } else { v.wrapping_neg() };
            let mut item = BudgetSimulator_BudgetItem::default();
            let budget = ctx().budget_sim();
            let key = if budget.get_budget_item_for_purpose(Some(&h), 0xaa59_670c, &mut item) {
                item.department_id
            } else {
                0
            };
            let found = self.grid_map.borrow().get(&key).cloned();
            let grid = match found {
                Some(g) => Some(g.expect("the map's grid null (the original does not test)")),
                None if inserted => {
                    let g = Self::new_grid_i16(self.tract_size(), key, None);
                    self.grid_map.borrow_mut().insert(key, Some(g.clone()));
                    Some(g)
                }
                None => None,
            };
            if let Some(g) = grid {
                let magnitude = value.to_f32_lossy();
                let radius = r.to_f32_lossy() / g.get_tract_size().to_f32_lossy();
                let shift = g.get_tract_shift().cast_unsigned();
                let (x, z) = (cell_x.wrapping_shr(shift), cell_z.wrapping_shr(shift));
                let data = g.get_grid_data();
                add_radius_effect_i16(
                    &data,
                    g.get_tract_count_x(),
                    g.get_tract_count_z(),
                    x,
                    z,
                    radius,
                    magnitude,
                    0.0,
                );
            }
        }
        let Some(p) = h.get_property(0xca5b_9305) else { return };
        let (v, r) = effect_ints(&*p);
        let magnitude = if inserted { v.to_f32_lossy() } else { v.wrapping_neg().to_f32_lossy() };
        let g = Self::g8(&self.grid_78, "+0x78");
        let radius = r.to_f32_lossy() / g.get_tract_size().to_f32_lossy();
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (mut tx, mut tz) = (0i32, 0i32);
        g.position_to_tract(pos[0], pos[2], &mut tx, &mut tz);
        let data = g.get_grid_data();
        add_radius_effect_i8(&data, g.get_tract_count_x(), g.get_tract_count_z(), tx, tz, radius, magnitude, 0.0);
    }

    /// Returns false only for message `0x66956814` when the state, as unsigned, is below the days-since value stored in the simulator. Otherwise it returns true.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match_msg!(msg {
            // Resource reloaded: the tunables exemplar (GetData1 group, GetData2 instance).
            msg::ExemplarChanged(_) => {
                let group = msg.get_data(1).trunc::<u32>();
                let instance = msg.get_data(2).trunc::<u32>();
                if group == 0xe7e2_c2db && instance == 0xaa02_3079 {
                    self.read_simulator_tunable_values();
                }
            }
            msg::Daily(_) => {
                self.do_idle(5);
                let st = self.idle_state().cast_unsigned();
                if st != 0 {
                    let sim = ctx().simulator();
                    let days = (sim.get_sim_date_number().cast_unsigned())
                        .wrapping_sub(self.start_sim_date().cast_unsigned());
                    if st < days {
                        return false;
                    }
                }
            }
            msg::Idle(_) => self.do_idle(msg.get_data(3).trunc::<u32>()),
            // Occupant inserted / removed, unless its holder has property 0x29244db.
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                let occ = msg_occupant(msg).expect("GetVoid1 null (the original does not test)");
                let h = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
                if !h.has_property(0x0292_44db) {
                    self.do_occupant_changed(&occ, t == 0x99ef_1142);
                }
            }
            msg::OrdinanceOn(_) => {
                let ord = ctx().ordinance_sim();
                self.set_ordinance_offset(ord.get_cumulative_offset(0xaa5b_8407, 0));
            }
            // After a version-8 load: every building with property 0x2781284f removed and
            // inserted again, so the budget grids are rebuilt.
            msg::CityPostInit(_) => {
                if self.loaded_version8() {
                    let lm = ctx().lot_manager();
                    let it = safe_lot_iterator(&*lm);
                    while let Some(lot) = lot_iterator_next(&it) {
                        let Some(b) = lot.get_building() else { continue };
                        let h = b
                            .as_occupant()
                            .as_property_holder()
                            .expect("AsPropertyHolder null (the original does not test)");
                        if !h.has_property(0x2781_284f) {
                            continue;
                        }
                        self.do_occupant_changed(&b.as_occupant(), false);
                        self.do_occupant_changed(&b.as_occupant(), true);
                    }
                    safe_list_iterator_release(it);
                }
            }
            msg::GraphsView(_) if self.idle_state() == 0 => {
                self.set_idle_state(1);
            }
            _ => {}
        });
        true
    }
}

impl Drop for AuraSimulator {
    /// Drop frees the owned storage (the curve vector, the hotspot list and vector, and the map nodes), but not the grids or curves, which shutdown releases. Rust drops the fields automatically. A simulator that was never shut down also frees its curves here (memory only).
    fn drop(&mut self) {}
}

impl Object for AuraSimulator {
    // Interface queries are dispatched in comparison order.
    // AddRef increments the reference count. Release decrements it while the count is 2 or more and returns the new count. Otherwise it shuts the simulator down, drops it, and returns 0.
    framework::interfaces! { AuraSimulator [ref_count => AuraSimulator::shutdown_impl] {
        dyn AuraSimulatorInterface,
        dyn Serializable,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl AuraSimulatorInterface for AuraSimulator {
    fn init(&self) -> bool {
        self.init_impl()
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Returns the aura value at the given cell by delegating to the aura grid's cell lookup with the same arguments.
    fn get_aura_value(&self, x: i32, z: i32) -> i8 {
        Self::g8(&self.aura_grid, "+0x58").get_cell_value(x, z)
    }

    /// Adds a transient effect at (x, z) with the given radius and value. The radius is divided by the transient grid's tract width, and the position is converted to a tract. It then adds a radius effect of signed bytes to the transient grid's data, using its counts, the radius, the value, and a final 0.
    fn add_transient_effect(&self, x: f32, z: f32, full_radius: f32, amount: f32) {
        let g = Self::g8(&self.transient_aura_grid, "+0x70");
        let radius = full_radius / g.get_tract_width_x();
        let (mut tx, mut tz) = (0i32, 0i32);
        g.position_to_tract(x, z, &mut tx, &mut tz);
        let data = g.get_grid_data();
        add_radius_effect_i8(&data, g.get_tract_count_x(), g.get_tract_count_z(), tx, tz, radius, amount, 0.0);
    }

    /// Forwards to the four-float transient effect only when both the kind's stored radius and stored value are nonzero (NaN counts as nonzero).
    /// Indexing uses the raw enum value, so a kind above 3 panics here, where it would otherwise read past the arrays.
    fn add_transient_effect_kind(&self, x: f32, z: f32, kind: AuraSimulator_TransientAuraEffect) {
        let k = kind.0 as usize;
        let radius = self.transient_b()[k];
        if radius == 0.0 {
            return;
        }
        let value = self.transient_a()[k];
        if value == 0.0 {
            return;
        }
        AuraSimulatorInterface::add_transient_effect(self, x, z, radius, value);
    }

    /// Returns the mayor rating: the low byte of the stored value, sign-extended.
    fn get_mayor_rating(&self) -> i32 {
        i32::from(self.mayor_rating().trunc::<i8>())
    }

    /// Writes the stored max-rating point (8 bytes) into the output parameter and returns the stored low byte, sign-extended.
    fn get_max_mayor_rating(&self, out_point: &mut GridPoint<i32>) -> i32 {
        let p = self.st.borrow().max_rating_point;
        *out_point = GridPoint { x: p.x, y: p.y };
        i32::from(self.max_rating().trunc::<i8>())
    }

    /// Writes the stored min-rating point into the output parameter and returns the stored low byte, sign-extended.
    fn get_min_mayor_rating(&self, out_point: &mut GridPoint<i32>) -> i32 {
        let p = self.st.borrow().min_rating_point;
        *out_point = GridPoint { x: p.x, y: p.y };
        i32::from(self.min_rating().trunc::<i8>())
    }

    /// Ends the given strike. Strike 0 or 1 ends the police strike, 0 or 2 the fire one, 0 or 3 the health one, and 0 or 4 the school one. Missing simulators are skipped.
    fn bust_strike(&self, strike_buster: AuraSimulator_eStrikeBuster) {
        let k = strike_buster.0;
        if k <= 1
            && let Some(p) = ctx().try_police_sim()
        {
            p.end_strike();
        }
        if k | 2 == 2
            && let Some(f) = ctx().try_fire_protection_sim()
        {
            f.end_strike();
        }
        if (k == 0 || k == 3)
            && let Some(r) = ctx().try_residential_sim()
        {
            r.end_health_strike();
        }
        if k | 4 == 4
            && let Some(r) = ctx().try_residential_sim()
        {
            r.end_school_strike();
        }
    }

    /// Returns the aura grid.
    fn get_aura_grid(&self) -> Option<Rc<dyn SimGridInterface<i8>>> {
        self.aura_grid.borrow().clone()
    }

    /// Returns the transient aura grid.
    fn get_transient_aura_grid(&self) -> Option<Rc<dyn SimGridInterface<i8>>> {
        self.transient_aura_grid.borrow().clone()
    }

    /// Returns the park map.
    fn get_park_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        self.park_map.borrow().clone()
    }

    /// Returns the landmark map.
    fn get_landmark_map(&self) -> Option<Rc<dyn SimGridInterface<i16>>> {
        self.landmark_map.borrow().clone()
    }
}

impl Serializable for AuraSimulator {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }

    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }

    framework::gzclsid! {
        /// The class identifier is `0x990bdd8`.
        return CLSID_AURA_SIMULATOR
    }
}

impl MessageTarget2Interface for AuraSimulator {
    /// Handles an incoming message by delegating to `do_message_impl`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

#[cfg(test)]
mod tests_curves;
#[cfg(test)]
mod tests_effects;
#[cfg(test)]
mod tests_idle;
#[cfg(test)]
mod tests_lot_aura;
#[cfg(test)]
mod tests_months;
#[cfg(test)]
mod tests_plain_state;
#[cfg(test)]
mod tests_parallel {
    use super::tests_support::{curve, grid};
    use super::*;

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

    /// How a random word becomes a destination and a source cell.
    type Fill<D, S> = (fn(u32) -> D, fn(u32) -> S);

    /// Fills both grids from the seed, runs one walk and returns the destination.
    fn walk<D: ::av_lib::sim_grid::SimGridValue + Send, S: ::av_lib::sim_grid::SimGridValue + GridCell>(
        cells: i32,
        (dst_size, src_size): (i32, i32),
        value: Fill<D, S>,
        cb: &(impl Fn(&mut D, S) + Sync),
        parallel: bool,
    ) -> Vec<D> {
        let dst = grid::<D>(dst_size, cells, (value.0)(0));
        let src = grid::<S>(src_size, cells, (value.1)(0));
        let mut r = stream(0x5eed_0004);
        dst.get_grid_data().iter().flatten().for_each(|c| c.set((value.0)(r())));
        src.get_grid_data().iter().flatten().for_each(|c| c.set((value.1)(r())));
        if parallel {
            process_two_grids_on_pool(&*dst, &*src, cb);
        } else {
            process_two_grids_with_callback(&*dst, &*src, &mut |d, v| cb(d, v));
        }
        dst.get_grid_data().iter().flatten().map(Cell::get).collect()
    }

    fn check<D, S>(value: Fill<D, S>, cb: impl Fn(&mut D, S) + Sync)
    where
        D: ::av_lib::sim_grid::SimGridValue + Send + PartialEq + std::fmt::Debug,
        S: ::av_lib::sim_grid::SimGridValue + GridCell,
    {
        // Same shift, finer destination, coarser destination.
        for sizes in [(1, 1), (1, 4), (4, 1)] {
            for side in [256, 512] {
                let cells = side * sizes.0;
                let expected = walk(cells, sizes, value, &cb, false);
                assert_eq!(expected.len(), (side * side).wrap::<usize>());
                for threads in [1, 8] {
                    let got = on_pool(threads, || walk(cells, sizes, value, &cb, true));
                    assert_eq!(got, expected, "sizes {sizes:?}, side {side}, {threads} threads");
                }
            }
        }
    }

    fn short(r: u32) -> i16 {
        let [a, b, c, _] = r.to_le_bytes();
        [i16::MIN, i16::MAX, 0, -1, i16::from_le_bytes([a, b])][usize::from(c % 5)]
    }

    fn signed(r: u32) -> i8 {
        let [a, b, ..] = r.to_le_bytes();
        [i8::MIN, i8::MAX, -127, 0, i8::from_le_bytes([a])][usize::from(b % 5)]
    }

    fn unsigned(r: u32) -> u8 {
        let [a, b, ..] = r.to_le_bytes();
        [0, 255, a][usize::from(b % 3)]
    }

    #[test]
    fn funding_walks_are_identical_for_any_thread_count() {
        check((short, short), |d, v| assign_with_factor(d, v, &1.37));
        check((short, short), |d, v| add_with_factor(d, v, &0.73));
    }

    #[test]
    fn curve_walks_are_identical_for_any_thread_count() {
        let c = curve(&[(-30000.0, -200.0), (0.0, 1.5), (100.0, 40.25), (30000.0, 200.0)]);
        check((signed, short), |d, v| add_curve_i16(d, v, Some(&c)));
        check((signed, unsigned), |d, v| add_curve_u8(d, v, Some(&c)));
        check((signed, signed), |d, v| add_curve_i8(d, v, None));
    }
}
#[cfg(test)]
mod tests_rating;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
pub(crate) mod tests_support;

#[cfg(test)]
mod tests_parallel_decay {
    use super::*;
    use std::cell::Cell;

    fn grid(side: usize) -> Vec<Vec<Cell<i8>>> {
        (0..side).map(|x| (0..side).map(|z| Cell::new(((x * 131 + z * 17) % 256) as u8 as i8)).collect()).collect()
    }

    fn flat(g: &[Vec<Cell<i8>>]) -> Vec<i8> {
        g.iter().flatten().map(Cell::get).collect()
    }

    /// Behaviour: the transient decay gives the same grid sequentially, on one thread and on eight. Why: every tract is independent, so the pool must not change a value.
    #[test]
    fn transient_decay_is_identical_for_any_thread_count() {
        let side = 200usize; // 40000 tracts, above the pool threshold
        let n = side as i32;
        let expected: Vec<i8> = flat(&grid(side))
            .iter()
            .map(|&v| if v != 0 { cvttss2si(f32::from(v) * 0.9).trunc::<i8>() } else { 0 })
            .collect();
        assert_ne!(expected, flat(&grid(side)));
        for threads in [1, 8] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("thread pool");
            let got = pool.install(|| {
                let g = grid(side);
                decay_transient_grid(&g, n, n, 0.9);
                flat(&g)
            });
            assert_eq!(got, expected, "{threads} threads");
        }
    }
}

#[cfg(test)]
mod tests_mismatched_grids {
    use super::tests_support::{get, grid, put};
    use super::*;

    /// Behaviour: grids with the same tract size but different tract counts pair only their common tracts. Why: a grid loaded from a save may be smaller than its partner, and indexing past it must not panic.
    #[test]
    fn same_resolution_grids_of_different_size_pair_the_common_tracts() {
        let dst = grid::<i16>(4, 16, 0);
        let src = grid::<i16>(4, 8, 0);
        put(&src, 1, 1, 5);
        process_two_grids_with_callback_i16(&*dst, &*src, &mut |d, v| *d = v);
        assert_eq!(get(&dst, 1, 1), 5);
        assert_eq!(get(&dst, 3, 3), 0);
    }
}
