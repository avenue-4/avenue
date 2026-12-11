//! The seaport's save record: version 2 around the base record of version 1. The water access map
//! and the flags are not saved; they are rebuilt on load.
use super::tests_support::*;
use super::*;
use crate::airport_developer::tests_support::Rule;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_SEAPORT_DEVELOPER, 0, 1);
const RULES: [Rule; 2] = [(100, 100), (250, 300)];

fn bytes(dev: &SeaportDeveloper) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(dev, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

fn loaded(rec: Vec<u8>) -> (bool, Rc<SeaportDeveloper>) {
    let dev = SeaportDeveloper::new();
    dev.base.configs.borrow_mut().push(sea_config(1, 0, &RULES));
    dev.base.put_tunables_read(true);
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    (seg.read(&*dev, KEY.0, KEY.1, KEY.2), dev)
}

/// Behaviour: an empty seaport record is the seaport version 2, then the base's version 1, the exemplar instance, the zone type and a count of zero. Why: the original writes a u16 2 and then the base record.
#[test]
fn empty_record_layout() {
    let dev = SeaportDeveloper::new();
    dev.base.put_tuning_instance(0xea29_ad92);
    dev.base.put_zone_type(12);
    let mut want = Vec::new();
    want.extend(2u16.to_le_bytes());
    want.extend(1u16.to_le_bytes());
    want.extend(0xea29_ad92u32.to_le_bytes());
    want.extend(12u16.to_le_bytes());
    want.extend(0u16.to_le_bytes());
    assert_eq!(bytes(&dev), want);
}

/// Behaviour: each lot is saved as stage, type index and cell, and nothing else. Why: the base writes stage (u32), type index (u16) and cell x and z (s16) per lot; trips and flags are not kept.
#[test]
fn lot_layout() {
    let r = sea_rig(&RULES, 0, 0);
    let (pl, _) = sea_lot(&r, 1, (0, 0, 1, 1), 77);
    pl.borrow_mut().cell_x = -7;
    pl.borrow_mut().cell_y = 30;
    r.dev.recheck_access.set(true);
    let rec = bytes(&r.dev);
    assert_eq!(rec.len(), 12 + 10);
    assert_eq!(&rec[12..16], &1u32.to_le_bytes());
    assert_eq!(&rec[16..18], &0u16.to_le_bytes());
    assert_eq!(&rec[18..20], &(-7i16).to_le_bytes());
    assert_eq!(&rec[20..22], &30i16.to_le_bytes());
}

/// Behaviour: loading restores the lots and the header, and leaves the water access state empty. Why: the base reads back what it wrote; the map is built later by init or by the rebuild message.
#[test]
fn round_trip() {
    let r = sea_rig(&RULES, 0, 0);
    let (pl, _) = sea_lot(&r, 1, (0, 0, 1, 1), 0);
    pl.borrow_mut().cell_x = 12;
    pl.borrow_mut().cell_y = 34;
    r.dev.base.put_tuning_instance(0x0102_0304);
    r.dev.base.put_zone_type(9);
    let (ok, dev) = loaded(bytes(&r.dev));
    assert!(ok);
    assert_eq!(dev.base.tuning_instance(), 0x0102_0304);
    assert_eq!(dev.base.zone_type(), 9);
    let lots = dev.base.lots.borrow();
    assert_eq!(lots.len(), 1);
    let l = lots[0].borrow();
    assert_eq!((l.stage, l.cell_x, l.cell_y), (1, 12, 34));
    assert_eq!(dev.get_num_seaports(), 1);
    assert!(dev.water_map.borrow().is_empty());
    assert!(!dev.city_has_sea());
}

/// Behaviour: a record of another seaport version is refused and nothing is loaded. Why: the original returns false unless the first u16 is 2.
#[test]
fn another_version_is_refused() {
    let r = sea_rig(&RULES, 0, 0);
    sea_lot(&r, 0, (0, 0, 1, 1), 0);
    let mut rec = bytes(&r.dev);
    for version in [0u16, 1, 3] {
        rec[..2].copy_from_slice(&version.to_le_bytes());
        let (ok, dev) = loaded(rec.clone());
        assert!(!ok, "version {version}");
        assert!(dev.base.lots.borrow().is_empty());
    }
}

/// Behaviour: a record with a wrong base version is refused too. Why: the base returns false unless its own version is 1.
#[test]
fn another_base_version_is_refused() {
    let r = sea_rig(&RULES, 0, 0);
    let mut rec = bytes(&r.dev);
    rec[2..4].copy_from_slice(&5u16.to_le_bytes());
    assert!(!loaded(rec).0);
}
