//! The `UTalk` (`MicroTalk`) speech decoder of `Sound`: `utalkinit`, `getbits`, `utalkdecode`, `readsamples`, `filter`.
//! A frame is 432 samples: 12 reflection coefficients (4 × 6-bit + 8 × 5-bit indices into `coeff_table`), then 4 sub-frames of 108 samples, each with an 8-bit pitch lag, 4-bit pitch gain, 6-bit fixed gain and the innovation (fixed or Huffman coded, optionally at half rate with the 6-tap interpolator). The reflection coefficients are interpolated in 4 steps of 1/4 over the frame (12, 12, 12 and 396 samples) through a 12-tap all-pole synthesis filter.
//! All arithmetic is single precision, evaluated in a fixed operation order; the constants are the exact float bit patterns used by the decoder.
//! The state is a flat 3400-byte image of `UTALKSTATE`, so out-of-range pitch lags read the same fields the format's layout defines.
//! Output samples are left in the state as `sample + 12582912.0f` (the data source keeps the low 17 bits).
//! Known divergence: the bit reader reads past the end of a truncated compressed buffer; here those bytes read as 0.

/// `coeff_table` (64 floats, exact bit patterns).
use framework::cast::*;
pub static COEFF_TABLE: [f32; 64] = [
    f32::from_bits(0x00000000),
    f32::from_bits(0xbf7f2cb6),
    f32::from_bits(0xbf7d8612),
    f32::from_bits(0xbf7bdf7f),
    f32::from_bits(0xbf7a38eb),
    f32::from_bits(0xbf789247),
    f32::from_bits(0xbf76ebb3),
    f32::from_bits(0xbf75450f),
    f32::from_bits(0xbf739e7c),
    f32::from_bits(0xbf6e45e5),
    f32::from_bits(0xbf67ab75),
    f32::from_bits(0xbf611117),
    f32::from_bits(0xbf5a76a7),
    f32::from_bits(0xbf53dc38),
    f32::from_bits(0xbf4d41d9),
    f32::from_bits(0xbf46a769),
    f32::from_bits(0xbf400cfa),
    f32::from_bits(0xbf39729b),
    f32::from_bits(0xbf32d82c),
    f32::from_bits(0xbf2baebc),
    f32::from_bits(0xbf1e79ee),
    f32::from_bits(0xbf11450f),
    f32::from_bits(0xbf041041),
    f32::from_bits(0xbeedb6e5),
    f32::from_bits(0xbed34d27),
    f32::from_bits(0xbeb8e38a),
    f32::from_bits(0xbe9e79ee),
    f32::from_bits(0xbe841052),
    f32::from_bits(0xbe534d27),
    f32::from_bits(0xbe1e79ee),
    f32::from_bits(0xbdd34d6a),
    f32::from_bits(0xbd534ce4),
    f32::from_bits(0x00000000),
    f32::from_bits(0x3d534ce4),
    f32::from_bits(0x3dd34d6a),
    f32::from_bits(0x3e1e79ee),
    f32::from_bits(0x3e534d27),
    f32::from_bits(0x3e841052),
    f32::from_bits(0x3e9e79ee),
    f32::from_bits(0x3eb8e38a),
    f32::from_bits(0x3ed34d27),
    f32::from_bits(0x3eedb6e5),
    f32::from_bits(0x3f041041),
    f32::from_bits(0x3f11450f),
    f32::from_bits(0x3f1e79ee),
    f32::from_bits(0x3f2baebc),
    f32::from_bits(0x3f32d82c),
    f32::from_bits(0x3f39729b),
    f32::from_bits(0x3f400cfa),
    f32::from_bits(0x3f46a769),
    f32::from_bits(0x3f4d41d9),
    f32::from_bits(0x3f53dc38),
    f32::from_bits(0x3f5a76a7),
    f32::from_bits(0x3f611117),
    f32::from_bits(0x3f67ab75),
    f32::from_bits(0x3f6e45e5),
    f32::from_bits(0x3f739e7c),
    f32::from_bits(0x3f75450f),
    f32::from_bits(0x3f76ebb3),
    f32::from_bits(0x3f789247),
    f32::from_bits(0x3f7a38eb),
    f32::from_bits(0x3f7bdf7f),
    f32::from_bits(0x3f7d8612),
    f32::from_bits(0x3f7f2cb6),
];

/// `bitmask` (entries 0..8 are used).
pub static BITMASK: [u32; 12] = [0, 1, 3, 7, 15, 31, 63, 127, 255, 0, 0, 0];

/// `index_table`: [table][low byte of the bit buffer] → symbol.
pub static INDEX_TABLE: [[u8; 256]; 2] = [
    [
        4, 6, 5, 9, 4, 6, 5, 13, 4, 6, 5, 10, 4, 6, 5, 17, 4, 6, 5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 21, 4, 6, 5,
        9, 4, 6, 5, 13, 4, 6, 5, 10, 4, 6, 5, 18, 4, 6, 5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 25, 4, 6, 5, 9, 4, 6,
        5, 13, 4, 6, 5, 10, 4, 6, 5, 17, 4, 6, 5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 22, 4, 6, 5, 9, 4, 6, 5, 13, 4,
        6, 5, 10, 4, 6, 5, 18, 4, 6, 5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 0, 4, 6, 5, 9, 4, 6, 5, 13, 4, 6, 5, 10,
        4, 6, 5, 17, 4, 6, 5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 21, 4, 6, 5, 9, 4, 6, 5, 13, 4, 6, 5, 10, 4, 6, 5,
        18, 4, 6, 5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 26, 4, 6, 5, 9, 4, 6, 5, 13, 4, 6, 5, 10, 4, 6, 5, 17, 4, 6,
        5, 9, 4, 6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 22, 4, 6, 5, 9, 4, 6, 5, 13, 4, 6, 5, 10, 4, 6, 5, 18, 4, 6, 5, 9, 4,
        6, 5, 14, 4, 6, 5, 10, 4, 6, 5, 2,
    ],
    [
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 23, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 27,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 24, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 1,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 23, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 28,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 24, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 3,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 23, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 27,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 24, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 1,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 23, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 28,
        4, 11, 7, 15, 4, 12, 8, 19, 4, 11, 7, 16, 4, 12, 8, 24, 4, 11, 7, 15, 4, 12, 8, 20, 4, 11, 7, 16, 4, 12, 8, 3,
    ],
];

/// `decode_table`: (next table, bits used, value) per symbol.
pub static DECODE_TABLE: [(i32, i32, f32); 29] = [
    (1, 8, 0.0),
    (1, 7, 0.0),
    (0, 8, 0.0),
    (0, 7, 0.0),
    (0, 2, 0.0),
    (0, 2, -1.0),
    (0, 2, 1.0),
    (0, 3, -1.0),
    (0, 3, 1.0),
    (1, 4, -2.0),
    (1, 4, 2.0),
    (1, 3, -2.0),
    (1, 3, 2.0),
    (1, 5, -3.0),
    (1, 5, 3.0),
    (1, 4, -3.0),
    (1, 4, 3.0),
    (1, 6, -4.0),
    (1, 6, 4.0),
    (1, 5, -4.0),
    (1, 5, 4.0),
    (1, 7, -5.0),
    (1, 7, 5.0),
    (1, 6, -5.0),
    (1, 6, 5.0),
    (1, 8, -6.0),
    (1, 8, 6.0),
    (1, 7, -6.0),
    (1, 7, 6.0),
];

const C_HALF_1: f32 = f32::from_bits(0x3f18_ee49); // 0.59738594
const C_HALF_3: f32 = f32::from_bits(0xbdea_aefb); // -0.11459156
const C_HALF_5: f32 = f32::from_bits(0x3c93_b945); // 0.01803268
const C_PITCH_GAIN: f32 = f32::from_bits(0x3d88_8889); // 0.06666667 (1/15)
const C_GAIN_STEP: f32 = f32::from_bits(0x3a83_126f); // 0.001
const C_GAIN_BASE: f32 = f32::from_bits(0x3f85_1eb8); // 1.04
const MAGIC: f32 = 12582912.0;

/// Float index of the fields inside the UTALKSTATE image (offset 0x18 = 0).
pub const F_GAINS: usize = 0; // 0x18, 64 floats
pub const F_RC: usize = 64; // 0x118, 12 floats
pub const F_HIST: usize = 76; // 0x148, 12 floats (synthesis filter memory)
pub const F_EXC: usize = 88; // 0x178, 324 floats (excitation history)
pub const F_OUT: usize = 412; // 0x688, 432 floats (one frame)
pub const F_LEN: usize = 844; // (3400 - 0x18) / 4

/// UTALKSTATE (3400 bytes).
#[derive(Clone)]
pub struct UtalkState {
    /// f0: compressed data and read pointer.
    pub input: Vec<u8>,
    pub ptr: usize,
    /// f8: bit buffer, fc: bits in it.
    pub bitbuf: u32,
    pub bitcount: i32,
    /// f10: half-rate innovation flag.
    pub reduced_bw: u32,
    /// f14: first coefficient index below which the Huffman innovation is used.
    pub thresh: u32,
    /// Everything from 0x18 on.
    pub f: Box<[f32; F_LEN]>,
}

impl Default for UtalkState {
    fn default() -> Self {
        Self { input: Vec::new(), ptr: 0, bitbuf: 0, bitcount: 0, reduced_bw: 0, thresh: 0, f: Box::new([0.0; F_LEN]) }
    }
}

impl UtalkState {
    #[inline]
    fn byte(&mut self) -> u32 {
        let b = u32::from(self.input.get(self.ptr).copied().unwrap_or(0));
        self.ptr += 1;
        b
    }

    /// getbits(n).
    pub fn getbits(&mut self, n: i32) -> u32 {
        let v = BITMASK[n.wrap::<usize>()] & self.bitbuf;
        let rest = self.bitbuf >> n;
        self.bitbuf = rest;
        let c = self.bitcount - n;
        self.bitcount = c;
        if c <= 7 {
            self.bitbuf = (self.byte() << c) | rest;
            self.bitcount = c + 8;
        }
        v
    }

    /// Drops `n` bits (1 or 2) the way readsamples does inline.
    #[inline]
    fn drop_bits(&mut self, n: i32) {
        let c = self.bitcount;
        let rest = self.bitbuf >> n;
        self.bitbuf = rest;
        self.bitcount = c - n;
        if c <= 7 + n {
            self.bitbuf = rest | (self.byte() << (c - n));
            self.bitcount = c + 8 - n;
        }
    }
}

/// utalkinit(data, state).
pub fn utalkinit(input_bytes: &[u8], st: &mut UtalkState) {
    st.input = input_bytes.to_vec();
    st.bitbuf = u32::from(input_bytes.first().copied().unwrap_or(0));
    st.bitcount = 8;
    st.ptr = 1;
    st.reduced_bw = st.getbits(1);
    st.thresh = 32u32.wrapping_sub(st.getbits(4));
    st.f[F_GAINS] = (st.getbits(4) + 1).to_f32_lossy() * 8.0;
    let m = st.getbits(6).to_f32_lossy() * C_GAIN_STEP + C_GAIN_BASE;
    let mut g = st.f[F_GAINS];
    for i in 0..63 {
        st.f[F_GAINS + 1 + i] = g * m;
        g *= m;
    }
    for i in 0..12 {
        st.f[F_RC + i] = 0.0;
        st.f[F_HIST + i] = 0.0;
    }
    for i in 0..324 {
        st.f[F_EXC + i] = 0.0;
    }
}

/// readsamples(state, huffman, out, stride): 108 innovation samples written
/// at `tmp[at]`, `tmp[at + stride]`, … (`tmp` is the decoder's scratch).
fn readsamples(st: &mut UtalkState, huffman: bool, tmp: &mut [f32; 120], at: usize, stride: usize) {
    if !huffman {
        let mut i = 0usize;
        loop {
            match st.bitbuf & 3 {
                1 => {
                    tmp[at + i] = -2.0;
                    st.drop_bits(2);
                }
                3 => {
                    tmp[at + i] = 2.0;
                    st.drop_bits(2);
                }
                _ => {
                    tmp[at + i] = 0.0;
                    st.drop_bits(1);
                }
            }
            i += stride;
            if i >= 108 {
                return;
            }
        }
    }
    let mut table = 0usize;
    let mut pos: i32 = 0;
    let stride_i = stride.trunc::<i32>();
    loop {
        let remaining = 108 - pos;
        let run: i32;
        loop {
            let sym = INDEX_TABLE[table][(st.bitbuf & 0xFF) as usize] as usize;
            let (next, bits, value) = DECODE_TABLE[sym];
            let rest = st.bitbuf >> bits;
            st.bitbuf = rest;
            let c = st.bitcount - bits;
            st.bitcount = c;
            if c <= 7 {
                st.bitbuf = (st.byte() << c) | rest;
                st.bitcount = c + 8;
            }
            table = next.wrap::<usize>();
            if sym < 4 {
                if sym > 1 {
                    let mut r = st.getbits(6).cast_signed() + 7;
                    if r * stride_i + pos >= 109 {
                        r = remaining / stride_i;
                    }
                    if r <= 0 {
                        continue;
                    }
                    run = r;
                    break;
                }
                let mut n = 6;
                loop {
                    let b = st.getbits(1);
                    n += 1;
                    if b != 1 {
                        break;
                    }
                }
                let sign = st.getbits(1);
                tmp[at + pos.wrap::<usize>()] = if sign == 1 { n.to_f32_lossy() } else { -(n.to_f32_lossy()) };
                pos += stride_i;
                run = -1;
                break;
            }
            tmp[at + pos.wrap::<usize>()] = value;
            pos += stride_i;
            run = -1;
            break;
        }
        if run > 0 {
            for k in 0..run {
                tmp[at + (pos + k * stride_i).wrap::<usize>()] = 0.0;
            }
            pos += run * stride_i;
        }
        if pos >= 108 {
            return;
        }
    }
}

/// filter(state, start, blocks): reflection → LPC coefficients, then
/// `blocks` × 12 samples of the 12-tap synthesis filter over the frame
/// output starting at sample `start`.
fn filter(st: &mut UtalkState, start: usize, blocks: usize) {
    // reftolpc (inline in this copy of the codec).
    let mut b = [0.0f32; 12];
    b[0] = 1.0;
    b[1..12].copy_from_slice(&st.f[F_RC..F_RC + 11]);
    let rc11 = st.f[F_RC + 11];
    let mut t = [0.0f32; 12];
    let mut l = [0.0f32; 12];
    for i in 0..12 {
        let mut x = -(b[11] * rc11);
        for j in (0..=10).rev() {
            let r = st.f[F_RC + j];
            x -= r * b[j];
            b[j + 1] = r * x + b[j];
        }
        b[0] = x;
        t[i] = x;
        if i != 0 {
            for k in 0..i {
                x -= l[k] * t[i - 1 - k];
            }
        }
        l[i] = x;
    }
    // Synthesis: h[0] newest .. h[11] oldest at block start; sample n of a
    // block overwrites h[11 - n].
    for blk in 0..blocks {
        for n in 0..12 {
            let o = F_OUT + start + blk * 12 + n;
            let mut acc = l[0] * st.f[F_HIST + (12 - n) % 12] + st.f[o];
            // The taps start at the second coefficient; `k` is also part of the history index.
            for (k, &lk) in l.iter().enumerate().skip(1) {
                acc += lk * st.f[F_HIST + (12 + k - n) % 12];
            }
            st.f[F_HIST + 11 - n] = acc;
            st.f[o] = acc + MAGIC;
        }
    }
}

/// utalkdecode(state): decodes one 432-sample frame into the output area.
pub fn utalkdecode(st: &mut UtalkState) {
    let mut d = [0.0f32; 12];
    let c0 = st.getbits(6) as usize;
    let thresh = st.thresh;
    d[0] = (COEFF_TABLE[c0] - st.f[F_RC]) * 0.25;
    for i in 0..3 {
        let c = st.getbits(6) as usize;
        d[i + 1] = (COEFF_TABLE[c] - st.f[F_RC + 1 + i]) * 0.25;
    }
    let huffman = (c0.trunc::<u32>()) < thresh;
    for i in 0..8 {
        let c = st.getbits(5) as usize;
        d[i + 4] = (COEFF_TABLE[c + 16] - st.f[F_RC + 4 + i]) * 0.25;
    }
    // tmp[0..5] = l536, tmp[5..120] = l516 (115 floats).
    let mut tmp = [0.0f32; 120];
    for s in 0..4 {
        let base = 216 + 108 * s.trunc::<i32>();
        let lag = st.getbits(8).cast_signed();
        let pitch = st.getbits(4).to_f32_lossy();
        let gi = st.getbits(6) as usize;
        let mut gain = st.f[F_GAINS + gi];
        if st.reduced_bw == 0 {
            readsamples(st, huffman, &mut tmp, 5, 1);
        } else {
            let odd = st.getbits(1) as usize;
            let full = st.getbits(1);
            readsamples(st, huffman, &mut tmp, 5 + odd, 2);
            if full == 0 {
                for v in tmp.iter_mut().take(5) {
                    *v = 0.0;
                }
                for v in tmp.iter_mut().skip(113).take(5) {
                    *v = 0.0;
                }
                let mut prev = tmp[3 - odd];
                let mut next = tmp[9 - odd];
                let mut k: i32 = -2;
                while k < 106 {
                    let p = (8 - odd.trunc::<i32>() + k).wrap::<usize>();
                    let mid = (next + prev) * C_HALF_3;
                    prev = tmp[p - 1];
                    let total = (tmp[p + 1] + prev) * C_HALF_1 + mid;
                    next = tmp[p + 5];
                    tmp[p] = (tmp[p - 5] + next) * C_HALF_5 + total;
                    k += 2;
                }
                gain *= 0.5;
            } else {
                let mut k: i32 = -2;
                while k < 106 {
                    tmp[(k + 8 - odd.trunc::<i32>()).wrap::<usize>()] = 0.0;
                    k += 2;
                }
            }
        }
        let g = pitch * C_PITCH_GAIN;
        let src = (F_EXC.trunc::<i32>() + base - lag).wrap::<usize>();
        for i in 0..108 {
            st.f[F_OUT + 108 * s + i] = st.f[src + i] * g + tmp[5 + i] * gain;
        }
    }
    for i in 0..324 {
        st.f[F_EXC + i] = st.f[F_OUT + 108 + i];
    }
    for (start, blocks) in [(0usize, 1usize), (12, 1), (24, 1), (36, 33)] {
        for (i, x) in d.iter().enumerate() {
            st.f[F_RC + i] += *x;
        }
        filter(st, start, blocks);
    }
}
