//! Reads the compressed route format of the path finder: a byte stream where each record is either an absolute waypoint (`flags, x, z`) or a run of 2-bit direction steps (`flags | 0x40, count, packed bits...`).

/// X step of each direction (`[i32; 4]`).
use framework::cast::*;
const KDX: [i32; 4] = [-1, 0, 1, 0];
/// Z step of each direction (`[i32; 4]`).
const KDZ: [i32; 4] = [0, -1, 0, 1];

/// The 10 bytes that [`get_next`] copies out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UncompressedData {
    /// Cell column (a short).
    pub x: i16,
    /// Cell row (a short).
    pub z: i16,
    /// Record flags & 0x3f.
    pub flags: u8,
    pub point_flags: u8,
    /// 1 inside a run of direction steps.
    pub in_run: u8,
    /// Direction back to the previous point ((dir + 2) & 3).
    pub prev_direction: u8,
    /// Direction to the next point (255: none).
    pub next_direction: u8,
    /// Bit 7 of the record flags.
    pub flag_bit7: u8,
}

/// CompressedRouteReader (layout of tools/sc4skel.py).
#[derive(Debug, Default)]
pub struct CompressedRouteReader<'a> {
    /// The route bytes (a list of unsigned bytes).
    pub data: &'a [u8],
    /// Read cursor (an index into `data`).
    pub pos: usize,
    /// Steps left in the current run.
    pub count: u8,
    /// Position (0..3) inside the current packed byte.
    pub phase: u8,
    /// Packed direction bits not consumed yet.
    pub bits: u8,
    /// End reached.
    pub done: u8,
    /// The current point.
    pub cur: UncompressedData,
}

/// Wide-city header byte written by `av_sim::water_pathfinder::make_finished_path_shifted` for cities wider than
/// 256 cells (`0x3f` never collides with valid travel types `0..=12` or the `0x40`/`0x80` flags). Followed by
/// little-endian `(u16, u16)` start coordinates `(x, z)` (5-byte header total).
pub const WIDE_START_HEADER: u8 = 0x3f;

impl<'a> CompressedRouteReader<'a> {
    /// Reads the first waypoint (`flags & 0x3f`, x, z) and sets the bytes at offsets 0x1a/0x1b to 0x00/0xff; an empty slice marks the end.
    pub fn set_data(&mut self, route_bytes: &'a [u8]) {
        self.data = route_bytes;
        self.pos = 0;
        self.count = 0;
        let done = if route_bytes.is_empty() {
            1
        } else if route_bytes[0] == WIDE_START_HEADER && route_bytes.len() >= 5 {
            self.cur.flags = 0;
            self.cur.x = u16::from_le_bytes([route_bytes[1], route_bytes[2]]).cast_signed();
            self.cur.z = u16::from_le_bytes([route_bytes[3], route_bytes[4]]).cast_signed();
            self.pos = 5;
            self.cur.in_run = 0x00;
            self.cur.prev_direction = 0xff;
            0
        } else if route_bytes.len() < 3 {
            1
        } else {
            self.cur.flags = route_bytes[0] & 0x3f;
            self.cur.x = i16::from(route_bytes[1]);
            self.cur.z = i16::from(route_bytes[2]);
            self.pos = 3;
            // movw $0xff00, 0x1a(%rdi)
            self.cur.in_run = 0x00;
            self.cur.prev_direction = 0xff;
            0
        };
        self.done = done;
    }

    /// Copies the current point to `out` and advances. Returns false only after the end was reported.
    /// Out-of-range bytes panic instead of being read past the end of the slice.
    pub fn get_next(&mut self, out: &mut UncompressedData) -> bool {
        if self.done != 0 {
            return false;
        }
        *out = self.cur;
        if self.count == 0 {
            if self.pos != self.data.len() {
                let flag_byte = i32::from(self.data[self.pos]);
                self.pos += 1;
                let flags = (flag_byte & 0x3f).trunc::<u8>();
                self.cur.flags = flags;
                out.point_flags = flags;
                let x_raw = self.data[self.pos];
                self.pos += 1;
                if flag_byte & 0x40 == 0 {
                    // Absolute waypoint: the direction comes from the delta to the previous point.
                    let x_val = i32::from(x_raw);
                    self.cur.x = i16::from(x_raw);
                    let z_raw = i32::from(self.data[self.pos]);
                    self.pos += 1;
                    self.cur.z = z_raw.trunc::<i16>();
                    self.cur.in_run = 0;
                    self.cur.flag_bit7 = (flag_byte.trunc::<u8>()) >> 7;
                    let mut dz = z_raw - i32::from(out.z);
                    let mut dx = x_val - i32::from(out.x);
                    let mut along_z = false;
                    if dx != 0 && dz != 0 {
                        if dx.abs() <= dz.abs() {
                            dx = 0;
                            along_z = true;
                        } else {
                            dz = 0;
                        }
                    }
                    if !along_z {
                        // Clamps `dx` to the range -1..=1: values above 1 become 1, values below -1 become -1; otherwise the z-step is computed next.
                        let dx_step = if dx > 1 {
                            1
                        } else if dx < -1 {
                            -1
                        } else {
                            along_z = true;
                            0
                        };
                        if !along_z {
                            self.cur.in_run = 0;
                            if dz == 0 {
                                let dir_bits = u8::from(dx_step >= 0) << 1;
                                out.next_direction = dir_bits;
                                self.cur.prev_direction = dir_bits.wrapping_add(2) & 3;
                                return true;
                            }
                            out.prev_direction = 0xff;
                            out.next_direction = 0xff;
                            return true;
                        }
                    }
                    // Clamps `dz`: values of 2 or more become 1, values below -1 become -1, and everything else becomes 1.
                    let dz_step = if dz >= 2 {
                        1
                    } else if dz < -1 {
                        -1
                    } else {
                        1
                    };
                    self.cur.in_run = 0;
                    if dx == 0 {
                        let dir_bits: u8 = if dz_step < 0 { 1 } else { 3 };
                        out.next_direction = dir_bits;
                        self.cur.prev_direction = dir_bits.wrapping_add(2) & 3;
                        return true;
                    }
                    out.prev_direction = 0xff;
                    out.next_direction = 0xff;
                    return true;
                }
                // Start of a run of `v8` packed steps.
                self.count = x_raw;
                self.phase = 3;
                self.cur.flag_bit7 = 0;
                if x_raw != 0 {
                    return self.step(out, 0);
                }
            }
            self.done = 1;
            out.next_direction = 255;
            out.point_flags = out.flags;
            return true;
        }
        let dz_bits = self.phase.wrapping_add(1) & 3;
        self.step(out, dz_bits)
    }

    /// Applies one 2-bit step of the run.
    fn step(&mut self, out: &mut UncompressedData, phase: u8) -> bool {
        self.phase = phase;
        if phase == 0 {
            if self.pos >= self.data.len() {
                self.done = 1;
                self.count = 0;
                out.next_direction = 255;
                out.point_flags = out.flags;
                return true;
            }
            self.bits = self.data[self.pos];
            self.pos += 1;
        }
        let bits_val = self.bits;
        let dir = bits_val & 3;
        out.next_direction = dir;
        self.cur.prev_direction = bits_val.wrapping_add(2) & 3;
        self.bits >>= 2;
        self.count = self.count.wrapping_sub(1);
        // Computes the 32-bit sums and stores them back as 16-bit values.
        self.cur.x = i32::from(self.cur.x).wrapping_add(KDX[dir as usize]).trunc::<i16>();
        self.cur.z = i32::from(self.cur.z.cast_unsigned()).wrapping_add(KDZ[dir as usize]).trunc::<i16>();
        self.cur.in_run = 1;
        out.point_flags = self.cur.flags;
        true
    }
}
