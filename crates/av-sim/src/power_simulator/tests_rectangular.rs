//! The power bitmaps of a rectangular city (a `large_city` block such as 640x384, or its transpose 384x640): one bit
//! per cell, `cell_count_x` bits per row and `cell_count_z` rows. The original game only has square cities, so its
//! code uses one side for both axes; these tests pin that every pass sizes rows by X and counts them by Z.
use super::tests_support::*;
use super::*;

/// The two orientations of the giant city the end-to-end test converts: wide and tall.
const SIZES: [(i32, i32); 2] = [(640, 384), (384, 640)];

/// The cell's bit in one of the simulator's bitmaps, with the city's X count as the row pitch.
fn bit(r: &Rig, pick: fn(&PowerState) -> &Option<Vec<u32>>, x: i32, z: i32) -> bool {
    let pitch = r.sim.city_ref().cell_count_x();
    ::av_lib::su_bitmaps::bit1_pixel_test(pick(&r.sim.st.borrow()).as_ref().unwrap(), pitch, x, z)
}

/// Sets the cell's bit in one of the simulator's bitmaps, with the city's X count as the row pitch.
fn set_bit(r: &Rig, pick: fn(&mut PowerState) -> &mut Option<Vec<u32>>, x: i32, z: i32) {
    let pitch = r.sim.city_ref().cell_count_x();
    ::av_lib::su_bitmaps::bit1_pixel_set(pick(&mut r.sim.st.borrow_mut()).as_mut().unwrap(), pitch, x, z);
}

/// Behaviour: the four bitmaps of a rectangular city hold exactly `x * z` bits and starting them does not panic.
/// Why: they are allocated with `x * z / 32` words, so clearing them as an `x * x` square ran past the end of a wide
/// city (12800 words of 7680) and left part of a tall one uncleared.
#[test]
fn wire_bitmaps_of_a_rectangular_city_hold_its_cells() {
    for (x, z) in SIZES {
        let r = Rig::with_cells(x, z);
        let words = (x * z / 32).cast_unsigned();
        assert_eq!(r.sim.bit_words(), words, "{x}x{z}");
        let st = r.sim.st.borrow();
        for bits in [&st.bits_328, &st.bits_330, &st.bits_340, &st.bits_348] {
            assert_eq!(bits.as_ref().map(Vec::len), Some(words as usize), "{x}x{z}");
        }
    }
}

/// Behaviour: a plant on the last row of a rectangular city powers a consumer wired to it on that row.
/// Why: the spread clears its selection over `x * z` cells and bounds its rows by the Z count; with the X count as
/// the row count, the vertical pass of a wide city read the row past the last one.
#[test]
fn a_plant_on_the_last_row_powers_its_consumer() {
    for (x, z) in SIZES {
        let r = Rig::with_cells(x, z);
        let row = z - 1;
        for cx in x - 40..x {
            set_bit(&r, |st| &mut st.bits_330, cx, row);
        }
        let p = plant(x - 30, row, 1000, 3);
        r.add_plant(&p, 0);
        r.sim.st.borrow_mut().consumption_map[(x - 10).wrap::<usize>()][row.wrap::<usize>()] = 300;
        r.sim.update_power_grid((x - 30).cast_unsigned(), row.cast_unsigned());
        assert!(bit(&r, |st| &st.bits_340, x - 10, row), "{x}x{z}: the consumer is not supplied");
        assert_eq!(r.sim.grid_demand(), 300, "{x}x{z}");
        assert_eq!(r.sim.powered_consumer_count(), 1, "{x}x{z}");
    }
}

/// Behaviour: the selection's horizontal pass reports the row it changed, also below row `x` of a tall city.
/// Why: the "nothing changed" mark must lie past the last row; the X count is smaller than the Z count there.
#[test]
fn horizontal_growth_reports_rows_below_the_width_of_a_tall_city() {
    let (width, height) = (64, 128);
    let words = (width * height / 32) as usize;
    let mut sel = vec![0u32; words];
    let mask = vec![u32::MAX; words];
    ::av_lib::su_bitmaps::bit1_pixel_set(&mut sel, width, 5, 100);
    let (mut lo, mut hi) = (100, 101);
    assert!(bit1_selection_grow_horiz(&mut sel, &mask, width, height, &mut lo, &mut hi));
    assert_eq!((lo, hi), (100, 101));
    assert!(::av_lib::su_bitmaps::bit1_pixel_test(&sel, width, 4, 100));
    assert!(::av_lib::su_bitmaps::bit1_pixel_test(&sel, width, 6, 100));
}

/// Behaviour: growing a selection that touches the last row of a wide bitmap stays inside it and reaches the row
/// above. Why: the vertical range is bounded by the row count, not by the row width.
#[test]
fn growth_on_the_last_row_of_a_wide_bitmap_stays_inside() {
    let (width, height) = (128, 32);
    let words = (width * height / 32) as usize;
    let mut sel = vec![0u32; words];
    let mask = vec![u32::MAX; words];
    ::av_lib::su_bitmaps::bit1_pixel_set(&mut sel, width, 70, height - 1);
    let (mut lo, mut hi) = (height - 1, height);
    let passes = bit1_selection_grow(&mut sel, &mask, width, height, 1, &mut lo, &mut hi);
    assert_eq!(passes, 1);
    assert!(::av_lib::su_bitmaps::bit1_pixel_test(&sel, width, 70, height - 2));
}

/// Behaviour: the cycle's reset clears every supplied cell of a rectangular city, the far corner included.
/// Why: the supplied bitmap holds `x * z` cells; a square clear by the X count overran a wide city and missed the
/// bottom rows of a tall one.
#[test]
fn the_cycle_reset_clears_the_whole_supplied_bitmap() {
    for (x, z) in SIZES {
        let r = Rig::with_cells(x, z);
        set_bit(&r, |st| &mut st.bits_340, x - 1, z - 1);
        r.sim.set_idle_state(0);
        r.sim.do_idle(0);
        assert!(!bit(&r, |st| &st.bits_340, x - 1, z - 1), "{x}x{z}");
        assert_eq!(r.sim.idle_state(), 1, "{x}x{z}");
    }
}

/// Behaviour: a cell whose power changed in the far corner of a rectangular city is redrawn and announced.
/// Why: the changed cells are the XOR of `x * z` cells, and the 8x8 blocks run `x / 8` across and `z / 8` down; with
/// the X count for both, a wide city panicked and the bottom rows of a tall one were never redrawn.
#[test]
fn powered_lots_in_the_far_corner_are_redrawn() {
    for (x, z) in SIZES {
        let r = Rig::with_cells(x, z);
        let (cx, cz) = (x - 3, z - 2);
        set_bit(&r, |st| &mut st.bits_330, cx, cz);
        set_bit(&r, |st| &mut st.bits_340, cx, cz);
        r.sim.update_powered_lots();
        assert_eq!(r.tile(cx, cz), 1, "{x}x{z}: the cell was not redrawn");
        assert_eq!(r.sim.powered_lots_changed(), 1, "{x}x{z}");
        let blocks: Vec<_> = r.world.sent().into_iter().filter(|m| m.id == MSG_POWERED_LOTS_CHANGED).collect();
        assert_eq!(blocks.len(), 1, "{x}x{z}");
        let block = (blocks[0].data(1), blocks[0].data(2), blocks[0].data(3), blocks[0].data(4));
        let u = |v: i32| u64::from(v.cast_unsigned());
        assert_eq!(block, (u(x - 8), u(z - 8), u(x - 1), u(z - 1)), "{x}x{z}");
    }
}
