//! A coarse grid over the city, one cell per 16 m by default, holding temperature (u8), sea-moderation flags, the moisture map (u8) and its random variation (u8).
//! The weekly agent recomputes the temperature of a few cells in a random-iterator order, then the whole moisture map: terrain altitudes blurred with a [1 2 1] filter, the curvature decides where the moisture rises, and a [1 4 6 4 1] filter smooths the result.
//! Fields are named after their byte offset (`f88` sits at 0x88).
//! Also here: the serialization helpers for the rects and grids this class saves.

use ::av_lib::load_save_help::{LoadError, read_bounded_count};
use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::RandomIterator;
use av_iface::*;
use framework::message2::{
    Message2, MessageRef, MessageServer2Ext, MessageServer2Interface, MessageTarget2Interface, StandardMessage,
    TargetRef,
};
use framework::random::Random;

/// Class ID under which this simulator is registered with COM: 0x2990c1bc.
pub const CLSID_WEATHER_SIMULATOR: u32 = 0x2990_c1bc;
/// The message Init registers and Shutdown removes (651370177).
pub const MSG_26D31EC1: u32 = <msg::CityPostInit as MessageId>::ID;
/// Posted by `DoWeeklySimulation` when the temperature iterator wraps (1729537254).
pub const MSG_TEMPERATURE_CYCLE: u32 = <msg::TemperatureCycle as MessageId>::ID;
/// Posted at the end of `SimulateMoisture` (162977166).
pub const MSG_MOISTURE_UPDATED: u32 = <msg::MoistureUpdated as MessageId>::ID;
/// Key of the tunables exemplar, a 12-byte key.
pub const TUNABLES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x7a4a_8458, instance_id: 0x1a2f_db6b };
/// The IID `GetResource` is asked for (-1524539147).
pub const IID_ISC_RES_EXEMPLAR_RM: u32 = 0xa521_60f5;

/// Interface ID of MessageTarget2Interface, answered by the interface lookup.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID of MessageTarget, answered by the interface lookup.
pub const IID_IGZ_MESSAGE_TARGET: u32 = 0xe98b_2f57;
/// Daily message: `GetData1` carries the date, and the month's wind is interpolated by day.
pub const MSG_6695_6814: u32 = <msg::Daily as MessageId>::ID;
/// `DoMessage`: `DoWeeklySimulation` (1721067541).
pub const MSG_6695_6815: u32 = <msg::Weekly as MessageId>::ID;
/// `DoMessage`: DoMonthlySimulation(GetData3) (1721067542).
pub const MSG_6695_6816: u32 = <msg::GraphsView as MessageId>::ID;
/// Posted by `DoMonthlySimulation` when the season changes (0x6716a4e5; data2 = the season).
pub const MSG_SEASON_CHANGED: u32 = <msg::SeasonChanged as MessageId>::ID;
/// The message types subscribed together, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::CityPostInit];

use framework::x86::cvttss2si64 as cvtt64;

/// `std::__less<std::pair<int, std::pair<float, float>>>`: lexicographic, as libc++.
fn pair_less(a: &(i32, f32, f32), b: &(i32, f32, f32)) -> bool {
    if a.0 < b.0 {
        return true;
    }
    if b.0 < a.0 {
        return false;
    }
    if a.1 < b.1 {
        return true;
    }
    if b.1 < a.1 {
        return false;
    }
    a.2 < b.2
}

/// Largest visited-flag array `make_water_area_list` will allocate.
const MAX_WATER_GRID_CELLS: usize = 1 << 22;

/// Largest cell count per axis accepted from a save.
const MAX_CELL_COUNT: i32 = 1024;

/// Builds the water rects of at least min(a3, a4) by max(a3, a4) cells. A cell is water when the sea level is >= the altitude at (x * a7, z * a8).
/// Scans column by column (z), then x: a free water cell starts a run along x; the run grows along z while each next column still holds a run of at least the minimum, narrowed to its first water stretch. Each rect (x0, z0, x1, z1, ends exclusive) is marked visited and pushed.
/// `a9`, when given, replaces the start and end (left, top, right, bottom).
/// Returns true when the list is not empty.
/// Visited flags use one square array, all cleared at the start, as wide as the larger of 256 cells and the cell counts, so a city wider than 256 cells is searched whole.
#[allow(clippy::too_many_arguments)]
pub fn make_water_area_list(
    terrain: &dyn TerrainInterface,
    out: &mut Vec<IntRect>,
    min_size: u32,
    max_size: u32,
    count_x: u32,
    count_z: u32,
    cell_width_x: u32,
    cell_width_z: u32,
    bounds: Option<&IntRect>,
) -> bool {
    let run_min = if max_size < min_size { max_size } else { min_size };
    let run_max = if min_size < max_size { max_size } else { min_size };
    let (x_end, z_end, x_start, z_start) = match bounds {
        None => (
            count_x.wrapping_add(1).wrapping_sub(run_min),
            1u32.wrapping_sub(run_min).wrapping_add(count_z),
            0u32,
            0u32,
        ),
        Some(r) => (r.right.cast_unsigned(), r.bottom.cast_unsigned(), r.left.cast_unsigned(), r.top.cast_unsigned()),
    };
    let sea = terrain.get_sea_level();
    out.clear();
    let stride = count_x.max(count_z).max(255) as usize + 1;
    // A corrupt cell count must not request an enormous visited-flag array.
    let Some(cells) = stride.checked_mul(stride).filter(|&n| n <= MAX_WATER_GRID_CELLS) else {
        return false;
    };
    let mut grid = vec![0u8; cells];
    let g = |x: u32, z: u32| x as usize * stride + z as usize;
    let z_span = z_end.wrapping_sub(z_start);
    if z_end > z_start {
        let mut z_scan = z_start;
        let mut rect_count = 0u32;
        loop {
            let z_cur = z_scan;
            let z_pos = z_cur.wrapping_mul(cell_width_z).to_f32_lossy();
            let col_z = z_scan;
            let mut xi = x_start;
            while xi < x_end {
                if grid[g(xi, col_z)] == 0
                    && sea >= terrain.get_altitude(xi.wrapping_mul(cell_width_x).to_f32_lossy(), z_pos)
                {
                    let mut run_end = xi;
                    while run_end < count_x && grid[g(run_end, col_z)] == 0 {
                        let alt = terrain.get_altitude(run_end.wrapping_mul(cell_width_x).to_f32_lossy(), z_pos);
                        if !(sea >= alt) {
                            break;
                        }
                        run_end += 1;
                    }
                    if run_end.wrapping_sub(xi) >= run_min {
                        let mut run_x0;
                        let mut run_z_end;
                        if col_z < count_z {
                            run_x0 = xi;
                            let mut run_z = col_z;
                            run_z_end = count_z;
                            loop {
                                let cur_z = run_z;
                                let (first_end, next_z);
                                if run_x0 < run_end {
                                    let fz = cur_z.wrapping_mul(cell_width_z).to_f32_lossy();
                                    let mut px = cell_width_x.wrapping_mul(run_x0);
                                    let mut xs = run_x0;
                                    let mut in_run = false;
                                    let mut xk = run_x0;
                                    loop {
                                        let alt = terrain.get_altitude(px.to_f32_lossy(), fz);
                                        if !(sea >= alt) || grid[g(xk, run_z)] != 0 {
                                            if in_run {
                                                first_end = run_end;
                                                run_end = xk;
                                                break;
                                            }
                                            xs += 1;
                                        } else {
                                            in_run = true;
                                        }
                                        xk += 1;
                                        px = px.wrapping_add(cell_width_x);
                                        if xk < run_end {
                                            continue;
                                        }
                                        first_end = run_end;
                                        break;
                                    }
                                    next_z = run_x0;
                                    run_x0 = xs;
                                } else {
                                    first_end = run_end;
                                    next_z = run_x0;
                                }
                                let wz_end = run_end.wrapping_sub(run_x0);
                                if wz_end < run_min {
                                    run_end = first_end;
                                    run_x0 = next_z;
                                    run_z_end = cur_z;
                                }
                                run_z += 1;
                                if run_z >= count_z || wz_end < run_min {
                                    break;
                                }
                            }
                        } else {
                            run_x0 = xi;
                            run_z_end = count_z;
                        }
                        let rect_z1 = run_end.wrapping_sub(run_x0);
                        let rect_x1 = run_z_end.wrapping_sub(col_z);
                        let k = if rect_x1 < rect_z1 { rect_x1 } else { rect_z1 };
                        let m = if rect_z1 >= rect_x1 { rect_z1 } else { rect_x1 };
                        if k >= run_min && m >= run_max {
                            if run_end > run_x0 {
                                // memset(&grid[row][v24], 1, v42 + ~v24 + 1ul) when v24 < v42.
                                let n = run_z_end.wrapping_add(!z_scan) as usize + 1;
                                for j in 0..rect_z1 {
                                    if z_scan < run_z_end {
                                        let at = g(run_x0 + j, z_scan);
                                        grid[at..at + n].fill(1);
                                    }
                                }
                            }
                            out.push(IntRect {
                                left: run_x0.cast_signed(),
                                top: z_cur.cast_signed(),
                                right: run_end.cast_signed(),
                                bottom: run_z_end.cast_signed(),
                            });
                        }
                    }
                }
                xi += 1;
            }
            z_scan = col_z + 1;
            rect_count += 1;
            if z_span == rect_count {
                break;
            }
        }
    }
    !out.is_empty()
}

use framework::x86::cvttss2si as cvtt;

/// The original's rounding: `bits(f + 12582912.0f)` (round to nearest even for |f| < 2^22).
fn magic_bits(f: f32) -> i32 {
    (f + 12_582_912.0f32).to_bits().cast_signed()
}

// Serialization helpers for rects and grids.

/// Reads a rect as four signed 32-bit integers, one per field, in order.
pub fn read_rz_rect(s: &dyn IStream, r: &mut IntRect) {
    s.get_sint32(&mut r.left);
    s.get_sint32(&mut r.top);
    s.get_sint32(&mut r.right);
    s.get_sint32(&mut r.bottom);
}

/// Reads a grid: row and column counts as unsigned 32-bit values, then one byte per cell in row order, each turned into a cell by `cell`.
/// A count above [`MAX_VECTOR_COUNT`](::av_lib::load_save_help::MAX_VECTOR_COUNT) leaves the grid unchanged and returns false.
/// Otherwise the contents are replaced, rows and cells growing only as bytes arrive. The first failed read ends the grid there and returns false.
fn read_byte_grid<T>(s: &dyn IStream, v: &mut Vec<Vec<T>>, cell: impl Fn(u8) -> T) -> bool {
    const LIMIT: u32 = ::av_lib::load_save_help::MAX_VECTOR_COUNT;
    let mut rows = 0u32;
    let mut cols = 0u32;
    if !(s.get_uint32(&mut rows) && s.get_uint32(&mut cols)) || rows > LIMIT || cols > LIMIT {
        return false;
    }
    let (rows, cols) = (rows as usize, cols as usize);
    v.truncate(rows);
    for r in 0..rows {
        if r == v.len() {
            v.push(Vec::new());
        }
        let row = &mut v[r];
        row.truncate(cols);
        for c in 0..cols {
            let mut b = 0u8;
            if !s.get_uint8(&mut b) {
                row.truncate(c);
                v.truncate(r + 1);
                return false;
            }
            match row.get_mut(c) {
                Some(slot) => *slot = cell(b),
                None => row.push(cell(b)),
            }
        }
    }
    true
}

/// Reads a grid of bits, one byte per bit, where any nonzero byte sets the bit. Counts, limit and failure are those of the byte grid reader.
pub fn read_vec_vec_bool(s: &dyn IStream, v: &mut Vec<Vec<bool>>) -> bool {
    read_byte_grid(s, v, |b| b != 0)
}

/// Writes the row count, then the size of row 0 (0 when empty), then one byte per bit for each cell in row order.
/// For square grids (all vanilla cities) `cols == rows` so the output is byte-identical to the original; using `cols`
/// also preserves rectangular giant-city grids (e.g. 1024x768) so `read_vec_vec_bool` reloads them cleanly.
/// A bit past a row's size is written as 0.
pub fn write_vec_vec_bool(s: &dyn OStream, v: &[Vec<bool>]) {
    let rows = v.len().trunc::<u32>();
    let cols = if v.is_empty() { 0 } else { v[0].len().trunc::<u32>() };
    s.set_uint32(rows);
    s.set_uint32(cols);
    for row in v {
        for c in 0..cols as usize {
            s.set_uint8(u8::from(row.get(c).copied().unwrap_or(false)));
        }
    }
}

/// Reads a grid of bytes: row and column counts, then one byte per cell. A refused count or a failed read returns false.
pub fn read_vec_vec_u8(s: &dyn IStream, v: &mut Vec<Vec<u8>>) -> bool {
    read_byte_grid(s, v, |b| b)
}

/// Writes the row count, then the size of row 0 (0 when empty), then one byte per cell in row order.
/// Uses `cols` (identical to `rows` for all square vanilla grids) so rectangular giant-city grids round-trip cleanly.
/// A byte past a row's end is written as 0.
pub fn write_vec_vec_u8(s: &dyn OStream, v: &[Vec<u8>]) {
    let rows = v.len().trunc::<u32>();
    let cols = if v.is_empty() { 0 } else { v[0].len().trunc::<u32>() };
    s.set_uint32(rows);
    s.set_uint32(cols);
    for row in v {
        for c in 0..cols as usize {
            s.set_uint8(row.get(c).copied().unwrap_or(0));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// WeatherSimulator
// ---------------------------------------------------------------------------------------------

/// `SL::spMS2`: the framework's server or a wrapped trait object.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

// cSCPropertyHelp::GetPropertyValue (Lib), inline as in flammability_simulator: GetProperty,
// then the variant's getter; no property gives false and leaves the output alone.

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_i32;

use av_iface::get_property_value as prop_u32;
use framework::cast::*;

/// Whether a moisture cell takes its moisture from its exposure to the wind: the smoothed ground curves down along
/// X or Z (a negative second difference), and the cell itself stands above the smoothed ground around it.
fn takes_wind_exposure(curvature_x: f32, curvature_z: f32, altitude: f32, smoothed_altitude: f32) -> bool {
    (0.0f32 > curvature_z || 0.0f32 > curvature_x) && altitude > smoothed_altitude
}

/// Mirrors the edges of a padded buffer whose data sits at b[1..=n]: b[0] = b[2] and b[1] is kept on the head, and b[n+1] = b[n-1] on the tail.
/// Called with the row count.
// `b[1] = b[1]` keeps the original's head layout (and its bounds check).
#[allow(clippy::self_assignment)]
fn mirror_edges_f32(b: &mut [f32], n: u32) {
    b[0] = b[2];
    b[1] = b[1];
    b[n.wrapping_add(1) as usize] = b[n.wrapping_sub(1) as usize];
}

/// Mirrors the edges of a padded buffer whose data sits at b[2..n+2]: b[0] = b[4], b[1] = b[3], b[2] = b[2] on the head, and b[n+2] = b[n], b[n+3] = b[n-1] on the tail.
// `b[2] = b[2]` keeps the original's head layout (and its bounds check).
#[allow(clippy::self_assignment)]
fn mirror_edges_u8(b: &mut [u8], n: u32) {
    b[0] = b[4];
    b[1] = b[3];
    b[2] = b[2];
    b[n.wrapping_add(2) as usize] = b[n as usize];
    b[n.wrapping_add(3) as usize] = b[n.wrapping_sub(1) as usize];
}

/// The [1 4 6 4 1] filter of `SimulateMoisture`: `(b0 + b4 + (b1 + b3) * 4 + (b2 * 3) * 2 + 8) >> 4`.
fn blur5(b: &[u8], i: usize) -> u8 {
    let s0 = u32::from(b[i]) + u32::from(b[i + 4]);
    let s1 = u32::from(b[i + 1]) + u32::from(b[i + 3]);
    let s2 = u32::from(b[i + 2]) * 3;
    (s0.wrapping_add(s1.wrapping_mul(4)).wrapping_add(s2.wrapping_mul(2)).wrapping_add(8) >> 4).trunc::<u8>()
}

/// Plain-data core of [`WeatherSimulator`]: every field is owned data with no `Cell`, `RefCell` or COM pointer,
/// so the whole struct is `Send + Sync`. The shell keeps it behind one `RefCell`.
pub struct WeatherState {
    /// The initialized flag, set once Init has run.
    pub initialized: bool,
    /// Set when the grids were read from a save, so Init keeps them. Also records whether
    /// `DoPostCityInit` has run.
    pub grids_from_save: u8,
    pub post_city_init_done: u8,
    /// Written only by the constructor.
    pub field_40: u64,
    /// The cell counts along X and Z.
    pub cell_count_x_value: i32,
    pub cell_count_z_value: i32,
    /// The cell widths (16 m), and their inverses.
    pub cell_width_x_value: f32,
    pub cell_width_z_value: f32,
    pub inv_cell_width_x: f32,
    pub inv_cell_width_z: f32,
    /// The city size along X and Z, in metres.
    pub city_size_x: f32,
    pub city_size_z: f32,
    /// The number of city cells per weather cell along X and Z.
    pub city_cells_per_cell_x: i32,
    pub city_cells_per_cell_z: i32,
    /// The number of weeks per temperature cycle. Cells per week is the cell count divided by this.
    pub weeks_per_cycle: i32,
    pub weeks_per_cycle_2: i32,
    /// The radius that `WriteTemperatureValue` averages over. A value of zero or less means one cell.
    pub temperature_radius: i32,
    pub current_season: i32,
    /// The sea temperature, the three ambient temperature parameters.
    pub sea_temperature: f32,
    pub temperature_param_8c: f32,
    pub temperature_param_90: f32,
    pub ambient_temperature: f32,
    /// The temperature map, with rows along X and columns along Z.
    pub temperature_map: Vec<Vec<u8>>,
    /// The sea moderation flags.
    pub sea_moderation_flags: Vec<Vec<bool>>,
    /// The water rectangles.
    pub water_rects: Vec<IntRect>,
    /// The random iterator over the temperature cells. Its last field is set to 1 by the
    /// constructor.
    pub temperature_iterator: RandomIterator,
    /// The cells per week, the sea moderation radius, the sea moderation factor, the altitude
    /// factor, and the wind factor.
    pub cells_per_week: i32,
    pub sea_moderation_radius: i32,
    pub sea_moderation_factor: f32,
    pub altitude_factor: f32,
    pub wind_factor: f32,
    /// The moisture variation.
    pub moisture_variation: Vec<Vec<u8>>,
    /// The current humidity. Unlike the original game, the constructor leaves it uninitialized; Init
    /// sets it, and it is 0 here.
    pub current_humidity: f32,
    pub base_humidity: f32,
    pub humidity_param_170: f32,
    pub humidity_param_174: f32,
    /// The moisture slope factor, the tunable multiplied by 255.
    pub moisture_slope_factor: f32,
    pub moisture_param_17c: f32,
    pub curvature_threshold: f32,
    pub value_184: u32,
    pub value_188: u32,
    pub season_wind_speed: f32,
    /// The wind direction as a two-dimensional vector (x, z).
    pub season_wind_dir_x: f32,
    pub season_wind_dir_z: f32,
    /// The wind speed, and the wind direction as a two-dimensional vector.
    pub wind_speed: f32,
    pub wind_dir_x: f32,
    pub wind_dir_z: f32,
    pub prev_wind_speed: f32,
    /// A two-dimensional vector.
    pub prev_wind_dir_x: f32,
    pub prev_wind_dir_z: f32,
    pub next_wind_speed: f32,
    /// A two-dimensional vector.
    pub next_wind_dir_x: f32,
    pub next_wind_dir_z: f32,
    /// The random number generator.
    pub random: Random,
    pub wind_month: u32,
    pub wind_turn_factor: f32,
}

impl WeatherState {
    /// The state a freshly constructed simulator starts with.
    pub fn new() -> Self {
        Self {
            initialized: false,
            grids_from_save: 0,
            post_city_init_done: 0,
            field_40: 0,
            cell_count_x_value: 0,
            cell_count_z_value: 0,
            cell_width_x_value: 0.0,
            cell_width_z_value: 0.0,
            inv_cell_width_x: 0.0,
            inv_cell_width_z: 0.0,
            city_size_x: 0.0,
            city_size_z: 0.0,
            city_cells_per_cell_x: 1,
            city_cells_per_cell_z: 1,
            weeks_per_cycle: 8,
            weeks_per_cycle_2: 8,
            temperature_radius: 1,
            current_season: -1,
            sea_temperature: f32::from_bits(0x41c0_0000),
            temperature_param_8c: f32::from_bits(0x3f00_0000),
            temperature_param_90: f32::from_bits(1_056_964_608),
            ambient_temperature: f32::from_bits(1_101_004_800),
            temperature_map: Vec::new(),
            sea_moderation_flags: Vec::new(),
            water_rects: Vec::new(),
            temperature_iterator: RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..Default::default() },
            cells_per_week: 1,
            sea_moderation_radius: 6,
            sea_moderation_factor: f32::from_bits(1_064_514_355),
            altitude_factor: f32::from_bits(996_499_522),
            wind_factor: f32::from_bits(1_048_576_000),
            moisture_variation: Vec::new(),
            current_humidity: 0.0,
            base_humidity: 0.5,
            humidity_param_170: 0.5,
            humidity_param_174: 0.4,
            moisture_slope_factor: 128.0,
            moisture_param_17c: f32::from_bits(1_039_516_303),
            curvature_threshold: f32::from_bits(1_082_130_432),
            value_184: 64,
            value_188: 15,
            season_wind_speed: f32::from_bits(1_077_936_128),
            season_wind_dir_x: f32::from_bits(0),
            season_wind_dir_z: f32::from_bits(1_065_353_216),
            wind_speed: f32::from_bits(1_077_936_128),
            wind_dir_x: f32::from_bits(1_065_353_216),
            wind_dir_z: f32::from_bits(0),
            prev_wind_speed: f32::from_bits(1_077_936_128),
            prev_wind_dir_x: f32::from_bits(1_065_353_216),
            prev_wind_dir_z: 0.0,
            next_wind_speed: 3.0,
            next_wind_dir_x: 1.0,
            next_wind_dir_z: 0.0,
            random: Random::new(0xffff_ffff),
            wind_month: 0xffff_ffff,
            wind_turn_factor: f32::from_bits(0x3e80_0000),
        }
    }
}

/// WeatherSimulator. Mutable state in `Cell`/`RefCell` (the interfaces take `&self`).
pub struct WeatherSimulator {
    /// Self handle: `target`, `post_message_server_message`, `simulate_moisture` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<Self>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The city, held as a reference that Init takes.
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The simulator.
    pub simulator: RefCell<Option<Rc<dyn SimulatorInterface>>>,
    /// The terrain service.
    pub terrain_service: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The moisture map. `GetMoistureValueMapPtr` hands out this vector.
    pub moisture_map: Rc<RefCell<Vec<Vec<u8>>>>,
    /// Plain-data simulation state (`Send + Sync`); the single interior-mutability cell for it.
    pub st: RefCell<WeatherState>,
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

impl WeatherSimulator {
    state_accessors! {
        initialized, set_initialized: bool;
        grids_from_save, set_grids_from_save: u8;
        post_city_init_done, set_post_city_init_done: u8;
        cell_count_x_value, set_cell_count_x_value: i32;
        cell_count_z_value, set_cell_count_z_value: i32;
        cell_width_x_value, set_cell_width_x_value: f32;
        cell_width_z_value, set_cell_width_z_value: f32;
        inv_cell_width_x, set_inv_cell_width_x: f32;
        inv_cell_width_z, set_inv_cell_width_z: f32;
        city_size_x, set_city_size_x: f32;
        city_size_z, set_city_size_z: f32;
        city_cells_per_cell_x, set_city_cells_per_cell_x: i32;
        city_cells_per_cell_z, set_city_cells_per_cell_z: i32;
        weeks_per_cycle, set_weeks_per_cycle: i32;
        weeks_per_cycle_2, set_weeks_per_cycle_2: i32;
        temperature_radius, set_temperature_radius: i32;
        current_season, set_current_season: i32;
        sea_temperature, set_sea_temperature: f32;
        temperature_param_8c, set_temperature_param_8c: f32;
        temperature_param_90, set_temperature_param_90: f32;
        ambient_temperature, set_ambient_temperature: f32;
        cells_per_week, set_cells_per_week: i32;
        sea_moderation_radius, set_sea_moderation_radius: i32;
        sea_moderation_factor, set_sea_moderation_factor: f32;
        altitude_factor, set_altitude_factor: f32;
        wind_factor, set_wind_factor: f32;
        current_humidity, set_current_humidity: f32;
        base_humidity, set_base_humidity: f32;
        humidity_param_170, set_humidity_param_170: f32;
        humidity_param_174, set_humidity_param_174: f32;
        moisture_slope_factor, set_moisture_slope_factor: f32;
        moisture_param_17c, set_moisture_param_17c: f32;
        curvature_threshold, set_curvature_threshold: f32;
        value_184, set_value_184: u32;
        value_188, set_value_188: u32;
        season_wind_speed, set_season_wind_speed: f32;
        season_wind_dir_x, set_season_wind_dir_x: f32;
        season_wind_dir_z, set_season_wind_dir_z: f32;
        wind_speed, set_wind_speed: f32;
        wind_dir_x, set_wind_dir_x: f32;
        wind_dir_z, set_wind_dir_z: f32;
        prev_wind_speed, set_prev_wind_speed: f32;
        prev_wind_dir_x, set_prev_wind_dir_x: f32;
        prev_wind_dir_z, set_prev_wind_dir_z: f32;
        next_wind_speed, set_next_wind_speed: f32;
        next_wind_dir_x, set_next_wind_dir_x: f32;
        next_wind_dir_z, set_next_wind_dir_z: f32;
        wind_month, set_wind_month: u32;
        wind_turn_factor, set_wind_turn_factor: f32;
    }
}

impl WeatherSimulator {
    /// Creates a simulator with all flags and counts at zero, one cell per weather cell, 8 by 8 cells and radius -1.
    /// Defaults: 24.0, 0.5, 0.5 and 20.0 for the first group of values; the vectors are empty; the random iterator starts in mode 1, dirty, with step 1.
    /// One cell a week, 6, 0.95, 0.0035, 0.25; then 0.5, 0.5, 0.4, 128.0, 0.12, 4.0, 64, 15, 3.0, (0, 1), 3.0, (1, 0), 3.0, (1, 0), 3.0, (1, 0).
    /// The random generator is seeded with -1, the field at 0x1d8 is 0xffffffff and the field at 0x1dc is 0.25.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(WeatherState::new()),
            ref_count: framework::refcount::RefCount::new(0),
            city: RefCell::new(None),
            simulator: RefCell::new(None),
            terrain_service: RefCell::new(None),
            // Initial values: the radius is 1, and the season is -1.
            // Initial values for the sea temperature and the ambient temperature parameters.
            moisture_map: Rc::new(RefCell::new(Vec::new())),
            // Initial values: the wind month is 0xffffffff, and the wind turn factor is 0.25.
        })
    }

    fn target(&self) -> TargetRef {
        self.me.upgrade().expect("cSC4WeatherSimulator outside its Rc") as TargetRef
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain_service
            .borrow()
            .clone()
            .expect("cSC4WeatherSimulator +0x48 terrain null (the original does not test)")
    }

    /// Loads tunables from the exemplar resource with IDs 0x6534284a, 0x7a4a8458 and 0x1a2fdb6b; if none is found, the defaults stay.
    /// Reads 22 properties keyed 0xa7607d70 onward, in a fixed order. f178 is multiplied by 255, and f1dc is set to tan(degrees * 0.008726646) * 0.5 when present.
    /// f78 and f7c are at least 1, f8c and f170 are clamped to [0, 1], and f128 is at least 0.
    /// `tanf` comes from `framework::x86_libm`.
    pub fn read_simulator_tunable_values(&self) {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original does not test)");
        let Some(any) = rm.get_resource(&TUNABLES_KEY, IID_ISC_RES_EXEMPLAR_RM) else { return };
        let Some(ex) = any.role::<dyn ResExemplarInterface>() else { return };
        let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
        let h = &*h;
        // Each tunable keeps its current value when the exemplar does not define it; the flag says whether it did.
        let geti = |id: u32, current: i32| {
            let mut v = current;
            let found = prop_i32(h, id, &mut v);
            (v, found)
        };
        let getf = |id: u32, current: f32| {
            let mut v = current;
            let found = prop_f32(h, id, &mut v);
            (v, found)
        };
        let getu = |id: u32, current: u32| {
            let mut v = current;
            let found = prop_u32(h, id, &mut v);
            (v, found)
        };
        self.set_weeks_per_cycle(geti(0xa760_7d70, self.weeks_per_cycle()).0);
        self.set_weeks_per_cycle_2(geti(0xa760_7d71, self.weeks_per_cycle_2()).0);
        self.set_temperature_radius(geti(0xa760_7d72, self.temperature_radius()).0);
        self.set_sea_temperature(getf(0xa760_7d73, self.sea_temperature()).0);
        self.set_temperature_param_8c(getf(0xa760_7d74, self.temperature_param_8c()).0);
        self.set_temperature_param_90(getf(0xa760_7d75, self.temperature_param_90()).0);
        self.set_sea_moderation_radius(geti(0xa760_7d76, self.sea_moderation_radius()).0);
        self.set_sea_moderation_factor(getf(0xa760_7d77, self.sea_moderation_factor()).0);
        self.set_altitude_factor(getf(0xa760_7d78, self.altitude_factor()).0);
        self.set_wind_factor(getf(0xa760_7d79, self.wind_factor()).0);
        self.set_season_wind_speed(getf(0xa760_7d86, self.season_wind_speed()).0);
        self.set_season_wind_dir_x(getf(0xa760_7d87, self.season_wind_dir_x()).0);
        self.set_season_wind_dir_z(getf(0xa760_7d88, self.season_wind_dir_z()).0);
        self.set_base_humidity(getf(0xa760_7d7a, self.base_humidity()).0);
        self.set_humidity_param_170(getf(0xa760_7d7b, self.humidity_param_170()).0);
        self.set_humidity_param_174(getf(0xa760_7d7c, self.humidity_param_174()).0);
        let (value, found) = getf(0xa760_7d7d, self.moisture_slope_factor());
        self.set_moisture_slope_factor(value);
        if found {
            self.set_moisture_slope_factor(self.moisture_slope_factor() * 255.0);
        }
        self.set_moisture_param_17c(getf(0xa760_7d7e, self.moisture_param_17c()).0);
        self.set_curvature_threshold(getf(0xa760_7d7f, self.curvature_threshold()).0);
        self.set_value_184(getu(0xa760_7d80, self.value_184()).0);
        self.set_value_188(getu(0xa760_7d81, self.value_188()).0);
        let (value, found) = getf(0xa760_7d89, self.wind_turn_factor());
        self.set_wind_turn_factor(value);
        if found {
            let t = framework::x86_libm::tanf(self.wind_turn_factor() * 0.008_726_646f32);
            self.set_wind_turn_factor(t * 0.5);
        }
        if self.weeks_per_cycle() <= 0 {
            self.set_weeks_per_cycle(1);
        }
        if self.weeks_per_cycle_2() <= 0 {
            self.set_weeks_per_cycle_2(1);
        }
        let param_8c = self.temperature_param_8c();
        if param_8c < 0.0 {
            self.set_temperature_param_8c(0.0);
        } else if param_8c >= 1.0 {
            self.set_temperature_param_8c(1.0);
        }
        if self.sea_moderation_factor() < 0.0 {
            self.set_sea_moderation_factor(0.0);
        }
        let param_90 = self.humidity_param_170();
        if param_90 < 0.0 {
            self.set_humidity_param_170(0.0);
        } else if param_90 >= 1.0 {
            self.set_humidity_param_170(1.0);
        }
        // Release (slot 2) of the exemplar: dropping the Rc.
    }

    /// Sets the moisture variation range from the water preferences of the current region (60 and 100 when there is no region), then calls `generate_moisture_variation_from`.
    pub fn generate_moisture_variation(&self) {
        let mut lo = 60u8;
        let mut hi = 100u8;
        let app = ctx().sc4();
        if let Some(region) = app.get_region() {
            region.get_water_prefs(&mut lo, &mut hi);
        }
        self.generate_moisture_variation_from(lo, hi);
    }

    /// Random walk over the variation grid in X-major order, starting at (lo + hi) >> 1. From the second row on, each cell first averages the walk with the cell above.
    /// Then a fast Gaussian sample in [-10, 10] is added and the result is clamped to [lo, hi].
    pub fn generate_moisture_variation_from(&self, lo: u8, hi: u8) {
        let mut prev = u32::midpoint(u32::from(lo), u32::from(hi)).trunc::<u8>();
        let nx = self.cell_count_x_value();
        let nz = self.cell_count_z_value();
        let st = &mut *self.st.borrow_mut();
        let grid = &mut st.moisture_variation;
        let rng = &mut st.random;
        for x in 0..nx.max(0).wrap::<usize>() {
            for z in 0..nz.max(0).wrap::<usize>() {
                if x != 0 {
                    prev = u32::midpoint(u32::from(grid[x - 1][z]), u32::from(prev)).trunc::<u8>();
                }
                let r = rng.random_sint32_range_gaussian_fast(-10, 10);
                let walk = i32::from(prev).wrapping_add(r);
                prev = if walk < i32::from(lo) {
                    lo
                } else if walk > i32::from(hi) {
                    hi
                } else {
                    walk.trunc::<u8>()
                };
                grid[x][z] = prev;
            }
        }
    }

    /// Writes a temperature value. If the radius (f80) is 0 or less, the value is stored directly.
    /// Otherwise every cell in [x-r, x+r) by [z-r, z+r) inside the grid becomes the signed average (old + v) / 2. The window excludes the high edge.
    pub fn write_temperature_value(&self, x: i32, z: i32, v: i32) {
        let r = self.temperature_radius();
        let nx = self.cell_count_x_value();
        let nz = self.cell_count_z_value();
        let mut grid_st = self.st.borrow_mut();
        let grid = &mut grid_st.temperature_map;
        if r <= 0 {
            if let Some(cell) = grid.get_mut(x.wrap::<usize>()).and_then(|row| row.get_mut(z.wrap::<usize>())) {
                *cell = v.trunc::<u8>();
            }
            return;
        }
        let mut i = x.wrapping_sub(r);
        let i_end = r.wrapping_add(x);
        while i < i_end {
            if i >= 0 && i < nx {
                let mut j = z.wrapping_sub(r);
                let j_end = r.wrapping_add(z);
                while j < j_end {
                    if j >= 0 && j < nz {
                        if let Some(cell) =
                            grid.get_mut(i.wrap::<usize>()).and_then(|row| row.get_mut(j.wrap::<usize>()))
                        {
                            let s = u32::from(*cell).wrapping_add(v.cast_unsigned());
                            *cell = ((s >> 31).wrapping_add(s) >> 1) as u8;
                        }
                    }
                    j += 1;
                }
            }
            i += 1;
        }
    }

    /// Computes one cell's temperature from the terrain altitude at its vertex and the wind at the cell.
    /// Starts from ambient (f94) + 273, adds (sea f88 - ambient) * f128 where the sea flag (fb0) is set, subtracts altitude * f12c and wind * f130, then subtracts 273.
    /// Clamps to [-15, 45] and maps to 0..255 by (t + 15) * 4.25, rounded. The result is written with `write_temperature_value`.
    pub fn simulate_cell_temperature(&self, x: i32, z: i32) {
        // A cell outside the grids (a corrupt or empty save) is not simulated.
        let in_grid = |g: &[Vec<_>]| g.get(x.wrap::<usize>()).is_some_and(|r| z.wrap::<usize>() < r.len());
        if !in_grid(&self.st.borrow().temperature_map) {
            return;
        }
        let sea = {
            let flags_st = self.st.borrow();
            let flags = &flags_st.sea_moderation_flags;
            flags.get(x.wrap::<usize>()).and_then(|r| r.get(z.wrap::<usize>())).copied().unwrap_or(false)
        };
        let alt = self.terrain().get_altitude_at_vertex(x, z);
        let sea_temp = self.sea_temperature();
        let ambient = self.ambient_temperature();
        let wind = WeatherSimulatorInterface::get_wind_at_cell(self, x, z, None);
        let mut t = self.ambient_temperature() + 273.0f32;
        if sea {
            t += (sea_temp - ambient) * self.sea_moderation_factor();
        }
        let p0 = alt * self.altitude_factor();
        let p1 = wind * self.wind_factor();
        let t = ((t - p0) - p1) + -273.0f32;
        let t = if -15.0f32 > t { -15.0f32 } else { t };
        let t = if 45.0f32 < t { 45.0f32 } else { t };
        let v = magic_bits((t + 15.0f32) * 4.25f32).wrapping_add(0xb4c0_0000u32.cast_signed());
        self.write_temperature_value(x, z, v);
    }

    /// Posts a standard message of the given type to the message server, carrying this simulator as its interface, with void1, data2 and data3 set. The server is not null-checked.
    /// The message is released after posting.
    pub fn post_message_server_message(&self, msg_type: u32, void1: u64, payload_low: u32, payload_high: u32) {
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        let msg = StandardMessage::with_type(msg_type);
        msg.set_data(1, void1);
        // No catalog type fits every type this posts (SeasonChanged has no payload there), so the
        // typed Object slot is set directly.
        msg.set_unknown(self.me.upgrade().map(|me| {
            framework::concrete_slot::published::<dyn av_iface::WeatherSimulatorInterface>(me) as Rc<dyn Object>
        }));
        msg.set_data(2, u64::from(payload_low));
        msg.set_data(3, u64::from(payload_high));
        let m: MessageRef = msg;
        ms2.message_post(&m, false);
    }

    /// Simulates moisture over a rect. The rect is clipped to the moisture map and grown by 2 cells, with a further 4-cell margin for the second set of buffers.
    /// Altitudes are read per X line from the terrain, or summed over vertices when a weather cell spans several city cells. They are blurred with [1 2 1] along Z then X, scaled by 1/16 and the cell count.
    /// The moisture type is the variation (f150), or 255 on water. Each non-water cell sums over its city cells the base humidity (f168 * 255). On a convex spot above its blur it uses humidity minus `(normal . wind) * f178`, or the maximum where both curvatures are positive and their sum passes f180. The average is added to the cell.
    /// A [1 4 6 4 1] blur along Z then X writes f138, and `MSG_MOISTURE_UPDATED` is posted.
    /// The 1D buffers are reused across lines and only partly rewritten each time.
    pub fn simulate_moisture(&self, rect: &GridRect<i32>) {
        let terrain = self.terrain();
        terrain.cell_count_x();
        terrain.cell_count_z();
        let (map_w, map_h) = {
            let m = self.moisture_map.borrow();
            (m.len().trunc::<u32>(), m.first().map_or(0, |r| r.len()).trunc::<u32>())
        };
        if map_w == 0 || map_h == 0 {
            return;
        }
        let x_lo = if rect.x1 < 0 { 0 } else { rect.x1 };
        let v9i = if rect.y1 < 0 { 0 } else { rect.y1 };
        let x_hi = if rect.x2 > map_w.cast_signed() { map_w.cast_signed() } else { rect.x2 };
        let y_hi = if rect.y2 > map_h.cast_signed() { map_h.cast_signed() } else { rect.y2 };
        let bx0 = (if x_lo.wrapping_sub(2) < 0 { 0 } else { x_lo - 2 }).cast_unsigned();
        let by0 = (if v9i.wrapping_sub(2) < 0 { 0 } else { v9i - 2 }).cast_unsigned();
        let bx1 = (if x_hi.wrapping_add(2) > map_w.cast_signed() { map_w.cast_signed() } else { x_hi.wrapping_add(2) })
            .cast_unsigned();
        let by1 = (if y_hi.wrapping_add(2) > map_h.cast_signed() { map_h.cast_signed() } else { y_hi.wrapping_add(2) })
            .cast_unsigned();
        let mx0 = (if x_lo > 4 { x_lo - 4 } else { 0 }).cast_unsigned();
        let my0 = (if v9i > 4 { v9i - 4 } else { 0 }).cast_unsigned();
        let mx1 = (if x_hi.wrapping_add(4) > map_w.cast_signed() { map_w.cast_signed() } else { x_hi.wrapping_add(4) })
            .cast_unsigned();
        let my1 = (if y_hi.wrapping_add(4) > map_h.cast_signed() { map_h.cast_signed() } else { y_hi.wrapping_add(4) })
            .cast_unsigned();
        let (x_lo, y_lo, x_hi, y_hi) =
            (x_lo.cast_unsigned(), v9i.cast_unsigned(), x_hi.cast_unsigned(), y_hi.cast_unsigned());
        let f70 = self.city_cells_per_cell_x().cast_unsigned();
        let f74 = self.city_cells_per_cell_z().cast_unsigned();
        let cells_per = f70.wrapping_mul(f74).max(1);
        let total = map_w.wrapping_mul(map_h) as usize;
        let mut l280 = vec![0f32; total];
        let mut l352 = vec![0f32; total];
        let mut l328 = vec![0u8; total];
        // The original then memsets l280 to 0 when the rect does not cover the map: the vector
        // is still all zeros there, so nothing to do.
        if cells_per == 1 {
            let mut off = mx0.wrapping_mul(map_h).wrapping_add(my0);
            let mut x = mx0;
            while x < mx1 {
                let r = GridRect {
                    x1: x.cast_signed(),
                    y1: my0.cast_signed(),
                    x2: x.cast_signed(),
                    y2: my1.wrapping_sub(1).cast_signed(),
                };
                terrain.get_altitudes(&r, &mut l280[off as usize..], 1, 1);
                x += 1;
                off = off.wrapping_add(map_h);
            }
            let var_st = self.st.borrow();
            let var = &var_st.moisture_variation;
            let mut row_off = map_h.wrapping_mul(bx0);
            let mut x = bx0;
            while x < bx1 {
                let mut z = by0;
                while z < by1 {
                    let mut mtype = var[x as usize][z as usize];
                    if terrain.cell_has_water(x, z) {
                        mtype = 255;
                    }
                    l328[(row_off as usize) + z as usize] = mtype;
                    z += 1;
                }
                x += 1;
                row_off = row_off.wrapping_add(map_h);
            }
        } else if mx0 < mx1 {
            let var_st = self.st.borrow();
            let var = &var_st.moisture_variation;
            let mut x = mx0;
            loop {
                let mut z = my0;
                while z < my1 {
                    let mut cz = var[x as usize][z as usize];
                    let mut cursor = 0f32;
                    let mut i = 0u32;
                    while i < self.city_cells_per_cell_x().cast_unsigned() {
                        let mut j = 0u32;
                        while j < self.city_cells_per_cell_z().cast_unsigned() {
                            let vx = f70.wrapping_mul(x).wrapping_add(i);
                            let vz = (self.city_cells_per_cell_z().cast_unsigned()).wrapping_mul(z).wrapping_add(j);
                            let a = terrain.get_altitude_at_vertex(vx.cast_signed(), vz.cast_signed());
                            if terrain.cell_has_water(vx, vz) {
                                cz = 255;
                            }
                            cursor += a;
                            j += 1;
                        }
                        i += 1;
                    }
                    l280[(map_h.wrapping_mul(x) as usize) + z as usize] = cursor;
                    // The original writes the type into the moisture map here, not into a stack
                    // slot.
                    self.moisture_map.borrow_mut()[x as usize][z as usize] = cz;
                    z += 1;
                }
                x += 1;
                if x >= mx1 {
                    break;
                }
            }
        }
        // [1 2 1] along Z for each X line, into l352.
        let nmax = if (map_w.cast_signed()) < (map_h.cast_signed()) { map_h } else { map_w };
        let mut buf = vec![0f32; i64::from((nmax.cast_signed()).wrapping_add(2)).wrap::<usize>()];
        let mut x = mx0;
        while x < mx1 {
            let hsum = i64::from(my0.cast_signed()).wrap::<usize>();
            let hcnt = (i64::from(my1.cast_signed()) - hsum.wrap::<i64>()).wrap::<usize>();
            let cell_x = x.wrapping_mul(map_h) as usize;
            if hcnt != 0 {
                buf[1 + hsum..1 + hsum + hcnt].copy_from_slice(&l280[cell_x + hsum..cell_x + hsum + hcnt]);
            }
            // The line runs along Z, so it is mirrored at its own end, `map_h`.
            mirror_edges_f32(&mut buf, map_h);
            for k in 0..map_h as usize {
                let b1 = buf[k + 1];
                l352[cell_x + k] = (b1 + b1) + (buf[k] + buf[k + 2]);
            }
            x += 1;
        }
        // [1 2 1] along X for each Z column, scaled.
        let sum_alt = 1.0f32 / (cells_per.cast_signed().to_f32_lossy()) * 0.0625f32;
        let mut avg_alt = mx0.wrapping_mul(map_h).wrapping_add(my0);
        let mut z = my0;
        while z < my1 {
            let mut nrm_x = avg_alt;
            let mut x = mx0;
            while x < mx1 {
                buf[(x + 1) as usize] = l352[nrm_x as usize];
                nrm_x = nrm_x.wrapping_add(map_h);
                x += 1;
            }
            mirror_edges_f32(&mut buf, map_w);
            let mut nrm_z = avg_alt;
            let mut x = mx0;
            while x < mx1 {
                let i = x as usize;
                let b1 = buf[i + 1];
                l352[nrm_z as usize] = ((buf[i] + buf[i + 2]) + (b1 + b1)) * sum_alt;
                nrm_z = nrm_z.wrapping_add(map_h);
                x += 1;
            }
            z += 1;
            avg_alt = avg_alt.wrapping_add(1);
        }
        drop(buf);
        let curv_a = magic_bits(self.current_humidity() * 255.0f32);
        let curv_b = curv_a.wrapping_add(magic_bits(255.0f32 * self.moisture_param_17c())).wrapping_add(1_769_996_288);
        let curv_sum = if curv_b < 256 { curv_b } else { 255 };
        let blur_v = if curv_b > 0 { curv_sum } else { 0 };
        // The ambient wind, read once for the whole pass.
        let mut wind = [0f32; 2];
        WeatherSimulatorInterface::get_ambient_wind(self, Some(&mut wind));
        let slope = curv_a.wrapping_sub(0x4b40_0000);
        let dot = (cells_per >> 1).cast_signed();
        let hum = slope.to_f32_lossy();
        let f178 = self.moisture_slope_factor();
        let f180 = self.curvature_threshold();
        let mut wx = dot;
        let mut x = bx0;
        while x < bx1 {
            let wz = map_w.wrapping_sub(1);
            let sx = map_h.wrapping_sub(1);
            let sz = x.wrapping_add(1);
            let acc = if x >= wz { x } else { sz };
            let row = x.wrapping_mul(map_h) as usize;
            let mut z = by0;
            while z < by1 {
                let idx = row + z as usize;
                let mut cnt = l328[idx];
                if cnt != 255 {
                    let k0 = if z == 0 { z } else { z - 1 } as usize;
                    let k1 = z.wrapping_add(u32::from(z < sx)) as usize;
                    let k2: i32;
                    if self.city_cells_per_cell_x() == 0 {
                        k2 = 0;
                    } else {
                        let xm = if x == 0 { 0 } else { x - 1 };
                        let k3 = l352[xm.wrapping_mul(map_h) as usize + z as usize];
                        let k4 = l352[row + k0];
                        let w0 = l352[row + z as usize];
                        let w1 = k3 + l352[acc.wrapping_mul(map_h) as usize + z as usize];
                        let vr = w0 + w0;
                        let vg = w1 - vr;
                        let vb = k4 + l352[row + k1] - vr;
                        let vt = l280[row + z as usize];
                        let tmp_a = takes_wind_exposure(vg, vb, vt, w0);
                        let tmp_b = vg + vb;
                        let mut sum = 0i32;
                        let mut i = 0u32;
                        loop {
                            let mut j = 0u32;
                            while j < self.city_cells_per_cell_z().cast_unsigned() {
                                let lim = if tmp_a {
                                    let vz =
                                        (self.city_cells_per_cell_z().cast_unsigned()).wrapping_mul(z).wrapping_add(j);
                                    let vx =
                                        (self.city_cells_per_cell_x().cast_unsigned()).wrapping_mul(x).wrapping_add(i);
                                    let mut n = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                                    terrain.get_vertex_normal(vx, vz, &mut n);
                                    let base_h = n.y * 0.0f32;
                                    let pass_a = n.z * wind[1];
                                    let pass_b = wind[0] * n.x;
                                    let d = (pass_a + (base_h + pass_b)) * f178;
                                    let pass_c = magic_bits(hum - d).wrapping_sub(0x4b40_0000);
                                    if pass_c.cast_unsigned() > 255 { if pass_c < 0 { 0 } else { 255 } } else { pass_c }
                                } else if !(vb > 0.0f32) || !(vg > 0.0f32) {
                                    slope
                                } else if tmp_b > f180 {
                                    blur_v
                                } else {
                                    slope
                                };
                                sum = sum.wrapping_add(lim);
                                j += 1;
                            }
                            i += 1;
                            if i >= self.city_cells_per_cell_x().cast_unsigned() {
                                break;
                            }
                        }
                        k2 = sum;
                        cnt = l328[idx];
                        wx = dot;
                    }
                    let pass_d =
                        ((k2.wrapping_add(wx).cast_unsigned()) / cells_per).wrapping_add(u32::from(cnt)).cast_signed();
                    l328[idx] = if pass_d >= 255 { 255 } else { pass_d.trunc::<u8>() };
                }
                z += 1;
            }
            x = sz;
        }
        // [1 4 6 4 1] along Z for each X line, in place in l328.
        let nmax = if (map_h.cast_signed()) < (map_w.cast_signed()) { map_w } else { map_h };
        let mut b = vec![0u8; i64::from((nmax.cast_signed()).wrapping_add(4)).wrap::<usize>()];
        let mut x = bx0;
        while x < bx1 {
            let row = x.wrapping_mul(map_h) as usize;
            let ex_h = (i64::from(by1.cast_signed()) - i64::from(by0)).wrap::<usize>();
            if ex_h != 0 {
                let s = by0 as usize;
                b[s + 2..s + 2 + ex_h].copy_from_slice(&l328[row + s..row + s + ex_h]);
            }
            mirror_edges_u8(&mut b, map_h);
            let mut z = y_lo;
            while z < y_hi {
                l328[row + z as usize] = blur5(&b, z as usize);
                z += 1;
            }
            x += 1;
        }
        // Blurs along X with weights [1 4 6 4 1] for each Z column, writing into the moisture map.
        let mut dst = map_h.wrapping_mul(bx0).wrapping_add(y_lo);
        let mut z = y_lo;
        while z < y_hi {
            if bx0 < bx1 {
                let mut upd = dst;
                let mut p = u64::from(bx0) + 2;
                loop {
                    b[p.trunc::<u32>() as usize] = l328[upd as usize];
                    upd = upd.wrapping_add(map_h);
                    if u64::from(bx1) > p - 1 {
                        p += 1;
                        continue;
                    }
                    break;
                }
            }
            mirror_edges_u8(&mut b, map_w);
            let mut m = self.moisture_map.borrow_mut();
            let mut x = x_lo;
            while x < x_hi {
                m[x as usize][z as usize] = blur5(&b, x as usize);
                x += 1;
            }
            drop(m);
            z += 1;
            dst = dst.wrapping_add(1);
        }
        let ms2 = sl_ms2().expect("SL::spMS2 null (the original does not test)");
        let simulator = self.me.upgrade().map(|me| me as Rc<dyn WeatherSimulatorInterface>);
        ms2.post(&msg::MoistureUpdated { simulator_ptr: std::ptr::from_ref::<Self>(self) as u64, simulator }, false);
    }

    /// Simulates up to f120 cells from the random iterator: the listed cells in mode 0 (the iterator packs them into 16 bits, so only a city up to 256 cells wide; the simulator runs mode 1), or the prime-step walk over the rect in mode 1. Each goes through `simulate_cell_temperature`.
    /// When the iterator finishes it is reset (true) and `MSG_TEMPERATURE_CYCLE` is posted with void1 set to this, and the walk continues.
    /// Then `simulate_moisture` runs over (0, 0, f50, f54). Returns true when a cycle ended. Both arguments are unused.
    pub fn do_weekly_simulation(&self, _a0: i32, _a1: i32) -> bool {
        let mut left = self.cells_per_week();
        let mut wrapped = false;
        if left != 0 {
            loop {
                let next = {
                    let mut it_st = self.st.borrow_mut();
                    let it = &mut it_st.temperature_iterator;
                    if it.valid == 2 {
                        None
                    } else {
                        let mut cell = None;
                        if it.flags == 0 {
                            let n = it.cells.len().trunc::<i32>();
                            let i = it.counter_30;
                            if i < n {
                                it.counter_30 = i + 1;
                                let v = it.cells[i.wrap::<usize>()];
                                if i + 1 == n {
                                    it.valid = 2;
                                }
                                cell = Some((i32::from(v >> 8), i32::from(v & 0xff)));
                            }
                        } else {
                            let n = it.modulus;
                            let i = it.counter_30;
                            it.counter_30 = i.wrapping_add(1);
                            let w = 1i32.wrapping_sub(it.rect.left).wrapping_add(it.rect.right);
                            if n <= 0 || w <= 0 {
                                // A corrupt iterator cannot be stepped; end the pass.
                                it.valid = 2;
                            } else if i < n {
                                let left_x = it.rect.left;
                                let cur = it.step.wrapping_add(it.current) % n;
                                it.current = cur;
                                let zz = (cur / w).wrapping_add(it.rect.top);
                                let xx = (cur % w).wrapping_add(left_x);
                                if i.wrapping_add(1) == n {
                                    it.valid = 2;
                                }
                                cell = Some((xx, zz));
                            }
                        }
                        if cell.is_none() {
                            it.valid = 2;
                        }
                        cell
                    }
                };
                if let Some((x, z)) = next {
                    self.simulate_cell_temperature(x, z);
                    left -= 1;
                    if left == 0 {
                        break;
                    }
                } else {
                    self.st.borrow_mut().temperature_iterator.reset(true);
                    self.post_message_server_message(
                        MSG_TEMPERATURE_CYCLE,
                        std::ptr::from_ref::<Self>(self) as u64,
                        0,
                        0,
                    );
                    wrapped = true;
                }
            }
        }
        let r = GridRect { x1: 0, y1: 0, x2: self.cell_count_x_value(), y2: self.cell_count_z_value() };
        self.simulate_moisture(&r);
        wrapped
    }

    /// Runs the monthly simulation for month 1, then weekly simulations until a temperature cycle ends. Returns true.
    pub fn do_complete_simulation(&self) -> bool {
        self.do_monthly_simulation(1, 0);
        loop {
            if self.do_weekly_simulation(0, 0) {
                return true;
            }
        }
    }

    /// When a0 is 1 and terrain is present: builds the water area list (3, 5, cell counts, cell widths) into f c8, removes water not at the city edge, and computes sea temperature moderation into fb0.
    /// Then gets the new ambient values for the current season month. When the season differs from f84, stores it, sets the wind from the season (f198 = f18c, f19c = f190/f194), and posts `MSG_SEASON_CHANGED` with void1 this and data2 the season.
    /// a1 is unused.
    pub fn do_monthly_simulation(&self, update_terrain: i32, _a1: i32) {
        if update_terrain == 1 {
            let terrain = self.terrain_service.borrow().clone();
            if let Some(t) = terrain {
                let mut rects = std::mem::take(&mut self.st.borrow_mut().water_rects);
                let (wx, wz) = (
                    cvtt64(self.cell_width_x_value()).trunc::<u32>(),
                    cvtt64(self.cell_width_z_value()).trunc::<u32>(),
                );
                make_water_area_list(
                    &*t,
                    &mut rects,
                    3,
                    5,
                    self.cell_count_x_value().cast_unsigned(),
                    self.cell_count_z_value().cast_unsigned(),
                    wx,
                    wz,
                    None,
                );
                self.remove_water_that_is_not_at_city_edge(&mut rects);
                self.calculate_sea_temperature_moderation(&rects);
                self.st.borrow_mut().water_rects = rects;
            }
        }
        let month = WeatherSimulatorInterface::get_current_season_month(self);
        self.get_new_current_ambient_values(month);
        let season = WeatherSimulatorInterface::get_current_season(self);
        if self.current_season() == season {
            return;
        }
        self.set_current_season(season);
        self.set_wind_speed(self.season_wind_speed());
        self.set_wind_dir_x(self.season_wind_dir_x());
        self.set_wind_dir_z(self.season_wind_dir_z());
        self.post_message_server_message(
            MSG_SEASON_CHANGED,
            std::ptr::from_ref::<Self>(self) as u64,
            season.cast_unsigned(),
            0,
        );
    }

    /// Keeps the rects that touch an edge (left <= 0, top <= 0, right >= f50 - 1, or bottom >= f54 - 1), in order.
    /// The vector is replaced only when its size changed.
    pub fn remove_water_that_is_not_at_city_edge(&self, v: &mut Vec<IntRect>) {
        let mut keep: Vec<IntRect> = Vec::new();
        let n = v.len().trunc::<i32>();
        let mut i = 0;
        while i < n {
            let r = v[i.wrap::<usize>()];
            let ex = (self.cell_count_x_value().cast_unsigned()).wrapping_sub(1).cast_signed();
            let ez = (self.cell_count_z_value().cast_unsigned()).wrapping_sub(1).cast_signed();
            if r.left <= 0 || r.top <= 0 || r.right >= ex || r.bottom >= ez {
                keep.push(r);
            }
            i += 1;
        }
        if v.len() != keep.len() {
            *v = keep;
        }
    }

    /// Clears the flags, then each rect, grown by f124 and clipped to [0, count - 1], sets the flags over its inclusive range.
    /// A rect that misses the grid sets (0, 0): it is zeroed and the fill still runs.
    /// The flags parameter is the second argument, which the only caller passes as fb0, so both are fb0 here.
    pub fn calculate_sea_temperature_moderation(&self, rects: &[IntRect]) {
        let cx = self.cell_count_x_value();
        let cz = self.cell_count_z_value();
        let xmax = cx.wrapping_sub(1);
        let zmax = cz.wrapping_sub(1);
        let (count_x, count_z, rad) =
            (self.cell_count_x_value(), self.cell_count_z_value(), self.sea_moderation_radius());
        let mut flags_st = self.st.borrow_mut();
        let flags = &mut flags_st.sea_moderation_flags;
        let mut x = 0;
        while x < count_x {
            let mut z = 0;
            while z < count_z {
                flags[x.wrap::<usize>()][z.wrap::<usize>()] = false;
                z += 1;
            }
            x += 1;
        }
        let n = rects.len().trunc::<i32>();
        if n <= 0 {
            return;
        }
        for r in rects.iter().take(n.cast_unsigned() as usize) {
            let x_lo = r.left.wrapping_sub(rad);
            let x_hi = r.right.wrapping_add(rad);
            let z_lo = r.top.wrapping_sub(rad);
            let z_hi = rad.wrapping_add(r.bottom);
            let (mut xa, za, xb, zb);
            if z_lo < cz && x_lo < cx && (z_hi | x_hi) >= 0 {
                xa = if x_lo > 0 { x_lo } else { 0 };
                za = if z_lo > 0 { z_lo } else { 0 };
                xb = if x_hi < xmax { x_hi } else { xmax };
                zb = if z_hi < zmax { z_hi } else { zmax };
                if xa > xb {
                    continue;
                }
            } else {
                (xa, za, xb, zb) = (0, 0, 0, 0);
            }
            let zend = i64::from(zb);
            let zstart = i64::from(za) - 1;
            loop {
                let mut zi = zstart;
                while zi < zend {
                    zi += 1;
                    flags[xa.wrap::<usize>()][zi.wrap::<usize>()] = true;
                }
                let more = xa < xb;
                xa = xa.wrapping_add(1);
                if !more {
                    break;
                }
            }
        }
    }

    /// Sets the month's ambient temperature, (f8c * f90 * cos((m - 8) * 2pi / 12) + 1) * f88, into f94, and humidity, (f170 * f174 * cos((m - 1) * 2pi / 12) + 1) * f16c, into f168.
    /// Shifts the wind to the previous slot (f1a4..f1ac from f1b0..f1b8) and draws the new speed uniformly from [2, 4].
    /// The four city edges of the terrain count their water cells. The (count, direction) pairs are sorted and the wettest edge's direction is turned by asin of a Gaussian scaled by f1dc, redrawn while |s| > 1, with c = sqrt(1 - s * s): f1b4 = x c - z s, f1b8 = x s + z c.
    /// f1d8 is set to the month.
    /// `cos` comes from `framework::x86_libm`.
    pub fn get_new_current_ambient_values(&self, month: i32) {
        let prev_month = month.wrapping_sub(1);
        let temp_cos = framework::x86_libm::cosf(month.wrapping_sub(8).to_f32_lossy() * 6.283_185_5f32 / 12.0f32);
        let humidity_param = self.humidity_param_170();
        self.set_ambient_temperature(
            (self.temperature_param_8c() * self.temperature_param_90() * temp_cos + 1.0f32) * self.sea_temperature(),
        );
        let humidity_cos = framework::x86_libm::cosf(prev_month.to_f32_lossy() * 6.283_185_5f32 / 12.0f32);
        self.set_current_humidity(
            (humidity_param * self.humidity_param_174() * humidity_cos + 1.0f32) * self.base_humidity(),
        );
        self.set_prev_wind_speed(self.next_wind_speed());
        self.set_prev_wind_dir_x(self.next_wind_dir_x());
        self.set_prev_wind_dir_z(self.next_wind_dir_z());
        let wind_speed = self.st.borrow_mut().random.random_double_range_uniform(2.0, 4.0).to_f32_lossy();
        self.set_next_wind_speed(wind_speed);
        let terrain = ctx().terrain();
        let nx = terrain.cell_count_x();
        let nz = terrain.cell_count_z();
        let mut e: Vec<(i32, f32, f32)> = vec![(0, 0.0, 0.0); 4];
        let mut z = 0;
        while z < nz {
            e[0].0 = e[0].0.wrapping_add(i32::from(terrain.cell_has_water(0, z.cast_unsigned())));
            e[2].0 = e[2]
                .0
                .wrapping_add(i32::from(terrain.cell_has_water(nx.wrapping_sub(1).cast_unsigned(), z.cast_unsigned())));
            z += 1;
        }
        let mut x = 0;
        while x < nx {
            e[1].0 = e[1].0.wrapping_add(i32::from(terrain.cell_has_water(x.cast_unsigned(), 0)));
            e[3].0 = e[3]
                .0
                .wrapping_add(i32::from(terrain.cell_has_water(x.cast_unsigned(), nz.wrapping_sub(1).cast_unsigned())));
            x += 1;
        }
        (e[0].1, e[0].2) = (1.0, 0.0);
        (e[1].1, e[1].2) = (0.0, 1.0);
        (e[2].1, e[2].2) = (-1.0, 0.0);
        (e[3].1, e[3].2) = (0.0, -1.0);
        framework::libcxx::sort(&mut e, pair_less);
        let mut sin_turn;
        loop {
            let turn_factor = self.wind_turn_factor();
            let gauss = self.st.borrow_mut().random.random_double_gaussian();
            sin_turn = (gauss * f64::from(turn_factor)).to_f32_lossy();
            if !(sin_turn.abs() > 1.0f32) {
                break;
            }
        }
        let cos_turn = (1.0f64 - f64::from(sin_turn * sin_turn)).sqrt().to_f32_lossy();
        let (edge_dir_x, edge_dir_z) = (e[3].1, e[3].2);
        self.set_next_wind_dir_x(edge_dir_x * cos_turn - edge_dir_z * sin_turn);
        self.set_next_wind_dir_z(edge_dir_x * sin_turn + edge_dir_z * cos_turn);
        self.set_wind_month(month.cast_unsigned());
    }
}

/// Dropping releases the grids and lists. Rust frees the fields, so no explicit work is needed.
impl Drop for WeatherSimulator {
    fn drop(&mut self) {}
}

impl Object for WeatherSimulator {
    // The interface lookup matches the interface ID in comparison order.
    // AddRef increments the reference count.
    // Release decrements the count while it is 2 or more and returns the new count. At the last reference it shuts down and drops the object, returning 0. Here dropping the last `Rc` frees it and the count stays as it was.
    framework::interfaces! { WeatherSimulator [ref_count => WeatherSimulatorInterface::shutdown] {
        dyn av_win::rz::MessageTarget,
        dyn Object,
        dyn MessageTarget2Interface,
        dyn WeatherSimulatorInterface,
        dyn Serializable,
    } }
}

impl av_win::rz::MessageTarget for WeatherSimulator {
    /// Always returns true.
    fn do_message(&self, _msg: &mut Message) -> bool {
        true
    }
}

impl MessageTarget2Interface for WeatherSimulator {
    /// Handles messages by type:
    /// - `MSG_6695_6814` (day): when the month of the date in `GetData1` is f1d8, the wind interpolates between the previous (f1a4 speed, f1a8 direction) and the new (f1b0, f1b4) with t = (day - 1) / 30 as f32: v = `a_dir` + t (`b_dir` - `a_dir`) goes into f19c, its length into f198, normalized when > 0; then f198 = (b - a) t + a.
    /// - `MSG_6695_6816` (month): runs the monthly simulation with `GetData3`; `GetData1` and the year are unused.
    /// - `MSG_26D31EC1`: runs `do_post_city_init`.
    /// - `MSG_6695_6815` (week): runs the weekly simulation; `GetData1`, `GetData3` and the year are unused.
    ///   Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::Daily(_) => {
                let date = framework::date::JulianDate::from_jday(
                    <msg::Daily as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().day,
                );
                if date.month() != self.wind_month() {
                    return true;
                }
                let t = (f64::from((date.day_of_month().cast_signed()).wrapping_sub(1)) / 30.0).to_f32_lossy();
                let a = self.prev_wind_speed();
                let b = self.next_wind_speed();
                let ax = a * self.prev_wind_dir_x();
                let az = a * self.prev_wind_dir_z();
                let dx = b * self.next_wind_dir_x() - ax;
                let dz = b * self.next_wind_dir_z() - az;
                let x = t * dx + ax;
                let z = t * dz + az;
                self.set_wind_dir_x(x);
                self.set_wind_dir_z(z);
                let len = (z * z + x * x).sqrt();
                self.set_wind_speed(len);
                if len > 0.0f32 {
                    let inv = 1.0f32 / len;
                    self.set_wind_dir_x(x * inv);
                    self.set_wind_dir_z(inv * z);
                }
                self.set_wind_speed((b - a) * t + a);
            }
            msg::GraphsView(_) => {
                let date = framework::date::JulianDate::from_jday(
                    <msg::GraphsView as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().day,
                );
                let v22 = (<msg::GraphsView as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().month)
                    .cast_signed();
                date.year();
                self.do_monthly_simulation(v22, 0);
            }
            msg::CityPostInit(_) => {
                WeatherSimulatorInterface::do_post_city_init(self);
            }
            msg::Weekly(_) => {
                let date = framework::date::JulianDate::from_jday(
                    <msg::Weekly as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().day,
                );
                msg.get_data(3);
                date.year();
                self.do_weekly_simulation(0, 0);
            }
            _ => {}
        });
        true
    }
}

/// The original's `operator>>(IStream&, Vector2&)`: `GetFloat32` x, then y (`Lib`, not
/// in the port yet: inline).
fn read_vector2(s: &dyn IStream, current: (f32, f32)) -> (f32, f32) {
    let (mut a, mut b) = current;
    s.get_float32(&mut a);
    s.get_float32(&mut b);
    (a, b)
}

impl WeatherSimulator {
    /// Reads the fields in write order. A grid, rect or wind count above the vector limit, or an element the record cannot supply, fails the read there.
    /// Versions 0 and 1 also carry a vector of wind entries (two 2D vectors each) and two byte grids, which are read and discarded.
    /// Then reads the random generator and f1d8. Returns true when the stream has no error.
    /// Counts and the version start at 0, so a failing stream leaves zeros.
    pub fn read_state_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        use ::av_lib::load_save_help::{read_random_iterator, read_rz_random};
        self.set_grids_from_save(1);
        let mut ver: u16 = 0;
        s.get_uint16(&mut ver);
        if ver > 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(ver) });
        }
        let gi = |cur: i32| {
            let mut v = cur;
            s.get_sint32(&mut v);
            v
        };
        let gf = |cur: f32| {
            let mut v = cur;
            s.get_float32(&mut v);
            v
        };
        self.set_cell_count_x_value(gi(self.cell_count_x_value()));
        self.set_cell_count_z_value(gi(self.cell_count_z_value()));
        self.set_cell_width_x_value(gf(self.cell_width_x_value()));
        self.set_cell_width_z_value(gf(self.cell_width_z_value()));
        self.set_inv_cell_width_x(gf(self.inv_cell_width_x()));
        self.set_inv_cell_width_z(gf(self.inv_cell_width_z()));
        self.set_city_size_x(gf(self.city_size_x()));
        self.set_city_size_z(gf(self.city_size_z()));
        self.set_city_cells_per_cell_x(gi(self.city_cells_per_cell_x()));
        self.set_city_cells_per_cell_z(gi(self.city_cells_per_cell_z()));
        self.set_weeks_per_cycle(gi(self.weeks_per_cycle()));
        self.set_weeks_per_cycle_2(gi(self.weeks_per_cycle_2()));
        self.set_temperature_radius(gi(self.temperature_radius()));
        self.set_current_season(gi(self.current_season()));
        let (cx, cz) = (self.cell_count_x_value(), self.cell_count_z_value());
        if !(0..=MAX_CELL_COUNT).contains(&cx) || !(0..=MAX_CELL_COUNT).contains(&cz) {
            return Err(LoadError::InvalidDimension { width: cx, height: cz });
        }
        self.set_city_cells_per_cell_x(self.city_cells_per_cell_x().max(1));
        self.set_city_cells_per_cell_z(self.city_cells_per_cell_z().max(1));
        self.set_sea_temperature(gf(self.sea_temperature()));
        self.set_temperature_param_8c(gf(self.temperature_param_8c()));
        self.set_temperature_param_90(gf(self.temperature_param_90()));
        self.set_ambient_temperature(gf(self.ambient_temperature()));
        // One statement per grid: both grids live in the same state cell, so two guards must not overlap.
        if !read_vec_vec_u8(s, &mut self.st.borrow_mut().temperature_map) {
            return Err(LoadError::StreamError);
        }
        if !read_vec_vec_bool(s, &mut self.st.borrow_mut().sea_moderation_flags) {
            return Err(LoadError::StreamError);
        }
        let n = read_bounded_count(s, ::av_lib::load_save_help::MAX_VECTOR_COUNT)?;
        {
            let mut rects_st = self.st.borrow_mut();
            let rects = &mut rects_st.water_rects;
            rects.truncate(n as usize);
            for i in 0..n as usize {
                let mut r = IntRect::default();
                read_rz_rect(s, &mut r);
                if s.get_error() {
                    rects.truncate(i);
                    return Err(LoadError::StreamError);
                }
                match rects.get_mut(i) {
                    Some(slot) => *slot = r,
                    None => rects.push(r),
                }
            }
        }
        if !read_random_iterator(s, &mut self.st.borrow_mut().temperature_iterator) {
            return Err(LoadError::InvalidData("temperature iterator"));
        }
        self.set_cells_per_week(gi(self.cells_per_week()));
        self.set_sea_moderation_radius(gi(self.sea_moderation_radius()));
        self.set_sea_moderation_factor(gf(self.sea_moderation_factor()));
        self.set_altitude_factor(gf(self.altitude_factor()));
        self.set_wind_factor(gf(self.wind_factor()));
        if !(read_vec_vec_u8(s, &mut self.moisture_map.borrow_mut())
            && read_vec_vec_u8(s, &mut self.st.borrow_mut().moisture_variation))
        {
            return Err(LoadError::StreamError);
        }
        let (ux, uz) = (cx as usize, cz as usize);
        fn fits<T>(g: &[Vec<T>], nx: usize, nz: usize) -> bool {
            g.len() == nx && g.iter().all(|r| r.len() == nz)
        }
        let grids_fit = fits(&self.st.borrow().temperature_map, ux, uz)
            && fits(&self.st.borrow().sea_moderation_flags, ux, uz)
            && fits(&self.moisture_map.borrow(), ux, uz)
            && fits(&self.st.borrow().moisture_variation, ux, uz);
        let iter_fits = {
            let it_st = self.st.borrow();
            let it = &it_st.temperature_iterator;
            let r = &it.rect;
            // Cells outside the grids are skipped when simulated, so only a non-empty extent constrains the iterator.
            cx == 0
                || cz == 0
                || (r.left >= 0
                    && r.top >= 0
                    && r.right < cx
                    && r.bottom < cz
                    && it.cells.iter().all(|&v| i32::from(v >> 8) < cx && i32::from(v & 0xff) < cz))
        };
        if !grids_fit || !iter_fits {
            return Err(LoadError::InvalidDimension { width: cx, height: cz });
        }
        self.set_current_humidity(gf(self.current_humidity()));
        self.set_base_humidity(gf(self.base_humidity()));
        self.set_humidity_param_170(gf(self.humidity_param_170()));
        self.set_humidity_param_174(gf(self.humidity_param_174()));
        self.set_moisture_slope_factor(gf(self.moisture_slope_factor()));
        self.set_moisture_param_17c(gf(self.moisture_param_17c()));
        self.set_curvature_threshold(gf(self.curvature_threshold()));
        {
            let mut v = self.value_184();
            s.get_uint32(&mut v);
            self.set_value_184(v);
        }
        self.set_season_wind_speed(gf(self.season_wind_speed()));
        let (x, z) = read_vector2(s, (self.season_wind_dir_x(), self.season_wind_dir_z()));
        self.set_season_wind_dir_x(x);
        self.set_season_wind_dir_z(z);
        self.set_wind_speed(gf(self.wind_speed()));
        let (x, z) = read_vector2(s, (self.wind_dir_x(), self.wind_dir_z()));
        self.set_wind_dir_x(x);
        self.set_wind_dir_z(z);
        self.set_prev_wind_speed(gf(self.prev_wind_speed()));
        let (x, z) = read_vector2(s, (self.prev_wind_dir_x(), self.prev_wind_dir_z()));
        self.set_prev_wind_dir_x(x);
        self.set_prev_wind_dir_z(z);
        self.set_next_wind_speed(gf(self.next_wind_speed()));
        let (x, z) = read_vector2(s, (self.next_wind_dir_x(), self.next_wind_dir_z()));
        self.set_next_wind_dir_x(x);
        self.set_next_wind_dir_z(z);
        if ver < 2 {
            let m = read_bounded_count(s, ::av_lib::load_save_help::MAX_VECTOR_COUNT)?;
            for _ in 0..m {
                read_vector2(s, (0.0, 0.0));
                read_vector2(s, (0.0, 0.0));
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
            }
            let mut tmp: Vec<Vec<u8>> = Vec::new();
            if !read_vec_vec_u8(s, &mut tmp) {
                return Err(LoadError::StreamError);
            }
            tmp.clear();
            if !read_vec_vec_u8(s, &mut tmp) {
                return Err(LoadError::StreamError);
            }
        }
        read_rz_random(s, &mut self.st.borrow_mut().random);
        self.set_wind_month(gi_u32(s, self.wind_month()));
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Serializable for WeatherSimulator {
    /// Writes version 2 as a u16, then every field from f50 to f1d8 in offset order: the grids, the rect count and rects, the random iterator, the vectors, and the random generator, through the serialization helpers.
    /// Returns true when the stream has no error.
    fn write(&self, s: &dyn OStream) -> bool {
        use ::av_lib::load_save_help::{write_random_iterator, write_rz_random, write_rz_rect, write_s3d_vector2};
        s.set_uint16(2);
        s.set_sint32(self.cell_count_x_value());
        s.set_sint32(self.cell_count_z_value());
        for c in [
            self.cell_width_x_value(),
            self.cell_width_z_value(),
            self.inv_cell_width_x(),
            self.inv_cell_width_z(),
            self.city_size_x(),
            self.city_size_z(),
        ] {
            s.set_float32(c);
        }
        for c in [
            self.city_cells_per_cell_x(),
            self.city_cells_per_cell_z(),
            self.weeks_per_cycle(),
            self.weeks_per_cycle_2(),
            self.temperature_radius(),
            self.current_season(),
        ] {
            s.set_sint32(c);
        }
        for c in [
            self.sea_temperature(),
            self.temperature_param_8c(),
            self.temperature_param_90(),
            self.ambient_temperature(),
        ] {
            s.set_float32(c);
        }
        write_vec_vec_u8(s, &self.st.borrow().temperature_map);
        write_vec_vec_bool(s, &self.st.borrow().sea_moderation_flags);
        {
            let rects_st = self.st.borrow();
            let rects = &rects_st.water_rects;
            s.set_uint32(rects.len().trunc::<u32>());
            let n = rects.len().trunc::<i32>();
            if n > 0 {
                for r in rects.iter().take(n.wrap::<usize>()) {
                    write_rz_rect(s, r);
                }
            }
        }
        write_random_iterator(s, &self.st.borrow().temperature_iterator);
        s.set_sint32(self.cells_per_week());
        s.set_sint32(self.sea_moderation_radius());
        for c in [self.sea_moderation_factor(), self.altitude_factor(), self.wind_factor()] {
            s.set_float32(c);
        }
        write_vec_vec_u8(s, &self.moisture_map.borrow());
        write_vec_vec_u8(s, &self.st.borrow().moisture_variation);
        for c in [
            self.current_humidity(),
            self.base_humidity(),
            self.humidity_param_170(),
            self.humidity_param_174(),
            self.moisture_slope_factor(),
            self.moisture_param_17c(),
            self.curvature_threshold(),
        ] {
            s.set_float32(c);
        }
        s.set_uint32(self.value_184());
        s.set_float32(self.season_wind_speed());
        write_s3d_vector2(s, &Vector2 { x: self.season_wind_dir_x(), y: self.season_wind_dir_z() });
        s.set_float32(self.wind_speed());
        write_s3d_vector2(s, &Vector2 { x: self.wind_dir_x(), y: self.wind_dir_z() });
        s.set_float32(self.prev_wind_speed());
        write_s3d_vector2(s, &Vector2 { x: self.prev_wind_dir_x(), y: self.prev_wind_dir_z() });
        s.set_float32(self.next_wind_speed());
        write_s3d_vector2(s, &Vector2 { x: self.next_wind_dir_x(), y: self.next_wind_dir_z() });
        write_rz_random(s, &self.st.borrow().random);
        s.set_sint32(self.wind_month().cast_signed());
        !s.get_error()
    }

    /// Sets f28 to 1, since the grids came from the save. A version above 2 fails.
    /// Reads the fields in write order. A grid, rect or wind count above the vector limit, or an element the record cannot supply, fails the read there.
    /// Versions 0 and 1 also carry a vector of wind entries (two 2D vectors each) and two byte grids, which are read and discarded.
    /// Then reads the random generator and f1d8. Returns true when the stream has no error.
    /// Counts and the version start at 0, so a failing stream leaves zeros.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_state_checked(s).is_ok()
    }

    framework::gzclsid! {
        /// Returns the class ID 0x2990c1bc.
        return CLSID_WEATHER_SIMULATOR
    }
}

/// `GetSint32` into a u32 field.
fn gi_u32(s: &dyn IStream, current: u32) -> u32 {
    let mut v = current.cast_signed();
    s.get_sint32(&mut v);
    v.cast_unsigned()
}

impl WeatherSimulatorInterface for WeatherSimulator {
    /// Runs once. Loads the tunables and registers the city-init notification when the message server exists. Reads the city (f30).
    /// Unless the grids came from a save (f28): sizes come from the city (size times 1/16 gives the cell counts for 16 m cells), with cell widths from the city's cell widths. f120 = cells / 8, and the grids are resized (temperature 127, moisture 64, flags false, variation 0), then `generate_moisture_variation` runs.
    /// Loads the terrain (f48) and creates the simulator (f38) with three agents (6, 5, 4), named for the simulator, with 2.
    /// Sets up the iterator over the grid (0 when empty) in mode 1, dirty, and reset(true). Then f120 = cells / f78, f168 = f16c and f94 = f88.
    fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        self.read_simulator_tunable_values();
        if let Some(ms2) = sl_ms2() {
            SUBSCRIPTIONS.add(&*ms2, &self.target());
        }
        if self.city.borrow().is_none() {
            let city = ctx().city();
            *self.city.borrow_mut() = Some(city);
        }
        let grids_ready = self.grids_from_save() != 0 && {
            let nx = self.cell_count_x_value();
            let nz = self.cell_count_z_value();
            if nx < 0 || nz < 0 {
                false
            } else {
                let (ux, uz) = (nx as usize, nz as usize);
                let fits_u8 = |g: &[Vec<u8>]| g.len() == ux && g.iter().all(|r| r.len() == uz);
                let st = self.st.borrow();
                fits_u8(&st.temperature_map)
                    && st.sea_moderation_flags.len() == ux
                    && st.sea_moderation_flags.iter().all(|r| r.len() == uz)
                    && fits_u8(&self.moisture_map.borrow())
                    && fits_u8(&st.moisture_variation)
            }
        };
        if !grids_ready {
            let city = self.city.borrow().clone().expect("+0x30 city");
            let sx = city.size_x();
            self.set_city_size_x(sx);
            let sz = city.size_z();
            self.set_city_size_z(sz);
            let cells_z_f = sz * 0.0625f32;
            let cells_x_f = 0.0625f32 * self.city_size_x();
            self.set_cell_count_x_value(cvtt(cells_x_f));
            self.set_cell_count_z_value(cvtt(cells_z_f));
            self.set_cell_width_x_value(16.0);
            self.set_cell_width_z_value(16.0);
            self.set_inv_cell_width_x(0.0625);
            self.set_inv_cell_width_z(0.0625);
            let city_cells_x = city.cell_width_x();
            self.set_city_cells_per_cell_x(cvtt(16.0f32 / city_cells_x).max(1));
            let cell_width_z_cur = self.cell_width_z_value();
            let city_width_z = city.cell_width_z();
            self.set_city_cells_per_cell_z(cvtt(cell_width_z_cur / city_width_z).max(1));
            let nx = self.cell_count_x_value();
            let nz = self.cell_count_z_value();
            self.set_cells_per_week(nx.wrapping_mul(nz) / 8);
            {
                let mut g_st = self.st.borrow_mut();
                let g = &mut g_st.temperature_map;
                g.resize(i64::from(nx).wrap::<usize>(), Vec::new());
                for row in g.iter_mut() {
                    row.resize(i64::from(nz).wrap::<usize>(), 127);
                }
            }
            {
                let mut g = self.moisture_map.borrow_mut();
                g.resize(i64::from(nx).wrap::<usize>(), Vec::new());
                for row in g.iter_mut() {
                    row.resize(i64::from(nz).wrap::<usize>(), 64);
                }
            }
            {
                let mut g_st = self.st.borrow_mut();
                let g = &mut g_st.sea_moderation_flags;
                g.resize(i64::from(nx).wrap::<usize>(), Vec::new());
                for row in g.iter_mut() {
                    row.resize(i64::from(nz).wrap::<usize>(), false);
                }
            }
            {
                let mut g_st = self.st.borrow_mut();
                let g = &mut g_st.moisture_variation;
                g.resize(i64::from(nx).wrap::<usize>(), Vec::new());
                for row in g.iter_mut() {
                    row.resize(i64::from(nz).wrap::<usize>(), 0);
                }
            }
            self.generate_moisture_variation();
        }
        if self.terrain_service.borrow().is_none() {
            let t = ctx().terrain();
            *self.terrain_service.borrow_mut() = Some(t);
        }
        if self.simulator.borrow().is_none() {
            let sim = ctx().simulator();
            *self.simulator.borrow_mut() = Some(sim.clone());
            let name = EngineString::from("cSC4WeatherSimulator");
            let target = self.target();
            sim.add_agent(Some(&target), 6, &name, 2);
            sim.add_agent(Some(&target), 5, &name, 2);
            sim.add_agent(Some(&target), 4, &name, 2);
        }
        let nx = self.cell_count_x_value();
        let nz = self.cell_count_z_value();
        {
            let mut it_st = self.st.borrow_mut();
            let it = &mut it_st.temperature_iterator;
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = if nx <= 0 { 0 } else { nx - 1 };
            it.rect.bottom = if nz <= 0 { 0 } else { nz - 1 };
            it.state = 1;
            if it.flags != 1 {
                // Sets the iterator's flags and state fields to 1.
                it.flags = 1;
                it.state = 1;
            }
            it.reset(true);
        }
        self.set_cells_per_week(nx.wrapping_mul(nz) / self.weeks_per_cycle());
        self.set_current_humidity(self.base_humidity());
        self.set_ambient_temperature(self.sea_temperature());
        self.set_initialized(true);
        true
    }

    /// Once initialized, drops the terrain, the simulator (after removing this target as its agent) and the city, and removes the city-init notification when the message server exists.
    /// Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        if self.terrain_service.borrow().is_some() {
            *self.terrain_service.borrow_mut() = None;
        }
        let sim = self.simulator.borrow().clone();
        if let Some(sim) = sim {
            sim.remove_agent_by_target(Some(&self.target()));
            *self.simulator.borrow_mut() = None;
        }
        if self.city.borrow().is_some() {
            *self.city.borrow_mut() = None;
        }
        if let Some(ms2) = sl_ms2() {
            SUBSCRIPTIONS.remove(&*ms2, &self.target());
        }
        self.set_initialized(false);
        true
    }

    /// Runs once, guarded by f29: calls `do_complete_simulation`.
    fn do_post_city_init(&self) -> bool {
        if self.post_city_init_done() != 0 {
            return true;
        }
        self.do_complete_simulation();
        self.set_post_city_init_done(1);
        true
    }
    /// Returns field f58.
    fn cell_width_x(&self) -> f32 {
        self.cell_width_x_value()
    }
    /// Returns the Z-axis width of one weather cell.
    fn cell_width_z(&self) -> f32 {
        self.cell_width_z_value()
    }
    /// Returns the number of weather cells along X.
    fn cell_count_x(&self) -> i32 {
        self.cell_count_x_value()
    }
    /// Returns the number of weather cells along Z.
    fn cell_count_z(&self) -> i32 {
        self.cell_count_z_value()
    }
    /// Converts a world position to weather cell coordinates by dividing X and Z by the cell widths and truncating toward zero.
    fn position_to_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = cvtt(x / self.cell_width_x_value());
        *out_z = cvtt(z / self.cell_width_z_value());
    }
    /// Converts weather cell coordinates to a world position by multiplying X and Z by the cell widths.
    fn cell_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.to_f32_lossy() * self.cell_width_x_value();
        *out_z = z.to_f32_lossy() * self.cell_width_z_value();
    }
    /// Scales the X index by the standard city cell dimensions for both outputs.
    /// The Z input is never read, so this is a known bug.
    fn cell_to_standard_city_cell(&self, x: i32, _a1: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = self.city_cells_per_cell_x().wrapping_mul(x);
        *out_z = x.wrapping_mul(self.city_cells_per_cell_z());
    }
    /// Integer-divides X and Z by the standard city cell width and height to get weather cell coordinates.
    /// A zero divisor panics.
    fn standard_city_cell_to_cell(&self, x: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = x / self.city_cells_per_cell_x();
        *out_z = z / self.city_cells_per_cell_z();
    }
    /// Returns the season index, computed as `(get_current_season_month() - 1) / 3`.
    fn get_current_season(&self) -> i32 {
        let month = WeatherSimulatorInterface::get_current_season_month(self);
        month.wrapping_sub(1) / 3
    }
    /// Returns the month (1-12) of the simulation date.
    /// If the city's hemisphere value is not 1, the month is shifted by six: `(m + 5) % 12 + 1`.
    /// Neither the date nor the city pointer is checked for null.
    fn get_current_season_month(&self) -> i32 {
        let city =
            self.city.borrow().clone().expect("cSC4WeatherSimulator +0x30 city null (the original does not test)");
        let hemisphere = city.get_world_hemisphere();
        let sim = self
            .simulator
            .borrow()
            .clone()
            .expect("cSC4WeatherSimulator +0x38 simulator null (the original does not test)");
        let date = sim.get_sim_date().expect("GetSimDate null (the original does not test)");
        let sim_month = date.month().cast_signed();
        if hemisphere == 1 {
            return sim_month;
        }
        let shifted = sim_month.wrapping_add(5);
        shifted.wrapping_sub((shifted / 12).wrapping_mul(12)).wrapping_add(1)
    }
    /// Simulates moisture over the terrain for the given rectangle, converted to moisture cells.
    /// The start coordinates are divided by 16 (truncating), and the end coordinates are rounded up with `(v + 15) / 16`.
    fn update_moisture(&self, rect: &GridRect<i32>) {
        if self.terrain_service.borrow().is_none() {
            return;
        }
        let r = GridRect {
            x1: rect.x1 / 16,
            y1: rect.y1 / 16,
            x2: rect.x2.wrapping_add(15) / 16,
            y2: rect.y2.wrapping_add(15) / 16,
        };
        self.simulate_moisture(&r);
    }
    /// Returns 0 before the simulator is initialised.
    /// Otherwise clamps the position to the grid, with the upper bound becoming size - 1, and scales it by the inverse cell width.
    /// Floors the result with a magic-number rounding trick, adding one more when that lands exactly on the value.
    /// Returns the moisture byte of that cell.
    fn get_moisture_value(&self, x: f32, z: f32) -> i32 {
        if !self.initialized() {
            return 0;
        }
        let floor = |v: f32| {
            let rounded = magic_bits(v + -0.5f32);
            let floor_val = rounded.wrapping_sub(1_262_485_504);
            let adjusted = rounded.wrapping_sub(1_262_485_503);
            if v == adjusted.to_f32_lossy() { adjusted } else { floor_val }
        };
        let mut x1 = x;
        if x1 < 0.0f32 {
            x1 = 0.0;
        } else {
            let size_x = self.city_size_x();
            if x1 >= size_x {
                x1 = size_x + -1.0f32;
            }
        }
        let mut x2 = z;
        if x2 < 0.0f32 {
            x2 = 0.0;
        } else {
            let size_z = self.city_size_z();
            if x2 >= size_z {
                x2 = size_z + -1.0f32;
            }
        }
        let cell_x = floor(x1 * self.inv_cell_width_x());
        let cell_z = floor(x2 * self.inv_cell_width_z());
        i32::from(self.moisture_map.borrow()[cell_x.wrap::<usize>()][cell_z.wrap::<usize>()])
    }
    /// Returns the moisture map.
    fn get_moisture_value_map_ptr(&self, out_ref_cell: &mut Option<Rc<RefCell<Vec<Vec<u8>>>>>) {
        *out_ref_cell = Some(self.moisture_map.clone());
    }
    /// Returns the moisture type: `get_moisture_value` shifted right by 4 (divided by 16).
    fn get_moisture_type(&self, x: f32, z: f32) -> i32 {
        let moisture_raw = WeatherSimulatorInterface::get_moisture_value(self, x, z).cast_unsigned();
        (moisture_raw >> 4).cast_signed()
    }
    /// Sets a manual moisture value over the area [x0, x1) x [z0, z1) in the variation map.
    /// The value is clamped to 0-255, scaled by 1.275, rounded to the nearest integer, and the low byte is stored.
    /// Corners are converted to cell indices using the inverse cell widths and truncated.
    /// A negative start is clamped to 0 and the end is not clamped; otherwise the end is clamped to count - 1.
    fn set_manual_moisture_addition(&self, x0: f32, z0: f32, x1: f32, z1: f32, moisture_value: f32) {
        let mut x5 = moisture_value;
        if x5 < 0.0f32 {
            x5 = 0.0;
        } else if x5 > 255.0f32 {
            x5 = 255.0;
        }
        let inv_x = self.inv_cell_width_x();
        let inv_z = self.inv_cell_width_z();
        let mut x_start = cvtt(x0 * inv_x);
        let mut z_start = cvtt(z0 * inv_z);
        let mut x_end = cvtt(x1 * inv_x);
        let z_end_f = z1 * inv_z;
        if x_start < 0 {
            x_start = 0;
        } else {
            let count_x = self.cell_count_x_value();
            if count_x <= x_end {
                x_end = count_x.wrapping_sub(1);
            }
        }
        let mut z_end = cvtt(z_end_f);
        if z_start < 0 {
            z_start = 0;
        } else {
            let count_z = self.cell_count_z_value();
            if count_z <= z_end {
                z_end = count_z.wrapping_sub(1);
            }
        }
        let moisture_byte = magic_bits(x5 * 1.275f32).trunc::<u8>();
        let mut g_st = self.st.borrow_mut();
        let g = &mut g_st.moisture_variation;
        while x_start < x_end {
            let mut z_cell = z_start;
            while z_cell < z_end {
                g[x_start.wrap::<usize>()][z_cell.wrap::<usize>()] = moisture_byte;
                z_cell += 1;
            }
            x_start += 1;
        }
    }
    /// Returns a constant humidity of `(1.0 - c) * 0.5 + c`, where `c` is a stored constant.
    /// The position is ignored.
    fn get_humidity(&self, _a0: f32, _a1: f32) -> f32 {
        let base = self.base_humidity();
        (1.0f32 - base) * 0.5f32 + base
    }
    /// If a buffer is given, writes the wind direction scaled to the wind speed into it.
    /// Always returns the wind speed.
    fn get_ambient_wind(&self, out_wind_dir: Option<&mut [f32; 2]>) -> f32 {
        let speed = self.wind_speed();
        if let Some(out) = out_wind_dir {
            out[0] = self.wind_dir_x();
            out[1] = self.wind_dir_z();
            ::av_lib::geometry_utilities::GeometryUtilities::scale_vector_2d(out, speed);
        }
        speed
    }
    /// Returns the ambient wind speed by delegating to `get_ambient_wind`.
    /// The cell coordinates are ignored.
    fn get_wind_at_cell(&self, _a0: i32, _a1: i32, out_wind_dir: Option<&mut [f32; 2]>) -> f32 {
        WeatherSimulatorInterface::get_ambient_wind(self, out_wind_dir)
    }
}

#[cfg(test)]
mod tests_grids;
#[cfg(test)]
mod tests_save;
#[cfg(test)]
mod tests_water_and_tunables;
