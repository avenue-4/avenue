//! MUT (`MicroTalk`) speech decoder used by the mixer's MUT unpack filters. This is a separate copy of the codec from the `Sound` one, with its own state layout and output bias.
//! A frame is 432 samples: 12 reflection coefficients (4 x 6-bit + 8 x 5-bit indices into `coeff_table`), then 4 sub-frames of 108 samples, each with an 8-bit pitch lag, a 4-bit pitch gain, a 6-bit fixed gain, a parity bit and a "full rate" bit, and 54 innovation samples (at one parity; the other parity is interpolated or zero). The coefficients move to the new frame in 4 steps of 1/4 (12, 12, 12 and 396 samples) through a 12-tap all-pole synthesis filter.
//! The state (`UTALKSTATE`, [`utalk::SIZE`] bytes) lives in library memory and is accessed at fixed offsets, so out-of-range pitch lags read the neighbouring fields. Arithmetic is single precision, in a fixed operation order. Edge streams (e.g. all ones: pitch lags that read the gain table, gains near 60000) overflow the synthesis filter to inf and then NaN; the filter and the excitation sum go through the [`crate::sse`] helpers so an invalid operation gives the x86 default NaN (0xffc00000). The other operands cannot be NaN (`reftolpc` only sees the coefficients, `interpolate` small integers) and no negation reaches a NaN, so the only NaN value is that one and operand order cannot change it.

use crate::mem::{Mem, SndPtr};
use crate::sse::{addss, mulss};
use crate::tables::{MUT_BITMASK, MUT_COEFF_TABLE, MUT_DECODE_TABLE, MUT_INDEX_TABLE};
use framework::cast::*;

/// Field offsets within `UTALKSTATE`, as used by `initmut` and `decodemut`.
pub mod utalk {
    /// u8*: the next input byte.
    pub const PTR: u64 = 0x00;
    /// u32: the bit buffer (low bits first).
    pub const BITS: u64 = 0x08;
    /// i32: the number of valid bits in it.
    pub const NBITS: u64 = 0x0c;
    /// i32: `32 - getbits(4)`: a frame whose first coefficient index is below it has Huffman
    /// coded innovation.
    pub const HUFFTHRESH: u64 = 0x10;
    /// f32[64]: the fixed gain table.
    pub const GAINS: u64 = 0x14;
    /// f32[12]: the current reflection coefficients.
    pub const RC: u64 = 0x114;
    /// f32[12]: the synthesis filter memory.
    pub const MEM: u64 = 0x144;
    /// f32[324]: the excitation history (the last 3 sub-frames).
    pub const EXC: u64 = 0x174;
    /// f32[432]: the decoded frame.
    pub const OUT: u64 = 0x684;
    pub const SIZE: u64 = 0xd44;
}

#[inline]
fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

/// Drops `n` bits from the bit reader; when fewer than 8 remain, refills one byte above them.
pub fn discardbits(m: &mut Mem, st: SndPtr, n: i32) {
    let v = m.r32(st + utalk::BITS).wrapping_shr(n.cast_unsigned());
    m.w32(st + utalk::BITS, v);
    let c = m.ri32(st + utalk::NBITS).wrapping_sub(n);
    m.wi32(st + utalk::NBITS, c);
    if c <= 7 {
        let p = m.r64(st + utalk::PTR);
        let b = u32::from(m.r8(p)).wrapping_shl(c.cast_unsigned()) | v;
        m.w32(st + utalk::BITS, b);
        m.w64(st + utalk::PTR, p.wrapping_add(1));
        m.wi32(st + utalk::NBITS, c + 8);
    }
}

/// Returns the low `n` (0..=8) bits of the buffer, then drops them as [`discardbits`].
pub fn getbits(m: &mut Mem, st: SndPtr, n: i32) -> i32 {
    let v = m.r32(st + utalk::BITS);
    let r = (MUT_BITMASK[n.wrap::<usize>()] & v).cast_signed();
    discardbits(m, st, n);
    r
}

/// Reads the 54 innovation samples of a sub-frame into `out[0], out[2], .., out[106]`. Without Huffman coding each is 2 bits (`01` -2, `11` +2) or 1 bit (`0` 0); with it, symbols of the two-table Huffman code: values, escapes (a unary magnitude from 7 up and a sign bit) and zero runs of `getbits(6) + 7` samples, clipped to the end of the sub-frame. A run that clips to nothing reads the next symbol without re-checking the run limit.
pub fn readsamples(m: &mut Mem, st: SndPtr, huff: i32, out: &mut [f32]) {
    if huff == 0 {
        let mut i: usize = 0;
        while i < 108 {
            let n = match m.r32(st + utalk::BITS) & 3 {
                1 => {
                    out[i] = -2.0;
                    2
                }
                3 => {
                    out[i] = 2.0;
                    2
                }
                _ => {
                    out[i] = 0.0;
                    1
                }
            };
            discardbits(m, st, n);
            i += 2;
        }
        return;
    }
    let mut table: i32 = 0;
    let mut pos: i32 = 0;
    let symbol = |m: &mut Mem, table: &mut i32| -> usize {
        let sym =
            MUT_INDEX_TABLE[(i64::from(*table) * 256 + i64::from(m.r8(st + utalk::BITS))).wrap::<usize>()] as usize;
        *table = MUT_DECODE_TABLE[sym * 3].cast_signed();
        discardbits(m, st, MUT_DECODE_TABLE[sym * 3 + 1].cast_signed());
        sym
    };
    'outer: while pos < 108 {
        let mut sym = symbol(m, &mut table);
        if sym <= 3 {
            let left = (108 - pos) >> 1;
            loop {
                if sym > 1 {
                    let r = getbits(m, st, 6);
                    let mut run = r + 7;
                    if pos + r * 2 + 14 > 108 {
                        run = left;
                    }
                    if run > 0 {
                        for k in 0..run {
                            out[(pos + 2 * k).wrap::<usize>()] = 0.0;
                        }
                        pos += 2 * run;
                        continue 'outer;
                    }
                } else {
                    let mut mag = 6;
                    loop {
                        let b = getbits(m, st, 1);
                        mag += 1;
                        if b != 1 {
                            break;
                        }
                    }
                    let sign = getbits(m, st, 1);
                    out[pos.wrap::<usize>()] = (if sign == 1 { mag } else { -mag }).to_f32_lossy();
                    pos += 2;
                    continue 'outer;
                }
                sym = symbol(m, &mut table);
                if sym >= 4 {
                    break;
                }
            }
        }
        out[pos.wrap::<usize>()] = f(MUT_DECODE_TABLE[sym * 3 + 2]);
        pos += 2;
    }
}

/// Starts the bit reader on `data` and skips one bit. Reads the Huffman threshold (`32 - 4 bits`), the base gain (`(4 bits + 1) * 8`) and the gain ratio (`6 bits * 0.001 + 1.04`). Fills the 64-entry geometric gain table and clears the coefficients, the filter memory and the excitation history.
pub fn initmut(m: &mut Mem, input_ptr: SndPtr, st: SndPtr) {
    let b = u32::from(m.r8(input_ptr));
    m.w32(st + utalk::BITS, b);
    m.wi32(st + utalk::NBITS, 8);
    m.w64(st + utalk::PTR, input_ptr.wrapping_add(1));
    getbits(m, st, 1);
    let t = getbits(m, st, 4);
    m.wi32(st + utalk::HUFFTHRESH, 32 - t);
    let g = (getbits(m, st, 4).cast_unsigned()).wrapping_add(1);
    m.wf32(st + utalk::GAINS, g.to_f32_lossy() * f(0x4100_0000));
    let r = (getbits(m, st, 6).cast_unsigned().to_f32_lossy()) * f(0x3a83_126f) + f(0x3f85_1eb8);
    let mut v = m.rf32(st + utalk::GAINS);
    for k in 0..63u64 {
        v *= r;
        m.wf32(st + utalk::GAINS + 4 + 4 * k, v);
    }
    m.memset(st + utalk::RC, 0, 48);
    m.memset(st + utalk::MEM, 0, 48);
    m.memset(st + utalk::EXC, 0, 1296);
}

/// The half-rate innovation: every even sample `a[0], a[2], .., a[106]` is computed from its six odd neighbours (taps 0.59738594, -0.11459156, 0.01803268). `a` is `buf[base..]`; the code reads `a[-5]`.
pub fn interpolate(buf: &mut [f32], base: usize) {
    let a = |i: i64| (base.wrap::<i64>() + i).wrap::<usize>();
    let mut left = buf[a(-3)];
    let mut right = buf[a(3)];
    let mut i: i64 = 0;
    while i <= 107 {
        let outer_sum = (right + left) * f(0xbdea_aefb);
        left = buf[a(i - 1)];
        let mid_term = (buf[a(i + 1)] + left) * f(0x3f18_ee49) + outer_sum;
        right = buf[a(i + 5)];
        buf[a(i)] = (buf[a(i - 5)] + right) * f(0x3c93_b945) + mid_term;
        i += 2;
    }
}

/// Converts the 12 reflection coefficients `rc` to the 12 direct-form predictor coefficients, running the lattice on an impulse.
pub fn reftolpc(rc: &[f32; 12], lpc: &mut [f32; 12]) {
    let mut b = [0.0f32; 12];
    b[0] = 1.0;
    b[1..12].copy_from_slice(&rc[0..11]);
    let mut t = [0.0f32; 13];
    for i in 0..12 {
        let mut x = -(rc[11] * b[11]);
        for j in (0..=10).rev() {
            x -= rc[j] * b[j];
            b[j + 1] = rc[j] * x + b[j];
        }
        b[0] = x;
        t[i + 1] = x;
        for k in 0..i {
            x -= lpc[k] * t[i - k];
        }
        lpc[i] = x;
    }
}

/// Runs the 12-tap all-pole synthesis filter in place over `blocks` x 12 samples of the frame, starting at sample `start`, with the predictor of the current reflection coefficients. The filter memory is a ring of 12: sample `n` of a block takes `mem[(12 - n) % 12]` first and overwrites `mem[11 - n]`. The 12 samples are unrolled, each a left-to-right sum.
pub fn filter(m: &mut Mem, st: SndPtr, start: i32, blocks: i32) {
    let mut rc = [0.0f32; 12];
    for (k, r) in rc.iter_mut().enumerate() {
        *r = m.rf32(st + utalk::RC + 4 * k as u64);
    }
    let mut l = [0.0f32; 12];
    reftolpc(&rc, &mut l);
    let mut o = st + utalk::OUT + (i64::from(start) * 4).cast_unsigned();
    let h = |k: usize| st + utalk::MEM + 4 * k as u64;
    let mut blk = 0;
    while blk < blocks {
        for n in 0..12usize {
            let mut acc = addss(mulss(l[0], m.rf32(h((12 - n) % 12))), m.rf32(o + 4 * n as u64));
            for (k, &lk) in l.iter().enumerate().skip(1) {
                acc = addss(acc, mulss(lk, m.rf32(h((12 + k - n) % 12))));
            }
            m.wf32(h(11 - n), acc);
            m.wf32(o + 4 * n as u64, acc);
        }
        o += 48;
        blk += 1;
    }
}

/// Decodes one 432-sample frame into [`utalk::OUT`]. The scratch is two adjacent arrays (`float[5]` then `float[115]`) laid out as one buffer of 120; zeroing the other parity runs from the first into the second.
pub fn decodemut(m: &mut Mem, st: SndPtr) {
    let mut d = [0.0f32; 12];
    let c0 = getbits(m, st, 6);
    let thresh = m.ri32(st + utalk::HUFFTHRESH);
    d[0] = (f(MUT_COEFF_TABLE[c0.wrap::<usize>()]) - m.rf32(st + utalk::RC)) * 0.25;
    for k in 0..3u64 {
        let c = getbits(m, st, 6).cast_unsigned();
        d[k.wrap::<usize>() + 1] = (f(MUT_COEFF_TABLE[c as usize]) - m.rf32(st + 0x118 + 4 * k)) * 0.25;
    }
    let huff = i32::from(c0 < thresh);
    for k in 0..8u64 {
        let c = getbits(m, st, 5).cast_unsigned() + 16;
        d[k.wrap::<usize>() + 4] = (f(MUT_COEFF_TABLE[c as usize]) - m.rf32(st + 0x124 + 4 * k)) * 0.25;
    }
    // buf[0..5] = the float[5], buf[5..120] = the float[115].
    let mut buf = [0.0f32; 120];
    let mut base: i32 = 216;
    let mut out = st + utalk::OUT;
    for _ in 0..4 {
        let lag = getbits(m, st, 8);
        let pg = getbits(m, st, 4).cast_unsigned().to_f32_lossy();
        let gi = u64::from(getbits(m, st, 6).cast_unsigned());
        let mut gain = m.rf32(st + utalk::GAINS + 4 * gi);
        let odd = getbits(m, st, 1);
        let full = getbits(m, st, 1);
        readsamples(m, st, huff, &mut buf[(5 + odd).wrap::<usize>()..]);
        if full == 0 {
            buf[0..5].fill(0.0);
            buf[113..118].fill(0.0);
            interpolate(&mut buf, (6 - odd).wrap::<usize>());
            gain *= 0.5;
        } else {
            let mut k: i64 = -2;
            while k < 106 {
                buf[(i64::from(6 - odd) + k + 2).wrap::<usize>()] = 0.0;
                k += 2;
            }
        }
        let g = pg * f(0x3d88_8889);
        let src = (st + utalk::EXC).wrapping_add((i64::from(base - lag) * 4).cast_unsigned());
        for i in 0..108u64 {
            let v = addss(mulss(buf[5 + i.wrap::<usize>()], gain), mulss(m.rf32(src.wrapping_add(4 * i)), g));
            m.wf32(out + 4 * i, v);
        }
        base += 108;
        out += 432;
    }
    m.memcpy(st + utalk::EXC, st + utalk::OUT + 432, 1296);
    for (start, blocks) in [(0, 1), (12, 1), (24, 1), (36, 33)] {
        for (k, dk) in d.iter().enumerate() {
            let a = st + utalk::RC + 4 * k as u64;
            let v = addss(m.rf32(a), *dk);
            m.wf32(a, v);
        }
        filter(m, st, start, blocks);
    }
}

#[cfg(test)]
mod tests;
