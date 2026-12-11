//! The minimap of a giant city: wider or deeper than 512 cells, or not square.
use super::*;

/// Behaviour: on a 1024 x 1024 city a change at cell (1000, 1000) and one at cell (1000, 8) mark their own blocks
/// dirty and no other, and a full invalidation marks every block of the city.
/// Why: the table held one word per block row for 32 rows (512 cells): block rows past 31 were never painted (the
/// bottom half of a whole-region city stayed blank), and block columns past 31 spilled into the next row's word.
#[test]
fn a_whole_region_city_tracks_every_block() {
    let mut d = DirtyBlocks::for_city(1024, 1024);
    d.invalidate(&GridRect { x1: 1000, y1: 1000, x2: 1000, y2: 1000 });
    assert!(d.is_dirty(62, 62));
    assert!(!d.is_dirty(62, 30) && !d.is_dirty(63, 30));
    d.invalidate(&GridRect { x1: 1000, y1: 8, x2: 1000, y2: 8 });
    assert!(d.is_dirty(0, 62));
    assert!(!d.is_dirty(1, 30));
    d.clear();
    assert!(!d.is_dirty(62, 62));
    d.mark_all();
    for row in 0..64 {
        for col in 0..64 {
            assert!(d.is_dirty(row, col), "block ({col}, {row})");
        }
    }
}

/// Behaviour: the original's cities keep the original's table: 32 words, one per block row, and the same bits.
/// Why: the table is the original's layout; only cities past 512 cells need more.
#[test]
fn original_cities_keep_the_original_dirty_table() {
    for cells in [64, 128, 256] {
        let mut d = DirtyBlocks::for_city(cells, cells);
        d.invalidate(&GridRect { x1: 0, y1: 0, x2: 255, y2: 255 });
        assert_eq!(d.words().len(), DIRTY_ROWS, "{cells} cells");
        assert!(d.words()[..16].iter().all(|w| *w == 0xffff), "{cells} cells");
        assert!(d.words()[16..].iter().all(|w| *w == 0), "{cells} cells");
    }
}

/// Behaviour: the map picture of a city takes the scale of its larger side, so it fits the square map on both axes,
/// centred; the original's cities fill the map from its corner as before.
/// Why: the scale came from the x side alone, so on a city deeper than wide (384 x 640 on a 128-pixel map) the block
/// rows past the map's last row were written past the end of the map, a panic.
#[test]
fn the_picture_fits_the_map_on_both_axes() {
    let pic = |shift, left, top, width, height| TzPicture { shift, left, top, width, height };
    assert_eq!(TzPicture::of(256, 256, 128), pic(1, 0, 0, 128, 128));
    assert_eq!(TzPicture::of(64, 64, 128), pic(-1, 0, 0, 128, 128));
    assert_eq!(TzPicture::of(1024, 1024, 128), pic(3, 0, 0, 128, 128));
    assert_eq!(TzPicture::of(1024, 1024, 64), pic(4, 0, 0, 64, 64));
    assert_eq!(TzPicture::of(384, 640, 128), pic(3, 40, 24, 48, 80));
    assert_eq!(TzPicture::of(640, 384, 128), pic(3, 24, 40, 80, 48));
    assert_eq!(TzPicture::of(640, 640, 128), pic(3, 24, 24, 80, 80));
}

/// Behaviour: a 16 x 16-cell block shrinks to 2 x 2 pixels at shift 3 and to one pixel at shift 4 and more, each
/// pixel the mean colour of its cells; nothing else of the map is written.
/// Why: the resampling had arms for shifts -2 to 2 only, so a city of more than 512 cells on a 128-pixel map (shift
/// 3) painted nothing: a black minimap.
#[test]
fn blocks_shrink_past_shift_2() {
    let mut src = [0u32; 256];
    for z in 0..16 {
        for x in 0..16 {
            src[z * 16 + x] = if x < 8 { 0x0010_2030 } else { 0x0030_4050 };
        }
    }
    let mut dst = vec![0xdead; 16];
    downsample_block(&mut dst, 4, &src, 3);
    assert_eq!(&dst[..6], &[0x0010_2030, 0x0030_4050, 0xdead, 0xdead, 0x0010_2030, 0x0030_4050]);
    assert!(dst[6..].iter().all(|p| *p == 0xdead));
    for shift in [4, 6] {
        let mut dst = vec![0xdead; 4];
        downsample_block(&mut dst, 2, &src, shift);
        assert_eq!(dst, [0x0020_3040, 0xdead, 0xdead, 0xdead], "shift {shift}");
    }
}

/// Behaviour: on a 640 x 384 city, whose picture is 80 x 48 pixels centred in the 128-pixel map, the view frame's
/// corner at the city's far corner lands on the picture's far corner, the situation marker at the city's centre
/// lands on the map's centre, and a click on the picture's far corner centres the camera on the city's far corner;
/// on a square city the picture's fill changes nothing.
/// Why: these mappings stretched both axes over the whole map, so on a rectangular city the frame, the marker and the
/// clicks were off the picture drawn.
#[test]
fn the_frame_marker_and_clicks_follow_the_centred_picture() {
    let fill = TzPicture::of(640, 384, 128).fill(128);
    assert_eq!(fill, [0.625, 0.375]);
    let (sx, sz) = (640.0 * 16.0, 384.0 * 16.0);
    assert_eq!(view_corner_filled(sx - 1.0, sz - 1.0, sx, sz, 0, 128, 0, 0, fill), (103.0, 87.0));
    assert_eq!(view_corner_filled(0.0, 0.0, sx, sz, 0, 128, 0, 0, fill), (23.0, 39.0));
    let m = situation_marker([sx / 2.0, 0.0, sz / 2.0], sx, sz, 0, 128, 128, fill);
    assert_eq!(m, [63.0, 63.0, 65.0, 65.0]);
    let (fx, fz) = map_point_fraction(104, 88, 128, 128, 0, fill);
    assert!((fx - 1.0).abs() < 1e-6 && (fz - 1.0).abs() < 1e-6, "({fx}, {fz})");
    let (fx, fz) = map_point_fraction(64, 64, 128, 128, 0, fill);
    assert!((fx - 0.5).abs() < 1e-6 && (fz - 0.5).abs() < 1e-6, "({fx}, {fz})");

    let square = [1.0, 1.0];
    assert_eq!(TzPicture::of(256, 256, 128).fill(128), square);
    let s = 256.0 * 16.0;
    for rot in 0..4 {
        let pos = [1000.0, 0.0, 3000.0];
        let (mut x, mut z) = (pos[0], pos[2]);
        if rot & 1 != 0 {
            (x, z) = (z, s - x);
        }
        if rot & 2 != 0 {
            (x, z) = (s - x, s - z);
        }
        let (px, pz) = ((128.0 * x) / s, (128.0 * z) / s);
        let want = [px - 1.0, pz - 1.0, px + 1.0, pz + 1.0];
        assert_eq!(situation_marker(pos, s, s, rot, 128, 128, square), want, "rotation {rot}");
    }
}
