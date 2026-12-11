//! Behaviour of the save-format helpers in `load_save_help`: byte layouts and round trips of the value types, the
//! counted vector readers and their `MAX_VECTOR_COUNT` limit, truncated records failing without panics, the
//! transform flag rules, and the random iterator's reset (cell encoding, refill rules, step choice).

use std::cell::RefCell;

use av_iface::{BoundingBox, IntRect, PersistResourceKey, Transform, Vector2, Vector3};
use av_lib::load_save_help::*;
use framework::date::JulianDate;
use framework::random::Random;

use crate::mem_stream::MemStream;

fn le32(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn le_f32(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

// --- Counted vectors --------------------------------------------------------------------------

/// A count of exactly `MAX_VECTOR_COUNT` is accepted and every element is read.
#[test]
fn vector_count_at_the_limit_is_accepted() {
    let mut bytes = MAX_VECTOR_COUNT.to_le_bytes().to_vec();
    bytes.extend((0..MAX_VECTOR_COUNT).map(|i| (i % 251) as u8));
    let s = MemStream::with_bytes(&bytes);
    let mut v = Vec::new();
    assert!(read_vec_u8(&s, &mut v));
    assert_eq!(v.len(), MAX_VECTOR_COUNT as usize);
    assert_eq!((v[0], v[250], v[251], v[998_998]), (0, 250, 0, (998_998 % 251) as u8));
    assert_eq!(s.remaining(), 0);
}

/// One past the limit is refused before any element is read: the vector keeps its contents and the stream stays right
/// after the count.
#[test]
fn vector_count_past_the_limit_is_refused_without_side_effects() {
    let mut bytes = (MAX_VECTOR_COUNT + 1).to_le_bytes().to_vec();
    bytes.extend([1, 2, 3, 4]);
    let s = MemStream::with_bytes(&bytes);
    let mut v8 = vec![9u8, 9];
    assert!(!read_vec_u8(&s, &mut v8));
    assert_eq!(v8, [9, 9]);
    assert_eq!(s.remaining(), 4);

    let s = MemStream::with_bytes(&u32::MAX.to_le_bytes());
    let mut vf = vec![1.5f32];
    assert!(!read_vec_f32(&s, &mut vf));
    assert_eq!(vf, [1.5]);

    let s = MemStream::with_bytes(&1_000_000u32.to_le_bytes());
    let mut vu = vec![7u32; 3];
    assert!(!read_vec_u32(&s, &mut vu));
    assert_eq!(vu, [7, 7, 7]);
}

/// A record shorter than its count fails and keeps exactly the elements that were present, dropping the rest of the
/// old contents.
#[test]
fn truncated_vector_keeps_the_elements_read() {
    let mut bytes = 5u32.to_le_bytes().to_vec();
    bytes.extend(le_f32(&[0.5, -1.25, 3.0]));
    let s = MemStream::with_bytes(&bytes);
    let mut v = vec![9.0f32; 8];
    assert!(!read_vec_f32(&s, &mut v));
    assert_eq!(v, [0.5, -1.25, 3.0]);
    assert!(s.failed());

    let mut bytes = 4u32.to_le_bytes().to_vec();
    bytes.extend(10u32.to_le_bytes());
    bytes.extend([0xff, 0xff]);
    let s = MemStream::with_bytes(&bytes);
    let mut v = Vec::new();
    assert!(!read_vec_u32(&s, &mut v));
    assert_eq!(v, [10]);
}

/// A complete record replaces longer old contents with exactly its elements.
#[test]
fn vector_read_replaces_previous_contents() {
    let mut bytes = 2u32.to_le_bytes().to_vec();
    bytes.extend(le32(&[-1, 40]));
    let s = MemStream::with_bytes(&bytes);
    let mut v = vec![1u32, 2, 3, 4, 5];
    assert!(read_vec_u32(&s, &mut v));
    assert_eq!(v, [u32::MAX, 40]);
}

/// A zero count clears the vector and succeeds; a missing count also clears it but reports the failed read.
#[test]
fn zero_and_missing_counts_clear_the_vector() {
    let s = MemStream::with_bytes(&0u32.to_le_bytes());
    let mut v = vec![1u8, 2];
    assert!(read_vec_u8(&s, &mut v));
    assert!(v.is_empty());

    let s = MemStream::with_bytes(&[1, 2]);
    let mut v = vec![1u8, 2];
    assert!(!read_vec_u8(&s, &mut v));
    assert!(v.is_empty());
}

/// The byte vector writer stores the length then the bytes, and reads back unchanged; an empty vector is just the
/// zero count.
#[test]
fn byte_vector_layout_and_round_trip() {
    let s = MemStream::new();
    write_vec_u8(&s, &[0xde, 0xad, 0xbe]);
    assert_eq!(s.bytes(), [3, 0, 0, 0, 0xde, 0xad, 0xbe]);
    let mut v = Vec::new();
    assert!(read_vec_u8(&s.reader(), &mut v));
    assert_eq!(v, [0xde, 0xad, 0xbe]);

    let s = MemStream::new();
    write_vec_u8(&s, &[]);
    assert_eq!(s.bytes(), [0, 0, 0, 0]);
}

/// The bounded count accepts up to and including the limit, names the count and limit when refusing, and reports a
/// missing count as a stream error.
#[test]
fn bounded_count_contract() {
    let ok = MemStream::with_bytes(&10u32.to_le_bytes());
    assert_eq!(read_bounded_count(&ok, 10), Ok(10));
    let big = MemStream::with_bytes(&11u32.to_le_bytes());
    assert_eq!(read_bounded_count(&big, 10), Err(LoadError::CountExceedsLimit { count: 11, max: 10 }));
    assert_eq!(read_bounded_count(&MemStream::with_bytes(&[1, 2, 3]), MAX_VECTOR_COUNT), Err(LoadError::StreamError));
    assert_eq!(read_i32_checked(&MemStream::with_bytes(&le32(&[-7]))), Ok(-7));
}

// --- Plain value types ------------------------------------------------------------------------

/// A rect is four signed fields: left, top, right, bottom.
#[test]
fn rect_layout() {
    let s = MemStream::new();
    write_rz_rect(&s, &IntRect { left: -1, top: 2, right: 300, bottom: i32::MIN });
    assert_eq!(s.bytes(), le32(&[-1, 2, 300, i32::MIN]));
}

/// A resource key is type, group, instance, and reads back field for field.
#[test]
fn resource_key_layout_and_round_trip() {
    let k = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x2, instance_id: 0xffff_ffff };
    let s = MemStream::new();
    write_resource_key(&s, &k);
    let mut want = 0x6534_284au32.to_le_bytes().to_vec();
    want.extend(2u32.to_le_bytes());
    want.extend(u32::MAX.to_le_bytes());
    assert_eq!(s.bytes(), want);
    let mut back = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    read_resource_key(&s.reader(), &mut back);
    assert_eq!((back.type_id, back.group_id, back.instance_id), (k.type_id, k.group_id, k.instance_id));
}

/// A date is stored as its julian day and reads back as the same day.
#[test]
fn date_is_stored_as_its_julian_day() {
    let d = JulianDate::new(7, 4, 2026);
    let s = MemStream::new();
    write_rz_date(&s, &d);
    assert_eq!(s.bytes(), d.jday().to_le_bytes());
    let mut back = JulianDate::new(1, 1, 2000);
    read_rz_date(&s.reader(), &mut back);
    assert_eq!(back.jday(), d.jday());
    assert_eq!(back.jday() - JulianDate::new(7, 3, 2026).jday(), 1);
}

/// 2D and 3D vectors and bounding boxes are their floats in field order (box: min corner then max corner).
#[test]
fn vectors_and_bounding_box_layout_and_round_trip() {
    let s = MemStream::new();
    write_s3d_vector2(&s, &Vector2 { x: 1.0, y: -2.0 });
    write_s3d_vector3(&s, &Vector3::new(3.0, 4.0, 5.0));
    let b = BoundingBox { min: Vector3::new(-1.0, -2.0, -3.0), max: Vector3::new(1.0, 2.0, 3.5) };
    write_s3d_bounding_box(&s, &b);
    assert_eq!(s.bytes(), le_f32(&[1.0, -2.0, 3.0, 4.0, 5.0, -1.0, -2.0, -3.0, 1.0, 2.0, 3.5]));
    let r = s.reader();
    let (mut v2, mut v3, mut bb) = (Vector2::default(), Vector3::default(), BoundingBox::default());
    read_s3d_vector2(&r, &mut v2);
    read_s3d_vector3(&r, &mut v3);
    read_s3d_bounding_box(&r, &mut bb);
    assert_eq!((v2, v3, bb), (Vector2 { x: 1.0, y: -2.0 }, Vector3::new(3.0, 4.0, 5.0), b));
    assert_eq!(r.remaining(), 0);
}

/// A bounding box cut short keeps the fields that were present and leaves the others as they were.
#[test]
fn truncated_bounding_box_keeps_unread_fields() {
    let s = MemStream::with_bytes(&le_f32(&[7.0, 8.0]));
    let mut b = BoundingBox { min: Vector3::new(1.0, 1.0, 1.0), max: Vector3::default() };
    read_s3d_bounding_box(&s, &mut b);
    assert_eq!(b.min, Vector3::new(7.0, 8.0, 1.0));
    assert_eq!(b.max, Vector3::default());
}

/// A scanning iterator is a signed byte, two signed ints, an unsigned int and a rect: 29 bytes.
#[test]
fn scanning_iterator_round_trip() {
    let it = ScanningIterator {
        byte_0: -3,
        value_4: 17,
        value_8: -1,
        value_c: 0x8000_0000,
        rect: IntRect { left: 0, top: 1, right: 63, bottom: 127 },
    };
    let s = MemStream::new();
    write_scanning_iterator(&s, &it);
    assert_eq!(s.bytes().len(), 29);
    assert_eq!(s.bytes()[0], 0xfd);
    let mut back = ScanningIterator::default();
    read_scanning_iterator(&s.reader(), &mut back);
    assert_eq!(back, it);
}

// --- Timer and random generator ---------------------------------------------------------------

/// A timer that records the calls it receives.
#[derive(Default)]
struct Timer {
    units: u32,
    elapsed: u64,
    running: bool,
    calls: RefCell<Vec<String>>,
}

impl TimerStream for Timer {
    fn reset(&mut self) {
        self.calls.borrow_mut().push("reset".into());
        self.elapsed = 0;
        self.running = false;
    }
    fn set_units(&mut self, units: u32) {
        self.calls.borrow_mut().push(format!("units {units}"));
        self.units = units;
    }
    fn set_elapsed_time(&mut self, t: u64) {
        self.calls.borrow_mut().push(format!("elapsed {t}"));
        self.elapsed = t;
    }
    fn stop(&mut self) {
        self.calls.borrow_mut().push("stop".into());
        self.running = false;
    }
    fn start(&mut self) {
        self.calls.borrow_mut().push("start".into());
        self.running = true;
    }
    fn get_units(&self) -> u32 {
        self.units
    }
    fn get_elapsed_time(&self) -> u64 {
        self.elapsed
    }
    fn is_timer_running(&self) -> bool {
        self.running
    }
}

/// A timer is written as units (one byte, truncated), elapsed time (eight bytes) and the running flag (one byte).
#[test]
fn timer_layout_truncates_units_to_a_byte() {
    let t = Timer { units: 0x1_02, elapsed: 0x0102_0304_0506_0708, running: true, ..Timer::default() };
    let s = MemStream::new();
    write_rz_timer(&s, &t);
    let mut want = vec![0x02];
    want.extend(0x0102_0304_0506_0708u64.to_le_bytes());
    want.push(1);
    assert_eq!(s.bytes(), want);
}

/// Reading resets the timer first, then sets units and elapsed time, then starts it for any non-zero flag or stops
/// it for zero.
#[test]
fn timer_read_order_and_running_flag() {
    for (flag, last) in [(7u8, "start"), (0, "stop")] {
        let mut bytes = vec![3];
        bytes.extend(99u64.to_le_bytes());
        bytes.push(flag);
        let mut t = Timer { running: flag == 0, ..Timer::default() };
        read_rz_timer(&MemStream::with_bytes(&bytes), &mut t);
        assert_eq!(*t.calls.borrow(), ["reset", "units 3", "elapsed 99", last]);
        assert_eq!((t.units, t.elapsed, t.running), (3, 99, flag != 0));
    }
}

/// A generator's state (two words, the cached-gaussian flag and value: 20 bytes) round-trips, and the restored
/// generator continues with the same sequence as the original.
#[test]
fn random_generator_round_trip_continues_the_sequence() {
    let mut a = Random::new(12_345);
    for _ in 0..17 {
        a.random_uint32_uniform_raw();
    }
    let _ = a.random_double_gaussian();
    let s = MemStream::new();
    write_rz_random(&s, &a);
    assert_eq!(s.bytes().len(), 20);
    let mut b = Random::new(1);
    read_rz_random(&s.reader(), &mut b);
    assert_eq!(b.raw_state().0, a.raw_state().0);
    assert_eq!(b.raw_state().2, a.raw_state().2);
    assert_eq!(b.raw_state().3.to_bits(), a.raw_state().3.to_bits());
    for _ in 0..50 {
        assert_eq!(b.random_uint32_uniform_raw(), a.random_uint32_uniform_raw());
    }
    assert_eq!(b.random_double_gaussian().to_bits(), a.random_double_gaussian().to_bits());
}

/// A generator record cut after the two words updates those words. The cached-gaussian flag is read through a zeroed
/// local, so it drops to 0; the cached value itself is read in place and keeps its old bits.
#[test]
fn truncated_random_generator_clears_the_flag_and_keeps_the_value() {
    let mut b = Random::new(1);
    b.set_raw_state(1, 2, 1, 0.25);
    let mut bytes = 10u32.to_le_bytes().to_vec();
    bytes.extend(20u32.to_le_bytes());
    read_rz_random(&MemStream::with_bytes(&bytes), &mut b);
    let (w0, w1, flag, g) = b.raw_state();
    assert_eq!((w0, w1, flag, g), (10, 20, 0, 0.25));

    let mut sub = RandomSubclass::default();
    assert!(!sub.read(&MemStream::with_bytes(&bytes)), "the last field is missing");
    assert!(sub.read(&{
        let s = MemStream::new();
        RandomSubclass { gen_word0: 1, gen_word1: 2, has_cached_gaussian: -1, cached_gaussian: 1.5 }.write(&s);
        s.reader()
    }));
    assert_eq!(sub, RandomSubclass { gen_word0: 1, gen_word1: 2, has_cached_gaussian: -1, cached_gaussian: 1.5 });
}

// --- Transforms -------------------------------------------------------------------------------

fn identity() -> av_iface::Matrix3 {
    av_iface::Matrix3 { rows: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)] }
}

fn full_transform() -> Transform {
    Transform {
        generation: 0,
        flags: 7,
        rot: av_iface::Matrix3 {
            rows: [Vector3::new(0.0, 0.0, 1.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(-1.0, 0.0, 0.0)],
        },
        trans_scale: [10.0, 20.0, -30.0, 2.5],
    }
}

/// The flags byte decides which parts follow: nothing for flags 0, and rotation (9 floats), translation (3) and
/// scale (1) for flags 7, in that order.
#[test]
fn transform_layout_follows_the_flags() {
    let s = MemStream::new();
    write_s3d_transform(&s, &Transform::default());
    assert_eq!(s.bytes(), [0]);

    let s = MemStream::new();
    write_s3d_transform(&s, &full_transform());
    let mut want = vec![7];
    want.extend(le_f32(&[0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 10.0, 20.0, -30.0, 2.5]));
    assert_eq!(s.bytes(), want);

    let mut t = full_transform();
    t.flags = 1;
    let s = MemStream::new();
    write_s3d_transform(&s, &t);
    let mut want = vec![1];
    want.extend(le_f32(&[10.0, 20.0, -30.0]));
    assert_eq!(s.bytes(), want);
}

/// A full transform round-trips; each part read bumps the counter byte once.
#[test]
fn transform_round_trip_bumps_the_counter_per_part() {
    let s = MemStream::new();
    write_s3d_transform(&s, &full_transform());
    let mut back = Transform { generation: 250, ..Transform::default() };
    read_s3d_transform(&s.reader(), &mut back);
    assert_eq!((back.flags, back.rot, back.trans_scale), (7, full_transform().rot, full_transform().trans_scale));
    assert_eq!(back.generation, 253);
}

/// Reading into a transform that already has parts first resets it to identity (one more bump), so parts absent from
/// the record do not survive.
#[test]
fn transform_read_resets_existing_parts() {
    let s = MemStream::with_bytes(&[1u8].iter().copied().chain(le_f32(&[1.0, 2.0, 3.0])).collect::<Vec<_>>());
    let mut t = full_transform();
    read_s3d_transform(&s, &mut t);
    assert_eq!(t.flags, 1);
    assert_eq!(t.rot, identity());
    assert_eq!(t.trans_scale, [1.0, 2.0, 3.0, 1.0]);
    assert_eq!(t.generation, 2, "reset + translation");
}

/// A scale of exactly 1.0 clears the scale bit, so a "scaled" transform with unit scale reads back unscaled.
#[test]
fn unit_scale_clears_the_scale_flag() {
    let s = MemStream::with_bytes(&[2u8].iter().copied().chain(le_f32(&[1.0])).collect::<Vec<_>>());
    let mut t = Transform::default();
    read_s3d_transform(&s, &mut t);
    assert_eq!((t.flags, t.trans_scale[3], t.generation), (0, 1.0, 1));

    let s = MemStream::with_bytes(&[2u8].iter().copied().chain(le_f32(&[0.5])).collect::<Vec<_>>());
    let mut t = Transform::default();
    read_s3d_transform(&s, &mut t);
    assert_eq!((t.flags, t.trans_scale[3]), (2, 0.5));
}

/// The translation and the scale share one local: when the scale is missing from the record, the scale takes the
/// translation's x instead of a default.
#[test]
fn missing_scale_reuses_the_translation_x() {
    let s = MemStream::with_bytes(&[3u8].iter().copied().chain(le_f32(&[5.0, 6.0, 7.0])).collect::<Vec<_>>());
    let mut t = Transform::default();
    read_s3d_transform(&s, &mut t);
    assert!(s.failed());
    assert_eq!(t.trans_scale, [5.0, 6.0, 7.0, 5.0]);
    assert_eq!(t.flags, 3);
}

/// The legacy format always carries all three parts plus a 32-bit counter whose low byte becomes the counter and
/// is returned.
#[test]
fn legacy_transform_load() {
    let mut bytes = le_f32(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 4.0, 5.0, 6.0, 3.0]);
    bytes.extend(0x1234u32.to_le_bytes());
    let mut t = Transform::default();
    assert_eq!(transform_legacy_load(&MemStream::with_bytes(&bytes), &mut t), 0x34);
    assert_eq!((t.generation, t.flags), (0x34, 7));
    assert_eq!(t.trans_scale, [4.0, 5.0, 6.0, 3.0]);

    let mut bytes = le_f32(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    bytes.extend(0xffu32.to_le_bytes());
    let mut t = Transform::default();
    assert_eq!(transform_legacy_load(&MemStream::with_bytes(&bytes), &mut t), 0xff);
    assert_eq!(t.flags, 5, "unit scale clears the scale bit even in the legacy format");
}

// --- Random iterator --------------------------------------------------------------------------

fn iterator(left: i32, top: i32, right: i32, bottom: i32, flags: i8) -> RandomIterator {
    RandomIterator { flags, rect: IntRect { left, top, right, bottom }, ..RandomIterator::default() }
}

/// In vector mode the cells are `x << 8 | y`, x-major, and the iterator is marked valid with its cell count.
#[test]
fn reset_fills_cells_x_major() {
    let mut it = iterator(2, 5, 3, 7, 0);
    it.counter_30 = 9;
    it.reset(false);
    assert_eq!(it.cells, [0x0205, 0x0206, 0x0207, 0x0305, 0x0306, 0x0307]);
    assert_eq!((it.modulus, it.valid, it.counter_30, it.state), (6, 1, 0, 1));
}

/// The y coordinate keeps only its low byte and x is shifted into the high byte, truncated to 16 bits.
#[test]
fn reset_cell_encoding_truncates_coordinates() {
    let mut it = iterator(300, 260, 300, 260, 0);
    it.reset(false);
    assert_eq!(it.cells, [(((300u32 << 8) | (260 & 0xff)) & 0xffff) as u16]);
    assert_eq!(it.cells, [0x2c04]);
}

/// With the size unchanged and the state byte 0, reset keeps the current order; a non-zero state refills it.
#[test]
fn reset_refill_rules() {
    let mut it = iterator(0, 0, 1, 1, 0);
    it.cells = vec![9, 8, 7, 6];
    it.state = 0;
    it.reset(false);
    assert_eq!(it.cells, [9, 8, 7, 6]);
    it.state = 2;
    it.reset(false);
    assert_eq!(it.cells, [0x0000, 0x0001, 0x0100, 0x0101]);
}

/// A shuffled reset is a permutation of the cells and is repeatable from the same shuffle seed.
#[test]
fn shuffled_reset_is_a_repeatable_permutation() {
    let mut a = iterator(0, 0, 15, 15, 0);
    framework::libcxx::rs_default_reset();
    a.reset(true);
    let mut sorted = a.cells.clone();
    sorted.sort_unstable();
    let mut b = iterator(0, 0, 15, 15, 0);
    b.reset(false);
    assert_eq!(sorted, b.cells);
    assert_ne!(a.cells, b.cells);
    let mut c = iterator(0, 0, 15, 15, 0);
    framework::libcxx::rs_default_reset();
    c.reset(true);
    assert_eq!(c.cells, a.cells);
}

/// In prime mode the step is the first table prime at or above N/4 (searched from N's band) that does not divide N;
/// the cells are left alone.
#[test]
fn prime_mode_step_choice() {
    for ((w, h), step) in [((2, 5), 3), ((3, 4), 5), ((16, 16), 179), ((64, 64), 3733), ((256, 256), 17431)] {
        let mut it = iterator(0, 0, w - 1, h - 1, 1);
        it.cells = vec![1, 2];
        it.reset(false);
        assert_eq!((it.modulus, it.step), (w * h, step), "{w}x{h}");
        assert_eq!(it.cells, [1, 2]);
    }
}

/// From 130444 cells on (giant maps) the step is the first value at or above N/4 coprime with N.
#[test]
fn giant_prime_mode_step_is_coprime_and_covers_every_cell() {
    let mut it = iterator(0, 0, 639, 383, 1);
    it.reset(false);
    let n = 640 * 384;
    assert_eq!((it.modulus, it.step), (n, 61_441));
    let mut seen = vec![false; n as usize];
    let mut v = 0i32;
    for _ in 0..n {
        v = (v + it.step) % n;
        assert!(!std::mem::replace(&mut seen[v as usize], true));
    }
}

/// A shuffled prime-mode reset starts at `rand() % N`.
#[test]
fn shuffled_prime_mode_start_comes_from_rand() {
    let mut it = iterator(0, 0, 9, 9, 1);
    framework::libc_rand::srand(1);
    it.reset(true);
    framework::libc_rand::srand(1);
    assert_eq!(it.current, framework::libc_rand::rand() % 100);
}

/// The iterator record is three bytes, the rect, the modulus, the counted cells and three ints, and round-trips.
#[test]
fn random_iterator_layout_and_round_trip() {
    let mut it = iterator(1, 2, 3, 4, 0);
    it.reset(false);
    it.counter_30 = 5;
    it.current = -6;
    it.step = 7;
    let s = MemStream::new();
    write_random_iterator(&s, &it);
    assert_eq!(s.bytes().len(), 3 + 16 + 4 + 4 + 2 * it.cells.len() + 12);
    assert_eq!(&s.bytes()[..3], [1, 0, 1]);
    let mut back = RandomIterator::default();
    assert!(read_random_iterator(&s.reader(), &mut back));
    assert_eq!(back, it);
}

/// A record cut inside the trailing ints fails and leaves the fields after the cut untouched.
#[test]
fn truncated_random_iterator_stops_at_the_cut() {
    let mut it = iterator(0, 0, 1, 1, 0);
    it.reset(false);
    it.counter_30 = 11;
    it.current = 12;
    let s = MemStream::new();
    write_random_iterator(&s, &it);
    let mut bytes = s.bytes();
    bytes.truncate(bytes.len() - 8);
    let mut back = RandomIterator { current: -1, step: -2, ..RandomIterator::default() };
    assert!(!read_random_iterator(&MemStream::with_bytes(&bytes), &mut back));
    assert_eq!(back.cells, it.cells);
    assert_eq!((back.counter_30, back.current, back.step), (11, -1, -2));
}

/// `drop_d1` releases the cell storage.
#[test]
fn drop_d1_releases_the_cells() {
    let mut it = iterator(0, 0, 3, 3, 0);
    it.reset(false);
    assert!(it.cells.capacity() >= 16);
    it.drop_d1();
    assert_eq!(it.cells.capacity(), 0);
}
