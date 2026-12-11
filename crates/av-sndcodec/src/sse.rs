//! Scalar SSE float arithmetic with the x86 NaN rules, so results are bit-exact on any host
//! (aarch64 produces the positive default NaN 0x7fc00000 and prefers signaling NaNs; x86 does
//! not): `op dst, src` returns the quieted `dst` when it is a NaN, else the quieted `src` when it
//! is, else the result, where an invalid operation (inf - inf, 0 * inf, 0/0) gives the x86 default
//! NaN 0xffc00000. Arguments are in the instruction's order: `addss(dst, src)`.

const DEFAULT_NAN: u32 = 0xffc0_0000;

#[inline]
fn pick(a: f32, b: f32, r: f32) -> f32 {
    if a.is_nan() {
        return f32::from_bits(a.to_bits() | 0x0040_0000);
    }
    if b.is_nan() {
        return f32::from_bits(b.to_bits() | 0x0040_0000);
    }
    if r.is_nan() { f32::from_bits(DEFAULT_NAN) } else { r }
}

/// `addss src, dst` (AT&T): dst + src.
#[inline]
pub fn addss(dst: f32, src: f32) -> f32 {
    pick(dst, src, dst + src)
}
/// `subss src, dst`: dst - src.
#[inline]
pub fn subss(dst: f32, src: f32) -> f32 {
    pick(dst, src, dst - src)
}
/// `mulss src, dst`: dst * src.
#[inline]
pub fn mulss(dst: f32, src: f32) -> f32 {
    pick(dst, src, dst * src)
}
/// `divss src, dst`: dst / src.
#[inline]
pub fn divss(dst: f32, src: f32) -> f32 {
    pick(dst, src, dst / src)
}

pub use framework::x86::cvttss2si;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cvttss2si_indefinite() {
        assert_eq!(cvttss2si(-1.9), -1);
        assert_eq!(cvttss2si(2.9), 2);
        assert_eq!(cvttss2si(f32::NAN), i32::MIN);
        assert_eq!(cvttss2si(3e9), i32::MIN);
        assert_eq!(cvttss2si(-2_147_483_648.0), i32::MIN);
        assert_eq!(cvttss2si(-3e9), i32::MIN);
    }
    #[test]
    fn x86_nan_rules() {
        let inf = f32::INFINITY;
        assert_eq!(addss(inf, -inf).to_bits(), 0xffc0_0000);
        assert_eq!(mulss(0.0, inf).to_bits(), 0xffc0_0000);
        assert_eq!(divss(0.0, 0.0).to_bits(), 0xffc0_0000);
        let qa = f32::from_bits(0x7fc0_0001);
        let sb = f32::from_bits(0xff80_0002); // signaling
        assert_eq!(addss(qa, sb).to_bits(), 0x7fc0_0001, "dst NaN wins even over a signaling src");
        assert_eq!(subss(1.0, sb).to_bits(), 0xffc0_0002, "src NaN quieted");
        assert_eq!(mulss(2.0, 3.0), 6.0);
        assert_eq!(subss(2.0, 3.0), -1.0);
    }
}
