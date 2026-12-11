//! Occupant filter that accepts only surface networks.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::rc::{Rc, Weak};

use av_iface::*;

/// Mask of the low 16 bits of the network flag that marks a surface network.
pub const SURFACE_NETWORK_MASK: u16 = 0x1f4f;

pub struct SurfaceNetworkOccupantFilter {
    pub me: Weak<Self>,
}

impl SurfaceNetworkOccupantFilter {
    /// Construtor inline (contador 0).
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone() })
    }
}

impl Object for SurfaceNetworkOccupantFilter {
    // Interface queries and reference counting use the defaults, with no side effects.
    framework::interfaces! { SurfaceNetworkOccupantFilter {
        dyn OccupantFilterInterface,
        dyn Object,
    } }
}

impl OccupantFilterInterface for SurfaceNetworkOccupantFilter {
    /// Queries the occupant for the network occupant interface; without it, the result is false.
    /// Releases the reference and returns whether the network flag (read as 16 bits) has any surface-network bit set.
    fn is_occupant_included(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        let Some(net) = occ.as_network_occupant() else {
            return false;
        };
        net.get_network_flag().trunc::<u16>() & SURFACE_NETWORK_MASK != 0
    }
    /// Never includes an occupant type.
    fn is_occupant_type_included(&self, _t: u32) -> bool {
        false
    }
    /// Never includes a property holder.
    fn is_property_holder_included(&self, _p: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        false
    }
}
// Nothing to release beyond the base reference count, so the drop is empty.

// =============================================
// Minimap window: the window, minimap interface and message target roles in one object.
// =============================================

use std::cell::{Cell, RefCell};

use av_iface::BufferInterface;
use av_win::win::{WinInterface, WinRef, Window};
use framework::math::Rect;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface};

/// The minimap interface, obtained by querying the window.
pub const IID_WIN_MINI_MAP: u32 = 0xca31_8385;
/// sizeof (o layout do sc4skel).
pub const SIZEOF_WIN_MINI_MAP: usize = 0xa10;
/// Initial flags set by the constructor.
pub const DEFAULT_FLAGS: u32 = 7;
/// The nine messages subscribed to on init, in order; shutdown removes them in reverse order.
pub const NOTIFICATIONS: [u32; 9] = [
    <msg::TerrainEditB as MessageId>::ID,
    <msg::RectChangedB as MessageId>::ID,
    <msg::TerrainEditA as MessageId>::ID,
    <msg::ZoneChange as MessageId>::ID,
    <msg::ViewChanged as MessageId>::ID,
    <msg::ViewRotated as MessageId>::ID,
    <msg::CityPostInit as MessageId>::ID,
    <msg::CityPreShutdown as MessageId>::ID,
    <msg::ExemplarChanged as MessageId>::ID,
];
/// The same nine messages as a subscription list, in subscription order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![
    msg::TerrainEditB,
    msg::RectChangedB,
    msg::TerrainEditA,
    msg::ZoneChange,
    msg::ViewChanged,
    msg::ViewRotated,
    msg::CityPostInit,
    msg::CityPreShutdown,
    msg::ExemplarChanged,
];
/// The nine messages in the order shutdown unsubscribes them.
const SUBSCRIPTIONS_REVERSED: Subscriptions = subscriptions![
    msg::ExemplarChanged,
    msg::CityPreShutdown,
    msg::CityPostInit,
    msg::ViewRotated,
    msg::ViewChanged,
    msg::ZoneChange,
    msg::TerrainEditA,
    msg::RectChangedB,
    msg::TerrainEditB,
];
/// The two occupant messages, in subscription order.
const OCCUPANT_SUBSCRIPTIONS: Subscriptions = subscriptions![msg::OccupantInserted, msg::OccupantRemoved];
/// The two occupant messages, in unsubscription order.
const OCCUPANT_SUBSCRIPTIONS_REVERSED: Subscriptions = subscriptions![msg::OccupantRemoved, msg::OccupantInserted];
/// Occupant inserted/removed.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// Tick message.
pub const MSG_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// The network occupant type (`GetData3` of 0x99ef1142/3) and the IID `DoMessage` asks for
/// NetworkOccupantInterface with (`movl $0xa821ef94`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const OCCUPANT_TYPE_NETWORK: u32 = -948781160i32 as u32;
/// Key of the tunable instance: type and group in one 64-bit constant, instance 0x8a3dc82c.
/// The tunable values come from the resource manager's lookup for interface 0xa52160f5.
pub const TUNABLE_KEY_TYPE_GROUP: u64 = 7570385219634866250;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const TUNABLE_KEY_INSTANCE: u32 = -1976209620i32 as u32;
pub const TUNABLE_IID: u32 = 0xa521_60f5;
/// The exemplar's two ramps (`GetProperty`): terrain and water.
pub const PROP_TERRAIN_RAMP: u32 = 0xea35_73af;
pub const PROP_WATER_RAMP: u32 = 0x6b73_3233;
/// Lock/Unlock of the buffers: Init (`$0x8001`) and Update/RotateBlt (`$0x8040`).
pub const LOCK_INIT: u32 = 0x8001;
pub const LOCK_BLT: u32 = 0x8040;
/// The network occupant colour on the map (Update: `-3158075`).
pub const NETWORK_PIXEL: u32 = 0xffcf_cfc5;
/// Default colour, and the colours of zones 1 through 9, set on init.
pub const INIT_DEFAULT_ZONE_COLOR: u32 = 15037184;
pub const INIT_ZONE_COLORS: [u32; 9] = [60416, 60416, 60416, 7961087, 7961087, 7961087, 13089792, 13089792, 13089792];
/// The relief light: Y component 0x4213396d, and X is -1/sqrt(3) (sign from the rotation), multiplied by 63.75.
pub const LIGHT_Y_BITS: u32 = 0x4213_396d;
pub const LIGHT_X_BITS: i32 = -1089221318;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// The camera control as the minimap uses it: its rotation and its set-view-target-position operation.
pub trait MiniMapCamera {
    fn rotation(&self) -> i32;
    fn set_view_target_position(&self, p: &Vector3) -> bool;
}

/// The renderer's CameraControlImpl through its typed face.
struct RendererCamera(Rc<dyn CameraControlInterface>);
impl MiniMapCamera for RendererCamera {
    fn rotation(&self) -> i32 {
        self.0.get_rotation()
    }
    /// Sets the camera's view target position.
    fn set_view_target_position(&self, p: &Vector3) -> bool {
        self.0.set_view_target_position(p)
    }
}

/// `SL::spRenderer` as Render3DInterface: the av_iface slot keeps an `Rc<dyn Render3DInterface>` in the `dyn Any`
/// (convention of whoever writes it; the original reads the pointer without testing it).
fn renderer() -> Rc<dyn Render3DInterface> {
    ctx().renderer()
}

/// The renderer's camera control (`renderer().get_camera_control()`), as [`MiniMapCamera`].
fn camera() -> Rc<dyn MiniMapCamera> {
    let cc = renderer().get_camera_control().expect("GetCameraControl");
    Rc::new(RendererCamera(cc))
}

/// Adds the message target to the tick manager with priority 0 on city init, and removes it on city shutdown.
/// Does nothing if there is no tick manager.
fn atm_hook(target: Option<&Rc<dyn MessageTarget2Interface>>, add: bool) {
    let Some(atm) = ::av_lib::sl_accessor::atm_typed() else { return };
    if add {
        atm.add_tickable_object(target, 0);
    } else {
        atm.remove_tickable_object(target, 0);
    }
}

/// Zone map: owns the colour buffer, with its width and height.
#[derive(Default)]
pub struct TZMap {
    pub data: Option<Vec<u32>>,
    pub w: u32,
    pub h: u32,
}

impl TZMap {
    /// If the map already has these dimensions, returns true without changing anything.
    /// Otherwise frees the old buffer, stores the new dimensions and allocates w*h u32 values, zeroed.
    /// A negative product panics here.
    pub fn init(&mut self, w: u32, h: u32) -> bool {
        if self.data.is_some() && self.w == w && self.h == h {
            return true;
        }
        self.data = None;
        self.w = w;
        self.h = h;
        let n = (h.cast_signed()).wrapping_mul(w.cast_signed());
        assert!(n >= 0, "cTZMap::Init: new[] de {n} * 4 bytes");
        self.data = Some(vec![0; n.wrap::<usize>()]);
        true
    }
}

/// Number of 16-cell block rows (and row words) the original's dirty table holds: 32 covers cities up to 512x512
/// cells.
pub const DIRTY_ROWS: usize = 32;

/// Which 16 x 16-cell blocks of the minimap need repainting, one bit per block, 32 blocks to a word.
///
/// The original's table is [`DIRTY_ROWS`] words, one per block row, which covers cities up to 512 cells; every city it
/// opens (at most 256 cells) keeps exactly that table. A city wider than 512 cells gets as many words per row as its
/// block columns need, and a deeper one as many rows as its block rows.
#[derive(Clone, Debug)]
pub struct DirtyBlocks {
    words: Vec<u32>,
    words_per_row: usize,
}

impl Default for DirtyBlocks {
    fn default() -> Self {
        Self::for_city(0, 0)
    }
}

impl DirtyBlocks {
    /// The table for a city of `cells_x` x `cells_z` cells, all clean.
    pub fn for_city(cells_x: i32, cells_z: i32) -> Self {
        let blocks = |cells: i32| usize::try_from(cells).unwrap_or(0).div_ceil(16);
        let words_per_row = blocks(cells_x).div_ceil(32).max(1);
        let rows = blocks(cells_z).max(DIRTY_ROWS);
        Self { words: vec![0; rows * words_per_row], words_per_row }
    }

    /// The table's words, row by row.
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    fn rows(&self) -> usize {
        self.words.len() / self.words_per_row
    }

    /// Whether block `col` of block row `row` is dirty.
    pub fn is_dirty(&self, row: u32, col: u32) -> bool {
        let i = row as usize * self.words_per_row + (col >> 5) as usize;
        self.words.get(i).is_some_and(|w| (w >> (col & 31)) & 1 != 0)
    }

    /// Marks every block dirty.
    pub fn mark_all(&mut self) {
        self.words.fill(u32::MAX);
    }

    /// Marks every block clean.
    pub fn clear(&mut self) {
        self.words.fill(0);
    }

    /// Marks the 16x16 blocks covered by the rectangle as dirty: columns l>>4 to the last tracked column, rows t>>4 to
    /// the last tracked row, setting bit 1 << col in the row's word for the column.
    /// A negative column with row >= 1 falls into the previous row's word, using a wrapping shift by (col & 31) and
    /// col >> 5. Indices below zero are ignored rather than writing outside the table.
    /// Callers never pass negative values: they build the rectangle from occupant cells or unsigned values.
    pub fn invalidate(&mut self, r: &GridRect<i32>) {
        let last = |n: usize| i32::try_from(n).unwrap_or(i32::MAX) - 1;
        let right = (r.x2 >> 4).min(last(self.words_per_row * 32));
        let bottom = (r.y2 >> 4).min(last(self.rows()));
        let per_row = i64::try_from(self.words_per_row).unwrap_or(1);
        let mut row = r.y1 >> 4;
        while row <= bottom {
            let mut col = r.x1 >> 4;
            while col <= right {
                let idx = i64::from(row) * per_row + i64::from(col >> 5);
                if let Some(w) = usize::try_from(idx).ok().and_then(|i| self.words.get_mut(i)) {
                    *w |= 1u32.wrapping_shl(col.cast_unsigned());
                }
                col += 1;
            }
            row += 1;
        }
    }
}

/// Where a city's picture sits in the square map: the scale shift (cells per pixel as a power of two, negative to
/// enlarge), and the picture's top-left pixel and size.
///
/// The shift fits the city's larger side to the map, and the picture is centred. An original city (square, a power of
/// two cells on a power-of-two map) fills the map from its corner, exactly as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TzPicture {
    pub shift: i32,
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl TzPicture {
    /// The picture of a city of `cells_x` x `cells_z` cells on a map `side` pixels square.
    pub fn of(cells_x: u32, cells_z: u32, side: u32) -> TzPicture {
        let shift = tz_scale_shift(cells_x.max(cells_z), side);
        let scaled = |cells: u32| {
            if shift >= 0 { cells >> shift.cast_unsigned() } else { cells << shift.unsigned_abs() }.min(side)
        };
        let (width, height) = (scaled(cells_x), scaled(cells_z));
        TzPicture { shift, left: (side - width) / 2, top: (side - height) / 2, width, height }
    }

    /// The share of the map's side the picture covers along x and z: 1 for an original city.
    pub fn fill(&self, side: u32) -> [f32; 2] {
        if side == 0 {
            return [1.0, 1.0];
        }
        [self.width.to_f32_lossy() / side.to_f32_lossy(), self.height.to_f32_lossy() / side.to_f32_lossy()]
    }
}

/// Shrinks one 16 x 16-cell block (`src`, row by row) by `2^shift` cells per pixel side, for shifts of 3 and more,
/// into `dst` (rows of `stride` pixels): each pixel is the mean colour of its cells. From shift 4 on the whole block is
/// one pixel. `dst` starts at the block's first pixel.
pub fn downsample_block(dst: &mut [u32], stride: usize, src: &[u32; 256], shift: i32) {
    let step = 1usize << shift.clamp(0, 4);
    let n = 16 / step;
    let count = (step * step) as u32;
    for pr in 0..n {
        for pc in 0..n {
            let mut sum = [0u32; 3];
            for z in pr * step..(pr + 1) * step {
                for x in pc * step..(pc + 1) * step {
                    let p = src[z * 16 + x];
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += (p >> (16 - 8 * c)) & 0xff;
                    }
                }
            }
            let mean = sum.map(|t| (t + count / 2) / count);
            if let Some(d) = dst.get_mut(pr * stride + pc) {
                *d = mean[0] << 16 | mean[1] << 8 | mean[2];
            }
        }
    }
}

/// Returns the smaller side reduced to its largest power of two, by clearing the lowest set bit until one remains.
pub fn mini_map_size(l: i32, t: i32, r: i32, b: i32) -> i32 {
    let w = r.wrapping_sub(l);
    let h = b.wrapping_sub(t);
    let mut v = if h > w { w } else { h };
    loop {
        let n = v.wrapping_sub(1) & v;
        if n == 0 {
            break;
        }
        v = n;
    }
    v
}

/// Returns the shift exponent between the city's cell count and the map's side.
/// Positive means shift right until it fits (reduce); negative means shift left until it reaches the size (enlarge).
pub fn tz_scale_shift(cells: u32, size: u32) -> i32 {
    let mut v = cells;
    let mut n = 0i32;
    if v > size {
        loop {
            v = ((v.cast_signed()) >> 1).cast_unsigned();
            n += 1;
            if v <= size {
                break;
            }
        }
    } else if v < size {
        loop {
            v <<= 1;
            n -= 1;
            if v >= size {
                break;
            }
        }
    }
    n
}

/// The rounding by `x + 1.5*2^23` (0x4b400000) with the tie fix-up of
/// `UpdateTerrainAndZoneMap`: `floor` of `v` in f32, in the original's order.
fn floor_magic(v: f32) -> i32 {
    let t = (v + -0.5f32) + 12582912.0f32;
    let a = (t.to_bits().cast_signed()).wrapping_sub(0x4b40_0000);
    let b = a.wrapping_add(1);
    if v == b.to_f32_lossy() { b } else { a }
}

fn clamp_byte(v: i32) -> usize {
    if (v.cast_unsigned()) >= 256 { if v < 0 { 0 } else { 255 } } else { v.wrap::<usize>() }
}

/// Colour of one vertex during the terrain and zone update: terrain palette indexed by floor((alt - sea) * 0.2) + 64, shaded by the normal (Y flattened by 0.4) against the light (lx, `LIGHT_Y`, lz).
/// Below sea level the normal is (0, 1, 0). Then the water palette, indexed by floor(depth), is mixed by its alpha.
/// The normal is only read above sea level.
pub fn shade_vertex(
    alt: f32,
    sea: f32,
    normal: impl FnOnce() -> Vector3,
    lx: f32,
    lz: f32,
    depth: f32,
    terrain_pal: &[u32; 256],
    water_pal: &[u32; 256],
) -> u32 {
    let d = alt - sea;
    let s = d * 0.2f32;
    let ti = clamp_byte(floor_magic(s).wrapping_add(64));
    let pal = terrain_pal[ti];
    let (nx, ny, nz);
    if d >= 0.0 {
        let n = normal();
        let x = n.x;
        let y = n.y * 0.4f32;
        let xy = x * x + y * y;
        let z = n.z;
        let inv = 1.0f32 / (z * z + xy).sqrt();
        nx = x * inv;
        ny = y * inv;
        nz = inv * z;
    } else {
        nz = 0.0f32;
        nx = 0.0f32;
        ny = 1.0f32;
    }
    let ly = f32::from_bits(LIGHT_Y_BITS);
    let dot = (nx * lx + ny * ly) + nz * lz;
    let light = ((((dot + 127.75f32) + dot.abs()) + 12582912.0f32).to_bits().cast_signed())
        .wrapping_sub(0x4b40_0000)
        .cast_unsigned();
    let lit = ((pal & 0xff00ff).wrapping_mul(light).wrapping_add(0x0080_0080) & 0xff00_ff00)
        | ((pal & 0xff00).wrapping_mul(light).wrapping_add(0x8000) & 0x00ff_0000);
    let wi = clamp_byte(floor_magic(depth));
    let mut out = lit >> 8;
    let w = water_pal[wi];
    let a = w >> 24;
    if a != 0 {
        let rb = out & 0xff00ff;
        let hi = ((rb << 8).wrapping_add((w & 0xff00ff).wrapping_sub(rb).wrapping_mul(a)).wrapping_add(0x0080_0080))
            & 0xff00_ff00;
        let g = out & 0xff00;
        let px = ((g << 8).wrapping_add((w & 0xff00).wrapping_sub(g).wrapping_mul(a)).wrapping_add(0x8000)
            & 0x00ff_0000)
            | hi;
        out = px >> 8;
    }
    out
}

/// Mixes the overlay over the map: a is the map, b the overlay, with alpha as coverage.
/// Channels saturate and the result's alpha is 0xff.
pub fn blend_overlay(a: u32, b: u32) -> u32 {
    let k = 256 - (b >> 24);
    let mut r = (((a & 0xff0000).wrapping_mul(k).wrapping_add(0x80_0000)) >> 8).wrapping_add(b & 0xff0000) & 0x1ff_0000;
    let mut g = (((a & 0xff00).wrapping_mul(k).wrapping_add(0x8000)) >> 8).wrapping_add(b & 0xff00) & 0x7ff00;
    let bl = ((a & 0xff).wrapping_mul(k).wrapping_add(128)) >> 8;
    if r >= 0xff0000 {
        r = 0xff0000;
    }
    let mut bb = bl + (b & 0xff);
    if g >= 0xff00 {
        g = 0xff00;
    }
    if bb >= 255 {
        bb = 255;
    }
    g | r | bb | 0xff00_0000
}

/// Returns the row step, column step and starting offset in elements (to subtract) for the source, for rotation rot.
pub fn rotate_steps(stride: i32, n: u32, rot: i32) -> (i32, i32, i32) {
    let (row, col) = match rot {
        3 => (1, stride.wrapping_neg()),
        2 => (stride.wrapping_neg(), -1),
        1 => (-1, stride),
        _ => (stride, 1),
    };
    let m = n.wrapping_sub(1).cast_signed();
    let off = ((row >> 31) & m).wrapping_mul(row).wrapping_add(((col >> 31) & m).wrapping_mul(col));
    (row, col, off)
}

/// Locks the buffer, copies the n x n block of src (stride in u32) rotated by rot into the buffer's rows with alpha 0xff, then unlocks it.
/// src is the whole slice and base is the index of the element where the block starts.
// The locked surface bytes are written through `write_unaligned` only.
#[allow(clippy::cast_ptr_alignment)]
pub fn rotate_blt(buf: &dyn BufferInterface, src: &[u32], base: isize, stride: i32, n: u32, rot: i32) {
    let (row, col, off) = rotate_steps(stride, n, rot);
    if !buf.lock(LOCK_BLT) {
        return;
    }
    let bits = buf.get_color_surface_bits();
    let pitch = buf.get_color_surface_stride().cast_unsigned() as usize;
    if n != 0 {
        let mut s = base - off as isize;
        for r in 0..n as usize {
            let mut p = s;
            for i in 0..n as usize {
                let v = src[p.cast_unsigned()] | 0xff00_0000;
                #[allow(clippy::multiple_unsafe_ops_per_block)]
                // one pointer chain over a locked surface (add, add, access); naming each intermediate pointer would not add information
                // SAFETY: the buffer is locked and has n rows of `pitch` bytes (the original trusts it).
                unsafe {
                    (bits.add(r * pitch).cast::<u32>()).add(i).write_unaligned(v);
                };
                p += col as isize;
            }
            s += row as isize;
        }
    }
    buf.unlock(LOCK_BLT);
}

/// WinMiniMap (sizeof 0xa10).
pub struct WinMiniMap {
    pub base: Window,
    pub me: Weak<Self>,
    st: RefCell<MiniMapState>,
    /// The map image.
    pub buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Second image buffer for the overlay.
    pub overlay: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Zone colours (16).
    pub zone_colors: RefCell<Vec<u32>>,
    pub tz_map: RefCell<TZMap>,
    /// The 16 x 16-cell blocks to repaint.
    pub dirty_blocks: RefCell<DirtyBlocks>,
    /// Where the city's picture sits in the map (`InitTZMap`).
    pub picture: Cell<TzPicture>,
    /// Terrain and water palettes.
    pub terrain_palette: RefCell<[u32; 256]>,
    pub water_palette: RefCell<[u32; 256]>,
    /// 2 bits per cell: checked / has network
    pub network_bits: RefCell<Vec<u32>>,
}

/// Plain-data members of `WinMiniMap`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct MiniMapState {
    /// Bit set: bit 0 zones, bit 1 networks, bit 3 overlay only, bit 4 situation.
    flags: u32,
    /// Side of the map, a power of 2.
    size: i32,
    /// City cells, along x and z.
    cells_x: i32,
    cells_z: i32,
    /// Time accumulated between ticks.
    tick_accum: f32,
    /// City has started, terrain is dirty, map is dirty, invalidate is set,
    /// dragging is in progress, occupant messages are hooked.
    city_init: bool,
    terrain_dirty: bool,
    map_dirty: bool,
    needs_invalidate: bool,
    dragging: bool,
    occupants_hooked: bool,
    /// Blink state of the situation marker (`Paint` toggles it on every paint).
    marker_blink: bool,
    /// Scale exponent (`InitTZMap`).
    scale_shift: i32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<MiniMapState>();
};

crate::plain_state::plain_state_accessors!(WinMiniMap, st, {
    flags / put_flags: u32,
    size / put_size: i32,
    cells_x / put_cells_x: i32,
    cells_z / put_cells_z: i32,
    tick_accum / put_tick_accum: f32,
    city_init / put_city_init: bool,
    terrain_dirty / put_terrain_dirty: bool,
    map_dirty / put_map_dirty: bool,
    needs_invalidate / put_needs_invalidate: bool,
    dragging / put_dragging: bool,
    occupants_hooked / put_occupants_hooked: bool,
    marker_blink / put_marker_blink: bool,
    scale_shift / put_scale_shift: i32,
});

thread_local! {
    /// The minimaps this crate created, kept typed next to the window handles they are held through.
    static MINI_MAPS: av_iface::concrete_slot::ConcreteSlot<WinMiniMap> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl WinMiniMap {
    /// Creates the minimap window with flags 7, zeroed display state, 16 zeroed colours, no zone map and an empty dirty-bit vector.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            base: Window::new(),
            me: me.clone(),
            st: RefCell::new(MiniMapState {
                flags: DEFAULT_FLAGS,
                size: 0,
                cells_x: 0,
                cells_z: 0,
                tick_accum: 0.0,
                city_init: false,
                terrain_dirty: false,
                map_dirty: false,
                needs_invalidate: false,
                dragging: false,
                occupants_hooked: false,
                marker_blink: false,
                scale_shift: 0,
            }),
            buffer: RefCell::new(None),
            overlay: RefCell::new(None),
            zone_colors: RefCell::new(vec![0; 16]),
            tz_map: RefCell::new(TZMap::default()),
            dirty_blocks: RefCell::new(DirtyBlocks::default()),
            picture: Cell::new(TzPicture::default()),
            terrain_palette: RefCell::new([0; 256]),
            water_palette: RefCell::new([0; 256]),
            network_bits: RefCell::new(Vec::new()),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        MINI_MAPS.with(|s| s.publish(&rc));
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn WinMiniMapInterface>));
        rc
    }

    /// The minimap behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinMiniMap>> {
        MINI_MAPS.with(|s| s.get(handle))
    }

    fn target2(&self) -> Option<Rc<dyn MessageTarget2Interface>> {
        self.me.upgrade().map(|r| r as Rc<dyn MessageTarget2Interface>)
    }

    /// Fills the dirty blocks with all ones (`u32::MAX`) and sets terrain dirty and map dirty to 1
    /// (the common end of several functions).
    fn invalidate_all(&self) {
        self.dirty_blocks.borrow_mut().mark_all();
        self.put_terrain_dirty(true);
        self.put_map_dirty(true);
    }

    /// The `IsVisible` / `GetParentWin` loop of Update and `DoMessage`: an invisible window in the chain
    /// frees the map and returns false.
    fn visible_chain_or_free(&self) -> bool {
        let mut w: Option<WinRef> = self.me.upgrade().map(|r| r as WinRef);
        while let Some(x) = w {
            if !x.is_visible() {
                self.tz_map.borrow_mut().data = None;
                return false;
            }
            w = x.get_parent_win();
        }
        true
    }

    /// Reads the colour ramps of the tunable instance into the palettes, 256 colours each.
    /// The terrain palette has its alpha cleared (masked with 0x00ffffff). Always invalidates everything at the end.
    pub fn load_tunable_values(&self) {
        if let Some((terrain, water)) = tunable_ramps() {
            if let Some(r) = terrain {
                let mut p = self.terrain_palette.borrow_mut();
                ::av_advisors::n_ui::interpolate_ramp_to_palette(&mut p[..], 256, &r, r.len().trunc::<i32>());
                for v in p.iter_mut() {
                    *v &= 0x00ff_ffff;
                }
            }
            if let Some(r) = water {
                let mut p = self.water_palette.borrow_mut();
                ::av_advisors::n_ui::interpolate_ramp_to_palette(&mut p[..], 256, &r, r.len().trunc::<i32>());
            }
        }
        self.invalidate_all();
    }

    pub fn init_tz_map(&self) {
        let Some(city) = ctx().try_city() else { return };
        let cx = city.cell_count_x().cast_unsigned();
        let cz = city.cell_count_z();
        if (cx.cast_signed()) <= 0 || cz <= 0 {
            return;
        }
        let s = self.size().cast_unsigned();
        self.tz_map.borrow_mut().init(s, s);
        let picture = TzPicture::of(cx, cz.cast_unsigned(), s);
        self.picture.set(picture);
        self.put_scale_shift(picture.shift);
        *self.dirty_blocks.borrow_mut() = DirtyBlocks::for_city(cx.cast_signed(), cz);
        self.invalidate_all();
    }

    pub fn hook_occupant_messages(&self) {
        if self.occupants_hooked() || !self.city_init() {
            return;
        }
        if self.flags() & 2 != 0 {
            let ms2 = sl_ms2().expect("SL::spMS2");
            let t = self.target2().expect("this");
            OCCUPANT_SUBSCRIPTIONS.add(&*ms2, &t);
        }
        self.put_occupants_hooked(true);
    }

    /// Removes the two occupant message subscriptions, removed first, then inserted.
    pub fn unhook_occupant_messages(&self) {
        if !self.occupants_hooked() {
            return;
        }
        if self.flags() & 2 != 0 {
            let ms2 = sl_ms2().expect("SL::spMS2");
            let t = self.target2().expect("this");
            OCCUPANT_SUBSCRIPTIONS_REVERSED.remove(&*ms2, &t);
        }
        self.put_occupants_hooked(false);
    }

    pub fn on_city_init(&self) {
        if self.city_init() {
            return;
        }
        self.put_city_init(true);
        self.init_tz_map();
        let city = ctx().city();
        let x = city.cell_count_x();
        let z = city.cell_count_z();
        self.put_cells_x(x);
        self.put_cells_z(z);
        let words = (x.wrapping_mul(z) << 1).wrapping_add(31) >> 5;
        self.network_bits.borrow_mut().resize(words.cast_unsigned() as usize, 0);
        atm_hook(self.target2().as_ref(), true);
        self.hook_occupant_messages();
    }

    pub fn on_city_shutdown(&self) {
        if !self.city_init() {
            return;
        }
        self.unhook_occupant_messages();
        atm_hook(self.target2().as_ref(), false);
        self.tz_map.borrow_mut().data = None;
        self.put_city_init(false);
        self.put_cells_x(0);
        self.put_cells_z(0);
    }

    pub fn invalidate_tz_map_rect(&self, r: &GridRect<i32>) {
        self.dirty_blocks.borrow_mut().invalidate(r);
        self.put_terrain_dirty(true);
        self.put_map_dirty(true);
    }

    /// Converts the window point to (u, v) in [-0.5, 0.5], rotates it by the camera's rotation, maps it to [0, 1] and scales it by the city's size.
    /// The height comes from the terrain. Sets the camera's view target to the result.
    pub fn center_on_map_point(&self, x: i32, y: i32) -> bool {
        let city = ctx().city();
        let terrain = ctx().terrain();
        let rot = camera().rotation();
        let fill = self.picture.get().fill(self.size().cast_unsigned());
        let (fx, fz) = map_point_fraction(x, y, self.get_w(), self.get_h(), rot, fill);
        let px = city.size_x() * fx;
        let pz = city.size_z() * fz;
        let py = terrain.get_altitude(px, pz);
        camera().set_view_target_position(&Vector3 { x: px, y: py, z: pz })
    }

    /// For each dirty 16x16 block, reads the altitudes and depths (stride 16) and computes the colour of each vertex with `shade_vertex`.
    /// Paints zones on top where the zone flag 1 is set and the zone colour is non-null, then resamples to the map with the scale exponent, at the picture's place.
    /// Clears the update flag and the dirty blocks.
    pub fn update_terrain_and_zone_map(&self) {
        let Some(t) = ctx().try_terrain() else { return };
        let cx = t.cell_count_x().cast_unsigned();
        let cz = t.cell_count_z().cast_unsigned();
        let rows = (cz.cast_signed()) >> 4;
        let sea = t.get_sea_level();
        let rot = camera().rotation();
        let mut lxb = (rot << 31).wrapping_add(LIGHT_X_BITS);

        let lz = if rot & 2 == 0 {
            -f32::from_bits(LIGHT_Y_BITS)
        } else {
            lxb ^= i32::MIN;
            f32::from_bits(LIGHT_Y_BITS)
        };
        let grid = ctx().zone_manager().get_zone_grid().expect("GetZoneGrid");
        let gdata = grid.get_grid_data();
        let lx = f32::from_bits(lxb.cast_unsigned()) * 63.75f32;
        let tpal = *self.terrain_palette.borrow();
        let wpal = *self.water_palette.borrow();
        let flags = self.flags();
        let mut alt = [0f32; 256];
        let mut dep = [0f32; 256];
        let mut out = [0u32; 256];
        let cols = cx >> 4;
        for br in 0..rows.max(0).cast_unsigned() {
            for bc in 0..cols {
                if !self.dirty_blocks.borrow().is_dirty(br, bc) {
                    continue;
                }
                let x0 = (bc << 4).cast_signed();
                let z0 = (br << 4).cast_signed();
                let rect = GridRect { x1: x0, y1: z0, x2: x0 | 0xf, y2: z0 + 15 };
                t.get_altitudes(&rect, &mut alt, 16, 1);
                t.get_water_depths(&rect, &mut dep, 16, 1);
                for z in 0..16usize {
                    for x in 0..16usize {
                        let (vx, vz) = (x0.cast_unsigned() + x.trunc::<u32>(), z0.cast_unsigned() + z.trunc::<u32>());
                        out[z * 16 + x] = shade_vertex(
                            alt[z * 16 + x],
                            sea,
                            || {
                                let mut n = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
                                t.get_vertex_normal(vx, vz, &mut n);
                                n
                            },
                            lx,
                            lz,
                            dep[z * 16 + x],
                            &tpal,
                            &wpal,
                        );
                    }
                }
                if flags & 1 != 0 {
                    let g = &gdata;
                    let zc = self.zone_colors.borrow();
                    for x in 0..16usize {
                        let row = &g[x + x0.wrap::<usize>()];
                        for z in 0..16usize {
                            if out[z * 16 + x] <= 0x00ff_ffff {
                                let zone = row[z + z0.wrap::<usize>()].get() as isize;
                                let c = usize::try_from(zone).ok().and_then(|i| zc.get(i)).copied().unwrap_or(0);
                                if c != 0 {
                                    out[z * 16 + x] = c;
                                }
                            }
                        }
                    }
                }
                let sh = self.scale_shift();
                let k = (sh + 4).cast_unsigned();
                let n = 256u32 >> k;
                let picture = self.picture.get();
                let mut m = self.tz_map.borrow_mut();
                let mw = m.w as usize;
                let stride = i64::from(self.size() << 2);
                if let Some(d) = m.data.as_mut() {
                    let row = picture.top as usize + ((br << 8) >> k) as usize;
                    let at = mw * row + picture.left as usize + ((bc << 8) >> k) as usize;
                    let Some(dst) = d.get_mut(at..) else { continue };
                    match sh {
                        -2 => crate::misc::upsample16(dst, stride, &out, 64, n, n),
                        -1 => crate::misc::upsample4(dst, stride, &out, 64, n, n),
                        0 => crate::misc::downsample1(dst, stride, &out, 64, n, n),
                        1 => crate::misc::downsample4(dst, stride, &out, 64, n, n),
                        2 => crate::misc::downsample16(dst, stride, &out, 64, n, n),
                        // A city of more than 512 cells, or a smaller map: shrink harder.
                        3.. => downsample_block(dst, mw, &out, sh),
                        _ => {}
                    }
                }
            }
        }
        self.put_terrain_dirty(false);
        self.dirty_blocks.borrow_mut().clear();
    }

    /// For each cell in the surface-network pass, skips cells already checked (tracked by the even bits of the vector).
    /// Asks the occupant manager for the first occupant on the cell, using a surface-network filter.
    /// Cells that have a network are painted with `NETWORK_PIXEL` on the map.
    fn mark_networks(&self, cx: i32, cz: i32) {
        let om = ctx().occupant_manager();
        let filter: Rc<dyn OccupantFilterInterface> = SurfaceNetworkOccupantFilter::new();
        framework::refcount::add_ref(&*filter); // Adds a reference to the filter.
        let size = self.size().cast_unsigned();
        let k = (self.scale_shift() + 4).cast_unsigned();
        let picture = self.picture.get();
        let w = self.cells_x().cast_unsigned();
        let mut m = self.tz_map.borrow_mut();
        let Some(map) = m.data.as_mut() else { return };
        let mut bits = self.network_bits.borrow_mut();
        for z in 0..cz.max(0) {
            for x in 0..cx.max(0) {
                let cell = w.wrapping_mul(z.cast_unsigned()).wrapping_add(x.cast_unsigned());
                let row = ((z.cast_unsigned()) << 4).wrapping_shr(k).wrapping_add(picture.top).wrapping_mul(size);
                let wi = (cell >> 4 & 0x7ff_ffff) as usize;
                let s = cell.wrapping_mul(2) & 0x1e;
                let checked = 1u32 << s;
                let has = checked << 1;
                let mut v = bits[wi];
                if (v >> s) & 1 == 0 {
                    bits[wi] = v & !has;
                    let mut occ = None;
                    if om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, Some(&filter)) {
                        bits[wi] |= has;
                        drop(occ);
                    }
                    v = checked | bits[wi];
                    bits[wi] = v;
                }
                if v & has != 0 {
                    let i = ((x.cast_unsigned()) << 4).wrapping_shr(k).wrapping_add(picture.left).wrapping_add(row)
                        as usize;
                    if let Some(p) = map.get_mut(i) {
                        *p = NETWORK_PIXEL;
                    }
                }
            }
        }
    }
}

// ---- Paint (sheet R-O0-04b) ------------------------------------------------------------------

/// The 4x4 dither matrix used when converting to ARGB4444.
pub const DITHER_MAT: [[u32; 4]; 4] = [
    [0x0000_0000, 0x0800_0000, 0x0200_0000, 0x0a00_0000],
    [0x0c00_0000, 0x0400_0000, 0x0e00_0000, 0x0600_0000],
    [0x0300_0000, 0x0b00_0000, 0x0100_0000, 0x0900_0000],
    [0x0f00_0000, 0x0700_0000, 0x0d00_0000, 0x0500_0000],
];
/// The target's color type that `Paint` converts by hand: ARGB4444.
pub const COLOR_TYPE_ARGB4444: u32 = 7;
/// Lock/Unlock do mapa no caminho do Blt (`$0x8010`).
pub const LOCK_PAINT_BLT: u32 = 0x8010;
/// The colors of the situation marker (`cmovel`: blink off -> 0xffc00000).
pub const MARKER_COLOR_OFF: u32 = 0xffc0_0000;
pub const MARKER_COLOR_ON: u32 = 0xffff_4040;

/// Converts one pixel to ARGB4444. Each channel is `c * 0xf1f1f1 + DITHER_MAT[row & 3][col & 3]` in u32, keeping the top 4 bits. Alpha is 0xf.
/// `row` and `col` are descending counters (height..1, width..1).
pub fn dither_pixel(c: u32, row: u32, col: u32) -> u16 {
    let d = DITHER_MAT[(row & 3) as usize][(col & 3) as usize];
    let r = ((c >> 16) & 0xff).wrapping_mul(0xf1f1f1).wrapping_add(d);
    let g = ((c >> 8) & 0xff).wrapping_mul(0xf1f1f1).wrapping_add(d);
    let b = (c & 0xff).wrapping_mul(0xf1f1f1).wrapping_add(d);
    (((r >> 20) & 0xf00).wrapping_add((b >> 28) | ((g >> 24) & 0xf0)).wrapping_add(0xf000)) as u16
}

/// Converts `h` rows of `w` pixels from `src` (row step `src_stride & !3`, unsigned) into `dst` (row step `dst_stride & !1`).
/// A zero `w` or `h` returns immediately instead of reading past the buffer.
///
/// # Safety
/// `src` must be readable and `dst` writable for `h` rows of `w` pixels at the given strides, and the two
/// buffers must not overlap.
// Both surfaces are accessed through `read_unaligned` / `write_unaligned` only.
#[allow(clippy::cast_ptr_alignment)]
pub unsafe fn dither_rgb8_to_argb4(dst: *mut u8, dst_stride: i64, src: *const u8, src_stride: i32, w: i32, h: i32) {
    if w == 0 || h == 0 {
        return;
    }
    let sstep = (src_stride & !3).cast_unsigned() as usize;
    let dstep = (dst_stride & !1).wrap::<isize>();
    let (mut s, mut d) = (src, dst);
    let mut row = h.cast_unsigned();
    loop {
        let mut col = w.cast_unsigned();
        let mut i = 0usize;
        loop {
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // one pointer chain over a locked surface (add, add, access); naming each intermediate pointer would not add information
            // SAFETY: the bounds belong to the caller (the original trusts the Lock).
            let c = unsafe { (s.cast::<u32>()).add(i).read_unaligned() };
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // one pointer chain over a locked surface (add, add, access); naming each intermediate pointer would not add information
            // SAFETY: the bounds belong to the caller; `d` has the same pixel count as `s`.
            unsafe {
                (d.cast::<u16>()).add(i).write_unaligned(dither_pixel(c, row, col));
            };
            i += 1;
            col = col.wrapping_sub(1);
            if col == 0 {
                break;
            }
        }
        s = s.wrapping_add(sstep);
        d = d.wrapping_offset(dstep);
        row = row.wrapping_sub(1);
        if row == 0 {
            break;
        }
    }
}

use framework::cast::*;
pub use framework::x86::cvttss2si as cvtt;

/// Maps a corner of the visible area. The terrain point `(x, z)` becomes `(x / (size_x - 1) - 0.5, z / (size_z - 1) - 0.5)`, then is rotated by the camera (bit 0: `(v, -u)`, bit 1: both negated).
/// The result is `floor((a + 0.5) * (side - 1))` (side as u32) plus the top-left corner of the area (`left`, `top`), in f32.
pub fn view_corner(x: f32, z: f32, size_x: f32, size_z: f32, rot: i32, side: i32, left: i32, top: i32) -> (f32, f32) {
    view_corner_filled(x, z, size_x, size_z, rot, side, left, top, [1.0, 1.0])
}

/// [`view_corner`] for a picture that covers the share `fill` of the map's side on each axis (centred), as a city that
/// is not square or not a power of two cells draws: the centred point is scaled by it before the rotation. A fill of 1
/// (an original city) leaves every result as [`view_corner`]'s.
#[allow(clippy::too_many_arguments)]
pub fn view_corner_filled(
    x: f32,
    z: f32,
    size_x: f32,
    size_z: f32,
    rot: i32,
    side: i32,
    left: i32,
    top: i32,
    fill: [f32; 2],
) -> (f32, f32) {
    let u = (x / (size_x + -1.0f32) + -0.5f32) * fill[0];
    let v = (z / (size_z + -1.0f32) + -0.5f32) * fill[1];
    let (mut a, mut b) = if rot & 1 == 0 { (u, v) } else { (v, -u) };
    if rot & 2 != 0 {
        a = -a;
        b = -b;
    }
    let n = (side.cast_unsigned()).wrapping_sub(1).to_f32_lossy();
    let px = floor_magic((a + 0.5f32) * n).wrapping_add(left).to_f32_lossy();
    let py = floor_magic((b + 0.5f32) * n).wrapping_add(top).to_f32_lossy();
    (px, py)
}

/// Computes the rectangle of the situation marker. The position is rotated (bit 0: `(z, size_z - x)`, bit 1: `(size_x - x, size_z - z)`) and scaled by the relative area (`w * x / size_x`, `h * z / size_z`).
/// The result is `(x-1, z-1, x+1, z+1)`. A picture that does not fill the map (`fill` below 1 on an axis: a city that is
/// not square, or not a power of two cells) is centred: the position is taken from the city's centre, scaled by the
/// fill on its own axis and then rotated.
pub fn situation_marker(pos: [f32; 3], size_x: f32, size_z: f32, rot: i32, w: i32, h: i32, fill: [f32; 2]) -> [f32; 4] {
    if fill != [1.0, 1.0] {
        let mut u = (pos[0] / size_x - 0.5) * fill[0];
        let mut v = (pos[2] / size_z - 0.5) * fill[1];
        if rot & 1 != 0 {
            (u, v) = (v, -u);
        }
        if rot & 2 != 0 {
            (u, v) = (-u, -v);
        }
        let (px, pz) = (w.to_f32_lossy() * (u + 0.5), h.to_f32_lossy() * (v + 0.5));
        return [px + -1.0f32, pz + -1.0f32, px + 1.0f32, pz + 1.0f32];
    }
    let (mut x, mut z) = (pos[0], pos[2]);
    if rot & 1 != 0 {
        let nz = size_z - x;
        x = z;
        z = nz;
    }
    if rot & 2 != 0 {
        x = size_x - x;
        z = size_z - z;
    }
    let px = (w.to_f32_lossy() * x) / size_x;
    let pz = (h.to_f32_lossy() * z) / size_z;
    [px + -1.0f32, pz + -1.0f32, px + 1.0f32, pz + 1.0f32]
}

/// The city point under window point `(x, y)` of a `w` x `h` minimap, as shares of the city's size along x and z,
/// clamped to [0, 1]. The point is taken as (u, v) in [-0.5, 0.5], rotated back by the camera's rotation and divided
/// by the share of the map the picture covers (`fill`, 1 for an original city).
pub fn map_point_fraction(x: i32, y: i32, w: i32, h: i32, rot: i32, fill: [f32; 2]) -> (f32, f32) {
    let u = x.to_f32_lossy() / w.to_f32_lossy() + -0.5f32;
    let v = y.to_f32_lossy() / h.to_f32_lossy() + -0.5f32;
    let (mut a, mut b) = if rot & 1 != 0 { (u, -v) } else { (v, u) };
    if rot & 2 != 0 {
        b = -b;
        a = -a;
    }
    let fx = b / fill[0] + 0.5f32;
    let fx = if fx < 1.0 { fx } else { 1.0 };
    let fx = if fx > 0.0 { fx } else { 0.0 };
    let fz = a / fill[1] + 0.5f32;
    let fz = if fz < 1.0 { fz } else { 1.0 };
    let fz = if fz > 0.0 { fz } else { 0.0 };
    (fx, fz)
}

/// Returns the 3D view window as a window, without checking that it exists.
fn view3d_win() -> WinRef {
    ctx().view3d_win()
}

/// Returns the eye ray for the given screen coordinates, computed with the renderer's current camera.
fn eye_ray(cam: &std::cell::RefCell<Camera>, sx: f32, sy: f32) -> ([f32; 3], [f32; 3]) {
    cam.borrow_mut().eye_ray([sx, sy])
}

/// The Graphic's BufferInterface behind a av_win buffer: in the game the window always draws into a `GBuf`
/// (`av_win::graphic_bind`); another buffer (av_win's test rasterizer) does not have the BufferInterface that `Draw` uses.
fn graphic_buffer(b: &dyn av_win::draw::BufferInterface) -> Rc<dyn BufferInterface> {
    b.graphic_buffer().expect("window buffer outside Graphic (port plumbing: the game uses av_win::graphic_bind::GBuf)")
}

impl WinMiniMap {
    /// Paints the map onto the target. ARGB4444 targets are converted with dithering; otherwise a blit is used.
    /// Then draws the outline of the visible area when flag bit 2 is set, and the situation marker when flag bit 4 is set.
    fn paint_impl(&self) -> bool {
        if self.city_init() && self.tz_map.borrow().data.is_none() {
            self.init_tz_map();
            self.update();
        }
        let base = &self.base;
        let dc = base.draw_context_ref().expect("cGZWin +0xa0");
        // In the game the context is always the Graphic's, which has the Lock;
        // av_win's copy of the traits does not.
        let gctx = dc
            .graphic_context()
            .expect("drawing context outside Graphic (port plumbing: the game uses av_win::graphic_bind::GCtx)");
        let mut desc = graphic::BufferSurfaceDesc::default();
        if gctx.lock(&mut desc, false) {
            let map = self.buffer.borrow().clone().expect("+0x170");
            if desc.color_type == COLOR_TYPE_ARGB4444 {
                if map.lock(LOCK_BLT) {
                    let da = base.draw_area();
                    let dst = desc
                        .bits
                        .wrapping_offset((da.top as isize).wrapping_mul(desc.stride))
                        .wrapping_offset(da.left as isize * 2);
                    let src = map.get_color_surface_bits();
                    let stride = map.get_color_surface_stride();
                    let w = da.right.wrapping_sub(da.left);
                    let h = da.bottom.wrapping_sub(da.top);
                    // SAFETY: both buffers are locked; sizes as the original trusts them.
                    unsafe { dither_rgb8_to_argb4(dst, desc.stride as i64, src, stride, w, h) };
                    map.unlock(LOCK_BLT);
                }
            } else if map.lock(LOCK_PAINT_BLT) {
                let target = base.buffer_to_draw_to_ref().expect("+0x98");
                let src_area = map.get_buffer_area();
                let a = base.area_to_draw_to();
                let side = self.size();
                let dst = Rect {
                    left: a.left,
                    top: a.top,
                    right: side.wrapping_add(a.left),
                    bottom: side.wrapping_add(a.top),
                };
                let src: av_win::graphic_bind::GBuf = av_win::graphic_bind::GBuf(map.clone());
                target.blt(&src, &src_area, &dst, Some(&a));
                map.unlock(LOCK_PAINT_BLT);
            }
            gctx.unlock();
        }
        let renderer = renderer();
        let rot = camera().rotation();
        let mut flags = self.flags();
        if flags & 4 != 0 {
            let mut origin = [[0f32; 3]; 4];
            let mut dir = [[0f32; 3]; 4];
            let cam = renderer.get_camera().expect("GetCamera");
            let view = view3d_win();
            let w = view.get_w();
            let h = view.get_h();
            let (fw, fh) = (w.wrapping_sub(1).to_f32_lossy(), h.wrapping_sub(1).to_f32_lossy());
            for (i, (sx, sy)) in [(0.0, 0.0), (fw, 0.0), (fw, fh), (0.0, fh)].into_iter().enumerate() {
                (origin[i], dir[i]) = eye_ray(&cam, sx, sy);
            }
            let mut hit = [[0f32; 3]; 4];
            for i in 0..4 {
                renderer.pick_terrain_always(&origin[i], &dir[i], &mut hit[i], true);
            }
            let city = ctx().city();
            let a = base.area_to_draw_to();
            let mut corners = [(0f32, 0f32); 4];
            for i in 0..4 {
                let sx = city.size_x();
                let sz = city.size_z();
                let fill = self.picture.get().fill(self.size().cast_unsigned());
                corners[i] = view_corner_filled(hit[i][0], hit[i][2], sx, sz, rot, self.size(), a.left, a.top, fill);
            }
            let target = base.buffer_to_draw_to_ref().expect("+0x98");
            let color = target.convert_rgb_value_to_native(255, 255, 255);
            let g = graphic_buffer(&*target);
            for i in 1..5usize {
                let (p, q) = (corners[i - 1], corners[i & 3]);
                graphic::blt::alpha_draw::draw_line_antialiased(
                    &*g,
                    cvtt(p.0),
                    cvtt(p.1),
                    cvtt(q.0),
                    cvtt(q.1),
                    color,
                    1,
                    None,
                );
            }
            flags = self.flags();
        }
        if flags & 0x10 == 0 {
            return true;
        }
        let city = ctx().city();
        let Some(target) = city.get_city_situation_manager().expect("GetCitySituationManager").get_current_target()
        else {
            return true;
        };
        let mut pos = [0f32; 3];
        target.get_position(&mut pos);
        let sx = city.size_x();
        let sz = city.size_z();
        let r = base.area();
        // The original calls SizeX/SizeZ again for the divisions: they are const getters.
        let _ = (city.size_x(), city.size_z());
        let fill = self.picture.get().fill(self.size().cast_unsigned());
        let (w, h) = (r.right.wrapping_sub(r.left), r.bottom.wrapping_sub(r.top));
        let coords = situation_marker(pos, sx, sz, rot, w, h, fill);
        let blink = self.marker_blink();
        self.put_marker_blink(!blink);
        dc.set_color(if blink { MARKER_COLOR_ON } else { MARKER_COLOR_OFF });
        dc.draw(av_win::draw::drawing_op::FILL_RECT, &coords);
        true
    }
}

/// The terrain and water ramps read from the tunable instance.
type TunableRamps = (Option<Vec<u32>>, Option<Vec<u32>>);

/// Reads the two ramps of the tunable instance. Returns None if the resource manager lookup fails.
/// With it, the instance is viewed as a property holder (no null check). Each ramp's property is fetched
/// and, if present, its value, its u32 reference and its count are read, in that order. The instance is
/// released at the end.
/// Unlike the original game, a missing resource manager is treated as a failure here, with no unchecked read.
fn tunable_ramps() -> Option<TunableRamps> {
    ctx().try_rm()?;
    let key = PersistResourceKey {
        type_id: TUNABLE_KEY_TYPE_GROUP.trunc::<u32>(),
        group_id: (TUNABLE_KEY_TYPE_GROUP >> 32) as u32,
        instance_id: TUNABLE_KEY_INSTANCE,
    };
    debug_assert_eq!(TUNABLE_IID, <dyn ResExemplarInterface as framework::object::InterfaceId>::IID);
    let exemplar = sl::get_resource::<dyn ResExemplarInterface>(&key)?;
    let holder = exemplar.as_isc_property_holder().expect("AsISCPropertyHolder (the original does not test)");
    let ramp = |id: u32| -> Option<Vec<u32>> {
        let p = holder.get_property(id)?;
        let v = p.get_property_value();
        Some(v.uint32_values())
    };
    let terrain = ramp(PROP_TERRAIN_RAMP);
    let water = ramp(PROP_WATER_RAMP);
    Some((terrain, water))
}

impl Object for WinMiniMap {
    // The interfaces this window exposes.
    // AddRef and Release come from the base window and have no side effect, so they use the defaults.
    // MessageTarget is not a face here: the window base provides it.
    framework::interfaces! { WinMiniMap {
        dyn WinMiniMapInterface,
        dyn Object,
        dyn WinInterface,
    } }
}

impl WinMiniMapInterface for WinMiniMap {
    /// Returns the window itself as `WinInterface`.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn WinInterface>)
    }
    /// Swaps the overlay reference and marks the map dirty.
    fn set_overlay(&self, overlay_buffer: Option<&Rc<dyn BufferInterface>>) {
        let same = match (&*self.overlay.borrow(), overlay_buffer) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.overlay.replace(overlay_buffer.cloned());
            drop(old);
        }
        self.put_map_dirty(true);
    }
    /// Sets every zone's default colour to `c | 0xff000000` (opaque), with 0 meaning transparent.
    fn set_default_zone_color(&self, zone_color: u32) {
        let mut v = self.zone_colors.borrow_mut();
        for c in v.iter_mut() {
            *c = zone_color | 0xff00_0000;
        }
        v[0] = 0;
    }
    /// Zeroes the default zone colour table.
    fn set_default_zone_color_to_trans(&self) {
        for c in self.zone_colors.borrow_mut().iter_mut() {
            *c = 0;
        }
    }
    /// Sets the colour of a zone; the zone must be at most 15. Colour 0 stays 0; any other colour gets alpha 0xff.
    fn set_zone_color(&self, zone_index: u32, color: u32) {
        if zone_index <= 15 {
            self.zone_colors.borrow_mut()[zone_index as usize] = if color == 0 { 0 } else { color | 0xff00_0000 };
        }
    }
    /// Releases the occupant messages, sets `flags = (~clear & flags) ^ set`, and invalidates everything.
    /// Does not return the new flags.
    fn set_flags(&self, clear: u32, set_mask: u32) {
        self.unhook_occupant_messages();
        self.put_flags(!clear & self.flags() ^ set_mask);
        self.invalidate_all();
    }
    // The overlay surfaces are locked 32-bit colour surfaces: their rows start on 4-byte boundaries.
    #[allow(clippy::cast_ptr_alignment)]
    fn update(&self) {
        self.visible_chain_or_free();
        if self.tz_map.borrow().data.is_none() || !self.map_dirty() {
            return;
        }
        let city = ctx().city();
        let cx = city.cell_count_x();
        let cz = city.cell_count_z();
        let overlay = self.overlay.borrow().clone();
        let buffer = self.buffer.borrow().clone().expect("+0x170");
        let n = self.size().cast_unsigned();
        if let Some(ov) = overlay.as_ref().filter(|_| self.flags() & 8 != 0) {
            if ov.lock(LOCK_BLT) {
                let bits = ov.get_color_surface_bits().cast::<u32>().cast_const();
                let st = (ov.get_color_surface_stride().cast_unsigned() >> 2).cast_signed();
                let rot = camera().rotation();
                let len = (st.unsigned_abs() as usize) * n as usize;
                // SAFETY: the overlay is locked; the original reads n rows of `st` u32.
                let src = unsafe { std::slice::from_raw_parts(bits, len.max(1)) };
                rotate_blt(&*buffer, src, 0, st, n, rot);
                ov.unlock(LOCK_BLT);
            }
        } else {
            if self.terrain_dirty() {
                self.update_terrain_and_zone_map();
            }
            if self.flags() & 2 != 0 {
                self.mark_networks(cx, cz);
            }
            let m = self.tz_map.borrow();
            let map = m.data.as_deref().unwrap_or(&[]);
            let mw = m.w.cast_signed();
            let rot = camera().rotation();
            match overlay {
                None => rotate_blt(&*buffer, map, 0, mw, n, rot),
                Some(ov) => {
                    if ov.lock(LOCK_BLT) {
                        let obits = ov.get_color_surface_bits().cast::<u32>().cast_const();
                        let ost = (ov.get_color_surface_stride().cast_unsigned() >> 2).cast_signed();
                        let last = n.wrapping_sub(1).cast_signed();
                        let (a_row, a_col, b_row, b_col, c) = match rot {
                            3 => (
                                1,
                                mw.wrapping_neg(),
                                1,
                                ost.wrapping_neg(),
                                if mw.wrapping_neg() < 0 { last } else { 0 },
                            ),
                            1 => (-1, mw, -1, ost, if mw < 0 { last } else { 0 }),
                            2 => (mw.wrapping_neg(), -1, ost.wrapping_neg(), -1, last),
                            _ => (mw, 1, ost, 1, 0),
                        };
                        if buffer.lock(LOCK_BLT) {
                            let dst = buffer.get_color_surface_bits();
                            let pitch = buffer.get_color_surface_stride().cast_unsigned() as usize;
                            let r = (a_row >> 31) & last;
                            let mut a = -(c.wrapping_mul(a_col).wrapping_add(r.wrapping_mul(a_row)) as isize);
                            let mut b = -(c.wrapping_mul(b_col).wrapping_add(r.wrapping_mul(b_row)) as isize);
                            for row in 0..n as usize {
                                for i in 0..n as usize {
                                    let pa = map[(a + i.cast_signed() * a_col as isize).cast_unsigned()];
                                    // SAFETY: overlay locked, n x n with stride `ost` (the original trusts it).
                                    let pbp = unsafe { obits.offset(b + i.cast_signed() * b_col as isize) };
                                    // SAFETY: `pbp` is inside the locked overlay (same bound).
                                    let pb = unsafe { *pbp };
                                    #[allow(clippy::multiple_unsafe_ops_per_block)]
                                    // one pointer chain over a locked surface (add, add, access); naming each intermediate pointer would not add information
                                    // SAFETY: buffer locked, n rows of `pitch` bytes.
                                    unsafe {
                                        (dst.add(row * pitch).cast::<u32>())
                                            .add(i)
                                            .write_unaligned(blend_overlay(pa, pb));
                                    };
                                }
                                b += b_row as isize;
                                a += a_row as isize;
                            }
                            buffer.unlock(LOCK_BLT);
                        }
                        ov.unlock(LOCK_BLT);
                    }
                }
            }
        }
        self.put_map_dirty(false);
        self.invalidate_self_and_parents();
        self.put_needs_invalidate(false);
        self.hook_occupant_messages();
    }
}

impl WinInterface for WinMiniMap {
    av_win::impl_win_plumbing!(base);
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_MINI_MAP || av_win::win::base::query_interface(iid)
    }
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        // The graphic system's buffer factory hands out a new, uninitialised buffer.
        let _gs = graphic::services::graphic_system().expect("RZ::GS()");
        self.buffer.replace(None);
        let buf: Rc<dyn BufferInterface> = graphic::PixelBuffer::new();
        self.buffer.replace(Some(buf.clone()));
        let s = self.size().cast_unsigned();
        if !buf.init(s, s, graphic::color_type::BufferColorType::new(9, 32)) {
            self.buffer.replace(None);
            return false;
        }
        if buf.lock(LOCK_INIT) {
            let c = buf.convert_rgb_value_to_native(100, 100, 127);
            buf.fill_all(c, None);
            buf.unlock(LOCK_INIT);
        }
        if !av_win::win::base::init(self) {
            self.shutdown();
            return false;
        }
        let ms2 = sl_ms2().expect("SL::spMS2");
        let t = self.target2().expect("this");
        SUBSCRIPTIONS.add(&*ms2, &t);
        *self.terrain_palette.borrow_mut() = [0; 256];
        *self.water_palette.borrow_mut() = [0; 256];
        self.set_default_zone_color(INIT_DEFAULT_ZONE_COLOR);
        for (i, c) in INIT_ZONE_COLORS.iter().enumerate() {
            self.set_zone_color(i.trunc::<u32>() + 1, *c);
        }
        self.load_tunable_values();
        self.on_city_init();
        true
    }
    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        let ms2 = sl_ms2().expect("SL::spMS2");
        self.unhook_occupant_messages();
        let t = self.target2().expect("this");
        SUBSCRIPTIONS_REVERSED.remove(&*ms2, &t);
        let b = self.buffer.borrow().clone();
        if let Some(b) = b {
            b.shutdown();
            self.buffer.replace(None);
        }
        av_win::win::base::shutdown(self);
        true
    }
    /// Sets the area like the base window does, with the side rounded to a power of 2 (see [`mini_map_size`]).
    /// When a map exists, the city-init handler runs.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        av_win::win::base::set_area(self, l, t, r, b);
        self.put_size(mini_map_size(l, t, r, b));
        if self.tz_map.borrow().data.is_none() {
            return;
        }
        self.on_city_init();
    }
    fn on_paint(&self) -> bool {
        self.paint_impl()
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.center_on_map_point(x, y);
        self.put_dragging(true);
        crate::win_catalog_view::set_capture(self);
        true
    }
    /// Always returns true.
    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        true
    }
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.put_dragging(false);
        crate::win_catalog_view::release_capture(self);
        true
    }
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.dragging() {
            self.center_on_map_point(x, y);
        }
        true
    }
    /// Sets an internal field to 0.
    fn on_mouse_enter(&self, _previous: Option<&WinRef>) -> bool {
        self.put_dragging(false);
        true
    }
    /// Sets an internal field to 0.
    fn on_mouse_exit(&self, _next: Option<&WinRef>) -> bool {
        self.put_dragging(false);
        true
    }
}

/// The occupant a message carries as its typed object payload.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    debug_assert_eq!(IID_OCCUPANT, <dyn OccupantInterface as framework::object::InterfaceId>::IID);
    framework::message2::take_unknown::<dyn OccupantInterface>(av_iface::msg::AsMessage2::as_message2(&**msg))
}

impl MessageTarget2Interface for WinMiniMap {
    /// The two void pointers travel in the message's unknown payload: the occupant, a rectangle, and a pair `[[f0, f4]; 2]`.
    /// Only the transport differs here; the logic is unchanged.
    fn do_message(&self, msg: &MessageRef) -> bool {
        let ty = msg.get_type();
        match_msg!(msg {
            msg::ViewRotated(_) => {
                self.put_needs_invalidate(true);
                true
            }
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                if msg.get_data(3).trunc::<u32>() != OCCUPANT_TYPE_NETWORK {
                    return true;
                }
                let occ = msg_occupant(msg);
                let net = occ.as_ref().and_then(|o| o.as_network_occupant());
                if let Some(net) = net {
                    let (mut x, mut z) = (0u32, 0u32);
                    net.get_occupied_cell(&mut x, &mut z);
                    if x < self.cells_x().cast_unsigned() && z < self.cells_z().cast_unsigned() {
                        let c = z.wrapping_mul(self.cells_x().cast_unsigned()).wrapping_add(x);
                        let wi = (c >> 4 & 0x7ff_ffff) as usize;
                        let s = (c << 1) & 0x1e;
                        let mask = ((-2i32 << s).cast_unsigned()) | ((0xffff_fffeu64 >> (32 - s)).trunc::<u32>());
                        if let Some(w) = self.network_bits.borrow_mut().get_mut(wi) {
                            *w &= mask;
                        }
                    }
                    if ty == MSG_OCCUPANT_REMOVED {
                        let r = GridRect {
                            x1: x.cast_signed(),
                            y1: z.cast_signed(),
                            x2: x.cast_signed(),
                            y2: z.cast_signed(),
                        };
                        self.invalidate_tz_map_rect(&r);
                    } else {
                        self.put_map_dirty(true);
                    }
                }
                true
            }
            msg::AnimationTick(_) => {
                if !self.visible_chain_or_free() {
                    return true;
                }
                let d = msg.get_data(3).trunc::<i32>();
                let acc = d.to_f32_lossy() + self.tick_accum();
                self.put_tick_accum(acc);
                if acc > 1000.0 {
                    self.put_tick_accum(0.0);
                    self.update();
                    if self.flags() & 0x10 != 0 {
                        let csm = ctx().city().get_city_situation_manager().expect("situations");
                        if csm.get_active_situation().is_some() {
                            self.put_needs_invalidate(true);
                        }
                    }
                }
                if self.needs_invalidate() {
                    self.invalidate_self_and_parents();
                    self.put_needs_invalidate(false);
                }
                true
            }
            msg::ViewChanged(_) => {
                let pair: Option<[[u32; 2]; 2]> = {
                    // The void pointers point at the old and new {zoom, rotation} pairs of the camera control (repr(C)), which sends the message synchronously after a view change.
                    let read = |n: usize| {
                        let p = msg.get_data(n).wrap::<usize>() as *const u32;
                        assert!(!p.is_null(), "GetVoid{n} null (the original dereferences it)");
                        // SAFETY: the sender's pair, alive during the synchronous send; the original reads the same.
                        let first = unsafe { *p };
                        // SAFETY: the pair has two elements, so offset 1 is inside it.
                        let p1 = unsafe { p.add(1) };
                        // SAFETY: `p1` is the second element of the pair.
                        [first, unsafe { *p1 }]
                    };
                    Some([read(1), read(2)])
                };
                let [a, b] = pair.expect("GetVoid1/GetVoid2");
                if a[1] != b[1] {
                    self.invalidate_all();
                }
                if a[0] != b[0] {
                    self.put_needs_invalidate(true);
                }
                true
            }
            msg::CityPostInit(_) => {
                self.on_city_init();
                self.update();
                self.invalidate_self_and_parents();
                true
            }
            msg::ExemplarChanged(_) => {
                if msg.get_data(1).trunc::<u32>() == 1762617663
                    && msg.get_data(2).trunc::<u32>() == TUNABLE_KEY_INSTANCE
                {
                    self.load_tunable_values();
                }
                true
            }
            msg::ZoneChange(_) => {
                // The second void pointer is the cell region passed when a zone is placed (a `CellRegion<int>`), read as a rectangle at its start.
                // It is dereferenced without a null check.
                let region = av_iface::zone_change_region(av_iface::msg::AsMessage2::as_message2(&**msg))
                    .expect("GetVoid2 region (dereferenced unchecked)");
                let bounds = region.region().bounds;
                self.invalidate_tz_map_rect(&bounds);
                true
            }
            msg::CityPreShutdown(_) => {
                self.on_city_shutdown();
                true
            }
            msg::TerrainEditB(_) | msg::TerrainEditA(_) | msg::RectChangedB(_) => {
                let d1 = msg.get_data(1).trunc::<u32>();
                let d2 = msg.get_data(2).trunc::<u32>();
                let r = GridRect {
                    x1: (d1 >> 16).cast_signed(),
                    y1: (d2 >> 16).cast_signed(),
                    x2: (d1 & 0xffff).cast_signed(),
                    y2: (d2 & 0xffff).cast_signed(),
                };
                self.invalidate_tz_map_rect(&r);
                true
            }
            _ => false,
        })
    }
}
// Drop: frees the vectors and the map, releases the overlay and buffer references, then the base window's cleanup runs as the fields drop.

/// The IID `DoMessage` asks for NetworkOccupantInterface with (`movl $0xa821ef94`).
pub const OCCUPANT_IID_NETWORK: u32 = 0xa821_ef94;

#[cfg(test)]
mod tests_invalidate_tz_map_rect;
#[cfg(test)]
mod tests_large_city;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<MiniMapState>();
    }
}
