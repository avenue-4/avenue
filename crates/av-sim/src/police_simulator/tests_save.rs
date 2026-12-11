//! The police simulator's save record.

use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (K_GZCLSID, 0, 1);

fn filled() -> Rc<PoliceSimulator> {
    let p = PoliceSimulator::new();
    p.set_jail_capacity(1);
    p.set_jail_population(2);
    p.set_criminal_count(3);
    p.set_last_month_arrests(4);
    p.set_arrests(5);
    p.set_unsolved_crimes(6);
    p.set_last_month_crimes(7);
    p.set_crimes(8);
    p.base.put_flag_e8(true);
    p.base.put_value_ec(2_450_000);
    p.base.put_average_value(12.5);
    p.base.put_covered_fraction(0.25);
    p
}

fn counters(p: &PoliceSimulator) -> [i32; 8] {
    [
        p.jail_capacity(),
        p.jail_population(),
        p.criminal_count(),
        p.last_month_arrests(),
        p.arrests(),
        p.unsolved_crimes(),
        p.last_month_crimes(),
        p.crimes(),
    ]
}

/// Behaviour: the police record starts with version 8 and ends with the eight counters in the game's order followed by the (absent) helicopter source. Why: the original writes capacity, population, criminals, last arrests, arrests, unsolved, last crimes, crimes.
#[test]
fn record_layout() {
    let _s = Setup::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &8u16.to_le_bytes());
    let mut tail = Vec::new();
    for v in 1..=8i32 {
        tail.extend_from_slice(&v.to_le_bytes());
    }
    tail.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(&rec[rec.len() - tail.len()..], &tail[..]);
}

/// Behaviour: saving and loading keeps the jail and crime counters and the strike. Why: the original reads back what it writes.
#[test]
fn round_trip() {
    let _s = Setup::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let b = PoliceSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(counters(&b), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(b.loaded());
    assert_eq!((b.base.flag_e8(), b.base.value_ec()), (true, 2_450_000));
    assert_eq!((b.base.average_value(), b.base.covered_fraction()), (12.5, 0.25));
}

/// Behaviour: a record newer than version 8 is refused. Why: the original returns false before reading anything else.
#[test]
fn newer_version_is_refused() {
    let _s = Setup::new();
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, 9u16.to_le_bytes().to_vec());
    let b = PoliceSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded());
}

/// Loads the saved record with the occupant list count that starts `from_end` bytes before its end set past the limit.
fn load_with_refused_count(from_end: usize) -> bool {
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    let at = rec.len() - from_end;
    rec[at..at + 4].copy_from_slice(&10_000_000u32.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    seg.read(&*PoliceSimulator::new(), KEY.0, KEY.1, KEY.2)
}

/// Behaviour: a police occupant list count above 9,999,999 fails the load. Why: no save holds such a list, so the record is broken.
#[test]
fn refused_police_list_count_fails_the_load() {
    let _s = Setup::new();
    // From the end: the null helicopter source, eight counters, the jails count, then the first list's count.
    assert!(!load_with_refused_count(44));
}

/// Behaviour: a station count above 9,999,999 in the shared protection part fails the police load. Why: the police record starts with that part, so a broken one is a broken record.
#[test]
fn refused_station_count_in_the_base_fails_the_load() {
    let _s = Setup::new();
    // From the end: 48 bytes of police fields, 29 bytes of base fields, then the station count.
    assert!(!load_with_refused_count(81));
}

/// Behaviour: a version 7 save, which has no helicopter source, loads completely. Why: the original reads the source only from version 8.
#[test]
fn version_seven_has_no_helicopter() {
    let _s = Setup::new();
    let seg = RamSegment::new();
    assert!(seg.write(&*filled(), KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    rec.truncate(rec.len() - 4);
    rec[..2].copy_from_slice(&7u16.to_le_bytes());
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = PoliceSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(counters(&b), [1, 2, 3, 4, 5, 6, 7, 8]);
}
