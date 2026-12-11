//! The color space helpers of GraphicSystemInterface (`RGBToHSB`, `HSBToRGB`,
//! `RGBToHLS`, `HLSToRGB`, `RGBToCYM`, `CYMToRGB`, `RGBToCYMK`, `CYMKToRGB`), with the
//! original arithmetic: float or double where the game uses them,
//! truncating conversions, and its rescalings (hue in 0..255 is
//! degrees × 0.7083333 for HSB, ÷6 of a 0..1535 range for HLS).
//!
//! Behaviour is covered by `tests/colorspace.rs`.

use framework::cast::*;
#[inline]
fn max_min(r: u8, g: u8, b: u8) -> (u8, u8) {
    let mut mx = if g > r { g } else { r };
    let mut mn = if g < r { g } else { r };
    if mx < b {
        mx = b;
    }
    if mn > b {
        mn = b;
    }
    (mx, mn)
}

/// cvttss2si to 64 bits, then the low byte (how the original stores a
/// float into an unsigned char). NaN and out-of-range values give the
/// "integer indefinite" 0x8000000000000000, so a low byte of 0.
#[inline]
fn f2u8(v: f32) -> u8 {
    let i = if v.is_nan() || v >= 9.223372e18 || v < -9.223372e18 { i64::MIN } else { v.trunc_sat::<i64>() };
    i.trunc::<u8>()
}

/// cvttss2si to 32 bits (`HSBToRGB`'s sector, `HLSToRGB`'s channels): NaN and
/// out-of-range values give 0x80000000.
#[inline]
fn f2i32(v: f32) -> i32 {
    crate::draw::x86::cvttss2si(v)
}

/// RGBToHSB(u8 r, g, b, u8& h, u8& s, u8& b).
pub fn rgb_to_hsb_u8(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (mx, mn) = max_min(r, g, b);
    if mx == 0 {
        return (0, 0, 0);
    }
    let delta = mx.wrapping_sub(mn);
    let s = ((i32::from(mx) - i32::from(mn)).to_f32_lossy() * 255.0f32 / f32::from(mx)).trunc_sat::<i32>();
    let s8 = s.trunc::<u8>();
    if s8 == 0 {
        return (0, s8, mx);
    }
    let h = if mx == r {
        (i32::from(g) - i32::from(b)).to_f32_lossy() / f32::from(delta)
    } else if mx == g {
        (i32::from(b) - i32::from(r)).to_f32_lossy() / f32::from(delta) + 2.0
    } else {
        (i32::from(r) - i32::from(g)).to_f32_lossy() / f32::from(delta) + 4.0
    };
    let deg = h * 60.0;
    let deg = if deg < 0.0 { 360.0 + deg } else { deg };
    (f2u8(deg * 0.7083333f32), s8, mx)
}

/// RGBToHSB(u8 r, g, b, float& h, float& s, float& b). The saturation is
/// (max - min) / max truncated to an integer (0 or 1), as in the original.
pub fn rgb_to_hsb_f(r: u8, g: u8, b: u8, prev_h: f32) -> (f32, f32, f32) {
    let (m9, mut mn) = {
        let mx = if g > r { g } else { r };
        let mn = if g < r { g } else { r };
        (mx, mn)
    };
    let mx = if m9 >= b { m9 } else { b };
    if mn > b {
        mn = b;
    }
    let v = f32::from(mx);
    if mx == 0 {
        return (0.0, 0.0, v);
    }
    let s_int = ((v - f32::from(mn)) / v).trunc_sat::<i32>();
    let s = f32::from(s_int.trunc::<u8>());
    if s_int.trunc::<u8>() == 0 {
        return (0.0, s, v);
    }
    let delta = (i32::from(mx) - i32::from(mn)).to_f32_lossy();
    let mut h = prev_h;
    if mx == r {
        h = (i32::from(g) - i32::from(b)).to_f32_lossy() / delta;
    } else if mx == g {
        h = (i32::from(b) - i32::from(r)).to_f32_lossy() / delta + 2.0;
    } else if m9 <= b {
        h = (i32::from(r) - i32::from(g)).to_f32_lossy() / delta + 4.0;
    }
    let deg = h * 60.0;
    let h = if deg < 0.0 { deg + 360.0 } else { deg };
    (h, s, v)
}

/// The sector selection shared by both `HSBToRGB` versions (jump table of
/// the original: 0 → (v,t,p), 1 → (q,v,p), 2 → (p,v,t), 3 → (p,q,v),
/// 4 → (t,p,v), anything else → (v,p,q)).
#[inline]
fn hsb_sector(i: u32, v: f32, p: f32, q: f32, t: f32) -> (f32, f32, f32) {
    match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// HSBToRGB(u8 h, s, b): hue in 0..255 (÷ 42.666668 gives the sector).
pub fn hsb_to_rgb_u8(h: u8, s: u8, v: u8) -> (u8, u8, u8) {
    if s == 0 {
        return (v, v, v);
    }
    let hf = f32::from(h) / 42.666668f32;
    let sf = f32::from(s) / 255.0;
    let vf = f32::from(v) / 255.0;
    let i = f2i32(hf);
    let f = hf - i.to_f32_lossy();
    let p = (1.0 - sf) * vf;
    let q = (1.0 - sf * f) * vf;
    let t = (1.0 - sf * (1.0 - f)) * vf;
    let (r, g, b) = hsb_sector(i.cast_unsigned(), vf, p, q, t);
    (f2u8(r * 255.0), f2u8(g * 255.0), f2u8(b * 255.0))
}

/// HSBToRGB(float h°, s, b in 0..1).
pub fn hsb_to_rgb_f(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    if s == 0.0 {
        let x = f2u8(v * 255.0);
        return (x, x, x);
    }
    let hf = h / 60.0;
    let i = f2i32(hf);
    let f = hf - i.to_f32_lossy();
    let p = (1.0 - s) * v;
    let q = (1.0 - f * s) * v;
    let t = (1.0 - s * (1.0 - f)) * v;
    let (r, g, b) = hsb_sector(i.cast_unsigned(), v, p, q, t);
    (f2u8(r * 255.0), f2u8(g * 255.0), f2u8(b * 255.0))
}

/// RGBToHLS(u8 r, g, b, u8& h, u8& l, u8& s), in integer arithmetic.
pub fn rgb_to_hls_u8(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let (mx, mn) = max_min(r, g, b);
    let sum = u32::from(mx) + u32::from(mn);
    let l = (sum >> 1).trunc::<u8>();
    let delta = u32::from(mx) - u32::from(mn);
    if delta == 0 {
        return (0, l, 0);
    }
    let div = if sum < 256 { sum } else { 510 - sum };
    let s = (delta.cast_signed() / div.cast_signed()).trunc::<u8>();
    let h = if mx == r {
        (i32::from(g) - i32::from(b)) / delta.cast_signed()
    } else if mx == g {
        (i32::from(b) - i32::from(r)) / delta.cast_signed() + 512
    } else {
        (i32::from(r) - i32::from(g)) / delta.cast_signed() + 1024
    };
    ((h / 6).trunc::<u8>(), l, s)
}

/// RGBToHLS(u8 r, g, b, float& h, float& l, float& s).
pub fn rgb_to_hls_f(r: u8, g: u8, b: u8, prev_h: f32) -> (f32, f32, f32) {
    let m9 = if g > r { g } else { r };
    let mut mn = if g < r { g } else { r };
    let mx = if m9 >= b { m9 } else { b };
    if mn > b {
        mn = b;
    }
    let sum = i32::from(mx) + i32::from(mn);
    let delta = i32::from(mx) - i32::from(mn);
    let sumf = sum.to_f32_lossy();
    let l = sumf / 510.0;
    if mx == mn {
        return (0.0, l, 0.0);
    }
    let d = f64::from(delta.to_f32_lossy());
    let denom = if l < 128.0 { f64::from(sumf) * 255.0 } else { f64::from(sumf) / -255.0 + 2.0 };
    let s = (d / denom).to_f32_lossy();
    let mut h = prev_h;
    if mx == r {
        h = (f64::from(i32::from(g) - i32::from(b)) / (d * 255.0)).to_f32_lossy();
    } else if mx == g {
        h = (f64::from(i32::from(b) - i32::from(r)) / (d * 255.0) + 2.0).to_f32_lossy();
    } else if m9 <= b {
        h = (f64::from(i32::from(r) - i32::from(g)) / (d * 255.0) + 4.0).to_f32_lossy();
    }
    let deg = h * 60.0;
    let h = if deg < 0.0 { deg + 360.0 } else { deg };
    (h, l, s)
}

/// One channel of `HLSToRGB`: value for hue `x` (degrees) between m1 and m2.
#[inline]
fn hls_channel(m1: f32, m2: f32, x: f32) -> f32 {
    if x < 60.0 {
        ((f64::from(m1) + f64::from((m2 - m1) * x) / 60.0) * 255.0).to_f32_lossy()
    } else if x < 180.0 {
        255.0 * m2
    } else if x < 240.0 {
        let d = f64::from(m2 - m1);
        (((240.0 - f64::from(x)) * d / 60.0 + f64::from(m1)) * 255.0).to_f32_lossy()
    } else {
        255.0 * m1
    }
}

/// HLSToRGB(u8 h, l, s).
pub fn hls_to_rgb_u8(h: u8, l: u8, s: u8) -> (u8, u8, u8) {
    if s == 0 {
        return (l, l, l);
    }
    let lf = f64::from(l) / 255.0;
    let sf = f64::from(s) / 255.0;
    let m2d = if lf < 0.5 { (sf + 1.0) * lf } else { lf + sf - sf * lf };
    let m1 = (lf + lf - m2d).to_f32_lossy();
    let m2 = m2d.to_f32_lossy();
    let hd = f64::from(h) * 360.0 * 0.00390625;
    let r_h = (120.0 + hd).to_f32_lossy();
    let r_h = if 360.0 < r_h { -360.0 + r_h } else { r_h };
    let r = f2i32(hls_channel(m1, m2, r_h)).trunc::<u8>();
    let g_h = hd.to_f32_lossy();
    let g_h = if 360.0 < g_h { -360.0 + g_h } else { g_h };
    let g = f2i32(hls_channel(m1, m2, g_h)).trunc::<u8>();
    let mut b_h = (hd + -120.0).to_f32_lossy();
    if b_h > 360.0 {
        b_h += -360.0;
    } else if b_h < 0.0 {
        b_h += 360.0;
    }
    let b = f2i32(hls_channel(m1, m2, b_h)).trunc::<u8>();
    (r, g, b)
}

/// HLSToRGB(float h°, l, s).
pub fn hls_to_rgb_f(h: f32, l: f32, s: f32) -> (u8, u8, u8) {
    if s.abs() < 0.001 {
        let v = f2i32(l * 255.0).trunc::<u8>();
        return (v, v, v);
    }
    let m2 = if l <= 0.5 { (s + 1.0) * l } else { l + s - s * l };
    let m1 = l + l - m2;
    let mut rh = 120.0 + h;
    if rh > 360.0 {
        rh += -360.0;
    } else if rh < 0.0 {
        rh += 360.0;
    }
    let r = f2i32(hls_channel(m1, m2, rh)).trunc::<u8>();
    let gh = if h > 360.0 {
        -360.0 + h
    } else if h < 0.0 {
        360.0 + h
    } else {
        h
    };
    let g = f2i32(hls_channel(m1, m2, gh)).trunc::<u8>();
    let mut bh = h + -120.0;
    if bh > 360.0 {
        bh += -360.0;
    } else if bh < 0.0 {
        bh += 360.0;
    }
    let b = f2i32(hls_channel(m1, m2, bh)).trunc::<u8>();
    (r, g, b)
}

/// `RGBToCYM` and `CYMToRGB`: one's complement of each channel.
pub fn rgb_to_cym(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    (!r, !g, !b)
}
pub fn cym_to_rgb(c: u8, m: u8, y: u8) -> (u8, u8, u8) {
    (!c, !m, !y)
}

/// `RGBToCYMK`: K is min(r, g, b) (sic: of the RGB values, not of the
/// complements), subtracted from each complement with wrapping bytes.
pub fn rgb_to_cymk(r: u8, g: u8, b: u8) -> (u8, u8, u8, u8) {
    let min_rg = if g < r { g } else { r };
    let k = if min_rg <= b { min_rg } else { b };
    ((!r).wrapping_sub(k), (!g).wrapping_sub(k), (!b).wrapping_sub(k), k)
}

/// `CYMKToRGB`: ~(c + k) per channel, with wrapping bytes.
pub fn cymk_to_rgb(c: u8, m: u8, y: u8, k: u8) -> (u8, u8, u8) {
    (!(c.wrapping_add(k)), !(m.wrapping_add(k)), !(y.wrapping_add(k)))
}
