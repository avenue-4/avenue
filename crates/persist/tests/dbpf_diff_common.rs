//! Deterministic test inputs shared by the differential tests of the engine's DBPF and `RefPack` paths.

use framework::cast::*;

/// xorshift64*: a small seeded generator, so every run tests the same inputs.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.wrap::<u64>()).trunc::<usize>()
    }

    pub fn byte(&mut self) -> u8 {
        (self.next() >> 32).trunc::<u8>()
    }

    /// `n` incompressible bytes.
    pub fn noise(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }

    /// `n` bytes made of runs, short random stretches and copies of earlier output: every command kind of
    /// the compressor appears.
    pub fn mixed(&mut self, n: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n + 1100);
        while out.len() < n {
            match self.below(4) {
                0 => {
                    let (b, len) = (self.byte(), 1 + self.below(1100));
                    out.extend(std::iter::repeat_n(b, len));
                }
                1 => {
                    let len = 1 + self.below(200);
                    out.extend(self.noise(len));
                }
                _ if !out.is_empty() => {
                    let back = 1 + self.below(out.len().min(140_000));
                    let start = out.len() - back;
                    for i in 0..3 + self.below(1100) {
                        out.push(out[start + i]);
                    }
                }
                _ => out.push(self.byte()),
            }
        }
        out.truncate(n);
        out
    }
}

/// 64-bit FNV-1a, to pin the original implementation's output without storing it.
pub fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3))
}

pub const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;
