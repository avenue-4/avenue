//! The airport's save record: version 2 around the base record of version 1.
use super::tests_support::*;
use super::*;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_AIRPORT_DEVELOPER, 0, 1);
const RULES: [Rule; 2] = [(100, 100), (250, 300)];

fn bytes(dev: &AirportDeveloper) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(dev, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

fn loaded(rec: Vec<u8>) -> (bool, Rc<AirportDeveloper>) {
    let dev = AirportDeveloper::new();
    dev.base.configs.borrow_mut().push(config(1, 0, &RULES));
    dev.base.put_tunables_read(true);
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    (seg.read(&*dev, KEY.0, KEY.1, KEY.2), dev)
}

/// Behaviour: an empty airport record is the airport version, then the base version, the exemplar instance, the zone type and a lot count of zero. Why: the original writes a u16 2 and then the base's u16 1, u32 instance, u16 zone type and u16 count.
#[test]
fn empty_record_layout() {
    let dev = AirportDeveloper::new();
    dev.base.put_tuning_instance(0xca27_0e9d);
    dev.base.put_zone_type(11);
    let mut want = Vec::new();
    want.extend(2u16.to_le_bytes());
    want.extend(1u16.to_le_bytes());
    want.extend(0xca27_0e9du32.to_le_bytes());
    want.extend(11u16.to_le_bytes());
    want.extend(0u16.to_le_bytes());
    assert_eq!(bytes(&dev), want);
}

/// Behaviour: every lot writes its stage, type index and cell. Why: the base writes stage (u32), type index (u16) and the two cell coordinates (s16) per lot, after the count.
#[test]
fn lots_are_written_after_the_count() {
    let r = rig(1, &RULES, 0, 0);
    let (pl, _) = add_lot(&r, 1, 0);
    pl.borrow_mut().cell_x = 3;
    pl.borrow_mut().cell_y = -4;
    let rec = bytes(&r.dev);
    assert_eq!(&rec[10..12], &1u16.to_le_bytes(), "one lot");
    let mut lot = Vec::new();
    lot.extend(1u32.to_le_bytes());
    lot.extend(0u16.to_le_bytes());
    lot.extend(3i16.to_le_bytes());
    lot.extend((-4i16).to_le_bytes());
    assert_eq!(&rec[12..], &lot[..]);
}

/// Behaviour: the trips of a lot are not saved. Why: the record has no field for them; the next monthly tick recomputes them.
#[test]
fn trips_are_not_saved() {
    let r = rig(1, &RULES, 0, 0);
    add_lot(&r, 0, 12345);
    assert_eq!(bytes(&r.dev).len(), 12 + 10);
}

/// Behaviour: loading restores the lots with their stage, type and cell. Why: the base reads the lots back in the order it wrote them and looks the type up by index.
#[test]
fn round_trip_restores_the_lots() {
    let r = rig(1, &RULES, 0, 0);
    let (a, _) = add_lot(&r, 1, 0);
    a.borrow_mut().cell_x = -2;
    a.borrow_mut().cell_y = 9;
    let (b, _) = add_lot(&r, 0, 0);
    b.borrow_mut().cell_x = 100;
    b.borrow_mut().cell_y = 200;
    let (ok, dev) = loaded(bytes(&r.dev));
    assert!(ok);
    let lots = dev.base.lots.borrow();
    assert_eq!(lots.len(), 2);
    let (x, y) = (lots[0].borrow(), lots[1].borrow());
    assert_eq!((x.stage, x.cell_x, x.cell_y), (1, -2, 9));
    assert_eq!((y.stage, y.cell_x, y.cell_y), (0, 100, 200));
    assert!(x.config.is_some() && y.config.is_some());
    assert_eq!(x.scale, 1.0);
    assert!(x.lot_pending.get(), "the lot itself is looked up later");
}

/// Behaviour: loading restores the exemplar instance and zone type. Why: the base reads both back into the same fields.
#[test]
fn round_trip_restores_the_header() {
    let dev = AirportDeveloper::new();
    dev.base.put_tuning_instance(0x1234_5678);
    dev.base.put_zone_type(5);
    let (ok, back) = loaded(bytes(&dev));
    assert!(ok);
    assert_eq!(back.base.tuning_instance(), 0x1234_5678);
    assert_eq!(back.base.zone_type(), 5);
    assert!(back.base.lots.borrow().is_empty());
}

/// Behaviour: a record with another airport version is refused and nothing is loaded. Why: the original returns false unless the first u16 is 2.
#[test]
fn another_version_is_refused() {
    let r = rig(1, &RULES, 0, 0);
    add_lot(&r, 0, 0);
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
    let r = rig(1, &RULES, 0, 0);
    let mut rec = bytes(&r.dev);
    rec[2..4].copy_from_slice(&2u16.to_le_bytes());
    assert!(!loaded(rec).0);
}
