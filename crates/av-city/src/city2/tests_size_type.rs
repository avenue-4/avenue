use super::*;

fn size_type(cells: i32) -> i32 {
    let city = City::new_with(1, 1, 1);
    city.st.borrow_mut().cell_count_x = cells;
    city.st.borrow_mut().cell_count_z = cells;
    CityInterface::get_city_size_type(&*city)
}

/// Behaviour: the original three sizes keep their classes and a city wider than 256 cells is class 3.
/// Why: ordinary cities must classify exactly as before, and the giant tile needs its own snapshot size.
#[test]
fn size_classes() {
    assert_eq!([64, 128, 256, 192, 512].map(size_type), [0, 1, 2, 2, 3]);
}

/// Behaviour: a rectangular giant city is class 3 whichever axis is the long one, also when its short side is 256
/// cells or less. Why: the class sizes the snapshot and the thumbnail, and a city is past the original's 256 cells
/// when either side is.
#[test]
fn a_rectangle_takes_the_class_of_its_longer_side() {
    for (x, z) in [(640, 384), (384, 640), (256, 640), (640, 256), (128, 512)] {
        let city = City::new_with(1, 1, 1);
        city.st.borrow_mut().cell_count_x = x;
        city.st.borrow_mut().cell_count_z = z;
        assert_eq!(CityInterface::get_city_size_type(&*city), GIANT_SIZE_TYPE, "{x}x{z}");
    }
}

/// Behaviour: every size class has a snapshot width and a bottom height, each twice the previous one's.
/// Why: the thumbnail code indexes both tables by the class of the city, unchecked.
#[test]
fn snapshot_tables_cover_the_giant_class() {
    let t = GIANT_SIZE_TYPE as usize;
    assert_eq!(K_SNAPSHOT_PIXEL_WIDTHS[t], 2 * K_SNAPSHOT_PIXEL_WIDTHS[t - 1]);
    assert_eq!(K_SNAPSHOT_PIXEL_BOTTOM_HEIGHTS[t], 2 * K_SNAPSHOT_PIXEL_BOTTOM_HEIGHTS[t - 1]);
}

/// Behaviour: the three original size types keep their table dimensions; a giant city's snapshot is as wide as
/// its cells on both axes (2 px per cell on each half of the diamond) with a bottom a quarter of the width.
/// Why: a 1024x768 or 1024x1024 city looked up in the 4-entry table was cropped to the 512x512 city's 1024 px.
#[test]
fn snapshot_dimensions_follow_the_cells_of_a_giant_city() {
    assert_eq!(snapshot_pixel_dimensions(0, 64, 64), (128, 32));
    assert_eq!(snapshot_pixel_dimensions(1, 128, 128), (256, 64));
    assert_eq!(snapshot_pixel_dimensions(2, 256, 256), (512, 128));
    assert_eq!(snapshot_pixel_dimensions(2, 192, 256), (512, 128));
    assert_eq!(snapshot_pixel_dimensions(3, 512, 512), (1024, 256));
    assert_eq!(snapshot_pixel_dimensions(3, 1024, 768), (1792, 448));
    assert_eq!(snapshot_pixel_dimensions(3, 768, 1024), (1792, 448));
    assert_eq!(snapshot_pixel_dimensions(3, 1024, 1024), (2048, 512));
    // A giant class never gets less than the 512x512 city's table entry.
    assert_eq!(snapshot_pixel_dimensions(3, 384, 256), (1024, 256));
    // More than 256 cells on either side is giant whatever the class says.
    assert_eq!(snapshot_pixel_dimensions(2, 1024, 256), (1280, 320));
    assert_eq!(snapshot_pixel_dimensions(2, 256, 1024), (1280, 320));
}

/// Behaviour: an original city's capture rectangle is the original's: centred, from the top of the view to the
/// view's middle plus the bottom height, one pixel wider on each side. Why: vanilla thumbnails stay bit-exact.
#[test]
fn an_original_city_captures_the_original_rectangle() {
    let r = snapshot_capture_rect((1024, 768), 512, 128, false);
    assert_eq!(r, SnapshotRect { x: 255, y: 0, w: 514, h: 512 });
    assert_eq!(
        snapshot_tiles(r, (1024, 768)),
        vec![SnapshotTile { pan: (0, 0), x: 255, y: 0, w: 514, h: 512, dst: (0, 0) }]
    );
    let r = snapshot_capture_rect((800, 600), 128, 32, false);
    assert_eq!(r, SnapshotRect { x: 335, y: 0, w: 130, h: 332 });
}

/// Behaviour: a giant city's rectangle keeps room above its diamond for tall buildings, so it starts above the
/// view when the view is short. Why: the top half of a 1024x1024 city is 512 px, more than half a 768 px view.
#[test]
fn a_giant_rectangle_reaches_above_a_short_view() {
    let r = snapshot_capture_rect((1366, 768), 1792, 448, true);
    assert_eq!(r, SnapshotRect { x: -214, y: -320, w: 1794, h: 1152 });
    // A tall view already has the room: the rectangle is the original's.
    let r = snapshot_capture_rect((2560, 1600), 1024, 256, true);
    assert_eq!(r, SnapshotRect { x: 767, y: 0, w: 1026, h: 1056 });
}

fn assert_tiles_cover(r: SnapshotRect, view: (i32, i32)) -> Vec<SnapshotTile> {
    let tiles = snapshot_tiles(r, view);
    let mut covered = vec![0u8; (r.w * r.h) as usize];
    for t in &tiles {
        assert!(t.x >= 0 && t.y >= 0 && t.x + t.w <= view.0 && t.y + t.h <= view.1, "{t:?} leaves the view {view:?}");
        // The tile's screen pixels show the virtual pixels at screen + pan.
        assert_eq!((t.x + t.pan.0 - r.x, t.y + t.pan.1 - r.y), t.dst, "{t:?}");
        for yy in t.dst.1..t.dst.1 + t.h {
            for xx in t.dst.0..t.dst.0 + t.w {
                covered[(yy * r.w + xx) as usize] += 1;
            }
        }
    }
    assert!(covered.iter().all(|&c| c == 1), "every pixel of {r:?} is captured exactly once");
    tiles
}

/// Behaviour: a rectangle larger than the view, or starting left of it or above it, is captured as view-sized
/// tiles that each pan the camera and together cover every pixel exactly once.
/// Why: the snapshot clips to the screen, so a 1794 px wide thumbnail on a 1366 px view lost its sides.
#[test]
fn a_rectangle_larger_than_the_view_is_tiled_without_gaps_or_overlap() {
    let r = snapshot_capture_rect((1366, 768), 1792, 448, true);
    assert_eq!(assert_tiles_cover(r, (1366, 768)).len(), 4);
    let r = snapshot_capture_rect((1600, 1200), 2048, 512, true);
    assert_eq!(assert_tiles_cover(r, (1600, 1200)).len(), 4);
    let r = snapshot_capture_rect((1920, 1080), 1024, 256, true);
    assert_eq!(assert_tiles_cover(r, (1920, 1080)).len(), 1);
    // Only the room above the city leaves a wide but short view: one tile, panned up.
    let r = snapshot_capture_rect((2400, 1000), 1024, 256, true);
    assert_eq!(r.y, -12);
    let tiles = assert_tiles_cover(r, (2400, 1000));
    assert_eq!(tiles, vec![SnapshotTile { pan: (687, -12), x: 0, y: 0, w: 1026, h: 768, dst: (0, 0) }]);
    // A too-small window for an original city is tiled as well.
    let r = snapshot_capture_rect((400, 300), 512, 128, false);
    assert_eq!(assert_tiles_cover(r, (400, 300)).len(), 2);
}

/// Behaviour: a rectangle inside the view is one tile without a pan, at the rectangle itself.
/// Why: the fitting path must make exactly the original's snapshot calls.
#[test]
fn a_fitting_rectangle_is_one_unpanned_tile() {
    for (view, snap, bottom, giant) in
        [((1024, 768), 128, 32, false), ((1024, 768), 256, 64, false), ((2560, 1440), 1024, 256, true)]
    {
        let r = snapshot_capture_rect(view, snap, bottom, giant);
        let t = snapshot_tiles(r, view);
        assert_eq!(t, vec![SnapshotTile { pan: (0, 0), x: r.x, y: r.y, w: r.w, h: r.h, dst: (0, 0) }]);
    }
}
