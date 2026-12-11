//! Reader and writer helpers for the engine's value types, used with the stream types. Each type gets its own function: `read_*` for reading and `write_*` for writing.
//! None returns the stream, so calls cannot be chained. The readers of counted sequences return false when the record cannot supply what its count announces.
//! A local that is only filled by a stream read starts at 0 here, which only matters when the read fails.
//! Counts come from the save, so no counted reader sizes a vector from one up front: elements are added as they are read, and the first failed read ends the loop.

use std::rc::Rc;

use av_iface::{
    BoundingBox, IStream, IntRect, Matrix3, OStream, OccupantInterface, PersistResourceKey, Transform,
    VariantInterface, Vector2, Vector3,
};
use framework::cast::*;
use framework::date::JulianDate;

/// The vector readers refuse a count above this limit and leave the vector unchanged.
pub const MAX_VECTOR_COUNT: u32 = 999_999;

/// Why a record could not be loaded. Shared by every typed reader that returns
/// `Result<T, LoadError>` instead of a bare `bool`, so callers across crates can match on the cause
/// and still collapse it to the stream's `bool` contract with `.is_ok()` at the persistence boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The stream could not supply the next value (end of record or a stream already in error).
    StreamError,
    /// The record carries a format version this reader does not understand.
    UnsupportedVersion { expected: u32, got: u32 },
    /// A count read from the record is larger than the reader accepts.
    CountExceedsLimit { count: u32, max: u32 },
    /// Grid or map dimensions read from the record are negative, zero or do not match the city.
    InvalidDimension { width: i32, height: i32 },
    /// An object the record depends on is absent; the text names it.
    MissingRequiredObject(&'static str),
    /// A value read from the record is outside its valid range; the text names it.
    InvalidData(&'static str),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StreamError => f.write_str("stream read failed"),
            Self::UnsupportedVersion { expected, got } => write!(f, "unsupported version {got} (expected {expected})"),
            Self::CountExceedsLimit { count, max } => write!(f, "count {count} exceeds the limit of {max}"),
            Self::InvalidDimension { width, height } => write!(f, "invalid dimensions {width}x{height}"),
            Self::MissingRequiredObject(what) => write!(f, "missing required object: {what}"),
            Self::InvalidData(what) => write!(f, "invalid data: {what}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Reads an unsigned 32-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
pub fn read_u32_checked(s: &dyn IStream) -> Result<u32, LoadError> {
    let mut v = 0u32;
    if s.get_uint32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads a signed 32-bit value, or [`LoadError::StreamError`] when the stream cannot supply it.
pub fn read_i32_checked(s: &dyn IStream) -> Result<i32, LoadError> {
    let mut v = 0i32;
    if s.get_sint32(&mut v) { Ok(v) } else { Err(LoadError::StreamError) }
}

/// Reads an unsigned 32-bit element count and accepts it only up to `max` (inclusive), the same
/// bound the vector readers apply with [`MAX_VECTOR_COUNT`]. A failed read is
/// [`LoadError::StreamError`]; a larger count is [`LoadError::CountExceedsLimit`].
pub fn read_bounded_count(s: &dyn IStream, max: u32) -> Result<u32, LoadError> {
    let count = read_u32_checked(s)?;
    if count > max { Err(LoadError::CountExceedsLimit { count, max }) } else { Ok(count) }
}

/// Writes the rect as four signed 32-bit fields, in order.
pub fn write_rz_rect(s: &dyn OStream, r: &IntRect) {
    s.set_sint32(r.left);
    s.set_sint32(r.top);
    s.set_sint32(r.right);
    s.set_sint32(r.bottom);
}

/// Reads a resource key as three unsigned 32-bit values: type, group, instance.
pub fn read_resource_key(s: &dyn IStream, k: &mut PersistResourceKey) {
    s.get_uint32(&mut k.type_id);
    s.get_uint32(&mut k.group_id);
    s.get_uint32(&mut k.instance_id);
}

/// Writes a resource key as three unsigned 32-bit values: type, group, instance.
pub fn write_resource_key(s: &dyn OStream, k: &PersistResourceKey) {
    s.set_uint32(k.type_id);
    s.set_uint32(k.group_id);
    s.set_uint32(k.instance_id);
}

/// Reads a variant only when the stream is a DB segment stream, using that stream's `as_db_segment_i_stream` accessor. The variant is read through that stream and then released. Any other stream reads nothing.
pub fn read_variant(s: &dyn IStream, v: &dyn VariantInterface) {
    // The interface lookup (AddRef) + Release in the original: the accessor's `Rc` is the AddRef; the
    // Release is its drop.
    if let Some(seg) = s.as_db_segment_i_stream() {
        seg.read_variant(v);
    }
}

/// Reads a julian day as an unsigned 32-bit value and sets the date from it.
pub fn read_rz_date(s: &dyn IStream, d: &mut JulianDate) {
    let mut jday = 0u32;
    s.get_uint32(&mut jday);
    d.set_jday(jday);
}

/// Writes the date's julian day as an unsigned 32-bit value.
pub fn write_rz_date(s: &dyn OStream, d: &JulianDate) {
    s.set_uint32(d.jday());
}

/// The Timer calls the timer operators make. Timer (framework) is not in the framework yet:
/// whoever ports it implements this, and the operators below work on it unchanged.
pub trait TimerStream {
    fn reset(&mut self);
    fn set_units(&mut self, units: u32);
    fn set_elapsed_time(&mut self, t: u64);
    fn stop(&mut self);
    fn start(&mut self);
    fn get_units(&self) -> u32;
    fn get_elapsed_time(&self) -> u64;
    fn is_timer_running(&self) -> bool;
}

/// Reads a timer: it is reset, then units are read as an unsigned 8-bit value and set, the elapsed time is read as an unsigned 64-bit value and set, and the running flag is read as an unsigned 8-bit value, which starts or stops the timer.
pub fn read_rz_timer<T: TimerStream + ?Sized>(s: &dyn IStream, t: &mut T) {
    t.reset();
    let mut units = 0u8;
    s.get_uint8(&mut units);
    t.set_units(u32::from(units));
    let mut elapsed = 0u64;
    s.get_uint64(&mut elapsed);
    t.set_elapsed_time(elapsed);
    let mut running = 0u8;
    s.get_uint8(&mut running);
    if running == 0 {
        t.stop();
    } else {
        t.start();
    }
}

/// Writes a timer: units as an unsigned 8-bit value (truncated), elapsed time as an unsigned 64-bit value, and whether it is running as an unsigned 8-bit value.
pub fn write_rz_timer<T: TimerStream + ?Sized>(s: &dyn OStream, t: &T) {
    s.set_uint8(t.get_units().trunc::<u8>());
    s.set_uint64(t.get_elapsed_time());
    s.set_uint8(u8::from(t.is_timer_running()));
}

/// Subclass of the random generator that exists only to reach its protected state, which is 24 bytes. Offsets 0 and 4 hold the two generator words, offset 8 is a signed int flag saying a gaussian is cached, and offset 16 holds the cached gaussian.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct RandomSubclass {
    pub gen_word0: u32,
    pub gen_word1: u32,
    pub has_cached_gaussian: i32,
    pub cached_gaussian: f64,
}

impl RandomSubclass {
    /// Reads the generator state: two unsigned 32-bit words, a signed 32-bit cached-gaussian flag, then a 64-bit float cached gaussian. Returns the result of the last read.
    pub fn read(&mut self, s: &dyn IStream) -> bool {
        s.get_uint32(&mut self.gen_word0);
        s.get_uint32(&mut self.gen_word1);
        let mut l36 = 0i32;
        s.get_sint32(&mut l36);
        self.has_cached_gaussian = l36;
        s.get_float64(&mut self.cached_gaussian)
    }

    /// Writes the generator state in the same order: two unsigned 32-bit words, the signed 32-bit flag, then the 64-bit float gaussian. Returns the result of the last write.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint32(self.gen_word0);
        s.set_uint32(self.gen_word1);
        s.set_sint32(self.has_cached_gaussian);
        s.set_float64(self.cached_gaussian)
    }
}

/// Reads a random generator's state from the stream into it, using its `raw_state` and `set_raw_state` accessors. Each field is stored as soon as it is read, so fields read before a failure keep their values. Returns nothing.
pub fn read_rz_random(s: &dyn IStream, r: &mut framework::random::Random) {
    let (f0, f4, f8, f10) = r.raw_state();
    let mut sub = RandomSubclass { gen_word0: f0, gen_word1: f4, has_cached_gaussian: f8, cached_gaussian: f10 };
    sub.read(s);
    r.set_raw_state(sub.gen_word0, sub.gen_word1, sub.has_cached_gaussian, sub.cached_gaussian);
}

/// Writes a random generator's state to the stream. Returns nothing.
pub fn write_rz_random(s: &dyn OStream, r: &framework::random::Random) {
    let (f0, f4, f8, f10) = r.raw_state();
    RandomSubclass { gen_word0: f0, gen_word1: f4, has_cached_gaussian: f8, cached_gaussian: f10 }.write(s);
}

/// Serialized field by field in this declaration order. The class's methods (`drop_d1`, `reset`) are below.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RandomIterator {
    /// A signed 8-bit integer.
    pub valid: i8,
    /// A signed 8-bit integer.
    pub flags: i8,
    /// An unsigned 8-bit integer.
    pub state: u8,
    /// A rectangle.
    pub rect: IntRect,
    /// A signed 32-bit integer.
    pub modulus: i32,
    /// A list of unsigned 16-bit values.
    pub cells: Vec<u16>,
    /// Signed 32-bit integers.
    pub counter_30: i32,
    pub current: i32,
    pub step: i32,
}

/// Table of 70 prime step sizes, followed in the array by three more values (0, 0, 13106), for 73 entries in total. `reset` can read index 70 when N >= 130444 (the cap), where the value is 0, so the remainder operation panics there with a division by zero.
const K_PRIME_NUMBERS: [i16; 73] = [
    1, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97, 101, 103, 107, 109,
    113, 179, 211, 257, 307, 373, 479, 577, 641, 719, 857, 977, 1063, 1237, 1471, 1663, 1993, 2221, 2539, 2909, 3259,
    3733, 4507, 5281, 5861, 6481, 6947, 7573, 9013, 10103, 12227, 15683, 17431, 19801, 21569, 23633, 26003, 27529,
    29683, 32051, 32611, 0, 0, 13106,
];

/// First cell count the prime table cannot serve: 130444 = 4 * 32611, the last real prime. Below it the table is used
/// exactly as before (including 257x257 vertex grids); from here on `coprime_stride` picks the step.
const LARGE_ITERATOR_THRESHOLD: i32 = 130_444;

fn gcd(mut a: i32, mut b: i32) -> i32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Returns the first step size >= `n / 4` that shares no factor with `n`, so stepping modulo `n` visits every cell once.
fn coprime_stride(n: i32) -> i32 {
    let mut c = (n / 4).max(1);
    while gcd(n, c) != 1 {
        c += 1;
    }
    c
}

impl RandomIterator {
    /// Releases the vector's storage when it has any, leaving an empty Vec. Nothing reads it after this drop.
    pub fn drop_d1(&mut self) {
        if self.cells.capacity() == 0 {
            return;
        }
        self.cells = Vec::new();
    }

    /// Resets the iterator over a rect with left, top, right and bottom edges. N = (right+1-left)*(bottom+1-top) cells. When `flags` is 0, the vector holds every cell as `x << 8 | (y & 0xff)` in u16, in x-major order, and is shuffled with the global random source when asked. When `flags` is not 0, it picks a prime step into `f38` and, when shuffling, a start `rand() % N` into `current`. Returns nothing.
    pub fn reset(&mut self, shuffle: bool) {
        let right = self.rect.right;
        let bottom = self.rect.bottom;
        let n = right
            .wrapping_add(1)
            .wrapping_sub(self.rect.left)
            .wrapping_mul(bottom.wrapping_add(1).wrapping_sub(self.rect.top));
        self.modulus = n;
        self.valid = 1;
        self.counter_30 = 0;
        if self.flags == 0 {
            let mut fill = true;
            if self.cells.len() as u64 != u64::from(n.cast_unsigned()) {
                // movslq: a negative N is a huge size (length_error in the original)
                self.cells.resize(i64::from(n).wrap::<usize>(), 0);
                self.state = 1;
            } else if self.state == 0 {
                fill = false;
            }
            if fill {
                let mut idx = 0usize;
                let mut x = self.rect.left;
                if x <= right {
                    loop {
                        let mut y = self.rect.top;
                        if y <= bottom {
                            let hi = (x.cast_unsigned()) << 8;
                            loop {
                                self.cells[idx] = (u32::from(y.trunc::<u8>()) | hi).trunc::<u16>();
                                idx += 1;
                                let more = y < bottom;
                                y = y.wrapping_add(1);
                                if !more {
                                    break;
                                }
                            }
                        }
                        let more = x < right;
                        x = x.wrapping_add(1);
                        if !more {
                            break;
                        }
                    }
                }
            }
            if shuffle {
                framework::libcxx::random_shuffle(&mut self.cells);
            }
            return;
        }
        let mut idx: usize = if n < 29 {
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
        } else if n < LARGE_ITERATOR_THRESHOLD {
            60
        } else {
            // Cities of 512x512 cells and beyond: the prime table has no entry that large, so the step is the
            // first value >= N / 4 that is coprime with N. Every cell is still visited exactly once.
            self.step = coprime_stride(n);
            if shuffle {
                let r = framework::libc_rand::rand();
                self.current = r.wrapping_rem(self.modulus);
            }
            return;
        };
        let quarter = n / 4;
        // the first prime >= N / 4 from the band's start
        while quarter > i32::from(K_PRIME_NUMBERS[idx]) {
            idx += 1;
        }
        // then the first one that does not divide N (stops at index 70 whatever it read)
        let mut prime;
        loop {
            prime = i32::from(K_PRIME_NUMBERS[idx]);
            let rem = n.wrapping_rem(prime);
            if idx.trunc::<u32>() > 69 {
                break;
            }
            idx += 1;
            if rem != 0 {
                break;
            }
        }
        self.step = prime;
        if !shuffle {
            return;
        }
        let r = framework::libc_rand::rand();
        self.current = r.wrapping_rem(self.modulus);
    }
}

/// Replaces the vector's contents with `count` elements from `get`, growing only as elements arrive. At the first failed read the vector keeps the elements read so far and the result is false.
fn read_elements<T: Copy + Default>(v: &mut Vec<T>, count: u32, mut get: impl FnMut(&mut T) -> bool) -> bool {
    let count = count as usize;
    v.truncate(count);
    for i in 0..count {
        let mut x = T::default();
        if !get(&mut x) {
            v.truncate(i);
            return false;
        }
        match v.get_mut(i) {
            Some(slot) => *slot = x,
            None => v.push(x),
        }
    }
    true
}

/// Reads a random iterator: two signed 8-bit values, an unsigned 8-bit value, five signed 32-bit values, an unsigned 32-bit count, that many unsigned 16-bit values into the vector, and finally three signed 32-bit values. The count has no fixed limit; a count the record cannot supply stops at the failed read and returns false.
pub fn read_random_iterator(s: &dyn IStream, it: &mut RandomIterator) -> bool {
    s.get_sint8(&mut it.valid);
    s.get_sint8(&mut it.flags);
    s.get_uint8(&mut it.state);
    s.get_sint32(&mut it.rect.left);
    s.get_sint32(&mut it.rect.top);
    s.get_sint32(&mut it.rect.right);
    s.get_sint32(&mut it.rect.bottom);
    s.get_sint32(&mut it.modulus);
    let mut count = 0u32;
    s.get_uint32(&mut count);
    read_elements(&mut it.cells, count, |x| s.get_uint16(x))
        && s.get_sint32(&mut it.counter_30)
        && s.get_sint32(&mut it.current)
        && s.get_sint32(&mut it.step)
}

/// Writes a random iterator with the same fields. The rect goes through the rect writer, and the count is the vector's length. The element loop runs while its index differs from that count, compared as a signed int.
pub fn write_random_iterator(s: &dyn OStream, it: &RandomIterator) {
    s.set_sint8(it.valid);
    s.set_sint8(it.flags);
    s.set_uint8(it.state);
    write_rz_rect(s, &it.rect);
    s.set_sint32(it.modulus);
    s.set_uint32(it.cells.len().trunc::<u32>());
    let count = it.cells.len().trunc::<i32>();
    if count != 0 {
        s.set_uint16(it.cells[0]);
        let mut i: u32 = 1;
        while count.cast_unsigned() != i {
            s.set_uint16(it.cells[i as usize]);
            i += 1;
        }
    }
    s.set_sint32(it.counter_30);
    s.set_sint32(it.current);
    s.set_sint32(it.step);
}

/// A 32-byte struct with no methods of its own. Its layout is defined by the read and write functions below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct ScanningIterator {
    /// A signed 8-bit integer.
    pub byte_0: i8,
    /// Signed 32-bit integers.
    pub value_4: i32,
    pub value_8: i32,
    /// An unsigned 32-bit integer.
    pub value_c: u32,
    /// A rectangle.
    pub rect: IntRect,
}

/// Reads a scanning iterator: a signed 8-bit value, two signed 32-bit values, an unsigned 32-bit value, then four signed 32-bit values.
pub fn read_scanning_iterator(s: &dyn IStream, it: &mut ScanningIterator) {
    s.get_sint8(&mut it.byte_0);
    s.get_sint32(&mut it.value_4);
    s.get_sint32(&mut it.value_8);
    s.get_uint32(&mut it.value_c);
    s.get_sint32(&mut it.rect.left);
    s.get_sint32(&mut it.rect.top);
    s.get_sint32(&mut it.rect.right);
    s.get_sint32(&mut it.rect.bottom);
}

/// Writes a scanning iterator with the same fields, with the rect going through the rect writer.
pub fn write_scanning_iterator(s: &dyn OStream, it: &ScanningIterator) {
    s.set_sint8(it.byte_0);
    s.set_sint32(it.value_4);
    s.set_sint32(it.value_8);
    s.set_uint32(it.value_c);
    write_rz_rect(s, &it.rect);
}

/// Reads a float vector. An unsigned 32-bit count above [`MAX_VECTOR_COUNT`] leaves the vector unchanged and returns false. Otherwise that many 32-bit floats replace the contents; the first failed read ends the vector there and returns false.
pub fn read_vec_f32(s: &dyn IStream, v: &mut Vec<f32>) -> bool {
    let mut count = 0u32;
    let ok = s.get_uint32(&mut count);
    count <= MAX_VECTOR_COUNT && read_elements(v, count, |x| s.get_float32(x)) && ok
}

/// Reads a byte vector with the same rules as the float reader: the count limit applies, then that many unsigned 8-bit values are read.
pub fn read_vec_u8(s: &dyn IStream, v: &mut Vec<u8>) -> bool {
    let mut count = 0u32;
    let ok = s.get_uint32(&mut count);
    count <= MAX_VECTOR_COUNT && read_elements(v, count, |x| s.get_uint8(x)) && ok
}

/// Writes a byte vector: an unsigned 32-bit length, then the bytes. The length is compared as a signed int, so no bytes are written when it is 0 or negative.
pub fn write_vec_u8(s: &dyn OStream, v: &[u8]) {
    s.set_uint32(v.len().trunc::<u32>());
    let count = v.len().trunc::<i32>();
    if count <= 0 {
        return;
    }
    s.set_uint8(v[0]);
    let mut i: i32 = 1;
    while count != i {
        s.set_uint8(v[i.wrap::<usize>()]);
        i += 1;
    }
}

/// Reads a u32 vector with the same rules as the float reader: the count limit applies, then that many unsigned 32-bit values are read.
pub fn read_vec_u32(s: &dyn IStream, v: &mut Vec<u32>) -> bool {
    let mut count = 0u32;
    let ok = s.get_uint32(&mut count);
    count <= MAX_VECTOR_COUNT && read_elements(v, count, |x| s.get_uint32(x)) && ok
}

/// Writes a 2D vector as two 32-bit floats, x then y.
pub fn write_s3d_vector2(s: &dyn OStream, v: &Vector2) {
    s.set_float32(v.x);
    s.set_float32(v.y);
}

/// Reads a 2D vector as two 32-bit floats into x and y. The results of the two reads are not checked.
pub fn read_s3d_vector2(s: &dyn IStream, v: &mut Vector2) {
    s.get_float32(&mut v.x);
    s.get_float32(&mut v.y);
}

/// Reads a 3D vector as three 32-bit floats: x, y, z.
pub fn read_s3d_vector3(s: &dyn IStream, v: &mut Vector3) {
    s.get_float32(&mut v.x);
    s.get_float32(&mut v.y);
    s.get_float32(&mut v.z);
}

/// Writes a 3D vector as three 32-bit floats: x, y, z.
pub fn write_s3d_vector3(s: &dyn OStream, v: &Vector3) {
    s.set_float32(v.x);
    s.set_float32(v.y);
    s.set_float32(v.z);
}

/// Reads a bounding box as six 32-bit floats: min x, y, z, then max x, y, z. The read results are not checked.
pub fn read_s3d_bounding_box(s: &dyn IStream, b: &mut BoundingBox) {
    s.get_float32(&mut b.min.x);
    s.get_float32(&mut b.min.y);
    s.get_float32(&mut b.min.z);
    s.get_float32(&mut b.max.x);
    s.get_float32(&mut b.max.y);
    s.get_float32(&mut b.max.z);
}

/// Writes a bounding box as six 32-bit floats: min x, y, z, then max x, y, z.
pub fn write_s3d_bounding_box(s: &dyn OStream, b: &BoundingBox) {
    write_s3d_vector3(s, &b.min);
    write_s3d_vector3(s, &b.max);
}

fn matrix_from(l: &[f32; 9]) -> Matrix3 {
    Matrix3 { rows: [Vector3::new(l[0], l[1], l[2]), Vector3::new(l[3], l[4], l[5]), Vector3::new(l[6], l[7], l[8])] }
}

/// Bit 1 of the flags byte means the transform has a scale. It is cleared when the scale read is exactly 1.0. Bumps the transform's leading counter field.
fn set_scale(t: &mut Transform, scale: f32) {
    t.trans_scale[3] = scale;
    t.flags = if scale == 1.0 { t.flags & 0xfd } else { t.flags | 2 };
    t.generation = t.generation.wrapping_add(1);
}

/// Reads a flags byte. A transform with any flag set is first reset to identity (flags cleared, counter bumped). Bit 4: nine floats into the rotation. Bit 1: three into the translation. Bit 2: the scale. Each part bumps the counter. The three parts share one local, so the scale read lands on whatever the earlier part left there.
pub fn read_s3d_transform(s: &dyn IStream, t: &mut Transform) {
    let mut flags = 0u8;
    s.get_uint8(&mut flags);
    if t.flags != 0 {
        t.rot = matrix_from(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        t.flags = 0;
        t.generation = t.generation.wrapping_add(1);
    }
    let mut l = [0.0f32; 9];
    if flags & 4 != 0 {
        for x in &mut l {
            s.get_float32(x);
        }
        t.rot = matrix_from(&l);
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
    }
    if flags & 1 != 0 {
        l[0] = 0.0;
        l[1] = 0.0;
        l[2] = 0.0;
        s.get_float32(&mut l[0]);
        s.get_float32(&mut l[1]);
        s.get_float32(&mut l[2]);
        t.trans_scale[0] = l[0];
        t.trans_scale[1] = l[1];
        t.trans_scale[2] = l[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
    }
    if flags & 2 == 0 {
        return;
    }
    s.get_float32(&mut l[0]);
    set_scale(t, l[0]);
}

/// Writes the flags byte, then the parts its bits name: nine rotation floats (bit 4), the translation (bit 1), and the scale (bit 2).
pub fn write_s3d_transform(s: &dyn OStream, t: &Transform) {
    let flags = t.flags;
    s.set_uint8(flags);
    if flags & 4 != 0 {
        for row in &t.rot.rows {
            s.set_float32(row.x);
            s.set_float32(row.y);
            s.set_float32(row.z);
        }
    }
    if flags & 1 != 0 {
        s.set_float32(t.trans_scale[0]);
        s.set_float32(t.trans_scale[1]);
        s.set_float32(t.trans_scale[2]);
    }
    if flags & 2 == 0 {
        return;
    }
    s.set_float32(t.trans_scale[3]);
}

/// Reads the legacy format, which has no flags. Rotation, translation and scale are always read, each setting its bit and bumping the counter as above. Then reads a Uint32 whose low byte overwrites the counter. The returned value is that low byte, not the full Uint32; for example, a count of 0x1234 returns 0x34.
pub fn transform_legacy_load(s: &dyn IStream, t: &mut Transform) -> u8 {
    let mut m = [0.0f32; 9];
    for x in &mut m {
        s.get_float32(x);
    }
    t.rot = matrix_from(&m);
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
    let mut tr = [0.0f32; 3];
    for x in &mut tr {
        s.get_float32(x);
    }
    t.trans_scale[0] = tr[0];
    t.trans_scale[1] = tr[1];
    t.trans_scale[2] = tr[2];
    t.flags |= 1;
    t.generation = t.generation.wrapping_add(1);
    let mut scale = 0.0f32;
    s.get_float32(&mut scale);
    set_scale(t, scale);
    let mut counter = 0u32;
    s.get_uint32(&mut counter);
    t.generation = counter.trunc::<u8>();
    t.generation
}

/// Largest occupant-list count accepted when reading. Larger counts are refused and the list is left empty.
pub const MAX_OCCUPANT_LIST_COUNT: u32 = 9_999_999;

/// Writes one occupant of a list as a serialized object (reads go through
/// [`crate::load_save::read_serializable`]).
fn write_serializable(s: &dyn OStream, obj: Option<&Rc<dyn OccupantInterface>>) -> bool {
    crate::load_save::write_serializable_rc(s, obj)
}

/// Clears the list, then reads a 32-bit count (the read result is ignored). A count above [`MAX_OCCUPANT_LIST_COUNT`] reads nothing more. Otherwise it reads `count` serialized occupants, each with the occupant interface ID and the not-required flag, and pushes each one onto the list, even when a read returns null (the list entry takes whatever was read).
/// The count starts at 0 here, so a failed read leaves it zero rather than indeterminate. A failed occupant read that leaves the stream in error ends the loop, since nothing more can be read. Returns false then, and for a refused count.
pub fn read_occupant_list(s: &dyn IStream, list: &mut Vec<Option<Rc<dyn OccupantInterface>>>) -> bool {
    list.clear();
    let mut count = 0u32;
    let ok = s.get_uint32(&mut count);
    if count > MAX_OCCUPANT_LIST_COUNT {
        return false;
    }
    for _ in 0..count {
        let p = match crate::load_save::read_serializable::<dyn OccupantInterface>(s, false) {
            Ok(p) => p,
            Err(_) if s.get_error() => return false,
            Err(_) => None,
        };
        list.push(p);
    }
    ok
}

/// Writes the list length as a 32-bit value, then writes each element in list order as a serialized occupant (write results are ignored).
pub fn write_occupant_list(s: &dyn OStream, list: &[Option<Rc<dyn OccupantInterface>>]) {
    s.set_uint32(list.len().trunc::<u32>());
    for p in list {
        write_serializable(s, p.as_ref());
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod load_error_tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    /// A record of 32-bit words: each read takes the next word, and reading past the last one fails.
    #[derive(Default)]
    struct Words {
        words: RefCell<VecDeque<u32>>,
        reads: Cell<u32>,
    }

    impl Words {
        fn of(words: &[u32]) -> Self {
            Self { words: RefCell::new(words.iter().copied().collect()), reads: Cell::new(0) }
        }

        fn next(&self) -> Option<u32> {
            self.reads.set(self.reads.get() + 1);
            self.words.borrow_mut().pop_front()
        }
    }

    impl framework::Object for Words {}

    impl IStream for Words {
        fn skip(&self, _: u32) -> bool {
            unreachable!("skip")
        }
        fn get_sint8(&self, _: &mut i8) -> bool {
            unreachable!("get_sint8")
        }
        fn get_uint8(&self, _: &mut u8) -> bool {
            unreachable!("get_uint8")
        }
        fn get_sint16(&self, _: &mut i16) -> bool {
            unreachable!("get_sint16")
        }
        fn get_uint16(&self, _: &mut u16) -> bool {
            unreachable!("get_uint16")
        }
        fn get_sint32(&self, out: &mut i32) -> bool {
            self.next().map(u32::cast_signed).map(|v| *out = v).is_some()
        }
        fn get_uint32(&self, out: &mut u32) -> bool {
            self.next().map(|v| *out = v).is_some()
        }
        fn get_sint64(&self, _: &mut i64) -> bool {
            unreachable!("get_sint64")
        }
        fn get_uint64(&self, _: &mut u64) -> bool {
            unreachable!("get_uint64")
        }
        fn get_float32(&self, _: &mut f32) -> bool {
            unreachable!("get_float32")
        }
        fn get_float64(&self, _: &mut f64) -> bool {
            unreachable!("get_float64")
        }
        fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
            unreachable!("get_rz_char_str")
        }
        fn get_gz_str(&self, _: &mut av_iface::EngineString) -> bool {
            unreachable!("get_gz_str")
        }
        fn get_gz_serializable(&self, _: &dyn av_iface::Serializable) -> bool {
            unreachable!("get_gz_serializable")
        }
        fn get_void(&self, _: &mut [u8]) -> bool {
            unreachable!("get_void")
        }
        fn get_error(&self) -> bool {
            self.words.borrow().is_empty()
        }
        fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
            unreachable!("set_user_data")
        }
        fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
            unreachable!("get_user_data")
        }
    }

    /// Behaviour: every variant prints a short lower-case sentence that names the values involved.
    /// Why: load failures end up in logs and error chains, where the cause must be readable alone.
    #[test]
    fn every_variant_formats_its_cause() {
        let cases = [
            (LoadError::StreamError, "stream read failed"),
            (LoadError::UnsupportedVersion { expected: 3, got: 7 }, "unsupported version 7 (expected 3)"),
            (
                LoadError::CountExceedsLimit { count: 1_000_000, max: 999_999 },
                "count 1000000 exceeds the limit of 999999",
            ),
            (LoadError::InvalidDimension { width: -1, height: 64 }, "invalid dimensions -1x64"),
            (LoadError::MissingRequiredObject("type filter"), "missing required object: type filter"),
            (LoadError::InvalidData("tract shift"), "invalid data: tract shift"),
        ];
        for (error, text) in cases {
            assert_eq!(error.to_string(), text);
        }
    }

    /// Behaviour: the error is a standard error that compares by value and survives boxing.
    /// Why: readers propagate it with `?` through `Box<dyn Error>` and tests compare it with `assert_eq!`.
    #[test]
    fn the_error_is_a_comparable_std_error() {
        let boxed: Box<dyn std::error::Error> = Box::new(LoadError::InvalidData("flags"));
        assert_eq!(boxed.to_string(), "invalid data: flags");
        assert!(boxed.source().is_none());
        let a = LoadError::CountExceedsLimit { count: 5, max: 4 };
        assert_eq!(a.clone(), a);
        assert_ne!(a, LoadError::CountExceedsLimit { count: 6, max: 4 });
    }

    /// Behaviour: the checked readers return the value read, then a stream error once the record is exhausted.
    /// Why: they replace the `bool` out-parameter pattern without changing which bytes are consumed.
    #[test]
    fn checked_readers_return_the_value_or_a_stream_error() {
        let s = Words::of(&[42, 0xffff_fffe]);
        assert_eq!(read_u32_checked(&s), Ok(42));
        assert_eq!(read_i32_checked(&s), Ok(-2));
        assert_eq!(read_u32_checked(&s), Err(LoadError::StreamError));
        assert_eq!(read_i32_checked(&s), Err(LoadError::StreamError));
        assert_eq!(s.reads.get(), 4);
    }

    /// Behaviour: a count equal to the limit is accepted, one above it is refused with both numbers,
    /// and a missing count is a stream error; each case reads exactly one word.
    /// Why: the limit is inclusive like the vector readers' `count <= MAX_VECTOR_COUNT`, and a refused
    /// count must not consume any element that follows it.
    #[test]
    fn bounded_count_accepts_up_to_the_limit_inclusive() {
        let s = Words::of(&[MAX_VECTOR_COUNT, MAX_VECTOR_COUNT + 1]);
        assert_eq!(read_bounded_count(&s, MAX_VECTOR_COUNT), Ok(MAX_VECTOR_COUNT));
        assert_eq!(
            read_bounded_count(&s, MAX_VECTOR_COUNT),
            Err(LoadError::CountExceedsLimit { count: MAX_VECTOR_COUNT + 1, max: MAX_VECTOR_COUNT })
        );
        assert_eq!(read_bounded_count(&s, MAX_VECTOR_COUNT), Err(LoadError::StreamError));
        assert_eq!(s.reads.get(), 3);
    }

    /// Behaviour: a limit of zero accepts only an empty sequence.
    /// Why: some records allow no elements at all in a given version, and the helper must express that.
    #[test]
    fn bounded_count_with_a_zero_limit_accepts_only_zero() {
        let s = Words::of(&[0, 1]);
        assert_eq!(read_bounded_count(&s, 0), Ok(0));
        assert_eq!(read_bounded_count(&s, 0), Err(LoadError::CountExceedsLimit { count: 1, max: 0 }));
    }
}
