use crate::globals::{SNDIRANDSEED, SNDIRANDSEEDORIG};
use crate::mem::Mem;

/// Seeds the generator: each of the six seed words is its original value plus `seed`.
pub fn sndi_randomseed(m: &mut Mem, seed: u32) {
    for i in 0..6u64 {
        let v = m.r32(SNDIRANDSEEDORIG + 4 * i).wrapping_add(seed);
        m.w32(SNDIRANDSEED + 4 * i, v);
    }
}

/// Returns the next random value with a lagged add-with-carry over the six state words of `SNDIRANDSEED`: w4 += w5; w3 += w4 + c; w2 += w3 + c; w1 += w2 + c; w0 += w1 + c, where each carry is detected by an unsigned comparison after the add.
/// Then w5 is incremented, with the increment rippling up through w4..w0 while a word wraps to 0. Returns w0 after the ripple.
pub fn isnd_random(m: &mut Mem) -> u32 {
    let w = |i: u64| SNDIRANDSEED + 4 * i;
    let w5 = m.r32(w(5));
    let w4o = m.r32(w(4));
    let w4 = w4o.wrapping_add(w5);
    let c = u32::from(w4 < w4o); // setb | (ecx < eax): both the carry of the add
    m.w32(w(4), w4);
    let w3o = m.r32(w(3));
    let w3 = w3o.wrapping_add(w4).wrapping_add(c);
    let w2o = m.r32(w(2));
    let w2 = w3.wrapping_add(w2o).wrapping_add(u32::from(w3 < w3o));
    m.w32(w(3), w3);
    let w1o = m.r32(w(1));
    let w1 = w2.wrapping_add(w1o).wrapping_add(u32::from(w2 < w2o));
    m.w32(w(2), w2);
    let w0o = m.r32(w(0));
    let mut w0 = w0o.wrapping_add(w1).wrapping_add(u32::from(w1 < w1o));
    m.w32(w(1), w1);
    m.w32(w(0), w0);
    let n5 = w5.wrapping_add(1);
    m.w32(w(5), n5);
    if n5 != 0 {
        return w0;
    }
    let n4 = w4.wrapping_add(1);
    m.w32(w(4), n4);
    if n4 != 0 {
        return w0;
    }
    let n3 = w3.wrapping_add(1);
    m.w32(w(3), n3);
    if n3 != 0 {
        return w0;
    }
    let n2 = w2.wrapping_add(1);
    m.w32(w(2), n2);
    if n2 != 0 {
        return w0;
    }
    let n1 = w1.wrapping_add(1);
    m.w32(w(1), n1);
    if n1 != 0 {
        return w0;
    }
    w0 = w0.wrapping_add(1);
    m.w32(w(0), w0);
    w0
}

#[cfg(test)]
mod tests;
