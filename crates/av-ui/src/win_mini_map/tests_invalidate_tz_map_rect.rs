use super::*;

/// Checks the bit-iteration loops in `SetArea` and `InitTZMap`.
#[test]
fn size_and_shift_loops() {
    assert_eq!(mini_map_size(0, 0, 150, 120), 64);
    assert_eq!(mini_map_size(0, 0, 128, 300), 128);
    assert_eq!(tz_scale_shift(256, 64), 2);
    assert_eq!(tz_scale_shift(64, 256), -2);
    assert_eq!(tz_scale_shift(128, 128), 0);
}

/// Lists the nine message IDs that `Init` registers with `AddNotification` on `SL::spMS2`, in call order: -1994976106, 1737387578, 663642115, 124359765, -1497917950, -1497917934, 651370177, 651370178, -985853782. Also covers the occupant message pair hooked by `HookOccupantMessages`.
#[test]
fn init_subscription_list_equals_the_originals() {
    assert_eq!(
        NOTIFICATIONS,
        [
            0x8917_1496,
            0x678e_6e3a,
            0x278e_6003,
            0x0769_9455,
            0xa6b7_9602,
            0xa6b7_9612,
            0x26d3_1ec1,
            0x26d3_1ec2,
            0xc53d_10aa
        ]
    );
    assert_eq!((MSG_OCCUPANT_INSERTED, MSG_OCCUPANT_REMOVED), (0x99ef_1142, 0x99ef_1143));
}

/// A 512-cell city has 32 block rows: invalidating blocks at row 20 and row 31 must set exactly that row's bit and never panic.
#[test]
fn invalidate_large_city_rows_20_and_31() {
    let mut dirty = DirtyBlocks::for_city(512, 512);
    dirty.invalidate(&GridRect { x1: 400, y1: 320, x2: 400, y2: 320 });
    assert_eq!(dirty.words()[20], 1 << 25);
    dirty.invalidate(&GridRect { x1: 511, y1: 511, x2: 511, y2: 511 });
    assert_eq!(dirty.words()[31], 1 << 31);
    // Rectangles past the city edge are clamped, not out of bounds.
    dirty.invalidate(&GridRect { x1: 0, y1: 0, x2: 5000, y2: 5000 });
    assert_eq!(dirty.words()[31], u32::MAX);
}

/// A vanilla 256-cell rectangle keeps touching only rows 0..15.
#[test]
fn invalidate_vanilla_rows_unchanged() {
    let mut dirty = DirtyBlocks::for_city(256, 256);
    dirty.invalidate(&GridRect { x1: 0, y1: 0, x2: 255, y2: 255 });
    assert!(dirty.words()[..16].iter().all(|w| *w == 0xffff));
    assert!(dirty.words()[16..].iter().all(|w| *w == 0));
}
