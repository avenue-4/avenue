//! `LinearRandomIterator` visits 0..N in a pseudo-random order, either through a shuffled vector (`mode == 0`) or by stepping through the range with a prime number (`mode != 0`).

/// Table of 70 shorts holding prime numbers. Index 70 lies just past the end of the table and holds -512.
/// `reset` reads that index when N = 130444 = 4 * 32611 (the ceiling), and the value read is used as the step. The read is kept outside the table on purpose.
use framework::cast::*;
const K_PRIME_NUMBERS: [i16; 71] = [
    1, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97, 101, 103, 107, 109,
    113, 179, 211, 257, 307, 373, 479, 577, 641, 719, 857, 977, 1063, 1237, 1471, 1663, 1993, 2221, 2539, 2909, 3259,
    3733, 4507, 5281, 5861, 6481, 6947, 7573, 9013, 10103, 12227, 15683, 17431, 19801, 21569, 23633, 26003, 27529,
    29683, 32051, 32611, -512,
];

/// When N is 0, `start` and `step` are zeroed together.
/// Both are 32-bit integers.
#[derive(Default, Debug, Clone)]
pub struct LinearRandomIterator {
    /// Set to 1 after Reset, and to 2 when N is 0.
    pub state: u8,
    /// 0 means the vector is shuffled; any other value means a prime step.
    pub mode: u8,
    /// Whether the vector needs to be rebuilt.
    pub needs_rebuild: u8,
    /// A list of unsigned 32-bit integers.
    pub vector_8: Vec<u32>,
    /// N, the number of values in the sequence.
    pub count: u32,
    /// The current position in the sequence.
    pub position: u32,
    /// Starting index, the result of `rand()` modulo N.
    pub start: i32,
    /// Step size, a prime number.
    pub step: i32,
}

impl LinearRandomIterator {
    /// `reset(shuffle)` consumes the global `std::random_shuffle` generator in vector mode and `rand()` in prime mode. The order of these calls is fixed and must be preserved so the sequence matches exactly.
    pub fn reset(&mut self, shuffle: bool) {
        self.state = 1;
        self.position = 0;
        if self.count == 0 {
            self.state = 2;
            self.start = 0;
            self.step = 0;
            self.needs_rebuild = 1;
            return;
        }
        if self.mode == 0 {
            if self.vector_8.len() as u64 != u64::from(self.count) {
                // // The new size is N read as a signed value; N of 2^31 or more overflows, as it did in
                // the original.
                self.vector_8.resize(i64::from(self.count.cast_signed()).wrap::<usize>(), 0);
                self.needs_rebuild = 1;
            } else if self.needs_rebuild == 0 {
                if shuffle {
                    framework::libcxx::random_shuffle(&mut self.vector_8);
                }
                return;
            }
            let mut i: i64 = 0;
            while i < i64::from(self.count.cast_signed()) {
                self.vector_8[i.wrap::<usize>()] = i.trunc::<u32>();
                i += 1;
            }
            if shuffle {
                framework::libcxx::random_shuffle(&mut self.vector_8);
            }
            return;
        }
        let mut n = self.count.cast_signed();
        let prime_idx: usize = if n < 29 {
            0
        } else if n < 71 {
            10
        } else if n < 113 {
            20
        } else if n < 857 {
            30
        } else if n < 3259 {
            40
        } else if n < 12227 {
            50
        } else {
            if n >= 130444 {
                self.count = 130444;
                n = 130444;
            }
            60
        };
        let quarter = n / 4;
        // primeiro primo >= N/4 a partir da faixa
        let mut i = prime_idx;
        while quarter > i32::from(K_PRIME_NUMBERS[i]) {
            i += 1;
        }
        // the first one that does not divide N (up to index 69; after that, what it read stays)
        let mut prime;
        loop {
            prime = i32::from(K_PRIME_NUMBERS[i]);
            let candidate = n.wrapping_rem(prime);
            if i.trunc::<u32>() > 69 {
                break;
            }
            i += 1;
            if candidate != 0 {
                break;
            }
        }
        self.step = prime;
        if !shuffle {
            return;
        }
        let r = framework::libc_rand::rand();
        self.start = r.wrapping_rem(self.count.cast_signed());
    }
}
