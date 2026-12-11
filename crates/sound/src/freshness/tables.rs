//! Data tables and float constants of Freshness. The `freshness_tables` test compares them against the shipped Mac build when that build is installed.

/// Starts a cell with probability index p (1..19) when `rand() < alCellProbMultiplier[p] / numCellsInArea`. Index 0 is never read (p == 0 rejects), and 20 is "certain" (also never read). Index 10 is 32767, the `RAND_MAX` of the 15-bit Windows `rand()` the table was tuned for (macOS `rand()` goes up to 2^31 - 2, see mod.rs).
pub const AL_CELL_PROB_MULTIPLIER_ADDR: u64 = 0x1_00a2_27d0;
pub const AL_CELL_PROB_MULTIPLIER: [i32; 21] = [
    0, 600, 1500, 3000, 7500, 12000, 15000, 18000, 21000, 25500, 32767, 36000, 45000, 58000, 67500, 90000, 120000,
    210000, 300000, 40000000, 40000000,
];

/// 13 frequency multipliers, 2^(i/12) for i = 0..12 (one semitone per step), stored as the exact bit patterns of the shipped build.
pub const AF_FREQ_MULT_ADDR: u64 = 0x1_00b0_c120;
pub const AF_FREQ_MULT_BITS: [u64; 13] = [
    0x3ff0000000000000,
    0x3ff0f38f92d97431,
    0x3ff1f59ac3c7d030,
    0x3ff306fe0a31bbfd,
    0x3ff428a2f98d74c6,
    0x3ff55b8108f0ebc3,
    0x3ff6a09e667f3a21,
    0x3ff7f910d768d54a,
    0x3ff965fea53d6aba,
    0x3ffae89f995acc21,
    0x3ffc823e074ec6d1,
    0x3ffe3437e7100c75,
    0x4000000000000000,
];

/// Reads index i of the frequency multiplier table. Indices 0 through 12 are the table itself.
/// Index 13 is the 8 zero bytes that follow it, which read as 0.0. From index 14 on, the read
/// lands in the records that follow the table. Their function-table pointers are dynamic-linker
/// binds that vary with the system library's load address, and their name pointers are fixed
/// addresses. As doubles, all of these are denormals, or 0.0 in the padding.
/// Unlike the original game, this port returns 0.0 for every index >= 13. A denormal factor
/// gives the same truncated results as 0.0 (`freq * tiny` truncates to 0, `freq / tiny`
/// overflows to inf -> `INT_MIN`) except for `0 / tiny`. The shipped scores never get there:
/// their largest |index| is 10.
pub fn freq_mult(i: usize) -> f64 {
    match AF_FREQ_MULT_BITS.get(i) {
        Some(&b) => f64::from_bits(b),
        None => 0.0,
    }
}

/// `cFreshCellPlayer::AutoPan` quadrant tables (__TEXT,__const):
/// `d_100a22770` = {1, -1, 0, 0} becomes the Z (front/back) offset and
/// `d_100a22790` = {0, 0, -1, 1} the X (left/right) offset.
pub const AUTOPAN_Z_TABLE_ADDR: u64 = 0x1_00a2_2770;
pub const AUTOPAN_Z_TABLE: [f64; 4] = [1.0, -1.0, 0.0, 0.0];
pub const AUTOPAN_X_TABLE_ADDR: u64 = 0x1_00a2_2790;
pub const AUTOPAN_X_TABLE: [f64; 4] = [0.0, 0.0, -1.0, 1.0];
/// `AutoPan`: `(pan - 512) * 0.001953125`, a double.
pub const AUTOPAN_PAN_SCALE_ADDR: u64 = 0x1_00a2_26d0;
pub const AUTOPAN_PAN_SCALE: f64 = 0.001953125;
/// `AutoPan`: position = offset * 100.0, a double.
pub const AUTOPAN_DISTANCE_ADDR: u64 = 0x1_00a1_6e30;
pub const AUTOPAN_DISTANCE: f64 = 100.0;
/// `StartCellExternal`: default pitch is 1.0 (float).
pub const EXTERNAL_DEFAULT_PITCH_ADDR: u64 = 0x1_00a1_5090;
pub const EXTERNAL_DEFAULT_PITCH: f32 = 1.0;
/// `StartCellExternal`: volume `(float)vol * 0.0009765625f` (float).
pub const EXTERNAL_VOLUME_SCALE_ADDR: u64 = 0x1_00a1_e864;
pub const EXTERNAL_VOLUME_SCALE: f32 = 0.0009765625;

/// `bOverride1`, `bOverride2` and `lSlamQuadrant` are zero at load, and nothing in the game writes them. They are `AutoPan` debug overrides.
pub const B_OVERRIDE1: bool = false;
pub const B_OVERRIDE2: bool = false;
pub const L_SLAM_QUADRANT: i32 = 0;

pub use framework::x86::cvttsd2si;

/// x86 `negl` + `cmovl` absolute value used throughout the original: the
/// absolute value of `i32::MIN` stays `i32::MIN`.
pub fn abs_i32(v: i32) -> i32 {
    v.wrapping_abs()
}

/// Halves of the `EngineString` vtable pointer at offset 0x10. The executable is loaded at a fixed address, so this is the value the game sees. `ParseScore` builds its "NONE" string over the stack slots of the exclusion-cell `%d,%d` targets, so a later failed `%d,%d` leaves these values (see score.rs).
pub const STRING_VTABLE_LO: i32 = 0x00a6_7890;
pub const STRING_VTABLE_HI: i32 = 0x0000_0001;
