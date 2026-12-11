//! The float functions of the `x86_64` macOS math library that the game calls: `sinf`, `cosf`, `sincosf`, `tanf`, `asinf`, `acosf`, `atanf`, `atan2f`, `expf`, `exp2f`, `logf`, `log10f`, `powf`, and the double-precision `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `exp`, `log`, `log10`, `pow`, `fmod`.
//! These are emulated because the arm64 libm this build links is correctly rounded (or rounds differently), while the `x86_64` one is not. Using `f32::sin` and friends would be one ulp off on some inputs, and the game's float state would drift.
//! Each function performs the same IEEE double or float operations in the same order, with no fused multiply-add, so the bits match. NaN signs and payloads follow SSE rules: the default NaN is negative, 0xffc00000.
//! Checked against the native `x86_64` library under emulation: sample inputs are compared bit for bit, and each unary function was checked against all 2^32 inputs.

use crate::x86::cvttsd2si as cvttsd2si32;

/// `cvtsd2si` with a 64-bit destination (MXCSR round to nearest even).
fn cvtsd2si64(d: f64) -> i64 {
    let r = d.round_ties_even();
    if r.is_nan() || r >= 9.223_372_036_854_776e18 || r < -9.223_372_036_854_776e18 {
        i64::MIN
    } else {
        r.trunc_sat::<i64>()
    }
}

/// `cvtsd2ss`: round to nearest; a NaN keeps its sign and top payload bits, quieted.
fn sd2ss(d: f64) -> f32 {
    if d.is_nan() {
        let b = d.to_bits();
        return f32::from_bits(
            ((b >> 32) as u32 & 0x8000_0000) | 0x7fc0_0000 | ((b >> 29).trunc::<u32>() & 0x003f_ffff),
        );
    }
    d.to_f32_lossy()
}

/// `cvtss2sd`: exact; a NaN keeps its sign and payload, quieted.
fn ss2sd(x: f32) -> f64 {
    if x.is_nan() {
        let b = u64::from(x.to_bits());
        return f64::from_bits(((b & 0x8000_0000) << 32) | 0x7ff8_0000_0000_0000 | ((b & 0x003f_ffff) << 29));
    }
    f64::from(x)
}

/// `subss %xmm0, %xmm0` (x - x), how the x86 code turns inf and NaN into its result: a NaN
/// comes back quieted, an infinity gives the default NaN 0xffc00000.
// The subtraction of a value from itself is the point of this helper.
#[allow(clippy::eq_op)]
fn self_sub(x: f32) -> f32 {
    if x.is_nan() {
        f32::from_bits(x.to_bits() | 0x0040_0000)
    } else if x.is_infinite() {
        f32::from_bits(0xffc0_0000)
    } else {
        x - x
    }
}

const fn d(b: u64) -> f64 {
    f64::from_bits(b)
}

const TWO_OVER_PI: f64 = d(0x3fe4_5f30_6dc9_c883);
/// {hi, lo} of 2/pi for `|x| > 8`, indexed by `(bits(|x|) - 0x41000000) >> 24`;
/// `hi` keeps only the bits that matter modulo 4 at that exponent.
const TRIG_RED: [[u64; 2]; 63] = [
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 0
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 1
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 2
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 3
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 4
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 5
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 6
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 7
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 8
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 9
    [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b], // 10
    [0xbfd7_419f_2400_0000, 0xbdfb_1bbe_ad60_3d8b], // 11
    [0xbfbd_067c_9200_0000, 0x3dd3_9105_4a7f_09d6], // 12
    [0x3f87_cc1b_7200_0000, 0x3dac_882a_53f8_4eb0], // 13
    [0xbf70_67c9_1b00_0000, 0xbd7b_bead_603d_8a83], // 14
    [0xbf19_f246_c700_0000, 0x3d10_54a7_f09d_5f48], // 15
    [0xbf19_f246_c700_0000, 0x3d10_54a7_f09d_5f48], // 16
    [0xbf19_f246_c700_0000, 0x3d10_54a7_f09d_5f48], // 17
    [0x3ef8_36e4_e400_0000, 0x3d10_54a7_f09d_5f48], // 18
    [0xbedf_246c_6f00_0000, 0x3cb5_29fc_2757_d1f5], // 19
    [0x3e8b_7272_2100_0000, 0xbca5_ac07_b150_5c16], // 20
    [0x3e8b_7272_2100_0000, 0xbca5_ac07_b150_5c16], // 21
    [0xbe62_3637_7d00_0000, 0xbc86_b01e_c541_7056], // 22
    [0x3e5b_9391_0500_0000, 0x3c72_9fc2_757d_1f53], // 23
    [0xbe31_b1bb_eb00_0000, 0x3c44_fe13_abe8_fa9a], // 24
    [0xbdfb_1bbe_ad00_0000, 0xbc18_0f62_a0b8_2b2d], // 25
    [0xbdfb_1bbe_ad00_0000, 0xbc18_0f62_a0b8_2b2d], // 26
    [0x3dd3_9105_4a00_0000, 0x3bff_c275_7d1f_534e], // 27
    [0x3dac_882a_5400_0000, 0xbb8e_c541_7056_5912], // 28
    [0xbd7b_bead_6000_0000, 0xbb8e_c541_7056_5912], // 29
    [0xbd7b_bead_6000_0000, 0xbb8e_c541_7056_5912], // 30
    [0x3d51_054a_7f00_0000, 0x3b43_abe8_fa9a_6ee0], // 31
    [0x3d10_54a7_f100_0000, 0xbb38_a82e_0acb_223f], // 32
    [0x3d10_54a7_f100_0000, 0xbb38_a82e_0acb_223f], // 33
    [0x3cb5_29fc_2700_0000, 0x3ad5_f47d_4d37_7037], // 34
    [0x3cb5_29fc_2700_0000, 0x3ad5_f47d_4d37_7037], // 35
    [0x3cb5_29fc_2700_0000, 0x3ad5_f47d_4d37_7037], // 36
    [0x3c94_a7f0_9d00_0000, 0x3ab7_d1f5_34dd_c0db], // 37
    [0x3c72_9fc2_7500_0000, 0x3a9f_47d4_d377_036e], // 38
    [0x3c44_fe13_ac00_0000, 0xba47_0565_911f_924f], // 39
    [0xbc36_03d8_a800_0000, 0xba47_0565_911f_924f], // 40
    [0xbc18_0f62_a100_0000, 0x3a31_f534_ddc0_db63], // 41
    [0x3bff_c275_7d00_0000, 0x39ff_534d_dc0d_b629], // 42
    [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 43
    [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 44
    [0xbb8e_c541_7000_0000, 0xb9a5_9644_7e49_3ad5], // 45
    [0x3b43_abe8_fb00_0000, 0xb969_6447_e493_ad4d], // 46
    [0x3b43_abe8_fb00_0000, 0xb969_6447_e493_ad4d], // 47
    [0xbb38_a82e_0b00_0000, 0x394a_6ee0_6db1_4acd], // 48
    [0x3b1d_5f47_d500_0000, 0xb926_447e_493a_d4ce], // 49
    [0xbae5_05c1_5900_0000, 0xb909_11f9_24eb_5336], // 50
    [0x3ad5_f47d_4d00_0000, 0x38eb_b81b_6c52_b328], // 51
    [0x3ab7_d1f5_3500_0000, 0xb8c1_1f92_4eb5_3362], // 52
    [0x3a9f_47d4_d300_0000, 0x38bd_c0db_6295_993c], // 53
    [0xba47_0565_9100_0000, 0xb84f_924e_b533_61de], // 54
    [0xba47_0565_9100_0000, 0xb84f_924e_b533_61de], // 55
    [0x3a31_f534_de00_0000, 0xb84f_924e_b533_61de], // 56
    [0x39ff_534d_dc00_0000, 0x37eb_6c52_b327_8872], // 57
    [0x39ff_534d_dc00_0000, 0x37eb_6c52_b327_8872], // 58
    [0xb9a5_9644_7e00_0000, 0xb7c2_4eb5_3361_de38], // 59
    [0xb9a5_9644_7e00_0000, 0xb7c2_4eb5_3361_de38], // 60
    [0x3994_d377_0300_0000, 0x37bb_6295_993c_4390], // 61
    [0x3973_4ddc_0e00_0000, 0xb792_75a9_9b0e_f1bf], // 62
];
/// The five pairs {sin lane, cos lane} of the polynomial.
const TRIG_POLY: [[u64; 2]; 5] = [
    [0xc02c_3d3e_e4f8_713f, 0xc020_bc03_9654_0c13],
    [0xc02e_f09a_b49e_3a5b, 0xc02d_6f5a_de6c_8c37],
    [0x3f24_bc89_9499_342c, 0x3f4d_9c36_4e97_21d5],
    [0x4044_4921_a30f_0d80, 0x401d_7821_2789_bc11],
    [0x406e_9726_4e36_bd93, 0x4062_c6b9_c7f8_8fa0],
];

enum Trig {
    /// Both lanes of the polynomial (before the quadrant swap) and the quadrant.
    Poly(f32, f32, i32),
    /// `|x| < 2^-126` (zero or subnormal): the input double minus one ulp unless it is zero.
    Tiny(u64),
    /// inf or NaN.
    Special,
}

/// The shared body of the sine, cosine and combined sine-cosine functions.
fn trig(x: f32) -> Trig {
    let e = (x.to_bits() & 0x7fff_ffff).wrapping_sub(0x0080_0000);
    let xd = f64::from(x);
    let (r, k);
    if e <= 0x4080_0000 {
        // |x| in [2^-126, 8]
        let t = xd * TWO_OVER_PI;
        let kd = t.round_ties_even();
        r = t - kd;
        k = cvttsd2si32(kd);
    } else if (e.cast_signed()) < 0 {
        return Trig::Tiny(u64::from(e != 0xff80_0000));
    } else {
        let e = e - 0x4080_0000;
        if e >= 0x3e80_0000 {
            return Trig::Special;
        }
        let [hi, lo] = TRIG_RED[(e >> 24) as usize];
        let t = d(hi) * xd;
        let kd = t.round_ties_even();
        r = xd * d(lo) + (t - kd);
        k = cvttsd2si32(kd);
    }
    let r2 = r * r;
    let p = |lane: usize, c: f64| {
        let a = (d(TRIG_POLY[0][lane]) + r2) * r2 + d(TRIG_POLY[3][lane]);
        let b = (d(TRIG_POLY[1][lane]) + r2) * r2 + d(TRIG_POLY[4][lane]);
        (b * (a * c)).to_f32_lossy()
    };
    Trig::Poly(p(0, d(TRIG_POLY[2][0]) * r), p(1, d(TRIG_POLY[2][1])), k)
}

fn quadrant_sign(v: f32, k: i32) -> f32 {
    f32::from_bits(v.to_bits() ^ ((k.cast_unsigned()) << 30 & 0x8000_0000))
}

pub fn sinf(x: f32) -> f32 {
    match trig(x) {
        Trig::Poly(s, c, k) => quadrant_sign(if k & 1 != 0 { c } else { s }, k),
        Trig::Tiny(one) => sd2ss(d(f64::from(x).to_bits().wrapping_sub(one))),
        Trig::Special => self_sub(x),
    }
}

/// `cosf` (`_cosf`): the quadrant plus one.
pub fn cosf(x: f32) -> f32 {
    match trig(x) {
        Trig::Poly(s, c, k) => {
            let k = k.wrapping_add(1);
            quadrant_sign(if k & 1 != 0 { c } else { s }, k)
        }
        Trig::Tiny(one) => sd2ss(d(1f64.to_bits() - one)),
        Trig::Special => self_sub(x),
    }
}

/// Returns `(sin, cos)`. For an odd quadrant the two lanes are swapped and the new cos is negated.
pub fn sincosf(x: f32) -> (f32, f32) {
    match trig(x) {
        Trig::Poly(s, c, k) => {
            let (s, c) = if k & 1 != 0 { (c, -s) } else { (s, c) };
            (quadrant_sign(s, k), quadrant_sign(c, k))
        }
        Trig::Tiny(one) => (sd2ss(d(f64::from(x).to_bits().wrapping_sub(one))), sd2ss(d(1f64.to_bits() - one))),
        Trig::Special => (self_sub(x), self_sub(x)),
    }
}

/// Entries 0..75 (all equal).
const TANF_LOW: [u64; 2] = [0x3fe4_5f30_6e00_0000, 0xbdfb_1bbe_ad60_3d8b];
/// Entries 76..127.
const TANF_HIGH: [[u64; 2]; 52] = [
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

/// Computed in double precision. The index is float bits 24..30, used to select a {2/pi hi, lo} pair from a table (entries 0..75 are equal, 76..127 are below that).
/// Index 0 (|x| < 2^-125, zero, subnormals) returns `x * 1.0000000099999999`. NaN returns itself, quieted.
/// The quadrant n is the nearest integer to x times 2/pi, via `cvtsd2si`, which gives 0x8000000000000000 when out of range. The reduced argument is r = (x*hi - n) + x*lo.
/// With r2 = r*r, tan = r * ((r2 + c50)*r2 + c60) * ((r2 + c70)*r2 + c80) * ((r2 + c58)*r2 + c68) * (c78*r2 + c88), and the result is -1/tan when n is odd. ±inf gives the default NaN 0xffc00000.
pub fn tanf(x: f32) -> f32 {
    const C40: f64 = d(0xbff0_0000_0000_0000); // -1.0 (numerator of the odd quadrant)
    const C48: f64 = d(0x3ff0_0000_02af_31dc); // tiny inputs: x * 1.00000001
    const C50: f64 = d(0xbfd6_0939_4a49_adf1);
    const C58: f64 = d(0xbff8_8f85_6cde_0b64);
    const C60: f64 = d(0x3fe8_1ba4_203c_502d);
    const C68: f64 = d(0x3fed_b0d5_be6b_368b);
    const C70: f64 = d(0x3fed_3764_8114_81d2);
    const C78: f64 = d(0x4015_1d4a_0140_05d8);
    const C80: f64 = d(0x3fe2_d17a_5cc6_b70b);
    const C88: f64 = d(0x400e_91f7_4c2e_eaab);
    let xd = f64::from(x);
    let idx = ((x.to_bits() >> 20) & 0x7f0) as usize / 16;
    if idx == 0 {
        return (xd * C48).to_f32_lossy();
    }
    if x.is_nan() {
        return f32::from_bits(x.to_bits() | 0x0040_0000);
    }
    if xd.is_infinite() {
        // inf * hi - indefinite + inf * lo is inf - inf: the x86 default NaN.
        return f32::from_bits(0xffc0_0000);
    }
    let pair = if idx < 76 { TANF_LOW } else { TANF_HIGH[idx - 76] };
    let a = xd * d(pair[0]);
    let b = xd * d(pair[1]);
    let n = cvtsd2si64(a);
    let r = (a - n.to_f64_lossy()) + b;
    let r2 = r * r;
    let p0 = ((r2 + C50) * r2 + C60) * ((C70 + r2) * r2 + C80);
    let p1 = ((r2 + C58) * r2 + C68) * (C78 * r2 + C88);
    let t = (p0 * r) * p1;
    if n & 1 != 0 { (C40 / t).to_f32_lossy() } else { t.to_f32_lossy() }
}

/// Models the x86 `rsqrtss` as the x86 emulation runs it. The result depends only on the exponent's parity and the top 12 mantissa bits. It is 1/sqrt of the middle of that 12-bit interval, computed in double and rounded (half up) to 12 mantissa bits.
/// Checked against all 2^24 inputs in [1, 4). It is not the arm64 `frsqrte`, not the exact value, and not Intel's table.
/// Zero and subnormals give ±inf, a negative NaN, +inf zero.
fn rsqrtss(v: f32) -> f32 {
    let b = v.to_bits();
    if v.is_nan() {
        return f32::from_bits(b | 0x0040_0000);
    }
    if b & 0x7f80_0000 == 0 {
        return f32::from_bits((b & 0x8000_0000) | 0x7f80_0000);
    }
    if b & 0x8000_0000 != 0 {
        return f32::from_bits(0xffc0_0000);
    }
    if v.is_infinite() {
        return 0.0;
    }
    let e = (b >> 23).cast_signed() - 127;
    let k = f64::from((b >> 11) & 0xfff);
    let mid = (1.0 + (k + 0.5) / 4096.0) * if e & 1 != 0 { 2.0 } else { 1.0 };
    let r = (1.0 / mid.sqrt()).to_bits();
    let r = f64::from_bits((r + (1 << 39)) & !((1u64 << 40) - 1));
    (r * f64::from_bits(((1023 - e.div_euclid(2)).wrap::<u64>()) << 52)).to_f32_lossy()
}

/// Not correctly rounded: asinf(1) = 0x3FC90FDA.
/// For |x| <= 0.57 an odd polynomial is evaluated in double. For 0.57 < |x| < 1 the result is computed from 1 - |x| with its rsqrt refined. |x| = 1 gives ±1.5707962f, and |x| > 1 gives the default NaN 0xffc00000. A NaN is returned as it came in.
pub fn asinf(v: f32) -> f32 {
    let (pi2, c548, c550, c560, c568) = (
        d(0x3FF9_21FB_5444_2D18),
        d(0x3FAA_7F28_19B2_8221),
        d(0xBF5B_0F1B_6148_BC69),
        d(0x4013_FFFF_ED40_0007),
        d(0xC00A_AAAA_BC2A_AAAF),
    );
    let (c580, c588, c590, c598) =
        (d(0x3FFD_56F2_A71A_09C0), d(0xBFF7_B912_FDCD_7ADB), d(0x3FF9_1189_44A1_A3B1), d(0x4000_71C2_DE97_B47E));
    let (c5a0, c5a8, c5b0, c5b8) =
        (d(0x402C_1337_9E04_F3DD), d(0x4039_65DC_0FC9_2BE7), d(0x4005_BD56_966F_3453), d(0xC020_9FDD_79B2_743A));
    let half_pi_f = d(0x3FF9_21FB_323A_E5AF);
    let x = ss2sd(v);
    // the tail shared by both sides: (lo * d*r) * (hi * c) * ((c568 + r*d*r) * r*d*r + c560)
    let tail = |dd: f64, lo: f64, hi: f64, c: f64| {
        let r = f64::from(rsqrtss(dd.to_f32_lossy()));
        let d2 = dd * r;
        let r2 = r * d2;
        (lo * d2) * (hi * c) * ((c568 + r2) * r2 + c560)
    };
    if x > 0.57 {
        if x >= 1.0 {
            return if x == 1.0 { half_pi_f.to_f32_lossy() } else { self_sub(f32::INFINITY) };
        }
        return (tail(1.0 - x, (c5b0 + x) * x + c5a0, (c5b8 + x) * x + c5a8, c550) + pi2).to_f32_lossy();
    }
    if !(x >= -0.57) {
        if x > -1.0 {
            return (tail(1.0 + x, (c5b0 - x) * x - c5a0, (c5b8 - x) * x - c5a8, -c550) - pi2).to_f32_lossy();
        }
        if x.is_nan() {
            return sd2ss(x);
        }
        return if x == -1.0 { (-half_pi_f).to_f32_lossy() } else { self_sub(f32::INFINITY) };
    }
    let x2 = x * x;
    ((((c580 + x2) * x2 + c590) * (c548 * x)) * (((c588 + x2) * x2 + c598) * x2) + x).to_f32_lossy()
}

/// `acosf` (stub in the original's import table): `|x| <= 0.62` a polynomial in double;
/// `0.62 < |x| < 1` from `1 ∓ x` and its `rsqrtss`; `acosf(1) = +0`, `acosf(-1) = pi` (the
/// double 0x400921fb3fa6defc rounded); `|x| > 1` the default NaN (`inf - inf`), a NaN comes
/// back quieted.
pub fn acosf(v: f32) -> f32 {
    const P780: [f64; 2] = [d(0x3ff9_249f_14b9_7277), d(0xbff8_99ed_2105_5cd3)];
    const P790: [f64; 2] = [d(0x3ff4_08a2_1c01_fb5a), d(0x3ffe_6388_36e9_888e)];
    const P7A0: [f64; 2] = [d(0x402d_75f3_135b_1d17), d(0x403b_17be_5d0d_ecd9)];
    const P7B0: [f64; 2] = [d(0x4005_bf7e_f31d_03e9), d(0xc021_36f5_a328_afc8)];
    let (c720, c728, c730, c738) = (d(0xbfe3_d70a_4000_0000), d(0x3fe3_d70a_4000_0000), -1.0, 1.0);
    let (c740, c748, c750, c758, c760) = (
        d(0x3ff9_21fb_5444_2d18),
        d(0x4009_21fb_5444_2d18),
        d(0xbfb1_f1b8_1164_c324),
        d(0x3f58_2baa_bf9a_ac5e),
        d(0xbf58_2baa_bf9a_ac5e),
    );
    let (c768, c770, c778) = (d(0x4013_ffff_ed40_0007), d(0xc00a_aaaa_bc2a_aaaf), d(0x4009_21fb_3fa6_defc));
    let x = ss2sd(v);
    // the tail of both sides: (A.lo * d*r) * (A.hi * c) * ((c770 + r*d*r) * r*d*r + c768)
    let tail = |dd: f64, a: [f64; 2], c: f64| {
        let r = f64::from(rsqrtss(sd2ss(dd)));
        let d2 = dd * r;
        let r2 = r * d2;
        ((a[0] * d2) * (a[1] * c)) * ((c770 + r2) * r2 + c768)
    };
    if x > c728 {
        if x >= c738 {
            return if x == c738 { 0.0 } else { self_sub(f32::INFINITY) };
        }
        let a = [(P7B0[0] + x) * x + P7A0[0], (P7B0[1] + x) * x + P7A0[1]];
        return sd2ss(tail(c738 - x, a, c758));
    }
    if !(x >= c720) {
        if x > c730 {
            let a = [(P7B0[0] - x) * x - P7A0[0], (P7B0[1] - x) * x - P7A0[1]];
            return sd2ss(tail(c738 + x, a, c760) + c748);
        }
        if x.is_nan() {
            return sd2ss(x);
        }
        return if x == c730 { sd2ss(c778) } else { self_sub(f32::INFINITY) };
    }
    let x2 = x * x;
    let a = [(P780[0] + x2) * x2 + P790[0], (P780[1] + x2) * x2 + P790[1]];
    sd2ss((a[0] * (c750 * x)) * (a[1] * x2) - (x - c740))
}

/// The atan polynomial pairs shared by `atanf` and the original's single-precision atan2.
const ATAN_A: [[f64; 2]; 2] =
    [[d(0x4002_6093_7207_6e2c), d(0x3f95_3db4_9b9f_cf6b)], [d(0x4003_8f4c_070b_63c1), d(0x400e_4fa4_7972_9042)]];
const ATAN_B: [[f64; 2]; 2] =
    [[d(0xc007_92d5_bf17_c0bc), d(0xc013_e370_1467_26b3)], [d(0x4015_e431_68d7_c2b6), d(0x401a_e0fb_08f2_dc00)]];
const ATAN_C: f64 = d(0x3f68_0bc0_fe23_203d);

/// `lo * hi` with `lo = (A.lo * B.lo) * t`, `hi = (A.hi * B.hi) * ATAN_C` over `t2`.
fn atan_poly(t: f64) -> f64 {
    let t2 = t * t;
    let lane = |i: usize| ((ATAN_A[0][i] + t2) * t2 + ATAN_A[1][i]) * ((ATAN_B[0][i] + t2) * t2 + ATAN_B[1][i]);
    (lane(0) * t) * (lane(1) * ATAN_C)
}

/// `atanf`: `|x| <= 1` the polynomial; `1 < |x| < 2^24` `±pi/2 - ` a polynomial in
/// `x^2` times `(1/x)^16` and `1/x`; beyond, ±1.5707963705062866 (the double 0x3ff921fb323ae5af)
/// rounded; a NaN quieted.
pub fn atanf(v: f32) -> f32 {
    const P820: [f64; 2] = [d(0x3fed_6b74_d629_5266), d(0xbf75_505d_3cf6_8fb0)];
    const P830: [f64; 2] = [d(0x3fd9_8dc2_5f02_f8e9), d(0x3fd0_22d8_b8d7_18a9)];
    const P840: [f64; 2] = [d(0xbfe0_dfcb_5ed7_6ca4), d(0xbfe7_0baa_17f2_5493)];
    const P850: [f64; 2] = [d(0x3fc6_2664_5186_b1ce), d(0x3fc2_07f5_efa5_231d)];
    let big = |x: f64, c0: f64| {
        let u = 1.0 / x;
        let x2 = x * x;
        let mut u16 = u * u;
        u16 = u16 * u16;
        u16 = u16 * u16;
        u16 = u16 * u16;
        let lane = |i: usize| ((P820[i] + x2) * x2 + P830[i]) * ((P840[i] + x2) * x2 + P850[i]);
        c0 - (lane(0) * u16) * (lane(1) * u)
    };
    let x = ss2sd(v);
    if x > 1.0 {
        if x >= 16_777_216.0 {
            return sd2ss(d(0x3ff9_21fb_323a_e5af));
        }
        return sd2ss(big(x, d(0x3ff9_21fb_5444_2d18)));
    }
    if !(x >= -1.0) {
        if x > -16_777_216.0 {
            return sd2ss(big(x, d(0xbff9_21fb_5444_2d18)));
        }
        if x.is_nan() {
            return sd2ss(x);
        }
        return sd2ss(d(0xbff9_21fb_323a_e5af));
    }
    let x2 = x * x;
    let lane = |i: usize| ((ATAN_A[0][i] + x2) * x2 + ATAN_A[1][i]) * ((ATAN_B[0][i] + x2) * x2 + ATAN_B[1][i]);
    sd2ss((lane(0) * ATAN_C) * (lane(1) * x))
}

/// Computed in double, by the octant of (x, y). The result is the polynomial of y/x or -x/y plus 0, ±pi/2 or ±pi. The diagonals give ±pi/4 and ±3pi/4 as exact constants.
/// On the left half, |y/x| <= 2^-22 gives ±pi as a float (0x400921fb323ae5af).
/// If both are zero, the result is `y` when x is +0, and ±`pi_f` when x is -0. If either is NaN, the result is `y + x`, which is the first NaN, quieted.
pub fn atan2f(yf: f32, xf: f32) -> f32 {
    const SIGN: u64 = 0x8000_0000_0000_0000;
    const PI_F: u64 = 0x4009_21fb_323a_e5af;
    let (y, x) = (ss2sd(yf), ss2sd(xf));
    if y.is_nan() || x.is_nan() {
        return sd2ss(if y.is_nan() { y } else { x });
    }
    let nx = -x;
    let (t, off) = if y < x {
        if nx < y {
            (y / x, -0.0)
        } else if nx == y {
            return sd2ss(d(0xbfe9_21fb_5444_2d18));
        } else {
            (-(x / y), d(0xbff9_21fb_5444_2d18))
        }
    } else if y == x {
        if y >= 0.0 {
            if y == 0.0 {
                return sd2ss(if x.is_sign_negative() { f64::from_bits(PI_F | y.to_bits()) } else { y });
            }
            return sd2ss(d(0x3fe9_21fb_5444_2d18));
        }
        return sd2ss(d(0xc002_d97c_7f33_21d2));
    } else if nx < y {
        (-(x / y), d(0x3ff9_21fb_5444_2d18))
    } else if nx == y {
        return sd2ss(d(0x4002_d97c_7f33_21d2));
    } else {
        let q = y / x;
        let sgn = y.to_bits() & SIGN;
        if !(q.abs() > d(0x3e90_0000_0000_0000)) {
            return sd2ss(f64::from_bits(PI_F ^ sgn));
        }
        (q, f64::from_bits(0x4009_21fb_5444_2d18 | sgn))
    };
    sd2ss(atan_poly(t) + off)
}

use crate::cast::*;
use crate::x86::cvttss2si as cvttss2si32;

/// The double `T * 2^(k >> 8)` of `_expf`/`_exp2f`: the table entry `(k >> 3) & 31` plus the
/// exponent added as an integer (`psllq $0x2c` of `k & ~0xff`, wrapping).
fn exp_scale(table: &[u64; 32], k: i32) -> f64 {
    f64::from_bits(
        table[((k & 0xf8) >> 3).wrap::<usize>()].wrapping_add(u64::from(k.cast_unsigned() & 0xffff_ff00) << 44),
    )
}

/// `expf` (`_expf`): `2^-17 <= |x| <= 128` by `k = trunc(x * 256/ln2) & ~7`, `r = x - k*ln2/256`
/// in double, `T*r*p(r) + T`; `k >= 0x8000` overflows (`x * FLT_MAX`); `|x| < 2^-17` is
/// `x + 1.0f`; `|x| > 128`: positive or NaN `x * FLT_MAX`, `-inf` +0, else `2^-126 * 2^-126`.
pub fn expf(v: f32) -> f32 {
    let a = (v.to_bits() & 0x7fff_ffff).wrapping_sub(0x3700_0000);
    if a > 0x0c00_0000 {
        if (a.cast_signed()) < 0 {
            return v + 1.0;
        }
        return exp_special(v, a);
    }
    let k = cvttss2si32(v * f32::from_bits(0x43b8_aa3b)) & !7;
    if k >= 0x8000 {
        return v * f32::MAX;
    }
    let r = f64::from(v) - f64::from(k) * d(0x3f66_2e42_fefa_39ef);
    let t = exp_scale(&EXPF_T, k);
    let p = (d(0x3fc5_81f1_0f30_ac6b) * r + d(0x3fdf_ffd1_836c_82c5)) * r + d(0x3ff0_0000_0396_2515);
    sd2ss((r * t) * p + t)
}

/// The out-of-range tail shared by the single-precision exp and exp2 functions, except `|x| <
/// 2^-17`.
fn exp_special(v: f32, a: u32) -> f32 {
    debug_assert!((a.cast_signed()) >= 0);
    if !(0.0 >= v) {
        // positive (overflow) or NaN (quieted by the mulss)
        if v.is_nan() {
            return f32::from_bits(v.to_bits() | 0x0040_0000);
        }
        return v * f32::MAX;
    }
    if v == f32::NEG_INFINITY {
        return 0.0;
    }
    let tiny = f32::from_bits(0x0080_0000);
    tiny * tiny
}

/// `exp2f` (`_exp2f`): as `expf` with `t = x * 256` (exact) and no ln2; `|x| < 2^-17` is
/// `x * ln2f + 1.0f`; `|x| > 256` as `expf`. Overflow from the fast path multiplies `x * 256`.
pub fn exp2f(v: f32) -> f32 {
    let a = (v.to_bits() & 0x7fff_ffff).wrapping_sub(0x3700_0000);
    if a > 0x0c80_0000 {
        if (a.cast_signed()) < 0 {
            return v * f32::from_bits(0x3f31_7218) + 1.0;
        }
        return exp_special(v, a);
    }
    let t = v * 256.0;
    let k = cvttss2si32(t) & !7;
    if k >= 0x8000 {
        return t * f32::MAX;
    }
    let r = f64::from(t) - f64::from(k);
    let s = exp_scale(&EXP2F_T, k);
    let p = (d(0x3e2c_9f01_930b_9dde) * r + d(0x3ece_bfa3_3efb_c691)) * r + d(0x3f66_2e42_fbcc_7300);
    sd2ss((r * s) * p + s)
}

/// The body shared by `_logf` and `_log10f`: `Some((poly, table log, exponent))` for a positive
/// finite `x` (subnormals renormalized), `Err(result)` for the rest: NaN `x + x`, +inf itself,
/// ±0 `-1.0f / 0.0f`, negative `-inf * 0` (the default NaN).
fn log_parts(v: f32, table: &[[u64; 2]; 256]) -> Result<(f64, f64, i32), f32> {
    let bits = v.to_bits();
    if (bits.wrapping_add(0x0080_0000).cast_signed()) <= 0x0080_0000 {
        return Err(if v.is_nan() {
            f32::from_bits(bits | 0x0040_0000)
        } else if v > 0.0 {
            v
        } else if v == 0.0 {
            f32::NEG_INFINITY
        } else {
            f32::from_bits(0xffc0_0000)
        });
    }
    let mut e: i32 = -0x7f;
    let mut xb = bits;
    if bits < 0x0080_0000 {
        e -= 0x7e;
        xb = (f32::from_bits(bits | 0x3f80_0000) - 1.0).to_bits();
    }
    let e = (xb >> 23).cast_signed() + e;
    let [l, inv] = table[((xb & 0x7f_8000) >> 15) as usize];
    let u = (f64::from(f32::from_bits((xb & 0x7fff) | 0x3f80_0000)) - 1.0) * d(inv);
    let u2 = u * u;
    let a = ((d(0x3fc9_9999_9999_999a) * u2 + d(0x3fd5_5555_5555_5555)) * u2) * u;
    let b = (d(0x3fd0_0000_0000_0000) * u2 + d(0x3fe0_0000_0000_0000)) * u2;
    Ok(((u - b) + a, d(l), e))
}

/// `logf`: `x = 2^e * c * (1 + u)` with `c` from the top 8 mantissa bits, `log(c)` from
/// the table, `u - u^2/2 + u^3/3 - u^4/4 + u^5/5` in double.
pub fn logf(v: f32) -> f32 {
    match log_parts(v, &LOGF_T) {
        Ok((p, l, e)) => sd2ss((p + l) + f64::from(e) * d(0x3fe6_2e42_fefa_39ef)),
        Err(r) => r,
    }
}

/// `log10f`: `logf`'s polynomial times log10(e), plus the table's log10(c) and
/// `e * log10(2)`.
pub fn log10f(v: f32) -> f32 {
    match log_parts(v, &LOG10F_T) {
        Ok((p, l, e)) => sd2ss((p * d(0x3fdb_cb7b_1526_e50d) + l) + f64::from(e) * d(0x3fd3_4413_509f_79ff)),
        Err(r) => r,
    }
}

/// `x * 1.0f`: a NaN comes back quieted.
fn mul_one(v: f32) -> f32 {
    if v.is_nan() { f32::from_bits(v.to_bits() | 0x0040_0000) } else { v }
}

/// `x` is ±0 or ±inf (`nan` when it is a NaN). The sign stays only for an odd
/// integer `y`; a negative `y` takes `1/x`.
fn powf_zero_inf(x: f32, yb: u32, nan: bool) -> f32 {
    if nan {
        return mul_one(x);
    }
    let cl = ((yb >> 23).trunc::<u8>()).wrapping_sub(0x7f);
    let odd = cl < 24 && {
        let esi = 0x7f_ffffu32 >> cl;
        yb & esi == 0 && yb & (esi + 1) != 0
    };
    let r = if odd { x } else { f32::from_bits(x.to_bits() & 0x7fff_ffff) };
    if yb & 0x8000_0000 != 0 { 1.0 / r } else { r }
}

/// `powf`: `2^(y * log2 x)` in double: `log2 x` from the exponent, a 33-entry table
/// of the top 6 mantissa bits (rounded) and a polynomial; `y * log2 x * 32` clamped to ±8192
/// and rounded half away (`cvttsd2si` of `t ± 0.5`); `2^(n/32)` from a table, the integer
/// part added to the exponent bits. Negative `x` needs an integer `y` (else the default NaN),
/// odd `y` sets the sign. `x = 1` gives 1, `y = ±0` 1, NaN `y` or `x` quieted, `y = ±inf` 1
/// for `|x| = 1`, else +inf or +0. The second test of `x == 1.0` (`cmp eax` again
/// where `y` was meant) is dead in the original and left out.
pub fn powf(xf: f32, yf: f32) -> f32 {
    let xb0 = xf.to_bits();
    let yb = yf.to_bits();
    if xb0 == 0x3f80_0000 {
        return xf;
    }
    let ya = (yb & 0x7fff_ffff).wrapping_sub(1);
    if ya >= 0x7f7f_ffff {
        if (ya.cast_signed()) > 0x7f7f_ffff {
            return mul_one(yf);
        }
        if ya > 0x7f7f_ffff {
            return 1.0;
        }
        // y = ±inf
        let ax = xb0 & 0x7fff_ffff;
        if ax == 0 {
            return powf_zero_inf(xf, yb, false);
        }
        if ax > 0x7f80_0000 {
            return mul_one(xf);
        }
        if ax == 0x3f80_0000 {
            return 1.0;
        }
        let mask = ((ax.wrapping_sub(0x3f80_0000) ^ yb).cast_signed() >> 31).cast_unsigned();
        return f32::from_bits(!mask & 0x7f80_0000);
    }
    let mut sign = 0u32;
    let mut xb = xb0;
    if xb.wrapping_sub(0x0080_0000) >= 0x7f00_0000 {
        let ax1 = (xb & 0x7fff_ffff).wrapping_sub(1);
        if ax1 >= 0x7f7f_ffff {
            return powf_zero_inf(xf, yb, (ax1.cast_signed()) > 0x7f7f_ffff);
        }
        if xb & 0x8000_0000 != 0 {
            let ye = (yb >> 23).trunc::<u8>();
            if ye < 0x7f {
                return f32::from_bits(0xffc0_0000);
            }
            let cl = ye - 0x7f;
            if cl < 24 {
                let esi = 0x7f_ffffu32 >> cl;
                if esi & yb != 0 {
                    return f32::from_bits(0xffc0_0000);
                }
                if (esi + 1) & yb != 0 {
                    sign = 0x8000_0000;
                }
            }
            xb &= 0x7fff_ffff;
        }
        if xb < 0x0080_0000 {
            xb = (f32::from_bits(xb | 0x3f80_0000) - 1.0).to_bits().wrapping_add(0xc100_0000);
        }
    }
    let m = xb & 0x7f_ffff;
    let l = if m == 0 {
        let e = ((xb.cast_signed()) >> 23) - 0x7f;
        if e == 0 {
            return f32::from_bits(0x3f80_0000 | sign);
        }
        f64::from(e)
    } else {
        const P0: [f64; 2] = [d(0xc003_4ed3_f66c_1ddf), d(0x3ff2_9e2d_4399_cff4)];
        const P1: [f64; 2] = [d(0x4002_9001_100a_ec6f), d(0x4001_3bd9_1bcb_c3c4)];
        let [inv, lg] = POWF_T1[(((m + 0x2_0000) & 0xfc_0000) >> 18) as usize];
        let u = f64::from(f32::from_bits(m | 0x3f80_0000)) * d(inv) - 1.0;
        let w = ((u * d(0x3fd2_78dd_bc78_5752)) * ((P0[0] + u) * u + P1[0])) * ((P0[1] + u) * u + P1[1]);
        let e = (xb.wrapping_add(0xc0c2_0000).cast_signed()) >> 23;
        w + (f64::from(e) + d(lg))
    };
    let t0 = l * (f64::from(yf) * 32.0);
    let sgn = t0.to_bits() & 0x8000_0000_0000_0000;
    let t = if t0 < 8192.0 { t0 } else { 8192.0 };
    let t = if t > -8192.0 { t } else { -8192.0 };
    let n = cvttsd2si32(f64::from_bits(0x3fe0_0000_0000_0000 | sgn) + t);
    let f = t - f64::from(n);
    const Q0: [f64; 2] = [d(0x4060_12cb_5441_2271), d(0x404c_09f0_44bf_8506)];
    let p = ((f * d(0x3e43_b2c9_b86e_f214)) * (Q0[0] + f)) * (f * (Q0[1] + f) + d(0x40d1_ef18_d453_f7dd));
    let s = f64::from_bits(POWF_T2[(n & 31).wrap::<usize>()] | u64::from(sign) << 32);
    let r = s + p * s;
    sd2ss(f64::from_bits(r.to_bits().wrapping_add(u64::from((n >> 5).cast_unsigned()) << 52)))
}

/// 2^(j/32), j = 0..31.
const EXPF_T: [u64; 32] = [
    0x3ff0_0000_0000_0000,
    0x3ff0_59b0_d315_8574,
    0x3ff0_b558_6cf9_890f,
    0x3ff1_1301_d012_5b51,
    0x3ff1_72b8_3c7d_517b,
    0x3ff1_d487_3168_b9aa,
    0x3ff2_387a_6e75_6238,
    0x3ff2_9e9d_f51f_dee1,
    0x3ff3_06fe_0a31_b715,
    0x3ff3_71a7_373a_a9cb,
    0x3ff3_dea6_4c12_3422,
    0x3ff4_4e08_6061_892d,
    0x3ff4_bfda_d536_2a27,
    0x3ff5_342b_569d_4f82,
    0x3ff5_ab07_dd48_5429,
    0x3ff6_247e_b03a_5585,
    0x3ff6_a09e_667f_3bcd,
    0x3ff7_1f75_e8ec_5f74,
    0x3ff7_a114_73eb_0187,
    0x3ff8_2589_994c_ce13,
    0x3ff8_ace5_422a_a0db,
    0x3ff9_3737_b0cd_c5e5,
    0x3ff9_c491_82a3_f090,
    0x3ffa_5503_b23e_255d,
    0x3ffa_e89f_995a_d3ad,
    0x3ffb_7f76_f2fb_5e47,
    0x3ffc_199b_dd85_529c,
    0x3ffc_b720_dcef_9069,
    0x3ffd_5818_dcfb_a487,
    0x3ffd_fc97_337b_9b5f,
    0x3ffe_a4af_a2a4_90da,
    0x3fff_5076_5b6e_4540,
];
/// 2^(j/32), j = 0..31.
const EXP2F_T: [u64; 32] = [
    0x3ff0_0000_0000_0000,
    0x3ff0_59b0_d315_8574,
    0x3ff0_b558_6cf9_890f,
    0x3ff1_1301_d012_5b51,
    0x3ff1_72b8_3c7d_517b,
    0x3ff1_d487_3168_b9aa,
    0x3ff2_387a_6e75_6238,
    0x3ff2_9e9d_f51f_dee1,
    0x3ff3_06fe_0a31_b715,
    0x3ff3_71a7_373a_a9cb,
    0x3ff3_dea6_4c12_3422,
    0x3ff4_4e08_6061_892d,
    0x3ff4_bfda_d536_2a27,
    0x3ff5_342b_569d_4f82,
    0x3ff5_ab07_dd48_5429,
    0x3ff6_247e_b03a_5585,
    0x3ff6_a09e_667f_3bcd,
    0x3ff7_1f75_e8ec_5f74,
    0x3ff7_a114_73eb_0187,
    0x3ff8_2589_994c_ce13,
    0x3ff8_ace5_422a_a0db,
    0x3ff9_3737_b0cd_c5e5,
    0x3ff9_c491_82a3_f090,
    0x3ffa_5503_b23e_255d,
    0x3ffa_e89f_995a_d3ad,
    0x3ffb_7f76_f2fb_5e47,
    0x3ffc_199b_dd85_529c,
    0x3ffc_b720_dcef_9069,
    0x3ffd_5818_dcfb_a487,
    0x3ffd_fc97_337b_9b5f,
    0x3ffe_a4af_a2a4_90da,
    0x3fff_5076_5b6e_4540,
];
/// {log(c), 1/c} by the top 8 mantissa bits.
const LOGF_T: [[u64; 2]; 256] = [
    [0x0000_0000_0000_0000, 0x3ff0_0000_0000_0000],
    [0x3f6f_f00a_a2b1_0bc0, 0x3fef_e01f_e01f_e020],
    [0x3f7f_e02a_6b10_6789, 0x3fef_c07f_01fc_07f0],
    [0x3f87_dc47_5f81_0a77, 0x3fef_a11c_aa01_fa12],
    [0x3f8f_c0a8_b0fc_03e4, 0x3fef_81f8_1f81_f820],
    [0x3f93_cea4_4346_a575, 0x3fef_6310_aca0_dbb5],
    [0x3f97_b91b_07d5_b11b, 0x3fef_4465_9e4a_4271],
    [0x3f9b_9fc0_27af_9198, 0x3fef_25f6_4423_0ab5],
    [0x3f9f_829b_0e78_3300, 0x3fef_07c1_f07c_1f08],
    [0x3fa1_b0d9_8923_d980, 0x3fee_e9c7_f845_8e02],
    [0x3fa3_9e87_b9fe_bd60, 0x3fee_cc07_b301_ecc0],
    [0x3fa5_8a5b_afc8_e4d5, 0x3fee_ae80_7aba_01eb],
    [0x3fa7_7458_f632_dcfc, 0x3fee_9131_abf0_b767],
    [0x3fa9_5c83_0ec8_e3eb, 0x3fee_741a_a597_50e4],
    [0x3fab_42dd_7119_71bf, 0x3fee_573a_c901_e574],
    [0x3fad_276b_8adb_0b52, 0x3fee_3a91_79dc_1a73],
    [0x3faf_0a30_c011_62a6, 0x3fee_1e1e_1e1e_1e1e],
    [0x3fb0_7598_3598_e471, 0x3fee_01e0_1e01_e01e],
    [0x3fb1_6536_eea3_7ae1, 0x3fed_e5d6_e3f8_868a],
    [0x3fb2_53f6_2f0a_1417, 0x3fed_ca01_dca0_1dca],
    [0x3fb3_41d7_961b_d1d1, 0x3fed_ae60_76b9_81db],
    [0x3fb4_2edc_bea6_46f0, 0x3fed_92f2_231e_7f8a],
    [0x3fb5_1b07_3f06_183f, 0x3fed_77b6_54b8_2c34],
    [0x3fb6_0658_a937_50c4, 0x3fed_5cac_8075_72b2],
    [0x3fb6_f0d2_8ae5_6b4c, 0x3fed_41d4_1d41_d41d],
    [0x3fb7_da76_6d7b_12cd, 0x3fed_272c_a3fc_5b1a],
    [0x3fb8_c345_d631_9b21, 0x3fed_0cb5_8f6e_c074],
    [0x3fb9_ab42_4620_33ad, 0x3fec_f26e_5c44_bfc6],
    [0x3fba_926d_3a4a_d563, 0x3fec_d856_8903_9b0b],
    [0x3fbb_78c8_2bb0_eda1, 0x3fec_be6d_9601_cbe7],
    [0x3fbc_5e54_8f5b_c743, 0x3fec_a4b3_055e_e191],
    [0x3fbd_4313_d66c_b35d, 0x3fec_8b26_5afb_8a42],
    [0x3fbe_2707_6e2a_f2e6, 0x3fec_71c7_1c71_c71c],
    [0x3fbf_0a30_c011_62a6, 0x3fec_5894_d10d_4986],
    [0x3fbf_ec91_31db_eabb, 0x3fec_3f8f_01c3_f8f0],
    [0x3fc0_6715_12ca_596e, 0x3fec_26b5_392e_a01c],
    [0x3fc0_d77e_7cd0_8e59, 0x3fec_0e07_0381_c0e0],
    [0x3fc1_4785_8467_42ac, 0x3feb_f583_ee86_8d8b],
    [0x3fc1_b72a_d52f_67a0, 0x3feb_dd2b_8994_06f7],
    [0x3fc2_266f_190a_5acb, 0x3feb_c4fd_6588_3e7b],
    [0x3fc2_9552_f81f_f523, 0x3feb_acf9_14c1_bad0],
    [0x3fc3_03d7_18e4_7fd3, 0x3feb_951e_2b18_ff23],
    [0x3fc3_71fc_201e_8f74, 0x3feb_7d6c_3dda_338b],
    [0x3fc3_dfc2_b0ec_c62a, 0x3feb_65e2_e3be_ee05],
    [0x3fc4_4d2b_6ccb_7d1e, 0x3feb_4e81_b4e8_1b4f],
    [0x3fc4_ba36_f39a_55e5, 0x3feb_3748_4ad8_06ce],
    [0x3fc5_26e5_e3a1_b438, 0x3feb_2036_406c_80d9],
    [0x3fc5_9338_d998_2086, 0x3feb_094b_31d9_22a4],
    [0x3fc5_ff30_70a7_93d4, 0x3fea_f286_bca1_af28],
    [0x3fc6_6acd_4272_ad51, 0x3fea_dbe8_7f94_905e],
    [0x3fc6_d60f_e719_d21d, 0x3fea_c570_1ac5_701b],
    [0x3fc7_40f8_f540_37a5, 0x3fea_af1d_2f87_ebfd],
    [0x3fc7_ab89_0210_d909, 0x3fea_98ef_606a_63be],
    [0x3fc8_15c0_a143_57eb, 0x3fea_82e6_5130_e159],
    [0x3fc8_7fa0_6520_c911, 0x3fea_6d01_a6d0_1a6d],
    [0x3fc8_e928_de88_6d41, 0x3fea_5741_0768_8a4a],
    [0x3fc9_525a_9cf4_56b4, 0x3fea_41a4_1a41_a41a],
    [0x3fc9_bb36_2e7d_fb83, 0x3fea_2c2a_87c5_1ca0],
    [0x3fca_23bc_1fe2_b563, 0x3fea_16d3_f97a_4b02],
    [0x3fca_8bec_fc88_2f19, 0x3fea_01a0_1a01_a01a],
    [0x3fca_f3c9_4e80_bff3, 0x3fe9_ec8e_9510_33d9],
    [0x3fcb_5b51_9e8f_b5a4, 0x3fe9_d79f_176b_682d],
    [0x3fcb_c286_742d_8cd6, 0x3fe9_c2d1_4ee4_a102],
    [0x3fcc_2968_558c_18c1, 0x3fe9_ae24_ea55_10da],
    [0x3fcc_8ff7_c79a_9a22, 0x3fe9_9999_9999_999a],
    [0x3fcc_f635_4e09_c5dc, 0x3fe9_852f_0d8e_c0ff],
    [0x3fcd_5c21_6b4f_bb91, 0x3fe9_70e4_f80c_b872],
    [0x3fcd_c1bc_a0ab_ec7d, 0x3fe9_5cbb_0be3_77ae],
    [0x3fce_2707_6e2a_f2e6, 0x3fe9_48b0_fcd6_e9e0],
    [0x3fce_8c02_52aa_5a60, 0x3fe9_34c6_7f9b_2ce6],
    [0x3fce_f0ad_cbdc_5936, 0x3fe9_20fb_49d0_e229],
    [0x3fcf_550a_564b_7b37, 0x3fe9_0d4f_1201_90d5],
    [0x3fcf_b918_6d5e_3e2b, 0x3fe8_f9c1_8f9c_18fa],
    [0x3fd0_0e6c_45ad_501d, 0x3fe8_e652_7af1_373f],
    [0x3fd0_4025_94b4_d041, 0x3fe8_d301_8d30_18d3],
    [0x3fd0_71b8_5fcd_590d, 0x3fe8_bfce_8062_ff3a],
    [0x3fd0_a324_e273_90e3, 0x3fe8_acb9_0f6b_f3aa],
    [0x3fd0_d46b_579a_b74b, 0x3fe8_99c0_f601_899c],
    [0x3fd1_058b_f9ae_4ad5, 0x3fe8_86e5_f0ab_b04a],
    [0x3fd1_3687_0293_a8b0, 0x3fe8_7427_bcc0_92b9],
    [0x3fd1_675c_abab_a60e, 0x3fe8_6186_1861_8618],
    [0x3fd1_980d_2dd4_236f, 0x3fe8_4f00_c278_0614],
    [0x3fd1_c898_c169_99fb, 0x3fe8_3c97_7ab2_bedd],
    [0x3fd1_f8ff_9e48_a2f3, 0x3fe8_2a4a_0182_a4a0],
    [0x3fd2_2941_fbcf_7966, 0x3fe8_1818_1818_1818],
    [0x3fd2_5960_10df_763a, 0x3fe8_0601_8060_1806],
    [0x3fd2_895a_13de_86a3, 0x3fe7_f405_fd01_7f40],
    [0x3fd2_b930_3ab8_9d25, 0x3fe7_e225_515a_4f1d],
    [0x3fd2_e8e2_bae1_1d31, 0x3fe7_d05f_417d_05f4],
    [0x3fd3_1871_c954_4185, 0x3fe7_beb3_922e_017c],
    [0x3fd3_47dd_9a98_7d55, 0x3fe7_ad22_08e0_ecc3],
    [0x3fd3_7726_62bf_d85b, 0x3fe7_9baa_6bb6_398b],
    [0x3fd3_a64c_5569_45ea, 0x3fe7_8a4c_8178_a4c8],
    [0x3fd3_d54f_a5c1_f710, 0x3fe7_7908_119a_c60d],
    [0x3fd4_0430_8686_a7e4, 0x3fe7_67dc_e434_a9b1],
    [0x3fd4_32ef_2a04_e814, 0x3fe7_56ca_c201_756d],
    [0x3fd4_618b_c21c_5ec2, 0x3fe7_45d1_745d_1746],
    [0x3fd4_9006_8040_09d1, 0x3fe7_34f0_c541_fe8d],
    [0x3fd4_be5f_9577_78a1, 0x3fe7_2428_7f46_debc],
    [0x3fd4_ec97_3260_026a, 0x3fe7_1378_6d9c_7c09],
    [0x3fd5_1aad_872d_f82d, 0x3fe7_02e0_5c0b_8170],
    [0x3fd5_48a2_c3ad_d263, 0x3fe6_f260_16f2_6017],
    [0x3fd5_7677_1745_5a6c, 0x3fe6_e1f7_6b43_37c7],
    [0x3fd5_a42a_b0f4_cfe2, 0x3fe6_d1a6_2681_c861],
    [0x3fd5_d1bd_bf58_09ca, 0x3fe6_c16c_16c1_6c17],
    [0x3fd5_ff30_70a7_93d4, 0x3fe6_b149_0aa3_1a3d],
    [0x3fd6_2c82_f2b9_c795, 0x3fe6_a13c_d153_7290],
    [0x3fd6_59b5_7303_e1f3, 0x3fe6_9147_3a88_d0c0],
    [0x3fd6_86c8_1e9b_14af, 0x3fe6_8168_1681_6817],
    [0x3fd6_b3bb_2235_943e, 0x3fe6_719f_3601_671a],
    [0x3fd6_e08e_aa2b_a1e4, 0x3fe6_61ec_6a51_22f9],
    [0x3fd7_0d42_e278_9236, 0x3fe6_524f_853b_4aa3],
    [0x3fd7_39d7_f6bb_d007, 0x3fe6_42c8_590b_2164],
    [0x3fd7_664e_1239_dbcf, 0x3fe6_3356_b88a_c0de],
    [0x3fd7_92a5_5fdd_47a2, 0x3fe6_23fa_7701_6240],
    [0x3fd7_bede_0a37_afc0, 0x3fe6_14b3_6831_ae94],
    [0x3fd7_eaf8_3b82_afc3, 0x3fe6_0581_6058_1606],
    [0x3fd8_16f4_1da0_d496, 0x3fe5_f664_3429_2dfc],
    [0x3fd8_42d1_da1e_8b17, 0x3fe5_e75b_b8d0_15e7],
    [0x3fd8_6e91_9a33_0ba0, 0x3fe5_d867_c3ec_e2a5],
    [0x3fd8_9a33_86c1_425b, 0x3fe5_c988_2b93_1057],
    [0x3fd8_c5b7_c858_b48b, 0x3fe5_babc_c647_fa91],
    [0x3fd8_f11e_8736_62c7, 0x3fe5_ac05_6b01_5ac0],
    [0x3fd9_1c67_eb45_a83e, 0x3fe5_9d61_f123_ccaa],
    [0x3fd9_4794_1c21_16fb, 0x3fe5_8ed2_3081_58ed],
    [0x3fd9_72a3_4113_5158, 0x3fe5_8056_0158_0560],
    [0x3fd9_9d95_8117_e08b, 0x3fe5_71ed_3c50_6b3a],
    [0x3fd9_c86b_02dc_0863, 0x3fe5_6397_ba7c_52e2],
    [0x3fd9_f323_ecbf_984c, 0x3fe5_5555_5555_5555],
    [0x3fda_1dc0_64d5_b995, 0x3fe5_4725_e6bb_82fe],
    [0x3fda_4840_90e5_bb0a, 0x3fe5_3909_48f4_0feb],
    [0x3fda_72a4_966b_d9ea, 0x3fe5_2aff_56a8_054b],
    [0x3fda_9cec_9a9a_084a, 0x3fe5_1d07_eae2_f815],
    [0x3fda_c718_c258_b0e4, 0x3fe5_0f22_e111_c4c5],
    [0x3fda_f129_3247_786b, 0x3fe5_0150_1501_5015],
    [0x3fdb_1b1e_0ebd_fc5b, 0x3fe4_f38f_62dd_4c9b],
    [0x3fdb_44f7_7bcc_8f63, 0x3fe4_e5e0_a72f_0539],
    [0x3fdb_6eb5_9d3c_f35e, 0x3fe4_d843_bedc_2c4c],
    [0x3fdb_9858_9693_10fb, 0x3fe4_cab8_8725_af6e],
    [0x3fdb_c1e0_8b0d_ad0a, 0x3fe4_bd3e_dda6_8fe1],
    [0x3fdb_eb4d_9da7_1b7c, 0x3fe4_afd6_a052_bf5b],
    [0x3fdc_149f_f115_f027, 0x3fe4_a27f_ad76_014a],
    [0x3fdc_3dd7_a7cd_ad4d, 0x3fe4_9539_e3b2_d067],
    [0x3fdc_66f4_e3ff_6ff8, 0x3fe4_8805_2201_4880],
    [0x3fdc_8ff7_c79a_9a22, 0x3fe4_7ae1_47ae_147b],
    [0x3fdc_b8e0_744d_7aca, 0x3fe4_6dce_3459_6066],
    [0x3fdc_e1af_0b85_f3eb, 0x3fe4_60cb_c7f5_cf9a],
    [0x3fdd_0a63_ae72_1e64, 0x3fe4_53d9_e2c7_76ca],
    [0x3fdd_32fe_7e00_ebd5, 0x3fe4_46f8_6562_d9fb],
    [0x3fdd_5b7f_9ae2_c684, 0x3fe4_3a27_30ab_ee4d],
    [0x3fdd_83e7_258a_2f3e, 0x3fe4_2d66_25d5_1f87],
    [0x3fdd_ac35_3e2c_5954, 0x3fe4_20b5_265e_5951],
    [0x3fdd_d46a_04c1_c4a1, 0x3fe4_1414_1414_1414],
    [0x3fdd_fc85_9906_d5b5, 0x3fe4_0782_d10e_6566],
    [0x3fde_2488_1a7c_6c26, 0x3fe3_fb01_3fb0_13fb],
    [0x3fde_4c71_a868_7704, 0x3fe3_ee8f_42a5_af07],
    [0x3fde_7442_61d6_8788, 0x3fe3_e22c_bce4_a902],
    [0x3fde_9bfa_6598_61f5, 0x3fe3_d5d9_91aa_75c6],
    [0x3fde_c399_d246_8cc0, 0x3fe3_c995_a47b_abe7],
    [0x3fde_eb20_c640_ddf4, 0x3fe3_bd60_d923_2955],
    [0x3fdf_128f_5faf_06ed, 0x3fe3_b13b_13b1_3b14],
    [0x3fdf_39e5_bc81_1e5c, 0x3fe3_a524_387a_c822],
    [0x3fdf_6123_fa70_28ac, 0x3fe3_991c_2c18_7f63],
    [0x3fdf_884a_36fe_9ec2, 0x3fe3_8d22_d366_088e],
    [0x3fdf_af58_8f78_f31f, 0x3fe3_8138_1381_3814],
    [0x3fdf_d64f_20f6_1572, 0x3fe3_755b_d1c9_45ee],
    [0x3fdf_fd2e_0857_f498, 0x3fe3_698d_f3de_0748],
    [0x3fe0_11fa_b125_ff8a, 0x3fe3_5dce_5f9f_2af8],
    [0x3fe0_2552_a5a5_d0ff, 0x3fe3_521c_fb2b_78c1],
    [0x3fe0_389e_efce_633b, 0x3fe3_4679_ace0_1346],
    [0x3fe0_4bdf_9da9_26d2, 0x3fe3_3ae4_5b57_bcb2],
    [0x3fe0_5f14_bd26_459c, 0x3fe3_2f5c_ed6a_1dfa],
    [0x3fe0_723e_5c1c_df40, 0x3fe3_23e3_4a2b_10bf],
    [0x3fe0_855c_884b_450e, 0x3fe3_1877_58e9_ebb6],
    [0x3fe0_986f_4f57_3521, 0x3fe3_0d19_0130_d190],
    [0x3fe0_ab76_bece_14d2, 0x3fe3_01c8_2ac4_0260],
    [0x3fe0_be72_e425_2a83, 0x3fe2_f684_bda1_2f68],
    [0x3fe0_d163_ccb9_d6b8, 0x3fe2_eb4e_a1fe_d14b],
    [0x3fe0_e449_85d1_cc8c, 0x3fe2_e025_c04b_8097],
    [0x3fe0_f724_1c9b_497d, 0x3fe2_d50a_012d_50a0],
    [0x3fe1_09f3_9e2d_4c97, 0x3fe2_c9fb_4d81_2ca0],
    [0x3fe1_1cb8_1787_ccf8, 0x3fe2_bef9_8e5a_3711],
    [0x3fe1_2f71_9593_efbc, 0x3fe2_b404_ad01_2b40],
    [0x3fe1_4220_2524_3d45, 0x3fe2_a91c_92f3_c105],
    [0x3fe1_54c3_d2f4_d5ea, 0x3fe2_9e41_29e4_129e],
    [0x3fe1_675c_abab_a60e, 0x3fe2_9372_5bb8_04a5],
    [0x3fe1_79ea_bbd8_99a1, 0x3fe2_88b0_1288_b013],
    [0x3fe1_8c6e_0ff5_cf06, 0x3fe2_7dfa_38a1_ce4d],
    [0x3fe1_9ee6_b467_c96f, 0x3fe2_7350_b881_2735],
    [0x3fe1_b154_b57d_a29f, 0x3fe2_68b3_7cd6_0127],
    [0x3fe1_c3b8_1f71_3c25, 0x3fe2_5e22_7080_92f1],
    [0x3fe1_d610_fe67_7003, 0x3fe2_539d_7e91_77b2],
    [0x3fe1_e85f_5e70_40d0, 0x3fe2_4924_9249_2492],
    [0x3fe1_faa3_4b87_094c, 0x3fe2_3eb7_9717_605b],
    [0x3fe2_0cdc_d192_ab6e, 0x3fe2_3456_789a_bcdf],
    [0x3fe2_1f0b_fc65_beec, 0x3fe2_2a01_22a0_122a],
    [0x3fe2_3130_d7be_bf43, 0x3fe2_1fb7_8121_fb78],
    [0x3fe2_434b_6f48_3934, 0x3fe2_1579_8048_55e6],
    [0x3fe2_555b_ce98_f7cb, 0x3fe2_0b47_0c67_c0d9],
    [0x3fe2_6762_0134_30e0, 0x3fe2_0120_1201_2012],
    [0x3fe2_795e_1289_b11b, 0x3fe1_f704_7dc1_1f70],
    [0x3fe2_8b50_0df6_0783, 0x3fe1_ecf4_3c7f_b84c],
    [0x3fe2_9d37_fec2_b08b, 0x3fe1_e2ef_3b3f_b874],
    [0x3fe2_af15_f026_40ad, 0x3fe1_d8f5_672e_4abd],
    [0x3fe2_c0e9_ed44_8e8c, 0x3fe1_cf06_ada2_811d],
    [0x3fe2_d2b4_012e_dc9e, 0x3fe1_c522_fc1c_e059],
    [0x3fe2_e474_36e4_0268, 0x3fe1_bb4a_4046_ed29],
    [0x3fe2_f62a_9950_9546, 0x3fe1_b17c_67f2_bae3],
    [0x3fe3_07d7_334f_10be, 0x3fe1_a7b9_611a_7b96],
    [0x3fe3_197a_0fa7_fe6a, 0x3fe1_9e01_19e0_119e],
    [0x3fe3_2b13_3912_1d71, 0x3fe1_9453_808c_a29c],
    [0x3fe3_3ca2_ba32_8995, 0x3fe1_8ab0_8390_2bdb],
    [0x3fe3_4e28_9d9c_e1d3, 0x3fe1_8118_1181_1812],
    [0x3fe3_5fa4_edd3_6ea0, 0x3fe1_778a_191b_d684],
    [0x3fe3_7117_b547_47b6, 0x3fe1_6e06_8942_7379],
    [0x3fe3_8280_fe58_797f, 0x3fe1_648d_50fc_3201],
    [0x3fe3_93e0_d356_2a1a, 0x3fe1_5b1e_5f75_270d],
    [0x3fe3_a537_3e7e_bdfa, 0x3fe1_51b9_a3fd_d5c9],
    [0x3fe3_b684_49ff_fc23, 0x3fe1_485f_0e0a_cd3b],
    [0x3fe3_c7c7_fff7_3206, 0x3fe1_3f0e_8d34_4724],
    [0x3fe3_d902_6a71_56fb, 0x3fe1_35c8_1135_c811],
    [0x3fe3_ea33_936b_2f5c, 0x3fe1_2c8b_89ed_c0ac],
    [0x3fe3_fb5b_84d1_6f42, 0x3fe1_2358_e75d_3033],
    [0x3fe4_0c7a_4880_dce9, 0x3fe1_1a30_19a7_4826],
    [0x3fe4_1d8f_e846_72ae, 0x3fe1_1111_1111_1111],
    [0x3fe4_2e9c_6ddf_80bf, 0x3fe1_07fb_be01_1080],
    [0x3fe4_3f9f_e2f9_ce67, 0x3fe0_fef0_10fe_f011],
    [0x3fe4_509a_5133_bb0a, 0x3fe0_f5ed_fab3_25a2],
    [0x3fe4_618b_c21c_5ec2, 0x3fe0_ecf5_6be6_9c90],
    [0x3fe4_7274_3f33_aaad, 0x3fe0_e406_5582_6011],
    [0x3fe4_8353_d1ea_88df, 0x3fe0_db20_a88f_4696],
    [0x3fe4_942a_83a2_fc07, 0x3fe0_d244_5635_9e3a],
    [0x3fe4_a4f8_5db0_3ebb, 0x3fe0_c971_4fbc_da3b],
    [0x3fe4_b5bd_6956_e274, 0x3fe0_c0a7_868b_4171],
    [0x3fe4_c679_afcc_ee3a, 0x3fe0_b7e6_ec25_9dc8],
    [0x3fe4_d72d_3a39_fd00, 0x3fe0_af2f_722e_ecb5],
    [0x3fe4_e7d8_11b7_5bb1, 0x3fe0_a681_0a68_10a7],
    [0x3fe4_f87a_3f50_26e9, 0x3fe0_9ddb_a6af_8360],
    [0x3fe5_0913_cc01_686b, 0x3fe0_953f_3901_0954],
    [0x3fe5_19a4_c0ba_3446, 0x3fe0_8cab_b375_65e2],
    [0x3fe5_2a2d_265b_c5ab, 0x3fe0_8421_0842_1084],
    [0x3fe5_3aad_05b9_9b7d, 0x3fe0_7b9f_29b8_eae2],
    [0x3fe5_4b24_6799_9498, 0x3fe0_7326_0a47_f7c6],
    [0x3fe5_5b93_54b4_0bcd, 0x3fe0_6ab5_9c79_12fb],
    [0x3fe5_6bf9_d5b3_f399, 0x3fe0_624d_d2f1_a9fc],
    [0x3fe5_7c57_f336_f191, 0x3fe0_59ee_a072_7586],
    [0x3fe5_8cad_b5cd_7989, 0x3fe0_5197_f7d7_3404],
    [0x3fe5_9cfb_25fa_e87e, 0x3fe0_4949_cc16_64c5],
    [0x3fe5_ad40_4c35_9f2d, 0x3fe0_4104_1041_0410],
    [0x3fe5_bd7d_30e7_1c73, 0x3fe0_38c6_b782_47fc],
    [0x3fe5_cdb1_dc6c_1765, 0x3fe0_3091_b51f_5e1a],
    [0x3fe5_ddde_5714_9923, 0x3fe0_2864_fc77_29e9],
    [0x3fe5_ee02_a924_1675, 0x3fe0_2040_8102_0408],
    [0x3fe5_fe1e_dad1_8919, 0x3fe0_1824_3651_7a37],
    [0x3fe6_0e32_f447_88d9, 0x3fe0_1010_1010_1010],
    [0x3fe6_1e3e_fda4_6467, 0x3fe0_0804_0201_0080],
];
/// {log10(c), 1/c} by the top 8 mantissa bits.
const LOG10F_T: [[u64; 2]; 256] = [
    [0x0000_0000_0000_0000, 0x3ff0_0000_0000_0000],
    [0x3f5b_bd9e_9482_af09, 0x3fef_e01f_e01f_e020],
    [0x3f6b_afd4_7221_ed26, 0x3fef_c07f_01fc_07f0],
    [0x3f74_b995_63d2_a1bd, 0x3fef_a11c_aa01_fa12],
    [0x3f7b_9476_a4fc_d10f, 0x3fef_81f8_1f81_f820],
    [0x3f81_344d_aa2d_7553, 0x3fef_6310_aca0_dbb5],
    [0x3f84_9b08_5144_3684, 0x3fef_4465_9e4a_4271],
    [0x3f87_fe71_ccc4_e6b0, 0x3fef_25f6_4423_0ab5],
    [0x3f8b_5e90_8eb1_3790, 0x3fef_07c1_f07c_1f08],
    [0x3f8e_bb6a_f653_e2ee, 0x3fee_e9c7_f845_8e02],
    [0x3f91_0a83_a844_6c78, 0x3fee_cc07_b301_ecc0],
    [0x3f92_b5b5_ec02_09d3, 0x3fee_ae80_7aba_01eb],
    [0x3f94_5f4f_5acb_8be0, 0x3fee_9131_abf0_b767],
    [0x3f96_0753_003a_94ef, 0x3fee_741a_a597_50e4],
    [0x3f97_adc3_df3b_1ff8, 0x3fee_573a_c901_e574],
    [0x3f99_52a4_f22c_5ae9, 0x3fee_3a91_79dc_1a73],
    [0x3f9a_f5f9_2b00_e610, 0x3fee_1e1e_1e1e_1e1e],
    [0x3f9c_97c3_735e_7c0a, 0x3fee_01e0_1e01_e01e],
    [0x3f9e_3806_acbd_058f, 0x3fed_e5d6_e3f8_868a],
    [0x3f9f_d6c5_b085_1c4c, 0x3fed_ca01_dca0_1dca],
    [0x3fa0_ba01_a817_0000, 0x3fed_ae60_76b9_81db],
    [0x3fa1_87e1_2aad_8077, 0x3fed_92f2_231e_7f8a],
    [0x3fa2_5502_c0fc_314c, 0x3fed_77b6_54b8_2c34],
    [0x3fa3_2167_c82b_dcda, 0x3fed_5cac_8075_72b2],
    [0x3fa3_ed11_99a5_e425, 0x3fed_41d4_1d41_d41d],
    [0x3fa4_b801_8b21_ed4f, 0x3fed_272c_a3fc_5b1a],
    [0x3fa5_8238_eeb3_53da, 0x3fed_0cb5_8f6e_c074],
    [0x3fa6_4bb9_12d6_5c07, 0x3fec_f26e_5c44_bfc6],
    [0x3fa7_1483_427d_2a99, 0x3fec_d856_8903_9b0b],
    [0x3fa7_dc98_c51c_8242, 0x3fec_be6d_9601_cbe7],
    [0x3fa8_a3fa_deb8_47f4, 0x3fec_a4b3_055e_e191],
    [0x3fa9_6aaa_cfef_cf3c, 0x3fec_8b26_5afb_8a42],
    [0x3faa_30a9_d609_efea, 0x3fec_71c7_1c71_c71c],
    [0x3faa_f5f9_2b00_e610, 0x3fec_5894_d10d_4986],
    [0x3fab_ba9a_058d_fd84, 0x3fec_3f8f_01c3_f8f0],
    [0x3fac_7e8d_9935_09f9, 0x3fec_26b5_392e_a01c],
    [0x3fad_41d5_164f_acb4, 0x3fec_0e07_0381_c0e0],
    [0x3fae_0471_aa18_68f5, 0x3feb_f583_ee86_8d8b],
    [0x3fae_c664_7eb5_8808, 0x3feb_dd2b_8994_06f7],
    [0x3faf_87ae_bb43_ce06, 0x3feb_c4fd_6588_3e7b],
    [0x3fb0_2428_c1f0_8016, 0x3feb_acf9_14c1_bad0],
    [0x3fb0_8426_fcdb_1ee7, 0x3feb_951e_2b18_ff23],
    [0x3fb0_e3d2_9d81_165e, 0x3feb_7d6c_3dda_338b],
    [0x3fb1_432c_3191_7d08, 0x3feb_65e2_e3be_ee05],
    [0x3fb1_a234_4550_1816, 0x3feb_4e81_b4e8_1b4f],
    [0x3fb2_00eb_639a_3173, 0x3feb_3748_4ad8_06ce],
    [0x3fb2_5f52_15eb_594a, 0x3feb_2036_406c_80d9],
    [0x3fb2_bd68_e462_1371, 0x3feb_094b_31d9_22a4],
    [0x3fb3_1b30_55c4_7118, 0x3fea_f286_bca1_af28],
    [0x3fb3_78a8_ef84_971e, 0x3fea_dbe8_7f94_905e],
    [0x3fb3_d5d3_35c5_3179, 0x3fea_c570_1ac5_701b],
    [0x3fb4_32af_ab5d_d3ff, 0x3fea_af1d_2f87_ebfd],
    [0x3fb4_8f3e_d1df_48fb, 0x3fea_98ef_606a_63be],
    [0x3fb4_eb81_2997_cde4, 0x3fea_82e6_5130_e159],
    [0x3fb5_4777_3197_3e85, 0x3fea_6d01_a6d0_1a6d],
    [0x3fb5_a321_67b3_2f02, 0x3fea_5741_0768_8a4a],
    [0x3fb5_fe80_488a_f4fd, 0x3fea_41a4_1a41_a41a],
    [0x3fb6_5994_4f8b_a02d, 0x3fea_2c2a_87c5_1ca0],
    [0x3fb6_b45d_f6f3_e2c9, 0x3fea_16d3_f97a_4b02],
    [0x3fb7_0edd_b7d7_ea07, 0x3fea_01a0_1a01_a01a],
    [0x3fb7_6914_0a25_26fd, 0x3fe9_ec8e_9510_33d9],
    [0x3fb7_c301_64a6_0836, 0x3fe9_d79f_176b_682d],
    [0x3fb8_1ca6_3d05_a44a, 0x3fe9_c2d1_4ee4_a102],
    [0x3fb8_7603_07d3_55ab, 0x3fe9_ae24_ea55_10da],
    [0x3fb8_cf18_3886_480d, 0x3fe9_9999_9999_999a],
    [0x3fb9_27e6_4180_f790, 0x3fe9_852f_0d8e_c0ff],
    [0x3fb9_806d_9414_a209, 0x3fe9_70e4_f80c_b872],
    [0x3fb9_d8ae_a084_aa9c, 0x3fe9_5cbb_0be3_77ae],
    [0x3fba_30a9_d609_efea, 0x3fe9_48b0_fcd6_e9e0],
    [0x3fba_885f_a2d6_151e, 0x3fe9_34c6_7f9b_2ce6],
    [0x3fba_dfd0_7416_be07, 0x3fe9_20fb_49d0_e229],
    [0x3fbb_36fc_b5f8_be8a, 0x3fe9_0d4f_1201_90d5],
    [0x3fbb_8de4_d3ab_3d98, 0x3fe8_f9c1_8f9c_18fa],
    [0x3fbb_e489_3762_cbf7, 0x3fe8_e652_7af1_373f],
    [0x3fbc_3aea_4a5c_6eff, 0x3fe8_d301_8d30_18d3],
    [0x3fbc_9108_74e0_9f98, 0x3fe8_bfce_8062_ff3a],
    [0x3fbc_e6e4_1e46_3da5, 0x3fe8_acb9_0f6b_f3aa],
    [0x3fbd_3c7d_acf5_780b, 0x3fe8_99c0_f601_899c],
    [0x3fbd_91d5_866a_a99c, 0x3fe8_86e5_f0ab_b04a],
    [0x3fbd_e6ec_0f39_2b05, 0x3fe8_7427_bcc0_92b9],
    [0x3fbe_3bc1_ab0e_19fe, 0x3fe8_6186_1861_8618],
    [0x3fbe_9056_bcb3_15e8, 0x3fe8_4f00_c278_0614],
    [0x3fbe_e4ab_a610_f204, 0x3fe8_3c97_7ab2_bedd],
    [0x3fbf_38c0_c832_5d86, 0x3fe8_2a4a_0182_a4a0],
    [0x3fbf_8c96_8346_8191, 0x3fe8_1818_1818_1818],
    [0x3fbf_e02d_36a3_956d, 0x3fe8_0601_8060_1806],
    [0x3fc0_19c2_a064_b486, 0x3fe7_f405_fd01_7f40],
    [0x3fc0_434f_7fb1_f307, 0x3fe7_e225_515a_4f1d],
    [0x3fc0_6cbd_67a6_c3b6, 0x3fe7_d05f_417d_05f4],
    [0x3fc0_960c_8648_e406, 0x3fe7_beb3_922e_017c],
    [0x3fc0_bf3d_0937_c41c, 0x3fe7_ad22_08e0_ecc3],
    [0x3fc0_e84f_1dad_b526, 0x3fe7_9baa_6bb6_398b],
    [0x3fc1_1142_f081_1357, 0x3fe7_8a4c_8178_a4c8],
    [0x3fc1_3a18_ae25_6b99, 0x3fe7_7908_119a_c60d],
    [0x3fc1_62d0_82ac_9d10, 0x3fe7_67dc_e434_a9b1],
    [0x3fc1_8b6a_99c7_f679, 0x3fe7_56ca_c201_756d],
    [0x3fc1_b3e7_1ec9_4f7b, 0x3fe7_45d1_745d_1746],
    [0x3fc1_dc46_3ca4_1df8, 0x3fe7_34f0_c541_fe8d],
    [0x3fc2_0488_1dee_8777, 0x3fe7_2428_7f46_debc],
    [0x3fc2_2cac_ece2_6ead, 0x3fe7_1378_6d9c_7c09],
    [0x3fc2_54b4_d35e_7d3c, 0x3fe7_02e0_5c0b_8170],
    [0x3fc2_7c9f_fae7_29c1, 0x3fe6_f260_16f2_6017],
    [0x3fc2_a46e_8ca7_ba2a, 0x3fe6_e1f7_6b43_37c7],
    [0x3fc2_cc20_b173_4279, 0x3fe6_d1a6_2681_c861],
    [0x3fc2_f3b6_91c5_a001, 0x3fe6_c16c_16c1_6c17],
    [0x3fc3_1b30_55c4_7118, 0x3fe6_b149_0aa3_1a3d],
    [0x3fc3_428e_2540_096d, 0x3fe6_a13c_d153_7290],
    [0x3fc3_69d0_27b4_62f4, 0x3fe6_9147_3a88_d0c0],
    [0x3fc3_90f6_844a_0b83, 0x3fe6_8168_1681_6817],
    [0x3fc3_b801_61d7_0f33, 0x3fe6_719f_3601_671a],
    [0x3fc3_def0_e6df_df85, 0x3fe6_61ec_6a51_22f9],
    [0x3fc4_05c5_3998_3762, 0x3fe6_524f_853b_4aa3],
    [0x3fc4_2c7e_7fe3_fc02, 0x3fe6_42c8_590b_2164],
    [0x3fc4_531c_df58_1ac6, 0x3fe6_3356_b88a_c0de],
    [0x3fc4_79a0_7d3b_6411, 0x3fe6_23fa_7701_6240],
    [0x3fc4_a009_7e87_6329, 0x3fe6_14b3_6831_ae94],
    [0x3fc4_c658_07e9_3338, 0x3fe6_0581_6058_1606],
    [0x3fc4_ec8c_3dc2_5169, 0x3fe5_f664_3429_2dfc],
    [0x3fc5_12a6_4429_6c3d, 0x3fe5_e75b_b8d0_15e7],
    [0x3fc5_38a6_3eeb_3011, 0x3fe5_d867_c3ec_e2a5],
    [0x3fc5_5e8c_518b_10f8, 0x3fe5_c988_2b93_1057],
    [0x3fc5_8458_9f44_11db, 0x3fe5_babc_c647_fa91],
    [0x3fc5_aa0b_4b09_88fa, 0x3fe5_ac05_6b01_5ac0],
    [0x3fc5_cfa4_7787_e1d7, 0x3fe5_9d61_f123_ccaa],
    [0x3fc5_f524_4725_5c92, 0x3fe5_8ed2_3081_58ed],
    [0x3fc6_1a8a_dc02_cabd, 0x3fe5_8056_0158_0560],
    [0x3fc6_3fd8_57fc_49bb, 0x3fe5_71ed_3c50_6b3a],
    [0x3fc6_650c_dca9_faad, 0x3fe5_6397_ba7c_52e2],
    [0x3fc6_8a28_8b60_b7fc, 0x3fe5_5555_5555_5555],
    [0x3fc6_af2b_8532_c884, 0x3fe5_4725_e6bb_82fe],
    [0x3fc6_d415_eaf0_906b, 0x3fe5_3909_48f4_0feb],
    [0x3fc6_f8e7_dd29_3fb1, 0x3fe5_2aff_56a8_054b],
    [0x3fc7_1da1_7c2b_7e80, 0x3fe5_1d07_eae2_f815],
    [0x3fc7_4242_e806_1741, 0x3fe5_0f22_e111_c4c5],
    [0x3fc7_66cc_4088_9e85, 0x3fe5_0150_1501_5015],
    [0x3fc7_8b3d_a544_18c4, 0x3fe4_f38f_62dd_4c9b],
    [0x3fc7_af97_358b_9e04, 0x3fe4_e5e0_a72f_0539],
    [0x3fc7_d3d9_1074_fb64, 0x3fe4_d843_bedc_2c4c],
    [0x3fc7_f803_54d9_52a0, 0x3fe4_cab8_8725_af6e],
    [0x3fc8_1c16_2155_b785, 0x3fe4_bd3e_dda6_8fe1],
    [0x3fc8_4011_944b_cb75, 0x3fe4_afd6_a052_bf5b],
    [0x3fc8_63f5_cbe2_56ed, 0x3fe4_a27f_ad76_014a],
    [0x3fc8_87c2_e605_e119, 0x3fe4_9539_e3b2_d067],
    [0x3fc8_ab79_0069_458b, 0x3fe4_8805_2201_4880],
    [0x3fc8_cf18_3886_480d, 0x3fe4_7ae1_47ae_147b],
    [0x3fc8_f2a0_ab9e_2696, 0x3fe4_6dce_3459_6066],
    [0x3fc9_1612_76ba_2978, 0x3fe4_60cb_c7f5_cf9a],
    [0x3fc9_396d_b6ac_31bc, 0x3fe4_53d9_e2c7_76ca],
    [0x3fc9_5cb2_880f_45ba, 0x3fe4_46f8_6562_d9fb],
    [0x3fc9_7fe1_0748_1bfb, 0x3fe4_3a27_30ab_ee4d],
    [0x3fc9_a2f9_5085_a45c, 0x3fe4_2d66_25d5_1f87],
    [0x3fc9_c5fb_7fc1_8f86, 0x3fe4_20b5_265e_5951],
    [0x3fc9_e8e7_b0c0_d4be, 0x3fe4_1414_1414_1414],
    [0x3fca_0bbd_ff14_360e, 0x3fe4_0782_d10e_6566],
    [0x3fca_2e7e_8618_c2d2, 0x3fe3_fb01_3fb0_13fb],
    [0x3fca_5129_60f8_58ae, 0x3fe3_ee8f_42a5_af07],
    [0x3fca_73be_aaaa_22f4, 0x3fe3_e22c_bce4_a902],
    [0x3fca_963e_7df3_187c, 0x3fe3_d5d9_91aa_75c6],
    [0x3fca_b8a8_f566_77fc, 0x3fe3_c995_a47b_abe7],
    [0x3fca_dafe_2b66_42d9, 0x3fe3_bd60_d923_2955],
    [0x3fca_fd3e_3a23_b680, 0x3fe3_b13b_13b1_3b14],
    [0x3fcb_1f69_3b9f_c44f, 0x3fe3_a524_387a_c822],
    [0x3fcb_417f_49ab_8807, 0x3fe3_991c_2c18_7f63],
    [0x3fcb_6380_7de8_bcd7, 0x3fe3_8d22_d366_088e],
    [0x3fcb_856c_f1ca_3105, 0x3fe3_8138_1381_3814],
    [0x3fcb_a744_be94_3831, 0x3fe3_755b_d1c9_45ee],
    [0x3fcb_c907_fd5d_1c40, 0x3fe3_698d_f3de_0748],
    [0x3fcb_eab6_c70d_8cf3, 0x3fe3_5dce_5f9f_2af8],
    [0x3fcc_0c51_3461_0e26, 0x3fe3_521c_fb2b_78c1],
    [0x3fcc_2dd7_5de6_64cf, 0x3fe3_4679_ace0_1346],
    [0x3fcc_4f49_5c00_02a2, 0x3fe3_3ae4_5b57_bcb2],
    [0x3fcc_70a7_46e4_708a, 0x3fe3_2f5c_ed6a_1dfa],
    [0x3fcc_91f1_369e_b7ca, 0x3fe3_23e3_4a2b_10bf],
    [0x3fcc_b327_430e_c9f9, 0x3fe3_1877_58e9_ebb6],
    [0x3fcc_d449_83e9_e7bd, 0x3fe3_0d19_0130_d190],
    [0x3fcc_f558_10bb_0654, 0x3fe3_01c8_2ac4_0260],
    [0x3fcd_1653_00e3_33f7, 0x3fe2_f684_bda1_2f68],
    [0x3fcd_373a_6b99_fb0d, 0x3fe2_eb4e_a1fe_d14b],
    [0x3fcd_580e_67ed_c43d, 0x3fe2_e025_c04b_8097],
    [0x3fcd_78cf_0cc4_375d, 0x3fe2_d50a_012d_50a0],
    [0x3fcd_997c_70da_9b47, 0x3fe2_c9fb_4d81_2ca0],
    [0x3fcd_ba16_aac6_348e, 0x3fe2_bef9_8e5a_3711],
    [0x3fcd_da9d_d0f4_a329, 0x3fe2_b404_ad01_2b40],
    [0x3fcd_fb11_f9ac_3f03, 0x3fe2_a91c_92f3_c105],
    [0x3fce_1b73_3b0c_7381, 0x3fe2_9e41_29e4_129e],
    [0x3fce_3bc1_ab0e_19fe, 0x3fe2_9372_5bb8_04a5],
    [0x3fce_5bfd_5f83_d342, 0x3fe2_88b0_1288_b013],
    [0x3fce_7c26_6e1a_5ff2, 0x3fe2_7dfa_38a1_ce4d],
    [0x3fce_9c3c_ec58_f807, 0x3fe2_7350_b881_2735],
    [0x3fce_bc40_efa1_a142, 0x3fe2_68b3_7cd6_0127],
    [0x3fce_dc32_8d31_84af, 0x3fe2_5e22_7080_92f1],
    [0x3fce_fc11_da21_432b, 0x3fe2_539d_7e91_77b2],
    [0x3fcf_1bde_eb65_4901, 0x3fe2_4924_9249_2492],
    [0x3fcf_3b99_d5ce_208f, 0x3fe2_3eb7_9717_605b],
    [0x3fcf_5b42_ae08_c407, 0x3fe2_3456_789a_bcdf],
    [0x3fcf_7ad9_889e_ee47, 0x3fe2_2a01_22a0_122a],
    [0x3fcf_9a5e_79f7_6ac5, 0x3fe2_1fb7_8121_fb78],
    [0x3fcf_b9d1_9656_64a1, 0x3fe2_1579_8048_55e6],
    [0x3fcf_d932_f1dd_b4d6, 0x3fe2_0b47_0c67_c0d9],
    [0x3fcf_f882_a08d_2f89, 0x3fe2_0120_1201_2012],
    [0x3fd0_0be0_5b21_7844, 0x3fe1_f704_7dc1_1f70],
    [0x3fd0_1b76_a35d_d375, 0x3fe1_ecf4_3c7f_b84c],
    [0x3fd0_2b04_32c9_6ff0, 0x3fe1_e2ef_3b3f_b874],
    [0x3fd0_3a89_1321_a85c, 0x3fe1_d8f5_672e_4abd],
    [0x3fd0_4a05_4e13_9004, 0x3fe1_cf06_ada2_811d],
    [0x3fd0_5978_ed3c_170b, 0x3fe1_c522_fc1c_e059],
    [0x3fd0_68e3_fa28_2e3d, 0x3fe1_bb4a_4046_ed29],
    [0x3fd0_7846_7e54_ea75, 0x3fe1_b17c_67f2_bae3],
    [0x3fd0_87a0_832f_a7ac, 0x3fe1_a7b9_611a_7b96],
    [0x3fd0_96f2_1216_2b9f, 0x3fe1_9e01_19e0_119e],
    [0x3fd0_a63b_3456_c819, 0x3fe1_9453_808c_a29c],
    [0x3fd0_b57b_f330_7cde, 0x3fe1_8ab0_8390_2bdb],
    [0x3fd0_c4b4_57d3_193d, 0x3fe1_8118_1181_1812],
    [0x3fd0_d3e4_6b5f_5d3e, 0x3fe1_778a_191b_d684],
    [0x3fd0_e30c_36e7_1a7f, 0x3fe1_6e06_8942_7379],
    [0x3fd0_f22b_c36d_54b0, 0x3fe1_648d_50fc_3201],
    [0x3fd1_0143_19e6_61bd, 0x3fe1_5b1e_5f75_270d],
    [0x3fd1_1052_4338_0999, 0x3fe1_51b9_a3fd_d5c9],
    [0x3fd1_1f59_4839_a5bd, 0x3fe1_485f_0e0a_cd3b],
    [0x3fd1_2e58_31b4_404c, 0x3fe1_3f0e_8d34_4724],
    [0x3fd1_3d4f_0862_b2e1, 0x3fe1_35c8_1135_c811],
    [0x3fd1_4c3d_d4f1_c510, 0x3fe1_2c8b_89ed_c0ac],
    [0x3fd1_5b24_a000_4a92, 0x3fe1_2358_e75d_3033],
    [0x3fd1_6a03_721f_4120, 0x3fe1_1a30_19a7_4826],
    [0x3fd1_78da_53d1_ee01, 0x3fe1_1111_1111_1111],
    [0x3fd1_87a9_4d8d_fb46, 0x3fe1_07fb_be01_1080],
    [0x3fd1_9670_67bb_94b8, 0x3fe0_fef0_10fe_f011],
    [0x3fd1_a52f_aab5_8480, 0x3fe0_f5ed_fab3_25a2],
    [0x3fd1_b3e7_1ec9_4f7b, 0x3fe0_ecf5_6be6_9c90],
    [0x3fd1_c296_cc37_5143, 0x3fe0_e406_5582_6011],
    [0x3fd1_d13e_bb32_d7f9, 0x3fe0_db20_a88f_4696],
    [0x3fd1_dfde_f3e2_3fb6, 0x3fe0_d244_5635_9e3a],
    [0x3fd1_ee77_7e5f_0dc3, 0x3fe0_c971_4fbc_da3b],
    [0x3fd1_fd08_62b6_0b80, 0x3fe0_c0a7_868b_4171],
    [0x3fd2_0b91_a8e7_6105, 0x3fe0_b7e6_ec25_9dc8],
    [0x3fd2_1a13_58e6_af85, 0x3fe0_af2f_722e_ecb5],
    [0x3fd2_288d_7a9b_2b64, 0x3fe0_a681_0a68_10a7],
    [0x3fd2_3700_15df_b60d, 0x3fe0_9ddb_a6af_8360],
    [0x3fd2_456b_3282_f786, 0x3fe0_953f_3901_0954],
    [0x3fd2_53ce_d847_77be, 0x3fe0_8cab_b375_65e2],
    [0x3fd2_622b_0ee3_b79d, 0x3fe0_8421_0842_1084],
    [0x3fd2_707f_de02_49d4, 0x3fe0_7b9f_29b8_eae2],
    [0x3fd2_7ecd_4d41_eb67, 0x3fe0_7326_0a47_f7c6],
    [0x3fd2_8d13_6435_9c03, 0x3fe0_6ab5_9c79_12fb],
    [0x3fd2_9b52_2a64_b609, 0x3fe0_624d_d2f1_a9fc],
    [0x3fd2_a989_a74b_0665, 0x3fe0_59ee_a072_7586],
    [0x3fd2_b7b9_e258_e422, 0x3fe0_5197_f7d7_3404],
    [0x3fd2_c5e2_e2f3_47ca, 0x3fe0_4949_cc16_64c5],
    [0x3fd2_d404_b073_e27e, 0x3fe0_4104_1041_0410],
    [0x3fd2_e21f_5229_34e0, 0x3fe0_38c6_b782_47fc],
    [0x3fd2_f032_cf56_a5be, 0x3fe0_3091_b51f_5e1a],
    [0x3fd2_fe3f_2f34_987f, 0x3fe0_2864_fc77_29e9],
    [0x3fd3_0c44_78f0_835f, 0x3fe0_2040_8102_0408],
    [0x3fd3_1a42_b3ad_0570, 0x3fe0_1824_3651_7a37],
    [0x3fd3_2839_e681_fc62, 0x3fe0_1010_1010_1010],
    [0x3fd3_362a_187c_9a17, 0x3fe0_0804_0201_0080],
];
/// {1/c, log2(c)} by the top 6 mantissa bits (rounded).
const POWF_T1: [[u64; 2]; 33] = [
    [0x3ff0_0000_0000_0000, 0x0000_0000_0000_0000],
    [0x3fef_07c1_f000_0000, 0x3fa6_bad3_8119_a13a],
    [0x3fee_1e1e_1e00_0000, 0x3fb6_63f6_fc3a_678d],
    [0x3fed_41d4_1d00_0000, 0x3fc0_8c58_8e79_f8e9],
    [0x3fec_71c7_1c00_0000, 0x3fc5_c01a_3cde_7f74],
    [0x3feb_acf9_1500_0000, 0x3fca_cf5e_2c15_6d8f],
    [0x3fea_f286_bd00_0000, 0x3fcf_bc16_b67c_143b],
    [0x3fea_41a4_1a00_0000, 0x3fd2_4407_abf4_dc03],
    [0x3fe9_9999_9a00_0000, 0x3fd4_9a78_4a5b_c715],
    [0x3fe8_f9c1_9000_0000, 0x3fd6_e221_cc2b_b868],
    [0x3fe8_6186_1800_0000, 0x3fd9_1bba_8a90_6b7f],
    [0x3fe7_d05f_4100_0000, 0x3fdb_47eb_f91d_417c],
    [0x3fe7_45d1_7400_0000, 0x3fdd_6753_e1a4_3e85],
    [0x3fe6_c16c_1700_0000, 0x3fdf_7a85_67cd_1cbd],
    [0x3fe6_42c8_5900_0000, 0x3fe0_c105_00ed_4fee],
    [0x3fe5_c988_2c00_0000, 0x3fe1_bf31_1dae_fb44],
    [0x3fe5_5555_5500_0000, 0xbfda_8ff9_700f_b5e8],
    [0x3fe4_e5e0_a700_0000, 0xbfd8_a898_09ef_fdb0],
    [0x3fe4_7ae1_4800_0000, 0xbfd6_cb0f_69d7_1d60],
    [0x3fe4_1414_1400_0000, 0xbfd4_f6fb_b272_707b],
    [0x3fe3_b13b_1400_0000, 0xbfd3_2bfe_e4e2_42df],
    [0x3fe3_521c_fb00_0000, 0xbfd1_69c0_5294_31d6],
    [0x3fe2_f684_be00_0000, 0xbfcf_5fd8_aca1_915c],
    [0x3fe2_9e41_2a00_0000, 0xbfcb_fc67_a914_f425],
    [0x3fe2_4924_9200_0000, 0xbfc8_a898_07dd_1446],
    [0x3fe1_f704_7e00_0000, 0xbfc5_63dc_2c86_0081],
    [0x3fe1_a7b9_6100_0000, 0xbfc2_2dad_c196_353e],
    [0x3fe1_5b1e_5f00_0000, 0xbfbe_0b1a_df36_0338],
    [0x3fe1_1111_1100_0000, 0xbfb7_d604_955e_66d6],
    [0x3fe0_c971_5000_0000, 0xbfb1_bb32_abc5_a676],
    [0x3fe0_8421_0800_0000, 0xbfa7_7394_be4e_b523],
    [0x3fe0_4104_1000_0000, 0xbf97_43ee_6f09_edf1],
    [0x3fe0_0000_0000_0000, 0x0000_0000_0000_0000],
];
/// 2^(j/32), j = 0..31.
const POWF_T2: [u64; 32] = [
    0x3ff0_0000_0000_0000,
    0x3ff0_59b0_d315_8574,
    0x3ff0_b558_6cf9_890f,
    0x3ff1_1301_d012_5b51,
    0x3ff1_72b8_3c7d_517b,
    0x3ff1_d487_3168_b9aa,
    0x3ff2_387a_6e75_6238,
    0x3ff2_9e9d_f51f_dee1,
    0x3ff3_06fe_0a31_b715,
    0x3ff3_71a7_373a_a9cb,
    0x3ff3_dea6_4c12_3422,
    0x3ff4_4e08_6061_892d,
    0x3ff4_bfda_d536_2a27,
    0x3ff5_342b_569d_4f82,
    0x3ff5_ab07_dd48_5429,
    0x3ff6_247e_b03a_5585,
    0x3ff6_a09e_667f_3bcd,
    0x3ff7_1f75_e8ec_5f74,
    0x3ff7_a114_73eb_0187,
    0x3ff8_2589_994c_ce13,
    0x3ff8_ace5_422a_a0db,
    0x3ff9_3737_b0cd_c5e5,
    0x3ff9_c491_82a3_f090,
    0x3ffa_5503_b23e_255d,
    0x3ffa_e89f_995a_d3ad,
    0x3ffb_7f76_f2fb_5e47,
    0x3ffc_199b_dd85_529c,
    0x3ffc_b720_dcef_9069,
    0x3ffd_5818_dcfb_a487,
    0x3ffd_fc97_337b_9b5f,
    0x3ffe_a4af_a2a4_90da,
    0x3fff_5076_5b6e_4540,
];

// Double-precision versions of `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `exp`, `log`, `log10` and `pow`, which are the double functions the game imports. Their tables come from the x86_64 math library's constant data.
// `floor` and `ceil` match `f64::floor` and `f64::ceil` bit for bit. `fmod` matches `%` except for which NaN is returned when both operands are NaN (see [`fmod`]). All three are checked in the double-function tests.

const SIGN: u64 = 0x8000_0000_0000_0000;
const ONE: u64 = 0x3ff0_0000_0000_0000;
/// The x86 default NaN (`inf - inf`, `0/0`): negative, unlike the arm64 one.
const DNAN: f64 = d(0xfff8_0000_0000_0000);
/// `fffffffff8000000`: keeps the top 26 mantissa bits (Dekker split by masking).
const M27: u64 = 0xffff_ffff_f800_0000;
/// 2^27 + 1.
const SPLIT: f64 = d(0x41a0_0000_0200_0000);
const PIO2: f64 = d(0x3ff9_21fb_5444_2d18);
const PIO2_LO: f64 = d(0x3c91_a626_3314_5c07);
const PI_D: f64 = d(0x4009_21fb_5444_2d18);
const DBL_MIN: f64 = d(0x0010_0000_0000_0000);

fn and(x: f64, m: u64) -> f64 {
    f64::from_bits(x.to_bits() & m)
}
fn or(x: f64, m: u64) -> f64 {
    f64::from_bits(x.to_bits() | m)
}
fn quiet(x: f64) -> f64 {
    f64::from_bits(x.to_bits() | 0x0008_0000_0000_0000)
}
/// `subsd %xmm0, %xmm0`: a NaN comes back quieted, an infinity gives the default NaN.
// The subtraction of a value from itself is the point of this helper.
#[allow(clippy::eq_op)]
fn self_sub_d(x: f64) -> f64 {
    if x.is_nan() {
        quiet(x)
    } else if x.is_infinite() {
        DNAN
    } else {
        x - x
    }
}
/// `p = c[0]; p = p*t + c[i]` (mulsd then addsd, no FMA).
fn horner(c: &[u64], t: f64) -> f64 {
    let mut p = d(c[0]);
    for &k in &c[1..] {
        p = p * t + d(k);
    }
    p
}

/// The sin polynomial (the same blocks appear in cos and tan): x + x^3*S(x^2).
fn sin_poly(x: f64) -> f64 {
    let z = x * x;
    horner(&SIN_S, z) * (x * z) + x
}
/// 1 + z*(-0.5 + z*C(z)).
fn cos_poly(x: f64) -> f64 {
    let z = x * x;
    let p = horner(&COS_C, z) * z + d(0xbfe0_0000_0000_0000);
    p * z + 1.0
}

/// Cody-Waite in three pieces for |x| <= 0x412000013be57a3f (about 2^19 pi/2).
fn reduce_medium(x: f64) -> (f64, i32) {
    let k = (x * TWO_OVER_PI + d(0x4338_0000_0000_0000)) + d(0xc338_0000_0000_0000);
    let n = cvttsd2si32(k) & 3;
    let a = k * d(0xbff9_21fb_5444_0000) + x;
    let b = k * d(0x3d86_8c23_4c4c_0000);
    let c = k * d(0xbb29_8a2e_0370_7345);
    let y0 = a - b;
    let r = ((a - y0) - b) + c;
    (r + y0, n)
}

/// Payne-Hanek with a table of 2/pi pieces per exponent (rows of 45).
fn reduce_large(x: f64) -> (f64, i32) {
    let ex = ((x.to_bits() >> 52) & 0x7ff) as i32;
    let c = (ex * 0x97c).wrapping_add(0xffd9_d718_u32.cast_signed()) >> 16;
    let e = (c * 27 - ex + 0x420) >> 3;
    let xs = x * d(0x26f0_0000_0000_0000);
    let t = xs * SPLIT;
    let hi = t - (t - xs);
    let lo = xs - hi;
    let base = (e * 45 + c).wrap::<usize>();
    let tt = |i: usize| d(RED_T[base + i]);
    let a = lo * tt(0) + hi * tt(1);
    let b = lo * tt(1) + hi * tt(2);
    let kb = (a + b) + d(0x4338_0000_0000_0000);
    let n = (kb.to_bits() & 3) as i32;
    let k = kb + d(0xc338_0000_0000_0000);
    let s = (a - k) + b;
    let w7 = (tt(2) * lo + hi * tt(3)) + s;
    let w2 = (tt(3) * lo + hi * tt(4)) + w7;
    let w3 = (tt(4) * lo + hi * tt(5)) + w2;
    let w0 = (lo * tt(5) + hi * tt(6)) + w3;
    (w0 * PIO2, n)
}

/// Reduction shared by `_sin`/`_cos`/`_tan` for |x| >= pi/4; `Err` is the inf/NaN result.
fn reduce(x: f64, ax: u64) -> Result<(f64, i32), f64> {
    if ax <= 0x4120_0001_3be5_7a3f {
        Ok(reduce_medium(x))
    } else if ax >> 52 > 0x7fe {
        Err(self_sub_d(x))
    } else {
        Ok(reduce_large(x))
    }
}

pub fn sin(x: f64) -> f64 {
    let ax = x.to_bits() & !SIGN;
    if ax >> 52 == 0 {
        return x * d(0x3fef_ffff_ffff_ffff);
    }
    if ax <= 0x3e57_1374_4912_3ef6 {
        return x;
    }
    if ax < 0x3fe9_21fb_5444_2d18 {
        return sin_poly(x);
    }
    match reduce(x, ax) {
        Err(r) => r,
        Ok((y, 1)) => cos_poly(y),
        Ok((y, 2)) => -sin_poly(y),
        Ok((y, 3)) => -cos_poly(y),
        Ok((y, _)) => sin_poly(y),
    }
}

pub fn cos(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    let ax = x.to_bits() & !SIGN;
    if ax <= 0x3e46_a09e_667f_3bcc {
        return 1.0;
    }
    if ax < 0x3fe9_21fb_5444_2d18 {
        return cos_poly(x);
    }
    match reduce(x, ax) {
        Err(r) => r,
        Ok((y, 1)) => -sin_poly(y),
        Ok((y, 2)) => -cos_poly(y),
        Ok((y, 3)) => sin_poly(y),
        Ok((y, _)) => cos_poly(y),
    }
}

/// The ratio is computed with both polynomials in the two lanes of one xmm.
pub fn tan(x: f64) -> f64 {
    let ax = x.to_bits() & !SIGN;
    if ax >> 52 == 0 {
        return x * d(0x3fef_ffff_ffff_ffff);
    }
    if ax <= 0x3e52_50bf_e1b0_82f4 {
        return x;
    }
    if ax < 0x3fe9_21fb_5444_2d18 {
        return sin_poly(x) / cos_poly(x);
    }
    match reduce(x, ax) {
        Err(r) => r,
        Ok((y, n)) if n | 2 == 3 => -cos_poly(y) / sin_poly(y),
        Ok((y, _)) => sin_poly(y) / cos_poly(y),
    }
}

/// atan(y/x) as a sum of table angles (pi, pi/2, atan 1/2, 1/4, 1/8) kept in
/// two lanes {hi, lo}, plus a corrected quotient and an odd polynomial.
pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        // `addsd %xmm1, %xmm2`: the first NaN operand (y) wins, quieted.
        return if y.is_nan() { quiet(y) } else { quiet(x) };
    }
    let pair = |k: [u64; 2], sg: u64| [or(d(k[0]), sg), or(d(k[1]), sg)];
    let add = |a: [f64; 2], b: [f64; 2]| [a[0] + b[0], a[1] + b[1]];
    let mut sg = 0u64;
    let ay = y.abs();
    if y.to_bits() & SIGN != 0 {
        sg = SIGN;
    }
    let mut acc;
    let mut ax = x;
    if x.to_bits() & SIGN == 0 {
        acc = [f64::from_bits(sg), f64::from_bits(sg)];
    } else {
        acc = add(pair([0x4009_21fb_5444_0000, 0x3d96_8c23_4c4c_6629], sg), [f64::from_bits(sg); 2]);
        sg ^= SIGN;
        ax = x.abs();
    }
    if ax == ay {
        if ay != 0.0 {
            acc = add(acc, pair([0x3fe9_21fb_5444_0000, 0x3d76_8c23_4c4c_6629], sg));
        }
        return acc[0] + acc[1];
    }
    let (small, big);
    if ay > ax {
        acc = add(acc, pair([0x3ff9_21fb_5444_0000, 0x3d86_8c23_4c4c_6629], sg));
        sg ^= SIGN;
        small = ax;
        big = ay;
    } else {
        small = ay;
        big = ax;
    }
    let mut e1 = 0.0;
    let (mut num, mut den) = (small, big);
    let ex = ((big.to_bits() >> 52) & 0x7ff) as i32;
    let direct = if ((ex - 0x5ff).cast_unsigned()) > 0xffff_fc00 {
        false
    } else if ex <= 0x1ff {
        num = small * d(0x4ff0_0000_0000_0000);
        den = big * d(0x4ff0_0000_0000_0000);
        false
    } else if ((small.to_bits() >> 52) & 0x7ff) < 0x5fb {
        true
    } else {
        num = small * d(0x2ff0_0000_0000_0000);
        den = big * d(0x2ff0_0000_0000_0000);
        false
    };
    if !direct {
        // subtract atan(1/2), atan(1/4), atan(1/8) while num >= den/2^k.
        let steps: [(f64, [u64; 2]); 3] = [
            (0.5, [0x3fdd_ac67_0560_0000, 0x3d9b_b4f6_8adf_c88c]),
            (0.25, [0x3fcf_5b75_f92c_0000, 0x3d70_1bac_55b7_1e7c]),
            (0.125, [0x3fbf_d5ba_9aac_0000, 0x3d47_b6e3_2c89_798a]),
        ];
        for (h, k) in steps {
            if !(num < h * den) {
                let nn = num + den * -h;
                let nd = den + num * h;
                let lo = den - nd;
                e1 += num * h + lo;
                acc = add(acc, pair(k, sg));
                num = nn;
                den = nd;
            }
        }
    }
    let snum = or(num, sg);
    let ec = (((den.to_bits() >> 52) & 0x7ff) as i32).wrapping_sub(((snum.to_bits() >> 52) & 0x7ff) as i32);
    if ec.cast_unsigned() > 0x1e {
        if ec.cast_unsigned() >= 0x3d && acc[0] != 0.0 {
            return acc[0] + acc[1];
        }
        let q = snum / den * d(0x47f0_0000_0000_0000);
        if q == 0.0 {
            return acc[0] + acc[1];
        }
        let t = (d(0xbbf0_0000_0000_0000) * q + q) * d(0x37f0_0000_0000_0000);
        return (t + acc[0]) + acc[1];
    }
    let q = snum / den;
    let q2 = q * q;
    let den_hi = and(den, 0xffff_ffff_f800_0000);
    let den_lo = den - den_hi;
    let x10 = d(0xbfd5_5555_5555_548f) * q2;
    let p_full = x10 + 1.0;
    let q_hi = and(q, M27);
    let p_hi = and(p_full, M27);
    let mut r3 = snum - den_hi * q_hi;
    r3 -= den_lo * q_hi;
    r3 -= e1 * q;
    let q_lo = r3 / den;
    let p_lo = ((1.0 - p_hi) + x10) + d(0xbc40_27f9_f7e2_8f03);
    let hh = q_hi * p_hi;
    let t7 = q_hi * p_lo + p_hi * q_lo;
    let t2 = p_lo * q_lo + t7;
    let qk = q * d(0x3fb2_c93f_48b7_9173);
    let a = ((d(0xc000_bd56_e27c_9fd4) + q2) * q2 + d(0x3ffa_f261_ae15_12b6)) * q2;
    let b = ((d(0x3feb_594d_9778_7601) + q2) * q2 + d(0x3ff9_e459_e5bf_3b17)) * q2;
    let poly = (b * qk) * a;
    let s4 = acc[0] + hh;
    let err = (acc[0] - s4) + hh;
    let r = (((acc[1] + poly) + t2) + err) + s4;
    // Only reachable with an infinite operand: inf - inf inside gives the x86 default NaN.
    if r.is_nan() { DNAN } else { r }
}

/// For x > 2 in atan: pi/2 - atan(1/x).
fn atan_big(x: f64) -> f64 {
    if x >= d(0x4340_0000_0000_0000) {
        return DBL_MIN + PIO2;
    }
    let r = 1.0 / x;
    let z = r * r;
    let p = horner(&ATAN_PINF, z) * z * r + r;
    (PIO2_LO - p) + PIO2
}

/// `_atan` for x >= +0 (the negative half of `_atan` mirrors it exactly: same thresholds, C - x
/// where this does x + (-C), and the result negated).
fn atan_pos(x: f64) -> f64 {
    if x > 2.0 {
        atan_big(x)
    } else if x > d(0x3ffa_aaaa_aaaa_aaab) {
        horner(&ATAN_P5, x + d(0xbffd_5555_5546_1337))
    } else if x > 1.0 {
        if x <= d(0x3ff5_5555_5555_5555) {
            horner(&ATAN_P3, x + d(0xbff2_aaaa_aaaa_aa96))
        } else {
            horner(&ATAN_P4, x + d(0xbff8_0000_0000_0003))
        }
    } else if x > 0.5 {
        if x <= 0.75 {
            horner(&ATAN_P1, x + d(0xbfe4_0000_0000_0027))
        } else {
            horner(&ATAN_P2, x + d(0xbfec_0000_000f_4213))
        }
    } else if x > d(0x3e4d_12ed_0af1_a27f) {
        let z = x * x;
        horner(&ATAN_P0, z) * z * x + x
    } else if x >= DBL_MIN {
        x * (DBL_MIN + 1.0)
    } else if x == 0.0 {
        x
    } else {
        DBL_MIN * x + x
    }
}

pub fn atan(x: f64) -> f64 {
    if x.is_nan() {
        return quiet(x);
    }
    if x < 0.0 { -atan_pos(-x) } else { atan_pos(x) }
}

/// The compensated sqrt(1 - x) and 1/sqrt(1 - x) shared by asin (x > 0.5) and
/// acos (0.6 < x < 1): (`w_lo`, rs, `rs_lo`, s, e1, dd).
fn sqrt_one_minus(x: f64) -> [f64; 6] {
    let w = 1.0 - x;
    let sq = w.sqrt();
    let rs = 1.0 / sq;
    let s = w * rs;
    let rs_s = rs * SPLIT;
    let w_s = w * SPLIT;
    let rs_hi = (rs - rs_s) + rs_s;
    let w_hi = (w - w_s) + w_s;
    let rs_lo = rs - rs_hi;
    let w_lo = w - w_hi;
    let e1 = w_hi * rs_lo + (rs_hi * w_lo + (rs_hi * w_hi - s));
    let s_s = s * SPLIT;
    let s_hi = (s - s_s) + s_s;
    let s_lo = s - s_hi;
    let x5 = rs_hi * s_lo + (rs_hi * s_hi + -1.0);
    let x9 = s_hi * rs_lo + x5;
    let dd = s_lo * rs_lo + x9;
    [w_lo, rs, rs_lo, s, e1, dd]
}

/// Dekker product a*s with its error: (prod, err).
fn split_mul(a: f64, s: f64) -> (f64, f64) {
    let prod = a * s;
    let s_s = s * SPLIT;
    let a_s = SPLIT * a;
    let s_hi = (s - s_s) + s_s;
    let a_hi = (a - a_s) + a_s;
    let s_lo = s - s_hi;
    let a_lo = a - a_hi;
    let x0 = s_hi * a_lo + (s_hi * a_hi - prod);
    let x4 = a_hi * s_lo + x0;
    (prod, a_lo * s_lo + x4)
}

/// The lane computation after the split: returns (a, `a_lo`, s', e).
fn sqrt_poly(x: f64, p: f64, k: [u64; 3], k_lo: u64) -> (f64, f64, f64, f64) {
    let [w_lo, rs, rs_lo, s, e1, dd] = sqrt_one_minus(x);
    let h5 = -0.5 * s;
    let lo2 = d(k[0]) + x * p;
    let hi2 = e1 + w_lo * rs_lo;
    let lo10 = x * lo2 + d(k[1]);
    let hi10 = rs * hi2 + dd;
    let lo0 = x * lo10;
    let hi0 = h5 * hi10;
    let a = d(k[2]) + lo0;
    let sp = s + hi0;
    let e = hi2 + (hi0 + (s - sp));
    let a_lo = ((d(k[2]) - a) + lo0) + d(k_lo);
    (a, a_lo, sp, e)
}

/// asin for x > 0.5 (and NaN).
fn asin_hi(x: f64) -> f64 {
    if x.is_nan() {
        return quiet(x);
    }
    if x >= 1.0 {
        return if x == 1.0 { DBL_MIN + PIO2 } else { DNAN };
    }
    let p = horner(&ASIN_P1, x);
    let (a, a_lo, sp, e) =
        sqrt_poly(x, p, [0xbfb6_ca67_1473_57d8, 0x3fcb_77fd_afad_0fc7, 0xbff9_21fb_31e9_7d96], 0x3c9e_ab77_149a_d27c);
    let (prod, perr) = split_mul(a, sp);
    let t3 = (a_lo * sp + e * a) + perr;
    let h = prod + PIO2;
    ((((PIO2 - h) + prod) + t3) + PIO2_LO) + h
}

pub fn asin(x: f64) -> f64 {
    if x < -0.5 {
        return -asin_hi(-x);
    }
    if !(x <= 0.5) {
        return asin_hi(x);
    }
    let a = x.abs();
    if a <= d(0x3e57_1374_4912_3ef5) {
        return if a < DBL_MIN { x - x * x } else { x * (DBL_MIN + 1.0) };
    }
    let z = x * x;
    horner(&ASIN_P0, z) * z * x + x
}

/// acos for 0.4 < |x| <= 0.6.
fn acos_mid(x: f64) -> f64 {
    let z = x * x;
    let p = horner(&ACOS_P1, z) * z * x;
    let s1 = x + p;
    let h = PIO2 - s1;
    let t3 = (PIO2 - h) - s1;
    ((((s1 - x) - p) + t3) + PIO2_LO) + h
}

pub fn acos(x: f64) -> f64 {
    if x < d(0xbfd9_9999_9999_999a) {
        if x >= d(0xbfe3_3333_3333_3333) {
            return acos_mid(x);
        }
        if x <= -1.0 {
            return if x == -1.0 { DBL_MIN + PI_D } else { DNAN };
        }
        let p = horner(&ACOS_PNEG, x) * (1.0 + x).sqrt();
        let r0 = PI_D - p;
        return (((PI_D - r0) - p) + d(0x3ca1_a626_3314_5c07)) + r0;
    }
    if x.is_nan() {
        return quiet(x);
    }
    if x <= d(0x3fd9_9999_9999_999a) {
        if x.abs() <= d(0x3ca8_d313_198a_2e03) {
            return DBL_MIN + PIO2;
        }
        let z = x * x;
        return PIO2 - (horner(&ACOS_P0, z) * z * x + x);
    }
    if x <= d(0x3fe3_3333_3333_3333) {
        return acos_mid(x);
    }
    if x >= 1.0 {
        return if x == 1.0 { 0.0 } else { DNAN };
    }
    let p = horner(&ACOS_PPOS, x);
    let (a, a_lo, sp, e) =
        sqrt_poly(x, p, [0x3fb6_c609_ab6c_a660, 0xbfcb_77af_a2b1_6541, 0x3ff9_21fa_926d_2f24], 0x3c4b_4a23_d0ec_bb40);
    let (prod, perr) = split_mul(a, sp);
    ((a_lo * sp + e * a) + perr) + prod
}

/// 2048/ln2 steps of 16, a 128-entry table of 2^(j/128) {hi, lo}.
pub fn exp(x: f64) -> f64 {
    let hi = (x.to_bits() >> 32) as u32 & 0x7fff_ffff;
    let t = hi.wrapping_sub(0x3e10_0000);
    let overflow = |x: f64| x * d(0x7fe0_0000_0000_0000) * d(0x7fe0_0000_0000_0000);
    if t > 0x280_0000 {
        if (t.cast_signed()) < 0 {
            return x + 1.0;
        }
        if !(x <= 0.0) {
            return overflow(x);
        }
        return if x == f64::NEG_INFINITY { 0.0 } else { DBL_MIN * DBL_MIN };
    }
    let n = cvttsd2si32(x * d(0x40a7_1547_652b_82fd)) & -16;
    if n >= 0x20_0000 {
        return overflow(x);
    }
    let nf = f64::from(n);
    let r = (x - nf * d(0x3f36_2e42_fefa_0000)) - nf * d(0x3ccc_f79a_bc9e_3b3a);
    let j = ((n & 0x7f0) >> 4).wrap::<usize>();
    let p_lo = (d(EXP_K[0]) + r) * r + d(EXP_K[2]);
    let p_hi = (d(EXP_K[1]) + r) * r + d(EXP_K[3]);
    let mut v = (r + d(EXP_T[2 * j + 1])) * d(EXP_K[4]);
    v = v * p_lo * p_hi;
    let t0 = d(EXP_T[2 * j]);
    v = v * t0 + t0;
    let e = (n & 0xffff_f800_u32.cast_signed()) + 0x1f_f800;
    if e > 0 {
        v * f64::from_bits(u64::from(e.cast_unsigned()) << 41)
    } else {
        v * f64::from_bits(u64::from((e + 0x1f_f000).cast_unsigned()) << 41) * DBL_MIN
    }
}

/// Entry of `_log`/`_log10`: the special cases, else (x normalized, hi word adjusted).
fn log_entry(x: f64) -> Result<(f64, u32), f64> {
    let hi = (x.to_bits() >> 32) as u32;
    if hi.wrapping_sub(0x10_0000) < 0x7fe0_0000 {
        return Ok((x, hi));
    }
    if x.is_nan() {
        return Err(quiet(x));
    }
    if x == 0.0 {
        return Err(f64::NEG_INFINITY);
    }
    if x < 0.0 {
        return Err(DNAN);
    }
    if (hi.wrapping_sub(0x10_0000).cast_signed()) >= 0 {
        return Err(x);
    }
    let xv = or(x, ONE) - 1.0;
    Ok((xv, ((xv.to_bits() >> 32) as u32).wrapping_add(0xc020_0000)))
}

/// Common reduction of `_log`/`_log10`/`_pow`: table byte offset, exponent and mantissa.
fn log_reduce(xv: f64, hi: u32) -> (usize, i32, f64) {
    let off = (((hi & 0xf_ffff) + 0x1000) & 0x1f_e000) >> 9;
    let k = (hi.wrapping_add(0xc018_1000).cast_signed()) >> 20;
    let m = f64::from_bits((xv.to_bits() & 0x000f_ffff_ffff_ffff) | ONE);
    ((off >> 4) as usize, k, m)
}

/// The two-lane polynomial of `_log`/`_log10` (`base-0x30..base`).
fn log_poly(k: &[u64; 6], r: f64, rf: f64) -> f64 {
    let p_lo = (d(k[0]) + r) * r + d(k[2]);
    let p_hi = (d(k[1]) + r) * r + d(k[3]);
    let q_lo = (d(k[4]) + r) * rf;
    let q_hi = d(k[5]) * rf;
    (p_lo * q_lo) * (p_hi * q_hi)
}

pub fn log(x: f64) -> f64 {
    let (xv, hi) = match log_entry(x) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (j, k, m) = log_reduce(xv, hi);
    let e0 = LOG_T[2 * j];
    let c = f64::from_bits((e0 & 0xffff_ffff) << 32);
    let thi = f64::from_bits(e0 & 0xffff_ffff_0000_0000);
    let tlo = d(LOG_T[2 * j + 1]);
    let r = m * c - 1.0;
    let m_hi = and(m, M27);
    let lo = m - m_hi;
    let rlo = lo * c + (m_hi * c - (r + 1.0));
    let rf = r + rlo;
    let poly = log_poly(&LOG_K, r, rf);
    if k != 0 {
        let kf = f64::from(k);
        let x0 = d(0x3e5d_f473_de6a_f279) * kf + tlo;
        let x1 = kf * d(0x3fe6_2e42_f000_0000) + thi;
        ((x0 + poly) + rf) + x1
    } else {
        ((rlo + tlo) + poly) + (r + thi)
    }
}

pub fn log10(x: f64) -> f64 {
    let (xv, hi) = match log_entry(x) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let (j, k, m) = log_reduce(xv, hi);
    let c = d(LOG10_T[2 * j]);
    let l = d(LOG10_T[2 * j + 1]);
    let r = m * c - 1.0;
    let m_hi = and(m, M27);
    let c_hi = and(c, M27);
    let lo = m - m_hi;
    let c_lo = c - c_hi;
    let x7 = m_hi * c_hi - (r + 1.0);
    let rlo = ((lo * c_lo + x7) + c_hi * lo) + m_hi * c_lo;
    let rf = r + rlo;
    let poly = log_poly(&LOG10_K, r, rf);
    if k != 0 {
        let kf = f64::from(k);
        let l_hi = and(l, M27);
        let x2 = (l - l_hi) + poly;
        let x6 = (rf * d(0x3fdb_cb7b_1526_e50e) + d(0x3e03_ef3f_de62_3e25) * kf) + x2;
        x6 + (kf * d(0x3fd3_4413_5000_0000) + l_hi)
    } else {
        let rf_hi = and(rf, M27);
        let x0 = rlo + (r - rf_hi);
        let x1 = d(0x3fdb_cb7b_1800_0000) * rf_hi;
        let x7 = x1 + l;
        let x3 = x1 - (x7 - l);
        (((x0 * d(0x3fdb_cb7b_1526_e50e) + x3) + rf_hi * d(0xbe26_c8d7_8e6a_caa4)) + poly) + x7
    }
}

/// Computes 2 raised to p/128, where p is y times 128 times log2(x), given as a high and a low
/// part.
/// The sign bits are passed in `rsi`.
fn pow_exp(p: f64, pl: f64, rsi: u64) -> f64 {
    if p > d(0x4100_0400_0000_0000) {
        return or(0.0, rsi | 0x7fe0_0000_0000_0001) * d(0x7fe0_0000_0000_0001);
    }
    if !(p >= d(0xc100_cc00_0000_0000)) {
        return or(0.0, rsi | 0x0010_0000_0000_0001) * d(0x0010_0000_0000_0001);
    }
    let n = cvttsd2si32(p).wrapping_add((p.to_bits().cast_signed() >> 63) as i32);
    let f = p - f64::from(n);
    let j = (n & 0x7f).wrap::<usize>();
    let t0 = POW_ET[2 * j];
    let g = (pl - d(POW_ET[2 * j + 1])) + f;
    let ek = |off: usize| d(POW_EK[(0x28 - off) / 8]);
    let mut q = ek(0x28) * f + ek(0x20);
    q = q * f + ek(0x18);
    q = q * f + ek(0x10);
    q = q * g + ek(0x08);
    let v = g * q;
    let e = n >> 7;
    let a = e - (e >> 1);
    let t = f64::from_bits(t0.wrapping_add(u64::from(a.cast_unsigned()) << 52) | rsi);
    let s2 = f64::from_bits((u64::from((e >> 1).cast_unsigned()) << 52).wrapping_add(ONE));
    s2 * (v * t + t)
}

/// Handles a positive normal x (or a normalized one), where `hi` is the high word of its adjusted
/// value.
fn pow_main(x: f64, hi: u32, y: f64, rsi: u64) -> f64 {
    let (j, k, m);
    if hi.trailing_zeros() >= 20 {
        if x.to_bits().trunc::<u32>() == 0 {
            let k = ((hi.cast_signed()) >> 20) - 0x3ff;
            if k == 0 {
                return or(0.0, rsi | ONE);
            }
            let y128 = y * 128.0;
            let kf = f64::from(k);
            let ph = kf * y128;
            let yh = and(y128, 0xffff_ffff_ffe0_0000);
            let yl = y128 - yh;
            let pl = yl * kf + (yh * kf - ph);
            return pow_exp(ph, pl, rsi);
        }
        k = (hi.wrapping_add(0xc018_1000).cast_signed()) >> 20;
        m = f64::from_bits((x.to_bits() & 0x000f_ffff_ffff_ffff) | ONE);
        j = 0;
    } else {
        (j, k, m) = log_reduce(x, hi);
    }
    let kk = |off: usize| d(POW_K[(0x58 - off) / 8]);
    let e0 = POW_T[2 * j];
    let c = f64::from_bits((e0 & 0xffff_ffff) << 32);
    let mc = m * c;
    let r = mc - 1.0;
    let mh = and(m, 0xffff_ffff_ffe0_0000);
    let ml = m - mh;
    let rerr = ml * c + (mh * c - mc);
    let mut p4 = kk(0x58) * r;
    let r2 = r * r;
    p4 = (p4 + kk(0x50)) * r;
    p4 = (p4 + kk(0x48)) * r;
    let r4 = r2 * r2;
    p4 = (p4 + kk(0x40)) * r;
    p4 += kk(0x38);
    let x2 = r4 * p4;
    let rh = and(r, M27);
    let rl = r - rh;
    // s = r*K30 + K20 with its error
    let k30 = kk(0x30);
    let k30h = and(k30, M27);
    let s = r * k30 + kk(0x20);
    let x11 = (kk(0x20) - s) + rh * k30h;
    let x12 = k30 * rerr + kk(0x18);
    let k30l = k30 - k30h;
    let x10 = k30h * rl + x11;
    let x11b = (r * kk(0x28) + x12) + k30l * rl;
    let serr = (k30l * rh + x10) + x11b;
    // t = r*s + K10 with its error
    let t = r * s + kk(0x10);
    let sh = and(s, M27);
    let x13 = (kk(0x10) - t) + rh * sh;
    let x14 = s * rerr + kk(0x08);
    let sl = s - sh;
    let x12 = sh * rl + x13;
    let x13b = (r * serr + x14) + sl * rl;
    let terr = (sl * rh + x12) + x13b;
    // u = r*t with its error
    let u = r * t;
    let th = and(t, M27);
    let x11 = rh * th - u;
    let tl = t - th;
    let x9 = th * rl + x11;
    let x0 = ((rerr * t + r * terr) + rl * tl) + (rh * tl + x9);
    // log2(x)*... in {hi, lo}
    let lc_lo = d(POW_T[2 * j + 1]);
    let kf = f64::from(k);
    let hi_ = and(((x2 + u) + lc_lo) + kf, 0xffff_ffff_ffff_fffe);
    let x2b = x2 + (u + (lc_lo + (kf - hi_)));
    let lo = (f64::from_bits(e0 & 0xffff_ffff_0000_0000) + x2b) + x0;
    // times y*128
    let y128 = y * 128.0;
    let ph = y128 * hi_;
    let x7 = lo * y128;
    let yh = and(y128, M27);
    let hh = and(hi_, M27);
    let x3 = yh * hh - ph;
    let yl = y128 - yh;
    let hl = hi_ - hh;
    let x2c = (yh * hl + x3) + hh * yl;
    let pl = (yl * hl + x7) + x2c;
    pow_exp(ph, pl, rsi)
}

/// The remainder is exact, so `%` gives the same bits. However, with two NaN operands the x86 code
/// returns the first one quieted, whereas arm64 prefers a signaling NaN.
pub fn fmod(x: f64, y: f64) -> f64 {
    if x.is_nan() {
        quiet(x)
    } else if y.is_nan() {
        quiet(y)
    } else {
        x % y
    }
}

pub fn pow(x: f64, y: f64) -> f64 {
    let hx = (x.to_bits() >> 32) as u32;
    let hy = (y.to_bits() >> 32) as u32;
    if hx.wrapping_sub(0x10_0000) < 0x7fe0_0000 && (hy & 0x7fff_ffff).wrapping_sub(0x3be0_0000) <= 0x810_0000 {
        return pow_main(x, hx, y, 0);
    }
    if x.is_nan() {
        return if y == 0.0 { 1.0 } else { quiet(x) };
    }
    if x == 1.0 {
        return x;
    }
    if y.is_nan() {
        return quiet(y);
    }
    if y == 1.0 {
        return x;
    }
    if y == 0.0 {
        return 1.0;
    }
    let ay = y.abs();
    let ax = x.abs();
    if ay == f64::INFINITY {
        return if ax == 1.0 {
            1.0
        } else if ax > 1.0 {
            if y < 0.0 { 0.0 } else { f64::INFINITY }
        } else if y > 0.0 {
            0.0
        } else {
            f64::INFINITY
        };
    }
    // Integer test of y: bit 31 = odd, bits 0..30 = fraction (the lowest bit is dropped).
    let ey = (((hy >> 20) & 0x7ff).cast_signed()) - 0x3ff;
    let edi: u32 = if ey < 0 {
        0x7fff_ffff
    } else if ey > 52 {
        0
    } else {
        let v = (ay.to_bits() | ONE) << (ey + 11);
        ((v >> 32) as u32) | ((v.trunc::<u32>()) >> 1)
    };
    if ax == f64::INFINITY || x == 0.0 {
        let r = if edi == 0x8000_0000 { x } else { ax };
        return if y > 0.0 { r } else { 1.0 / r };
    }
    let mut rsi = 0u64;
    let mut xx = x;
    let mut eax = hx;
    if !(x > 0.0) {
        if edi & 0x7fff_ffff != 0 {
            return DNAN;
        }
        rsi = u64::from(edi) << 32;
        eax = hx & 0x7fff_ffff;
        xx = ax;
    }
    let one = or(0.0, rsi | ONE);
    let tiny = or(0.0, rsi | 0x0010_0000_0000_0001);
    let over = || or(0.0, rsi | 0x7fe0_0000_0000_0001) * d(0x7fe0_0000_0000_0001);
    let under = || or(0.0, rsi | 0x0010_0000_0000_0001) * d(0x0010_0000_0000_0001);
    if ay > d(0x43f0_0000_0000_0000) {
        return if ax == 1.0 {
            one
        } else if (ax > 1.0) == (y >= 0.0) {
            over()
        } else {
            under()
        };
    }
    if ay < d(0x3be0_0000_0000_0000) {
        return if ax == 1.0 {
            one
        } else if (ax > 1.0) == (y >= 0.0) {
            one + tiny
        } else {
            one - tiny
        };
    }
    if eax >= 0x10_0000 {
        return pow_main(xx, eax, y, rsi);
    }
    let xv = or(xx, ONE) - 1.0;
    pow_main(xv, ((xv.to_bits() >> 32) as u32).wrapping_add(0xc020_0000), y, rsi)
}

const ATAN_P0: [u64; 12] = [
    0x3f84a9f5c4724056,
    0xbf9c0eb85f543412,
    0x3fa56cdb5d887934,
    0xbfaa38cf590469ec,
    0x3fadfe7b9674ae37,
    0xbfb10f31279ec05d,
    0x3fb3b113f18ac049,
    0xbfb745cf51795b21,
    0x3fbc71c7096c2725,
    0xbfc2492492179ca3,
    0x3fc99999999918d8,
    0xbfd555555555551b,
];
const ATAN_P1: [u64; 13] = [
    0x3f710f3e20f6a2e2,
    0xbf8d88d31abc3ae5,
    0x3f8950e69dcdd967,
    0x3f7ff3b7c531aa4a,
    0xbfa09bc0ab7f914c,
    0x3fa094966be2b531,
    0x3f8a759263f377f2,
    0xbfb519e110f61b54,
    0x3fba1247ca5d9475,
    0x3f95d0b7e9e69054,
    0xbfd4af2b78215a1b,
    0x3fe702e05c0b8155,
    0x3fe1e00babdefed0,
];
const ATAN_P2: [u64; 12] = [
    0x3f1ca7cde5de9bd7,
    0xbf7265ef51b17db7,
    0x3f8152311b180e6c,
    0xbf7ac1645739e676,
    0xbf791f7e2a7a338f,
    0x3f9c90e92ac8d86c,
    0xbfa63b543effa4ef,
    0x3f959bc93f81895a,
    0x3fb41b15e5e8dcd0,
    0xbfd1f6a8499714a2,
    0x3fe21fb781196ac3,
    0x3fe700a7c580ea7e,
];
const ATAN_P3: [u64; 13] = [
    0xbf3883d8959134b3,
    0x3f4a89224ff69018,
    0xbf50120e602f6336,
    0x3f2cbd49da316282,
    0x3f62fcdacdd6e5b5,
    0xbf7c0b993a09ce31,
    0x3f873a9328786665,
    0xbf82b01fc60cc37a,
    0xbf8bc317394714b7,
    0x3fb3fd2b9f586a67,
    0xbfcac97826d58470,
    0x3fdb1b1b1b1b1b3d,
    0x3feb96e5a78c5c40,
];
const ATAN_P4: [u64; 12] = [
    0x3f00280537f097f3,
    0x3f1b4e30d1ba3819,
    0xbf3e4eef429eb680,
    0x3f525bad4d85cbe1,
    0xbf5f4ac1342182d2,
    0x3f5dfaa5e77b7375,
    0x3f613a254d6e5b7c,
    0xbf9135a0938ec462,
    0x3fac963c83985742,
    0xbfc22d719c06115e,
    0x3fd3b13b13b13b0c,
    0x3fef730bd281f69d,
];
const ATAN_P5: [u64; 11] = [
    0x3f100b6a460ac05d,
    0xbf23045b70e93129,
    0x3f310f884eac0e0a,
    0xbf32b9ad13db35a8,
    0xbf33182219e21362,
    0x3f68cb82a74e0699,
    0xbf8881ec3d15241f,
    0x3fa2b090aad5f9dc,
    0xbfb8ad3c44f10dc3,
    0x3fcd59ae78c11c49,
    0x3ff124a85750fb5c,
];
const ATAN_PINF: [u64; 11] = [
    0xbf883dafda7bd3fd,
    0x3fa007733e06ceb3,
    0xbfa81d33e401836d,
    0x3fad78252fa69c1c,
    0xbfb104146b1a1ae8,
    0x3fb3afd7a0e6eb75,
    0xbfb745b7f2d72663,
    0x3fbc71c5edfed480,
    0xbfc249248e1422e3,
    0x3fc999999989ebca,
    0xbfd5555555554a51,
];
const ASIN_P0: [u64; 12] = [
    0x3fa036813a32683d,
    0xbf903e23c29bea05,
    0x3f93c1e11fadf3bf,
    0x3f7b18a981ad46e5,
    0x3f88e14135547bb9,
    0x3f8c71986b9cc17e,
    0x3f91c6a65f51a9f2,
    0x3f96e8a0f27f87e2,
    0x3f9f1c72b02273fd,
    0x3fa6db6db469a3ec,
    0x3fb3333333367712,
    0x3fc55555555553d1,
];
const ASIN_P1: [u64; 10] = [
    0xbee96a54345fba36,
    0x3f21237515adbe1a,
    0xbf45f673b87be906,
    0x3f61f355490991e8,
    0xbf7551cf57cf534b,
    0x3f840b1e002b9fed,
    0xbf900d00dbcdcd24,
    0x3f978a41eaa0a83e,
    0xbfa0fe896e15227b,
    0x3fa9f0e3d3944f91,
];
const ACOS_P0: [u64; 10] = [
    0x3f93fb59550c32c6,
    0x3f73247de513273f,
    0x3f8a2bb96b7a9a27,
    0x3f8c3b748342976e,
    0x3f91c951a069c364,
    0x3f96e8769bc3cc51,
    0x3f9f1c7452fc3c22,
    0x3fa6db6daf9e68cc,
    0x3fb33333333dd551,
    0x3fc5555555554f7d,
];
const ACOS_P1: [u64; 12] = [
    0x3fc6ed2e902f3321,
    0xbfd7cc5c41dc4d17,
    0x3fda96b55af07319,
    0xbfd0b2b89e9a0155,
    0x3fc11ada9fdcafee,
    0xbf99903713a9edb1,
    0x3f9ae64e0ba95f92,
    0x3f95694f21873452,
    0x3f9f487f82c10e4c,
    0x3fa6d9be2b774268,
    0x3fb3333d167d72ac,
    0x3fc555553b0bf834,
];
const ACOS_PNEG: [u64; 12] = [
    0x3ef183f42cd7c67d,
    0x3f278bbe82eecf3a,
    0x3f4e0176f0fe6d68,
    0x3f685a242113be25,
    0x3f7cbd21c17d0ac6,
    0x3f8afb184a1c7e2e,
    0x3f95d8d8a7514918,
    0x3fa09656752cdb57,
    0x3fa9cd5bdbcf0e69,
    0x3fb6c6531de3c9a2,
    0x3fcb77b5441ad6c0,
    0x3ff921fa9ef1a025,
];
const ACOS_PPOS: [u64; 9] = [
    0xbef0b930081a7021,
    0x3f26afe1a4c8d680,
    0xbf4d29684a4dbb2e,
    0x3f67db25aac9ff95,
    0xbf7c59eacc8789cf,
    0x3f8ac501bff82c7f,
    0xbf95c3d9c3b1d6a7,
    0x3fa09088dea5a941,
    0xbfa9cb1ed2332914,
];
const SIN_S: [u64; 6] = [
    0x3de5d8fd1fd19ccd,
    0xbe5ae5e5a9291f5d,
    0x3ec71de3567d48a1,
    0xbf2a01a019bfdf03,
    0x3f8111111110f7d0,
    0xbfc5555555555548,
];
const COS_C: [u64; 6] = [
    0xbda8fa49a0861a9b,
    0x3e21ee9d7b4e3f05,
    0xbe927e4f7eac4bc6,
    0x3efa01a019c844f5,
    0xbf56c16c16c14f91,
    0x3fa555555555554b,
];
const RED_T: [u64; 179] = [
    0x0000000000000000,
    0x58e45f3070000000,
    0xd731b1bbe8000000,
    0xd586b01ec8000000,
    0x53d5f47d50000000,
    0xd226447e48000000,
    0xd063ad4ce0000000,
    0x4ece21c820000000,
    0x4cffe51640000000,
    0xcb55085110000000,
    0x499586dca0000000,
    0xc80c8e2df0000000,
    0x465374b800000000,
    0x449924bbb0000000,
    0xc2ff62e6e0000000,
    0x413cfe1df0000000,
    0xbf938d3b58000000,
    0xbdd63045e0000000,
    0x3c01afa980000000,
    0xba744bb7b0000000,
    0xb8b6638fe0000000,
    0x371ad17e00000000,
    0xb57bec66e0000000,
    0xb3c4e33e58000000,
    0x3209cfa4e0000000,
    0x30608bf178000000,
    0xae8036be40000000,
    0x2d08ffc4c0000000,
    0xaac0fd3000000000,
    0xa99fc04340000000,
    0xa7edce94c0000000,
    0x2624da3ee0000000,
    0xa4864c0980000000,
    0xa2eb069ec8000000,
    0xa121617380000000,
    0x9f632c3400000000,
    0x9db5d28ae0000000,
    0x1c1eeb1fb0000000,
    0x9a3a0e8500000000,
    0x18ce839cf8000000,
    0x171e294a48000000,
    0x156d4d7f68000000,
    0x13bfb11f90000000,
    0x920517bd50000000,
    0x1009_8238_0000_0000,
    0x0000000000000000,
    0x58e45f3000000000,
    0x578b727240000000,
    0xd60f56b020000000,
    0x5443abe900000000,
    0xd2a5964480000000,
    0x50eb6c52b0000000,
    0x4f393c4390000000,
    0x4d507f9480000000,
    0xcbe38a8428000000,
    0xca10ea7920000000,
    0xc86b7238c0000000,
    0x46d09374b8000000,
    0x449924c000000000,
    0xc3715f62e8000000,
    0x41b21cfe20000000,
    0xc000a71a70000000,
    0xbe6acb1820000000,
    0xbcb77dca08000000,
    0xbb068a25d8000000,
    0xb95ec598e0000000,
    0xb7afb29740000000,
    0xb5e037d8d0000000,
    0x3431d63980000000,
    0x328a99cfa0000000,
    0x30e3908bf0000000,
    0x2f277bf250000000,
    0x2d4d8ffc80000000,
    0xabda000880000000,
    0x2a16603fc0000000,
    0xa86a1dce90000000,
    0xa6c2fac970000000,
    0xa4e2593040000000,
    0x2369e4f960000000,
    0x21a36e9e90000000,
    0x9ffc099620000000,
    0x1e57fa8b60000000,
    0x9ca5b08a70000000,
    0x9ab41a0e80000000,
    0x99130be300000000,
    0x979821d6b8000000,
    0x15e25d4d80000000,
    0x9412813b80000000,
    0x925ca8be00000000,
    0x10d580cc10000000,
    0x0000000000000000,
    0x58e4600000000000,
    0xd819f246c0000000,
    0xd67bbead60000000,
    0xd48ec54100000000,
    0xd32c159648000000,
    0x517c0db628000000,
    0x4fb5993c40000000,
    0x4e0c820ff0000000,
    0x4c5458eaf0000000,
    0x4abebbc560000000,
    0x48fb7246e0000000,
    0x474d2126f0000000,
    0xc5aa3ff370000000,
    0x43f2eea0a0000000,
    0xc24736f180000000,
    0xc07e214e40000000,
    0x3ee62534e8000000,
    0xbcf177dc80000000,
    0xbb80568a28000000,
    0x39d1213a68000000,
    0xb80c7eca60000000,
    0x3657df9040000000,
    0x34ccc8eb20000000,
    0xb319f2b318000000,
    0xb126c6f780000000,
    0x2fbf8bbdf8000000,
    0x2df283b200000000,
    0xac1da00080000000,
    0xaa7fa67f00000000,
    0xa8b0d0ee80000000,
    0x2726b414e0000000,
    0xa587049650000000,
    0x23dfb3c9f0000000,
    0x2226136ea0000000,
    0xa067381320000000,
    0x9ed8680578000000,
    0x1d2aea4f78000000,
    0x9b738141a0000000,
    0x99ad098600000000,
    0x181ce7de28000000,
    0x1654a4baa0000000,
    0x94b404a050000000,
    0x12f1f8d5d0000000,
    0x1120ac0680000000,
    0x0000000000000000,
    0x58e8000000000000,
    0xd8bd067c90000000,
    0xd6fb1bbeb0000000,
    0x5544fe13b0000000,
    0xd3a05c1598000000,
    0x51ebb81b70000000,
    0xd03d6a66c0000000,
    0xce8de37df0000000,
    0xcc7ae9c400000000,
    0xcb34214438000000,
    0xc984f246e0000000,
    0x47db8e9090000000,
    0x462ba5c010000000,
    0xc47b6d1160000000,
    0x42a3a32440000000,
    0xc1080f10a0000000,
    0xbf6c69dac8000000,
    0xbdb8c11780000000,
    0x3c01afa978000000,
    0xba512edec8000000,
    0x38a338e050000000,
    0xb6f4ba0818000000,
    0xb54f633718000000,
    0x3398e60d50000000,
    0xb1e8c16c70000000,
    0x30117e2f00000000,
    0xae8036be28000000,
    0x2cbff89800000000,
    0xaac0fd3400000000,
    0x292fde5e00000000,
    0x27b18b5a10000000,
    0xa6164b8248000000,
    0xa469302618000000,
    0xa2b834f648000000,
    0xa0e6173820000000,
    0x1f59a797f8000000,
    0x1da45aea50000000,
    0x9bd14e0500000000,
    0x9a3a0e84c0000000,
    0x9887c63040000000,
    0x96dd6b5b40000000,
    0x95359404a0000000,
    0x9353b81cc0000000,
];
const EXP_T: [u64; 256] = [
    0x3ff0000000000000,
    0x0000000000000000,
    0x3ff0163da9fb3335,
    0x3c9b3b4f1a88bf6d,
    0x3ff02c9a3e778061,
    0xbc7160139cd8dc5c,
    0x3ff04315e86e7f85,
    0xbc905e7a108766d1,
    0x3ff059b0d3158574,
    0x3c8cd2523567f613,
    0x3ff0706b29ddf6de,
    0xbc8bce8023f98efa,
    0x3ff0874518759bc8,
    0x3c60f74e61e6c862,
    0x3ff09e3ecac6f383,
    0x3c90a3e45b33d398,
    0x3ff0b5586cf9890f,
    0x3c979aa65d837b6c,
    0x3ff0cc922b7247f7,
    0x3c8eb51a92fdeffb,
    0x3ff0e3ec32d3d1a2,
    0x3c3ebe3d702f9cd0,
    0x3ff0fb66affed31b,
    0xbc6a033489906e0b,
    0x3ff11301d0125b51,
    0xbc9556522a2fbd0e,
    0x3ff12abdc06c31cc,
    0xbc5080ef8c4eea55,
    0x3ff1429aaea92de0,
    0xbc91c923b9d5f416,
    0x3ff15a98c8a58e51,
    0x3c80d3e3e95c55af,
    0x3ff172b83c7d517b,
    0xbc801b15eaa59348,
    0x3ff18af9388c8dea,
    0xbc8f1ff055de323d,
    0x3ff1a35beb6fcb75,
    0x3c8b898c3f1353bf,
    0x3ff1bbe084045cd4,
    0xbc96d99c7611eb26,
    0x3ff1d4873168b9aa,
    0x3c9aecf73e3a2f5f,
    0x3ff1ed5022fcd91d,
    0xbc8fe782cb86389d,
    0x3ff2063b88628cd6,
    0x3c8a6f4144a6c38d,
    0x3ff21f49917ddc96,
    0x3c807a05b0e4047d,
    0x3ff2387a6e756238,
    0x3c968efde3a8a894,
    0x3ff251ce4fb2a63f,
    0x3c875e18f274487d,
    0x3ff26b4565e27cdd,
    0x3c80472b981fe7f2,
    0x3ff284dfe1f56381,
    0xbc96b87b3f71085d,
    0x3ff29e9df51fdee1,
    0x3c82f7e16d09ab31,
    0x3ff2b87fd0dad990,
    0xbc3d219b1a6fbffb,
    0x3ff2d285a6e4030b,
    0x3c8b3782720c0ab4,
    0x3ff2ecafa93e2f56,
    0x3c6e149289cecb8e,
    0x3ff306fe0a31b715,
    0x3c834d754db0abb5,
    0x3ff32170fc4cd831,
    0x3c864201e2ac744d,
    0x3ff33c08b26416ff,
    0x3c8fdd395dd3f849,
    0x3ff356c55f929ff1,
    0xbc86a3803b8e5b04,
    0x3ff371a7373aa9cb,
    0xbc924aedcc4b5068,
    0x3ff38cae6d05d866,
    0xbc9907f81b512d8e,
    0x3ff3a7db34e59ff7,
    0xbc71d1e83e9436d2,
    0x3ff3c32dc313a8e5,
    0xbc991919b3ce1b15,
    0x3ff3dea64c123422,
    0x3c859f48a72a4c6c,
    0x3ff3fa4504ac801c,
    0xbc9312607a28698a,
    0x3ff4160a21f72e2a,
    0xbc58a78f4817895a,
    0x3ff431f5d950a897,
    0xbc7c2c9b67499a1b,
    0x3ff44e086061892d,
    0x3c4363ed60c2ac11,
    0x3ff46a41ed1d0057,
    0x3c9666093b0664ee,
    0x3ff486a2b5c13cd0,
    0x3c6ecce1daa10379,
    0x3ff4a32af0d7d3de,
    0x3c93ff8e3f0f1230,
    0x3ff4bfdad5362a27,
    0x3c7690cebb7aafb0,
    0x3ff4dcb299fddd0d,
    0x3c931dbdeb54e076,
    0x3ff4f9b2769d2ca7,
    0xbc8f94340071a38e,
    0x3ff516daa2cf6642,
    0xbc87deccdc93a34a,
    0x3ff5342b569d4f82,
    0xbc78dec6bd0f3860,
    0x3ff551a4ca5d920f,
    0xbc861246ec7b5cf5,
    0x3ff56f4736b527da,
    0x3c93350518fdd78d,
    0x3ff58d12d497c7fd,
    0x3c7b98b72f8a9b05,
    0x3ff5ab07dd485429,
    0x3c9063e1e21c5409,
    0x3ff5c9268a5946b7,
    0x3c34c7855019c6ea,
    0x3ff5e76f15ad2148,
    0x3c9432e62b64c035,
    0x3ff605e1b976dc09,
    0xbc8ce44a6199769f,
    0x3ff6247eb03a5585,
    0xbc8c33c53bef4da8,
    0x3ff6434634ccc320,
    0xbc845378892be9ae,
    0x3ff6623882552225,
    0xbc93cedd78565858,
    0x3ff68155d44ca973,
    0x3c5710aa807e1964,
    0x3ff6a09e667f3bcd,
    0xbc93b3efbf5e2228,
    0x3ff6c012750bdabf,
    0xbc6a12ad8734b982,
    0x3ff6dfb23c651a2f,
    0xbc6367efb86da9ef,
    0x3ff6ff7df9519484,
    0xbc80dc3d54e08851,
    0x3ff71f75e8ec5f74,
    0xbc781f647e5a3ecf,
    0x3ff73f9a48a58174,
    0xbc86ee4ac08b7db0,
    0x3ff75feb564267c9,
    0xbc8619321e55e68a,
    0x3ff780694fde5d3f,
    0x3c909ccb5e09d4d2,
    0x3ff7a11473eb0187,
    0xbc7b32dcb94da51c,
    0x3ff7c1ed0130c132,
    0x3c94ecfd5467c06b,
    0x3ff7e2f336cf4e62,
    0x3c65ebe1abd66c54,
    0x3ff80427543e1a12,
    0xbc88a1c52fb3cf41,
    0x3ff82589994cce13,
    0xbc9369b6f13b3733,
    0x3ff8471a4623c7ad,
    0xbc805e843a19ff1e,
    0x3ff868d99b4492ed,
    0xbc94d450d872576e,
    0x3ff88ac7d98a6699,
    0x3c90ad675b0e8a00,
    0x3ff8ace5422aa0db,
    0x3c8db72fc1f0eab5,
    0x3ff8cf3216b5448c,
    0xbc65b6609cc5e7ff,
    0x3ff8f1ae99157736,
    0x3c7bf68359f35f43,
    0x3ff9145b0b91ffc6,
    0xbc93091fa71e3d82,
    0x3ff93737b0cdc5e5,
    0xbc5da9b88b6c1e28,
    0x3ff95a44cbc8520f,
    0xbc6c23f97c90b959,
    0x3ff97d829fde4e50,
    0xbc92434322f4f9aa,
    0x3ff9a0f170ca07ba,
    0xbc85ca6cd7668e4a,
    0x3ff9c49182a3f090,
    0x3c71affc2b91ce27,
    0x3ff9e86319e32323,
    0x3c6dd235e10a73bb,
    0x3ffa0c667b5de565,
    0xbc87c50422622262,
    0x3ffa309bec4a2d33,
    0x3c8b1c86e3e231d4,
    0x3ffa5503b23e255d,
    0xbc91bbd1d3bcbb15,
    0x3ffa799e1330b358,
    0x3c90cc319cee31d2,
    0x3ffa9e6b5579fdbf,
    0x3c8469846e735ab3,
    0x3ffac36bbfd3f37a,
    0xbc82dfcd978e9db4,
    0x3ffae89f995ad3ad,
    0x3c8c1a7792cb3386,
    0x3ffb0e07298db666,
    0xbc907b8f4ad1d9f9,
    0x3ffb33a2b84f15fb,
    0xbc55c3d956dcaeba,
    0x3ffb59728de5593a,
    0xbc90a40e3da6f640,
    0x3ffb7f76f2fb5e47,
    0xbc68d6f438ad9334,
    0x3ffba5b030a1064a,
    0xbc91eee26b588a35,
    0x3ffbcc1e904bc1d2,
    0x3c74ffd70a5fddcd,
    0x3ffbf2c25bd71e09,
    0xbc91bdfbfa9298ac,
    0x3ffc199bdd85529c,
    0x3c736eae30af0cb3,
    0x3ffc40ab5fffd07a,
    0x3c8ee3325c9ffd94,
    0x3ffc67f12e57d14b,
    0x3c84e08fd10959ac,
    0x3ffc8f6d9406e7b5,
    0x3c63cdaf384e1a67,
    0x3ffcb720dcef9069,
    0x3c676b2c6c921967,
    0x3ffcdf0b555dc3fa,
    0xbc808a1883ccb5d2,
    0x3ffd072d4a07897c,
    0xbc8fad5d3ffffa6e,
    0x3ffd2f87080d89f2,
    0xbc900dae3875a949,
    0x3ffd5818dcfba487,
    0x3c74a385a63d07a7,
    0x3ffd80e316c98398,
    0xbc82919e2040220f,
    0x3ffda9e603db3285,
    0x3c8e5a50d5c192ab,
    0x3ffdd321f301b460,
    0x3c843a59ac016b4b,
    0x3ffdfc97337b9b5f,
    0xbc82d52107b43e1f,
    0x3ffe264614f5a129,
    0xbc892ab93b470dc8,
    0x3ffe502ee78b3ff6,
    0x3c74b604603a88d3,
    0x3ffe7a51fbc74c83,
    0x3c83c5ec519d7271,
    0x3ffea4afa2a490da,
    0xbc8ff7128fd391f1,
    0x3ffecf482d8e67f1,
    0xbc8dae98e223747d,
    0x3ffefa1bee615a27,
    0x3c8ec3bc41aa2008,
    0x3fff252b376bba97,
    0x3c842b94c3a9eb32,
    0x3fff50765b6e4540,
    0x3c8a64a931d185ee,
    0x3fff7bfdad9cbe14,
    0xbc8e37bae43be3ed,
    0x3fffa7c1819e90d8,
    0x3c77893b4d91cd9d,
    0x3fffd3c22b8f71f1,
    0x3c5305c14160cc89,
];
const EXP_K: [u64; 5] =
    [0xbfd7e362bbbc90b3, 0x401572a7e02b7bfa, 0x4027bbe9629e67fa, 0x40242db3ad4914a8, 0x3f811af0c94fac8e];
const LOG_K: [u64; 6] = [
    0x3ff609d14c7ee9be,
    0xbff3f6ab6ec10818,
    0x3ff9de61616cdf2b,
    0x3ffab7d4f0547db7,
    0xbff4bdc85df65fe6,
    0x3fc249449239443d,
];
const LOG_T: [u64; 258] = [
    0x000000003ff00000,
    0x0000000000000000,
    0x3f7fe02b3fefc07f,
    0x3e1ac419e43f0dda,
    0x3f8fc0b13fef81f8,
    0xbe23c0fe070c179f,
    0x3f97b90f3fef4466,
    0xbe3e0a8ed755c02f,
    0x3f9f82993fef07c2,
    0x3e0cf0670099f1a3,
    0x3fa39e833feecc08,
    0xbe41804f1815c244,
    0x3fa774533fee9132,
    0x3e4d8cb9231189c5,
    0x3fab42da3fee573b,
    0xbe3773457c1ebb72,
    0x3faf0a333fee1e1e,
    0xbe3ff74e2ccf4146,
    0x3fb165363fede5d7,
    0xbdf5c84ae979dea4,
    0x3fb341dc3fedae60,
    0xbe5a79098bdb544a,
    0x3fb51b0a3fed77b6,
    0x3e3f061c61692f7a,
    0x3fb6f0d43fed41d4,
    0xbe5d46a50d1906c4,
    0x3fb8c3423fed0cb6,
    0xbe239cbaba14cd62,
    0x3fba92693fecd857,
    0x3e3a4adde564f46d,
    0x3fbc5e553feca4b3,
    0xbe50290e2e1a8a7a,
    0x3fbe27083fec71c7,
    0x3e5b8abcd97a7ab7,
    0x3fbfec913fec3f8f,
    0x3e5076faaeca8b94,
    0x3fc0d77f3fec0e07,
    0xbe6ccbdc69665a24,
    0x3fc1b7293febdd2c,
    0xbe62b424f6f5c1b2,
    0x3fc295533febacf9,
    0x3e6607fd51d3017c,
    0x3fc371fd3feb7d6c,
    0x3e6007a42e0ef3df,
    0x3fc44d2a3feb4e82,
    0x3e3996fe04cfa0c4,
    0x3fc526e73feb2036,
    0x3e43a1b5a0a2e63d,
    0x3fc5ff2f3feaf287,
    0x3e5853cab1e438a4,
    0x3fc6d6103feac570,
    0x3e69c67497235528,
    0x3fc7ab8b3fea98ef,
    0xbe56f791d6f20a52,
    0x3fc87f9f3fea6d02,
    0xbe62b7cd059bf998,
    0x3fc9525b3fea41a4,
    0x3e4cf456f476415b,
    0x3fca23bc3fea16d4,
    0xbdcd4a98e6c8eefa,
    0x3fcaf3c73fe9ec8f,
    0x3e5f406219ec6157,
    0x3fcbc2883fe9c2d1,
    0xbe1e93868cb00b40,
    0x3fcc8ff63fe9999a,
    0xbe5c32b0ef29f269,
    0x3fcd5c213fe970e5,
    0x3e60d3eee5e6e443,
    0x3fce27073fe948b1,
    0x3e678abcb9ba7aa2,
    0x3fcef0af3fe920fb,
    0x3e60f716d7a48746,
    0x3fcfb9163fe8f9c2,
    0x3e56af219d46a30b,
    0x3fd040243fe8d302,
    0x3e7b2d34bb56b68f,
    0x3fd0a3253fe8acb9,
    0x3e44e721dfbee7fa,
    0x3fd1058c3fe886e6,
    0xbe6728da8f33b032,
    0x3fd1675d3fe86186,
    0xbe545459d1fc6323,
    0x3fd1c89a3fe83c97,
    0x3e35a674bc6f457a,
    0x3fd229423fe81818,
    0x3e6de7bcc2d1214d,
    0x3fd2895a3fe7f406,
    0x3e47bd0d47bd6926,
    0x3fd2e8e33fe7d05f,
    0x3e7ab84788a70ba1,
    0x3fd347de3fe7ad22,
    0xbe7359e0a9aa6ea6,
    0x3fd3a64b3fe78a4d,
    0xbe24b5b3cdc6edd8,
    0x3fd404303fe767dd,
    0x3e6d4354086e85f7,
    0x3fd4618d3fe745d1,
    0x3e20e30f13e8af2f,
    0x3fd4be613fe72428,
    0xbe4511072e494b13,
    0x3fd51aaf3fe702e0,
    0xbe7e348174bd8c5b,
    0x3fd576783fe6e1f7,
    0x3e70d1574add28d3,
    0x3fd5d1be3fe6c16c,
    0xbe04fec2b5ee4b93,
    0x3fd62c823fe6a13d,
    0x3e7bae720753dba9,
    0x3fd686c83fe68168,
    0x3e77a6c533b110b5,
    0x3fd6e0903fe661ec,
    0xbe62ea2da539f1bf,
    0x3fd739d93fe642c8,
    0xbe42885bf2c630bd,
    0x3fd792a73fe623fa,
    0xbe7208ad3040f74d,
    0x3fd7eaf93fe60581,
    0x3e74e0ac89f92ea8,
    0x3fd842d13fe5e75c,
    0x3e443d18d2927070,
    0x3fd89a343fe5c988,
    0x3e3b050b6ad69f0d,
    0x3fd8f1203fe5ac05,
    0xbe6e64cd1630ef47,
    0x3fd947953fe58ed2,
    0xbe74f7ba18d16c8c,
    0x3fd99d963fe571ed,
    0x3e6a8bf0c3f5d585,
    0xbfd269613fe55555,
    0xbe5134d992783696,
    0xbfd214453fe53909,
    0x3e7bbc5229784364,
    0xbfd1bf9a3fe51d08,
    0x3e77296522c89570,
    0xbfd16b5d3fe50150,
    0x3e7d14c12b299048,
    0xbfd117903fe4e5e1,
    0x3e7b760771887184,
    0xbfd0c42f3fe4cab9,
    0x3e624f50ab07466e,
    0xbfd0713a3fe4afd7,
    0x3e7decaa928322d9,
    0xbfd01eaf3fe4953a,
    0x3e74764e6ae23044,
    0xbfcf991b3fe47ae1,
    0x3e64d313e5a09b79,
    0xbfcef5af3fe460cc,
    0xbe61373f8077bb84,
    0xbfce530c3fe446f8,
    0xbe6ff9c2748484a3,
    0xbfcdb13d3fe42d66,
    0x3e5f95bbd0655f6f,
    0xbfcd10373fe41414,
    0xbe6c99578ed6061e,
    0xbfcc6ffa3fe3fb01,
    0xbe577806732e3237,
    0xbfcbd0893fe3e22d,
    0x3e47c42a2bf10fed,
    0xbfcb31db3fe3c996,
    0x3e66290dc716311b,
    0xbfca93ed3fe3b13b,
    0x3e60dd4997243510,
    0xbfc9f6c33fe3991c,
    0x3e48f76adfeca7cd,
    0xbfc95a5a3fe38138,
    0xbe673dc04fc8a158,
    0xbfc8beb03fe3698e,
    0xbe5d9c7f39955aae,
    0xbfc823c23fe3521d,
    0x3e6eab971091232d,
    0xbfc7898b3fe33ae4,
    0xbe52a223679ef009,
    0xbfc6f0113fe323e3,
    0x3e6922a64158e0c6,
    0xbfc6574f3fe30d19,
    0x3e625cfb3193a69e,
    0xbfc5bf423fe2f685,
    0xbe55aa1d50fdc4dc,
    0xbfc527e83fe2e026,
    0x3e6ad7935301700f,
    0xbfc4913b3fe2c9fb,
    0xbe6cccec47f79263,
    0xbfc3fb483fe2b405,
    0x3e51336e105b0885,
    0xbfc365fc3fe29e41,
    0x3e6bfa9c4b741671,
    0xbfc2d1613fe288b0,
    0x3e6cde5fc18a4cdd,
    0xbfc23d733fe27351,
    0xbe4a49be40a47bad,
    0xbfc1aa283fe25e22,
    0xbe6b88fb7238dab1,
    0xbfc117923fe24925,
    0x3e6f760921086a1d,
    0xbfc085953fe23456,
    0xbe69678bc3621ce2,
    0xbfbfe8983fe21fb8,
    0xbe4cedde72caa542,
    0xbfbec7393fe20b47,
    0x3e467af78e5a2c07,
    0xbfbda7203fe1f704,
    0xbe58e10b8893e565,
    0xbfbc88553fe1e2ef,
    0x3e5390ee9645ca3c,
    0xbfbb6acd3fe1cf07,
    0xbe46d6a834f00afe,
    0xbfba4e733fe1bb4a,
    0x3e57d3929695b9c2,
    0xbfb933593fe1a7b9,
    0x3e415362cba90d0b,
    0xbfb819853fe19454,
    0xbe5bd0326a07078d,
    0xbfb700d23fe18118,
    0xbe25d580c1e8d9ef,
    0xbfb5e9613fe16e07,
    0xbe3d977a96fd4b35,
    0xbfb4d30c3fe15b1e,
    0x3e416fc839d147d2,
    0xbfb3bdf53fe1485f,
    0x3e441708f82856a0,
    0xbfb2aa043fe135c8,
    0x3e56ee3a36dd15e9,
    0xbfb1973d3fe12359,
    0xbe5051951794557e,
    0xbfb085983fe11111,
    0x3e5298719e5dd716,
    0xbfaeea303fe0fef0,
    0x3e3ffca44227ca4e,
    0xbfaccb673fe0ecf5,
    0xbe1bbb144f0c5eb6,
    0xbfaaaefd3fe0db21,
    0xbe387d7b098d4926,
    0xbfa894a13fe0c971,
    0x3e4ad818d332cbe8,
    0xbfa67c973fe0b7e7,
    0xbe44b52e7bd04186,
    0xbfa466ae3fe0a681,
    0x3e4af4871e9cdd7a,
    0xbfa252ec3fe0953f,
    0xbe43e3431b66b143,
    0xbfa0415d3fe08421,
    0x3e4d862efee3fa36,
    0xbf9c63d03fe07326,
    0xbe3b052a8a631fbb,
    0xbf9849303fe0624e,
    0xbe24645dcf45db83,
    0xbf9432ab3fe05198,
    0xbe22cc06204e64b7,
    0xbf9020523fe04104,
    0xbe3624d591d27c39,
    0xbf88246e3fe03092,
    0x3e271decb9779881,
    0xbf8010543fe02041,
    0xbe2d61f9984b78c6,
    0xbf7007f53fe01010,
    0xbe165620cd5f950e,
    0x000000003fe00000,
    0x0000000000000000,
];
const LOG10_K: [u64; 6] = [
    0x3ff609d14c7ee9be,
    0xbff3f6ab6ec10818,
    0x3ff9de61616cdf2b,
    0x3ffab7d4f0547db7,
    0xbff4bdc85df65fe6,
    0x3fafc431f82b9b9d,
];
const LOG10_T: [u64; 258] = [
    0x3ff0000000000000,
    0x0000000000000000,
    0x3fefc07f01fb38d4,
    0x3f6bafd4727c9364,
    0x3fef81f81f81a3e5,
    0x3f7b9476a50f6475,
    0x3fef44659e49d2b1,
    0x3f849b085150a16d,
    0x3fef07c1f07c3108,
    0x3f8b5e908eaf3398,
    0x3feecc07b3017601,
    0x3f910a83a84b1f39,
    0x3fee9131abf09b55,
    0x3f945f4f5acd2447,
    0x3fee573ac902a11f,
    0x3f97adc3df306138,
    0x3fee1e1e1e1e0ae1,
    0x3f9af5f92b020224,
    0x3fede5d6e3f7cbaf,
    0x3f9e3806acc7e0f9,
    0x3fedae6076b8f76b,
    0x3fa0ba01a81b0d1d,
    0x3fed77b654b7b0b1,
    0x3fa25502c0ffd549,
    0x3fed41d41d410288,
    0x3fa3ed1199ac1d02,
    0x3fed0cb58f6e27bc,
    0x3fa58238eeb7e4d6,
    0x3fecd8568902fb3f,
    0x3fa714834281fa6c,
    0x3feca4b3055ed9ba,
    0x3fa8a3fadeb884d0,
    0x3fec71c71c70f481,
    0x3faa30a9d6105e4b,
    0x3fec3f8f01c3ce79,
    0x3fabba9a058f4bc9,
    0x3fec0e0703826caa,
    0x3fad41d5164a5b23,
    0x3febdd2b89930e8e,
    0x3faec6647ebd4665,
    0x3febacf914c177b9,
    0x3fb02428c1f18d98,
    0x3feb7d6c3dd95825,
    0x3fb0e3d29d848db3,
    0x3feb4e81b4e7b01f,
    0x3fb1a2344551cc7e,
    0x3feb2036406badd7,
    0x3fb25f5215eeba23,
    0x3feaf286bca2397c,
    0x3fb31b3055c23663,
    0x3feac5701ac4d7c0,
    0x3fb3d5d335c7aa31,
    0x3fea98ef60696bd7,
    0x3fb48f3ed1e3553a,
    0x3fea6d01a6cfc64f,
    0x3fb547773198a06b,
    0x3fea41a41a40b6e9,
    0x3fb5fe80488ee159,
    0x3fea16d3f97b18da,
    0x3fb6b45df6f07593,
    0x3fe9ec8e95113011,
    0x3fb769140a20ed4f,
    0x3fe9c2d14ee59e3b,
    0x3fb81ca63d015f6c,
    0x3fe9999999992278,
    0x3fb8cf1838884d6e,
    0x3fe970e4f80c4ba4,
    0x3fb9806d94167d88,
    0x3fe948b0fcd69907,
    0x3fba30a9d60b536d,
    0x3fe920fb49d1de51,
    0x3fbadfd074126264,
    0x3fe8f9c18f9b4e11,
    0x3fbb8de4d3aec4d9,
    0x3fe8d3018d2f1d8b,
    0x3fbc3aea4a60d466,
    0x3fe8acb90f6c68a1,
    0x3fbce6e41e442e9e,
    0x3fe886e5f0abeab2,
    0x3fbd91d58669a0d9,
    0x3fe861861862484b,
    0x3fbe3bc1ab0aa46f,
    0x3fe83c977ab327e6,
    0x3fbee4aba60f1033,
    0x3fe8181818173ae4,
    0x3fbf8c96834a7e48,
    0x3fe7f405fd00d922,
    0x3fc019c2a066360c,
    0x3fe7d05f417c0774,
    0x3fc06cbd67a915cd,
    0x3fe7ad2208e0dbe0,
    0x3fc0bf3d0937ebc3,
    0x3fe78a4c81784397,
    0x3fc11142f081f8db,
    0x3fe767dce433bafd,
    0x3fc162d082aed3fe,
    0x3fe745d1745de7ba,
    0x3fc1b3e71ec75d90,
    0x3fe724287f468d6d,
    0x3fc204881def4ac9,
    0x3fe702e05c0c18e3,
    0x3fc254b4d35d0f5f,
    0x3fe6e1f76b42428f,
    0x3fc2a46e8caa0de1,
    0x3fe6c16c16c06c9b,
    0x3fc2f3b691c81020,
    0x3fe6a13cd1528b5e,
    0x3fc3428e2542415b,
    0x3fe681681681a1f6,
    0x3fc390f684497c90,
    0x3fe661ec6a5049d6,
    0x3fc3def0e6e1face,
    0x3fe642c8590aa5ef,
    0x3fc42c7e7fe5304e,
    0x3fe623fa7701094f,
    0x3fc479a07d3c4360,
    0x3fe605816057fe92,
    0x3fc4c65807e96e6b,
    0x3fe5e75bb8cfdcfb,
    0x3fc512a64429fcb4,
    0x3fe5c9882b922e81,
    0x3fc55e8c518d5130,
    0x3fe5ac056b01183e,
    0x3fc5aa0b4b0a3393,
    0x3fe58ed230825723,
    0x3fc5f5244722cd0f,
    0x3fe571ed3c514831,
    0x3fc63fd857fa0cf1,
    0x3fe555555555be48,
    0xbfbffbfc2bbe9af4,
    0x3fe5390948f33af7,
    0xbfbf68216c986b90,
    0x3fe51d07eae25fe5,
    0xbfbed50a4a23c997,
    0x3fe501501501bd58,
    0xbfbe42b4c16eed44,
    0x3fe4e5e0a72ea8ca,
    0xbfbdb11ed764c030,
    0x3fe4cab88726a83c,
    0xbfbd204698d07526,
    0x3fe4afd6a051e80f,
    0xbfbc902a19e1cbfd,
    0x3fe49539e3b27047,
    0xbfbc00c776701e92,
    0x3fe47ae147ad26e5,
    0xbfbb721cd16c4e1c,
    0x3fe460cbc7f6ce28,
    0xbfbae428550f01d9,
    0x3fe446f8656250ca,
    0xbfba56e8325c6c50,
    0x3fe42d6625d45a4e,
    0xbfb9ca5aa16e608d,
    0x3fe4141414137fce,
    0xbfb93e7de0f90978,
    0x3fe3fb013fb1102f,
    0xbfb8b3503651ddb3,
    0x3fe3e22cbce5a6b7,
    0xbfb828cfed2f2caf,
    0x3fe3c995a47afe53,
    0xbfb79efb57ad28ba,
    0x3fe3b13b13b04947,
    0xbfb715d0ce3125d3,
    0x3fe3991c2c17b662,
    0xbfb68d4eaf2263a3,
    0x3fe3813813803a55,
    0xbfb605735ee3df92,
    0x3fe3698df3de9d20,
    0xbfb57e3d47c709af,
    0x3fe3521cfb2b1096,
    0xbfb4f7aad9b97441,
    0x3fe33ae45b573065,
    0xbfb471ba8a7ab790,
    0x3fe323e34a2baef3,
    0xbfb3ec6ad5440f5a,
    0x3fe30d190131cd5b,
    0xbfb367ba3aafd5ee,
    0x3fe2f684bda0a126,
    0xbfb2e3a740b43dff,
    0x3fe2e025c04c5430,
    0xbfb2603072a73dd8,
    0x3fe2c9fb4d8060d5,
    0xbfb1dd5460c3fb8b,
    0x3fe2b404ad01d56c,
    0xbfb15b11a098953a,
    0x3fe29e4129e3187d,
    0xbfb0d966cc5f2b50,
    0x3fe288b012898ed6,
    0xbfb05852837b79c2,
    0x3fe27350b881d871,
    0xbfafafa6d3a047d3,
    0x3fe25e22707fbbf8,
    0xbfaeafd0502b92c7,
    0x3fe249249249e9cf,
    0xbfadb11ed7700a68,
    0x3fe23456789bb267,
    0xbfacb38fcce476e8,
    0x3fe21fb781227951,
    0xbfabb7209d242ce5,
    0x3fe20b470c676cac,
    0xbfaabbcebd80ef57,
    0x3fe1f7047dc1c36b,
    0xbfa9c197abf7fb7a,
    0x3fe1e2ef3b3fd2c9,
    0xbfa8c878eeb197cb,
    0x3fe1cf06ada1ee29,
    0xbfa7d070145824fe,
    0x3fe1bb4a4045ee1f,
    0xbfa6d97ab3addfcf,
    0x3fe1a7b961199740,
    0xbfa5e3966b7356cb,
    0x3fe19453808caf9f,
    0xbfa4eec0e24633c5,
    0x3fe181181181a457,
    0xbfa3faf7c669fbf0,
    0x3fe16e0689430a4c,
    0xbfa30838cdca801e,
    0x3fe15b1e5f74ca8f,
    0xbfa21681b5c42118,
    0x3fe1485f0e0bc882,
    0xbfa125d0433b42f6,
    0x3fe135c81135efed,
    0xbfa0362241e83be8,
    0x3fe12358e75dd419,
    0xbf9e8eeb0a0393c4,
    0x3fe1111111104099,
    0xbf9cb38fccc387a4,
    0x3fe0fef010fe3855,
    0xbf9ada2e8e2b8ccc,
    0x3fe0ecf56be75b6e,
    0xbf9902c31d763f47,
    0x3fe0db20a89031a0,
    0xbf972d4956e25992,
    0x3fe0c9714fbdd2a2,
    0xbf9559bd2420786b,
    0x3fe0b7e6ec259ec9,
    0xbf93881a7b81aa5e,
    0x3fe0a6810a68f2a2,
    0xbf91b85d605c7d78,
    0x3fe0953f3900460b,
    0xbf8fd503c36764ef,
    0x3fe084210841501d,
    0xbf8c3d08374fd2e0,
    0x3fe073260a48f47f,
    0xbf88a8c06be7337e,
    0x3fe0624dd2f253e0,
    0xbf851824c77c8587,
    0x3fe05197f7d73005,
    0xbf818b2dc8d1e1bf,
    0x3fe04104104183ee,
    0xbf7c03a80b1c8a49,
    0x3fe03091b51e60a3,
    0xbf74f82051c84636,
    0x3fe0204081017ac2,
    0xbf6be76bd7050239,
    0x3fe01010100fc088,
    0xbf5bd96a1cf3fdd8,
    0x3fe0000000000000,
    0x0000000000000000,
];
const POW_K: [u64; 11] = [
    0xbfc714b312ffc98e,
    0x3fca619f928980a6,
    0xbfcec709dd391af8,
    0x3fd2776c50e28d61,
    0xbfd71547652b82c7,
    0x3fdec709dc3a0400,
    0x3c5746f307c00c8e,
    0xbfe71547652b82fe,
    0xbc677aa5cbc36d0f,
    0x3ff71547652b82fe,
    0x3c7777cbae0ed1aa,
];
const POW_T: [u64; 258] = [
    0x000000003ff00000,
    0x0000000000000000,
    0xbc0ebef93fefc068,
    0x3f8706adaf949f49,
    0x3bab0b5d3fef81a8,
    0x3f96f6435f8f3269,
    0x3c2ec7643fef445d,
    0x3fa11d9d6edefdb8,
    0x3bbbc33d3fef0871,
    0x3fa6aa8c69f82995,
    0x3b8261bf3feecc32,
    0x3fac4a04287d6529,
    0xbb6669b23fee920f,
    0x3fb0e0c68e424ace,
    0xbc0ca7313fee56ee,
    0x3fb3add69167a803,
    0xbc20d8513fee1e52,
    0x3fb6617ac26d3c85,
    0xbbc630d63fede50f,
    0x3fb92246d1c79540,
    0x3b74d1953fedad92,
    0x3fbbd24b77dbb164,
    0x3c043bb83fed7712,
    0x3fbe7af7c8933e03,
    0x3c6e54c13fed411b,
    0x3fc090e9025eddd4,
    0x3c1ef8a03fed0cfe,
    0x3fc1db051c140737,
    0xbc117e843fecd75d,
    0x3fc33127811d49f6,
    0xbc15ffe33feca3c2,
    0x3fc47cbbf2792a04,
    0x3bf265a13fec72bb,
    0x3fc5b9eaf8e6028b,
    0x3c423d8f3fec404b,
    0x3fc70275f1837cd6,
    0x3c438f233fec0df8,
    0x3fc84c8ea3631e5b,
    0x3bca3acf3febdc79,
    0x3fc9937c528da973,
    0xbb9531f63febac9a,
    0x3fcad1d89ecd0361,
    0x3c6563203feb7d57,
    0x3fcc0e457f1a4606,
    0xbc0c163d3feb4e23,
    0x3fcd4c6ec7f0fa9b,
    0xbbba40e13feb2043,
    0x3fce83b51de1e130,
    0xbbc7e2273feaf2f4,
    0x3fcfb929fcb47417,
    0xbc1c14b63feac4f8,
    0x3fd07aa91b2ca230,
    0x3bd5ff933fea985d,
    0x3fd1150405368efc,
    0x3c1cf38b3fea6c72,
    0x3fd1adfba4172d24,
    0x3c054efc3fea41fc,
    0x3fd242d294235c3a,
    0xbba4d3ba3fea1613,
    0x3fd2ddbbfb7f3c85,
    0xbc5100723fe9ec65,
    0x3fd371b8e9222827,
    0xbc7cd2013fe9c1f1,
    0x3fd4096a3fa76078,
    0x3bdf75713fe999e1,
    0x3fd49976c7cfb747,
    0xbc041a1c3fe971c7,
    0x3fd52a89b6126155,
    0xbbd3ca043fe9495a,
    0x3fd5bdb10e1494ce,
    0x3c039bdd3fe92122,
    0x3fd65101a7359962,
    0x3b93fcad3fe8fa0a,
    0x3fd6e11602431b0e,
    0x3c3c1b243fe8d2f8,
    0x3fd771f64145b29f,
    0x3c2f706a3fe8ada3,
    0x3fd7fd3a0cd1729b,
    0x3bd918b83fe887a8,
    0x3fd88bc1f2b8fde1,
    0xbc2608613fe861f5,
    0x3fd91a168bad4093,
    0xbbfe1d823fe83bac,
    0x3fd9ab83601c2e99,
    0xbc2aee253fe81812,
    0x3fda338d65098fbf,
    0x3c1a69003fe7f4e7,
    0x3fdabab52f19a9cb,
    0xbc0f037e3fe7d08a,
    0x3fdb47463d06a5f0,
    0x3c2340b73fe7adab,
    0x3fdbcedccd4da020,
    0xbbed72fc3fe78ac8,
    0x3fdc574b4f99ab6d,
    0xbc2e1aae3fe7674e,
    0x3fdce2d8491411da,
    0xbc5131033fe74516,
    0x3fdd6a3ba17a98be,
    0xbc118bbe3fe7237e,
    0x3fddefe824a6fe07,
    0x3c2e68a13fe701f8,
    0x3fde760f0bc2be8b,
    0x3c3ea09e3fe6e2c1,
    0x3fdef3a91e17bbc9,
    0xbc6f56bb3fe6c240,
    0x3fdf77299fcad5de,
    0x3c4a86963fe6a196,
    0x3fdffc0dbd620500,
    0xbc25c2883fe6810c,
    0x3fe04097743d5c6f,
    0x3c7fac703fe66156,
    0x3fe081d335d14e25,
    0x3c33a9f83fe6421b,
    0x3fe0c26c86b500df,
    0x3c6397df3fe6239f,
    0x3fe101d26a8d3ec4,
    0x3c4eed683fe6057d,
    0x3fe140d32757ef1b,
    0xbbdc85393fe5e6c8,
    0x3fe181602d908fc1,
    0x3c257ab03fe5c88f,
    0x3fe1c1412597d32d,
    0x3bc639043fe5ac59,
    0x3fe1fd31c7e401e5,
    0x3c5c090a3fe58e2f,
    0x3fe23d9f51b99eb2,
    0x3c167a3e3fe572b0,
    0x3fe278a8c472c40f,
    0xbbf2e2123fe5552c,
    0xbfda8f468bea6bab,
    0x3c50b09f3fe538c4,
    0xbfda1401a35e2207,
    0x3c3d724e3fe51da3,
    0xbfd99dad548d5854,
    0x3bdb2df33fe5014f,
    0xbfd9217b478247c6,
    0x3c7dc05c3fe4e5f6,
    0xbfd8a8f65b8148dc,
    0xbc6280263fe4cb44,
    0xbfd832b8e69895b4,
    0xbc42ec4d3fe4af97,
    0xbfd7b78304d09278,
    0x3be07f8f3fe494df,
    0xbfd73ff3131de57a,
    0x3c5aa8043fe47a6e,
    0xbfd6c907a7936f76,
    0xbc23a9d13fe46037,
    0xbfd6528920cd0775,
    0x3c157e153fe44758,
    0xbfd5e190433aef0e,
    0xbc1c5e8c3fe42d10,
    0xbfd56998ac049478,
    0xbc26d1ef3fe414a2,
    0xbfd4f9884d6cfb2f,
    0x3c57b5cf3fe3faa2,
    0xbfd481adba3bc479,
    0x3c4c44373fe3e1a4,
    0xbfd40de517e6879c,
    0xbc702b7b3fe3c990,
    0xbfd39dce8d0c6f05,
    0x3c7803ce3fe3b1bb,
    0xbfd32e56a8c00a1e,
    0xbc76ff603fe398b0,
    0xbfd2b8a31c011109,
    0x3bd74b4a3fe380a5,
    0xbfd24714e481adf7,
    0x3bd6010c3fe36a2c,
    0xbfd1dc7279db548f,
    0x3c48b8973fe351dc,
    0xbfd16889c7153834,
    0xbc2a84b23fe339e9,
    0xbfd0f5cd7fa7752c,
    0xbbd88c373fe323ac,
    0xbfd08ac35435c943,
    0xbbc6fbf93fe30c53,
    0xbfd019dc059d0e54,
    0x3bf111ca3fe2f6db,
    0xbfcf6320a3e9eb20,
    0xbbfb7cc43fe2e05b,
    0xbfce87862d120f6b,
    0xbbc4f1023fe2ca3a,
    0xbfcdae8b05ec1659,
    0x3c056e0a3fe2b461,
    0xbfccd75698d83d8e,
    0x3bf96f3e3fe29f22,
    0xbfcc051d7f25d8c7,
    0xbbec0f453fe28808,
    0xbfcb1f77901c26d4,
    0xbbf3bc703fe27389,
    0xbfca52c7fa334e41,
    0xbbbf1f003fe25d32,
    0xbfc972ab200ae538,
    0xbc6a2c6d3fe249c6,
    0xbfc8aef62d76aa72,
    0x3c41beab3fe233c6,
    0xbfc7d04afe225801,
    0xbc54f6153fe21f57,
    0xbfc70088de1f5b2d,
    0x3c290e853fe20b41,
    0xbfc6336ad8a92825,
    0xbba6ad5e3fe1f655,
    0xbfc55cd01eaa9487,
    0x3bc5753a3fe1e203,
    0xbfc48b713902f7fe,
    0xbbdbbf393fe1ce6e,
    0xbfc3c0cc1d1b1692,
    0xbb8ae1d33fe1bb6e,
    0xbfc2fb577a193876,
    0xbbd4d76f3fe1a8ac,
    0xbfc2379731e9df8f,
    0x3c0bb1b03fe194f0,
    0xbfc168c50866af19,
    0x3c3a48a53fe18154,
    0xbfc09a5bcb833e9e,
    0x3ba5a0983fe16ed7,
    0xbfbfadd6b7f005b1,
    0x3c0b41903fe15b12,
    0xbfbe0a139ddec9d0,
    0xbc4080e43fe14803,
    0xbfbc73a3428818bc,
    0x3bc9b8cb3fe1358a,
    0xbfbae8051978c11b,
    0xbc2d8b833fe12303,
    0xbfb9598fa7feff2b,
    0xbba7a1293fe11141,
    0xbfb7da11dd576bbe,
    0xbbe388f73fe0fe07,
    0xbfb63919388d8212,
    0x3bedc80c3fe0ed3a,
    0xbfb4cb396209a15a,
    0x3c597adf3fe0da57,
    0xbfb32e39f0a97dd1,
    0x3bfa2e1c3fe0ca09,
    0xbfb1c83bbb91b133,
    0x3b44b8943fe0b80b,
    0xbfb03b9bf822af8e,
    0x3bc4ae6c3fe0a76c,
    0xbfad977378a15b0c,
    0xbc473d493fe095dd,
    0xbfaa8b0f9d7eed2f,
    0x3bfc4c603fe084a8,
    0xbfa78b28a5f18eb0,
    0xbbc08d1e3fe07294,
    0xbfa461023c6c2b3f,
    0x3b9e5abc3fe062fa,
    0xbfa1a30ab127d27f,
    0xbbf9605e3fe05187,
    0xbf9d1dafa56778af,
    0x3bcf176c3fe04027,
    0xbf96f5700660f22d,
    0x3c1200bd3fe02fe4,
    0xbf912c35b1e2912e,
    0xbc1b6a1c3fe01f94,
    0xbf86b1027d8347ea,
    0x3b806a723fe00f11,
    0xbf75b2440dc383d5,
    0x000000003fe00000,
    0x0000000000000000,
];
const POW_EK: [u64; 5] =
    [0x3d25e52272171bcd, 0x3dc3b2a8abdac87b, 0x3e5c6b08d783107a, 0x3eeebfbdff82bda7, 0x3f762e42fefa39ef];
const POW_ET: [u64; 256] = [
    0x3ff0000000000000,
    0x0000000000000000,
    0x3ff0163da9fb3335,
    0xbd13a4bc88ab6f0b,
    0x3ff02c9a3e778061,
    0x3ce91137d36a5dac,
    0x3ff04315e86e7f85,
    0x3d079d9482b6e550,
    0x3ff059b0d3158574,
    0xbd04ca556a1b2fa8,
    0x3ff0706b29ddf6de,
    0x3d040ee9a808de1d,
    0x3ff0874518759bc8,
    0xbcd87a10f84f53b7,
    0x3ff09e3ecac6f383,
    0xbd0801b99f4f5b18,
    0x3ff0b5586cf9890f,
    0xbd1106d9ba253401,
    0x3ff0cc922b7247f7,
    0xbd06269675ff4e35,
    0x3ff0e3ec32d3d1a2,
    0xbcb62d2d983e6844,
    0x3ff0fb66affed31b,
    0x3ce2c399e6b423b5,
    0x3ff11301d0125b51,
    0x3d0ec8769e7386f7,
    0x3ff12abdc06c31cc,
    0x3cc7cf4b389b60d3,
    0x3ff1429aaea92de0,
    0x3d09a8cab70c1007,
    0x3ff15a98c8a58e51,
    0xbcf846f8d141b1d0,
    0x3ff172b83c7d517b,
    0x3cf73c5aec1a0547,
    0x3ff18af9388c8dea,
    0x3d0673a724b46d55,
    0x3ff1a35beb6fcb75,
    0xbd03dd2c819e0908,
    0x3ff1bbe084045cd4,
    0x3d107b9a3e9b6a86,
    0x3ff1d4873168b9aa,
    0xbd136c3949dfc34e,
    0x3ff1ed5022fcd91d,
    0x3d07039d1ea652dc,
    0x3ff2063b88628cd6,
    0xbd03118ae698d206,
    0x3ff21f49917ddc96,
    0xbcf7c551db68456f,
    0x3ff2387a6e756238,
    0xbd1045c6a6d3eecb,
    0x3ff251ce4fb2a63f,
    0xbd00db2bd14acf32,
    0x3ff26b4565e27cdd,
    0xbcf77bf4b6a48214,
    0x3ff284dfe1f56381,
    0x3d1063b457a17edb,
    0x3ff29e9df51fdee1,
    0xbcfb5d8e0885ab1b,
    0x3ff2b87fd0dad990,
    0x3cb5038687737bee,
    0x3ff2d285a6e4030b,
    0xbd03a1fee8c9225c,
    0x3ff2ecafa93e2f56,
    0xbce5b2c9eff60911,
    0x3ff306fe0a31b715,
    0xbcfbd9046b69ea24,
    0x3ff32170fc4cd831,
    0xbd000e3e54fb7d75,
    0x3ff33c08b26416ff,
    0xbd06fc3180aac683,
    0x3ff356c55f929ff1,
    0x3d005491f94cc017,
    0x3ff371a7373aa9cb,
    0x3d0a6409cdf25d3a,
    0x3ff38cae6d05d866,
    0x3d120e5f6745f2e3,
    0x3ff3a7db34e59ff7,
    0x3ce9b570deeb4717,
    0x3ff3c32dc313a8e5,
    0x3d121abaf1248342,
    0x3ff3dea64c123422,
    0xbcff31b9fb32e2e4,
    0x3ff3fa4504ac801c,
    0x3d0b83c7e85e695f,
    0x3ff4160a21f72e2a,
    0x3cd1c8d3f3908470,
    0x3ff431f5d950a897,
    0x3cf452cbd4449600,
    0x3ff44e086061892d,
    0xbcbbf96ee8afb9fb,
    0x3ff46a41ed1d0057,
    0xbd10283b91b051a3,
    0x3ff486a2b5c13cd0,
    0xbce637bd8150db7d,
    0x3ff4a32af0d7d3de,
    0xbd0cd9f521d33a36,
    0x3ff4bfdad5362a27,
    0xbcf04715f70da237,
    0x3ff4dcb299fddd0d,
    0xbd0b942d586961a7,
    0x3ff4f9b2769d2ca7,
    0x3d06c785171c0daa,
    0x3ff516daa2cf6642,
    0x3d013802b6c9135a,
    0x3ff5342b569d4f82,
    0x3cf1f0a88738ea6a,
    0x3ff551a4ca5d920f,
    0x3cffd7a06db1d675,
    0x3ff56f4736b527da,
    0xbd0bb5c29f573dd8,
    0x3ff58d12d497c7fd,
    0xbcf3e81d7478cc39,
    0x3ff5ab07dd485429,
    0xbd07a560f05eeddb,
    0x3ff5c9268a5946b7,
    0xbcadfa723ae1bf17,
    0x3ff5e76f15ad2148,
    0xbd0d2407ce0f6433,
    0x3ff605e1b976dc09,
    0x3d04d74bbcd33652,
    0x3ff6247eb03a5585,
    0x3d0457f6a88ab15f,
    0x3ff6434634ccc320,
    0x3cfd5305865039df,
    0x3ff6623882552225,
    0x3d0c93b642e08a78,
    0x3ff68155d44ca973,
    0xbcd0a350f225390e,
    0x3ff6a09e667f3bcd,
    0x3d0c6cdcb8cfcc24,
    0x3ff6c012750bdabf,
    0x3ce2cec326ee0b73,
    0x3ff6dfb23c651a2f,
    0x3cdbff379bac560e,
    0x3ff6ff7df9519484,
    0x3cf85304766e7062,
    0x3ff71f75e8ec5f74,
    0x3cf1669aa6aea2d3,
    0x3ff73f9a48a58174,
    0x3d008a8544a7c319,
    0x3ff75feb564267c9,
    0x3cffe19bb8ecd7c4,
    0x3ff780694fde5d3f,
    0xbd07f77c42eaf147,
    0x3ff7a11473eb0187,
    0x3cf39ea4b4e0a91d,
    0x3ff7c1ed0130c132,
    0xbd0e308095c8fab2,
    0x3ff7e2f336cf4e62,
    0xbcdfa03bd08bcda3,
    0x3ff80427543e1a12,
    0x3d01c4a6d87e2162,
    0x3ff82589994cce13,
    0x3d0c01c85abda967,
    0x3ff8471a4623c7ad,
    0x3cf79da32bfd8963,
    0x3ff868d99b4492ed,
    0x3d0e0ce7d31c17b4,
    0x3ff88ac7d98a6699,
    0xbd080f72957b0484,
    0x3ff8ace5422aa0db,
    0xbd056f6cd720fba3,
    0x3ff8cf3216b5448c,
    0x3cdf530b22c146b2,
    0x3ff8f1ae99157736,
    0xbcf42bc69235780f,
    0x3ff9145b0b91ffc6,
    0x3d0b766e6aa0a1df,
    0x3ff93737b0cdc5e5,
    0x3cd565b633aaadee,
    0x3ff95a44cbc8520f,
    0x3ce44c91b60b1f8d,
    0x3ff97d829fde4e50,
    0x3d0a58fa485235a1,
    0x3ff9a0f170ca07ba,
    0x3cff6ff7608a3078,
    0x3ff9c49182a3f090,
    0xbce984806660caa6,
    0x3ff9e86319e32323,
    0xbce582eb35cac3f3,
    0x3ffa0c667b5de565,
    0x3d0125694bb46c7e,
    0x3ffa309bec4a2d33,
    0xbd038e88295250ef,
    0x3ffa5503b23e255d,
    0x3d099593455a26b5,
    0x3ffa799e1330b358,
    0xbd083bde4707301a,
    0x3ffa9e6b5579fdbf,
    0xbcfd72d3f1e40a93,
    0x3ffac36bbfd3f37a,
    0x3cfb3ad1802c5436,
    0x3ffae89f995ad3ad,
    0xbd0445b6038d7018,
    0x3ffb0e07298db666,
    0x3d07c789b4248453,
    0x3ffb33a2b84f15fb,
    0x3ccf667a98d32ac1,
    0x3ffb59728de5593a,
    0x3d0801f60c88f9bd,
    0x3ffb7f76f2fb5e47,
    0x3ce1eb0404780ad1,
    0x3ffba5b030a1064a,
    0x3d09df3f08eda153,
    0x3ffbcc1e904bc1d2,
    0xbcee4bb29d39c3a3,
    0x3ffbf2c25bd71e09,
    0x3d0998b2be294a3f,
    0x3ffc199bdd85529c,
    0xbcec08f260a0042a,
    0x3ffc40ab5fffd07a,
    0xbd0647d6355e9b74,
    0x3ffc67f12e57d14b,
    0xbcfe1e92a1c04f0d,
    0x3ffc8f6d9406e7b5,
    0xbcdc920234dbf34d,
    0x3ffcb720dcef9069,
    0xbce0e49a8304ef1f,
    0x3ffcdf0b555dc3fa,
    0x3cf7dc824b04c033,
    0x3ffd072d4a07897c,
    0x3d06d9ab77ff22ef,
    0x3ffd2f87080d89f2,
    0x3d072904080a5c48,
    0x3ffd5818dcfba487,
    0xbcedc682d68358e2,
    0x3ffd80e316c98398,
    0x3cfaca05497de9c9,
    0x3ffda9e603db3285,
    0xbd05e51917091778,
    0x3ffdd321f301b460,
    0xbcfd2ec7bfc90fd9,
    0x3ffdfc97337b9b5f,
    0x3cfb2b6b3f445f87,
    0x3ffe264614f5a129,
    0x3d02277152860520,
    0x3ffe502ee78b3ff6,
    0xbcede1319abb2ae2,
    0x3ffe7a51fbc74c83,
    0xbcfc86cfb6cd46e4,
    0x3ffea4afa2a490da,
    0x3d070ed6ccceec4b,
    0x3ffecf482d8e67f1,
    0x3d05693ab0188765,
    0x3ffefa1bee615a27,
    0xbd063124664aaf80,
    0x3fff252b376bba97,
    0xbcfd19790d732ab4,
    0x3fff50765b6e4540,
    0xbd0309e68da0499f,
    0x3fff7bfdad9cbe14,
    0x3d05cc2651e079fb,
    0x3fffa7c1819e90d8,
    0xbcf0fa4931906b80,
    0x3fffd3c22b8f71f1,
    0xbccb71923d729650,
];

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_libm_f64;
