//! CRC24 and CRC32 hash functions.
//! CRC24: polynomial 0x1864CFB, init 0xB704CE (11994318), bit-shift left
//! CRC32: polynomial 0x4C11DB7, init 0xFFFFFFFF, bit-shift left
const CRC24_POLY: u32 = 0x1864CFB;
const CRC24_INIT: u32 = 0x00B704CE; // 11994318
const CRC32_POLY: u32 = 0x04C11DB7;
const CRC32_INIT: u32 = 0xFFFFFFFF;

const fn build_crc24_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0u32;
    while i < 256 {
        let mut v = i << 16;
        let mut j = 0;
        while j < 8 {
            let shifted = v << 1;
            if shifted & 0x100_0000 != 0 {
                v = shifted ^ CRC24_POLY;
            } else {
                v = shifted;
            }
            j += 1;
        }
        table[i as usize] = v;
        i += 1;
    }
    table
}

const fn build_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0u32;
    while i < 256 {
        let mut v = i << 24;
        let mut j = 0;
        while j < 8 {
            let shifted = v << 1;
            // Original: `if (v7 < 0)` — checks sign bit (bit 31)
            if v & 0x80000000 != 0 {
                v = shifted ^ CRC32_POLY;
            } else {
                v = shifted;
            }
            j += 1;
        }
        table[i as usize] = v;
        i += 1;
    }
    table
}

static CRC24_TABLE: [u32; 256] = build_crc24_table();
#[cfg(test)]
static CRC32_TABLE: [u32; 256] = build_crc32_table();

/// Eight derived tables for slice-by-8: table `k` advances a byte through `k` extra zero bytes.
const fn build_crc32_slices() -> [[u32; 256]; 8] {
    let base = build_crc32_table();
    let mut t = [[0u32; 256]; 8];
    t[0] = base;
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = t[k - 1][i];
            t[k][i] = (prev << 8) ^ base[(prev >> 24) as usize];
            i += 1;
        }
        k += 1;
    }
    t
}

static CRC32_SLICES: [[u32; 256]; 8] = build_crc32_slices();

/// CRC24 hash.
/// When `case_insensitive` is true, input bytes are lowercased before hashing.
/// Result is masked to 24 bits.
/// Hashing stops at the first NUL byte, so any bytes after an embedded zero are ignored.
pub fn crc24(input: &[u8], case_insensitive: bool) -> u32 {
    let mut crc = CRC24_INIT;
    for &b in input.iter().take_while(|&&b| b != 0) {
        let ch = if case_insensitive { b.to_ascii_lowercase() } else { b };
        let idx = ((crc >> 16) ^ u32::from(ch)) & 0xFF;
        crc = (crc << 8) ^ CRC24_TABLE[idx as usize];
    }
    crc & 0xFFFFFF
}

/// CRC32 hash.
/// Uses the bit-shift-left variant, not the standard CRC32/zlib.
pub fn crc32(input: &[u8]) -> u32 {
    let t = &CRC32_SLICES;
    let mut crc = CRC32_INIT;
    let mut chunks = input.chunks_exact(8);
    for c in &mut chunks {
        let hi = crc ^ u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        crc = t[7][(hi >> 24) as usize]
            ^ t[6][((hi >> 16) & 0xFF) as usize]
            ^ t[5][((hi >> 8) & 0xFF) as usize]
            ^ t[4][(hi & 0xFF) as usize]
            ^ t[3][c[4] as usize]
            ^ t[2][c[5] as usize]
            ^ t[1][c[6] as usize]
            ^ t[0][c[7] as usize];
    }
    for &b in chunks.remainder() {
        crc = (crc << 8) ^ t[0][((crc >> 24) ^ u32::from(b)) as usize];
    }
    crc
}

/// Hash a string for TGI instance ID lookups.
/// Case-insensitive CRC24, matching the game's string hashing.
pub fn hash_string(s: &str) -> u32 {
    crc24(s.as_bytes(), true)
}

#[cfg(test)]
mod tests;
