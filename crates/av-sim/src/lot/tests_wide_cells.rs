//! Lots in a giant city: cell coordinates above 255 keep their place and save as version 9, while lots inside 256
//! cells keep the original's version 8 bytes.
use super::*;
use av_testkit::ram::RamSegment;

fn lot_at(rect: [u16; 4], location: [u16; 2], size: [u16; 2]) -> Rc<LotImpl> {
    let lot = LotImpl::new_default();
    lot.put_rect(rect);
    lot.put_location(location);
    lot.put_size(size);
    lot.put_facing(1);
    lot
}

fn saved(lot: &LotImpl) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(lot, 1, 2, 3));
    seg.record(1, 2, 3).unwrap()
}

/// Behaviour: a lot at cell (300, 40) is read back at (300, 40), not wrapped to (44, 40).
/// Why: the cells are 16 bits in memory and in the version 9 save.
#[test]
fn lot_past_cell_255_round_trips_through_version_9() {
    let lot = lot_at([300, 40, 303, 43], [303, 40], [4, 4]);
    let bytes = saved(&lot);
    assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]), LOT_VERSION_WIDE);
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    let back = LotImpl::new_default();
    assert!(seg.read(&*back, 1, 2, 3));
    assert_eq!(back.rect(), [300, 40, 303, 43]);
    assert_eq!(back.location(), [303, 40]);
    assert_eq!(back.size(), [4, 4]);
    let (mut x, mut z) = (0, 0);
    back.get_location(&mut x, &mut z);
    assert_eq!((x, z), (303, 40));
}

/// Behaviour: a lot inside 256 cells saves as version 8, one byte per cell value, eight bytes shorter than the wide form.
/// Why: saves of ordinary cities must stay byte-identical to the original's.
#[test]
fn lot_inside_256_cells_saves_as_version_8() {
    let small = saved(&lot_at([250, 40, 255, 43], [255, 40], [4, 4]));
    assert_eq!(u16::from_le_bytes([small[0], small[1]]), LOT_VERSION);
    let wide = saved(&lot_at([250, 40, 256, 43], [256, 40], [4, 4]));
    assert_eq!(wide.len(), small.len() + 8);
    // Rect bytes follow the 2-byte version, 4-byte configuration id and 1-byte flags.
    assert_eq!(&small[7..11], &[250, 40, 255, 43]);
}

/// Behaviour: a version 8 lot written by the original reads back unchanged.
/// Why: the reader still accepts the narrow layout.
#[test]
fn version_8_round_trips() {
    let bytes = saved(&lot_at([10, 20, 12, 21], [12, 20], [3, 2]));
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    let back = LotImpl::new_default();
    assert!(seg.read(&*back, 1, 2, 3));
    assert_eq!(back.rect(), [10, 20, 12, 21]);
    assert_eq!(back.location(), [12, 20]);
    assert_eq!(back.size(), [3, 2]);
}
