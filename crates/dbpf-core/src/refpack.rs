//! `RefPack` (QFS) compression and decompression.

use crate::cast::*;
use std::fmt;

#[derive(Debug, PartialEq)]
pub enum RefPackError {
    InvalidMagic,
    InvalidData,
    OutputOverflow,
}

impl fmt::Display for RefPackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMagic => write!(f, "not a RefPack stream (bad magic)"),
            Self::InvalidData => write!(f, "corrupt RefPack data"),
            Self::OutputOverflow => write!(f, "decompressed size exceeds declared length"),
        }
    }
}

impl std::error::Error for RefPackError {}

const MAGIC_HI: u8 = 0x10;
const MAGIC_LO: u8 = 0xFB;

/// Largest declared output the game-tolerant decoder accepts.
const MAX_GAME_SIZE: usize = 16 * 1024 * 1024;

/// Check whether a buffer looks like RefPack-compressed data.
/// Handles both the plain `10 FB` header and the `11 FB` variant that carries an extra size field.
pub fn is_compressed(buf: &[u8]) -> bool {
    if buf.len() >= 8 && (buf[0] & 0xFE) == MAGIC_HI && (buf[0] & 0x01) != 0 && buf[1] == MAGIC_LO {
        return true;
    }
    buf.len() >= 5 && buf[0] == MAGIC_HI && buf[1] == MAGIC_LO
}

/// Read the uncompressed size from a `RefPack` header (3 bytes, big-endian).
pub fn decompressed_size(stream: &[u8]) -> Option<usize> {
    let (_, size) = parse_header(stream)?;
    Some(size)
}

/// Parse header → (offset to first command byte, uncompressed size).
/// Two variants:
///   `10 FB` (byte[0] & 1 == 0): magic at [0..2], size at [2..5], commands at [5]
///   `11 FB` (byte[0] & 1 == 1): magic at [0..2], a second size field at [2..5], declared uncompressed size at [5..8], commands at [8]
fn parse_header(stream: &[u8]) -> Option<(usize, usize)> {
    if stream.len() >= 8 && (stream[0] & 0xFE) == MAGIC_HI && (stream[0] & 0x01) != 0 && stream[1] == MAGIC_LO {
        let size = ((stream[5] as usize) << 16) | ((stream[6] as usize) << 8) | (stream[7] as usize);
        return Some((8, size));
    }
    if stream.len() >= 5 && stream[0] == MAGIC_HI && stream[1] == MAGIC_LO {
        let size = ((stream[2] as usize) << 16) | ((stream[3] as usize) << 8) | (stream[4] as usize);
        return Some((5, size));
    }
    None
}

/// Decode a stream the way the game does: tolerant of damaged bodies.
///
/// Returns `None` only when the header is invalid (bad magic, or a declared size above 16 MiB).
/// Otherwise the result always has exactly the declared length: a back-reference reaching before
/// the start of the output yields zeros, a stream that ends early (with or without a stop command)
/// leaves the rest zero-filled, and surplus output is cut off.
pub fn decompress_like_game(stream: &[u8]) -> Option<Vec<u8>> {
    let (mut pos, size) = parse_header(stream)?;
    if size > MAX_GAME_SIZE {
        return None;
    }
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let take_lits = |pos: &mut usize, n: usize, out: &mut Vec<u8>| {
        let end = (*pos + n).min(stream.len());
        out.extend_from_slice(&stream[*pos..end]);
        *pos = end;
    };
    let copy_back = |offset: usize, length: usize, out: &mut Vec<u8>| {
        for _ in 0..length {
            let b = if offset <= out.len() { out[out.len() - offset] } else { 0 };
            out.push(b);
        }
    };
    while pos < stream.len() && out.len() < size {
        let b0 = stream[pos];
        let need = if b0 & 0x80 == 0 {
            2
        } else if b0 & 0x40 == 0 {
            3
        } else if b0 & 0x20 == 0 {
            4
        } else {
            1
        };
        if pos + need > stream.len() {
            break;
        }
        if need == 1 {
            let count = ((b0 & 0x1F) as usize) * 4 + 4;
            pos += 1;
            if count > 112 {
                take_lits(&mut pos, (b0 & 0x03) as usize, &mut out);
                break;
            }
            take_lits(&mut pos, count, &mut out);
            continue;
        }
        let (lits, offset, length) = match need {
            2 => (
                (b0 & 0x03) as usize,
                ((b0 as usize & 0x60) << 3) + stream[pos + 1] as usize + 1,
                ((b0 >> 2) & 0x07) as usize + 3,
            ),
            3 => {
                let (b1, b2) = (stream[pos + 1], stream[pos + 2]);
                ((b1 >> 6) as usize, (((b1 & 0x3F) as usize) << 8) + b2 as usize + 1, (b0 & 0x3F) as usize + 4)
            }
            _ => {
                let (b1, b2, b3) = (stream[pos + 1], stream[pos + 2], stream[pos + 3]);
                (
                    (b0 & 0x03) as usize,
                    (((b0 as usize & 0x10) << 12) | ((b1 as usize) << 8) | b2 as usize) + 1,
                    (((b0 as usize & 0x0C) << 6) | b3 as usize) + 5,
                )
            }
        };
        pos += need;
        take_lits(&mut pos, lits, &mut out);
        copy_back(offset, length, &mut out);
    }
    out.resize(size, 0);
    Some(out)
}

/// Decompress a `RefPack` stream.
///
/// Command dispatch on the first byte:
///   bit7=0          → 2-byte cmd: lits = b0 & 3, offset = ((b0&0x60)<<3)+b1+1, len = ((b0>>2)&7)+3
///   bit7=1, bit6=0  → 3-byte cmd: lits = b1>>6, offset = ((b1&0x3F)<<8)+b2+1, len = (b0&0x3F)+4
///   bit7=1,6=1,5=0  → 4-byte cmd: lits = b0&3, offset = ((b0&0x10)<<12)+(b1<<8)+b2+1, len = ((b0&0x0C)<<6)+b3+5
///   bit7=1,6=1,5=1  → literal-only: count = ((b0&0x1F)<<2)+4; if count>112 → stop, trailing = b0&3
pub fn decompress(stream: &[u8]) -> Result<Vec<u8>, RefPackError> {
    let (cmd_start, uncomp_size) = parse_header(stream).ok_or(RefPackError::InvalidMagic)?;

    let mut out = Vec::with_capacity(uncomp_size);
    let mut pos = cmd_start;

    loop {
        if pos >= stream.len() {
            return Err(RefPackError::InvalidData);
        }
        let b0 = stream[pos];

        if b0 & 0x80 == 0 {
            if pos + 1 >= stream.len() {
                return Err(RefPackError::InvalidData);
            }
            let b1 = stream[pos + 1];
            pos += 2;

            let lits = (b0 & 0x03) as usize;
            let offset = ((b0 as usize & 0x60) << 3) + b1 as usize + 1;
            let length = ((b0 >> 2) & 0x07) as usize + 3;

            copy_literals(stream, &mut pos, lits, &mut out, uncomp_size)?;
            copy_back(offset, length, &mut out, uncomp_size)?;
        } else if b0 & 0x40 == 0 {
            if pos + 2 >= stream.len() {
                return Err(RefPackError::InvalidData);
            }
            let b1 = stream[pos + 1];
            let b2 = stream[pos + 2];
            pos += 3;

            let lits = (b1 >> 6) as usize;
            let offset = (((b1 & 0x3F) as usize) << 8) + b2 as usize + 1;
            let length = (b0 & 0x3F) as usize + 4;

            copy_literals(stream, &mut pos, lits, &mut out, uncomp_size)?;
            copy_back(offset, length, &mut out, uncomp_size)?;
        } else if b0 & 0x20 == 0 {
            if pos + 3 >= stream.len() {
                return Err(RefPackError::InvalidData);
            }
            let b1 = stream[pos + 1];
            let b2 = stream[pos + 2];
            let b3 = stream[pos + 3];
            pos += 4;

            let lits = (b0 & 0x03) as usize;
            let offset = (((b0 as usize & 0x10) << 12) | ((b1 as usize) << 8) | b2 as usize) + 1;
            let length = (((b0 as usize & 0x0C) << 6) | b3 as usize) + 5;

            copy_literals(stream, &mut pos, lits, &mut out, uncomp_size)?;
            copy_back(offset, length, &mut out, uncomp_size)?;
        } else {
            let count = ((b0 & 0x1F) as usize) * 4 + 4;
            if count > 112 {
                let trailing = (b0 & 0x03) as usize;
                pos += 1;
                copy_literals(stream, &mut pos, trailing, &mut out, uncomp_size)?;
                break;
            }
            pos += 1;
            copy_literals(stream, &mut pos, count, &mut out, uncomp_size)?;
        }
    }

    if out.len() != uncomp_size {
        return Err(RefPackError::OutputOverflow);
    }
    Ok(out)
}

/// Appends `count` literal bytes, never letting the output grow past `limit` (the declared size).
fn copy_literals(
    src: &[u8],
    pos: &mut usize,
    count: usize,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), RefPackError> {
    if *pos + count > src.len() {
        return Err(RefPackError::InvalidData);
    }
    if count > limit - out.len() {
        return Err(RefPackError::OutputOverflow);
    }
    out.extend_from_slice(&src[*pos..*pos + count]);
    *pos += count;
    Ok(())
}

/// Repeats `length` bytes from `offset` back, never letting the output grow past `limit`.
fn copy_back(offset: usize, length: usize, out: &mut Vec<u8>, limit: usize) -> Result<(), RefPackError> {
    if offset == 0 || offset > out.len() {
        return Err(RefPackError::InvalidData);
    }
    if length > limit - out.len() {
        return Err(RefPackError::OutputOverflow);
    }
    let start = out.len() - offset;
    for i in 0..length {
        let b = out[start + i];
        out.push(b);
    }
    Ok(())
}

/// Compress data using the `RefPack` algorithm (LZ variant).
///
/// Returns the compressed stream with 5-byte header:
///   [0x10, 0xFB, `size_hi`, `size_mid`, `size_lo`, ...commands...]
///
/// Hash: `(byte[0] << 8 | byte[2]) ^ (byte[1] << 4)`
/// Window: 131071 bytes back.
/// Encoding: 2-byte (offset≤1024, len 3–10), 3-byte (offset≤16384, len 4–67),
///           4-byte (offset≤131072, len 5–1028).
pub fn compress(input: &[u8], quick: bool) -> Vec<u8> {
    let len = input.len();
    let mut out = Vec::with_capacity(len + len / 2 + 1024);
    out.extend_from_slice(&[
        MAGIC_HI,
        MAGIC_LO,
        (len >> 16).trunc::<u8>(),
        (len >> 8).trunc::<u8>(),
        len.trunc::<u8>(),
    ]);
    refpack_encode(input, quick, &mut out);
    out
}

// The hash reads up to two bytes past the end of the input; zero padding is used for those bytes, which keeps the emitted stream identical to what the game expects.
fn refpack_encode(input: &[u8], quick: bool, out: &mut Vec<u8>) {
    let n = input.len();
    if n == 0 {
        out.push(0xFC);
        return;
    }
    let mut src = Vec::with_capacity(n + 16);
    src.extend_from_slice(input);
    src.resize(n + 16, 0);
    let hash = |p: usize| (((src[p] as usize) << 8) | src[p + 2] as usize) ^ ((src[p + 1] as usize) << 4);

    let mut head: Vec<i64> = vec![-1; 65536];
    let mut chain: Vec<i64> = vec![-1; 0x20000];

    let mut remaining = n.wrap::<i64>();
    let mut lit_pending: usize = 0;
    let mut lit_src: usize = 0;
    let mut cur: usize = 0;

    let flush_literals = |out: &mut Vec<u8>, lit_pending: &mut usize, lit_src: &mut usize| {
        while *lit_pending > 3 {
            let chunk = std::cmp::min(*lit_pending & !3, 112);
            *lit_pending -= chunk;
            out.push((((chunk >> 2).trunc::<u32>() | 0xE0) + 255).trunc::<u8>());
            out.extend_from_slice(&src[*lit_src..*lit_src + chunk]);
            *lit_src += chunk;
        }
    };

    while remaining > 0 {
        let max_len = std::cmp::min(remaining, 1028).wrap::<usize>();
        let mut next_byte = src[cur + 2];
        let h = hash(cur);
        let first = head[h];
        let pos = cur.wrap::<i64>();
        let window_start = if pos > 131071 { pos - 131071 } else { 0 };

        let mut matched = false;
        if first >= window_start {
            let mut best_len: usize = 2;
            let mut cand = first;
            let mut best_cost: usize = 2;
            let mut best_off: usize = 0;
            let mut len_v: usize;
            let mut off_v: usize;
            let cost_v: usize;
            loop {
                let c = cand.wrap::<usize>();
                len_v = best_len;
                off_v = best_off;
                if next_byte == src[c + best_len] {
                    let mut ml = 0;
                    loop {
                        if src[cur + ml] != src[c + ml] {
                            break;
                        }
                        ml += 1;
                        if ml >= max_len {
                            break;
                        }
                    }
                    if ml > best_len {
                        let off = cur - 1 - c;
                        let cost = if off <= 1023 && ml < 11 { 2 } else { 4 - usize::from(off < 16384 && ml < 68) };
                        if ml + 4 - cost > best_len + 4 - best_cost {
                            len_v = ml;
                            off_v = off;
                            if ml <= 1027 {
                                best_cost = cost;
                            } else {
                                cost_v = cost;
                                break;
                            }
                        }
                    }
                }
                cand = chain[c & 0x1FFFF];
                if cand < window_start {
                    cost_v = best_cost;
                    break;
                }
                next_byte = src[cur + len_v];
                best_len = len_v;
                best_off = off_v;
            }

            if cost_v < len_v {
                matched = true;
                flush_literals(out, &mut lit_pending, &mut lit_src);
                let lit = lit_pending.trunc::<u32>();
                let l = len_v.trunc::<u32>();
                let o = off_v.trunc::<u32>();
                match cost_v {
                    2 => {
                        out.push((lit + ((o >> 3) & 0xE0) + l * 4 + 244).trunc::<u8>());
                        out.push(o.trunc::<u8>());
                    }
                    3 => {
                        out.push((l + 124).trunc::<u8>());
                        out.push(((o >> 8) + (lit << 6)).trunc::<u8>());
                        out.push(o.trunc::<u8>());
                    }
                    _ => {
                        let l5 = l.wrapping_sub(5);
                        out.push((lit + ((l5 >> 6) & 0xFC) + ((o >> 12) & 0xF0) + 192).trunc::<u8>());
                        out.push((o >> 8).trunc::<u8>());
                        out.push(o.trunc::<u8>());
                        out.push(l5.trunc::<u8>());
                    }
                }
                out.extend_from_slice(&src[lit_src..lit_src + lit_pending]);

                if quick {
                    chain[cur & 0x1FFFF] = head[h];
                    head[h] = pos;
                } else {
                    for p in cur..cur + len_v {
                        let h2 = hash(p);
                        let prev = head[h2];
                        head[h2] = p.wrap::<i64>();
                        chain[p & 0x1FFFF] = prev;
                    }
                }
                cur += len_v;
                remaining -= len_v.wrap::<i64>();
                lit_pending = 0;
                lit_src = cur;
            }
        }

        if !matched {
            chain[cur & 0x1FFFF] = first;
            head[h] = pos;
            lit_pending += 1;
            remaining -= 1;
            cur += 1;
        }
    }

    flush_literals(out, &mut lit_pending, &mut lit_src);
    out.push((252 + lit_pending).trunc::<u8>());
    out.extend_from_slice(&src[lit_src..lit_src + lit_pending]);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_bomb {
    use super::*;

    /// A stream declaring 8 bytes whose commands would expand to far more fails at the first command that crosses the declared size. The stream is cut off without a stop command, so only a check inside the loop can report the overflow (a post-loop check would never be reached and the error would be `InvalidData`).
    #[test]
    fn decompress_stops_when_output_exceeds_declared_size() {
        let mut stream = vec![MAGIC_HI, MAGIC_LO, 0, 0, 8];
        stream.extend_from_slice(&[0xE0, 1, 2, 3, 4]); // 4 literals
        for _ in 0..1000 {
            stream.extend_from_slice(&[0xCC, 0, 0, 0xFF]); // back-reference of 1028 bytes
        }
        assert_eq!(decompress(&stream), Err(RefPackError::OutputOverflow));
        let literals = [MAGIC_HI, MAGIC_LO, 0, 0, 2, 0xE0, 1, 2, 3, 4];
        assert_eq!(decompress(&literals), Err(RefPackError::OutputOverflow));
    }
}
