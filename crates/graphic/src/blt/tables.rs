//! The lookup tables used by the alpha blitter, and `init_alpha_system`, which fills them once per process.
//! They are stored as five adjacent arrays in one static block. The blit loops index them with pixel bits that are not masked (bit 15 of a 555 pixel, mask bytes above 31, a constant alpha of 1.0 …), so a lookup can land in the table that follows. The block keeps that layout, and every lookup goes through [`AlphaTables::byte`]:
//! | offset | table |
//! |---|---|
//! | 0x00000 | `u8  blendTable5Bit[32][32][32]` |
//! | 0x08000 | `u16 defaultShadowTable[65536]` |
//! | 0x28000 | `u16 defaultBrightTable[65536]` |
//! | 0x48000 | `u8  shadeTable5Bit[32][32]` |
//! | 0x48400 | `u8  shadeAlphaModificationTable[32][32]` |
//! # Past the last table
//! Lookups past offset 0x48800 read 0 here. In the game's memory, other globals follow there, zero at process start and set as the game brings its subsystems up. Pixels and mask bytes alone reach them in two lookups of the shades:
//! * shadeAlphaModificationTable[mask][alpha] in the stretched shade blit with additional alpha, with a mask byte of 32 or more, offsets 0x48800..=0x4a3ff. The level read there is then used as the shade level of the pixel;
//! * the 555 red lookup of the shades, `shadeTable5Bit + level + ((pixel >> 5) & 0x7e0)`, when `32 * (pixel >> 10) + level` reaches 0x800: a level (mask byte) of 32 or more with bits 15..10 of the pixel all set, or a higher level with fewer of them (level 255 from `pixel >> 10` = 57 on), offsets 0x48800..=0x488df.
//!   What lies there, by offset, is other game state: 0x48800 a terrain-scrubber init flag; 0x48801..0x48809 preference-window display and init flags; 0x4880c and 0x48810 minimum music and sound volumes; 0x48818 the cheat-code history; 0x48830 a regional-city init flag; 0x48838..0x48848 graphics-factory and resource-manager pointers; 0x48850 audio zoom distances; 0x48868 the Lua extension table; 0x48880..0x488c0 audio ambience statics; 0x488c8 the large slab allocator (the end of the red lookup's reach). The mask lookup goes on through the small slab allocator and its lock (0x48910, 0x48960), the general STL allocator (0x48970), lot-configuration editor statics (0x48998), school and health group vectors (0x48a18..0x48af0), disaster statics (0x48b08..0x48c08), `DirectSound` buffers (0x48c10..0x49520), the aircraft and watercraft managers, legacy control, the effects' random generators, HTML document statics (0x495c8..0x496f8), the DX7 driver and desired video mode (0x497a0..0x497b0), OpenGL flags (0x497e0..0x49822), name lookup (0x49830..0x49898) and the first 0xb50 bytes of the square-root table (0x498b0).
//!   The blends reach past the block too, and much further, only with arguments outside what the game passes: a constant color with bits set above the pixel (`AlphaBltConstSource`, and `AlphaFill` and `DrawLineAntialiased` on 16-bit buffers: the 555 red index is `(color >> 10) << 10`, the 565 one `(color >> 11) << 10`, so from color 0x48000 (555) or 0x90800 (565) on, depending on the pixel and the level), or a constant alpha far outside 0..=1 (`AlphaBltConstAlpha` and `AlphaFill`, level `alpha * 32` truncated to 32 bits). Past the block, such lookups read whatever memory lies there, up to 4 GiB beyond the tables; here that reads 0 as well.
//! # One set per process
//! The state is process-wide: `init_alpha_system` acts on its first call only, and every thread's blits read the tables it filled. There are only three ways to fill them (555, 565, or the blend tables alone), so each is built once and kept for the life of the process; [`init_alpha_system`] publishes the one the first call asks for, and the blits read it through a plain `&'static` reference, without a lock.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::color_type::BufferColorType;
use framework::cast::*;

/// Offset of blendTable5Bit: `[src][dst][alpha]`, each 0..=31,
/// `(src * alpha + dst * (32 - alpha)) / 32`.
pub const BLEND_5BIT: usize = 0x0;
/// Offset of defaultShadowTable: a 16-bit pixel → the same pixel at half
/// intensity (`ShadowBlitConstAlpha`).
pub const DEFAULT_SHADOW: usize = 0x8000;
/// Offset of defaultBrightTable: a 16-bit pixel → the same pixel at double
/// intensity, saturated (`BrightBlitConstAlpha`).
pub const DEFAULT_BRIGHT: usize = 0x28000;
/// Offset of shadeTable5Bit: `[channel][shade]`, a 5-bit channel scaled by
/// one of 32 shade levels (15 = unchanged).
pub const SHADE_5BIT: usize = 0x48000;
/// Offset of shadeAlphaModificationTable: `[shade][alpha]`, the shade
/// level pulled towards 15 (no change) by an extra alpha.
pub const SHADE_ALPHA_MOD: usize = 0x48400;
/// Size of the block (end of shadeAlphaModificationTable).
pub const TABLES_SIZE: usize = 0x48800;

/// The 32 shade factors of shadeTable5Bit, stored as f32 bit patterns in the table that `init_alpha_system` multiplies by: 0.25, 0.282, 0.313, … 1.0 (levels 15 and 16), … 3.33, 3.67, 4.0.
const SHADE_FACTORS: [u32; 32] = [
    0x3e800000, 0x3e90624e, 0x3ea04189, 0x3eb020c5, 0x3ec00000, 0x3ecfdf3b, 0x3ee04189, 0x3ef020c5, 0x3f000000,
    0x3f1020c5, 0x3f200000, 0x3f3020c5, 0x3f400000, 0x3f600000, 0x3f700000, 0x3f800000, 0x3f800000, 0x3f900000,
    0x3fa00000, 0x3fb00000, 0x3fc00000, 0x3fd00000, 0x3fe00000, 0x3fef5c29, 0x40000000, 0x40100000, 0x40200000,
    0x40300000, 0x40400000, 0x40551eb8, 0x406ae148, 0x40800000,
];

/// The alpha surfaces hold 32 levels.
pub const fn get_alpha_level_count() -> u32 {
    32
}

/// The table block (see the module docs for its layout).
pub struct AlphaTables {
    mem: Box<[u8]>,
}

impl Default for AlphaTables {
    fn default() -> Self {
        Self::new()
    }
}

impl AlphaTables {
    /// All zero, as __common is before `InitAlphaSystem` runs.
    pub fn new() -> Self {
        Self { mem: vec![0u8; TABLES_SIZE].into_boxed_slice() }
    }

    /// The byte at `index` from the start of blendTable5Bit; 0 past the
    /// last table (see the module docs for what the original reads there).
    #[inline]
    pub fn byte(&self, index: u64) -> u8 {
        if index < TABLES_SIZE as u64 { self.mem[index.wrap::<usize>()] } else { 0 }
    }

    /// The little-endian u16 at byte offset `index`.
    #[inline]
    pub fn word(&self, index: u64) -> u16 {
        u16::from(self.byte(index)) | u16::from(self.byte(index.wrapping_add(1))) << 8
    }

    /// The whole block.
    pub fn bytes(&self) -> &[u8] {
        &self.mem
    }

    fn put_word(&mut self, index: usize, v: u16) {
        self.mem[index..index + 2].copy_from_slice(&v.to_le_bytes());
    }

    /// The body of `InitAlphaSystem` after its once-only check.
    fn fill(&mut self, color_type: u32) -> bool {
        // shadeAlphaModificationTable[s][a] = s' where the shade level s is
        // moved from 15 towards s by a/31: a * (s - 15) / 31 + 15 (C
        // division, truncating); anything with bits 5..7 set becomes 31.
        for s in 0..32i32 {
            for a in 0..32i32 {
                let v = (a * (s - 15)) / 31 + 15;
                self.mem[SHADE_ALPHA_MOD + (s * 32 + a).wrap::<usize>()] =
                    if v & 0xe0 != 0 { 31 } else { v.trunc::<u8>() };
            }
        }
        // blendTable5Bit[a][b][alpha] = ((a - b) * alpha + 32 * b) >> 5,
        // capped at 31 (the cap never triggers for alpha <= 31).
        for a in 0..32i32 {
            for b in 0..32i32 {
                for al in 0..32i32 {
                    let v = (((a - b) * al + b * 32).cast_unsigned() >> 5).min(31);
                    self.mem[BLEND_5BIT + (a * 1024 + b * 32 + al).wrap::<usize>()] = v as u8;
                }
            }
        }
        match color_type {
            // RGB555, ARGB1555 and (with the same 555 arithmetic) ARGB4444.
            // Only the first 32768 entries are written; pixels with bit 15
            // set shade to 0.
            4 | 6 | 7 => {
                for i in 0..32768u32 {
                    let shadow = (i >> 1) & 0xbdef;
                    let r = ((i >> 9) & 0x3e).min(31);
                    let g = ((i >> 4) & 0x3e).min(31);
                    let b = ((i << 1) & 0x3e).min(31);
                    self.put_word(DEFAULT_SHADOW + 2 * i as usize, shadow as u16);
                    self.put_word(DEFAULT_BRIGHT + 2 * i as usize, (r << 10 | g << 5 | b).trunc::<u16>());
                }
            }
            5 => {
                for i in 0..65536u32 {
                    let shadow = (i >> 1) & 0x7bef;
                    let r = ((i >> 10) & 0x3e).min(31);
                    let g = ((i >> 4) & 0x7e).min(63);
                    let b = ((i << 1) & 0x3e).min(31);
                    self.put_word(DEFAULT_SHADOW + 2 * i as usize, shadow as u16);
                    self.put_word(DEFAULT_BRIGHT + 2 * i as usize, (r << 11 | g << 5 | b).trunc::<u16>());
                }
            }
            _ => return false,
        }
        // shadeTable5Bit[c][s] = min(trunc(float(c) * factor[s]) & 0xff, 31),
        // single precision like the original's mulps / cvttps2dq.
        for c in 0..32usize {
            for (s, bits) in SHADE_FACTORS.iter().enumerate() {
                let v = ((c.to_f32_lossy() * f32::from_bits(*bits)).trunc_sat::<i32>()).cast_unsigned() & 0xff;
                self.mem[SHADE_5BIT + c * 32 + s] = v.min(31) as u8;
            }
        }
        true
    }
}

/// The ways `InitAlphaSystem` can fill the tables, as indices into [`FILLED`].
const FILL_555: usize = 0;
const FILL_565: usize = 1;
const FILL_BLEND_ONLY: usize = 2;

/// The all-zero block the blits read before `InitAlphaSystem` runs (the
/// original's __common).
static ZERO: OnceLock<AlphaTables> = OnceLock::new();

/// The three filled sets, each built the first time it is asked for.
static FILLED: [OnceLock<AlphaTables>; 3] = [const { OnceLock::new() }; 3];

/// The set the blits read: 0 for [`ZERO`], else 1 + an index into
/// [`FILLED`]. Only stored once that set is built.
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Guards the one-time initialisation flag. It is held while a call fills and publishes the tables, so a concurrent call waits for them instead of finding the flag set and the tables empty.
static INITIALIZED: Mutex<bool> = Mutex::new(false);

fn initialized() -> std::sync::MutexGuard<'static, bool> {
    INITIALIZED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// InitAlphaSystem(BufferColorType const&). The first call in the
/// process marks the system initialized and fills the tables for
/// `color_type`: the shade and bright tables only exist for the 16-bit
/// types 4..=7, and for any other type it returns false (with the blend
/// tables filled and the rest left zero). Every later call, from any
/// thread, returns true without looking at its argument.
pub fn init_alpha_system(color_type: &BufferColorType) -> bool {
    let mut done = initialized();
    if *done {
        return true;
    }
    *done = true;
    let set = match color_type.color_type {
        4 | 6 | 7 => FILL_555,
        5 => FILL_565,
        _ => FILL_BLEND_ONLY,
    };
    FILLED[set].get_or_init(|| {
        let mut t = AlphaTables::new();
        t.fill(color_type.color_type);
        t
    });
    CURRENT.store(set.trunc::<u8>() + 1, Ordering::Release);
    set != FILL_BLEND_ONLY
}

/// Whether `InitAlphaSystem` has run in this process.
pub fn is_alpha_system_initialized() -> bool {
    *initialized()
}

/// Puts the alpha system back in its process-start state (not initialized,
/// the blits reading zero tables). The game never does this; tests use it
/// to start a case from a known state. The state is the whole process's:
/// tests that call this must not run while other tests blit (the test
/// files that do take a lock around them).
pub fn reset_alpha_system() {
    let mut done = initialized();
    *done = false;
    CURRENT.store(0, Ordering::Release);
}

/// The tables the blits read now: the set the first `InitAlphaSystem`
/// filled, or all zeros before it ran.
pub fn tables() -> &'static AlphaTables {
    match CURRENT.load(Ordering::Acquire) {
        0 => ZERO.get_or_init(AlphaTables::new),
        n => FILLED[n as usize - 1].get().unwrap_or_else(|| ZERO.get_or_init(AlphaTables::new)),
    }
}

/// Runs `f` with [`tables`]. The blits call it once per call and look up
/// every pixel through the reference.
pub fn with_tables<R>(f: impl FnOnce(&AlphaTables) -> R) -> R {
    f(tables())
}

#[cfg(test)]
mod tests;
