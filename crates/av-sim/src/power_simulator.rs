//! Power simulator for the city: holds the powered grid, the consumption vector and matrices, the power poles and plants, the month's counters, and the tunables and response curves.
//! Also holds the `Bit1_*` bitmap helpers, which only the power simulator uses.
//! Differences in behaviour:
//! Pointers that are dereferenced without a null test (the city, the Init services, the newly created department, the line item) panic with the reason instead of crashing.
//! Memory that would otherwise be uninitialized (the new object, the bitmaps allocated in Read, read locals the stream does not fill) starts at zero.
//! An index outside the bitmap or matrix panics instead of reading or writing past the end.
//! Writing with an empty `vector<vector<short>>` uses an inner size of 0 instead of reading the first element's size unchecked.

use ::av_lib::load_save_help::LoadError;
use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::math::Rect;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;

// Bitmaps with one bit per cell; `pitch` bits per row.

/// The first `(width * height) >> 5` words of `dst` are `XORed` with `src`, from last to first; never more words
/// than both bitmaps hold.
pub fn bit1_xor(dst: &mut [u32], src: &[u32], width: i32, height: i32) {
    let cells = u64::from(width.cast_unsigned()) * u64::from(height.cast_unsigned());
    let mut i = usize::try_from(cells >> 5).unwrap_or(usize::MAX).min(dst.len()).min(src.len());
    while i > 0 {
        dst[i - 1] ^= src[i - 1];
        i -= 1;
    }
}

/// Word index from the original (int widened to 64 bits); a negative value panics in the slice.
fn wi(i: i64) -> usize {
    usize::try_from(i).expect("negative bitmap index (the original reads outside the buffer)")
}

/// Grows a selection horizontally: on the rows `[*min_row, *max_row)`, each word of the selection gets its horizontal neighbours (`>> 1`, `<< 1`, bit 31 of the previous word and bit 0 of the next) within the mask. The bitmaps are `size` bits wide and `height` rows tall. The range is updated to the rows that changed (`height`/0 if none). Returns true if anything changed.
pub fn bit1_selection_grow_horiz(
    sel: &mut [u32],
    mask: &[u32],
    size: i32,
    height: i32,
    min_row: &mut i32,
    max_row: &mut i32,
) -> bool {
    let mut row_lo = *min_row;
    let row_hi = *max_row;
    *min_row = height;
    *max_row = 0;
    if row_lo >= row_hi {
        return false;
    }
    let mut changed = false;
    let mut word_base: i32 = (size >> 5).wrapping_mul(row_lo);
    loop {
        let idx = i64::from(word_base);
        let cur = sel[wi(idx)];
        let mut next = sel[wi(idx + 1)];
        let grown = (cur >> 1 | cur | (cur << 1 | next << 31)) & mask[wi(idx)];
        if grown != cur {
            if row_lo < *min_row {
                *min_row = row_lo;
            }
            if row_lo >= *max_row {
                *max_row = row_lo + 1;
            }
            sel[wi(idx)] = grown | cur;
            changed = true;
        }
        let mut next_base = word_base.wrapping_add(1);
        let mut carry = cur >> 31 | next | (next >> 1 | next << 1);
        let last_word;
        if size >= 96 {
            let mut m = idx + 1;
            let mut s = idx + 2;
            let mut remaining = size - 64;
            loop {
                let w = sel[wi(s)];
                let new_word = (w << 31 | carry) & mask[wi(m)];
                if new_word != next {
                    if row_lo < *min_row {
                        *min_row = row_lo;
                    }
                    if row_lo >= *max_row {
                        *max_row = row_lo + 1;
                    }
                    sel[wi(s - 1)] = new_word | next;
                    changed = true;
                }
                carry = next >> 31 | w | w >> 1 | w << 1;
                m += 1;
                s += 1;
                remaining -= 32;
                if remaining <= 31 {
                    last_word = w;
                    break;
                }
                next = w;
            }
            next_base = next_base.wrapping_add((((size - 96).cast_unsigned() >> 5) + 1).cast_signed());
        } else {
            last_word = next;
        }
        let next_idx = i64::from(next_base);
        let end_idx = carry & mask[wi(next_idx)];
        if end_idx != last_word {
            if row_lo < *min_row {
                *min_row = row_lo;
            }
            if row_lo >= *max_row {
                *max_row = row_lo + 1;
            }
            sel[wi(next_idx)] = end_idx | last_word;
            changed = true;
        }
        word_base = next_base.wrapping_add(1);
        row_lo += 1;
        if row_lo == row_hi {
            return changed;
        }
    }
}

/// Grows a selection vertically: per 32-bit column of the `size` bits of a row, each row of `[*min_row, *max_row)` gets the neighbours above and below within the mask (the first row only the one below, the last only the one above, using the values read before any writes). The range is updated to the rows that changed (`height`/0 if none).
pub fn bit1_selection_grow_vert(
    sel: &mut [u32],
    mask: &[u32],
    size: i32,
    height: i32,
    min_row: &mut i32,
    max_row: &mut i32,
) -> bool {
    let row_lo = *min_row;
    let row_hi = *max_row;
    *min_row = height;
    *max_row = 0;
    let row_stride = size >> 5;
    let w = i64::from(row_stride);
    let mut changed = false;
    let mut y: i32 = 0;
    let mut col: i64 = 0;
    while y < size {
        let mut last_row = row_hi - 1;
        let first_row = row_lo + 1;
        let mut second_last = row_hi - 2;
        let stride_span = (row_hi - 3 - row_lo + 1).wrapping_mul(row_stride);
        let mut row = row_lo + 2;
        let word_idx = i64::from(y.cast_unsigned() >> 5) + i64::from(row_lo.wrapping_mul(row_stride));
        let center = sel[wi(word_idx)];
        let mut below_idx: i32 = (word_idx + w).trunc::<i32>();
        let mut below = sel[wi(word_idx + w)];
        let mut acc = below | center;
        let mask_word = mask[wi(word_idx)];
        if (acc & mask_word) != center {
            if row_lo < *min_row {
                *min_row = row_lo;
            }
            if row_lo >= *max_row {
                *max_row = first_row;
            }
            sel[wi(word_idx)] = mask_word & below | center;
            changed = true;
        }
        let last_val;
        if first_row < last_row {
            // v10/v11 = row v6+1, v12 = row v6+2, in the current column; v26 moves one row.
            let base1 = (w + i64::from(row_lo.wrapping_mul(row_stride))) + col;
            let base2 = (i64::from(row_lo.wrapping_mul(row_stride)) + w * 2) + col;
            let mut step: i64 = 0;
            loop {
                let next = sel[wi(base2 + step)];
                let grown = (acc | next) & mask[wi(base1 + step)];
                if grown != below {
                    let changed_row = row - 1;
                    if changed_row < *min_row {
                        *min_row = changed_row;
                    }
                    if changed_row >= *max_row {
                        *max_row = row;
                    }
                    sel[wi(base1 + step)] = grown | below;
                    changed = true;
                }
                acc = below | next;
                step += w;
                row += 1;
                if row_hi == row {
                    last_val = next;
                    break;
                }
                below = next;
            }
            below_idx = below_idx.wrapping_add(stride_span);
        } else {
            last_val = below;
            last_row = first_row;
            second_last = row_lo;
        }
        let above = i64::from(below_idx);
        let cur_word = acc & mask[wi(above)];
        if cur_word != last_val {
            if last_row < *min_row {
                *min_row = last_row;
            }
            if last_row >= *max_row {
                *max_row = second_last + 2;
            }
            sel[wi(above)] = cur_word | last_val;
            changed = true;
        }
        y += 32;
        col += 1;
    }
    changed
}

/// Grows a selection by up to `iterations` passes of horizontal growth (range `[*min, *max)`) and vertical growth (range enlarged by one row on each side, within the `height` rows). The bitmaps are `size` bits wide. Stops when neither changes. Returns the number of passes; `*min_row`/`*max_row` only receive the range of the passes before the last one.
pub fn bit1_selection_grow(
    sel: &mut [u32],
    mask: &[u32],
    size: i32,
    height: i32,
    iterations: i32,
    min_row: &mut i32,
    max_row: &mut i32,
) -> i32 {
    let mut lo = *min_row;
    let mut l64 = lo;
    let mut hi = *max_row;
    let mut l60 = hi;
    let mut l56 = lo;
    let mut l52 = hi;
    if lo > 0 {
        l56 = lo - 1;
    }
    if hi < height - 1 {
        l52 = hi + 1;
    }
    if iterations <= 0 {
        return 0;
    }
    let mut pass_count = 1;
    let mut prev_lo = lo;
    loop {
        if lo < prev_lo {
            *min_row = lo;
        }
        if hi > *max_row {
            *max_row = hi;
        }
        let h = bit1_selection_grow_horiz(sel, mask, size, height, &mut l64, &mut l60);
        let v = bit1_selection_grow_vert(sel, mask, size, height, &mut l56, &mut l52);
        lo = if l64 < l56 { l64 } else { l56 };
        l64 = lo;
        l56 = lo;
        hi = if l60 > l52 { l60 } else { l52 };
        l60 = hi;
        l52 = hi;
        if lo > 0 {
            l56 = lo - 1;
        }
        if hi < height {
            l52 = hi + 1;
        }
        if !(h | v) || pass_count >= iterations {
            return pass_count;
        }
        prev_lo = *min_row;
        pass_count += 1;
    }
}

/// Fills the words `from..from + n` that the bitmap has.
fn fill_words(bits: &mut [u32], from: usize, n: usize, value: u32) {
    let end = from.saturating_add(n).min(bits.len());
    if let Some(words) = bits.get_mut(from..end) {
        words.fill(value);
    }
}

/// The common indices of the rect bit helpers: the rectangle is read as x0, y0, x1 and y1,
/// inclusive.
/// `(-1 << x0, (2 << x1) - 1, word of (x0, y0), word of (x1, y0), words per line)`; shifts mask the
/// count to 5 bits.
fn rect_words(pitch: i32, r: &Rect) -> (i32, i32, u32, u32, u32) {
    let first = (-1i32).wrapping_shl(r.left.cast_unsigned());
    let last = 2i32.wrapping_shl(r.right.cast_unsigned()).wrapping_sub(1);
    let row_base = (r.top.cast_unsigned()).wrapping_mul(pitch.cast_unsigned());
    let w0 = ((r.left.cast_unsigned()).wrapping_add(row_base).cast_signed() >> 5).cast_unsigned();
    let w1 = (row_base.wrapping_add(r.right.cast_unsigned()).cast_signed() >> 5).cast_unsigned();
    (first, last, w0, w1, (pitch >> 5).cast_unsigned())
}

/// Sets the bits of the rectangle (rows `y0..=y1`, unsigned comparison); the middle words are filled with `0xff` bytes.
pub fn bit1_rect_set(bits: &mut [u32], pitch: i32, r: &Rect) {
    let (first_mask, last_mask, mut w0, w1, stride) = rect_words(pitch, r);
    let mut row = r.top.cast_unsigned();
    if w0 == w1 {
        let both_mask = (last_mask & first_mask).cast_unsigned();
        while row <= r.bottom.cast_unsigned() {
            // Rows only go down: past the bitmap's end there is nothing left to do.
            let Some(word) = bits.get_mut(w0 as usize) else { break };
            *word |= both_mask;
            w0 = w0.wrapping_add(stride);
            row = row.wrapping_add(1);
        }
        return;
    }
    let n = w1.wrapping_sub(w0).wrapping_sub(1) as usize;
    let mut off: u32 = 0;
    while row <= r.bottom.cast_unsigned() {
        let Some(word) = bits.get_mut(w0.wrapping_add(off) as usize) else { break };
        *word |= first_mask.cast_unsigned();
        if let Some(word) = bits.get_mut(w1.wrapping_add(off) as usize) {
            *word |= last_mask.cast_unsigned();
        }
        let a = w0.wrapping_add(off).wrapping_add(1);
        if a < w1.wrapping_add(off) {
            fill_words(bits, a as usize, n, u32::MAX);
        }
        row = row.wrapping_add(1);
        off = off.wrapping_add(stride);
    }
}

/// Clears the bits of the rectangle (using the masks `~(-1 << x0)` and `-2 << x1`); the middle words are zeroed.
pub fn bit1_rect_clear(bits: &mut [u32], pitch: i32, r: &Rect) {
    let (first, _, mut w0, w1, stride) = rect_words(pitch, r);
    let keep_left = !first;
    let keep_right = (-2i32).wrapping_shl(r.right.cast_unsigned());
    let mut row = r.top.cast_unsigned();
    if w0 == w1 {
        let keep_both = (keep_right | keep_left).cast_unsigned();
        while row <= r.bottom.cast_unsigned() {
            // Rows only go down: past the bitmap's end there is nothing left to do.
            let Some(word) = bits.get_mut(w0 as usize) else { break };
            *word &= keep_both;
            w0 = w0.wrapping_add(stride);
            row = row.wrapping_add(1);
        }
        return;
    }
    let n = w1.wrapping_sub(w0).wrapping_sub(1) as usize;
    let mut off: u32 = 0;
    while row <= r.bottom.cast_unsigned() {
        let Some(word) = bits.get_mut(w0.wrapping_add(off) as usize) else { break };
        *word &= keep_left.cast_unsigned();
        if let Some(word) = bits.get_mut(w1.wrapping_add(off) as usize) {
            *word &= keep_right.cast_unsigned();
        }
        let a = w0.wrapping_add(off).wrapping_add(1);
        if a < w1.wrapping_add(off) {
            fill_words(bits, a as usize, n, 0);
        }
        row = row.wrapping_add(1);
        off = off.wrapping_add(stride);
    }
}

/// True if any bit of the rectangle is set.
pub fn bit1_rect_test_any(bits: &[u32], pitch: i32, r: &Rect) -> bool {
    let (first_mask, last_mask, mut w0, mut w1, stride) = rect_words(pitch, r);
    let mut row = r.top.cast_unsigned();
    let bottom = r.bottom.cast_unsigned();
    if row > bottom {
        return false;
    }
    if w0 == w1 {
        let both_mask = (last_mask & first_mask).cast_unsigned();
        loop {
            let Some(&word) = bits.get(w0 as usize) else { return false };
            if word & both_mask != 0 {
                return true;
            }
            w0 = w0.wrapping_add(stride);
            row = row.wrapping_add(1);
            if row > bottom {
                return false;
            }
        }
    }
    loop {
        let Some(&word) = bits.get(w0 as usize) else { return false };
        if word & first_mask.cast_unsigned() != 0
            || bits.get(w1 as usize).is_some_and(|w| w & last_mask.cast_unsigned() != 0)
        {
            return true;
        }
        let mut mid = w0.wrapping_add(1);
        while mid < w1 {
            if bits.get(mid as usize).is_some_and(|&w| w != 0) {
                return true;
            }
            mid += 1;
        }
        w0 = w0.wrapping_add(stride);
        w1 = w1.wrapping_add(stride);
        row = row.wrapping_add(1);
        if row > bottom {
            return false;
        }
    }
}

/// `dst |= src` over the rectangle. Known bug: the loop over the middle words repeats `dst[w0] |= src[w0]` (the first whole word, without a mask) instead of walking the middle, which is left without the OR.
pub fn bit1_rect_or(dst: &mut [u32], src: &[u32], pitch: i32, r: &Rect) {
    let (first_mask, last_mask, mut w0, mut w1, stride) = rect_words(pitch, r);
    let mut row = r.top.cast_unsigned();
    if w0 == w1 {
        let both_mask = (last_mask & first_mask).cast_unsigned();
        while row <= r.bottom.cast_unsigned() {
            let (Some(d), Some(s)) = (dst.get_mut(w0 as usize), src.get(w0 as usize)) else { break };
            *d |= s & both_mask;
            w0 = w0.wrapping_add(stride);
            row = row.wrapping_add(1);
        }
        return;
    }
    let mid_count = w1.wrapping_sub(1).wrapping_sub(w0);
    while row <= r.bottom.cast_unsigned() {
        let i = w0 as usize;
        if i >= dst.len().min(src.len()) {
            break;
        }
        dst[i] |= src[i] & first_mask.cast_unsigned();
        if let (Some(d), Some(s)) = (dst.get_mut(w1 as usize), src.get(w1 as usize)) {
            *d |= s & last_mask.cast_unsigned();
        }
        if w0.wrapping_add(1) < w1 {
            let mut n = mid_count;
            loop {
                dst[i] |= src[i];
                n = n.wrapping_sub(1);
                if n == 0 {
                    break;
                }
            }
        }
        w0 = w0.wrapping_add(stride);
        w1 = w1.wrapping_add(stride);
        row = row.wrapping_add(1);
    }
}

// ---------------------------------------------------------------------------
// PowerSimulator
// ---------------------------------------------------------------------------

/// The interface lookup returns the MessageTarget2Interface interface of this object.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// Read uses the IID of the powered grid when it reads the grid through `ReadSerializable`.
pub const IID_SIM_GRID_U8: u32 = 0xc9bd939a;
/// Read: IID of the poles (PowerPoleOccupantInterface) in `ReadSerializable`.
pub const IID_POWER_POLE_OCCUPANT: u32 = 0xa8c86142;
/// Init creates the powered grid inline as an unsigned-char sim grid and sets its instance ID.
pub const SIM_GRID_U8_CLSID: u32 = 0x49b9e602;
pub const POWERED_GRID_ID: u32 = 0x49d5bc86;
/// Init: `AddAgent` no spSimulator, nesta ordem de fases, com o nome "cSC4PowerSimulator".
pub const AGENT_PHASES: [i32; 3] = [6, 4, 10];
/// Init: SetHistoryDataQueueLength(id, 2) no spHistoryWarehouse, nesta ordem.
pub const HISTORY_IDS: [u32; 9] =
    [0xaa120d5e, 0xaa120d61, 0xaa120d63, 0xaa120d65, 0xaa120d66, 0xaa120d68, 0xaa120d6a, 0xaa120d6b, 0xaa120d6d];
/// Init and Shutdown send the message-service notifications in this fixed order.
pub const MESSAGES: Subscriptions = subscriptions![
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::ZoneChange,
    msg::ReloadTunables,
    msg::TerrainEditA,
    msg::OrdinanceOn,
    msg::LotStateChanged,
    msg::UtilityStatus,
    msg::SymmetricConnectionsDone,
    msg::CityPostInit
];
/// Init: GetDepartmentBudget/CreateDepartmentBudget, `SetDepartmentName`, CreateLineItem(1) e `SetName`.
pub const DEPARTMENT_ID: (u32, u32) = (0x8910bc8a, 0x4a357eaf);
pub const DEPARTMENT_NAME: (u32, u32) = (0x6a3ff01c, 0x4a493980);
pub const LINE_ITEM_ID: u32 = 1;
pub const LINE_ITEM_NAME: (u32, u32) = (0x6a3ff01c, 0x2a75f757);
/// Write emits the version as a Uint16; Read accepts saves up to this version.
pub const SAVE_VERSION: u16 = 6;
/// Reads the simulator tunables from the exemplar for the tuning key, along with its properties.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534284a, group_id: 0xe7e2c2db, instance_id: 0xc911e35b };
pub const PROP_F314: u32 = 0xa911e2f1;
pub const PROP_F318: u32 = 0xe911e2fc;
pub const PROP_F3F0: u32 = 0x29121e8b;
pub const PROP_CURVE_408: u32 = 0x6911e2df;
pub const PROP_MAX_FUNDING: u32 = 0xe911e2d1;
pub const PROP_F3F8: u32 = 0x09122027;
pub const PROP_F3FC: u32 = 0x2912202e;
pub const PROP_F400: u32 = 0x49122036;
pub const PROP_CURVE_428: u32 = 0x0911e2e6;
pub const PROP_CURVE_448: u32 = 0x0911e2e8;
pub const PROP_CURVE_468: u32 = 0x0911e2e9;
pub const PROP_CURVE_488: u32 = 0xaa713782;
/// The ordinance factor is the cumulative factor from the ordinance simulator for ID 0x0911e117,
/// read with a zero argument, and is stored in `ordinance_factor`.
pub const ORDINANCE_FACTOR_ID: u32 = 0x0911e117;

thread_local! {
    /// Whether the simulator's static initialization has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Gets the exemplar resource from the resource manager (interface ID 0xa52160f5), then views it as
/// a property holder.
fn exemplar_holder(key: &PersistResourceKey) -> Option<Rc<dyn PropertyHolderInterface>> {
    let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
    let exemplar = rm.get_resource(key, IID_ISC_RES_EXEMPLAR).and_then(|b| b.role::<dyn ResExemplarInterface>())?;
    Some(exemplar.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder"))
}

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_f32;

/// Evaluates the response curve at `x` using its stored points. The av_iface curve type does not yet provide this method.
pub fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

pub use framework::x86::cvttss2si as cvtt32;

fn pt(x: f32, y: f32) -> GridPoint<f32> {
    GridPoint { x, y }
}

/// Converts one axis of a position to a cell index: computes `1.0 / width`, multiplies it by the position, and truncates toward zero.
pub fn position_to_cell_axis(width: f32, pos: f32) -> i32 {
    cvtt32((1.0 / width) * pos)
}

/// Converts one axis of a cell index to a position: converts the cell to float and multiplies it by the width.
pub fn cell_to_position_axis(width: f32, cell: f32) -> f32 {
    width * cell
}

/// Largest consumption-grid side a save may announce.
const MAX_SAVED_CONSUMPTION_GRID: u32 = 4096;

/// Element of the power-plant list, 16 bytes: a u32 (written and read as Uint32) followed by the power plant's occupant handle. Read builds each list node as 32 bytes, copying these 16 bytes in after a 16-byte link header.
pub struct PowerPlantNode {
    pub state: u32,
    pub occupant: Option<Rc<dyn OccupantInterface>>,
}

/// Plain-data core of [`PowerSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct PowerState {
    /// Whether initialization has finished.
    pub initialized: bool,
    /// Whether the grids and bitmaps are ready. Set during initialization; the read also turns it
    /// on.
    pub grids_ready: bool,
    /// Active flag, used in `DoMessage` and `DoIdle`.
    pub active: u8,
    /// Signed 32-bit values, not included in the save output.
    pub month_index: i32,
    pub grid_production: i32,
    pub grid_consumption: i32,
    /// Updated during idle ticks and the power grid update; not part of the save output.
    pub grid_import: i32,
    pub grid_export: i32,
    pub grid_demand: u32,
    /// Monthly totals of production, consumption, import, export and demand.
    pub monthly_production: i32,
    pub monthly_consumption: i32,
    pub monthly_import: i32,
    pub monthly_export: i32,
    pub monthly_demand: i32,
    /// A 32-bit float in the save output; versions before 6 stored it as a signed 32-bit integer in
    /// hundredths.
    pub shortfall_ratio: f32,
    pub consumer_count: i32,
    /// Consumers with power, consumers without power, and the monthly requirement.
    pub powered_consumer_count: i32,
    pub unpowered_consumer_count: i32,
    pub monthly_requirement: i32,
    /// A signed 64-bit value, recomputed by `RecomputeInfrastructureCosts`.
    pub infrastructure_cost: i64,
    /// A list of lists of 16-bit values, sized by the X and Z cell counts.
    pub consumption_map: Vec<Vec<i16>>,
    /// A 12 by 10 grid of 32-bit integers.
    pub monthly_production_by_type: [[i32; 10]; 12],
    /// Ten 32-bit integers, one per power source type; used by the annual consumption getters.
    pub annual_consumption_by_type: [i32; 10],
    /// A list of power plant nodes, kept in the original order and appended in order during the
    /// read.
    /// The cumulative factor from the ordinance simulator; 1.0 in the constructor.
    pub ordinance_factor: f32,
    /// 1.0 in the constructor, 1.1 from the tunables, or property 0xe911e2fc divided by 100.
    pub supply_margin_factor: f32,
    /// The number of power poles.
    pub power_pole_count: u32,
    /// The number of poles marked as distressed by `ApplyPoleFunding`.
    pub distressed_pole_count: u32,
    /// The fraction of poles in distress, from 0 to 1, set by `ApplyPoleFunding`.
    pub pole_distress: f32,
    /// Two 1-bit bitmaps, each `bit_words` words long; None means no bitmap.
    pub bits_328: Option<Vec<u32>>,
    pub bits_330: Option<Vec<u32>>,
    /// The number of words in each bitmap: the X cell count times the Z cell count, divided by 32.
    pub bit_words: u32,
    /// Bitmap for the current-grid neighbor connection check, and bitmap for powered lots.
    pub bits_340: Option<Vec<u32>>,
    pub bits_348: Option<Vec<u32>>,
    pub byte_350: u8,
    pub powered_lots_changed: u8,
    /// The number of power plants.
    pub power_plant_count: i32,
    /// Power plant counts per power source type, ten entries.
    pub plant_count_by_type: [i32; 10],
    /// Counts of overworked, aged and distressed power plants.
    pub overworked_power_plant_count: i32,
    pub aged_power_plant_count: i32,
    pub distressed_power_plant_count: i32,
    /// A random number generator, constructed with -1.
    pub random: Random,
    /// Byte flag that is cleared to zero after it has been read.
    pub byte_3a8: u8,
    /// Date on which the strike started.
    pub strike_start_date: i32,
    /// Three byte flags: `needs_restart`, `needs_aging` and `dirty_rect_valid`.
    pub needs_restart: u8,
    pub needs_aging: u8,
    pub dirty_rect_valid: u8,
    /// Integer rectangle of the `rect_3b4` field (a `GridRect`<i32>).
    pub rect_3b4: GridRect<i32>,
    /// Idle state, a 32-bit unsigned value that is not initialized or written by the save data.
    pub idle_state: u32,
    /// A string.
    pub string_3c8: EngineString,
    /// Tunable value, 0.6 by default (or the value of the property 0x29121e8b times 0.01).
    pub tunable_3f0: f32,
    /// Maximum funding the department can receive, 1.2 by default (or the value of 0xe911e2d1
    /// times 0.01).
    pub max_funding: Percentage,
    /// Strike efficiency percentage (`GetStrikeEfficiencyPercent`), 0.5 by default (or
    /// 0x09122027 times 0.01).
    pub strike_efficiency: Percentage,
    /// Tunable value, 10 by default (or the value of the property 0x2912202e).
    pub tunable_3fc: i32,
    /// Tunable value, 0.9 by default (or 0x49122036 times 0.01).
    pub tunable_400: f32,
    /// Response curves, one for each of the five entries (`curve_408`, `curve_428`, `curve_448`,
    /// `curve_468`, `curve_488`).
    pub curve_408: ResponseCurve,
    pub curve_428: ResponseCurve,
    pub curve_448: ResponseCurve,
    pub curve_468: ResponseCurve,
    pub curve_488: ResponseCurve,
}

impl PowerState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            grids_ready: false,
            active: 0,
            month_index: 0,
            grid_production: 0,
            grid_consumption: 0,
            grid_import: 0,
            grid_export: 0,
            grid_demand: 0,
            monthly_production: 0,
            monthly_consumption: 0,
            monthly_import: 0,
            monthly_export: 0,
            monthly_demand: 0,
            shortfall_ratio: 0.0,
            consumer_count: 0,
            powered_consumer_count: 0,
            unpowered_consumer_count: 0,
            monthly_requirement: 0,
            infrastructure_cost: 0,
            consumption_map: Vec::new(),
            monthly_production_by_type: [[0; 10]; 12],
            annual_consumption_by_type: [0; 10],
            ordinance_factor: 1.0,
            supply_margin_factor: 1.0,
            power_pole_count: 0,
            distressed_pole_count: 0,
            pole_distress: 0.0,
            bits_328: None,
            bits_330: None,
            bit_words: 0,
            bits_340: None,
            bits_348: None,
            byte_350: 0,
            powered_lots_changed: 0,
            power_plant_count: 0,
            plant_count_by_type: [0; 10],
            overworked_power_plant_count: 0,
            aged_power_plant_count: 0,
            distressed_power_plant_count: 0,
            random: Random::new(u32::MAX),
            byte_3a8: 0,
            strike_start_date: 0,
            needs_restart: 0,
            needs_aging: 0,
            dirty_rect_valid: 0,
            rect_3b4: GridRect::default(),
            idle_state: 0,
            string_3c8: EngineString::from_str(""),
            tunable_3f0: 0.0,
            max_funding: Percentage(0.0),
            strike_efficiency: Percentage(0.0),
            tunable_3fc: 0,
            tunable_400: 0.0,
            curve_408: ResponseCurve::new(),
            curve_428: ResponseCurve::new(),
            curve_448: ResponseCurve::new(),
            curve_468: ResponseCurve::new(),
            curve_488: ResponseCurve::new(),
        }
    }
}

/// PowerSimulator. Fields by the original's offset; `Cell`/`RefCell` and `&self`.
pub struct PowerSimulator {
    /// Self handle: `as_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: Weak<Self>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The city.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The budget simulator, taken from the city.
    pub budget_simulator: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    /// The department budget, looked up by ID 0x8910bc8a.
    pub department: RefCell<Option<Rc<dyn DepartmentBudgetInterface>>>,
    /// The occupant manager, taken from the city.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The zone manager, taken from the city.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// The neighbors simulator, taken from the city.
    pub neighbors_simulator: RefCell<Option<Rc<dyn NeighborsSimulatorInterface>>>,
    /// The demolition simulator.
    pub demolition: RefCell<Option<Rc<dyn DemolitionInterface>>>,
    /// The powered grid, a grid of unsigned bytes.
    pub powered_grid: RefCell<Option<Rc<dyn SimGridInterface<u8>>>>,
    /// A list of power pole occupants, where a slot is left empty when its read failed.
    pub power_poles: RefCell<Vec<Option<Rc<dyn PowerPoleOccupantInterface>>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    /// The plants, each with its occupant (a COM pointer, so it stays out of the plain-data state).
    pub power_plants: RefCell<Vec<PowerPlantNode>>,
    /// The neighbourhood radius in cells. Read by other crates (the test harness reads it), so it stays a plain
    /// public cell next to the state.
    pub neighborhood_radius: Cell<u32>,
    pub st: RefCell<PowerState>,
}

framework::concrete_slot!(PowerSimulator);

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

impl PowerSimulator {
    state_accessors! {
        initialized, set_initialized: bool;
        grids_ready, set_grids_ready: bool;
        active, set_active: u8;
        month_index, set_month_index: i32;
        grid_production, set_grid_production: i32;
        grid_consumption, set_grid_consumption: i32;
        grid_import, set_grid_import: i32;
        grid_export, set_grid_export: i32;
        grid_demand, set_grid_demand: u32;
        monthly_production, set_monthly_production: i32;
        monthly_consumption, set_monthly_consumption: i32;
        monthly_import, set_monthly_import: i32;
        monthly_export, set_monthly_export: i32;
        monthly_demand, set_monthly_demand: i32;
        shortfall_ratio, set_shortfall_ratio: f32;
        consumer_count, set_consumer_count: i32;
        powered_consumer_count, set_powered_consumer_count: i32;
        unpowered_consumer_count, set_unpowered_consumer_count: i32;
        monthly_requirement, set_monthly_requirement: i32;
        infrastructure_cost, set_infrastructure_cost: i64;
        ordinance_factor, set_ordinance_factor: f32;
        supply_margin_factor, set_supply_margin_factor: f32;
        power_pole_count, set_power_pole_count: u32;
        distressed_pole_count, set_distressed_pole_count: u32;
        pole_distress, set_pole_distress: f32;
        bit_words, set_bit_words: u32;
        byte_350, set_byte_350: u8;
        powered_lots_changed, set_powered_lots_changed: u8;
        power_plant_count, set_power_plant_count: i32;
        overworked_power_plant_count, set_overworked_power_plant_count: i32;
        aged_power_plant_count, set_aged_power_plant_count: i32;
        distressed_power_plant_count, set_distressed_power_plant_count: i32;
        byte_3a8, set_byte_3a8: u8;
        strike_start_date, set_strike_start_date: i32;
        needs_restart, set_needs_restart: u8;
        needs_aging, set_needs_aging: u8;
        dirty_rect_valid, set_dirty_rect_valid: u8;
        rect_3b4, set_rect_3b4: GridRect<i32>;
        idle_state, set_idle_state: u32;
        tunable_3f0, set_tunable_3f0: f32;
        max_funding, set_max_funding: Percentage;
        strike_efficiency, set_strike_efficiency: Percentage;
        tunable_3fc, set_tunable_3fc: i32;
        tunable_400, set_tunable_400: f32;
    }
}

impl PowerSimulator {
    /// Constructor: the init flags and refcount start at zero, and all service handles, counters, the powered grid, the consumption vector and the matrices are zeroed. The list and pole vector start empty, and two factors start at 1.0. Power plant and pole counters, bitmaps and a 40-byte block are zero. The random generator is seeded with -1. The rectangle, the string and the tunables are zero, and the five curves are empty.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                power_plants: RefCell::new(Vec::new()),
                neighborhood_radius: Cell::new(0),
                st: RefCell::new(PowerState::new()),
                ref_count: framework::refcount::RefCount::new(0),
                city: RefCell::new(None),
                budget_simulator: RefCell::new(None),
                department: RefCell::new(None),
                occupant_manager: RefCell::new(None),
                zone_manager: RefCell::new(None),
                neighbors_simulator: RefCell::new(None),
                demolition: RefCell::new(None),
                powered_grid: RefCell::new(None),
                power_poles: RefCell::new(Vec::new()),
            });
            PowerSimulator::publish_concrete(&rc);
            rc
        }
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn city_ref(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("spCity (+0x28) null (the original does not test)")
    }

    /// Creates the inline sim grid of the Init step: 88 bytes, with the instance id set through
    /// `SetInstanceID`
    /// and the tract values set to zero. Its tract size is 1 and its other fields are 1.
    fn new_grid(id: u32) -> Rc<dyn SimGridInterface<u8>> {
        let g = ::av_lib::sim_grid::SimGrid::<u8>::new();
        framework::refcount::add_ref(&*g); // Adds a reference to the sim grid; releasing the last reference shuts it down.
        g.init();
        let g: Rc<dyn SimGridInterface<u8>> = g;
        g.set_tract_size(1);
        g.set_instance_id(id);
        g.set_tract_values(0);
        g
    }

    /// Sets the default tunables: the first value is 2, the second 1.1, and the third 1.2. The curves default to {(0,0), (100,100), (120,110)}, {(0,1), (1,1)} for two of them, {(0,20), (100,100)}, and {(0,-0.02), (120,0.01)}. Further defaults are 0.5, 10, 0.9 and 0.6.
    /// Then, with the exemplar for the tuning key, reads the properties (the percentage ones multiplied by `0.01`, the 1.1 one divided by `100.0`) and the curves by key, in fixed order. Finally sets the cumulative factor for ID `0x0911e117` from the ordinance simulator.
    pub fn read_simulator_tunable_values(&self) {
        self.neighborhood_radius.set(2);
        self.set_supply_margin_factor(f32::from_bits(0x3f8ccccd));
        self.set_max_funding(Percentage(f32::from_bits(0x3f99999a)));
        self.st.borrow_mut().curve_408.set_response_curve_data(&[pt(0.0, 0.0), pt(100.0, 100.0), pt(120.0, 110.0)]);
        let one = [pt(0.0, 1.0), pt(1.0, 1.0)];
        self.st.borrow_mut().curve_448.set_response_curve_data(&one);
        self.st.borrow_mut().curve_468.set_response_curve_data(&one);
        self.st.borrow_mut().curve_428.set_response_curve_data(&[pt(0.0, 20.0), pt(100.0, 100.0)]);
        self.st
            .borrow_mut()
            .curve_488
            .set_response_curve_data(&[pt(0.0, f32::from_bits(0xbca3d70a)), pt(120.0, f32::from_bits(0x3c23d70a))]);
        self.set_strike_efficiency(Percentage(0.5));
        self.set_tunable_3fc(10);
        self.set_tunable_400(f32::from_bits(0x3f666666));
        self.set_tunable_3f0(f32::from_bits(0x3f19999a));
        if let Some(holder) = exemplar_holder(&TUNING_KEY) {
            let h = &*holder;
            let mut v = self.neighborhood_radius.get();
            prop_u32(h, PROP_F314, &mut v);
            self.neighborhood_radius.set(v);
            let mut f = self.supply_margin_factor();
            if prop_f32(h, PROP_F318, &mut f) {
                f /= 100.0;
            }
            self.set_supply_margin_factor(f);
            // The original's local is the draft point of the vector (120.0 after the last push_back).
            let mut tmp = 120.0f32;
            if prop_f32(h, PROP_F3F0, &mut tmp) {
                self.set_tunable_3f0(tmp * 0.01);
            }
            self.st.borrow_mut().curve_408.set_response_curve_data_from_key(&TUNING_KEY, PROP_CURVE_408);
            if prop_f32(h, PROP_MAX_FUNDING, &mut tmp) {
                self.set_max_funding(Percentage(tmp * 0.01));
            }
            if prop_f32(h, PROP_F3F8, &mut tmp) {
                self.set_strike_efficiency(Percentage(tmp * 0.01));
            }
            let mut i = self.tunable_3fc();
            prop_i32(h, PROP_F3FC, &mut i);
            self.set_tunable_3fc(i);
            if prop_f32(h, PROP_F400, &mut tmp) {
                self.set_tunable_400(tmp * 0.01);
            }
            self.st.borrow_mut().curve_428.set_response_curve_data_from_key(&TUNING_KEY, PROP_CURVE_428);
            self.st.borrow_mut().curve_448.set_response_curve_data_from_key(&TUNING_KEY, PROP_CURVE_448);
            self.st.borrow_mut().curve_468.set_response_curve_data_from_key(&TUNING_KEY, PROP_CURVE_468);
            self.st.borrow_mut().curve_488.set_response_curve_data_from_key(&TUNING_KEY, PROP_CURVE_488);
            // Release of the resource: the Rc is dropped.
        }
        let ord = ctx().ordinance_sim();
        self.set_ordinance_factor(ord.get_cumulative_factor(ORDINANCE_FACTOR_ID, 0));
    }

    /// Sets the bitmap word count to `CellCountX * CellCountZ / 32` (signed division), allocates four bitmaps of that many words in turn, and clears each over its `CellCountX` x `CellCountZ` cells.
    pub fn init_mark_and_wire_bits(&self) {
        let city = self.city_ref();
        let x = city.cell_count_x();
        let z = city.cell_count_z();
        let words = (x.wrapping_mul(z) / 32).cast_unsigned();
        self.set_bit_words(words);
        if words > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return;
        }
        let fresh = || {
            let mut v = vec![0u32; self.bit_words() as usize];
            ::av_lib::su_bitmaps::bit1_clear_rect(&mut v, x, z);
            Some(v)
        };
        let (b328, b330, b348, b340) = (fresh(), fresh(), fresh(), fresh());
        let mut st = self.st.borrow_mut();
        st.bits_328 = b328;
        st.bits_330 = b330;
        st.bits_348 = b348;
        st.bits_340 = b340;
    }

    /// Frees and nulls the four bitmaps, in a fixed order.
    pub fn shutdown_mark_and_wire_bits(&self) {
        let mut st = self.st.borrow_mut();
        st.bits_330 = None;
        st.bits_328 = None;
        st.bits_348 = None;
        st.bits_340 = None;
    }

    /// Subtracts the curve value at `funding * 100` from the pole-funding factor, keeping it within [0, 1] (NaN passes unchanged). The target count is `powerPoleCount as f32 * factor`, truncated. If it differs from the current count, shuffles a copy of the pole list (libc++ `random_shuffle`). Then, until the count reaches the target, each pole's cell is fetched and its distressed state checked: a distressed pole above target is set not distressed and the count is decremented; a non-distressed pole below target is set distressed and the count is incremented (unsigned comparisons).
    pub fn apply_pole_funding(&self, funding: &Percentage) {
        let out = curve_output(&self.st.borrow().curve_488, funding.0 * 100.0);
        let mut v = self.pole_distress() - out;
        self.set_pole_distress(v);
        if v > 1.0 {
            v = 1.0;
            self.set_pole_distress(v);
        } else if 0.0 > v {
            v = 0.0;
            self.set_pole_distress(v);
        }
        let target = cvtt32(self.power_pole_count().to_f32_lossy() * v).cast_unsigned();
        if self.distressed_pole_count() == target {
            return;
        }
        let mut poles = self.power_poles.borrow().clone();
        framework::libcxx::random_shuffle(&mut poles);
        for p in &poles {
            if self.distressed_pole_count() == target {
                break;
            }
            let pole = p.as_ref().expect("null pole in the vector +0x2f0 (the original does not test it)");
            let (mut x, mut z) = (0i32, 0i32);
            pole.get_cell(&mut x, &mut z);
            let distressed = pole.get_distressed();
            let n = self.distressed_pole_count();
            if !distressed {
                if n < target {
                    pole.set_distressed(true);
                    self.set_distressed_pole_count(self.distressed_pole_count().wrapping_add(1));
                }
            } else if n > target {
                pole.set_distressed(false);
                self.set_distressed_pole_count(self.distressed_pole_count().wrapping_sub(1));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// R-O0-08b: monthly simulation, wires, the power grid and powered lots.
// ---------------------------------------------------------------------------

/// Type ID reported by power-line occupants.
pub const POWER_LINE_OCCUPANT_TYPE: u32 = 0x0990_b2ea;
/// Type ID reported by power-pole occupants.
pub const POWER_POLE_OCCUPANT_TYPE: u32 = 0x2890_d4de;
/// Type ID reported by network occupants.
pub const NETWORK_OCCUPANT_TYPE: u32 = 0xc772_bf98;
/// Type ID reported by building occupants.
pub const BUILDING_OCCUPANT_TYPE: u32 = 0x2781_28a0;
/// IID the simulator requests from networks (the network-occupant interface). The av_iface `IID_ISC4_NETWORK_OCCUPANT` is another value that the same query accepts.
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821_ef94;
/// Network flag that excludes the network.
pub const NETWORK_FLAG_EXCLUDED: u32 = 0x8000_0000;
/// Network flag that makes the network conduct power.
pub const NETWORK_FLAG_CONDUCTS: u32 = 0x4_0000;
/// Properties: consumption (0x27812854), production (0x27812852), plant type (0x27812853), current recorded
/// production (0x08d9763d), pole cost (0x09132de8, long long) and the cost of the budget item recorded in the
/// building (0x2a58d350).
pub const PROP_POWER_CONSUMED: u32 = 0x2781_2854;
pub const PROP_POWER_PRODUCED: u32 = 0x2781_2852;
pub const PROP_POWER_PLANT_TYPE: u32 = 0x2781_2853;
pub const PROP_CURRENT_POWER_PRODUCED: u32 = 0x08d9_763d;
pub const PROP_POLE_COST: u32 = 0x0913_2de8;
pub const PROP_BUDGET_ITEM_COST: u32 = 0x2a58_d350;
/// O propósito do `GetBudgetItemForPurpose` e do Add/RemoveLocallyFundedObject (`$0xca58e540`).
pub const BUDGET_PURPOSE_POWER: u32 = 0xca58_e540;
/// `FindDeals` of `UpdatePowerGrid`: 0x4773ffe0 (the power that comes in: adds to the supply and closes the
/// month in `power_in_total`) and 0x4773ffe1 (the one that goes out: `power_out_total`).
pub const DEAL_TYPE_POWER_IN: u32 = 0x4773_ffe0;
pub const DEAL_TYPE_POWER_OUT: u32 = 0x4773_ffe1;
/// Connections of the power type, returned by `GetConnectionsOfTypeToCity` for
/// `IsNeighborConnectedToCurrentGrid`.
pub const CONNECTION_TYPE_POWER: u32 = 4;
/// Flag set (value `0x20`, true) on an exchange that receives nothing.
pub const DEAL_FLAG_UNSERVED: i32 = 0x20;
/// The message of each 8x8 block that `UpdatePoweredLots` changes (`movl $0x8a07ae00`).
pub const MSG_POWERED_LOTS_CHANGED: u32 = <msg::PoweredLotsChanged as MessageId>::ID;
/// `Bit1_SelectionGrow` of `UpdatePowerGrid`: 600 iterations (`movl $0x258`).
pub const GRID_GROW_ITERATIONS: i32 = 600;

pub use framework::x86::cvttss2si64 as cvtt64;

use av_iface::get_property_value as prop_i64;

/// `GridRect<i32>` (x1, y1, x2, y2) converted to a `Rect` (left, top, right, bottom), the layout the
/// original's Bit1 routines expect.
fn rz(r: &GridRect<i32>) -> Rect {
    Rect { left: r.x1, top: r.y1, right: r.x2, bottom: r.y2 }
}

/// Union of two rectangles: per field, the signed minimum of the minimums and the signed maximum of the maximums.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    let u = rz(a).union_rect(&rz(b));
    GridRect { x1: u.left, y1: u.top, x2: u.right, y2: u.bottom }
}

fn same_object<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The message of the panic raised when a marking bitmap is used before it was allocated.
const BITMAP_NULL: &str = "bitmap null (the original does not test)";

impl PowerSimulator {
    /// The marking bitmaps, each borrowed on its own. A caller that needs two of them at once takes them from one
    /// state guard instead, so the borrows never overlap.
    fn bits_328(&self) -> std::cell::RefMut<'_, Vec<u32>> {
        Self::bitmap(self, |st| &mut st.bits_328)
    }
    fn bits_330(&self) -> std::cell::RefMut<'_, Vec<u32>> {
        Self::bitmap(self, |st| &mut st.bits_330)
    }
    fn bits_340(&self) -> std::cell::RefMut<'_, Vec<u32>> {
        Self::bitmap(self, |st| &mut st.bits_340)
    }
    fn bits_348(&self) -> std::cell::RefMut<'_, Vec<u32>> {
        Self::bitmap(self, |st| &mut st.bits_348)
    }
    fn bitmap(&self, pick: fn(&mut PowerState) -> &mut Option<Vec<u32>>) -> std::cell::RefMut<'_, Vec<u32>> {
        std::cell::RefMut::map(self.st.borrow_mut(), |st| pick(st).as_mut().expect(BITMAP_NULL))
    }

    fn neighbors(&self) -> Rc<dyn NeighborsSimulatorInterface> {
        self.neighbors_simulator
            .borrow()
            .clone()
            .expect("neighbors simulator (+0x58) null (the original does not test)")
    }

    /// Marks the wire cells of the rectangle in the wire bitmap (`bits_330`), used by all the
    /// functions here.
    fn set_wire_rect(&self, r: &GridRect<i32>) {
        let pitch = self.city_ref().cell_count_x();
        bit1_rect_set(&mut self.bits_330(), pitch, &rz(r));
    }

    /// Dirty-rectangle update, used when a cell changes or an occupant is removed. If no dirty rectangle is recorded yet, sets the two dirty flags and copies `r`. Otherwise unions `r` into it with [`union_rect`].
    fn add_dirty_rect(&self, r: &GridRect<i32>) {
        if self.dirty_rect_valid() == 0 {
            self.set_dirty_rect_valid(1);
            self.set_needs_restart(1);
            self.set_rect_3b4(*r);
        } else {
            self.set_rect_3b4(union_rect(&self.rect_3b4(), r));
        }
    }

    /// Adds `v` to the cell (m, j) of the 12x10 matrix. A plant type of 10 or more runs into the next row; past
    /// the matrix the value is dropped.
    fn fd0_add(&self, m: i32, j: i32, v: i32) {
        let i = i64::from(m) * 10 + i64::from(j);
        if !(0..120).contains(&i) {
            return;
        }
        let mut a_st = self.st.borrow_mut();
        let a = &mut a_st.monthly_production_by_type;
        let c = &mut a[(i / 10).wrap::<usize>()][(i % 10).wrap::<usize>()];
        *c = c.wrapping_add(v);
    }

    /// Monthly update: sets the cumulative factor from the ordinance simulator for ID `0x0911e117`. Advances the month (after 10 it wraps to 0). Moves the month's line out of the line total and zeroes it. Stores the ratio `(a - b) / a` in the ratio field when `a < b` and `a > 0` (integer division, then float), otherwise 0. Adds the zeroed line back. Sets two flags to 1. Applies pole funding using the funding percentage.
    pub fn do_monthly_simulation(&self) {
        let ord = ctx().ordinance_sim();
        self.set_ordinance_factor(ord.get_cumulative_factor(ORDINANCE_FACTOR_ID, 0));
        let m = self.month_index();
        let m = if m > 10 { 0 } else { m.wrapping_add(1) };
        self.set_month_index(m);
        {
            let st = &mut *self.st.borrow_mut();
            let f2b0 = &mut st.annual_consumption_by_type;
            let row = &mut st.monthly_production_by_type[m.wrap::<usize>()];
            for j in 0..10 {
                f2b0[j] = f2b0[j].wrapping_sub(row[j]);
                row[j] = 0;
            }
        }
        let (c, r) = (self.grid_production(), self.grid_consumption());
        // `subl; jge`: the signed comparison `c < r`.
        if c < r && c > 0 {
            self.set_shortfall_ratio(c.wrapping_sub(r).wrapping_div(c).to_f32_lossy());
        } else {
            self.set_shortfall_ratio(0.0);
        }
        {
            let m = self.month_index().wrap::<usize>();
            let st = &mut *self.st.borrow_mut();
            for j in 0..10 {
                st.annual_consumption_by_type[j] =
                    st.annual_consumption_by_type[j].wrapping_add(st.monthly_production_by_type[m][j]);
            }
        }
        self.set_needs_restart(1);
        self.set_needs_aging(1);
        let funding = PowerSimulatorInterface::get_funding_percent(self);
        self.apply_pole_funding(&funding);
    }

    /// Expands the rectangle by the neighbourhood distance `n` (the tunable at this point). The low coordinates become 0 if they are `<= n` (unsigned), otherwise they are reduced by `n`. The high coordinates gain `+ n` while `n + x2 < CellCountX` (unsigned), otherwise they become `CellCountX - 1` (`CellCountZ` for y2; the cell count is re-read in that case).
    pub fn expand_rect_to_include_neighborhood(&self, r: &mut GridRect<i32>) {
        let city = self.city_ref();
        let n = self.neighborhood_radius.get();
        r.x1 = if (r.x1.cast_unsigned()) <= n { 0 } else { (r.x1.cast_unsigned()).wrapping_sub(n).cast_signed() };
        r.y1 = if (r.y1.cast_unsigned()) <= n { 0 } else { (r.y1.cast_unsigned()).wrapping_sub(n).cast_signed() };
        r.x2 = if n.wrapping_add(r.x2.cast_unsigned()) < city.cell_count_x().cast_unsigned() {
            r.x2.wrapping_add(self.neighborhood_radius.get().cast_signed())
        } else {
            city.cell_count_x().wrapping_sub(1)
        };
        r.y2 = if self.neighborhood_radius.get().wrapping_add(r.y2.cast_unsigned())
            < city.cell_count_z().cast_unsigned()
        {
            r.y2.wrapping_add(self.neighborhood_radius.get().cast_signed())
        } else {
            city.cell_count_z().wrapping_sub(1)
        };
    }

    /// Expands the rectangle (x, z, x, z) to include the neighbourhood of the point (x, z).
    pub fn get_neighborhood_of_point(&self, x: i32, z: i32, r: &mut GridRect<i32>) {
        let city = self.city_ref();
        let n = self.neighborhood_radius.get();
        r.x1 = if (x.cast_unsigned()) <= n { 0 } else { (x.cast_unsigned()).wrapping_sub(n).cast_signed() };
        let n = self.neighborhood_radius.get();
        r.y1 = if (z.cast_unsigned()) <= n { 0 } else { (z.cast_unsigned()).wrapping_sub(n).cast_signed() };
        r.x2 = if self.neighborhood_radius.get().wrapping_add(x.cast_unsigned()) < city.cell_count_x().cast_unsigned() {
            x.wrapping_add(self.neighborhood_radius.get().cast_signed())
        } else {
            city.cell_count_x().wrapping_sub(1)
        };
        r.y2 = if self.neighborhood_radius.get().wrapping_add(z.cast_unsigned()) < city.cell_count_z().cast_unsigned() {
            z.wrapping_add(self.neighborhood_radius.get().cast_signed())
        } else {
            city.cell_count_z().wrapping_sub(1)
        };
    }

    /// Expands the rectangle (x1, y1, x2, y2). If the zone at (x1, y1) has a non-zero low byte, it marks the wires in that area. The rectangle is added to the dirty area. Always returns true.
    pub fn cell_changed(&self, x1: u32, y1: u32, x2: u32, y2: u32) -> bool {
        let mut r = GridRect { x1: x1.cast_signed(), y1: y1.cast_signed(), x2: x2.cast_signed(), y2: y2.cast_signed() };
        self.expand_rect_to_include_neighborhood(&mut r);
        let zm = self.zone_manager.borrow().clone().expect("zone manager (+0x50) null (the original does not test)");
        if zm.get_zone_type(x1.cast_signed(), y1.cast_signed()).trunc::<u8>() != 0 {
            self.set_wire_rect(&r);
        }
        self.add_dirty_rect(&r);
        true
    }

    /// Returns 0 for no occupant. Otherwise, if the occupant has the power-produced property, returns its value multiplied by the current plant efficiency percentage and truncated to the low 32 bits. Without the property the value is 0.
    pub fn get_current_power_produced(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> u32 {
        let Some(o) = occ else { return 0 };
        let holder = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let mut v = 0u32;
        if !prop_u32(&*holder, PROP_POWER_PRODUCED, &mut v) {
            return v;
        }
        let eff = PowerSimulatorInterface::get_current_plant_efficiency_percent(self, Some(o));
        cvtt64(v.to_f32_lossy() * eff).trunc::<u32>()
    }

    /// Splits the running production total across the plants in state 1 in proportion to `a / b` (with `b` = 0 treated as 1.0), but only when the running total is positive; otherwise the ratio is 0.
    /// Each plant records its scaled production as its visited value, the value is added to the month's line by plant type, and the plant moves to state 2.
    pub fn mark_power_plants_as_visited(&self, a: u32, b: u32) {
        let ratio = if self.grid_production() > 0 {
            let num = a.to_f32_lossy();
            let den = if b == 0 { 1.0f32 } else { b.to_f32_lossy() };
            num / den
        } else {
            0.0
        };
        let n = self.power_plants.borrow().len();
        for i in 0..n {
            let (state, occ) = {
                let p = self.power_plants.borrow();
                (p[i].state, p[i].occupant.clone())
            };
            if state != 1 {
                continue;
            }
            let o = occ.expect("null plant in the list (the original does not test it)");
            let mut ty = 0i32;
            let holder = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let produced = self.get_current_power_produced(Some(&o));
            prop_i32(&*holder, PROP_POWER_PLANT_TYPE, &mut ty);
            let v = cvtt32(produced.cast_signed().to_f32_lossy() * ratio);
            ::av_lib::property::PropertyHelp::set_property_value_sint32(&*holder, PROP_CURRENT_POWER_PRODUCED, v);
            self.fd0_add(self.month_index(), ty, v);
            self.power_plants.borrow_mut()[i].state = 2;
        }
    }

    /// Clears the wire bits over the given rectangle.
    pub fn reset_wire_bits(&self, r: &GridRect<i32>) {
        let pitch = self.city_ref().cell_count_x();
        bit1_rect_clear(&mut self.bits_330(), pitch, &rz(r));
    }

    /// Returns whether the occupant is a building, pole, line or network, checking the kinds in that order. Does not use the simulator's state.
    pub fn sets_wire_bits(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let o = occ.expect("occupant null (the original does not test)");
        if o.get_type() == BUILDING_OCCUPANT_TYPE {
            return true;
        }
        if o.get_type() == POWER_POLE_OCCUPANT_TYPE {
            return true;
        }
        if o.get_type() == POWER_LINE_OCCUPANT_TYPE {
            return true;
        }
        o.get_type() == NETWORK_OCCUPANT_TYPE
    }

    /// Marks the wires around the rectangle, enlarged by twice the wire reach. Poles, wire-carrying networks (cell only), lines and buildings in that area mark their cells, skipping `skip`.
    /// Over the rectangle, zone cells with a non-zero zone type mark their neighbourhood. Each cell of the powered grid is set to 1 + powered if it is a wire, otherwise 0.
    /// Returns nothing.
    pub fn update_wire_bits(&self, r: &GridRect<i32>, skip: Option<&Rc<dyn OccupantInterface>>) {
        let n2 = self.neighborhood_radius.get().wrapping_add(self.neighborhood_radius.get()).cast_signed();
        let lo = [r.x1.wrapping_sub(n2), r.y1.wrapping_sub(n2)];
        let hi = [r.x2.wrapping_add(n2), r.y2.wrapping_add(n2)];
        let om = ctx().occupant_manager();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), None, u32::MAX) {
            for o in &list {
                if skip.is_some_and(|s| same_object(s, o)) || !self.sets_wire_bits(Some(o)) {
                    continue;
                }
                match o.get_type() {
                    NETWORK_OCCUPANT_TYPE => {
                        if let Some(net) = o.as_network_occupant()
                            && net.get_network_flag() & NETWORK_FLAG_CONDUCTS != 0
                        {
                            let (mut x, mut z) = (0u32, 0u32);
                            net.get_occupied_cell(&mut x, &mut z);
                            let (x, z) = (x.cast_signed(), z.cast_signed());
                            self.set_wire_rect(&GridRect { x1: x, y1: z, x2: x, y2: z });
                        }
                    }
                    POWER_LINE_OCCUPANT_TYPE => {
                        if let Some(line) = o.as_power_line_occupant() {
                            let (mut x, mut z) = (0u32, 0u32);
                            line.get_cell(&mut x, &mut z);
                            let (x, z) = (x.cast_signed(), z.cast_signed());
                            let mut rr = GridRect { x1: x, y1: z, x2: x, y2: z };
                            self.expand_rect_to_include_neighborhood(&mut rr);
                            self.set_wire_rect(&rr);
                        }
                    }
                    POWER_POLE_OCCUPANT_TYPE => {
                        if let Some(pole) = o.as_power_pole_occupant() {
                            let (mut x, mut z) = (0i32, 0i32);
                            pole.get_cell(&mut x, &mut z);
                            let mut rr = GridRect { x1: x, y1: z, x2: x, y2: z };
                            self.expand_rect_to_include_neighborhood(&mut rr);
                            self.set_wire_rect(&rr);
                        }
                    }
                    _ => {
                        let mut rr = GridRect::default();
                        o.get_bounding_city_cells(&mut rr);
                        self.expand_rect_to_include_neighborhood(&mut rr);
                        self.set_wire_rect(&rr);
                    }
                }
                // Release of the interface: the Rc is dropped.
            }
        }
        let pitch = self.city_ref().cell_count_x();
        let (x1, x2) = (r.x1.cast_unsigned(), r.x2.cast_unsigned());
        if x1 <= x2 {
            let zm =
                self.zone_manager.borrow().clone().expect("zone manager (+0x50) null (the original does not test)");
            let mut x = x1;
            loop {
                let mut z = r.y1.cast_unsigned();
                while z <= r.y2.cast_unsigned() {
                    if zm.get_zone_type(x.cast_signed(), z.cast_signed()).trunc::<u8>() != 0 {
                        let mut nb = GridRect::default();
                        self.get_neighborhood_of_point(x.cast_signed(), z.cast_signed(), &mut nb);
                        self.set_wire_rect(&nb);
                    }
                    z = z.wrapping_add(1);
                }
                x = x.wrapping_add(1);
                if x > r.x2.cast_unsigned() {
                    break;
                }
            }
        }
        if x1 <= x2 {
            let grid =
                self.powered_grid.borrow().clone().expect("poweredGrid (+0xb0) null (the original does not test)");
            let mut x = x1;
            loop {
                let mut z = r.y1.cast_unsigned();
                while z <= r.y2.cast_unsigned() {
                    let wire = ::av_lib::su_bitmaps::bit1_pixel_test(
                        &self.bits_330(),
                        pitch,
                        x.cast_signed(),
                        z.cast_signed(),
                    );
                    let lit = ::av_lib::su_bitmaps::bit1_pixel_test(
                        &self.bits_348(),
                        pitch,
                        x.cast_signed(),
                        z.cast_signed(),
                    );
                    let v = if wire { u8::from(lit).wrapping_add(1) } else { 0 };
                    grid.set_tract_value(x.cast_signed(), z.cast_signed(), v);
                    z = z.wrapping_add(1);
                }
                x = x.wrapping_add(1);
                if x > r.x2.cast_unsigned() {
                    break;
                }
            }
        }
        // The list's clear (Release of each occupant): the drop of the Vec.
        drop(list);
    }

    /// Does nothing for a null connection. Otherwise reads the city's cell counts and the connection's cell, and clamps the coordinates to the valid range 0 to n - 1.
    pub fn get_connection_cell(&self, conn: Option<&Rc<dyn NeighborConnectionInterface>>, x: &mut i32, z: &mut i32) {
        let Some(c) = conn else { return };
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        c.get_connection_cell(x, z);
        if *x < 0 {
            *x = 0;
        }
        if *z < 0 {
            *z = 0;
        }
        if *x >= cx {
            *x = cx.wrapping_sub(1);
        }
        if *z >= cz {
            *z = cz.wrapping_sub(1);
        }
    }

    /// Checks the city's type-4 neighbour connections. The first one whose cell is marked in the connected-cells bitmap is used: if `visit` it marks the connection visited, if `mark` it sets the cell's bit in the marked-cells bitmap, and it returns true.
    /// Cell coordinates start at 0 and carry over between connections.
    pub fn is_neighbor_connected_to_current_grid(
        &self,
        city: Option<&Rc<dyn RegionalCityInterface>>,
        visit: bool,
        mark: bool,
    ) -> bool {
        let mut conns: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        self.neighbors().get_connections_of_type_to_city(
            NeighborsSimulator_ConnectionType(CONNECTION_TYPE_POWER),
            city,
            &mut conns,
        );
        let (mut x, mut z) = (0i32, 0i32);
        for c in &conns {
            self.get_connection_cell(Some(c), &mut x, &mut z);
            let pitch = self.city_ref().cell_count_x();
            let word =
                (pitch / 32).wrapping_mul(z).wrapping_add(((x.cast_unsigned()) >> 5).cast_signed()).cast_unsigned();
            let set = (self.bits_328()[word as usize] >> (x.cast_unsigned() & 31)) & 1 != 0;
            if !set {
                continue;
            }
            if visit {
                c.set_visited_this_cycle(true);
            }
            if mark {
                let pitch = self.city_ref().cell_count_x();
                ::av_lib::su_bitmaps::bit1_pixel_set(&mut self.bits_340(), pitch, x, z);
            }
            return true;
        }
        false
    }

    /// Recomputes the power grid component from (x, z). Its bitmap is cleared, the cell is marked and the mark spreads along the wires, covering the next line if the range is inverted and clamping the last line to the grid's Z size.
    /// Plants still waiting in state 0 whose footprint touches the component add their production and move to state 1.
    /// If there is surplus and connected connections, they supply the shortfall. Supply is the sum plus 10% of the sum, and the available amount is supply divided by the reserve factor. Surplus deals of the first kind are used up to the available amount. Deals of the second kind receive up to the available amount, or get flag 0x20 set when none is available.
    /// The 8x8 blocks of the component's lines are visited in shuffled order. Blocks that touch the component add their positive consumption of marked cells. If that fits in the available amount, the block is `ORed` into the supplied bitmap and its consumers are added; otherwise the shortfall stays marked.
    /// Whatever is still unmet, times the reserve factor, leaves the supply and is added to the running supply total. Surplus deals of the first kind are retried to cover up to the remainder, and the plants are marked visited with the remainder and max(production, remainder).
    pub fn update_power_grid(&self, x: u32, z: u32) {
        let city = self.city_ref();
        {
            let mut b = self.bits_328();
            ::av_lib::su_bitmaps::bit1_clear_rect(&mut b, city.cell_count_x(), city.cell_count_z());
            let word = (city.cell_count_x() / 32)
                .wrapping_mul(z.cast_signed())
                .wrapping_add((x >> 5).cast_signed())
                .cast_unsigned();
            b[word as usize] |= 1u32.wrapping_shl(x);
        }
        let mut min_row = z.cast_signed();
        let next = (z.cast_signed()).wrapping_add(1);
        let mut max_row = next;
        {
            let pitch = city.cell_count_x();
            // Both bitmaps come from one state guard, so the two borrows never overlap.
            let st = &mut *self.st.borrow_mut();
            let sel = st.bits_328.as_mut().expect(BITMAP_NULL);
            let mask = st.bits_330.as_ref().expect(BITMAP_NULL);
            let rows = city.cell_count_z();
            bit1_selection_grow(sel, mask, pitch, rows, GRID_GROW_ITERATIONS, &mut min_row, &mut max_row);
        }
        let mut last = max_row;
        if min_row > last {
            min_row = z.cast_signed();
            max_row = next;
            last = next;
        }
        if last >= city.cell_count_z() {
            max_row = city.cell_count_z().wrapping_sub(1);
        }

        // The power plants touched by the component.
        let mut produced: i32 = 0;
        let n = self.power_plants.borrow().len();
        for i in 0..n {
            let (state, occ) = {
                let p = self.power_plants.borrow();
                (p[i].state, p[i].occupant.clone())
            };
            if state != 0 {
                continue;
            }
            let o = occ.expect("null plant in the list (the original does not test it)");
            // The corners are not initialized in the original.
            let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
            o.get_bounding_box(&mut mn, &mut mx);
            let (mut x0, mut z0, mut x1, mut z1) = (0, 0, 0, 0);
            PowerSimulatorInterface::position_to_cell(self, mn[0], mn[2], &mut x0, &mut z0);
            PowerSimulatorInterface::position_to_cell(self, mx[0], mx[2], &mut x1, &mut z1);
            let r = Rect { left: x0, top: z0, right: x1, bottom: z1 };
            let pitch = city.cell_count_x();
            if bit1_rect_test_any(&self.bits_328(), pitch, &r) {
                produced = produced.wrapping_add(self.get_current_power_produced(Some(&o)).cast_signed());
                self.power_plants.borrow_mut()[i].state = 1;
            }
        }
        self.set_grid_production(self.grid_production().wrapping_add(produced));

        // O que os vizinhos mandam.
        let mut deals_in: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        self.neighbors().find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_IN), &mut deals_in);
        let mut supply: i32 = 0;
        for d in &deals_in {
            let other = d.get_city_on_other_side_of_connection();
            let used = d.get_amount_used();
            let amount = d.get_amount();
            if used < amount && self.is_neighbor_connected_to_current_grid(other.as_ref(), true, false) {
                let a = d.get_amount();
                let u = d.get_amount_used();
                supply = a.wrapping_add(supply).wrapping_sub(u);
            }
        }
        let factor = self.ordinance_factor();
        let mut deals_out: Vec<Rc<dyn NeighborDealInterface>> = Vec::new();
        self.neighbors().find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_OUT), &mut deals_out);
        supply = supply
            .wrapping_add(cvtt64(produced.cast_unsigned().to_f32_lossy() * f32::from_bits(0x3f8c_cccd)).trunc::<i32>());
        let mut avail = cvtt64(supply.cast_unsigned().to_f32_lossy() / factor).trunc::<i32>();

        // What goes out to the neighbours.
        for d in &deals_out {
            let other = d.get_city_on_other_side_of_connection();
            let used = d.get_amount_used();
            let amount = d.get_amount();
            if used >= amount || !self.is_neighbor_connected_to_current_grid(other.as_ref(), false, avail != 0) {
                continue;
            }
            let mut give = d.get_amount().wrapping_sub(d.get_amount_used());
            if give > avail {
                give = avail;
            }
            if give > 0 {
                self.set_grid_export(self.grid_export().wrapping_add(give));
                d.set_amount_used(d.get_amount_used().wrapping_add(give));
                avail = avail.wrapping_sub(give);
            } else {
                d.set_flags(DEAL_FLAG_UNSERVED, true);
            }
        }

        // Os consumidores, por blocos 8x8 em ordem embaralhada.
        let cx = city.cell_count_x().cast_unsigned();
        let blocks = cx >> 3;
        let top = (min_row.cast_unsigned()) >> 3;
        let mut bottom = (max_row.cast_unsigned()) >> 3;
        let mut right = blocks.wrapping_sub(1);
        if blocks == 0 {
            right = 0;
        }
        if bottom < top {
            bottom = top;
        }
        let mut it = ::av_lib::load_save_help::RandomIterator {
            valid: 1,
            flags: 0,
            state: 1,
            rect: Rect { left: 0, top: top.cast_signed(), right: right.cast_signed(), bottom: bottom.cast_signed() },
            modulus: 0,
            cells: Vec::new(),
            counter_30: 0,
            current: 0,
            step: 1,
        };
        it.reset(true);
        let mut short = false;
        if it.valid != 2 {
            loop {
                let (bx, bz): (u32, u32);
                if it.flags == 0 {
                    let count = it.cells.len().trunc::<i32>();
                    let idx = it.counter_30;
                    if idx >= count {
                        it.valid = 2;
                        break;
                    }
                    it.counter_30 = idx.wrapping_add(1);
                    let v = u32::from(it.cells[idx.wrap::<usize>()]);
                    bz = v & 0xff;
                    bx = v >> 8;
                    if it.counter_30 == count {
                        it.valid = 2;
                    }
                } else {
                    let count = it.modulus;
                    let idx = it.counter_30;
                    it.counter_30 = idx.wrapping_add(1);
                    if idx >= count {
                        it.valid = 2;
                        break;
                    }
                    let left = it.rect.left;
                    let p = it.current.wrapping_add(it.step).wrapping_rem(count);
                    it.current = p;
                    let w = 1i32.wrapping_sub(left).wrapping_add(it.rect.right);
                    bx = p.wrapping_rem(w).wrapping_add(left).cast_unsigned();
                    bz = p.wrapping_div(w).wrapping_add(it.rect.top).cast_unsigned();
                    if it.counter_30 == count {
                        it.valid = 2;
                    }
                }
                let r = Rect {
                    left: bx.wrapping_mul(8).cast_signed(),
                    top: bz.wrapping_mul(8).cast_signed(),
                    right: bx.wrapping_mul(8).wrapping_add(7).cast_signed(),
                    bottom: bz.wrapping_mul(8).wrapping_add(7).cast_signed(),
                };
                let pitch = city.cell_count_x();
                if bit1_rect_test_any(&self.bits_328(), pitch, &r) {
                    let mut need: i32 = 0;
                    let mut count: i32 = 0;
                    if r.left <= r.right {
                        let mut cx = i64::from(r.left);
                        loop {
                            if r.top <= r.bottom {
                                let mut cz = r.top;
                                let bit = 1u32.wrapping_shl(cx.trunc::<u32>());
                                let w = (cx.trunc::<u32>()) >> 5;
                                loop {
                                    let pitch = city.cell_count_x();
                                    let word =
                                        (pitch / 32).wrapping_mul(cz).wrapping_add(w.cast_signed()).cast_unsigned();
                                    if self.bits_328()[word as usize] & bit != 0 {
                                        let v = i32::from(
                                            self.st.borrow().consumption_map[cx.wrap::<usize>()][cz.wrap::<usize>()],
                                        );
                                        if v > 0 {
                                            need = need.wrapping_add(v);
                                            count = count.wrapping_add(1);
                                        }
                                    }
                                    let more = i64::from(cz) < i64::from(r.bottom);
                                    cz = cz.wrapping_add(1);
                                    if !more {
                                        break;
                                    }
                                }
                            }
                            let more = cx < i64::from(r.right);
                            cx += 1;
                            if !more {
                                break;
                            }
                        }
                    }
                    self.set_grid_demand(self.grid_demand().wrapping_add(need.cast_unsigned()));
                    if avail == 0 || (avail.cast_unsigned()) < (need.cast_unsigned()) {
                        short = true;
                    } else {
                        let rest = (avail.cast_unsigned()).wrapping_sub(need.cast_unsigned()).cast_signed();
                        let pitch = city.cell_count_x();
                        {
                            let st = &mut *self.st.borrow_mut();
                            let dst = st.bits_340.as_mut().expect(BITMAP_NULL);
                            let src = st.bits_328.as_ref().expect(BITMAP_NULL);
                            bit1_rect_or(dst, src, pitch, &r);
                        }
                        self.set_powered_consumer_count(self.powered_consumer_count().wrapping_add(count));
                        avail = rest;
                    }
                }
                if it.valid == 2 {
                    break;
                }
            }
        }

        let left = if short { 0.0f32 } else { avail.cast_unsigned().to_f32_lossy() };
        let mut rest = supply.wrapping_sub(cvtt64(left * self.ordinance_factor()).trunc::<i32>());
        self.set_grid_consumption(self.grid_consumption().wrapping_add(rest));
        self.neighbors().find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_IN), &mut deals_in);
        for d in &deals_in {
            let other = d.get_city_on_other_side_of_connection();
            let used = d.get_amount_used();
            let amount = d.get_amount();
            if used >= amount || !self.is_neighbor_connected_to_current_grid(other.as_ref(), false, false) {
                continue;
            }
            let mut take = d.get_amount().wrapping_sub(d.get_amount_used());
            if take > rest {
                take = rest;
            }
            self.set_grid_import(self.grid_import().wrapping_add(take));
            d.set_amount_used(d.get_amount_used().wrapping_add(take));
            rest = rest.wrapping_sub(take);
        }
        let b = if produced < rest { rest } else { produced };
        self.mark_power_plants_as_visited(rest.cast_unsigned(), b.cast_unsigned());
    }

    /// Keeps only the cells whose powered state changed, by XOR of the two bitmaps. For each 8x8 block containing a change, each changed cell in the powered grid is set to 1 + powered if it is a wire, otherwise 0. A block update message with the block's bounds is posted through the message service, and the changed flag is set.
    pub fn update_powered_lots(&self) {
        let ms2 = sl_ms2();
        let city = self.city_ref();
        let pitch = city.cell_count_x();
        {
            let st = &mut *self.st.borrow_mut();
            let a = st.bits_340.as_mut().expect(BITMAP_NULL);
            let b = st.bits_348.as_ref().expect(BITMAP_NULL);
            bit1_xor(a, b, pitch, city.cell_count_z());
        }
        // The last 8x8 block across (from the X count) and down (from the Z count).
        let last_block = |cells: i32| {
            let blocks = cells.cast_unsigned() >> 3;
            if blocks == 0 { 0 } else { blocks.wrapping_sub(1).cast_signed() }
        };
        let (last_x, last_z) = (last_block(pitch), last_block(city.cell_count_z()));
        let (mut bx, mut bz) = (0i32, 0i32);
        let mut first = true;
        loop {
            if first {
                first = false;
            } else {
                bx += 1;
                if bx > last_x {
                    bz += 1;
                    bx = 0;
                    if bz > last_z {
                        return;
                    }
                }
            }
            let r = Rect {
                left: bx.wrapping_mul(8),
                top: bz.wrapping_mul(8),
                right: bx.wrapping_mul(8).wrapping_add(7),
                bottom: bz.wrapping_mul(8).wrapping_add(7),
            };
            if !bit1_rect_test_any(&self.bits_340(), pitch, &r) {
                continue;
            }
            if r.left <= r.right {
                let grid =
                    self.powered_grid.borrow().clone().expect("poweredGrid (+0xb0) null (the original does not test)");
                let mut x = r.left;
                loop {
                    if r.top <= r.bottom {
                        let mut z = r.top;
                        loop {
                            if ::av_lib::su_bitmaps::bit1_pixel_test(&self.bits_340(), pitch, x, z) {
                                let wire = ::av_lib::su_bitmaps::bit1_pixel_test(&self.bits_330(), pitch, x, z);
                                let lit = ::av_lib::su_bitmaps::bit1_pixel_test(&self.bits_348(), pitch, x, z);
                                let v = if wire { u8::from(lit).wrapping_add(1) } else { 0 };
                                grid.set_tract_value(x, z, v);
                            }
                            let more = z < r.bottom;
                            z = z.wrapping_add(1);
                            if !more {
                                break;
                            }
                        }
                    }
                    let more = x < r.right;
                    x = x.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            if r.left <= r.right || r.top <= r.bottom {
                ms2.as_ref()
                    .expect("SL::spMS2 null (the original does not test)")
                    .post(&msg::PoweredLotsChanged { x0: r.left, z0: r.top, x1: r.right, z1: r.bottom }, false);
            }
            self.set_powered_lots_changed(1);
        }
    }

    /// Handles insertion of an occupant, only when the simulator is active. Lines outside preview: the expanded cell becomes a wire. Poles outside preview: the expanded cell becomes a wire, the pole is added to the pole list, the pole count goes up, and the infrastructure cost increases by the pole cost property. Networks without the `0x80000000` flag and with `0x40000`: the cell becomes a wire. Buildings are handled by `insert_building`. The changed flag is set when something changes.
    pub fn do_occupant_inserted(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        if !self.initialized() {
            return;
        }
        let o = occ.expect("occupant null (the original does not test)");
        match o.get_type() {
            POWER_LINE_OCCUPANT_TYPE => {
                let Some(line) = o.as_power_line_occupant() else { return };
                if !line.is_preview() {
                    let (mut x, mut z) = (0u32, 0u32);
                    line.get_cell(&mut x, &mut z);
                    let (x, z) = (x.cast_signed(), z.cast_signed());
                    let mut r = GridRect { x1: x, y1: z, x2: x, y2: z };
                    self.expand_rect_to_include_neighborhood(&mut r);
                    self.set_wire_rect(&r);
                    self.set_needs_restart(1);
                }
            }
            NETWORK_OCCUPANT_TYPE => {
                let Some(net) = o.as_network_occupant() else { return };
                if !net.has_network_flag(NETWORK_FLAG_EXCLUDED) && net.has_network_flag(NETWORK_FLAG_CONDUCTS) {
                    let (mut x, mut z) = (0u32, 0u32);
                    net.get_occupied_cell(&mut x, &mut z);
                    let (x, z) = (x.cast_signed(), z.cast_signed());
                    self.set_wire_rect(&GridRect { x1: x, y1: z, x2: x, y2: z });
                    self.set_needs_restart(1);
                }
            }
            BUILDING_OCCUPANT_TYPE => self.insert_building(o),
            POWER_POLE_OCCUPANT_TYPE => {
                let Some(pole) = o.as_power_pole_occupant() else { return };
                if pole.is_preview() {
                    return;
                }
                let (mut x, mut z) = (0i32, 0i32);
                pole.get_cell(&mut x, &mut z);
                let mut r = GridRect { x1: x, y1: z, x2: x, y2: z };
                self.expand_rect_to_include_neighborhood(&mut r);
                self.set_wire_rect(&r);
                // The QI's reference stays in the vector.
                self.power_poles.borrow_mut().push(Some(pole));
                self.set_power_pole_count(self.power_pole_count().wrapping_add(1));
                let holder = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
                let mut cost = 0i64;
                prop_i64(&*holder, PROP_POLE_COST, &mut cost);
                self.set_infrastructure_cost(self.infrastructure_cost().wrapping_add(cost));
                self.set_needs_restart(1);
            }
            _ => {}
        }
    }

    /// Handles a building's insertion. Its centre cell is the average of its bounding box's minimum and maximum corners divided by the cell width, truncated. Wires are marked in its expanded city cells.
    /// A consumer (consumption greater than the production) adds its consumption, stored as 16 bits, to the consumption map at the centre cell, increments the consumer count and the total consumption, and, if it is powered, sets its lot as having power.
    /// A plant (production greater than consumption) is referenced and added to the plant list, and the plant count and the per-type count go up. The changed flag is set.
    /// If the building has a budget item and its type is in the budget, its line (the building's type when 0) is found or created and shown, receives the object and one more in the secondary field, and the item's cost is stored in the cost property.
    fn insert_building(&self, o: &Rc<dyn OccupantInterface>) {
        let mut mn = [1.0f32, 1.0, 1.0];
        let mut mx = [0.0f32, 0.0, 0.0];
        let holder = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        o.get_bounding_box(&mut mn, &mut mx);
        let sx = mn[0] + mx[0];
        let sz = mn[2] + mx[2];
        let city = self.city_ref();
        let wx = city.cell_width_x();
        let wz = city.cell_width_z();
        let mut r = GridRect::default();
        o.get_bounding_city_cells(&mut r);
        self.expand_rect_to_include_neighborhood(&mut r);
        self.set_wire_rect(&r);
        let (mut consumed, mut produced) = (0u32, 0u32);
        prop_u32(&*holder, PROP_POWER_CONSUMED, &mut consumed);
        prop_u32(&*holder, PROP_POWER_PRODUCED, &mut produced);
        if consumed != 0 && consumed > produced {
            let x = cvtt32(sx * 0.5 / wx);
            let z = cvtt32(sz * 0.5 / wz);
            {
                let mut m_st = self.st.borrow_mut();
                let m = &mut m_st.consumption_map;
                let c = &mut m[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()];
                *c = ((*c).cast_unsigned()).wrapping_add(consumed.trunc::<u16>()).cast_signed();
            }
            if consumed != 0 {
                self.set_consumer_count(self.consumer_count().wrapping_add(1));
                self.set_monthly_requirement(self.monthly_requirement().wrapping_add(consumed.cast_signed()));
                if PowerSimulatorInterface::is_powered(self, x, z) {
                    let lm = ctx().lot_manager();
                    if let Some(lot) = lm.get_occupant_lot(Some(o)) {
                        lot.set_has_power(true);
                    }
                }
            }
        }
        if produced == 0 || produced <= consumed {
            return;
        }
        let mut ty = 0i32;
        prop_i32(&*holder, PROP_POWER_PLANT_TYPE, &mut ty);
        self.power_plants.borrow_mut().push(PowerPlantNode { state: 0, occupant: Some(o.clone()) });
        self.set_power_plant_count(self.power_plant_count().wrapping_add(1));
        {
            let mut t_st = self.st.borrow_mut();
            let t = &mut t_st.plant_count_by_type;
            // A mod's plant type past the table is not counted by type.
            if let Some(c) = t.get_mut((ty as isize).cast_unsigned()) {
                *c = c.wrapping_add(1);
            }
        }
        self.set_needs_restart(1);
        // Only the budget item's purpose field is cleared; the rest is filled by GetBudgetItemForPurpose.
        let mut item = BudgetSimulator_BudgetItem::default();
        let budget = ctx().budget_sim();
        if !budget.get_budget_item_for_purpose(Some(&holder), BUDGET_PURPOSE_POWER, &mut item) {
            return;
        }
        let Some(building) = o.as_building_occupant() else { return };
        let dept = budget
            .get_department_budget(item.department_id)
            .expect("GetDepartmentBudget null (the original does not test)");
        if item.line_item_id == 0 {
            item.line_item_id = building.get_building_type().cast_unsigned();
            budget.change_budget_item_line(Some(&holder), item.index.cast_signed(), item.line_item_id);
            if item.line_item_id == 0 {
                return;
            }
        }
        let line = if let Some(li) = dept.get_line_item(item.line_item_id) {
            Some(li)
        } else {
            let li = dept.create_line_item_for_building_type(item.line_item_id, true);
            li.as_ref()
                .expect("CreateLineItemForBuildingType null (the original calls SetDisplayFlag before testing)")
                .set_display_flag(2, true);
            li
        };
        if let Some(li) = line {
            dept.add_locally_funded_object(Some(&holder), BUDGET_PURPOSE_POWER);
            li.set_secondary_info_field(li.get_secondary_info_field().wrapping_add(1));
        }
        ::av_lib::property::PropertyHelp::set_property_value_sint64(&*holder, PROP_BUDGET_ITEM_COST, item.cost);
        // Release of the occupant: the Rc is dropped.
    }

    /// Handles an occupant's removal, only when the simulator is active. Lines outside preview: the expanded cell enters the dirty area. Networks without the `0x80000000` flag and with `0x40000`: the cell, not expanded, enters the dirty area. Poles outside preview: the expanded cell enters the dirty area; the pole is removed from the pole list if present (releasing it and decrementing the pole count), and its cost property is subtracted from the infrastructure cost. The changed flag is set. Buildings are handled by `remove_building`.
    pub fn do_occupant_removed(&self, occ: Option<&Rc<dyn OccupantInterface>>) {
        if !self.initialized() {
            return;
        }
        let o = occ.expect("occupant null (the original does not test)");
        match o.get_type() {
            POWER_LINE_OCCUPANT_TYPE => {
                let Some(line) = o.as_power_line_occupant() else { return };
                if line.is_preview() {
                    return;
                }
                let (mut x, mut z) = (0u32, 0u32);
                line.get_cell(&mut x, &mut z);
                let (x, z) = (x.cast_signed(), z.cast_signed());
                let mut r = GridRect { x1: x, y1: z, x2: x, y2: z };
                self.expand_rect_to_include_neighborhood(&mut r);
                self.add_dirty_rect(&r);
                self.set_needs_restart(1);
            }
            NETWORK_OCCUPANT_TYPE => {
                let Some(net) = o.as_network_occupant() else { return };
                if net.has_network_flag(NETWORK_FLAG_EXCLUDED) || !net.has_network_flag(NETWORK_FLAG_CONDUCTS) {
                    return;
                }
                let (mut x, mut z) = (0u32, 0u32);
                net.get_occupied_cell(&mut x, &mut z);
                let (x, z) = (x.cast_signed(), z.cast_signed());
                self.add_dirty_rect(&GridRect { x1: x, y1: z, x2: x, y2: z });
                self.set_needs_restart(1);
            }
            BUILDING_OCCUPANT_TYPE => self.remove_building(o),
            POWER_POLE_OCCUPANT_TYPE => {
                let Some(pole) = o.as_power_pole_occupant() else { return };
                if pole.is_preview() {
                    return;
                }
                let (mut x, mut z) = (0i32, 0i32);
                pole.get_cell(&mut x, &mut z);
                let mut r = GridRect { x1: x, y1: z, x2: x, y2: z };
                self.expand_rect_to_include_neighborhood(&mut r);
                self.add_dirty_rect(&r);
                let found =
                    self.power_poles.borrow().iter().position(|p| p.as_ref().is_some_and(|p| same_object(p, &pole)));
                if let Some(i) = found {
                    // Release do ponteiro do vetor e o memmove do erase.
                    let gone = self.power_poles.borrow_mut().remove(i);
                    drop(gone);
                    self.set_power_pole_count(self.power_pole_count().wrapping_sub(1));
                }
                let holder = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
                let mut cost = 0i64;
                prop_i64(&*holder, PROP_POLE_COST, &mut cost);
                self.set_infrastructure_cost(self.infrastructure_cost().wrapping_sub(cost));
                self.set_needs_restart(1);
            }
            _ => {}
        }
    }

    /// Handles a building's removal. Its bounding box is read first.
    /// Its consumption is removed from the centre cell's map, and the consumer count and total consumption go down, not below zero. The expanded city cells enter the dirty area.
    /// If it has a budget item, department and line, the object is removed from the line and the secondary count goes down by one.
    /// If the building is in the plant list, its type property is read, it is released and removed from the list, and the per-type and plant counts go down. The changed flag is set.
    fn remove_building(&self, o: &Rc<dyn OccupantInterface>) {
        let mut mn = [1.0f32, 1.0, 1.0];
        let mut mx = [0.0f32, 0.0, 0.0];
        o.get_bounding_box(&mut mn, &mut mx);
        let city = self.city_ref();
        let wx = city.cell_width_x();
        let wz = city.cell_width_z();
        let holder = o.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let (mut consumed, mut produced) = (0u32, 0u32);
        prop_u32(&*holder, PROP_POWER_CONSUMED, &mut consumed);
        prop_u32(&*holder, PROP_POWER_PRODUCED, &mut produced);
        if consumed != 0 && consumed > produced {
            let z = cvtt32(f32::midpoint(mn[2], mx[2]) / wz);
            let x = cvtt32(f32::midpoint(mn[0], mx[0]) / wx);
            {
                let mut m_st = self.st.borrow_mut();
                let m = &mut m_st.consumption_map;
                let c = &mut m[(x as isize).cast_unsigned()][(z as isize).cast_unsigned()];
                *c = ((*c).cast_unsigned()).wrapping_sub(consumed.trunc::<u16>()).cast_signed();
            }
            if consumed != 0 {
                let n = self.consumer_count();
                self.set_consumer_count(if n <= 0 { 0 } else { n - 1 });
                let mr = self.monthly_requirement().wrapping_sub(consumed.cast_signed());
                self.set_monthly_requirement(if mr < 0 { 0 } else { mr });
            }
        }
        let mut r = GridRect::default();
        o.get_bounding_city_cells(&mut r);
        self.expand_rect_to_include_neighborhood(&mut r);
        self.add_dirty_rect(&r);
        let mut item = BudgetSimulator_BudgetItem::default();
        let budget = ctx().budget_sim();
        if budget.get_budget_item_for_purpose(Some(&holder), BUDGET_PURPOSE_POWER, &mut item)
            && let Some(dept) = budget.get_department_budget(item.department_id)
            && let Some(li) = dept.get_line_item(item.line_item_id)
        {
            dept.remove_locally_funded_object(Some(&holder), BUDGET_PURPOSE_POWER);
            li.set_secondary_info_field(li.get_secondary_info_field().wrapping_sub(1));
        }
        let found =
            self.power_plants.borrow().iter().position(|n| n.occupant.as_ref().is_some_and(|p| same_object(p, o)));
        let Some(i) = found else { return };
        let mut ty = 0i32;
        prop_i32(&*holder, PROP_POWER_PLANT_TYPE, &mut ty);
        // Release of the occupant and deletion of the node.
        let node = self.power_plants.borrow_mut().remove(i);
        drop(node);
        {
            let mut t_st = self.st.borrow_mut();
            let t = &mut t_st.plant_count_by_type;
            // A mod's plant type past the table is not counted by type.
            if let Some(c) = t.get_mut((ty as isize).cast_unsigned()) {
                *c = c.wrapping_sub(1);
            }
        }
        self.set_power_plant_count(self.power_plant_count().wrapping_sub(1));
        self.set_needs_restart(1);
    }
}

// ---------------------------------------------------------------------------
// R-O0-08c: DoIdle, AgePowerPlant, DoTerrainHeightsChanged, DoMessage e os getters.
// ---------------------------------------------------------------------------

/// Plant properties: age (0xc910b4cf), wear (0xea1cf220), failure age (0xea1cf221), destruction age (0xea1cf222),
/// demolition type (0x6a43150f), radiation (0xaa5c04c8) and its second value (0xaa5c04c5), cost per unit produced
/// (0xc910b4ce), maintenance curve by age (0x0911e2e7) and condition curve by age (0x8a1e07ee).
pub const PROP_PLANT_AGE: u32 = 0xc910_b4cf;
pub const PROP_PLANT_AGE_RATE: u32 = 0xea1c_f220;
pub const PROP_PLANT_DISTRESS_AGE: u32 = 0xea1c_f221;
pub const PROP_PLANT_DESTROY_AGE: u32 = 0xea1c_f222;
pub const PROP_PLANT_DESTROY_TYPE: u32 = 0x6a43_150f;
pub const PROP_PLANT_RADIATION: u32 = 0xaa5c_04c8;
pub const PROP_PLANT_RADIATION_2: u32 = 0xaa5c_04c5;
pub const PROP_PLANT_COST_PER_UNIT: u32 = 0xc910_b4ce;
pub const PROP_PLANT_MAINTENANCE_CURVE: u32 = 0x0911_e2e7;
pub const PROP_PLANT_CONDITION_CURVE: u32 = 0x8a1e_07ee;
/// Message ID posted when a type 5 power plant is destroyed during plant ageing.
pub const MSG_PLANT_TYPE5_DESTROYED: u32 = <msg::PlantType5Destroyed as MessageId>::ID;
/// Message ID posted at the end of idle state 3.
pub const MSG_POWER_CYCLE: u32 = <msg::UtilityStatus as MessageId>::ID;
/// Message ID posted in idle state 2 when the power-changed flag is set.
pub const MSG_POWER_GRID_CHANGED: u32 = <msg::PowerGridChanged as MessageId>::ID;
/// Class ID of the power simulator.
pub const POWER_SIMULATOR_CLSID: u32 = 0x0990_c005;
/// Records the history for idle state 3: production, imports, exports, net consumption times the factor, demand times the factor, balance, average cost, the percentage without power, and the month's line (columns 1 to 9).
pub const HIST_IDS_A: [u32; 6] = [0xaa11_f7ce, 0x0ab2_f224, 0x4ab2_f236, 0xaa11_f7d2, 0xaa11_f7d5, 0xaa11_f7d8];
pub const HIST_COST: u32 = 0xaa11_f7dc;
pub const HIST_UNPOWERED_PERCENT: u32 = 0xaa11_fb59;
pub const HIST_BY_TYPE: [u32; 9] = [
    0xaa12_0d5e,
    0xaa12_0d61,
    0xaa12_0d63,
    0xaa12_0d65,
    0xaa12_0d66,
    0xaa12_0d68,
    0xaa12_0d6a,
    0xaa12_0d6b,
    0xaa12_0d6d,
];

/// A budget item with all fields starting at zero; the rest is filled by `get_budget_item_for_purpose`
/// or is not read.
fn budget_item() -> BudgetSimulator_BudgetItem {
    BudgetSimulator_BudgetItem {
        department_id: 0,
        line_item_id: 0,
        purpose: 0,
        _pad: 0,
        cost: 0,
        index: 0,
        local_funding: 0.0,
    }
}

/// Posts a message of the given type through the message service, with the first data value set to `d1`, the other values zero, and the given unknown object attached.
fn post_message2_08c(msg_type: u32, d1: u32, attached_object: Option<Rc<dyn Object>>) {
    let ms2 = sl_ms2();
    let svc = ::av_lib::utility::UtilityServices { ms2: ms2.as_deref(), ..Default::default() };
    ::av_lib::utility::broadcast_message2(msg_type, d1, 0, 0, 0, attached_object, &svc);
}

/// The message's object, read through the interface lookup. The port takes it from the same place
/// as the other simulators do.
fn msg_unknown_as<T: framework::object::InterfaceId + framework::concrete_slot::Role + ?Sized>(
    msg: &MessageRef,
) -> Option<Rc<T>> {
    framework::message2::take_unknown::<T>(&**msg)
}

use framework::cast::*;
use framework::x86::cvttsd2si64 as cvttsd64;

/// Removes the connection between two poles (either may be absent); the flag is passed through.
type RemoveConnection<'a> =
    dyn Fn(Option<&Rc<dyn PowerPoleOccupantInterface>>, Option<&Rc<dyn PowerPoleOccupantInterface>>, bool) + 'a;

/// Removes the connection between two poles, using the concrete network pole found through an interface query. The downcast does not count an extra reference; the reference returned by the query is the one handed back.
fn remove_pole_connection(
    a: Option<&Rc<dyn PowerPoleOccupantInterface>>,
    b: Option<&Rc<dyn PowerPoleOccupantInterface>>,
    quiet: bool,
) {
    use ::av_networks::power_line_occupant::PowerPoleOccupant;
    let concrete = |p: &Rc<dyn PowerPoleOccupantInterface>| {
        PowerPoleOccupant::concrete(p)
            .expect("pole that is not a cSC4PowerPoleOccupant (the original does a static_cast)")
    };
    let a = concrete(a.expect("first pole null (the original does not test)"));
    let b = b.map(concrete);
    a.remove_connection(b.as_ref(), quiet);
}

/// Control ID that the message handler removes from the view.
pub const VIEW_INPUT_CONTROL_ID_REMOVED: u32 = 0x88f1_54fb;

/// Returns the shared 3D view from the context, or None if it is not available. `do_message_with` receives the caller's view; tests pass their own.
fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

impl PowerSimulator {
    fn plant_occupants(&self) -> Vec<Rc<dyn OccupantInterface>> {
        self.power_plants
            .borrow()
            .iter()
            .map(|n| n.occupant.clone().expect("plant without an occupant (the original does not test it)"))
            .collect()
    }

    /// Ages a power plant. It reads its age, wear, maximum and current production, failure and destruction ages (99.0) and demolition type. Maximum production is the maximum times the plant efficiency percentage, truncated. The load is current over maximum, only when both are positive.
    /// Age increases by the output of the age curve at the load, times the output of the funding curve at the department's funding multiplied by wear, and is written back to the building. A load above 1.0 counts as overworked; an age of at least 0.8 counts as aged.
    /// When age reaches destruction or failure, the plant's lot is examined. Destruction with a non-zero type demolishes the lot. If radiation is above 0, it is added to the city; for a type 5 plant a destruction message is posted. Otherwise, age at or above failure counts as distressed and sets the condition to 2.
    pub fn age_power_plant(&self, occ: &Rc<dyn OccupantInterface>) {
        let mut age = 0.0f32;
        let mut rate = 0.0f32;
        let mut produced = 0i32;
        let mut current = 0i32;
        let mut distress_age = 99.0f32;
        let mut destroy_age = 99.0f32;
        let mut destroy_type = 0u32;
        let dept = self.department.borrow().clone().expect("department null (the original does not test)");
        let funding = dept.get_funding_percentage();
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        prop_f32(&*holder, PROP_PLANT_AGE, &mut age);
        prop_f32(&*holder, PROP_PLANT_AGE_RATE, &mut rate);
        prop_i32(&*holder, PROP_POWER_PRODUCED, &mut produced);
        prop_i32(&*holder, PROP_CURRENT_POWER_PRODUCED, &mut current);
        prop_f32(&*holder, PROP_PLANT_DISTRESS_AGE, &mut distress_age);
        prop_f32(&*holder, PROP_PLANT_DESTROY_AGE, &mut destroy_age);
        prop_u32(&*holder, PROP_PLANT_DESTROY_TYPE, &mut destroy_type);
        let eff = PowerSimulatorInterface::get_current_plant_efficiency_percent(self, Some(occ));
        let produced = cvtt32(produced.to_f32_lossy() * eff);
        let load = if current > 0 && produced > 0 { current.to_f32_lossy() / produced.to_f32_lossy() } else { 0.0 };
        let wear = curve_output(&self.st.borrow().curve_448, funding.0) * rate;
        let age = curve_output(&self.st.borrow().curve_468, load) * wear + age;
        ::av_lib::property::PropertyHelp::set_property_value_float32(&*holder, PROP_PLANT_AGE, age);
        if load > 1.0 {
            self.set_overworked_power_plant_count(self.overworked_power_plant_count().wrapping_add(1));
        }
        if f64::from(age) >= 0.8 {
            self.set_aged_power_plant_count(self.aged_power_plant_count().wrapping_add(1));
        }
        if !(age >= destroy_age) && !(age >= distress_age) {
            return;
        }
        let lot_manager = ctx().lot_manager();
        let mut pos = [0f32; 3];
        occ.get_position(&mut pos);
        let (mut cx, mut cz) = (0i32, 0i32);
        ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
        let Some(lot) = lot_manager.get_lot(cx, cz, false) else { return };
        if age >= destroy_age && destroy_type != 0 {
            let lots = vec![lot.clone()];
            self.demolition.borrow().clone().expect("spDemolition null (the original does not test)").demolish_lots(
                true,
                &lots,
                Demolition_PrivilegeType(0),
                destroy_type | 0x300,
                false,
                None,
                None,
                None,
            );
            let mut radiation_2 = 0.0f32;
            let mut radiation = 0.0f32;
            prop_f32(&*holder, PROP_PLANT_RADIATION, &mut radiation);
            prop_f32(&*holder, PROP_PLANT_RADIATION_2, &mut radiation_2);
            if radiation > 0.0 {
                ctx().pollution_sim().add_radiation_to_city(&pos, radiation_2, radiation);
                let mut ty = 0u32;
                let ok = prop_u32(&*holder, PROP_POWER_PLANT_TYPE, &mut ty);
                if ok && ty == 5 {
                    post_message2_08c(MSG_PLANT_TYPE5_DESTROYED, 0, Some(av_iface::occupant_handle(occ.clone())));
                }
            }
            return;
        }
        if age >= distress_age {
            self.set_distressed_power_plant_count(self.distressed_power_plant_count().wrapping_add(1));
            lot.set_condition(Lot_BuildingCondition(2));
        }
    }

    /// Runs the idle cycle, only when the simulator is active. The dirty area redoes the wires. The state machine: 0 resets the cycle, 1 recalculates the plants, 2 propagates power from neighbours and swaps the bitmaps, 3 writes the history and monthly totals, and 4 waits for the dirty flag. The argument is not read.
    pub fn do_idle(&self, _arg: u32) {
        if self.active() == 0 {
            return;
        }
        let hw = ctx().try_history_warehouse();
        if self.dirty_rect_valid() != 0 {
            let r = self.rect_3b4();
            self.reset_wire_bits(&r);
            self.update_wire_bits(&r, None);
            self.set_dirty_rect_valid(0);
        }
        match self.idle_state() {
            0 => self.do_idle_reset(),
            1 => self.do_idle_plants(),
            2 => self.do_idle_grid(),
            3 => self.do_idle_history(&*hw.expect("SL::spHistoryWarehouse null (the original does not test)")),
            4 if self.needs_restart() != 0 => {
                self.set_idle_state(0);
                self.set_needs_restart(0);
            }
            _ => {}
        }
    }

    /// Idle state 0: advances the month, wrapping from 10 back to 0. The month's line is moved out and zeroed. Exchange used amounts are reset, and the visited flags of power connections are cleared.
    /// Running totals, the per-plant visited values, and the powered bitmap are zeroed. The state moves to 1 and the changed flag is cleared.
    fn do_idle_reset(&self) {
        let m = self.month_index();
        let m = if m <= 10 { m.wrapping_add(1) } else { 0 };
        self.set_month_index(m);
        {
            let st = &mut *self.st.borrow_mut();
            let f2b0 = &mut st.annual_consumption_by_type;
            let row = &mut st.monthly_production_by_type[m.wrap::<usize>()];
            for j in 0..10 {
                f2b0[j] = f2b0[j].wrapping_sub(row[j]);
                row[j] = 0;
            }
        }
        let n = self.neighbors();
        let mut deals_in = Vec::new();
        n.find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_IN), &mut deals_in);
        for d in &deals_in {
            d.set_amount_used(0);
        }
        let mut deals_out = Vec::new();
        n.find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_OUT), &mut deals_out);
        for d in &deals_out {
            d.set_amount_used(0);
        }
        let mut conns = Vec::new();
        n.get_connections_of_type(NeighborsSimulator_ConnectionType(CONNECTION_TYPE_POWER), &mut conns);
        for c in &conns {
            c.set_visited_this_cycle(false);
        }
        drop(conns);
        drop(deals_out);
        drop(deals_in);
        self.set_powered_consumer_count(0);
        self.set_unpowered_consumer_count(0);
        self.set_grid_import(0);
        self.set_grid_export(0);
        self.set_grid_production(0);
        self.set_grid_consumption(0);
        self.set_grid_demand(0);
        for p in self.power_plants.borrow_mut().iter_mut() {
            p.state = 0;
        }
        let city = self.city_ref();
        ::av_lib::su_bitmaps::bit1_clear_rect(&mut self.bits_340(), city.cell_count_x(), city.cell_count_z());
        self.set_idle_state(1);
        self.set_powered_lots_changed(0);
    }

    /// Idle state 1: for each plant not yet visited, updates the power grid at its cell. Its current cost is its current production times the cost per unit.
    /// With the maintenance curve, the item's cost is the curve's output at the plant's age times the cost. If the budget item differs, local full funding is set and the item's cost is changed. The total cost, plus the running costs, sets the full expenses of item 1.
    /// If the rebuild flag is set, the counters are zeroed and each plant is aged. The state moves to 2.
    fn do_idle_plants(&self) {
        let mut total = self.infrastructure_cost();
        let mut i = 0;
        loop {
            let (visited, occ) = {
                let pp = self.power_plants.borrow();
                if i >= pp.len() {
                    break;
                }
                (
                    pp[i].state,
                    pp[i].occupant.clone().expect("plant without an occupant (the original does not test it)"),
                )
            };
            i += 1;
            if visited == 0 {
                let mut pos = [0f32; 3];
                occ.get_position(&mut pos);
                let (mut x, mut z) = (0i32, 0i32);
                PowerSimulatorInterface::position_to_cell(self, pos[0], pos[2], &mut x, &mut z);
                self.update_power_grid(x.cast_unsigned(), z.cast_unsigned());
            }
            let mut cost_per_unit = 0f32;
            let mut item_cost = 0i64;
            let mut current = 0i32;
            let mut age = 0f32;
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            prop_f32(&*holder, PROP_PLANT_COST_PER_UNIT, &mut cost_per_unit);
            prop_i64(&*holder, PROP_BUDGET_ITEM_COST, &mut item_cost);
            prop_i32(&*holder, PROP_CURRENT_POWER_PRODUCED, &mut current);
            prop_f32(&*holder, PROP_PLANT_AGE, &mut age);
            let running = current.to_f32_lossy() * cost_per_unit;
            if let Some(prop) = holder.get_property(PROP_PLANT_MAINTENANCE_CURVE) {
                let mut curve = ResponseCurve::new();
                curve.set_response_curve_data_from_property(Some(&*prop));
                let out = curve_output(&curve, age);
                item_cost = cvtt64(out * item_cost.to_f32_lossy());
                let budget = ctx().budget_sim();
                let mut item = budget_item();
                let h = Some(holder.clone());
                if budget.get_budget_item_for_purpose(h.as_ref(), BUDGET_PURPOSE_POWER, &mut item)
                    && item_cost != item.cost
                    && let Some(dept) = budget.get_department_budget(item.department_id)
                {
                    dept.set_local_full_funding(h.as_ref(), item_cost, BUDGET_PURPOSE_POWER);
                    budget.change_budget_item_cost(h.as_ref(), item.index.cast_signed(), item_cost);
                }
            }
            total = total.wrapping_add(cvtt64(running));
        }
        let dept = self.department.borrow().clone().expect("department null (the original does not test)");
        dept.get_line_item(LINE_ITEM_ID).expect("line item null (the original does not test)").set_full_expenses(total);
        if self.needs_aging() != 0 {
            self.set_overworked_power_plant_count(0);
            self.set_aged_power_plant_count(0);
            self.set_distressed_power_plant_count(0);
            self.set_needs_aging(0);
            for occ in self.plant_occupants() {
                self.age_power_plant(&occ);
            }
        }
        self.set_idle_state(2);
    }

    /// Idle state 2: for each first-kind exchange with used below quantity, each unvisited connection to the city on the other side is marked. If that side is active, the grid is updated at its cell.
    /// The powered bitmaps are swapped and the powered lots are updated. If the changed flag is set, the grid-changed message is posted. The state moves to 3.
    fn do_idle_grid(&self) {
        let n = self.neighbors();
        let mut deals = Vec::new();
        n.find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_IN), &mut deals);
        for d in &deals {
            let city = d.get_city_on_other_side_of_connection();
            let used = d.get_amount_used();
            if used < d.get_amount() {
                loop {
                    let Some(conn) = n.find_unvisited_connection(
                        NeighborsSimulator_ConnectionType(CONNECTION_TYPE_POWER),
                        city.as_ref(),
                    ) else {
                        break;
                    };
                    conn.set_visited_this_cycle(true);
                    let Some(other) = n.find_connection_on_other_side_by_connection(Some(&conn)) else { continue };
                    if !other.get_is_active() {
                        continue;
                    }
                    let (mut x, mut z) = (0i32, 0i32);
                    self.get_connection_cell(Some(&conn), &mut x, &mut z);
                    self.update_power_grid(x.cast_unsigned(), z.cast_unsigned());
                }
            }
        }
        drop(deals);
        {
            let st = &mut *self.st.borrow_mut();
            std::mem::swap(&mut st.bits_340, &mut st.bits_348);
        }
        self.update_powered_lots();
        if self.powered_lots_changed() != 0 {
            let ms2 = sl_ms2();
            ms2.expect("SL::spMS2 null (the original does not test)").post(&msg::PowerGridChanged {}, false);
        }
        self.set_idle_state(3);
    }

    /// Idle state 3: the first three running totals are copied to the second set, and the history is recorded with the factors as f32.
    /// Flag 0x20 is set on second-kind exchanges with used below quantity, and the neighbour simulator's deals are marked dirty.
    /// Average cost is the department's funding divided by total production, only when the total is positive. The percentage without power is computed as a double, and the month's line is added to the year's total.
    /// The deficit share is (production minus supply) over production when production exceeds supply, otherwise 0. Unmet consumption is the consumer count minus the count served, not below zero.
    /// Each power connection's active state is set from whether it is powered. The state moves to 4 and the idle message is posted.
    fn do_idle_history(&self, hw: &dyn HistoryWarehouseInterface) {
        let (c6c, c70, c74, c78, c7c) = (
            self.grid_production(),
            self.grid_consumption(),
            self.grid_import(),
            self.grid_export(),
            self.grid_demand(),
        );
        self.set_monthly_production(c6c);
        self.set_monthly_consumption(c70);
        self.set_monthly_import(c74);
        self.set_monthly_export(c78);
        self.set_monthly_demand(c7c.cast_signed());
        hw.record_history_data(HIST_IDS_A[0], c6c);
        hw.record_history_data(HIST_IDS_A[1], self.grid_import());
        hw.record_history_data(HIST_IDS_A[2], self.grid_export());
        let v =
            cvtt32(self.grid_consumption().wrapping_sub(self.grid_export()).to_f32_lossy() * self.ordinance_factor());
        hw.record_history_data(HIST_IDS_A[3], v);
        let v = cvtt32(self.grid_demand().cast_signed().to_f32_lossy() * self.ordinance_factor());
        hw.record_history_data(HIST_IDS_A[4], v);
        hw.record_history_data(HIST_IDS_A[5], self.grid_production().wrapping_sub(self.grid_consumption()));
        let mut deals = Vec::new();
        self.neighbors().find_deals_of_type(NeighborsSimulator_DealType(DEAL_TYPE_POWER_OUT), &mut deals);
        for d in &deals {
            let used = d.get_amount_used();
            if used < d.get_amount() {
                d.set_flags(DEAL_FLAG_UNSERVED, true);
            }
        }
        drop(deals);
        ctx().neighbors_sim().mark_deals_dirty();
        let budget =
            self.budget_simulator.borrow().clone().expect("budget simulator is null (the original does not test it)");
        let dept = self.department.borrow().clone();
        // GetFunding returns in rax; the idivq uses the 64 bits (the real one returns 0).
        let funding = i64::from(budget.get_funding(dept.as_ref()));
        let c70 = i64::from(self.grid_consumption());
        if c70 > 0 {
            hw.record_history_data(HIST_COST, funding.wrapping_div(c70).trunc::<i32>());
        }
        let f98 = self.consumer_count();
        let v = if f98 > 0 {
            let r = self.powered_consumer_count().to_f32_lossy() / f98.to_f32_lossy();
            cvttsd64((1.0 - f64::from(r)) * 100.0).trunc::<i32>()
        } else {
            0
        };
        hw.record_history_data(HIST_UNPOWERED_PERCENT, v);
        for (j, id) in HIST_BY_TYPE.iter().enumerate() {
            let m = self.month_index().wrap::<usize>();
            let v = self.st.borrow().monthly_production_by_type[m][j + 1];
            hw.record_history_data(*id, v);
        }
        {
            let m = self.month_index().wrap::<usize>();
            let st = &mut *self.st.borrow_mut();
            for j in 0..10 {
                st.annual_consumption_by_type[j] =
                    st.annual_consumption_by_type[j].wrapping_add(st.monthly_production_by_type[m][j]);
            }
        }
        let (c, r) = (self.grid_production(), self.grid_consumption());
        // Signed comparison `c > r`; the division is by `supply_margin_factor`.
        if c > r {
            self.set_shortfall_ratio(c.wrapping_sub(r).wrapping_div(c).to_f32_lossy());
        } else {
            self.set_shortfall_ratio(0.0);
        }
        let d = self.consumer_count().wrapping_sub(self.powered_consumer_count());
        self.set_unpowered_consumer_count(if d < 0 { 0 } else { d });
        let mut conns = Vec::new();
        self.neighbors().get_connections_of_type(NeighborsSimulator_ConnectionType(CONNECTION_TYPE_POWER), &mut conns);
        for c in &conns {
            let (mut x, mut z) = (0i32, 0i32);
            self.get_connection_cell(Some(c), &mut x, &mut z);
            let p = PowerSimulatorInterface::is_powered(self, x, z);
            c.set_is_active(p);
        }
        drop(conns);
        self.set_idle_state(4);
        post_message2_08c(MSG_POWER_CYCLE, 8, None);
    }

    /// Handles a terrain height change in the rectangle between points `p1` and `p2`. The occupant manager is referenced while in use. Poles whose cell lies in the rectangle break all their connections and are removed.
    /// Then each line with its two poles is gathered into a list without repeating a pair, and the line's reference is released. Each line in the list has its connection removed from its first pole to its second.
    pub fn do_terrain_heights_changed(&self, p1: &[i32; 2], p2: &[i32; 2]) {
        self.do_terrain_heights_changed_with(p1, p2, &remove_pole_connection);
    }

    /// Variant of `do_terrain_heights_changed` that performs the connection removal through the calling code; the test records each call.
    pub fn do_terrain_heights_changed_with(
        &self,
        p1: &[i32; 2],
        p2: &[i32; 2],
        remove_connection: &RemoveConnection<'_>,
    ) {
        let om = ctx().try_occupant_manager();
        if let Some(om) = &om {
            framework::refcount::add_ref(&**om); // Takes a reference on the occupant manager while it is in use.
        }
        let om = om.expect("SL::spOccupantManager null (the original does not test)");
        let mut occs: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_standard_city_cells_filter(&mut occs, Some(p1), Some(p2), None, 0xffff_ffff) {
            for occ in &occs {
                if let Some(pole) = occ.as_power_pole_occupant() {
                    let (mut x, mut z) = (0i32, 0i32);
                    pole.get_cell(&mut x, &mut z);
                    let inside = x >= p1[0] && x <= p2[0] && z >= p1[1] && z <= p2[1];
                    if inside {
                        pole.break_all_connections_at_destination(true);
                    }
                    // The interface lookup added a reference, so the pole is released before
                    // RemoveOccupant.
                    if inside {
                        om.remove_occupant(Some(occ), true, 0);
                    }
                }
            }
        }
        let mut lines: Vec<Rc<dyn PowerLineOccupantInterface>> = Vec::new();
        for occ in &occs {
            if let Some(line) = occ.as_power_line_occupant() {
                let (mut a, mut b, mut f) = (None, None, false);
                line.get_connected_poles(&mut a, &mut b, &mut f);
                let mut dup = false;
                if let (Some(pa), Some(pb)) = (&a, &b) {
                    for e in &lines {
                        let (mut ea, mut eb, mut ef) = (None, None, false);
                        e.get_connected_poles(&mut ea, &mut eb, &mut ef);
                        if ea.as_ref().is_some_and(|p| same_object(p, pa))
                            && eb.as_ref().is_some_and(|p| same_object(p, pb))
                        {
                            dup = true;
                            break;
                        }
                    }
                    if !dup {
                        lines.push(line.clone());
                    }
                }
                // The interface query's reference is released only when both poles were found; otherwise it is kept.
            }
        }
        // For each line: its connected poles are read, the line is released, the connection is removed from the first pole to the second (not quiet), and both poles are released.
        for line in &lines {
            let (mut a, mut b, mut f) = (None, None, false);
            line.get_connected_poles(&mut a, &mut b, &mut f);
            remove_connection(a.as_ref(), b.as_ref(), false);
        }
        drop(lines);
        drop(occs);
        framework::refcount::release(&*om); // Releases the reference taken on the occupant manager.
    }

    /// Sums the cost of every pole into an unsigned 32-bit total. Returns whether that differs from the stored 64-bit infrastructure cost, and writes the new total.
    pub fn recompute_infrastructure_costs(&self) -> bool {
        let poles: Vec<Option<Rc<dyn PowerPoleOccupantInterface>>> = self.power_poles.borrow().clone();
        let mut total: u32 = 0;
        for p in &poles {
            let pole = p.as_ref().expect("null pole in the vector (the original does not test it)");
            let occ = pole.as_occupant().expect("AsOccupant null (the original does not test)");
            let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
            let mut cost = 0i64;
            prop_i64(&*holder, PROP_POLE_COST, &mut cost);
            total = total.wrapping_add(cost.trunc::<u32>());
        }
        let total = i64::from(total);
        let changed = self.infrastructure_cost() != total;
        self.set_infrastructure_cost(total);
        changed
    }
}

impl Drop for PowerSimulator {
    /// The fields are dropped without releasing their references; shutdown is what releases them.
    fn drop(&mut self) {}
}

impl Object for PowerSimulator {
    // Declares the simulator's COM interfaces. Adding a reference increments the count. Releasing decrements it, and on the last release the simulator shuts down and is freed.
    framework::interfaces! { PowerSimulator [ref_count => PowerSimulatorInterface::shutdown] {
        dyn Serializable,
        dyn PowerSimulatorInterface,
        dyn Object,
        dyn MessageTarget2Interface,
        // the port's own concrete face (the original's interface answers no such IID)
        struct PowerSimulator,
    } }
}

/// Interface ID of the simulator's concrete class; interface queries do not return it.
pub const IID_POWER_SIMULATOR_CLASS: u32 = 0x4353_5053;

impl framework::object::InterfaceId for PowerSimulator {
    const IID: u32 = IID_POWER_SIMULATOR_CLASS;
}
framework::role_slot!(PowerSimulator);

impl MessageTarget2Interface for PowerSimulator {
    /// Handles a simulator message by its type:
    /// `DoMonthlySimulation` runs for the monthly tick.
    /// Demolition of type-5 plants (data2 `0xe0d0722e`, data3 != 0) is handled.
    /// Terrain changes (data4 neither 4 nor 5) clamp the affected cells of data1/data2 to the city and call `DoTerrainHeightsChanged`.
    /// The swap `0xea418d8f` with data1 0 and type `0x4773ffe0` or `0x4773ffe1` sets `idle_state` to 4 and `needs_restart` to 1.
    /// `active` is set to 1.
    /// `DoOccupantInserted` and `DoOccupantRemoved` are called as appropriate.
    /// Poles that lost their occupant (`IsFlagSet(1)` false) are released and erased, and `power_pole_count` is decremented.
    /// `RecomputeInfrastructureCosts` runs.
    /// `ReadSimulatorTunableValues` runs.
    /// A lot in state 1 with a powered center gets `SetHasPower(true)` on its cell's lot.
    /// `DoIdle` runs. The handler always returns true. The data pointer is taken from the message's object,
    /// as in the other simulators.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_with(msg, &view3d)
    }
}

impl PowerSimulator {
    /// The body of the message handler, given the caller's 3D view handle (`do_message` passes `view3d`, from `ctx().try_view3d`).
    pub fn do_message_with(&self, msg: &MessageRef, view3d: &dyn Fn() -> Option<Rc<dyn View3DWinInterface>>) -> bool {
        match_msg!(msg {
            msg::GraphsView(_) => self.do_monthly_simulation(),
            msg::OrdinanceOn(_) => {
                if <msg::OrdinanceOn as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().ordinance_id
                    != 0xe0d0722e
                {
                    return true;
                }
                if msg.get_data(3).trunc::<u32>() == 0 {
                    return true;
                }
                let lm = ctx().lot_manager();
                let mut lots: Vec<Rc<dyn LotInterface>> = Vec::new();
                for occ in self.plant_occupants() {
                    let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
                    let mut ty = 0u32;
                    let ok = prop_u32(&*holder, PROP_POWER_PLANT_TYPE, &mut ty);
                    if ok && ty == 5 {
                        // The original also puts the null lot in the list; the port's slice has no null.
                        if let Some(lot) = lm.get_occupant_lot(Some(&occ)) {
                            lots.push(lot);
                        }
                    }
                }
                ctx().demolition().demolish_lots(
                    true,
                    &lots,
                    Demolition_PrivilegeType(0),
                    1,
                    false,
                    None,
                    None,
                    None,
                );
                // The view is not tested for null. Its current view input control is read without
                // releasing it; if that control has the removed-control id,
                // RemoveCurrentViewInputControl is called with false.
                let view = view3d().expect("SL::spView3D null (the original does not test)");
                if let Some(ctl) = view.get_current_view_input_control()
                    && ctl.get_id() == VIEW_INPUT_CONTROL_ID_REMOVED
                {
                    view.remove_current_view_input_control(false);
                }
            }
            msg::TerrainEditA(_) => {
                let d4 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().flags;
                if d4 | 1 == 5 {
                    return true;
                }
                let d1 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().x_span;
                let d2 = <msg::TerrainEditA as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().z_span;
                let (hx, hz) = (d1 >> 16, d2 >> 16);
                let mut p1 = [hx.wrapping_sub(1).cast_signed(), hz.wrapping_sub(1).cast_signed()];
                let mut p2 = [(d1 & 0xffff).cast_signed(), (d2 & 0xffff).cast_signed()];
                let city = self.city_ref();
                let cx = city.cell_count_x();
                let cz = city.cell_count_z();
                if hx == 0 {
                    p1[0] = 0;
                }
                if hz == 0 {
                    p1[1] = 0;
                }
                if p2[0] >= cx {
                    p2[0] = cx.wrapping_sub(1);
                }
                if p2[1] >= cz {
                    p2[1] = cz.wrapping_sub(1);
                }
                self.do_terrain_heights_changed(&p1, &p2);
            }
            msg::UtilityStatus(_) => {
                if msg.get_data(1) != 0 {
                    return true;
                }
                if let Some(deal) = msg_unknown_as::<dyn NeighborDealInterface>(msg)
                    && (deal.get_type().cast_unsigned() == DEAL_TYPE_POWER_OUT
                        || deal.get_type().cast_unsigned() == DEAL_TYPE_POWER_IN)
                {
                    self.set_idle_state(4);
                    self.set_needs_restart(1);
                }
            }
            msg::SymmetricConnectionsDone(_) => self.set_active(1),
            msg::OccupantInserted(_) => {
                self.do_occupant_inserted(msg_unknown_as::<dyn OccupantInterface>(msg).as_ref());
            }
            msg::OccupantRemoved(_) => {
                self.do_occupant_removed(msg_unknown_as::<dyn OccupantInterface>(msg).as_ref());
            }
            msg::ZoneChange(_) => {
                // The zone change region is read from the message, typed as
                // `av_api::zone_change_region`.
                // Only its rectangle is read.
                let holder = av_iface::zone_change_region(msg::AsMessage2::as_message2(&**msg))
                    .expect("GetVoid2 null (read unchecked after)");
                let region = holder.region();
                let nm = ::av_lib::sl_accessor::network_manager()
                    .expect("SL::NetworkManager() null (the original does not test)");
                // The power line tool is fetched from the network manager (network type 5).
                let tool = nm
                    .get_network_tool(NetworkManager_eNetworkType(5), false)
                    .expect("GetNetworkTool(5) null (the original does not test)");
                tool.init();
                let r = region.bounds;
                self.cell_changed(
                    r.x1.cast_unsigned(),
                    r.y1.cast_unsigned(),
                    r.x2.cast_unsigned(),
                    r.y2.cast_unsigned(),
                );
                // The rectangle is read again after the cell-changed step, and the data3 value is fetched
                // last:
                // `UpdateOnZoneChange(rect, data3)`, then `Shutdown`, then release.
                let r = region.bounds;
                let d3 = msg.get_data(3).trunc::<u32>();
                tool.update_on_zone_change(r, d3);
                tool.shutdown();
            }
            msg::CityPostInit(_) => {
                let mut i = 0;
                loop {
                    let pole = {
                        let v = self.power_poles.borrow();
                        if i >= v.len() {
                            break;
                        }
                        v[i].clone().expect("null pole in the vector (the original does not test it)")
                    };
                    let occ = pole.as_occupant();
                    match &occ {
                        Some(o) if !o.is_flag_set(1) => {
                            self.power_poles.borrow_mut().remove(i);
                            self.set_power_pole_count(self.power_pole_count().wrapping_sub(1));
                        }
                        _ => i += 1,
                    }
                    // The original releases the occupant of the QI at the end of each pass.
                }
                if self.recompute_infrastructure_costs() {
                    self.set_needs_restart(1);
                }
            }
            msg::ReloadTunables(_) => self.read_simulator_tunable_values(),
            msg::LotStateChanged(_) => {
                if msg.get_unknown().is_none() {
                    return true;
                }
                let Some(lot) = msg_unknown_as::<dyn LotInterface>(msg) else { return true };
                if lot.get_state().0 == 1 {
                    let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                    lot.get_bounding_rect(&mut r);
                    let x = r.x2.wrapping_add(r.x1).wrapping_div(2);
                    let z = r.y2.wrapping_add(r.y1).wrapping_div(2);
                    if PowerSimulatorInterface::is_powered(self, x, z) {
                        let lm = ctx().lot_manager();
                        if let Some(l) = lm.get_lot(x, z, false) {
                            l.set_has_power(true);
                        }
                    }
                }
            }
            msg::Idle(_) => {
                let _ = msg.get_data(3);
                self.do_idle(0);
            }
            msg::Daily(_) => self.do_idle(0),
            _ => {}
        });
        true
    }
}

impl PowerSimulator {
    /// Reads the state back in the same order as it is written:
    /// `grids_ready` is set to true. A version (u16) above 6 returns false.
    /// For versions below 6, `shortfall_ratio` is read as i32 scaled by 0.01.
    /// The consumption map is resized and read.
    /// The plants are pushed to the end of the list.
    /// The pole vector is resized to `power_pole_count` and read.
    /// The four bitmaps are allocated again and read.
    /// `byte_3a8` is zeroed after being read. `idle_state` (u32) is read last. Returns true.
    pub fn read_state_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        self.set_grids_ready(true);
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version > SAVE_VERSION {
            return Err(LoadError::UnsupportedVersion { expected: u32::from(SAVE_VERSION), got: u32::from(version) });
        }
        let d: Option<Rc<dyn DepartmentBudgetInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.department.borrow_mut() = d;
        let get_i32 = |current: i32| {
            let mut v = current;
            s.get_sint32(&mut v);
            v
        };
        self.set_month_index(get_i32(self.month_index()));
        self.set_grid_production(get_i32(self.grid_production()));
        self.set_grid_consumption(get_i32(self.grid_consumption()));
        if version >= 6 {
            let mut f = 0.0f32;
            s.get_float32(&mut f);
            self.set_shortfall_ratio(f);
        } else {
            let mut i = 0i32;
            s.get_sint32(&mut i);
            self.set_shortfall_ratio(i.to_f32_lossy() * 0.01);
        }
        self.set_consumer_count(get_i32(self.consumer_count()));
        self.set_powered_consumer_count(get_i32(self.powered_consumer_count()));
        self.set_unpowered_consumer_count(get_i32(self.unpowered_consumer_count()));
        self.set_monthly_requirement(get_i32(self.monthly_requirement()));
        let mut infra_cost = self.infrastructure_cost();
        s.get_sint64(&mut infra_cost);
        self.set_infrastructure_cost(infra_cost);
        self.set_monthly_production(get_i32(self.monthly_production()));
        self.set_monthly_consumption(get_i32(self.monthly_consumption()));
        self.set_monthly_import(get_i32(self.monthly_import()));
        self.set_monthly_export(get_i32(self.monthly_export()));
        self.set_monthly_demand(get_i32(self.monthly_demand()));
        let g: Option<Rc<dyn SimGridInterface<u8>>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.powered_grid.borrow_mut() = g;
        let (mut outer, mut inner) = (0u32, 0u32);
        s.get_uint32(&mut outer);
        s.get_uint32(&mut inner);
        // A grid size beyond any real city is a corrupt save: stop before allocating it.
        if outer > MAX_SAVED_CONSUMPTION_GRID || inner > MAX_SAVED_CONSUMPTION_GRID {
            return Err(LoadError::InvalidDimension { width: outer.cast_signed(), height: inner.cast_signed() });
        }
        {
            let mut map_st = self.st.borrow_mut();
            let map = &mut map_st.consumption_map;
            map.resize_with(outer as usize, Vec::new);
            for row in map.iter_mut() {
                row.resize(inner as usize, 0);
                for v in row.iter_mut() {
                    s.get_sint16(v);
                }
            }
        }
        {
            let mut m_st = self.st.borrow_mut();
            let m = &mut m_st.monthly_production_by_type;
            for row in m.iter_mut() {
                for v in row.iter_mut() {
                    s.get_sint32(v);
                }
            }
        }
        for v in self.st.borrow_mut().annual_consumption_by_type.iter_mut() {
            s.get_sint32(v);
        }
        self.set_power_plant_count(get_i32(self.power_plant_count()));
        for v in self.st.borrow_mut().plant_count_by_type.iter_mut() {
            s.get_sint32(v);
        }
        let mut l92 = 0u32;
        let mut i = 0;
        if self.power_plant_count().cast_unsigned() > ::av_lib::load_save_help::MAX_VECTOR_COUNT
            && self.power_plant_count() > 0
        {
            return Err(LoadError::CountExceedsLimit {
                count: self.power_plant_count().cast_unsigned(),
                max: ::av_lib::load_save_help::MAX_VECTOR_COUNT,
            });
        }
        while i < self.power_plant_count() {
            s.get_uint32(&mut l92);
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
            let o: Option<Rc<dyn OccupantInterface>> = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
            self.power_plants.borrow_mut().push(PowerPlantNode { state: l92, occupant: o });
            i += 1;
        }
        let mut n = self.power_pole_count();
        s.get_uint32(&mut n);
        self.set_power_pole_count(n);
        let mut n = self.distressed_pole_count();
        s.get_uint32(&mut n);
        self.set_distressed_pole_count(n);
        {
            let count = self.power_pole_count();
            if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
                return Err(LoadError::CountExceedsLimit { count, max: ::av_lib::load_save_help::MAX_VECTOR_COUNT });
            }
            let mut poles: Vec<Option<Rc<dyn PowerPoleOccupantInterface>>> =
                Vec::with_capacity((count as usize).min(4096));
            for _ in 0..count {
                let p: Option<Rc<dyn PowerPoleOccupantInterface>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                poles.push(p);
            }
            *self.power_poles.borrow_mut() = poles;
        }
        let mut words = self.bit_words();
        s.get_uint32(&mut words);
        self.set_bit_words(words);
        // The bitmaps are sized from the record, so a corrupt count must not reach the allocation.
        if words > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return Err(LoadError::CountExceedsLimit { count: words, max: ::av_lib::load_save_help::MAX_VECTOR_COUNT });
        }
        let mut maps: [Vec<u32>; 4] = Default::default();
        for v in &mut maps {
            *v = vec![0u32; words as usize];
            for w in v.iter_mut() {
                s.get_uint32(w);
            }
        }
        let [m328, m330, m348, m340] = maps;
        {
            let mut st = self.st.borrow_mut();
            st.bits_328 = Some(m328);
            st.bits_330 = Some(m330);
            st.bits_348 = Some(m348);
            st.bits_340 = Some(m340);
        }
        let get_u8 = |current: u8| {
            let mut v = current;
            s.get_uint8(&mut v);
            v
        };
        self.set_byte_350(get_u8(self.byte_350()));
        self.set_byte_3a8(get_u8(self.byte_3a8()));
        self.set_strike_start_date(get_i32(self.strike_start_date()));
        self.set_needs_restart(get_u8(self.needs_restart()));
        self.set_needs_aging(get_u8(self.needs_aging()));
        self.set_byte_3a8(0);
        let mut l88 = 0u32;
        s.get_uint32(&mut l88);
        self.set_idle_state(l88);
        Ok(())
    }
}

impl Serializable for PowerSimulator {
    /// Serialises the state in this order:
    /// format version 6 (u16); the department; `power_in_total`, `power_out_total` and the next total (i32); `shortfall_ratio` (f32); four totals (i32); the budget cost
    /// (i64); the next four totals (i32).
    /// The powered grid.
    /// The consumption map sizes (u32; the internal size is the first vector's) and its shorts (i16).
    /// The matrices and `power_plant_count` (i32).
    /// Each plant (u32 and the occupant).
    /// `power_pole_count` and `pole_distress` (u32), then the `power_pole_count` poles.
    /// The bit words (u32) and the four bitmaps.
    /// `distressed_pole_count`, `byte_3a8` (u8), `strike_start_date` (i32), `needs_restart` and `needs_aging` (u8), `idle_state` (u32).
    /// Returns true.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(SAVE_VERSION);
        let d = self.department.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, d.as_ref());
        s.set_sint32(self.month_index());
        s.set_sint32(self.grid_production());
        s.set_sint32(self.grid_consumption());
        s.set_float32(self.shortfall_ratio());
        s.set_sint32(self.consumer_count());
        s.set_sint32(self.powered_consumer_count());
        s.set_sint32(self.unpowered_consumer_count());
        s.set_sint32(self.monthly_requirement());
        s.set_sint64(self.infrastructure_cost());
        s.set_sint32(self.monthly_production());
        s.set_sint32(self.monthly_consumption());
        s.set_sint32(self.monthly_import());
        s.set_sint32(self.monthly_export());
        s.set_sint32(self.monthly_demand());
        let g = self.powered_grid.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, g.as_ref());
        {
            let map_st = self.st.borrow();
            let map = &map_st.consumption_map;
            let outer = map.len().trunc::<i32>();
            let inner = map.first().map_or(0, std::vec::Vec::len).trunc::<u32>();
            s.set_uint32(outer.cast_unsigned());
            s.set_uint32(inner);
            let mut i: i32 = 0;
            while i != outer {
                for j in 0..inner {
                    s.set_sint16(map[i.wrap::<usize>()][j as usize]);
                }
                i += 1;
            }
        }
        for row in self.st.borrow().monthly_production_by_type.iter() {
            for v in row {
                s.set_sint32(*v);
            }
        }
        for v in self.st.borrow().annual_consumption_by_type.iter() {
            s.set_sint32(*v);
        }
        s.set_sint32(self.power_plant_count());
        for v in self.st.borrow().plant_count_by_type.iter() {
            s.set_sint32(*v);
        }
        for n in self.power_plants.borrow().iter() {
            s.set_uint32(n.state);
            ::av_lib::load_save::write_serializable_rc(s, n.occupant.as_ref());
        }
        s.set_uint32(self.power_pole_count());
        s.set_uint32(self.distressed_pole_count());
        {
            let poles = self.power_poles.borrow();
            for i in 0..self.power_pole_count() {
                let p = &poles[i as usize];
                ::av_lib::load_save::write_serializable_rc(s, p.as_ref());
            }
        }
        let words = self.bit_words();
        s.set_uint32(words);
        if words != 0 {
            let st = self.st.borrow();
            for bits in [&st.bits_328, &st.bits_330, &st.bits_348, &st.bits_340] {
                let b = bits.as_ref().expect("null bitmap with +0x338 != 0 (the original does not test it)");
                for i in 0..words {
                    s.set_uint32(b[i as usize]);
                }
            }
        }
        s.set_uint8(self.byte_350());
        s.set_uint8(self.byte_3a8());
        s.set_sint32(self.strike_start_date());
        s.set_uint8(self.needs_restart());
        s.set_uint8(self.needs_aging());
        s.set_uint32(self.idle_state());
        true
    }

    /// Reads the state back in the same order as it is written:
    /// `grids_ready` is set to true. A version (u16) above 6 returns false.
    /// For versions below 6, `shortfall_ratio` is read as i32 scaled by 0.01.
    /// The consumption map is resized and read.
    /// The plants are pushed to the end of the list.
    /// The pole vector is resized to `power_pole_count` and read.
    /// The four bitmaps are allocated again and read.
    /// `byte_3a8` is zeroed after being read. `idle_state` (u32) is read last. Returns true.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_state_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns the fixed class identifier 0x0990c005.
        return POWER_SIMULATOR_CLSID
    }
}

/// Os `if (p) { p->Release(); p = 0; }` do Shutdown.
fn release_take<T: ?Sized + Object>(slot: &RefCell<Option<Rc<T>>>) {
    let p = slot.borrow_mut().take();
    if let Some(p) = p {
        framework::refcount::release(&*p);
    }
}

impl PowerSimulatorInterface for PowerSimulator {
    /// Initializes the simulator once. Each cached service pointer (city, occupant manager, zone manager, demolition, neighbors simulator, budget simulator) is fetched only if still null and gets a reference added. The department budget is also referenced if found.
    /// On first initialization it applies tunables, adds the agent to simulator phases 6, 4 and 10, sets history queue length 2 for nine ids, subscribes to ten notifications, and zeroes the consumption map if its outer size differs from `CellCountX` x `CellCountZ`.
    /// Then it marks the grids ready. If they were not ready yet, it zeroes counters and flags, resets the bitmaps, creates the powered grid if null, zeroes the matrices, sets a state value to 4, and, without a department, creates the department budget with a name, maximum funding and line item 1.
    /// Returns true.
    fn init(&self) -> bool {
        STATIC_INITIALIZED.with(|c| {
            if !c.get() {
                c.set(true);
            }
        });
        if self.city.borrow().is_none() {
            let c = ctx().city();
            framework::refcount::add_ref(&*c);
            *self.city.borrow_mut() = Some(c);
        }
        if self.occupant_manager.borrow().is_none() {
            let om =
                self.city_ref().get_occupant_manager().expect("GetOccupantManager null (the original calls AddRef)");
            framework::refcount::add_ref(&*om);
            *self.occupant_manager.borrow_mut() = Some(om);
        }
        if self.zone_manager.borrow().is_none() {
            let zm = self.city_ref().get_zone_manager().expect("GetZoneManager null (the original calls AddRef)");
            framework::refcount::add_ref(&*zm);
            *self.zone_manager.borrow_mut() = Some(zm);
        }
        if self.demolition.borrow().is_none() {
            let d = ctx().demolition();
            framework::refcount::add_ref(&*d);
            *self.demolition.borrow_mut() = Some(d);
        }
        if self.neighbors_simulator.borrow().is_none() {
            let n = self
                .city_ref()
                .get_neighbors_simulator()
                .expect("GetNeighborsSimulator null (the original calls AddRef)");
            framework::refcount::add_ref(&*n);
            *self.neighbors_simulator.borrow_mut() = Some(n);
        }
        if self.budget_simulator.borrow().is_none() {
            let b =
                self.city_ref().get_budget_simulator().expect("GetBudgetSimulator null (the original calls AddRef)");
            framework::refcount::add_ref(&*b);
            *self.budget_simulator.borrow_mut() = Some(b);
        }
        let bs = self.budget_simulator.borrow().clone();
        if let Some(bs) = &bs
            && self.department.borrow().is_none()
        {
            let d = bs.get_department_budget(DEPARTMENT_ID.0);
            *self.department.borrow_mut() = d;
        }
        if !self.initialized() {
            self.set_initialized(true);
            self.read_simulator_tunable_values();
            let t = self.as_target();
            if let Some(sim) = ctx().try_simulator() {
                let name = EngineString::from_str("cSC4PowerSimulator");
                for phase in AGENT_PHASES {
                    sim.add_agent(t.as_ref(), phase, &name, 2);
                }
            }
            if let Some(hw) = ctx().try_history_warehouse() {
                for id in HISTORY_IDS {
                    hw.set_history_data_queue_length(id, 2);
                }
            }
            if let Some(ms2) = sl_ms2()
                && let Some(t) = &t
            {
                MESSAGES.add(&*ms2, t);
            }
            let city = self.city_ref();
            let x = city.cell_count_x().cast_unsigned();
            let z = city.cell_count_z().cast_unsigned();
            let mut map_st = self.st.borrow_mut();
            let map = &mut map_st.consumption_map;
            if x as usize != map.len() {
                map.resize_with(x as usize, Vec::new);
                for row in map.iter_mut() {
                    row.resize(z as usize, 0);
                    row[..z as usize].fill(0);
                }
            }
        }
        if self.grids_ready() {
            return true;
        }
        self.set_grids_ready(true);
        self.set_byte_350(0);
        self.set_needs_restart(0);
        self.set_needs_aging(0);
        self.set_dirty_rect_valid(0);
        self.init_mark_and_wire_bits();
        if self.powered_grid.borrow().is_none() {
            *self.powered_grid.borrow_mut() = Some(Self::new_grid(POWERED_GRID_ID));
        }
        self.st.borrow_mut().monthly_production_by_type = [[0; 10]; 12];
        self.st.borrow_mut().annual_consumption_by_type = [0; 10];
        self.set_idle_state(4);
        if self.department.borrow().is_some() {
            return true;
        }
        let bs = bs.expect("budget simulator (+0x30) is null (the original does not test it)");
        let d = bs.create_department_budget(DEPARTMENT_ID.0, DEPARTMENT_ID.1);
        let d = d.expect("CreateDepartmentBudget null (the original calls AddRef without testing)");
        *self.department.borrow_mut() = Some(d.clone());
        d.set_department_name(DEPARTMENT_NAME.0, DEPARTMENT_NAME.1);
        d.set_max_allowed_funding_percentage(&self.max_funding());
        let li = d.create_line_item(LINE_ITEM_ID, false).expect("CreateLineItem null (the original does not test)");
        li.set_name(LINE_ITEM_NAME.0, LINE_ITEM_NAME.1);
        true
    }

    /// Shuts the simulator down. If the grids are ready, it clears the ready flag, releases the city, occupant manager, demolition, zone manager, department and budget simulator, removes the ten notifications, and removes the agent from the city's simulator.
    /// Then, once, it releases the occupant of each plant and clears the plant list. Each pole has slot 6 set to false and is released, and the pole vector is cleared. Two counters are zeroed, the bitmaps are reset, the powered grid is shut down and released, the neighbors simulator is released, and the consumption map is emptied. Returns true.
    fn shutdown(&self) -> bool {
        if self.grids_ready() {
            self.set_grids_ready(false);
            release_take(&self.city);
            release_take(&self.occupant_manager);
            release_take(&self.demolition);
            release_take(&self.zone_manager);
            release_take(&self.department);
            release_take(&self.budget_simulator);
            if let Some(ms2) = sl_ms2()
                && let Some(t) = self.as_target()
            {
                MESSAGES.remove(&*ms2, &t);
            }
            if let Some(sim) = ctx().city().get_simulator() {
                sim.remove_agent_by_target(self.as_target().as_ref());
            }
        }
        if !self.initialized() {
            return true;
        }
        self.set_initialized(false);
        let plants = std::mem::take(&mut *self.power_plants.borrow_mut());
        for n in &plants {
            // the original's Release through the pointer (a null one crashes); the reference is the Rc's
            let _ = n.occupant.as_ref().expect("plant without an occupant (the original does not test it)");
        }
        drop(plants);
        let poles = std::mem::take(&mut *self.power_poles.borrow_mut());
        for p in &poles {
            let p = p.as_ref().expect("null pole in the vector +0x2f0 (the original does not test it)");
            p.break_all_connections_at_destination(false);
        }
        drop(poles);
        self.set_power_pole_count(0);
        self.set_distressed_pole_count(0);
        self.shutdown_mark_and_wire_bits();
        let g = self.powered_grid.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
            framework::refcount::release(&*g);
        }
        release_take(&self.neighbors_simulator);
        self.st.borrow_mut().consumption_map.clear();
        true
    }

    /// Converts a world position to a cell index by multiplying by the reciprocal of the cell width (X) or cell depth (Z) and truncating toward zero.
    fn position_to_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        let city = self.city_ref();
        *out_x = position_to_cell_axis(city.cell_width_x(), x);
        *out_z = position_to_cell_axis(city.cell_width_z(), z);
    }

    /// Converts a cell index to a world position by multiplying by the cell width (X) or cell depth (Z).
    fn cell_to_position(&self, cell_x: i32, cell_z: i32, out_x: &mut f32, out_z: &mut f32) {
        let city = self.city_ref();
        let x = cell_x.to_f32_lossy();
        *out_x = cell_to_position_axis(city.cell_width_x(), x);
        let z = cell_z.to_f32_lossy();
        *out_z = cell_to_position_axis(city.cell_width_z(), z);
    }

    /// Maps cell coordinates to standard city cell coordinates. This is currently an identity copy.
    fn cell_to_standard_city_cell(&self, x: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = x;
        *out_z = z;
    }

    /// Maps standard city cell coordinates back to cell coordinates. This is currently an identity copy.
    fn standard_city_cell_to_cell(&self, x: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = x;
        *out_z = z;
    }

    /// Returns the sum of the ten per-type annual consumption values.
    fn get_annual_consumption(&self) -> i32 {
        self.st.borrow().annual_consumption_by_type.iter().fold(0i32, |s, v| s.wrapping_add(*v))
    }
    /// Returns the annual consumption for one power type. An out-of-range type panics.
    fn get_annual_consumption_by_power_type(&self, power_type: i32) -> i32 {
        self.st.borrow().annual_consumption_by_type[power_type.wrap::<usize>()]
    }
    /// Returns the monthly requirement.
    fn get_monthly_requirement(&self) -> i32 {
        self.monthly_requirement()
    }
    /// Returns the monthly production.
    fn get_monthly_production(&self) -> i32 {
        self.monthly_production()
    }
    /// Returns the monthly import.
    fn get_monthly_import(&self) -> i32 {
        self.monthly_import()
    }
    /// Returns the monthly export.
    fn get_monthly_export(&self) -> i32 {
        self.monthly_export()
    }
    /// Returns the monthly demand.
    fn get_monthly_demand(&self) -> i32 {
        self.monthly_demand()
    }
    /// Returns the monthly consumption.
    fn get_monthly_consumption(&self) -> i32 {
        self.monthly_consumption()
    }
    /// Returns the monthly consumption for a cell, read as a signed short from the consumption map. Coordinates outside the map panic.
    fn get_monthly_consumption_at(&self, x: i32, z: i32) -> i32 {
        i32::from(self.st.borrow().consumption_map[x.wrap::<usize>()][z.wrap::<usize>()])
    }
    /// Copies the monthly consumption map into the output, because the interface passes it by value rather than by reference.
    fn get_monthly_consumption_map_ptr(&self, out_vecs: &mut Vec<Vec<i16>>) {
        *out_vecs = self.st.borrow().consumption_map.clone();
    }
    /// Returns whether the cell is powered, as 0 or 1, by querying the powered state with the same coordinates.
    fn get_supply_value(&self, x: i32, z: i32) -> i32 {
        i32::from(PowerSimulatorInterface::is_powered(self, x, z))
    }
    /// Returns the powered grid used for supply values, without adding a reference.
    fn get_supply_value_map_ptr(&self, out_sim_grid: &mut Option<Rc<dyn SimGridInterface<u8>>>) {
        *out_sim_grid = self.powered_grid.borrow().clone();
    }
    /// Returns the unpowered consumer count.
    fn get_unpowered_consumer_count(&self) -> i32 {
        self.unpowered_consumer_count()
    }
    /// Returns the powered consumer count.
    fn get_powered_consumer_count(&self) -> i32 {
        self.powered_consumer_count()
    }
    /// Returns the total power plant count.
    fn get_power_plant_count(&self) -> i32 {
        self.power_plant_count()
    }
    /// Returns the power plant count for one power source type; 0 for a type past the table.
    fn get_power_plant_count_by_type(&self, power_source_type: PowerSimulator_PowerSourceType) -> i32 {
        self.st.borrow().plant_count_by_type.get(power_source_type.0 as usize).copied().unwrap_or(0)
    }
    /// Returns each power plant in list order, adding a reference to each.
    fn get_power_plants(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        for occ in self.plant_occupants() {
            out_occupants.push(occ);
        }
    }
    /// Returns the power pole count.
    fn get_power_pole_count(&self) -> i32 {
        self.power_pole_count().cast_signed()
    }
    /// Returns the overworked power plant count.
    fn get_overworked_power_plant_count(&self) -> i32 {
        self.overworked_power_plant_count()
    }
    /// Returns the aged power plant count.
    fn get_aged_power_plant_count(&self) -> i32 {
        self.aged_power_plant_count()
    }
    /// Returns the distressed power plant count.
    fn get_distressed_power_plant_count(&self) -> i32 {
        self.distressed_power_plant_count()
    }
    /// Finds two plants. The first is the plant with the lowest local funding, considered only in the department and only if funding is below 2.0. The second is the plant with the highest ratio of age to the larger of failure and destruction values, considered only if it beats the running maximum, which starts at 0.
    /// Outputs the highest-ratio plant with its ratio as a whole percentage (truncated), and the lowest-funding plant. A reference is added to each. The output pointers are always provided.
    fn find_power_plants(
        &self,
        min_plant_out: &mut Option<Rc<dyn OccupantInterface>>,
        min_funding_out: &mut Percentage,
        max_plant_out: &mut Option<Rc<dyn OccupantInterface>>,
        max_percentage_out: &mut i32,
    ) {
        let plants = self.plant_occupants();
        if plants.is_empty() {
            return;
        }
        let budget =
            self.budget_simulator.borrow().clone().expect("budget simulator is null (the original does not test it)");
        let dept = self.department.borrow().clone().expect("department null (the original does not test)");
        let mut min_funding = 2.0f32;
        let mut max_ratio = 0.0f32;
        let mut min_plant: Option<Rc<dyn OccupantInterface>> = None;
        let mut max_plant: Option<Rc<dyn OccupantInterface>> = None;
        for occ in &plants {
            let holder = occ.as_property_holder();
            let mut item = budget_item();
            if budget.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_POWER, &mut item) {
                let inside = dept.is_locally_funded_object_in_department(holder.as_ref(), BUDGET_PURPOSE_POWER);
                if (min_funding > item.local_funding) & inside {
                    if !min_plant.as_ref().is_some_and(|p| same_object(p, occ)) {
                        min_plant = Some(occ.clone());
                    }
                    min_funding = item.local_funding;
                }
            }
            let h = holder.expect("AsPropertyHolder null (the original does not test)");
            let (mut age, mut distress, mut destroy) = (0.0f32, 99.0f32, 99.0f32);
            prop_f32(&*h, PROP_PLANT_AGE, &mut age);
            prop_f32(&*h, PROP_PLANT_DISTRESS_AGE, &mut distress);
            prop_f32(&*h, PROP_PLANT_DESTROY_AGE, &mut destroy);
            // Pick the larger of the two: the first is used only when it is greater, so a NaN gives
            // the second.
            let m = if distress > destroy { distress } else { destroy };
            let ratio = age / m;
            if ratio > max_ratio {
                if !max_plant.as_ref().is_some_and(|p| same_object(p, occ)) {
                    max_plant = Some(occ.clone());
                }
                max_ratio = ratio;
            }
        }
        if let Some(p) = max_plant {
            *max_plant_out = Some(p);
            *max_percentage_out = cvtt32(max_ratio * 100.0);
        }
        if let Some(p) = min_plant {
            *min_plant_out = Some(p);
            *min_funding_out = Percentage(min_funding);
        }
    }
    /// Reports whether an occupant is powered. It looks up the occupant's lot through the lot manager. Without a lot it returns false. Otherwise it returns true if the lot has power, or if it does not need power.
    fn is_occupant_powered(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_occupant_lot(occupant) else { return false };
        if lot.get_has_power() {
            return true;
        }
        !lot.get_needs_power()
    }
    /// Reads the occupant's power consumed value (property 0x27812854) into the output as an unsigned integer. Returns false if the property is missing.
    fn get_occupant_power_consumed(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_occupant_power_consumed: &mut u32,
    ) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let Some(p) = holder.get_property(PROP_POWER_CONSUMED) else { return false };
        *out_occupant_power_consumed = p.get_property_value().as_uint32_2();
        true
    }
    /// Reads the occupant's power produced. Returns false if property 0x27812852 is missing. Otherwise it sets the current produced value as the first output and sets the second output to zero. If property 0x08d9763d is present, the second output becomes that property's signed value.
    fn get_occupant_power_produced(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_power_produced: &mut u32,
        out_power_produced_signed: &mut u32,
    ) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        if holder.get_property(PROP_POWER_PRODUCED).is_none() {
            return false;
        }
        *out_power_produced = self.get_current_power_produced(Some(occ));
        *out_power_produced_signed = 0;
        if let Some(p) = holder.get_property(PROP_CURRENT_POWER_PRODUCED) {
            *out_power_produced_signed = p.get_property_value().as_sint32_2().cast_unsigned();
        }
        true
    }
    /// Reads the holder's max-power-produced property through the property getter.
    fn get_occupant_max_power_produced(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_occupant_max_power_produced: &mut u32,
    ) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        prop_u32(&*holder, PROP_POWER_PRODUCED, out_occupant_max_power_produced)
    }
    /// Returns the powered grid from the simulator's stored grid field.
    fn get_powered_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.powered_grid.borrow().clone()
    }
    /// Mutable-access variant of the powered grid accessor; returns the same stored grid.
    fn get_powered_grid_mut(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.powered_grid.borrow().clone()
    }
    /// Checks the powered-flag bitmap for the cell at (x, z), using the grid's X cell count as the row stride.
    fn is_powered(&self, x: i32, z: i32) -> bool {
        let pitch = self.city_ref().cell_count_x();
        ::av_lib::su_bitmaps::bit1_pixel_test(&self.bits_348(), pitch, x, z)
    }
    /// Checks the wired-flag bitmap for the cell at (x, z), using the grid's X cell count as the row stride.
    fn is_wired(&self, x: i32, z: i32) -> bool {
        let pitch = self.city_ref().cell_count_x();
        ::av_lib::su_bitmaps::bit1_pixel_test(&self.bits_330(), pitch, x, z)
    }
    /// Strikes are not implemented, so this always reports that no strike is in progress.
    fn is_on_strike(&self) -> bool {
        false
    }
    /// Strike chance is always zero.
    fn get_chance_of_strike(&self) -> f32 {
        0.0
    }
    /// Strikes cannot begin, so this always returns false.
    fn begin_strike(&self) -> bool {
        false
    }
    /// Strikes cannot end, so this always returns false.
    fn end_strike(&self) -> bool {
        false
    }
    /// Returns the strike start date stored in the simulator state.
    fn get_strike_start_date(&self) -> i32 {
        self.strike_start_date()
    }
    /// Returns -1 when no strike has started. Otherwise returns the simulation time elapsed since the strike start, read from the city's simulator clock.
    fn get_strike_length(&self) -> i32 {
        let start = self.strike_start_date();
        if start == 0 {
            return -1;
        }
        let sim = self.city_ref().get_simulator().expect("GetSimulator null (the original does not test)");
        sim.get_sim_time().wrapping_sub(start)
    }
    /// Returns 0 when there is no occupant. Otherwise, if the budget simulator item is present, the efficiency is the budget-derived funding output scaled by 0.01. Without that item it is 0. The result is then multiplied by the plant's current condition percent.
    fn get_current_plant_efficiency_percent(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        let Some(occ) = occupant else { return 0.0 };
        let budget = ctx().budget_sim();
        let holder = occ.as_property_holder();
        let mut item = budget_item();
        let eff = if budget.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_POWER, &mut item) {
            curve_output(&self.st.borrow().curve_408, item.local_funding * 100.0) * 0.01
        } else {
            0.0
        };
        PowerSimulatorInterface::get_current_plant_condition_percent(self, Some(occ)) * eff
    }
    /// Returns 0 when there is no occupant or the response curve property is missing. Otherwise evaluates the property's response curve, assembled from its stored data, at the plant's age.
    fn get_current_plant_condition_percent(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> f32 {
        let Some(occ) = occupant else { return 0.0 };
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original does not test)");
        let Some(prop) = holder.get_property(PROP_PLANT_CONDITION_CURVE) else { return 0.0 };
        let mut curve = ResponseCurve::new();
        curve.set_response_curve_data_from_property(Some(&*prop));
        let mut age = 0.0f32;
        prop_f32(&*holder, PROP_PLANT_AGE, &mut age);
        curve_output(&curve, age)
    }
    /// Returns the strike efficiency percentage stored in the simulator state.
    fn get_strike_efficiency_percent(&self) -> Percentage {
        self.strike_efficiency()
    }
    /// Returns the funding percentage reported by the holder's department budget.
    fn get_funding_percent(&self) -> Percentage {
        self.department.borrow().clone().expect("department null (the original does not test)").get_funding_percentage()
    }
    /// Writes the monthly generation cost of the budget simulator item, read from the item's cost field.
    fn get_monthly_power_generation_cost(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_cost: &mut i64,
    ) -> bool {
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder();
        let mut item = budget_item();
        let budget = ctx().budget_sim();
        if !budget.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_POWER, &mut item) {
            return false;
        }
        *out_cost = item.cost;
        true
    }
    /// Writes the plant's local funding percentage, read from the occupant item.
    fn get_power_plant_funding_percentage(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        out_percentage: &mut Percentage,
    ) -> bool {
        let budget = ctx().budget_sim();
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder();
        let mut item = budget_item();
        if !budget.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_POWER, &mut item) {
            return false;
        }
        *out_percentage = Percentage(item.local_funding);
        true
    }
    /// Sets the plant's funding percentage by applying it to the occupant's department budget as the local funding percentage for the budget simulator item.
    fn set_power_plant_funding_percentage(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        percentage: &Percentage,
    ) -> bool {
        let budget = ctx().budget_sim();
        let occ = occupant.expect("occupant null (the original does not test)");
        let holder = occ.as_property_holder();
        let mut item = budget_item();
        if !budget.get_budget_item_for_purpose(holder.as_ref(), BUDGET_PURPOSE_POWER, &mut item) {
            return false;
        }
        let Some(dept) = budget.get_department_budget(item.department_id) else { return false };
        dept.set_local_funding_percent(holder.as_ref(), percentage, BUDGET_PURPOSE_POWER);
        true
    }
}

#[cfg(test)]
mod tests_bounds {
    use super::*;

    /// A rectangle reaching past the last row of a 64x64 bitmap does the rows there are.
    #[test]
    fn rectangles_past_the_map_edge_do_not_panic() {
        for (left, right) in [(60, 63), (0, 63)] {
            let r = Rect { left, top: 62, right, bottom: 70 };
            let mut bits = vec![0u32; 128];
            bit1_rect_set(&mut bits, 64, &r);
            assert!(bits[127] != 0);
            assert!(bit1_rect_test_any(&bits, 64, &r));
            let mut dst = vec![0u32; 128];
            bit1_rect_or(&mut dst, &bits, 64, &r);
            assert!(dst[127] != 0);
            bit1_rect_clear(&mut bits, 64, &r);
            assert!(bits.iter().all(|&w| w == 0));
            assert!(!bit1_rect_test_any(&bits, 64, &r));
        }
    }

    #[test]
    fn plant_types_past_the_tables_are_ignored() {
        let sim = PowerSimulator::new();
        sim.fd0_add(11, 10, 5);
        sim.fd0_add(0, -1, 5);
        assert!(sim.st.borrow().monthly_production_by_type.iter().flatten().all(|&v| v == 0));
        assert_eq!(
            PowerSimulatorInterface::get_power_plant_count_by_type(&*sim, PowerSimulator_PowerSourceType(10)),
            0
        );
    }
}

#[cfg(test)]
mod tests_aging;
#[cfg(test)]
mod tests_cycle;
#[cfg(test)]
mod tests_monthly;
#[cfg(test)]
mod tests_occupants;
#[cfg(test)]
mod tests_rectangular;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_shortage;
#[cfg(test)]
mod tests_support;
