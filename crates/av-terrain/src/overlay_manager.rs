use std::sync::{Mutex, MutexGuard};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use av_iface::Matrix4;
use framework::class_registry::GuidClock;
use framework::random::Random;

/// XOR salt applied to the seed of `sRandom`.
pub const RANDOM_SEED_XOR: u32 = 0x6c09_c5c8;

/// Process-wide random number generator, seeded lazily.
/// [`static_init`] seeds it if called. Otherwise the first use seeds it from the wall clock. Either way the seed comes from the clock.
static RANDOM: Mutex<Option<Random>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Random>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Seeds the RNG from local time as a program-start generator's, `XORed` with [`RANDOM_SEED_XOR`]. If the date gives julian day 0, only the XOR constant is used ([`static_random_seed`]).
/// The header constants this also fills (percentage zero/one hundred, `k_zero`/`k_one`, color to luminance, colors, ARGB8 colors) are Rust constants defined where their types live, not per file.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(Random::new(seed).game_static());
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| Random::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

/// Cofactor matrix (signed 3x3 minors) of `a`, using single-precision products, sums and operation order, with no fused ops.
/// The result is first filled with zero and then fully written. Negations are written exactly as follows: `-x` for row 0 entries, `-0.0 - x` for the others.
/// `m[i][j]` is the float at byte offset 0x10*i + 4*j.
#[allow(clippy::neg_multiply)]
pub fn cofactors(a: &Matrix4) -> Matrix4 {
    let m = &a.m;
    let mut r = Matrix4 { m: [[0.0; 4]; 4] };
    let m21 = m[2][1];
    let m31 = m[3][1];
    let m12 = m[1][2];
    let m22 = m[2][2];
    let m32 = m[3][2];
    let m13 = m[1][3];
    let m23 = m[2][3];
    let m33 = m[3][3];
    let m01 = m[0][1];
    let m02 = m[0][2];
    let m03 = m[0][3];
    let m11 = m[1][1];
    let prod_a = m33 * m[1][2];
    let prod_b = m33 * m11;
    let prod_c = m02 * m[1][3];
    let prod_d = m01 * m12;
    let prod_e = m13 * m32;
    let prod_f = m31 * m13;
    let prod_g = m03 * m12;
    let prod_h = m02 * m11;
    let cof_a = m12 * m23 - m22 * m13;
    let prod_i = m33 * m22;
    let prod_j = m32 * m21;
    let prod_k = m02 * m23;
    let prod_l = m01 * m23;
    let prod_m = m32 * m[2][3];
    let prod_n = m31 * m22;
    let prod_o = m03 * m[2][2];
    let prod_p = m03 * m21;
    let diff_a = prod_e - prod_a;
    let diff_b = prod_i - prod_m;
    let diff_c = prod_j - prod_n;
    let diff_d = prod_k - prod_o;
    let diff_e = prod_l - prod_p;
    let det_a = m11 * diff_b + m21 * diff_a + m31 * cof_a;
    let m10 = m[1][0];
    let scaled_a = m10 * diff_b;
    let m20 = m[2][0];
    let sum_a = diff_a * m20 + scaled_a;
    let prod_q = m21 * m33;
    let prod_r = m21 * m13;
    let prod_s = m11 * m32;
    let prod_t = m11 * m22;
    let prod_u = diff_b * m01;
    let prod_v = m33 * m01;
    let prod_w = m32 * m01;
    let prod_x = m22 * m01;
    let diff_f = prod_c - prod_g;
    let diff_g = prod_a - prod_e;
    let diff_h = prod_b - prod_f;
    let diff_i = prod_d - prod_h;
    let prod_y = m31 * diff_f;
    let prod_z = m13 * m01;
    let prod_aa = m01 * cof_a;
    let prod_ab = m20 * diff_f;
    let m30 = m[3][0];
    let sum_b = cof_a * m30 + sum_a;
    let acc_a = prod_q - m31 * m23;
    let acc_b = prod_f - prod_b;
    let acc_c = m23 * m11 - prod_r;
    let acc_d = m32 * m03 - m33 * m02;
    let acc_e = m31 * m03 - prod_v;
    let acc_f = m31 * m02 - prod_w;
    let acc_g = prod_o - prod_k;
    let acc_h = prod_p - prod_l;
    let acc_i = m02 * m21;
    let acc_j = prod_x - acc_i;
    let acc_k = acc_i - prod_x;
    let acc_l = diff_c * m10;
    let acc_m = m21 * acc_d;
    let acc_n = m20 * acc_d;
    let acc_o = m11 * acc_d;
    let acc_p = acc_d * m10;
    let acc_q = m20 * acc_e;
    let acc_r = acc_e * m10;
    let acc_s = m20 * acc_f;
    let acc_t = acc_f * m10;
    let acc_u = m03 * m11;
    let acc_v = m11 * acc_g;
    let acc_w = acc_g * m10;
    let acc_x = acc_h * m10;
    let acc_y = acc_k * m10;
    let acc_z = m10 * acc_a;
    let acc_aa = acc_b * m20 + acc_z + acc_c * m30;
    let acc_ab = m31 * m12;
    let acc_ac = prod_t - m12 * m21;
    let acc_ad = (acc_ab - prod_s) * m20 + acc_l;
    let acc_ae = prod_z - acc_u;
    let acc_af = acc_ac * m30 + acc_ad;
    let acc_ag = m30 * acc_ae;
    r.m[0] = [det_a, -sum_b, acc_aa, -acc_af];
    let acc_ah = acc_m + prod_u;
    let minor_a1 = m[0][0];
    let minor_a2 = acc_q + acc_a * minor_a1;
    let minor_a3 = acc_j * m30;
    let minor_a4 = m30 * diff_d;
    let minor_a5 = minor_a1 * diff_b;
    let minor_a6 = m30 * diff_e;
    let minor_a7 = minor_a1 * diff_c;
    let minor_a8 = acc_ah + m31 * diff_d;
    let minor_a9 = minor_a2 + minor_a6;
    let minor_a10 = acc_s + minor_a7;
    let minor_a11 = minor_a4 + (acc_n + minor_a5);
    let minor_a12 = minor_a3 + minor_a10;
    r.m[1] = [-0.0 - minor_a8, minor_a11, -0.0 - minor_a9, minor_a12];
    let minor_a13 = acc_p + diff_g * minor_a1;
    let minor_a14 = acc_t + (prod_s - acc_ab) * minor_a1;
    let minor_a15 = m01 * diff_g;
    let minor_a16 = minor_a1 * diff_h;
    let minor_a17 = m30 * diff_i;
    let minor_a18 = minor_a13 + m30 * diff_f;
    let minor_a19 = acc_r + minor_a16;
    let minor_a20 = minor_a14 + minor_a17;
    let minor_a21 = prod_y + (acc_o + minor_a15);
    let minor_a22 = acc_ag + minor_a19;
    r.m[2] = [minor_a21, -0.0 - minor_a18, minor_a22, -0.0 - minor_a20];
    let minor_a23 = acc_v + prod_aa;
    let minor_a24 = acc_x + acc_c * minor_a1;
    let minor_a25 = cof_a * minor_a1;
    let minor_a26 = acc_ae * m20;
    let minor_a27 = acc_ac * minor_a1;
    let minor_a28 = minor_a23 + diff_f * m21;
    let minor_a29 = acc_w + minor_a25;
    let minor_a30 = minor_a24 + minor_a26;
    let minor_a31 = acc_y + minor_a27;
    let minor_a32 = diff_i * m20;
    let minor_a33 = prod_ab + minor_a29;
    let minor_a34 = minor_a32 + minor_a31;
    r.m[3] = [-0.0 - minor_a28, minor_a33, -0.0 - minor_a30, minor_a34];
    r
}

// ---------------------------------------------------------------------------------------------
// OverlayManager (sheet R-O0-18a). Layout: tools/sc4skel.py OverlayManager.
// ---------------------------------------------------------------------------------------------

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// Message ID the manager listens for: render properties changed (-906529349).
pub const MSG_RENDER_PROPERTIES_CHANGED: u32 = <msg::EffectsParsed as MessageId>::ID;
/// Texture id requested from the binding factory: the overlay texture.
pub const OVERLAY_TEXTURE_ID: u32 = 0xaa59_2b77;
/// Resource type of the shadow decal textures.
pub const SHADOW_DECAL_TYPE: u32 = 0x7ab5_0e44;
/// Render property indices read by Init and `DoMessage`. Integer properties are 12 (shadows) and 4
/// (shadow quality).
/// The boolean property is 27 (overlays).
pub const RP_INT_SHADOWS: u32 = 12;
pub const RP_INT_SHADOW_QUALITY: u32 = 4;
pub const RP_BOOL_OVERLAYS: u32 = 27;

/// Overlay slot. Each entry is 0xc8 bytes in the slot arrays.
#[derive(Debug)]
pub struct Overlay {
    /// The slot word of the slot array (0xffffffff marks a free slot).
    pub slot: u32,
    pub padding_4: u32,
    /// Bit 0 enabled, bit 1 scaled decal, bit 3 shadow decal; read and written as 8 bytes.
    pub flags: u64,
    pub draw_mode: u8,
    pub draw_generation: u16,
    /// The terrain cell rect (a rect of x0 y0 x1 y1), not set by the constructor.
    pub rect: GridRect<i32>,
    /// The texture transform (identity by the constructor).
    pub transform: Matrix4,
    /// The second matrix (zeros by the constructor).
    pub transform2: Matrix4,
    /// Starts at 1.0.
    pub alpha: f32,
    /// Starts as white.
    pub color: Vector3,
    pub padding_b4: u32,
    /// A reference-counted texture binding.
    pub binding: Option<Rc<TextureBindingRef>>,
    /// The string texture of a text decal. Adding a decal takes a reference on the new one and releases the old. Drawing decals uses its texture id when the binding is null.
    pub string_texture: StringTexture,
}

/// The string texture of an overlay: a COM pointer (AddRef/Release are the `Rc` clone/drop).
#[derive(Clone, Default)]
pub struct StringTexture(pub Option<Rc<dyn CachedStringTextureInterface>>);

impl std::fmt::Debug for StringTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StringTexture({})", if self.0.is_some() { "Some" } else { "None" })
    }
}

impl Default for Overlay {
    fn default() -> Self {
        Self::new()
    }
}

/// Copies flags, draw mode, rect, both matrices, alpha and color. The padding fields before the 8-byte members are copied too.
/// The binding is cloned as a reference-counted handle, dropping the old one. The string texture is cloned the same way.
impl Clone for Overlay {
    fn clone(&self) -> Self {
        Overlay {
            slot: self.slot,
            padding_4: self.padding_4,
            flags: self.flags,
            draw_mode: self.draw_mode,
            draw_generation: self.draw_generation,
            rect: self.rect,
            transform: self.transform,
            transform2: self.transform2,
            alpha: self.alpha,
            color: self.color,
            padding_b4: self.padding_b4,
            binding: self.binding.clone(),
            string_texture: self.string_texture.clone(),
        }
    }

    /// Copies the same fields in place. No self-assignment check is needed, since `&mut self` and `&Self` cannot alias.
    fn clone_from(&mut self, o: &Self) {
        self.slot = o.slot;
        self.padding_4 = o.padding_4;
        self.flags = o.flags;
        self.draw_mode = o.draw_mode;
        self.draw_generation = o.draw_generation;
        self.rect = o.rect;
        self.transform = o.transform;
        self.transform2 = o.transform2;
        self.alpha = o.alpha;
        self.color = o.color;
        self.padding_b4 = o.padding_b4;
        self.binding = o.binding.clone();
        self.string_texture = o.string_texture.clone();
    }
}

impl Overlay {
    /// Default overlay: `flags` zeroed, the padding after `draw_mode` set to 0, `transform` identity,
    /// `transform2` zeros, alpha 1.0, color white (1, 1, 1), `binding` and the string texture empty,
    /// then bit 1 set in `flags`.
    /// The header (`slot`) and the rect (`rect`) are zero.
    pub fn new() -> Self {
        let mut t = Matrix4 { m: [[0.0; 4]; 4] };
        for i in 0..4 {
            t.m[i][i] = 1.0;
        }
        Overlay {
            slot: 0,
            padding_4: 0,
            flags: 1,
            draw_mode: 0,
            draw_generation: 0,
            rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            transform: t,
            transform2: Matrix4 { m: [[0.0; 4]; 4] },
            alpha: 1.0,
            color: Vector3 { x: 1.0, y: 1.0, z: 1.0 },
            padding_b4: 0,
            binding: None,
            string_texture: StringTexture(None),
        }
    }
}

/// Decal slot. The bytes after `slot` through `aspect` hold the [`DecalInfo`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Decal {
    /// The slot word of the decal.
    pub slot: u32,
    /// The center, as a 2D vector.
    pub x: f32,
    pub y: f32,
    /// The decal's extent.
    pub size: f32,
    /// Rotation in turns (`UpdateDecal` multiplies by `6.2831855f`).
    pub rotation: f32,
    /// Scale applied to the aspect (`UpdateDecal` `v6`).
    pub aspect_scale: f32,
    /// Texture scales for u and v (1.0 = no scale).
    pub scale_u: f32,
    pub scale_v: f32,
    /// Offset into the texture.
    pub texture_offset: f32,
    pub info_flags: u32,
    /// Texture height / width.
    pub aspect: f32,
    /// An index into the overlays, or a ring decal (`| 0x80000000`).
    pub overlay: i32,
}

/// Ring decal record, 36 bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RingDecal {
    /// The slot word of the ring decal.
    pub slot: u32,
    /// The eight overlays of the ring.
    pub overlays: [u32; 8],
}

/// The slot array as the manager holds it: a `Vec` of `T` (`items`), and the two words after it
/// (the constructor stores -1 in both as one 8-byte write). `AddSlot` and Clear are in
/// `slot_array.rs` (R-O0-04/R-O1-10).
#[derive(Clone, Debug)]
pub struct SlotArray<T> {
    pub items: Vec<T>,
    pub free_head: u32,
    pub aux_head: u32,
}

impl<T> SlotArray<T> {
    fn new() -> Self {
        SlotArray { items: Vec::new(), free_head: u32::MAX, aux_head: u32::MAX }
    }
}

/// The state of OverlayManager (offsets of the original object).
pub struct OverlayState {
    /// Initialized.
    pub initialized: bool,
    /// Init's first bool: no spatial data structure when set.
    pub no_grid: bool,
    /// Init's second bool, passed to `RedisplayTerrain`.
    pub redisplay_flag: bool,
    /// This exists only in Avenue: the manager belongs to a render-only terrain (a neighbouring city of the region).
    /// It is never published, subscribes to nothing and draws none of the active city's mod ground paint.
    pub render_only: bool,
    /// Render property 12 (shadows).
    pub shadow_mode: i32,
    /// Render property 4.
    pub shadow_quality: i32,
    /// Boolean render property 27.
    pub overlays_enabled: u8,
    /// A list of packed render states, the two words (state, mask) of each.
    pub draw_states: Vec<[u32; 2]>,
    pub zero_50: u64,
    /// The two combiner records and the bytes after them, byte for byte.
    pub combiners: [u8; 0x24],
    /// The terrain's `CellCountX` and `CellCountZ`.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    /// `CellWidth`; 1 / `CellWidth`.
    pub cell_width: f32,
    pub inv_cell_width: f32,
    /// (`count_x` * width, `count_x` * width, `count_z` * width), as Init stores them.
    pub extent: [f32; 3],
    /// The terrain in cells (0, 0, `count_x`, `count_z`).
    pub world: GridRect<i32>,
    pub terrain: Option<Rc<dyn TerrainInterface>>,
    /// The 3D terrain view.
    pub terrain_view: Option<Rc<dyn TerrainViewInterface>>,
    /// The texture binding factory.
    pub factory: Option<Rc<dyn TextureBindingFactoryInterface>>,
    pub vbe_state: u64,
    pub overlays: SlotArray<Overlay>,
    pub decals: SlotArray<Decal>,
    pub ring_decals: SlotArray<RingDecal>,
    /// The overlay texture.
    pub overlay_texture: Option<Rc<TextureBindingRef>>,
    /// Draw statistics.
    pub decal_count: u32,
    pub shadow_count: u32,
    pub generation: u16,
    /// The shift of the spatial grid (0: one bucket per cell).
    pub sds_shift: u8,
    /// The spatial grid's width and height.
    pub sds_width: u32,
    pub sds_height: u32,
    /// A list of forward lists of unsigned ints, one per grid bucket; each list front first (index
    /// 0 is the head, `push_front` inserts at 0).
    pub sds: Vec<Vec<u32>>,
}

/// Overlay manager with size 0x160. Dropping it releases the grid vector, the overlay texture, the three slot arrays, then the binding factory, the terrain view and the terrain, in member order.
pub struct OverlayManager {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): `&self` methods register the
    /// object as a message target; no `Rc` reaches them. Legacy the interface lookup form
    /// too: the game queries terrain objects through `&dyn` (COM pass 3).
    pub me: Weak<OverlayManager>,
    pub st: RefCell<OverlayState>,
}

/// The MessageServer2Interface behind `SL::spMS2`.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `x` rounded down with the `+ 12582912.0f` trick of the original: `t = (x + -0.5f) + 12582912.0f`,
/// `i = bits(t) - 0x4b400000`, then `i + 1` when `(float)(i + 1) == x` (ucomiss, so NaN gives `i`).
fn floor_magic(x: f32) -> i32 {
    let i = ((x + -0.5f32) + 12_582_912.0f32).to_bits().wrapping_sub(0x4b40_0000).cast_signed();
    let up = i.wrapping_add(1);
    if up.to_f32_lossy() == x { up } else { i }
}

/// `x` rounded up the same way: `t = (x + 0.5f) + 12582912.0f`, `i = bits(t) - 0x4b400000`, then
/// `i - 1` when `(float)(i - 1) == x`.
fn ceil_magic(x: f32) -> i32 {
    let i = ((x + 0.5f32) + 12_582_912.0f32).to_bits().wrapping_sub(0x4b40_0000).cast_signed();
    let down = i.wrapping_sub(1);
    if down.to_f32_lossy() == x { down } else { i }
}

/// `__sincosf_stret` (sin, cos): the x86 libm's algorithm bit for bit (`framework::x86_libm`), not
/// the double sin/cos rounded to float, which differs by 1 ulp on some inputs.
fn sincosf(a: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(a)
}

/// Row-major matrix product `a * b`.
fn mat_mul(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    let mut r = *a;
    r.mul_assign_matrix(b);
    r
}

impl OverlayState {
    /// Initial state: f28 = 0, f2c = 2, f30 = 0, f34 = 1, combiner bytes set, extent zero, the three slot arrays with both words -1, texture null, f50 = 0.
    pub fn new() -> Self {
        let mut c = [0u8; 0x24];
        let mut put = |off: usize, bytes: &[u8]| c[off - 0x58..off - 0x58 + bytes.len()].copy_from_slice(bytes);
        put(0x58, &0x0103_0001u32.to_le_bytes());
        put(0x5c, &1u16.to_le_bytes());
        put(0x5e, &0x0001_0000_0000_0103u64.to_le_bytes());
        put(0x66, &0x0000_0103_0001_0103u64.to_le_bytes());
        put(0x6e, &0x0001_0000u32.to_le_bytes());
        put(0x72, &0x0103u16.to_le_bytes());
        put(0x74, &[1, 0, 3, 1, 0, 0, 0, 0]);
        OverlayState {
            initialized: false,
            no_grid: false,
            redisplay_flag: false,
            render_only: false,
            shadow_mode: 2,
            shadow_quality: 0,
            overlays_enabled: 1,
            draw_states: Vec::new(),
            zero_50: 0,
            combiners: c,
            cell_count_x: 0,
            cell_count_z: 0,
            cell_width: 0.0,
            inv_cell_width: 0.0,
            extent: [0.0; 3],
            world: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            terrain: None,
            terrain_view: None,
            factory: None,
            vbe_state: 0,
            overlays: SlotArray::new(),
            decals: SlotArray::new(),
            ring_decals: SlotArray::new(),
            overlay_texture: None,
            decal_count: 0,
            shadow_count: 0,
            generation: 0,
            sds_shift: 0,
            sds_width: 0,
            sds_height: 0,
            sds: Vec::new(),
        }
    }

    /// Clips a cell rect to the terrain. If the rects overlap, the result is the max of the mins and the min of the maxes. Otherwise it is all zeros.
    fn clip(&self, r: &GridRect<i32>) -> GridRect<i32> {
        let w = &self.world;
        if w.x2 >= r.x1 && w.x1 <= r.x2 && w.y2 >= r.y1 && w.y1 <= r.y2 {
            GridRect {
                x1: if w.x1 > r.x1 { w.x1 } else { r.x1 },
                y1: if w.y1 > r.y1 { w.y1 } else { r.y1 },
                x2: if w.x2 < r.x2 { w.x2 } else { r.x2 },
                y2: if w.y2 < r.y2 { w.y2 } else { r.y2 },
            }
        } else {
            GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }
        }
    }

    /// The buckets of the spatial grid a rect covers (SDSAdd/SDSRemove): `(x0, y0, x1, y1)` with
    /// the mins shifted right and the maxes rounded up (`+ (1 << shift) - 1`, then `>>`).
    fn sds_range(&self, r: &GridRect<i32>) -> (i32, i32, i32, i32) {
        let s = u32::from(self.sds_shift & 31);
        let m = (1i32 << s).wrapping_sub(1);
        (r.x1 >> s, r.y1 >> s, r.x2.wrapping_add(m) >> s, m.wrapping_add(r.y2) >> s)
    }

    /// The buckets of the cell rect (see [`Self::sds_range`]) that lie inside the grid: columns `x0..x1` and rows
    /// `y0..y1`, empty when the rect misses the grid.
    fn sds_grid_range(&self, r: &GridRect<i32>) -> (i32, i32, i32, i32) {
        let (x0, y0, x1, y1) = self.sds_range(r);
        let rows = self.sds.len().checked_div(self.sds_width as usize).unwrap_or(0);
        let width = i32::try_from(self.sds_width).unwrap_or(i32::MAX);
        let height = i32::try_from(rows).unwrap_or(i32::MAX);
        (x0.max(0), y0.max(0), x1.min(width), y1.min(height))
    }

    /// Removes every copy of `id` from each bucket in the cell rect. Rows are the outer loop. The bucket index `width * y + x` is computed in 32 bits.
    /// Buckets outside the grid are skipped, the same clamp [`Self::sds_add`] uses, so a rect past the grid never panics.
    pub fn sds_remove(&mut self, id: u32, r: &GridRect<i32>) {
        let (x0, y0, x1, y1) = self.sds_grid_range(r);
        let mut y = y0;
        while y < y1 {
            let mut x = x0;
            while x < x1 {
                let i = self.sds_width.wrapping_mul(y.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize;
                if let Some(bucket) = self.sds.get_mut(i) {
                    bucket.retain(|&v| v != id);
                }
                x += 1;
            }
            y += 1;
        }
    }

    /// Pushes `id` to the front of each bucket in the cell rect. Columns are the outer loop and rows the inner.
    /// An inverted rect covers no buckets, and buckets outside the grid are skipped.
    pub fn sds_add(&mut self, id: u32, r: &GridRect<i32>) {
        let (x0, y0, x1, y1) = self.sds_grid_range(r);
        let mut x = x0;
        while x < x1 {
            let mut y = y0;
            while y < y1 {
                let i = self.sds_width.wrapping_mul(y.cast_unsigned()).wrapping_add(x.cast_unsigned()) as usize;
                if let Some(bucket) = self.sds.get_mut(i) {
                    bucket.insert(0, id);
                }
                y += 1;
            }
            x += 1;
        }
    }

    /// If the overlay's rect is non-empty (x1 < x2 and y1 < y2), redisplays the terrain for that rect.
    /// A render-only manager has no live terrain to redisplay, so it does nothing.
    pub fn redisplay_static_overlay(&self, id: u32) {
        if self.render_only {
            return;
        }
        let r = self.overlays.items[id as usize].rect;
        if r.x1 >= r.x2 || r.y2 <= r.y1 {
            return;
        }
        let t = self.terrain.as_ref().expect("RedisplayStaticOverlay: +0xa8 (spTerrain) is null");
        t.redisplay_terrain_rect(false, self.redisplay_flag, &r, 0);
    }

    /// Clips `r` to the terrain. If it differs from the overlay's rect, removes the old rect from the buckets, redisplays, stores the new rect and adds it to the buckets. Then redisplays again.
    pub fn update_static_overlay_rect(&mut self, id: u32, r: &GridRect<i32>) {
        let c = self.clip(r);
        let old = self.overlays.items[id as usize].rect;
        if c.x1 != old.x1 || c.y1 != old.y1 || c.x2 != old.x2 || c.y2 != old.y2 {
            self.sds_remove(id, &old);
            self.redisplay_static_overlay(id);
            self.overlays.items[id as usize].rect = c;
            self.sds_add(id, &c);
        }
        self.redisplay_static_overlay(id);
    }

    /// Does nothing for id -1 or when there is no grid. Otherwise adds the overlay's rect to the buckets and redisplays it.
    pub fn add_overlay(&mut self, id: u32) {
        if id == u32::MAX || self.no_grid {
            return;
        }
        let r = self.overlays.items[id as usize].rect;
        self.sds_add(id, &r);
        self.redisplay_static_overlay(id);
    }

    /// Splits the ring decal's cell rect (already in cells) into eight rects that follow the ellipse ring. The outer radius is `(x2 - x1) / 2`, the inner 0.9 of it. Bands sit at 0.1 and 0.2 of the height. Each end is rounded with the `+ 12582912.0f` trick.
    /// With `redisplay`, calls [`update_static_overlay_rect`] for each overlay. Otherwise each overlay's rect is the clipped rect, with no redisplay.
    pub fn update_ring_decal_overlays(&mut self, ring: &RingDecal, r: &GridRect<f32>, redisplay: bool) {
        let (left, top, right, bottom) = (r.x1, r.y1, r.x2, r.y2);
        let left_cell = floor_magic(left);
        let top_cell = floor_magic(top);
        let right_cell = ceil_magic(right);
        let width = right - left;
        let bottom_cell = ceil_magic(bottom);
        let height = bottom - top;
        let cx = f32::midpoint(right, left);
        let cy = f32::midpoint(bottom, top);
        let outer_half = f64::from(width) * 0.5;
        let outer_r = outer_half.to_f32_lossy();
        let outer_r2 = outer_r * outer_r;
        let inner_half = (outer_half * 0.8999999761581421).to_f32_lossy();
        let inner_r2 = inner_half * inner_half;
        let band_a = ceil_magic(0.1f32 * height);
        let band_top = band_a.wrapping_add(top_cell);
        let band_b = ceil_magic(height * 0.2f32);
        let lower_band = bottom_cell.wrapping_sub(band_b);
        let upper_band = band_b.wrapping_add(top_cell);
        let band_low = bottom_cell.wrapping_sub(band_a);
        // sqrtf(r2 - min(d2, r2)): the minss keeps d2 when d2 < r2.
        let half = |d2: f32, r2: f32| (r2 - if d2 < r2 { d2 } else { r2 }).sqrt();
        let row = |yb: i32| {
            let d = cy - yb.to_f32_lossy();
            let d2 = d * d;
            let o = half(d2, outer_r2);
            let i = half(d2, inner_r2);
            (floor_magic(cx - o), ceil_magic(cx - i), floor_magic(i + cx), ceil_magic(o + cx))
        };
        let (outer_left_a, inner_left_a, inner_right_a, outer_right_a) = row(band_top);
        let (outer_left_b, inner_left_b, inner_right_b, outer_right_b) = row(upper_band);
        let (outer_left_c, inner_left_c, inner_right_c, outer_right_c) = row(lower_band);
        // The last one adds `-0.5f + x` and `0.5f + x`: the same sums.
        let (outer_left_d, inner_left_d, inner_right_d, outer_right_d) = row(band_low);
        let mut mid_left = if inner_left_b > inner_left_c { inner_left_b } else { inner_left_c };
        let mid_right = if inner_right_c > inner_right_b { inner_right_b } else { inner_right_c };
        if mid_left > mid_right {
            mid_left = mid_right;
        }
        let rects = [
            GridRect { x1: outer_left_a, y1: top_cell, x2: outer_right_a, y2: band_top },
            GridRect { x1: outer_left_d, y1: band_low, x2: outer_right_d, y2: bottom_cell },
            GridRect { x1: left_cell, y1: upper_band, x2: mid_left, y2: lower_band },
            GridRect { x1: mid_right, y1: upper_band, x2: right_cell, y2: lower_band },
            GridRect { x1: outer_left_b, y1: band_top, x2: inner_left_a, y2: upper_band },
            GridRect { x1: outer_left_c, y1: lower_band, x2: inner_left_d, y2: band_low },
            GridRect { x1: inner_right_a, y1: band_top, x2: outer_right_b, y2: upper_band },
            GridRect { x1: inner_right_d, y1: lower_band, x2: outer_right_c, y2: band_low },
        ];
        for (k, rc) in rects.iter().enumerate() {
            let id = ring.overlays[k];
            if redisplay {
                self.update_static_overlay_rect(id, rc);
            } else {
                let c = self.clip(rc);
                self.overlays.items[id as usize].rect = c;
            }
        }
    }

    /// Builds the decal's texture matrix: scale and offset, then rotation about the center when `rotation != 0`. The half extents grow by |sin|/|cos| when both texture scales are 1.
    /// Stores the matrix in the overlay(s) at `transform`, with flag bit 1 set when a texture scale is not 1.
    /// For a ring decal (overlay < 0), the eight overlays are updated via [`update_ring_decal_overlays`]. Otherwise [`update_static_overlay_rect`] is called with `redisplay`, or the clipped rect is stored directly.
    pub fn update_decal(&mut self, d: &Decal, redisplay: bool) {
        let aspect = d.aspect;
        let size = d.size;
        let aspect_scale = d.aspect_scale;
        let inv_size = 1.0f32 / size;
        let mut half_size = 0.5f32 * size;
        let aspect_product = aspect * aspect_scale;
        let mut half_height = size * aspect_product * 0.5f32;
        let mut m = Matrix4 { m: [[0.0; 4]; 4] };
        m.m[2][2] = 1.0;
        m.m[3][3] = 1.0;
        let mut x = d.x;
        let scale_u = d.scale_u;
        let dx = half_size - x;
        let zero = inv_size * 0.0f32;
        let norm_dx = dx * inv_size;
        let su_inv = inv_size * scale_u;
        let zero_su = zero * scale_u;
        let offset_u = norm_dx * scale_u;
        m.m[0][0] = su_inv;
        m.m[1][0] = zero_su;
        m.m[2][0] = zero_su;
        let mut y = d.y;
        let scale_v = d.scale_v;
        let dy = half_height - y;
        let inv_aspect = inv_size / aspect_product;
        let zero_v = inv_aspect * 0.0f32;
        let norm_dy = dy * inv_aspect;
        let sv_zero = zero_v * scale_v;
        let sv_inv = inv_aspect * scale_v;
        let offset_v = norm_dy * scale_v;
        m.m[0][1] = sv_zero;
        m.m[1][1] = sv_zero;
        m.m[2][1] = sv_inv;
        let tex_offset = d.texture_offset;
        m.m[3][0] = offset_u + tex_offset;
        m.m[3][1] = offset_v + tex_offset;
        if d.rotation != 0.0 || d.rotation.is_nan() {
            let cx = d.x;
            let cy = d.y;
            let (s, c) = sincosf(d.rotation * 6.283_185_5f32);
            let mut rot = Matrix4 { m: [[0.0; 4]; 4] };
            rot.m[0] = [c, 0.0, s, 0.0];
            rot.m[1] = [0.0, 1.0, 0.0, 0.0];
            rot.m[2] = [-s, 0.0, c, 0.0];
            let one_minus_c = 1.0f64 - f64::from(c);
            let cx_term = f64::from(cx) * one_minus_c;
            rot.m[3] = [
                (f64::from(cy * s) + cx_term).to_f32_lossy(),
                0.0,
                (f64::from(cy) * one_minus_c - f64::from(cx * s)).to_f32_lossy(),
                1.0,
            ];
            m = mat_mul(&rot, &m);
            if d.scale_u == 1.0 && d.scale_v == 1.0 {
                let abs_c = c.abs();
                let abs_s = if s < 0.0 { -s } else { s };
                half_size *= aspect_product * abs_s + abs_c;
                half_height *= abs_s / aspect_product + abs_c;
            }
            x = d.x;
            y = d.y;
        }
        let ext_x = self.inv_cell_width * (x - half_size);
        let ext_y = self.inv_cell_width * (y - half_height);
        let rect_x = self.inv_cell_width * (half_size + x);
        let rect_y = self.inv_cell_width * (half_height + y);
        let scaled = d.scale_u != 1.0 || d.scale_v != 1.0;
        let store = |o: &mut Overlay| {
            o.transform = m;
            o.flags = if scaled { o.flags | 2 } else { o.flags & !2 };
        };
        if d.overlay < 0 {
            let ring = self.ring_decals.items[(d.overlay & 0x7fff_ffff).wrap::<usize>()];
            for &id in &ring.overlays {
                store(&mut self.overlays.items[id as usize]);
            }
            let rf = GridRect { x1: ext_x, y1: ext_y, x2: rect_x, y2: rect_y };
            self.update_ring_decal_overlays(&ring, &rf, redisplay);
            return;
        }
        let id = d.overlay.cast_unsigned();
        store(&mut self.overlays.items[id as usize]);
        let r =
            GridRect { x1: floor_magic(ext_x), y1: floor_magic(ext_y), x2: ceil_magic(rect_x), y2: ceil_magic(rect_y) };
        if redisplay {
            self.update_static_overlay_rect(id, &r);
            return;
        }
        let c = self.clip(&r);
        self.overlays.items[id as usize].rect = c;
    }

    /// The box in cells, with x and z grown by 0.07 and rounded out. It is stretched by `(max.y - min.y) / 16` cells (rounded up) on the sides the sun direction points to: right if x > 0, else left; far if z > 0, else near. Then it is clipped to the terrain.
    /// The point count and points are not used.
    pub fn calc_shadow_terrain_rect(&self, dir: &Vector3, _n: i32, _pts: &[Vector3], b: &BoundingBox) -> GridRect<i32> {
        let f88 = self.inv_cell_width;
        let mut x1 = floor_magic((b.min.x + 0.07f32) * f88);
        let mut x2 = ceil_magic(f88 * (b.max.x + -0.07f32));
        let mut y1 = floor_magic(f88 * (0.07f32 + b.min.z));
        let mut y2 = ceil_magic(f88 * (-0.07f32 + b.max.z));
        let h = ceil_magic((b.max.y - b.min.y) * 0.0625f32);
        if dir.x > 0.0 {
            x2 = x2.wrapping_add(h);
        } else {
            x1 = x1.wrapping_sub(h);
        }
        if dir.z > 0.0 {
            y2 = h.wrapping_add(y2);
        } else {
            y1 = y1.wrapping_sub(h);
        }
        self.clip(&GridRect { x1, y1, x2, y2 })
    }
}

/// The width of a terrain cell in metres, which a render-only manager uses in place of the city's.
const RENDER_ONLY_CELL_WIDTH: f32 = 16.0;

impl Default for OverlayState {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayManager {
    pub fn new() -> Rc<Self> {
        let m = Self::unpublished();
        OVERLAY_MANAGERS.with(|s| s.publish(&m));
        m
    }

    /// A manager in its initial state, not yet in the typed slot the game's overlay producers resolve.
    fn unpublished() -> Rc<Self> {
        Rc::new_cyclic(|me| OverlayManager { me: me.clone(), st: RefCell::new(OverlayState::new()) })
    }

    /// This exists only in Avenue: an overlay manager for a render-only terrain of `cells_x` x `cells_z` cells (a
    /// neighbouring city of the region), set up as the view's first manager (with the spatial grid, no redisplay).
    /// See [`Self::new_render_only_slot`].
    pub fn new_render_only(cells_x: i32, cells_z: i32) -> Rc<Self> {
        Self::new_render_only_slot(cells_x, cells_z, false, false)
    }

    /// This exists only in Avenue: an overlay manager for a render-only terrain, initialised as `init` does with
    /// Init's two flags, but with the terrain size given instead of read from the city. It reads no game service: it is
    /// never published where the game's overlay producers look, never subscribes to messages, and takes the texture
    /// factory the terrain view already holds. Its shadow settings are the game's ([`Self::read_shadow_settings`]).
    pub fn new_render_only_slot(cells_x: i32, cells_z: i32, no_grid: bool, redisplay: bool) -> Rc<Self> {
        let m = Self::unpublished();
        {
            let mut s = m.st.borrow_mut();
            s.render_only = true;
            s.no_grid = no_grid;
            s.redisplay_flag = redisplay;
            s.initialized = true;
            s.factory = crate::terrain_view3_d::with_view_statics(|v| v.texture_binding_factory.clone());
            s.cell_count_x = cells_x;
            s.cell_count_z = cells_z;
            let w = RENDER_ONLY_CELL_WIDTH;
            s.cell_width = w;
            s.inv_cell_width = 1.0f32 / w;
            let ex = cells_x.to_f32_lossy() * w;
            let ez = cells_z.to_f32_lossy() * w;
            s.extent = [ex, ex, ez];
            s.world = GridRect { x1: 0, y1: 0, x2: cells_x, y2: cells_z };
            s.decal_count = 0;
            s.vbe_state = 0;
            s.overlay_texture = s.factory.clone().and_then(|f| f.get_binding_by_id(OVERLAY_TEXTURE_ID));
        }
        m.init_draw_states();
        let mut s = m.st.borrow_mut();
        if !s.no_grid {
            s.sds_shift = 0;
            s.sds_width = s.cell_count_x.cast_unsigned();
            s.sds_height = s.cell_count_z.cast_unsigned();
            let n = s.sds_height.wrapping_mul(s.sds_width) as usize;
            s.sds.resize(n, Vec::new());
            s.generation = 0;
        }
        drop(s);
        m.read_shadow_settings();
        m
    }

    /// This exists only in Avenue: takes the shadow mode and quality from the render properties (12 and 4), as `init`
    /// and the render-properties-changed message do for the open city's managers, so a neighbouring city's shadows
    /// take the same pass (and its night fade) as the open city's. Without render properties the settings stay.
    pub fn read_shadow_settings(&self) {
        let Some(rp) = ctx().try_render_properties() else { return };
        let mut s = self.st.borrow_mut();
        s.shadow_mode = rp.int_value(RP_INT_SHADOWS);
        s.shadow_quality = rp.int_value(RP_INT_SHADOW_QUALITY);
    }

    /// Fills the draw-state vector with five packed render states. The float is passed as the 12th argument. Then the combiner words and bytes are set.
    pub fn init_draw_states(&self) {
        use ::av_scene3d::packed_render_state::PackedRenderStateBits;
        let mut s = self.st.borrow_mut();
        s.draw_states.resize(5, [0, 0]);
        let pack = |a7, a8, a9, a10, f, a12, last: bool| {
            let mut p = PackedRenderStateBits::default();
            if last {
                p.pack_render_state(true, true, true, true, true, 1, false, a7, a8, a9, a10, f, a12, -1);
            } else {
                p.pack_render_state(true, false, true, false, true, 1, false, a7, a8, a9, a10, f, a12, -1);
            }
            [p.state, p.mask]
        };
        s.draw_states[0] = pack(3, 4, 5, -1, -1.0f32, 1, false);
        s.draw_states[1] = pack(3, 4, 1, -1, -1.0f32, 1, false);
        s.draw_states[2] = pack(3, 0, 2, -1, -1.0f32, 1, false);
        s.draw_states[3] = pack(4, 4, 5, -1, -1.0f32, 1, false);
        s.draw_states[4] = pack(1, 4, 5, 4, 0.5f32, -1, true);
        let mut put =
            |off: usize, bytes: &[u8]| s.combiners[off - 0x58..off - 0x58 + bytes.len()].copy_from_slice(bytes);
        put(0x58, &0x200u16.to_le_bytes());
        put(0x5c, &1u16.to_le_bytes());
        put(0x5e, &[2]);
        put(0x64, &0x100u16.to_le_bytes());
        put(0x68, &1u16.to_le_bytes());
        put(0x6a, &[1]);
        put(0x70, &0u16.to_le_bytes());
        put(0x74, &0u16.to_le_bytes());
    }

    pub fn init(&self, view: Option<Rc<dyn TerrainViewInterface>>, no_grid: bool, f2a: bool) {
        {
            let mut s = self.st.borrow_mut();
            s.terrain_view = view;
            s.no_grid = no_grid;
            s.redisplay_flag = f2a;
            s.initialized = true;
            s.factory = ::av_api::services::ctx().try_texture_binding_factory_service();
            s.terrain = ctx().try_terrain();
            let t = s.terrain.clone().expect("Init: SL::spTerrain is null");
            s.cell_count_x = t.cell_count_x();
            s.cell_count_z = t.cell_count_z();
            let w = t.cell_width();
            s.cell_width = w;
            s.inv_cell_width = 1.0f32 / w;
            let ex = s.cell_count_x.to_f32_lossy() * w;
            let ez = s.cell_count_z.to_f32_lossy() * w;
            s.extent = [ex, ex, ez];
            s.world = GridRect { x1: 0, y1: 0, x2: s.cell_count_x, y2: s.cell_count_z };
            s.decal_count = 0;
            s.vbe_state = 0;
            s.overlay_texture = None;
            let f = s.factory.clone().expect("Init: no cIS3DTextureBindingFactory");
            let b = f.get_binding_by_id(OVERLAY_TEXTURE_ID);
            s.overlay_texture = b;
        }
        self.init_draw_states();
        {
            let mut s = self.st.borrow_mut();
            if !s.no_grid {
                s.sds_shift = 0;
                s.sds_width = s.cell_count_x.cast_unsigned();
                s.sds_height = s.cell_count_z.cast_unsigned();
                let n = s.sds_height.wrapping_mul(s.sds_width) as usize;
                s.sds.resize(n, Vec::new());
                s.generation = 0;
            }
        }
        if let (Some(ms2), Some(me)) = (ms2(), self.me.upgrade()) {
            let target: TargetRef = me;
            ms2.subscribe::<msg::EffectsParsed>(&target);
        }
        let rp = ctx().render_properties();
        let mut s = self.st.borrow_mut();
        s.shadow_mode = rp.int_value(RP_INT_SHADOWS);
        s.shadow_quality = rp.int_value(RP_INT_SHADOW_QUALITY);
    }

    /// Moves a decal. Only decal ids (`(int)id <= -2`) are handled. Does nothing when both coordinates moved less than 0.0001. Otherwise sets the new center and updates the decal, redisplaying when the grid is present. A decal past the end of this manager's slots is left alone.
    pub fn move_decal_impl(&self, id: u32, p: &Vector2) {
        if id.cast_signed() > -2 {
            return;
        }
        let mut s = self.st.borrow_mut();
        let i = (id & 0x7fff_ffff) as usize;
        let Some(d) = s.decals.items.get_mut(i) else { return };
        let dx = p.x - d.x;
        if dx.abs() < 0.0001f32 {
            let dy = p.y - d.y;
            if dy.abs() < 0.0001f32 {
                return;
            }
        }
        d.x = p.x;
        d.y = p.y;
        let d = *d;
        let redisplay = !s.no_grid;
        s.update_decal(&d, redisplay);
    }

    /// Copies the info into the decal's fields (`size` through `overlay`), then updates the decal, redisplaying when the
    /// grid is present. A decal past the end of this manager's slots is left alone.
    pub fn update_decal_info_impl(&self, id: u32, info: &OverlayManagerDecalInfo) {
        if id.cast_signed() > -2 {
            return;
        }
        let mut s = self.st.borrow_mut();
        let i = (id & 0x7fff_ffff) as usize;
        let Some(d) = s.decals.items.get_mut(i) else { return };
        d.x = info.x;
        d.y = info.y;
        d.size = info.arg1;
        d.rotation = info.arg2;
        d.aspect_scale = info.scale_10;
        d.scale_u = info.scale_14;
        d.scale_v = info.scale_18;
        d.texture_offset = info.value_1c;
        d.info_flags = info.flags;
        let d = *d;
        let redisplay = !s.no_grid;
        s.update_decal(&d, redisplay);
    }

    /// Writes the decal's info (`size` through `overlay`) into `info`. Leaves `info` untouched for ids that
    /// are not decals, or that are past the end of this manager's slots.
    pub fn decal_info_impl(&self, id: u32, info: &mut OverlayManagerDecalInfo) {
        if id.cast_signed() > -2 {
            return;
        }
        let s = self.st.borrow();
        let Some(d) = s.decals.items.get((id & 0x7fff_ffff) as usize) else { return };
        *info = OverlayManagerDecalInfo {
            x: d.x,
            y: d.y,
            arg1: d.size,
            arg2: d.rotation,
            scale_10: d.aspect_scale,
            scale_14: d.scale_u,
            scale_18: d.scale_v,
            value_1c: d.texture_offset,
            flags: d.info_flags,
        };
    }

    /// On `MSG_RENDER_PROPERTIES_CHANGED`, rereads render properties 12 and 4 (int) and 27 (bool). Always returns true.
    pub fn do_message_impl(&self, msg_type: u32) -> bool {
        if msg_type != Self::RENDER_PROPERTIES_CHANGED {
            return true;
        }
        let rp = ctx().render_properties();
        let mut s = self.st.borrow_mut();
        s.shadow_mode = rp.int_value(RP_INT_SHADOWS);
        s.shadow_quality = rp.int_value(RP_INT_SHADOW_QUALITY);
        s.overlays_enabled = u8::from(rp.bool_value(RP_BOOL_OVERLAYS));
        true
    }

    fn factory(&self) -> Rc<dyn TextureBindingFactoryInterface> {
        self.st.borrow().factory.clone().expect("+0xb8 (cIS3DTextureBindingFactory) is null")
    }
}

impl MessageTarget2Interface for OverlayManager {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg.get_type())
    }
}

impl OverlayManager {
    /// The render properties message `DoMessage` tests (`cmpl $0xc9f775bb`): the catalog's
    /// `EffectsParsed` (Application's sender name; the receivers call it "render properties changed").
    pub const RENDER_PROPERTIES_CHANGED: u32 = <msg::EffectsParsed as MessageId>::ID;
}

impl Object for OverlayManager {
    // AddRef and Release are the base object's and keep no count here.
    framework::interfaces! { OverlayManager {
        dyn OverlayManagerInterface,
        dyn Object,
    } }
}

thread_local! {
    /// The overlay managers this crate created, kept typed next to the interface the view hands out.
    static OVERLAY_MANAGERS: av_iface::concrete_slot::ConcreteSlot<OverlayManager> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl OverlayManager {
    /// The overlay manager behind an overlay-manager interface handle, read from this crate's
    /// typed slot: the shadow path uses `add_shadow_impl`, which takes the binding as an `Option`
    /// and so is not on the interface. None for a manager this crate did not create (a test double).
    pub fn concrete(m: &Rc<dyn OverlayManagerInterface>) -> Option<Rc<OverlayManager>> {
        OVERLAY_MANAGERS.with(|s| s.get(m))
    }
}

impl OverlayManagerInterface for OverlayManager {
    /// Looks up the binding by id from the factory, then calls the binding-based `AddDecal`. Releases the binding afterwards.
    fn add_decal(&self, binding_id: u32, position: &Vector2, width: f32, rotation: f32) -> i32 {
        let b = self.factory().get_binding_by_id(binding_id);
        self.add_decal_binding(b.as_ref().map(|r| r as &TextureBindingRef), position, width, rotation)
    }
    /// As above, with the binding looked up by key.
    fn add_decal_key(&self, key: &PersistResourceKey, position: &Vector2, width: f32, rotation: f32) -> i32 {
        let b = self.factory().get_binding_by_key(key);
        self.add_decal_binding(b.as_ref().map(|r| r as &TextureBindingRef), position, width, rotation)
    }
    /// Forwards to [`OverlayManager::add_decal_full`] with no key and the given binding. The overlay keeps its own reference on the binding ([`binding_rc`]).
    fn add_decal_binding(
        &self,
        texture_binding: Option<&TextureBindingRef>,
        position: &Vector2,
        width: f32,
        rotation: f32,
    ) -> i32 {
        self.add_decal_full(None, texture_binding.map(binding_rc), position, width, rotation)
    }
    /// Adds a decal from the texture, passing a null second argument.
    fn add_decal_string_texture(
        &self,
        cached_string_texture: Option<&Rc<dyn CachedStringTextureInterface>>,
        position: &Vector2,
        width: f32,
        rotation: f32,
    ) -> i32 {
        self.add_decal_full(cached_string_texture.cloned(), None, position, width, rotation)
    }
    /// Delegates to [`OverlayManager::add_ring_decal_impl`].
    fn add_ring_decal(&self, ring_id: u32, position: &Vector2, size: f32, rotation: f32) -> i32 {
        self.add_ring_decal_impl(ring_id, position, size, rotation)
    }
    /// Delegates to [`OverlayManager::add_height_map_impl`].
    fn add_height_map(&self, height_map_id: u32) -> i32 {
        self.add_height_map_impl(height_map_id)
    }
    /// Returns -1 when shadows are off. Otherwise builds a key from `SHADOW_DECAL_TYPE`, the factory's resource group and the id, and passes it to the key-based shadow decal call. That call's result is discarded, and this always returns -1.
    fn add_shadow_decal(&self, instance_id: u32, position: &Vector2, width: f32, height: f32, enabled: bool) -> i32 {
        if self.st.borrow().shadow_mode == 0 {
            return -1;
        }
        let group = self.factory().get_res_group();
        let key = PersistResourceKey { type_id: SHADOW_DECAL_TYPE, group_id: group, instance_id };
        self.add_shadow_decal_key(&key, position, width, height, enabled);
        -1
    }
    /// Delegates to [`OverlayManager::add_shadow_decal_key_impl`].
    fn add_shadow_decal_key(
        &self,
        key: &PersistResourceKey,
        position: &Vector2,
        width: f32,
        height: f32,
        enabled: bool,
    ) -> i32 {
        self.add_shadow_decal_key_impl(key, position, width, height, enabled)
    }
    /// Delegates to [`OverlayManager::add_shadow_impl`] (the binding as in [`binding_rc`]).
    fn add_shadow(
        &self,
        texture_binding: &TextureBindingRef,
        count: i32,
        vertices: &[Vector3],
        uvs: &[Vector2],
        bounding_box: &BoundingBox,
        transform: &Transform,
    ) -> u32 {
        self.add_shadow_impl(Some(binding_rc(texture_binding)), count, vertices, uvs, bounding_box, transform)
    }
    /// Delegates to [`OverlayManager::move_decal_impl`].
    fn move_decal(&self, decal_id: u32, position: &Vector2) {
        self.move_decal_impl(decal_id, position);
    }
    /// Delegates to [`OverlayManager::update_decal_info_impl`].
    fn update_decal_info(&self, decal_id: u32, decal_info: &OverlayManagerDecalInfo) {
        self.update_decal_info_impl(decal_id, decal_info);
    }
    /// Delegates to [`OverlayManager::decal_info_impl`].
    fn decal_info(&self, decal_id: u32, out_decal_info: &mut OverlayManagerDecalInfo) {
        self.decal_info_impl(decal_id, out_decal_info);
    }
    /// Does nothing for -1. A decal id (`< 0`) frees the decal slot (if its word is -1, it is reset to 0 and appended to the free list), then continues with the decal's overlay. A ring overlay (`< 0` again) has `RemoveOverlay` called on each of its eight overlays, rereading them from the ring, and then the ring slot is freed the same way. A plain overlay has its rect removed with `SDSRemove` and the static overlay redisplayed when there is a grid, then its slot is freed. The binding is not released here.
    ///
    /// An id past the end of this manager's slots (a stale id another manager handed out) is ignored.
    fn remove_overlay(&self, overlay_id: u32) {
        if overlay_id == u32::MAX {
            return;
        }
        let mut id = overlay_id;
        if (id.cast_signed()) < 0 {
            let di = id & 0x7fff_ffff;
            {
                let mut s = self.st.borrow_mut();
                let Some(decal) = s.decals.items.get(di as usize) else { return };
                id = decal.overlay.cast_unsigned();
                free_slot(&mut s.decals, di, |d| &mut d.slot);
            }
            if (id.cast_signed()) < 0 {
                let ri = id & 0x7fff_ffff;
                if ri as usize >= self.st.borrow().ring_decals.items.len() {
                    return;
                }
                for k in 0..8 {
                    let o = self.ring_overlay(ri, k);
                    self.remove_overlay(o);
                }
                free_slot(&mut self.st.borrow_mut().ring_decals, ri, |r| &mut r.slot);
                return;
            }
        }
        let mut s = self.st.borrow_mut();
        let Some(overlay) = s.overlays.items.get(id as usize) else { return };
        if !s.no_grid {
            let r = overlay.rect;
            s.sds_remove(id, &r);
            s.redisplay_static_overlay(id);
        }
        free_slot(&mut s.overlays, id, |o| &mut o.slot);
    }
    /// A ring passes `SetOverlayEnabled` to each of its eight overlays. Otherwise the enabled flag (bit 0) is set or cleared, then the static overlay is redisplayed when there is a grid.
    fn set_overlay_enabled(&self, overlay_id: u32, enabled: bool) {
        match self.setter_target(overlay_id) {
            Target::None => {}
            Target::Ring(ri) => {
                for k in 0..8 {
                    let o = self.ring_overlay(ri, k);
                    self.set_overlay_enabled(o, enabled);
                }
            }
            Target::Overlay(i) => {
                let mut s = self.st.borrow_mut();
                let o = &mut s.overlays.items[i as usize];
                o.flags = if enabled { o.flags | 1 } else { o.flags & !1 };
                if !s.no_grid {
                    s.redisplay_static_overlay(i);
                }
            }
        }
    }
    /// A ring passes `SetOverlayAlpha` to each of its eight overlays. Without a grid the alpha is just stored. Otherwise nothing happens when the value is unchanged. It is stored and redisplayed when the new value is exactly 0 or 1, or when its absolute change from the old value, computed as a double, exceeds 0.05. A NaN is not stored.
    fn set_overlay_alpha(&self, overlay_id: u32, alpha: f32) {
        match self.setter_target(overlay_id) {
            Target::None => {}
            Target::Ring(ri) => {
                for k in 0..8 {
                    let o = self.ring_overlay(ri, k);
                    self.set_overlay_alpha(o, alpha);
                }
            }
            Target::Overlay(i) => {
                let mut s = self.st.borrow_mut();
                let f29 = s.no_grid;
                let o = &mut s.overlays.items[i as usize];
                if f29 {
                    o.alpha = alpha;
                    return;
                }
                let old = o.alpha;
                if old == alpha {
                    return;
                }
                if alpha == 0.0f32 || alpha == 1.0f32 || f64::from((alpha - old).abs()) > ALPHA_EPSILON {
                    o.alpha = alpha;
                    s.redisplay_static_overlay(i);
                }
            }
        }
    }
    /// A ring passes `SetOverlayColor` to each of its eight overlays. Otherwise the color is stored, and the static overlay is redisplayed when there is a grid.
    fn set_overlay_color(&self, overlay_id: u32, color: &Vector3) {
        match self.setter_target(overlay_id) {
            Target::None => {}
            Target::Ring(ri) => {
                for k in 0..8 {
                    let o = self.ring_overlay(ri, k);
                    self.set_overlay_color(o, color);
                }
            }
            Target::Overlay(i) => {
                let mut s = self.st.borrow_mut();
                s.overlays.items[i as usize].color = *color;
                if !s.no_grid {
                    s.redisplay_static_overlay(i);
                }
            }
        }
    }
    /// A ring passes `SetOverlayDrawMode` to each of its eight overlays. Otherwise the mode is stored, and the static overlay is redisplayed when there is a grid.
    fn set_overlay_draw_mode(&self, overlay_id: u32, draw_mode: OverlayManagerDrawMode) {
        match self.setter_target(overlay_id) {
            Target::None => {}
            Target::Ring(ri) => {
                for k in 0..8 {
                    let o = self.ring_overlay(ri, k);
                    self.set_overlay_draw_mode(o, draw_mode);
                }
            }
            Target::Overlay(i) => {
                let mut s = self.st.borrow_mut();
                s.overlays.items[i as usize].draw_mode = draw_mode.0;
                if !s.no_grid {
                    s.redisplay_static_overlay(i);
                }
            }
        }
    }
    /// A ring passes `SetOverlayFlags` to each of its eight overlays. Otherwise bit 0 of the argument's low byte sets flag 0x40, which is never cleared. No redisplay happens.
    fn set_overlay_flags(&self, id: u32, new_flags: u32) {
        match self.setter_target(id) {
            Target::None => {}
            Target::Ring(ri) => {
                for k in 0..8 {
                    let o = self.ring_overlay(ri, k);
                    self.set_overlay_flags(o, new_flags);
                }
            }
            Target::Overlay(i) => {
                if (new_flags.trunc::<u8>()) & 1 == 0 {
                    return;
                }
                self.st.borrow_mut().overlays.items[i as usize].flags |= 0x40;
            }
        }
    }
    /// Does nothing for -1, or for an id past the end of this manager's slots. A decal's overlay is updated; a ring overlay is indexed with the raw word. Sets flag 0x20, then writes the texture transform rows (s, 0, 0, 0), (0, -s, 0, 0), (s, 0, 1, 0), (0, b * s + 1, 0, 1), where `s = 1.0 / scale` and `b` is the bias. The static overlay is redisplayed when there is a grid.
    fn set_height_map_params(&self, id: u32, scale: f32, bias: f32) {
        if id == u32::MAX {
            return;
        }
        let mut s = self.st.borrow_mut();
        let mut i = id;
        if (i.cast_signed()) < 0 {
            let Some(decal) = s.decals.items.get((i & 0x7fff_ffff) as usize) else { return };
            i = decal.overlay.cast_unsigned();
        }
        let inv_scale = 1.0f32 / scale;
        let neg_inv = -inv_scale;
        let bias_term = bias * inv_scale + 1.0f32;
        let Some(o) = s.overlays.items.get_mut(i as usize) else { return };
        o.flags |= 0x20;
        o.transform = Matrix4 {
            m: [
                [inv_scale, 0.0, 0.0, 0.0],
                [0.0, neg_inv, 0.0, 0.0],
                [inv_scale, 0.0, 1.0, 0.0],
                [0.0, bias_term, 0.0, 1.0],
            ],
        };
        if !s.no_grid {
            s.redisplay_static_overlay(i);
        }
    }
    /// Returns false for -1. Otherwise returns flag bit 0 of the overlay; for a ring, that of its first overlay.
    fn overlay_is_enabled(&self, id: u32) -> bool {
        match self.getter_target(id) {
            None => false,
            Some(i) => self.st.borrow().overlays.items[i as usize].flags & 1 != 0,
        }
    }
    /// Returns 0.0 for -1; otherwise returns the stored alpha.
    fn overlay_alpha(&self, id: u32) -> f32 {
        match self.getter_target(id) {
            None => 0.0,
            Some(i) => self.st.borrow().overlays.items[i as usize].alpha,
        }
    }
    /// Returns (0, 0, 0) for -1; otherwise returns the stored color.
    fn overlay_color(&self, id: u32) -> Vector3 {
        match self.getter_target(id) {
            None => Vector3 { x: 0.0, y: 0.0, z: 0.0 },
            Some(i) => self.st.borrow().overlays.items[i as usize].color,
        }
    }
    /// Returns 0 for -1; otherwise returns the stored draw mode.
    fn overlay_draw_mode(&self, id: u32) -> OverlayManagerDrawMode {
        match self.getter_target(id) {
            None => OverlayManagerDrawMode(0),
            Some(i) => OverlayManagerDrawMode(self.st.borrow().overlays.items[i as usize].draw_mode),
        }
    }
    /// Returns 0 for -1; otherwise returns 1 or 0 from flag bit 6 (0x40).
    fn overlay_flags(&self, id: u32) -> i32 {
        match self.getter_target(id) {
            None => 0,
            Some(i) => (self.st.borrow().overlays.items[i as usize].flags >> 6 & 1) as i32,
        }
    }
    /// Formats the stats string with `Sprintf` as "%d decals, %d shadows", using the decal and shadow counts.
    fn get_stats_string(&self, out_string: &mut EngineString) {
        let s = self.st.borrow();
        *out_string = EngineString::from_str(&format!(
            "{} decals, {} shadows",
            s.decal_count.cast_signed(),
            s.shadow_count.cast_signed()
        ));
    }
}

/// The `SetOverlayAlpha` threshold of 0.05 is compared against the alpha step.
const ALPHA_EPSILON: f64 = 0.05;

/// Where the per-overlay setters go: nothing (-1), the eight overlays of a ring decal, or one overlay.
enum Target {
    None,
    Ring(u32),
    Overlay(u32),
}

/// Frees a slot the same way `remove_overlay` does, but only when its word is -1 (in use). The word is set to 0 and the slot is linked after the tail: the tail's word becomes the index, or the head when there is no tail. The slot then becomes the tail. A slot past the end of the array is left alone.
fn free_slot<T>(a: &mut SlotArray<T>, i: u32, word: impl Fn(&mut T) -> &mut u32) {
    if a.items.get_mut(i as usize).is_none_or(|slot| *word(slot) != u32::MAX) {
        return;
    }
    *word(&mut a.items[i as usize]) = 0;
    if a.aux_head == u32::MAX {
        a.free_head = i;
    } else {
        let t = a.aux_head as usize;
        *word(&mut a.items[t]) = i;
    }
    a.aux_head = i;
}

impl OverlayManager {
    /// -1 is a no-op. A decal (`< 0`) goes to its overlay, which may itself be a ring (`< 0` again). An overlay,
    /// decal or ring past the end of this manager's slots (a stale id another manager handed out) is a no-op too, so a
    /// setter never touches a slot the id does not name.
    fn setter_target(&self, id: u32) -> Target {
        if id == u32::MAX {
            return Target::None;
        }
        let s = self.st.borrow();
        let mut i = id;
        if (i.cast_signed()) < 0 {
            let Some(decal) = s.decals.items.get((i & 0x7fff_ffff) as usize) else { return Target::None };
            i = decal.overlay.cast_unsigned();
            if (i.cast_signed()) < 0 {
                let ri = i & 0x7fff_ffff;
                return if (ri as usize) < s.ring_decals.items.len() { Target::Ring(ri) } else { Target::None };
            }
        }
        if (i as usize) < s.overlays.items.len() { Target::Overlay(i) } else { Target::None }
    }

    /// Returns None for -1. A decal goes to its overlay, and a ring goes to its first overlay. An id leading past the
    /// end of this manager's slots answers None too, so the getters read it as -1.
    fn getter_target(&self, id: u32) -> Option<u32> {
        if id == u32::MAX {
            return None;
        }
        let s = self.st.borrow();
        let mut i = id;
        if (i.cast_signed()) < 0 {
            i = s.decals.items.get((i & 0x7fff_ffff) as usize)?.overlay.cast_unsigned();
            if (i.cast_signed()) < 0 {
                i = s.ring_decals.items.get((i & 0x7fff_ffff) as usize)?.overlays[0];
            }
        }
        ((i as usize) < s.overlays.items.len()).then_some(i)
    }

    /// The `k`-th overlay of ring `ri`, reread before each virtual call as the original does; -1 (a no-op for every
    /// caller) for a ring past the end of this manager's slots.
    fn ring_overlay(&self, ri: u32, k: usize) -> u32 {
        self.st.borrow().ring_decals.items.get(ri as usize).map_or(u32::MAX, |ring| ring.overlays[k])
    }
}

/// The overlay manager as the view object that the terrain view's init registers with the renderer.
impl av_iface::ViewObject3DInterface for OverlayManager {
    /// Draws the overlays through the terrain view. The view is reached through this crate's typed slot of view wrappers. If that view is currently drawing itself (borrowed), no overlays are drawn this time.
    fn update(&self, dc: &av_iface::DrawContext) -> bool {
        let view = self.st.borrow().terrain_view.clone();
        let Some(com) = view.and_then(|v| crate::terrain_view3_d::TerrainView3DCom::concrete(&v)) else {
            return true;
        };
        let Ok(v) = com.view.try_borrow() else { return true };
        let dc: &::av_scene3d::draw_context::DrawContext = dc;
        OverlayManager::update(self, &v, dc)
    }
    /// Always returns 0.
    fn pick(
        &self,
        _a: &Vector3,
        _b: &Vector3,
        _dc: Option<&av_iface::DrawContext>,
        _hit: Option<&mut [f32; 3]>,
    ) -> bool {
        false
    }
}

/// The `DrawContext` as `DrawOverlays` uses it: each method is the context's own (av_scene3d), or the
/// driver's own.
impl OverlayDrawContext for ::av_scene3d::draw_context::DrawContext {
    fn set_transparency(&self, alpha: f32) {
        ::av_scene3d::draw_context::DrawContext::set_transparency(self, alpha);
    }
    fn reset_transparency(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_transparency(self);
    }
    fn set_shade(&self, color: &Vector3) {
        ::av_scene3d::draw_context::DrawContext::set_shade(self, color);
    }
    fn set_self_lit_shade(&self, color: &Vector3) {
        ::av_scene3d::draw_context::DrawContext::set_self_lit_shade(self, color);
    }
    fn reset_shade(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_shade(self);
    }
    /// Enables `state` on the graphics driver.
    fn driver_enable(&self, state: u32) {
        self.driver.borrow().as_ref().expect("SC4DrawContext +0x40 (driver)").enable(state);
    }
    /// Disables `state` on the graphics driver.
    fn driver_disable(&self, state: u32) {
        self.driver.borrow().as_ref().expect("SC4DrawContext +0x40 (driver)").disable(state);
    }
    /// Returns whether `state` is enabled on the graphics driver.
    fn driver_is_enabled(&self, state: u32) -> bool {
        self.driver.borrow().as_ref().expect("SC4DrawContext +0x40 (driver)").is_enabled(state)
    }
    fn set_texture(&self, id: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, id, stage);
    }
    fn set_tex_color(&self, color: &[f32; 4]) {
        ::av_scene3d::draw_context::DrawContext::set_tex_color(self, color);
    }
    fn enable_alpha_test_flag(&self, on: bool) {
        ::av_scene3d::draw_context::DrawContext::enable_alpha_test_flag(self, on);
    }
    fn set_alpha_func(&self, func: i32, reference: f32) {
        ::av_scene3d::draw_context::DrawContext::set_alpha_func(self, func, reference);
    }
    /// Sets the texture combiner for the given stage from 12 bytes of combiner data.
    fn set_tex_combiner(&self, combiner: &[u8], stage: i32) {
        let mut c = graphic::simgl::driver::GDCombiner::default();
        c.bytes.copy_from_slice(&combiner[..12]);
        ::av_scene3d::draw_context::DrawContext::set_tex_combiner(self, &c, stage);
    }
    fn draw_paint_triangles(&self, vertices: &[PaintVertex]) {
        let count = vertices.len().trunc::<u32>();
        let data = vertices.as_ptr().cast::<u8>();
        // SAFETY: `PaintVertex` is `repr(C)` with the layout of the format, `data` holds `count` of them, and the
        // driver copies them during the call.
        unsafe { self.draw_prims_buffer(PRIM_TRIANGLES, VERTEX_FORMAT_PAINT, count, data) }
    }
}

impl OverlayManager {
    /// Removes the overlay manager's notification from the message service, then releases the view, terrain and factory references in that order, zeroing each before release. Clears the overlays and empties the decal vector without running destructors. The free list head is set to -1 and its tail as the constructor sets it; the width is not known from the source. A flag is cleared. Ring decals are left as they are.
    pub fn shutdown(&self) {
        if let (Some(ms2), Some(me)) = (ms2(), self.me.upgrade()) {
            let target: TargetRef = me;
            ms2.unsubscribe::<msg::EffectsParsed>(&target);
        }
        let view = self.st.borrow_mut().terrain_view.take();
        drop(view);
        let terrain = self.st.borrow_mut().terrain.take();
        drop(terrain);
        let factory = self.st.borrow_mut().factory.take();
        drop(factory);
        let mut s = self.st.borrow_mut();
        s.overlays.clear();
        s.decals.items.clear();
        s.decals.free_head = u32::MAX;
        s.decals.aux_head = u32::MAX;
        s.initialized = false;
    }

    /// Collects the overlays to draw into `out`, using the view's culling info. The view is passed in because the stored handle has no path to its concrete type.
    pub fn sds_find_overlays_to_draw(&self, view: &crate::terrain_view3_d::TerrainView3D, out: &mut Vec<u32>) {
        out.clear();
        view.get_culling_info(|r0, r1, cs, ce| self.sds_find_overlays_to_draw_with(out, r0, r1, cs, ce));
    }

    /// Clears `out`, then walks the spatial grid over the culling rows and columns, stepping by a power-of-two cell size. A per-query pass mark advances each time. Each overlay found whose mark differs is marked and appended to `out` in order. Column vectors are indexed by the already-shifted row.
    pub fn sds_find_overlays_to_draw_with(
        &self,
        out: &mut Vec<u32>,
        row_start: i32,
        row_end: i32,
        col_start: &[i32],
        col_end: &[i32],
    ) {
        let mut st = self.st.borrow_mut();
        let s = &mut *st;
        let shift = u32::from(s.sds_shift);
        let step = 1i32.wrapping_shl(shift);
        let first_row = row_start >> (shift & 31);
        let last_row = row_end.wrapping_add(step).wrapping_sub(2) >> (shift & 31);
        s.generation = s.generation.wrapping_add(1);
        if first_row >= last_row {
            return;
        }
        let step_mask = step.wrapping_sub(2);
        let mut row_idx = i64::from(first_row);
        loop {
            let sh = u32::from(s.sds_shift) & 31;
            let row = row_idx.wrap::<usize>();
            let mut c = col_start[row] >> sh;
            let c_end = col_end[row].wrapping_add(step_mask) >> sh;
            while c < c_end {
                let cell = s.sds_width.wrapping_mul(row_idx.trunc::<u32>()).wrapping_add(c.cast_unsigned()) as usize;
                for &idx in &s.sds[cell] {
                    let o = &mut s.overlays.items[idx as usize];
                    if o.draw_generation != s.generation {
                        o.draw_generation = s.generation;
                        out.push(idx);
                    }
                }
                c += 1;
            }
            row_idx += 1;
            if last_row == row_idx.trunc::<i32>() {
                return;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// OverlayManager: Add* and Draw* (sheet R-O2-01).
// ---------------------------------------------------------------------------------------------

use crate::ground_paint::PaintVertex;
use crate::terrain_selection_view::PackedRenderState;
use crate::terrain_view3_d::{TerrainRenderContext, TerrainView3D};
use crate::thread_state::THREAD_STATE;
use av_api::msg;
use av_api::services::ctx;
use framework::cast::*;
use framework::message2::{MessageId, MessageServer2Ext};

/// Index of the bool render property read by overlay and decal drawing. Other bool indices: 10 for decals, 9 for shadows, 11 for fine shadows.
pub const DC_BOOL_28: u32 = 28;
pub const DC_BOOL_DECALS: u32 = 10;
pub const DC_BOOL_SHADOWS: u32 = 9;
pub const DC_BOOL_FINE_SHADOWS: u32 = 11;
/// The driver state `DrawShadowsRough` turns on (checked and enabled as state 7).
pub const DRIVER_STATE_7: u32 = 7;
/// The alpha function both shadow passes set (`SetAlphaFunc(6, ..)`).
pub const ALPHA_FUNC_6: i32 = 6;
/// Shadows fainter than 0.05 (as a double) are not drawn.
const SHADOW_MIN_STRENGTH: f64 = 0.05;
/// The driver's triangle-list primitive.
const PRIM_TRIANGLES: u32 = 0;
/// The driver's position + diffuse + one texture coordinate vertex format (24 bytes).
const VERTEX_FORMAT_PAINT: u32 = graphic::simgl_help::vertex_format::vf::V3F_C4UB_T2F;

/// Calls the overlay passes make on the draw context, in addition to those the terrain view makes, since the terrain view is handed the context. The render property bools, vertex colors, texture transform and model-view matrix are handled by the terrain context, which grid drawing also uses. The av_scene3d draw context provides every member; its impl of this trait waits on its `TerrainRenderContext` impl, the supertrait.
pub trait OverlayDrawContext: TerrainRenderContext {
    /// `DrawContext::SetTransparency(float)`.
    fn set_transparency(&self, _alpha: f32);
    /// `DrawContext::ResetTransparency()`.
    fn reset_transparency(&self);
    /// `DrawContext::SetShade(Vector3` const&).
    fn set_shade(&self, _color: &Vector3);
    /// `DrawContext::SetSelfLitShade(Vector3` const&).
    fn set_self_lit_shade(&self, _color: &Vector3);
    /// `DrawContext::ResetShade()`.
    fn reset_shade(&self);
    /// Enables `state` on the graphics driver.
    fn driver_enable(&self, _state: u32);
    /// Disables the given state on the graphics driver.
    fn driver_disable(&self, _state: u32);
    /// Reports whether the given state is enabled on the graphics driver.
    fn driver_is_enabled(&self, _state: u32) -> bool;
    /// `DrawContext::SetTexture(int`, int) with a plain texture id (a cached string texture's).
    /// A TextureBindingRef's first texture goes through `set_terrain_texture(binding, 0, stage)`.
    fn set_texture(&self, _id: i32, _stage: i32);
    /// `DrawContext::SetTexColor(Vector4` const&).
    fn set_tex_color(&self, _color: &[f32; 4]);
    /// `DrawContext::EnableAlphaTestFlag(bool)`.
    fn enable_alpha_test_flag(&self, _on: bool);
    /// `DrawContext::SetAlphaFunc(int`, float).
    fn set_alpha_func(&self, _func: i32, _reference: f32);
    /// `DrawContext::SetTexCombiner(cGDCombiner` const&, int): the 12 bytes of the combiner.
    fn set_tex_combiner(&self, _combiner: &[u8], _stage: i32);
    /// Draws a world-space triangle list of painted ground (position, diffuse and one texture coordinate). Only
    /// called when ground paint exists; a context that is never given any may leave it out.
    fn draw_paint_triangles(&self, _vertices: &[PaintVertex]) {
        unimplemented!("this draw context does not draw ground paint")
    }
}

/// The reference the overlay keeps on a `TextureBindingRef` of the overlay manager
/// (held in `binding`): cloning the handle is the add-ref.
pub fn binding_rc(b: &TextureBindingRef) -> Rc<TextureBindingRef> {
    Rc::new(b.add_ref())
}

/// Adds a decal to the slot array and returns its index.
fn decal_add_slot(a: &mut SlotArray<Decal>, d: &Decal) -> u32 {
    a.add_slot(d)
}

/// Adds a ring decal to the slot array and returns its index.
fn ring_add_slot(a: &mut SlotArray<RingDecal>, r: &RingDecal) -> u32 {
    a.add_slot(r)
}

/// The renderer's lighting manager.
fn lighting_manager() -> Rc<dyn LightingManagerInterface> {
    let r = ctx().renderer();
    let r = r.clone();
    r.get_lighting_manager().expect("cISC43DRender::GetLightingManager: null")
}

/// The texture binding's info (read from the texture binding factory) and the
/// decal aspect `(float)height / (float)width` (both unsigned) the Add*Decal functions store in
/// `aspect`.
fn binding_aspect(f: &dyn TextureBindingFactoryInterface, b: &TextureBindingRef) -> f32 {
    let mut info = TextureBindingInfo::default();
    f.get_binding_info(b, &mut info);
    info.height.to_f32_lossy() / info.width.to_f32_lossy()
}

/// The decal the Add*Decal functions fill: `aspect_scale`, `texture_offset` and `rotation` set to
/// 1.0, 0.0 and 0; the
/// slot word is left as it was (stack garbage in the original, 0 here).
fn new_decal(pos: Vector2, size: f32, rotation: f32) -> Decal {
    Decal {
        slot: 0,
        x: pos.x,
        y: pos.y,
        size,
        rotation,
        aspect_scale: 1.0,
        scale_u: 1.0,
        scale_v: 1.0,
        texture_offset: 0.0,
        info_flags: 0,
        aspect: 0.0,
        overlay: 0,
    }
}

impl OverlayManager {
    /// Returns -1 when neither a string texture nor a binding is given. The aspect comes from the string texture's size when there is no binding, otherwise from the texture factory's binding info.
    /// Creates one overlay (flag 0x90) holding both references, registers it in the slot array, updates the decal, adds the overlay, then registers the decal and returns its index with the high bit 0x80000000 set.
    pub fn add_decal_full(
        &self,
        text: Option<Rc<dyn CachedStringTextureInterface>>,
        binding: Option<Rc<TextureBindingRef>>,
        pos: &Vector2,
        size: f32,
        rotation: f32,
    ) -> i32 {
        if text.is_none() && binding.is_none() {
            return -1;
        }
        let mut d = new_decal(*pos, size, rotation);
        d.aspect = match &binding {
            None => {
                let (w, h) = text.as_ref().unwrap().get_texture_size();
                h.cast_unsigned().to_f32_lossy() / w.cast_unsigned().to_f32_lossy()
            }
            Some(b) => binding_aspect(&*self.factory(), b),
        };
        let mut o = Overlay::new();
        o.binding = binding;
        o.string_texture = StringTexture(text);
        o.flags |= 0x90;
        let mut s = self.st.borrow_mut();
        let id = s.overlays.add_slot(&o);
        d.overlay = id.cast_signed();
        s.update_decal(&d, false);
        s.add_overlay(id);
        let di = decal_add_slot(&mut s.decals, &d);
        (di | 0x8000_0000).cast_signed()
    }

    /// Returns -1 when the binding cannot be found in the texture factory.
    /// Otherwise creates eight overlays (flag 0x10) arranged as a ring, registers the ring, points the decal at it with the high bit 0x80000000 set, updates the decal, adds the eight overlays, then registers the decal.
    pub fn add_ring_decal_impl(&self, id: u32, pos: &Vector2, size: f32, rotation: f32) -> i32 {
        let f = self.factory();
        let b = f.get_binding_by_id(id);
        let Some(b) = b else { return -1 };
        let mut d = new_decal(*pos, size, rotation);
        d.aspect = binding_aspect(&*f, &b);
        let mut ring = RingDecal::default();
        let mut s = self.st.borrow_mut();
        for k in 0..8 {
            let mut o = Overlay::new();
            o.binding = Some(b.clone());
            o.flags |= 0x10;
            ring.overlays[k] = s.overlays.add_slot(&o);
        }
        let ri = ring_add_slot(&mut s.ring_decals, &ring);
        d.overlay = (ri | 0x8000_0000).cast_signed();
        s.update_decal(&d, false);
        for k in 0..8 {
            s.add_overlay(ring.overlays[k]);
        }
        let di = decal_add_slot(&mut s.decals, &d);
        (di | 0x8000_0000).cast_signed()
    }

    /// Returns -1 when shadows are disabled or the binding cannot be found in the texture factory.
    /// Creates one overlay (flag 8) and updates the decal. When flipped, column 1 of the texture matrix becomes column 3 minus column 1.
    /// The second matrix is the texture matrix multiplied by a fixed transform that scales x and y by 0.5 and offsets them by 0.25.
    /// Adds the overlay and registers the decal.
    pub fn add_shadow_decal_key_impl(
        &self,
        key: &PersistResourceKey,
        pos: &Vector2,
        size: f32,
        rotation: f32,
        flip: bool,
    ) -> i32 {
        if self.st.borrow().shadow_mode == 0 {
            return -1;
        }
        let mut d = new_decal(*pos, size, rotation);
        let f = self.factory();
        let b = f.get_binding_by_key(key);
        let Some(b) = b else { return -1 };
        d.aspect = binding_aspect(&*f, &b);
        let mut o = Overlay::new();
        o.binding = Some(b);
        o.flags |= 8;
        let mut s = self.st.borrow_mut();
        let id = s.overlays.add_slot(&o);
        d.overlay = id.cast_signed();
        s.update_decal(&d, false);
        let o = &mut s.overlays.items[id as usize];
        if flip {
            let m = &mut o.transform.m;
            for r in m.iter_mut() {
                r[1] = r[3] - r[1];
            }
        }
        let k =
            Matrix4 { m: [[0.5, 0.0, 0.0, 0.0], [0.0, 0.5, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.25, 0.25, 0.0, 1.0]] };
        o.transform2 = mat_mul(&o.transform, &k);
        s.add_overlay(id);
        let di = decal_add_slot(&mut s.decals, &d);
        (di | 0x8000_0000).cast_signed()
    }

    /// Returns -1 when the binding is missing.
    /// Otherwise creates an overlay with the binding, matrix and rect, sets its flags to the given bits, registers it, adds it to the overlay list, and returns its id.
    pub fn add_overlay_binding(
        &self,
        binding: Option<Rc<TextureBindingRef>>,
        rect: &GridRect<i32>,
        m: &Matrix4,
        bits: u64,
    ) -> u32 {
        let Some(b) = binding else { return u32::MAX };
        let mut o = Overlay::new();
        o.binding = Some(b);
        o.transform = *m;
        o.rect = *rect;
        o.flags |= bits;
        let mut s = self.st.borrow_mut();
        let id = s.overlays.add_slot(&o);
        s.add_overlay(id);
        id
    }

    /// Looks up the binding by id in the texture factory, then delegates to [`Self::add_overlay_binding`].
    pub fn add_overlay_id(&self, id: u32, rect: &GridRect<i32>, m: &Matrix4, bits: u64) -> u32 {
        let b = self.factory().get_binding_by_id(id);
        self.add_overlay_binding(b, rect, m, bits)
    }

    /// Adds a height map overlay covering the whole terrain, with a matrix whose y scale is 2 / `CellCountX` and flags 0x12.
    pub fn add_height_map_impl(&self, id: u32) -> i32 {
        let (cx, cz) = {
            let s = self.st.borrow();
            (s.cell_count_x, s.cell_count_z)
        };
        let mut m = Matrix4 { m: [[0.0; 4]; 4] };
        m.m[1][1] = 2.0f32 / cx.to_f32_lossy();
        m.m[2][2] = 1.0;
        m.m[3][3] = 1.0;
        let r = GridRect { x1: 0, y1: 0, x2: cx, y2: cz };
        self.add_overlay_id(id, &r, &m, 0x12).cast_signed()
    }

    /// Returns -1 when shadows are disabled or the lighting manager cannot compute the shadow projection.
    /// The terrain rect comes from the lighting manager's full-terrain rect calculation (which may also fail) when render property 12 is at least 5. Otherwise it comes from the rect calculation using the shadow direction.
    /// A render-only manager (a neighbouring city's) always uses its own rect calculation: the lighting manager's grid
    /// and heights are the open city's, so its rect could reach past the neighbour's terrain.
    /// Adds an overlay with the binding, rect, projection and flag 8. The second matrix is the projection multiplied by a scale and offset that fit the uv bounds into 0.25..0.75.
    pub fn add_shadow_impl(
        &self,
        binding: Option<Rc<TextureBindingRef>>,
        n: i32,
        verts: &[Vector3],
        uvs: &[Vector2],
        bbox: &BoundingBox,
        xf: &Transform,
    ) -> u32 {
        if self.st.borrow().shadow_mode == 0 {
            return u32::MAX;
        }
        let lm = lighting_manager();
        let mut proj = Matrix4 { m: [[0.0; 4]; 4] };
        if !lm.calc_shadow_projection(n, verts, Some(uvs), xf, &mut proj) {
            return u32::MAX;
        }
        let rp = ctx().render_properties();
        let render_only = self.st.borrow().render_only;
        let rect = if !render_only && rp.int_value(RP_INT_SHADOWS) >= 5 {
            let mut r = IntRect::default();
            if !lm.calc_shadow_terrain_rect(n, Some(verts), bbox, &mut r) {
                return u32::MAX;
            }
            GridRect { x1: r.left, y1: r.top, x2: r.right, y2: r.bottom }
        } else {
            let dir = lm.get_shadow_direction();
            self.st.borrow().calc_shadow_terrain_rect(&dir, 0, &[], bbox)
        };
        let id = self.add_overlay_binding(binding, &rect, &proj, 8);
        if id == u32::MAX {
            return u32::MAX;
        }
        let (mut x1, mut y1) = (uvs[0].x, uvs[0].y);
        let (mut x0, mut y0) = (x1, y1);
        let mut i = 1;
        while i < n {
            let (u, v) = (uvs[i.wrap::<usize>()].x, uvs[i.wrap::<usize>()].y);
            x0 = if u < x0 { u } else { x0 };
            y0 = if v < y0 { v } else { y0 };
            x1 = if u > x1 { u } else { x1 };
            y1 = if v > y1 { v } else { y1 };
            i += 1;
        }
        let w = x1 - x0;
        let h = y1 - y0;
        let w2 = w + w;
        let h2 = h + h;
        let mut t = Matrix4 { m: [[0.0; 4]; 4] };
        t.m[0][0] = 1.0f32 / w2;
        t.m[1][1] = 1.0f32 / h2;
        t.m[2][2] = 1.0;
        t.m[3] = [0.25f32 - x0 / w2, 0.25f32 - y0 / h2, 0.0, 1.0];
        self.st.borrow_mut().overlays.items[id as usize].transform2 = mat_mul(&proj, &t);
        id
    }
}

/// The overlay of `idx` when `keep` accepts it, copied out so the draw calls run without the state borrowed.
/// The overlays a pass skips are only looked at, never copied.
fn overlay_if(m: &OverlayManager, idx: u32, keep: impl FnOnce(&Overlay) -> bool) -> Option<Overlay> {
    let s = m.st.borrow();
    let o = &s.overlays.items[idx as usize];
    keep(o).then(|| o.clone())
}

/// Whether the decal pass draws `o`: a used slot whose low flag byte matches 0x91 under `mask`.
fn is_drawn_decal(o: &Overlay, mask: u8) -> bool {
    o.slot == u32::MAX && ((o.flags.trunc::<u8>() ^ 0x91) & mask) == 0
}

/// Whether the shadow passes draw `o`: a used slot with flags 9 (enabled shadow).
fn is_drawn_shadow(o: &Overlay) -> bool {
    o.slot == u32::MAX && o.flags & 9 == 9
}

/// `draw_states`[i] as the PackedRenderStateBits `SetRenderState` takes.
fn draw_state(m: &OverlayManager, i: usize) -> PackedRenderState {
    let [state, mask] = m.st.borrow().draw_states[i];
    PackedRenderState { state, mask }
}

/// The 12 bytes of the combiner at `off`.
fn combiner(m: &OverlayManager, off: usize) -> [u8; 12] {
    let mut c = [0u8; 12];
    c.copy_from_slice(&m.st.borrow().combiners[off - 0x58..off - 0x58 + 12]);
    c
}

impl OverlayManager {
    /// Draws the overlays and always returns true.
    /// Takes the concrete 3D terrain view, since the terrain view field is a trait object and the caller supplies the 3D view.
    pub fn update(&self, view: &TerrainView3D, dc: &dyn OverlayDrawContext) -> bool {
        self.draw_overlays(view, dc);
        true
    }

    /// Does nothing when there is no grid and flag 28 is set.
    /// Computes the inverse of the model-view matrix from the transposed cofactors divided by the determinant of row 0.
    /// Collects the overlays to draw: every used slot when there is no grid or the item's flag is clear, otherwise the result of the find-overlays-to-draw routine.
    /// Extends the vertex buffer, then draws decals (flag 10), then shadows (flag 9). The full shadow pass is used when the shadow mode is at least 3 and flag 11 is set, otherwise the rough pass.
    /// Clears the stage 0 texture transform, restores the depth offset, and releases the buffer extension.
    pub fn draw_overlays(&self, view: &TerrainView3D, dc: &dyn OverlayDrawContext) {
        let (f29, f34) = {
            let s = self.st.borrow();
            (s.no_grid, s.overlays_enabled)
        };
        if f29 && dc.render_property_bool(DC_BOOL_28) {
            return;
        }
        dc.reset_model_view_transform();
        let m = dc.get_model_view_matrix();
        let c = cofactors(&m);
        let det = m.m[0][3] * c.m[0][3] + (m.m[0][2] * c.m[0][2] + (m.m[0][0] * c.m[0][0] + m.m[0][1] * c.m[0][1]));
        let k = 1.0f32 / det;
        let mut inv = Matrix4 { m: [[0.0; 4]; 4] };
        for i in 0..4 {
            for j in 0..4 {
                inv.m[i][j] = c.m[j][i] * k;
            }
        }
        let depth = dc.depth_offset();
        let mut list = THREAD_STATE.with(|tls| std::mem::take(&mut *tls.s_overlays_to_draw.borrow_mut()));
        if f29 || f34 == 0 {
            list.clear();
            let s = self.st.borrow();
            for (i, o) in s.overlays.items.iter().enumerate() {
                if o.slot == u32::MAX {
                    list.push(i.trunc::<u32>());
                }
            }
        } else {
            self.sds_find_overlays_to_draw(view, &mut list);
        }
        let vbe = crate::vert_buf_extn::get_vertex_buffer_extension(&dc.driver());
        self.st.borrow_mut().vbe_state = u64::from(vbe);
        if !list.is_empty() && dc.render_property_bool(DC_BOOL_DECALS) {
            self.draw_decals(&inv, view, dc, &list);
        }
        // Exists only in Avenue (mod ground paint): drawn once, by the static land manager (the grid one that is not
        // for water), under the shadows and whether or not any game overlay is in sight.
        if !f29 && !self.st.borrow().redisplay_flag && !self.st.borrow().render_only {
            crate::ground_paint::draw(dc);
        }
        if !list.is_empty() && dc.render_property_bool(DC_BOOL_SHADOWS) {
            // Exists only in Avenue (mod shaders): the game's own flat shadows, which a mod's shadows may
            // replace.
            let _class = graphic::wgpu_driver::tag_draws(graphic::wgpu_driver::DrawClass::GameShadow);
            if self.st.borrow().shadow_mode >= 3 && dc.render_property_bool(DC_BOOL_FINE_SHADOWS) {
                self.draw_shadows(&inv, view, dc, &list);
            } else {
                self.draw_shadows_rough(&inv, view, dc, &list);
            }
        }
        THREAD_STATE.with(|tls| *tls.s_overlays_to_draw.borrow_mut() = list);
        dc.clear_tex_transform(0);
        dc.set_depth_offset(depth);
        if self.st.borrow().vbe_state == 0 {
            return;
        }
        crate::vert_buf_extn::release_vertex_buffer_extension();
        self.st.borrow_mut().vbe_state = 0;
    }

    /// Sets the depth offset to 2 and resets the counter to 0.
    /// For each used overlay whose flags match under mask 0x91 (or 0x11 when there is no grid): sets alpha, shading or self-lit shading (flag 0x40) with vertex colours, its draw state, its texture (the binding's first, else the string texture's id), filtering (1, 7), wraps (3, 2) for flag 0x20, (3, 3) for flag 2, otherwise (2, 2), and the texture matrix inv * matrix. Draws the rect and increments the counter.
    /// Afterwards resets transparency, shading and vertex colours.
    pub fn draw_decals(&self, inv: &Matrix4, view: &TerrainView3D, dc: &dyn OverlayDrawContext, list: &[u32]) {
        if list.is_empty() {
            return;
        }
        dc.set_depth_offset(2);
        let mask: u8 = if dc.render_property_bool(DC_BOOL_28) { 0x91 } else { 0x11 };
        self.st.borrow_mut().decal_count = 0;
        let mut drawn = 0u32;
        for &idx in list {
            let Some(o) = overlay_if(self, idx, |o| is_drawn_decal(o, mask)) else {
                continue;
            };
            dc.set_transparency(o.alpha);
            let colors = if o.flags & 0x40 == 0 {
                dc.set_shade(&o.color);
                true
            } else {
                dc.set_self_lit_shade(&o.color);
                false
            };
            dc.enable_vertex_colors(colors, false);
            dc.set_render_state(&draw_state(self, o.draw_mode as usize));
            match &o.binding {
                None => {
                    let t = o.string_texture.0.as_ref().expect("DrawDecals: overlay without +0xb8 nor +0xc0");
                    dc.set_texture(t.get_texture_id(), 0);
                }
                Some(b) => dc.set_terrain_texture(Some(b), 0, 0),
            }
            dc.set_tex_filtering(1, 7, 0);
            let (ws, wt) = if o.flags & 0x20 != 0 {
                (3, 2)
            } else if o.flags & 2 != 0 {
                (3, 3)
            } else {
                (2, 2)
            };
            dc.set_tex_wrap_modes(ws, wt, 0);
            dc.set_tex_transform4(&mat_mul(inv, &o.transform), 0);
            self.draw_rect(view, dc, &o.rect);
            drawn = drawn.wrapping_add(1);
        }
        self.st.borrow_mut().decal_count = drawn;
        dc.reset_transparency();
        dc.reset_shade();
        dc.enable_vertex_colors(true, true);
    }

    /// The lighting manager's shadow parameters (strength, alpha reference, color),
    /// SetTexColor(color, strength) and the alpha test (`strength * alpha` when alpha > 0), as
    /// both shadow passes begin. The parameters start at zero (the alpha reference is uninitialized
    /// in the original: 0 here).
    fn begin_shadows(dc: &dyn OverlayDrawContext, lm: &dyn LightingManagerInterface) -> (f32, f32, Vector3) {
        let mut strength = 0.0f32;
        let mut alpha = 0.0f32;
        let mut color = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        lm.get_shadow_params(&mut strength, &mut alpha, &mut color);
        dc.set_tex_color(&[color.x, color.y, color.z, strength]);
        if alpha > 0.0 {
            dc.enable_alpha_test_flag(true);
            dc.set_alpha_func(ALPHA_FUNC_6, strength * alpha);
        } else {
            dc.enable_alpha_test_flag(false);
        }
        (strength, alpha, color)
    }

    /// Sets draw state 4 and enables driver state 7, disabling it again at the end if it was off. Sets the shadow parameters, the overlay texture with filtering (1, 1), wraps (2, 2) and the combiner, the depth offset to 3, and the counter to 0.
    /// For each used overlay with flags 9: sets the texture matrix to inv * shadow matrix, draws the rect and increments the counter.
    pub fn draw_shadows_rough(&self, inv: &Matrix4, view: &TerrainView3D, dc: &dyn OverlayDrawContext, list: &[u32]) {
        if list.is_empty() {
            return;
        }
        dc.set_render_state(&draw_state(self, 4));
        let was_on = dc.driver_is_enabled(DRIVER_STATE_7);
        dc.driver_enable(DRIVER_STATE_7);
        Self::begin_shadows(dc, &*lighting_manager());
        let tex = self.st.borrow().overlay_texture.clone();
        dc.set_terrain_texture(Some(tex.as_ref().expect("DrawShadowsRough: +0x128 is null")), 0, 0);
        dc.set_tex_filtering(1, 1, 0);
        dc.set_tex_wrap_modes(2, 2, 0);
        dc.set_tex_combiner(&combiner(self, 0x58), 0);
        dc.set_depth_offset(3);
        self.st.borrow_mut().shadow_count = 0;
        let mut drawn = 0u32;
        for &idx in list {
            // Only the shadow matrix and the rect are read: nothing reference-counted is copied.
            let shadow = {
                let s = self.st.borrow();
                let o = &s.overlays.items[idx as usize];
                is_drawn_shadow(o).then(|| (o.transform2, o.rect))
            };
            let Some((transform2, rect)) = shadow else {
                continue;
            };
            dc.set_tex_transform4(&mat_mul(inv, &transform2), 0);
            self.draw_rect(view, dc, &rect);
            drawn = drawn.wrapping_add(1);
        }
        self.st.borrow_mut().shadow_count = drawn;
        if was_on {
            return;
        }
        dc.driver_disable(DRIVER_STATE_7);
    }

    /// Sets draw state 4, the shadow parameters, filtering (1, 1) and the combiner on stage 0.
    /// With an overlay texture, stage 1 is set up when the render mode is not 4: filtering (0, 0), wraps (2, 2) and the combiner for mode 4 or the other one.
    /// Sets the depth offset to 3 and the counter to 0.
    /// For each used overlay with flags 9: in mode 4 the texture matrix is inv * shadow matrix. Otherwise it uses the binding, wraps (2, 2), or (3, 3) for flag 0xa, stage 0 inv * matrix and stage 1 inv * shadow matrix. Strength is multiplied by the lighting manager's strength at the rect's centre, unless the water-surface flag is set.
    /// An overlay whose strength is below 0.05 is skipped. Otherwise the alpha func and texture colour use that strength.
    /// Draws with the rect routine, or with the mixed water and land routine when the water-surface flag is set and the rect has fewer water vertices than (w + 1) * (h + 1). Increments the counter.
    /// At the end disables texture state flag 1.
    pub fn draw_shadows(&self, inv: &Matrix4, view: &TerrainView3D, dc: &dyn OverlayDrawContext, list: &[u32]) {
        if list.is_empty() {
            return;
        }
        dc.set_render_state(&draw_state(self, 4));
        let lm = lighting_manager();
        let (strength, alpha, color) = Self::begin_shadows(dc, &*lm);
        let (q, tex, f2a, half_cell) = {
            let s = self.st.borrow();
            (s.shadow_quality, s.overlay_texture.clone(), s.redisplay_flag, s.cell_width * 0.5f32)
        };
        dc.set_tex_filtering(1, 1, 0);
        dc.set_tex_combiner(&combiner(self, 0x58), 0);
        if let Some(t) = tex.as_ref() {
            let stage = i32::from(q != 4);
            dc.enable_texture_state_flag(true, stage);
            dc.set_terrain_texture(Some(t), 0, stage);
            dc.set_tex_filtering(0, 0, stage);
            dc.set_tex_wrap_modes(2, 2, stage);
            dc.set_tex_combiner(&combiner(self, if q == 4 { 0x70 } else { 0x64 }), stage);
        }
        dc.set_depth_offset(3);
        self.st.borrow_mut().shadow_count = 0;
        let mut drawn = 0u32;
        for &idx in list {
            let Some(o) = overlay_if(self, idx, is_drawn_shadow) else {
                continue;
            };
            if q == 4 {
                dc.set_tex_transform4(&mat_mul(inv, &o.transform2), 0);
            } else {
                dc.set_terrain_texture(Some(o.binding.as_ref().expect("DrawShadows: +0xb8 is null")), 0, 0);
                if o.flags & 0xa == 0 {
                    dc.set_tex_wrap_modes(2, 2, 0);
                } else {
                    dc.set_tex_wrap_modes(3, 3, 0);
                }
                dc.set_tex_transform4(&mat_mul(inv, &o.transform), 0);
                dc.set_tex_transform4(&mat_mul(inv, &o.transform2), 1);
                let r = &o.rect;
                let cx = r.x2.wrapping_add(r.x1).to_f32_lossy();
                let cy = r.y2.wrapping_add(r.y1).to_f32_lossy();
                let at = Vector2 { x: cx * half_cell, y: half_cell * cy };
                let s = if f2a { strength } else { lm.get_shadow_strength_from_location(&at) * strength };
                if f64::from(s) < SHADOW_MIN_STRENGTH {
                    continue;
                }
                if alpha > 0.0 {
                    dc.set_alpha_func(ALPHA_FUNC_6, s * alpha);
                }
                dc.set_tex_color(&[color.x, color.y, color.z, s]);
            }
            if f2a {
                let r = o.rect;
                let terrain = self.st.borrow().terrain.clone();
                let water = match (terrain, self.st.borrow().render_only) {
                    (Some(t), _) => t.number_of_water_vertices_rect(&r),
                    // A render-only terrain has no water data: treat the rect as all land.
                    (None, true) => 0,
                    (None, false) => panic!("DrawShadows: +0xa8 (spTerrain) is null"),
                };
                let cells =
                    r.y2.wrapping_add(1).wrapping_sub(r.y1).wrapping_mul(r.x2.wrapping_add(1).wrapping_sub(r.x1));
                if water < cells {
                    self.draw_mixed_water_and_land_rect(view, dc, &r);
                } else {
                    self.draw_rect(view, dc, &r);
                }
            } else {
                self.draw_rect(view, dc, &o.rect);
            }
            drawn = drawn.wrapping_add(1);
        }
        self.st.borrow_mut().shadow_count = drawn;
        dc.enable_texture_state_flag(false, 1);
    }

    /// Grows the rect by one at the right and bottom.
    /// With the water-surface flag, draws the water surface subset. Otherwise draws the terrain mesh subset, using the vertex buffer extension when present.
    /// Uses the draw frustum when grid flag 29 is clear, otherwise the view frustum.
    pub fn draw_rect(&self, view: &TerrainView3D, dc: &dyn OverlayDrawContext, r: &GridRect<i32>) {
        #[cfg(test)]
        if rect_hook::call("DrawRect", r) {
            return;
        }
        let (f2a, f29, vbe) = {
            let s = self.st.borrow();
            (s.redisplay_flag, s.no_grid, s.vbe_state)
        };
        let rect = [r.x1, r.y1, r.x2.wrapping_add(1), r.y2.wrapping_add(1)];
        if f2a {
            if f29 {
                view.draw_water_surface_subset_in_view_frustum(rect, dc);
            } else {
                view.draw_water_surface_subset_in_draw_frustum(rect, dc);
            }
            return;
        }
        if vbe == 0 {
            if !f29 {
                view.draw_terrain_mesh_subset_in_draw_frustum(rect, dc);
                return;
            }
            view.draw_terrain_mesh_subset_in_view_frustum(rect, dc);
            return;
        }
        // The vertex buffer extension is only tested for presence here; its storage lives in the vertex buffer extension module.
        if !f29 {
            view.draw_terrain_mesh_subset_with_vert_buf_extension_in_draw_frustum(dc, rect);
            return;
        }
        view.draw_terrain_mesh_subset_with_vert_buf_extension_in_view_frustum(dc, rect);
    }

    /// Grows the rect by one at the right and bottom, then draws it as a mixed water and land mesh subset.
    /// Uses the draw frustum when the grid is present, otherwise the view frustum.
    pub fn draw_mixed_water_and_land_rect(&self, view: &TerrainView3D, dc: &dyn OverlayDrawContext, r: &GridRect<i32>) {
        #[cfg(test)]
        if rect_hook::call("DrawMixedWaterAndLandRect", r) {
            return;
        }
        let rect = [r.x1, r.y1, r.x2.wrapping_add(1), r.y2.wrapping_add(1)];
        if self.st.borrow().no_grid {
            view.draw_mixed_mesh_subset_in_view_frustum(&rect, dc);
        } else {
            view.draw_mixed_mesh_subset_in_draw_frustum(&rect, dc);
        }
    }
}

/// Test seam: a test driver for the shadow pass replaces the rect-drawing calls with hooks that log the rect. A test sets the same hooks here.
#[cfg(test)]
pub(crate) mod rect_hook {
    use super::GridRect;
    use std::cell::RefCell;
    type Hook = Box<dyn Fn(&str, &GridRect<i32>)>;
    thread_local! {
        static HOOK: RefCell<Option<Hook>> = RefCell::new(None);
    }
    /// Replaces the rect-drawing calls of this thread with `hook`.
    pub fn set(hook: impl Fn(&str, &GridRect<i32>) + 'static) {
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    }
    /// Puts back the real rect-drawing calls of this thread.
    pub fn clear() {
        HOOK.with(|h| *h.borrow_mut() = None);
    }
    pub fn call(name: &str, r: &GridRect<i32>) -> bool {
        HOOK.with(|h| match &*h.borrow() {
            Some(f) => {
                f(name, r);
                true
            }
            None => false,
        })
    }
}

#[cfg(test)]
mod tests_setters_getters_and_stats;

/// Call-sequence checks for the draw passes. Each expected line stands for one draw call in the pass.
#[cfg(test)]
mod tests_draw_overlays;

/// Where the mod ground paint falls in the overlay passes.
#[cfg(test)]
mod tests_ground_paint {
    use super::*;
    use crate::ground_paint::{self, DrapedShape};
    use crate::terrain_view3_d::{TerrainDrawContext, TerrainFrustum, TerrainIndices, TerrainVerts, ViewPoint};
    use std::cell::RefCell;

    struct Lighting;
    impl Object for Lighting {}
    impl av_iface::FakeLightingManagerInterface for Lighting {
        fn get_shadow_params(&self, strength: &mut f32, _: &mut f32, _: &mut Vector3) {
            *strength = 0.5;
        }
    }
    struct Renderer(Rc<dyn LightingManagerInterface>);
    impl Object for Renderer {}
    impl av_iface::FakeRender3DInterface for Renderer {
        fn get_lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
            Some(self.0.clone())
        }
        fn force_full_redraw(&self) {}
    }

    /// Records every call that draws or changes state.
    #[derive(Default)]
    struct Dc {
        log: Rc<RefCell<Vec<String>>>,
    }
    impl Dc {
        fn push(&self, s: impl Into<String>) {
            self.log.borrow_mut().push(s.into());
        }
    }
    impl TerrainDrawContext for Dc {
        fn zoom(&self) -> i32 {
            unreachable!()
        }
        fn rotation(&self) -> i32 {
            unreachable!()
        }
        fn draw_frustum(&self) -> TerrainFrustum {
            unreachable!()
        }
        fn view_frustum(&self) -> TerrainFrustum {
            unreachable!()
        }
        fn visible_edges(&self, _: &mut i32, _: &mut i32) {
            unreachable!()
        }
        fn set_terrain_texture(&self, _: Option<&Rc<TextureBindingRef>>, _: u32, stage: i32) {
            self.push(format!("texture binding {stage}"));
        }
    }
    impl TerrainRenderContext for Dc {
        fn depth_offset(&self) -> i32 {
            0
        }
        fn set_depth_offset(&self, v: i32) {
            self.push(format!("depth offset {v}"));
        }
        fn set_render_state(&self, rs: &PackedRenderState) {
            self.push(format!("render state {:x}", rs.state));
        }
        fn set_tex_filtering(&self, _: i32, _: i32, _: i32) {
            self.push("filtering");
        }
        fn set_tex_wrap_modes(&self, _: i32, _: i32, _: i32) {
            self.push("wrap");
        }
        fn enable_texture_state_flag(&self, on: bool, stage: i32) {
            self.push(format!("texturing {on} {stage}"));
        }
        fn reset_model_view_transform(&self) {
            self.push("reset model view");
        }
        fn driver(&self) -> Rc<dyn Object> {
            OverlayManager::new()
        }
        fn set_vertex_buffer(&self, _: i32, _: u32, _: TerrainVerts) {
            unreachable!()
        }
        fn set_local_quad(&self, _: &[ViewPoint; 4]) {
            unreachable!()
        }
        fn set_index_buffer(&self, _: u32, _: TerrainIndices) {
            unreachable!()
        }
        fn draw_prims_indexed(&self, _: i32, _: i32, _: i32) {
            unreachable!()
        }
        fn draw_prims(&self, _: i32, _: i32, _: u32, _: TerrainVerts) {
            unreachable!()
        }
        fn set_water_surface_texture(&self, _: i32, _: i32) {
            unreachable!()
        }
        fn enable_blend_state_flag(&self, _: bool) {
            unreachable!()
        }
        fn enable_depth_mask_flag(&self, _: bool) {
            unreachable!()
        }
        fn set_blend_func(&self, _: i32, _: i32) {
            unreachable!()
        }
        fn set_tex_env_mode(&self, _: i32, _: i32) {
            unreachable!()
        }
        fn enable_cull_face_flag(&self, _: bool) {
            unreachable!()
        }
        fn set_depth_func(&self, _: i32) {
            unreachable!()
        }
        fn render_terrain_flag(&self) -> bool {
            unreachable!()
        }
        fn water_pass(&self) -> bool {
            unreachable!()
        }
        fn render_property_bool(&self, i: u32) -> bool {
            i == DC_BOOL_DECALS || i == DC_BOOL_SHADOWS
        }
        fn enable_vertex_colors(&self, a: bool, b: bool) {
            self.push(format!("vertex colors {a} {b}"));
        }
        fn set_tex_transform4(&self, _: &Matrix4, _: i32) {
            self.push("tex transform");
        }
        fn clear_tex_transform(&self, _: i32) {
            self.push("clear tex transform");
        }
        fn get_model_view_matrix(&self) -> Matrix4 {
            Matrix4 { m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] }
        }
    }
    impl OverlayDrawContext for Dc {
        fn set_transparency(&self, _: f32) {
            self.push("transparency");
        }
        fn reset_transparency(&self) {
            self.push("reset transparency");
        }
        fn set_shade(&self, _: &Vector3) {
            self.push("shade");
        }
        fn set_self_lit_shade(&self, _: &Vector3) {
            self.push("self lit shade");
        }
        fn reset_shade(&self) {
            self.push("reset shade");
        }
        fn driver_enable(&self, s: u32) {
            self.push(format!("enable {s}"));
        }
        fn driver_disable(&self, s: u32) {
            self.push(format!("disable {s}"));
        }
        fn driver_is_enabled(&self, _: u32) -> bool {
            false
        }
        fn set_texture(&self, _: i32, _: i32) {
            self.push("texture id");
        }
        fn set_tex_color(&self, _: &[f32; 4]) {
            self.push("tex color");
        }
        fn enable_alpha_test_flag(&self, _: bool) {
            self.push("alpha test");
        }
        fn set_alpha_func(&self, _: i32, _: f32) {
            self.push("alpha func");
        }
        fn set_tex_combiner(&self, _: &[u8], _: i32) {
            self.push("combiner");
        }
        fn draw_paint_triangles(&self, vertices: &[PaintVertex]) {
            self.push(format!("paint {}", vertices.len()));
        }
    }

    /// A manager with the given overlays, drawing every one of them; each drawn rect is logged.
    fn run(no_grid: bool, water: bool, flags: &[u64]) -> Vec<String> {
        ctx().set_renderer(Some(Rc::new(Renderer(Rc::new(Lighting))) as Rc<dyn av_iface::Render3DInterface>));
        let m = OverlayManager::new();
        {
            let mut s = m.st.borrow_mut();
            s.no_grid = no_grid;
            s.redisplay_flag = water;
            s.overlays_enabled = 0;
            s.draw_states = (0..5).map(|i| [0x100 + i, 0]).collect();
            s.overlay_texture = Some(Rc::new(TextureBindingRef::standalone(vec![77])));
            s.overlays.items = flags
                .iter()
                .map(|&flags| {
                    let mut o = Overlay::new();
                    o.slot = u32::MAX;
                    o.flags = flags;
                    o.binding = Some(Rc::new(TextureBindingRef::standalone(vec![5])));
                    o
                })
                .collect();
        }
        let dc = Dc::default();
        let log = dc.log.clone();
        rect_hook::set(move |name, _| log.borrow_mut().push(name.to_string()));
        m.draw_overlays(&TerrainView3D::new(), &dc);
        dc.log.take()
    }

    fn paint(vertices: usize) {
        ground_paint::set_shapes(vec![DrapedShape {
            mod_id: "painter".into(),
            shape_id: 1,
            order: 0,
            texture: None,
            vertices: vec![PaintVertex::default(); vertices],
        }]);
    }

    /// A decal (flags 0x11) and a shadow (flags 9).
    const DECAL_AND_SHADOW: [u64; 2] = [0x11, 9];

    #[test]
    fn without_ground_shapes_no_call_is_added() {
        let log = run(false, false, &DECAL_AND_SHADOW);
        assert!(!log.iter().any(|l| l.starts_with("paint") || l.starts_with("texturing")), "{log:?}");
        // The decal pass runs straight into the shadow pass.
        let decals_end = log.iter().position(|l| l == "vertex colors true true").unwrap();
        assert_eq!(log[decals_end + 1], "render state 104");
        assert_eq!(run(false, false, &[]), ["reset model view", "clear tex transform", "depth offset 0"]);
    }

    #[test]
    fn ground_paint_draws_after_the_decals_and_before_the_shadows() {
        let without = run(false, false, &DECAL_AND_SHADOW);
        paint(6);
        let with = run(false, false, &DECAL_AND_SHADOW);
        let at = |l: &str| with.iter().position(|x| x == l).unwrap_or_else(|| panic!("no {l}: {with:?}"));
        let decal = at("DrawRect");
        let painted = at("paint 6");
        let shadows = at("render state 104");
        assert!(decal < painted && painted < shadows, "{with:?}");
        assert_eq!(with.iter().filter(|l| *l == "DrawRect").count(), 2);
        // The paint is one block inserted between the two passes; everything else is unchanged.
        let inserted = with.len() - without.len();
        let mut rest = with.clone();
        rest.drain(shadows - inserted..shadows);
        assert_eq!(rest, without);
        assert_eq!(with[shadows - inserted..shadows][0], "depth offset 2");
        ground_paint::clear();
    }

    #[test]
    fn ground_paint_draws_without_any_game_overlay_in_large_chunks() {
        paint(32_766 + 3);
        let log = run(false, false, &[]);
        let draws: Vec<&String> = log.iter().filter(|l| l.starts_with("paint")).collect();
        assert_eq!(draws, ["paint 32766", "paint 3"]);
        assert!(log.contains(&"texturing false 0".to_string()), "{log:?}");
        assert_eq!(log.last().unwrap(), "depth offset 0");
        ground_paint::clear();
    }

    #[test]
    fn only_the_static_land_manager_draws_ground_paint() {
        paint(3);
        for (no_grid, water) in [(false, true), (true, false), (true, true)] {
            let log = run(no_grid, water, &[]);
            assert!(!log.iter().any(|l| l.starts_with("paint")), "{no_grid} {water}: {log:?}");
        }
        ground_paint::clear();
    }
}

#[cfg(test)]
mod tests_sds_add {
    use super::*;

    fn grid(w: u32, h: u32) -> OverlayState {
        let mut s = OverlayState::new();
        s.sds_shift = 0;
        s.sds_width = w;
        s.sds = vec![Vec::new(); (w * h) as usize];
        s
    }

    #[test]
    fn regular_rect_fills_each_bucket_once() {
        let mut s = grid(4, 4);
        s.sds_add(7, &GridRect { x1: 1, y1: 1, x2: 3, y2: 3 });
        let filled = s.sds.iter().filter(|b| b.as_slice() == [7]).count();
        assert_eq!(filled, 4);
        assert_eq!(s.sds.iter().map(Vec::len).sum::<usize>(), 4);
    }

    #[test]
    fn inverted_rect_terminates_and_adds_nothing() {
        let mut s = grid(4, 4);
        s.sds_add(7, &GridRect { x1: 3, y1: 0, x2: 1, y2: 3 });
        s.sds_add(7, &GridRect { x1: 0, y1: 3, x2: 3, y2: 1 });
        assert!(s.sds.iter().all(Vec::is_empty));
    }

    #[test]
    fn rect_past_the_grid_does_not_panic() {
        let mut s = grid(2, 2);
        s.sds_add(1, &GridRect { x1: 0, y1: 0, x2: 10, y2: 10 });
        assert!(s.sds.iter().all(|b| b.as_slice() == [1]));
    }

    /// Behaviour: removing an id with a rect that runs past the grid (or starts before it) clears the id from the
    /// buckets inside the grid and skips the rest, the same clamp `sds_add` uses.
    /// Why: a neighbouring tile's shadow overlay could keep a rect sized for the open city (a 128-cell tile with a rect
    /// reaching row 128); dropping the tile then indexed bucket 16389 of 16384 and panicked in the destructor.
    #[test]
    fn remove_with_a_rect_past_the_grid_does_not_panic() {
        let mut s = grid(4, 4);
        s.sds_add(5, &GridRect { x1: 0, y1: 0, x2: 4, y2: 4 });
        s.sds_add(6, &GridRect { x1: 1, y1: 1, x2: 2, y2: 2 });
        s.sds_remove(5, &GridRect { x1: -3, y1: -3, x2: 40, y2: 40 });
        assert!(s.sds.iter().all(|b| !b.contains(&5)), "every copy inside the grid is gone");
        assert_eq!(s.sds.iter().map(Vec::len).sum::<usize>(), 1, "the other id stays");
        s.sds_remove(6, &GridRect { x1: 0, y1: 4, x2: 4, y2: 9 });
        assert_eq!(s.sds.iter().map(Vec::len).sum::<usize>(), 1, "a rect wholly below the grid removes nothing");
    }
}

#[cfg(test)]
mod tests_render_only_shadow_rect {
    use super::*;

    /// A lighting manager that projects every shadow and answers the full-terrain rect of a 256-cell open city: the
    /// rect a tall building near a 128-cell tile's far edge gets from the open city's grid and heights.
    struct OpenCityLighting;
    impl Object for OpenCityLighting {}
    impl av_iface::FakeLightingManagerInterface for OpenCityLighting {
        fn calc_shadow_projection(
            &self,
            _: i32,
            _: &[Vector3],
            _: Option<&[Vector2]>,
            _: &Transform,
            _: &mut Matrix4,
        ) -> bool {
            true
        }
        fn calc_shadow_terrain_rect(&self, _: i32, _: Option<&[Vector3]>, _: &BoundingBox, r: &mut IntRect) -> bool {
            *r = IntRect { left: 120, top: 120, right: 140, bottom: 140 };
            true
        }
        fn get_shadow_direction(&self) -> Vector3 {
            Vector3 { x: 1.0, y: -1.0, z: 1.0 }
        }
    }
    struct Renderer(Rc<dyn LightingManagerInterface>);
    impl Object for Renderer {}
    impl av_iface::FakeRender3DInterface for Renderer {
        fn get_lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
            Some(self.0.clone())
        }
    }
    struct Props;
    impl Object for Props {}
    impl av_iface::FakeRenderPropertiesInterface for Props {
        fn int_value(&self, index: u32) -> i32 {
            match index {
                RP_INT_SHADOWS => 5,
                RP_INT_SHADOW_QUALITY => 2,
                _ => 0,
            }
        }
    }

    /// Behaviour: a render-only manager (a neighbouring city's) takes a shadow's terrain rect from its own terrain,
    /// so it lies inside the tile, and removing the shadow again leaves the tile's grid empty without panicking.
    /// Why: at the high shadow setting the rect came from the open city's lighting grid, which is sized and clipped
    /// to the open city and reads its heights: a 128-cell neighbour next to a 256-cell city got rows past its own
    /// grid, and dropping its occupants panicked in `sds_remove` while the region scene was being built.
    #[test]
    fn render_only_shadow_rect_stays_inside_the_tile() {
        ctx().set_render_properties(Some(Rc::new(Props) as Rc<dyn RenderPropertiesInterface>));
        let rd = Rc::new(Renderer(Rc::new(OpenCityLighting)));
        ctx().set_renderer(Some(rd as Rc<dyn av_iface::Render3DInterface>));
        let m = OverlayManager::new_render_only(128, 128);
        let binding = Some(Rc::new(TextureBindingRef::standalone(vec![9])));
        let verts = [Vector3::default(); 4];
        let uvs = [Vector2 { x: 0.0, y: 0.0 }, Vector2 { x: 1.0, y: 0.0 }, Vector2 { x: 1.0, y: 1.0 }];
        let bbox = BoundingBox {
            min: Vector3 { x: 1960.0, y: 0.0, z: 1960.0 },
            max: Vector3 { x: 2040.0, y: 200.0, z: 2040.0 },
        };
        let id = m.add_shadow_impl(binding, 3, &verts, &uvs, &bbox, &Transform::default());
        ctx().set_renderer(None);
        ctx().set_render_properties(None);
        assert_ne!(id, u32::MAX, "the shadow is added");
        let r = m.st.borrow().overlays.items[id as usize].rect;
        assert!(r.x1 >= 0 && r.y1 >= 0 && r.x2 <= 128 && r.y2 <= 128, "inside the 128-cell tile: {r:?}");
        assert!(r.x1 < r.x2 && r.y1 < r.y2, "and not empty: {r:?}");
        m.remove_overlay(id);
        assert!(m.st.borrow().sds.iter().all(Vec::is_empty), "removed from every bucket");
    }
}

#[cfg(test)]
mod tests_idiomatic_w80 {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    /// Behaviour: the draw-state records of the overlay manager are plain `Send + Sync` data, and a fresh state starts uninitialized. Why: the handle-holding fields (`Rc`) stay on the game thread while the records can move.
    #[test]
    fn plain_records_and_fresh_state() {
        assert_send_sync::<[[u32; 2]; 4]>();
        let s = OverlayState::new();
        assert!(!s.initialized);
        assert!(s.draw_states.is_empty());
    }
}

#[cfg(test)]
mod tests_render_only_redisplay {
    use super::*;

    /// Behaviour: adding, updating and removing a static overlay on a render-only manager never panics. Why: a render-only neighbour tile has no live terrain, so redisplay must be a no-op.
    #[test]
    fn static_overlay_lifecycle_without_terrain() {
        let m = OverlayManager::new_render_only(64, 64);
        let mut s = m.st.borrow_mut();
        assert!(s.render_only && s.terrain.is_none());
        let rect = GridRect { x1: 2, y1: 2, x2: 10, y2: 10 };
        let o = Overlay::default();
        let id = s.overlays.add_slot(&o);
        s.overlays.items[id as usize].rect = rect;
        s.add_overlay(id);
        s.redisplay_static_overlay(id);
        s.update_static_overlay_rect(id, &GridRect { x1: 4, y1: 4, x2: 20, y2: 20 });
        let r = s.overlays.items[id as usize].rect;
        s.sds_remove(id, &r);
        s.redisplay_static_overlay(id);
    }
}

#[cfg(test)]
mod tests_render_only_shadow_settings {
    use super::*;

    /// Render properties answering `shadows` for the shadow mode (12) and `quality` for the shadow quality (4).
    struct Props {
        shadows: i32,
        quality: i32,
    }
    impl Object for Props {}
    impl av_iface::FakeRenderPropertiesInterface for Props {
        fn int_value(&self, index: u32) -> i32 {
            match index {
                RP_INT_SHADOWS => self.shadows,
                RP_INT_SHADOW_QUALITY => self.quality,
                _ => 0,
            }
        }
    }

    /// Behaviour: a render-only overlay manager (a neighbouring city's) takes the game's shadow mode and quality from
    /// the render properties when it is made, and again whenever it rereads them; with no render properties it keeps
    /// the defaults.
    /// Why: it kept the default rough mode, so a neighbour's shadows took the rough pass, which never fades at night,
    /// while the open city's took the fine pass: at night the neighbours' trees cast full blue-violet shadows next to
    /// the open city's faded ones.
    #[test]
    fn render_only_overlays_take_the_game_shadow_settings() {
        let defaults = OverlayManager::new_render_only(64, 64);
        let (mode, quality) = {
            let s = defaults.st.borrow();
            (s.shadow_mode, s.shadow_quality)
        };
        ctx().set_render_properties(Some(
            Rc::new(Props { shadows: 3, quality: 2 }) as Rc<dyn RenderPropertiesInterface>
        ));
        let m = OverlayManager::new_render_only(64, 64);
        assert_eq!((m.st.borrow().shadow_mode, m.st.borrow().shadow_quality), (3, 2), "taken when made");
        ctx().set_render_properties(Some(
            Rc::new(Props { shadows: 4, quality: 1 }) as Rc<dyn RenderPropertiesInterface>
        ));
        m.read_shadow_settings();
        assert_eq!((m.st.borrow().shadow_mode, m.st.borrow().shadow_quality), (4, 1), "taken again on a reread");
        ctx().set_render_properties(None);
        m.read_shadow_settings();
        assert_eq!((m.st.borrow().shadow_mode, m.st.borrow().shadow_quality), (4, 1), "kept with no properties");
        assert_eq!((mode, quality), (2, 0), "the defaults with no render properties");
    }
}

#[cfg(test)]
mod tests_stale_overlay_ids {
    use super::*;

    /// Everything a manager holds for its overlays and decals, printed so that any changed bit shows.
    fn snapshot(m: &OverlayManager) -> String {
        let s = m.st.borrow();
        format!(
            "{:?}|{:?}|{:?}|{}|{}|{}|{}",
            s.overlays.items,
            s.sds,
            s.decals.items.len(),
            s.overlays.free_head,
            s.overlays.aux_head,
            s.decals.free_head,
            s.decals.aux_head
        )
    }

    /// Behaviour: an overlay or decal id this manager never handed out (past the end of its slots) is ignored by every
    /// per-overlay setter, getter and `remove_overlay`: nothing panics and the overlays it did hand out stay exactly
    /// as they were.
    /// Why: an occupant's placeable object keeps the overlay manager it first added an overlay to. When a
    /// neighbouring tile's view was built again with fresh managers, ids from the new manager reached the old one and
    /// indexed past its slots ("the len is 428 but the index is 431"), taking the game down on a zoom, rotation or
    /// night change. A stale id must be a no-op.
    #[test]
    fn out_of_range_ids_are_ignored() {
        let m = OverlayManager::new_render_only(16, 16);
        let rect = GridRect { x1: 1, y1: 1, x2: 4, y2: 4 };
        let binding = Some(Rc::new(TextureBindingRef::standalone(vec![7])));
        let id = m.add_overlay_binding(binding, &rect, &Matrix4 { m: [[0.0; 4]; 4] }, 8);
        assert_eq!(id, 0);
        m.set_overlay_enabled(id, true);
        m.set_overlay_alpha(id, 0.75);
        let before = snapshot(&m);

        for stale in [1, 5, 431, u32::MAX - 1, 0x8000_0000, 0x8000_0000 | 0x01af] {
            m.set_overlay_enabled(stale, false);
            m.set_overlay_alpha(stale, 0.5);
            m.set_overlay_color(stale, &Vector3 { x: 1.0, y: 0.0, z: 0.0 });
            m.set_overlay_draw_mode(stale, OverlayManagerDrawMode(2));
            m.set_overlay_flags(stale, 1);
            m.set_height_map_params(stale, 2.0, 1.0);
            assert!(!m.overlay_is_enabled(stale), "{stale:#x}: a stale id reads as disabled");
            assert_eq!(m.overlay_alpha(stale).to_bits(), 0.0f32.to_bits(), "{stale:#x}: alpha");
            assert_eq!(m.overlay_color(stale), Vector3 { x: 0.0, y: 0.0, z: 0.0 }, "{stale:#x}: colour");
            assert_eq!(m.overlay_draw_mode(stale).0, 0, "{stale:#x}: draw mode");
            assert_eq!(m.overlay_flags(stale), 0, "{stale:#x}: flags");
            m.remove_overlay(stale);
            assert_eq!(snapshot(&m), before, "{stale:#x}: the manager's own overlays are untouched");
        }
        assert!(m.overlay_is_enabled(id), "the handed-out overlay is still enabled");
        assert_eq!(m.overlay_alpha(id).to_bits(), 0.75f32.to_bits(), "and keeps its alpha");
        m.remove_overlay(id);
        assert!(m.st.borrow().sds.iter().all(Vec::is_empty), "the handed-out overlay is still removed");
    }
}
