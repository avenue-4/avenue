//! Data views on cities that are not square, or larger than the minimap: their grids must resample and average
//! without panicking, and the overlay must stay inside its buffer, laid out where the minimap draws the city.
use super::*;
use ::av_networks::fakes::{FakeCityInterface, FakeLotManager, Val};
use av_iface::prelude::ctx;
use av_iface::safe_list::SafeList;
use av_iface::{CityInterface, LotManager};
use framework::libcxx::ByAddress;

fn city(cx: i32, cz: i32) -> Rc<FakeCityInterface> {
    let city = FakeCityInterface::new("city");
    city.ret("CellCountX", cx).ret("CellCountZ", cz).ret("CellWidthX", 16.0f32).ret("CellWidthZ", 16.0f32);
    city.ret("SizeX", (cx * 16).to_f32_lossy()).ret("SizeZ", (cz * 16).to_f32_lossy());
    for name in ["CellCountX", "CellCountZ", "CellWidthX", "CellWidthZ", "SizeX", "SizeZ"] {
        city.quiet(name);
    }
    city
}

fn buffer(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    let b = graphic::buffer::PixelBuffer::new();
    assert!(b.init(w, h, graphic::color_type::BufferColorType::new(9, 32)));
    b.fill_all(0, None);
    b
}

/// The buffer's pixels, line by line.
fn pixels(b: &dyn BufferInterface, w: usize, h: usize) -> Vec<Vec<u32>> {
    assert!(b.lock(0x8040));
    let bits = b.get_color_surface_bits();
    let stride = b.get_color_surface_stride().cast_unsigned() as usize;
    let out = (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    // SAFETY: pixel (x, y) of the locked `w` x `h` surface.
                    unsafe { bits.add(y * stride + x * 4).cast::<u32>().read_unaligned() }
                })
                .collect()
        })
        .collect();
    b.unlock(0x8040);
    out
}

/// A view whose colour table maps index `i` to an opaque grey of level `i`.
fn view() -> Rc<WinMapView> {
    let view = WinMapView::new();
    for (i, c) in view.map_colors.borrow_mut().iter_mut().enumerate() {
        *c = 0xff00_0000 | (i.trunc::<u32>() * 0x0001_0101);
    }
    view
}

/// The pixel the overlay writes for colour index `i`.
fn shown(view: &WinMapView, i: u8) -> u32 {
    view.map_colors.borrow()[usize::from(i)].swap_bytes().rotate_right(8)
}

/// A lot manager with no lots.
fn no_lots() -> Rc<FakeLotManager> {
    let lots = FakeLotManager::new("lots");
    let list: SafeList<ByAddress<Rc<dyn LotInterface>>> = SafeList::new();
    lots.on("GetSafeLotIterator", move |c| c.ret = Val::obj(list.get_iterator()));
    lots.quiet("GetSafeLotIterator");
    lots
}

/// The square resample keeps the original's values; a rectangular one fills every row to the full width instead of
/// leaving the rows past the width empty (a panic on the first of them).
#[test]
fn resample_grid_fills_every_row_of_a_rectangular_city() {
    let src = vec![vec![0u8, 100], vec![200, 50]];
    assert_eq!(
        resample_grid(&src, false, 4, 4),
        vec![vec![0, 25, 75, 100], vec![50, 60, 78, 88], vec![150, 129, 85, 63], vec![200, 163, 88, 50]]
    );
    for (rows, cols) in [(6, 4), (4, 6)] {
        let out = resample_grid(&src, false, rows, cols);
        assert_eq!(out.len(), rows.wrap::<usize>());
        assert!(out.iter().all(|r| r.len() == cols.wrap::<usize>()), "{rows} x {cols}");
    }
}

/// The per-lot average draws from a zeroed copy of the grid. On a city deeper than wide the copy had fewer rows
/// than its sizing loop walked, and on one wider than deep the rows past the depth stayed empty.
#[test]
fn lot_average_copies_a_rectangular_grid() {
    let lots = no_lots();
    ctx().set_lot_manager(Some(lots.clone() as Rc<dyn LotManager>));
    for (cx, cz) in [(2, 4), (4, 2)] {
        let c = city(cx, cz);
        ctx().set_city(Some(c.clone() as Rc<dyn CityInterface>));
        let view = view();
        view.put_lot_average(1);
        view.put_lot_average_zone_mask(!0);
        let grid = vec![vec![9u8; cz.wrap::<usize>()]; cx.wrap::<usize>()];
        let b = buffer(8, 8);
        view.display_standard_uint8_grid(&grid, &*b, 16.0, 16.0);
        // Without lots the copy stays zero.
        let px = pixels(&*b, 8, 8);
        assert!(px.iter().flatten().all(|&p| p == 0 || p == shown(&view, 0)), "{cx} x {cz}");
        assert!(px.iter().flatten().any(|&p| p == shown(&view, 0)), "{cx} x {cz}");
    }
    ctx().set_city(None);
    ctx().set_lot_manager(None);
}

/// A city that is not square keeps its proportions in the overlay and sits where the minimap draws its terrain:
/// centred on the minimap's square. Stretching it over the whole buffer would misplace every cell against the map.
#[test]
fn rectangular_city_overlay_sits_on_the_minimap_picture() {
    let c = city(8, 4);
    ctx().set_city(Some(c.clone() as Rc<dyn CityInterface>));
    let view = view();
    let grid: Vec<Vec<u8>> = (0..8u8).map(|x| (0..4u8).map(|z| 1 + x + 8 * z).collect()).collect();
    let b = buffer(8, 8);
    view.display_standard_uint8_grid(&grid, &*b, 16.0, 16.0);
    let px = pixels(&*b, 8, 8);
    for (y, line) in px.iter().enumerate() {
        for (x, &p) in line.iter().enumerate() {
            let want = if (2..6).contains(&y) { shown(&view, grid[x][y - 2]) } else { 0 };
            assert_eq!(p, want, "pixel ({x}, {y})");
        }
    }
    ctx().set_city(None);
}

/// A grid with more cells than the buffer has pixels is shrunk into the buffer. Drawing it one pixel per cell wrote
/// past the end of the buffer.
#[test]
fn grid_larger_than_the_overlay_is_shrunk_into_it() {
    let c = city(32, 32);
    ctx().set_city(Some(c.clone() as Rc<dyn CityInterface>));
    let view = view();
    let grid: Vec<Vec<u8>> = (0..32u8).map(|x| (0..32u8).map(|z| 1 + x / 4 + 8 * (z / 4)).collect()).collect();
    let b = buffer(8, 8);
    view.display_standard_uint8_grid(&grid, &*b, 16.0, 16.0);
    let px = pixels(&*b, 8, 8);
    for (y, line) in px.iter().enumerate() {
        for (x, &p) in line.iter().enumerate() {
            assert_eq!(p, shown(&view, (1 + x + 8 * y).trunc::<u8>()), "pixel ({x}, {y})");
        }
    }
    ctx().set_city(None);
}

/// An original city (square, a power of two cells on a side) fills the whole overlay; any other city is placed like
/// the minimap's terrain picture.
#[test]
fn overlay_frame_matches_the_minimap_picture() {
    let full = |w: i32, h: i32| OverlayFrame { left: 0, top: 0, width: w, height: h, original: true };
    assert_eq!(OverlayFrame::new(256, 256, 128, 128), full(128, 128));
    assert_eq!(OverlayFrame::new(64, 64, 130, 120), full(130, 120));
    assert_eq!(OverlayFrame::new(1024, 1024, 128, 128), full(128, 128));
    let placed = |left, top, width, height| OverlayFrame { left, top, width, height, original: false };
    assert_eq!(OverlayFrame::new(640, 384, 128, 128), placed(24, 40, 80, 48));
    assert_eq!(OverlayFrame::new(384, 640, 128, 128), placed(40, 24, 48, 80));
    assert_eq!(OverlayFrame::new(768, 512, 128, 128), placed(16, 32, 96, 64));
    assert_eq!(OverlayFrame::new(320, 320, 128, 128), placed(24, 24, 80, 80));
    // The minimap's square is the largest power of two that fits the buffer.
    assert_eq!(OverlayFrame::new(640, 384, 150, 140), placed(24, 40, 80, 48));
}

/// Cell positions (crime incidents, pothole decals) follow the frame: the original scales both axes by the width,
/// any other city lands on its picture.
#[test]
fn cell_pixels_land_in_the_frame() {
    assert_eq!(OverlayFrame::new(256, 256, 128, 128).cell_pixel(10.0, 21.0, 256, 256), (5, 10));
    // The original scales z by the width too.
    assert_eq!(OverlayFrame::new(256, 256, 128, 64).cell_pixel(10.0, 21.0, 256, 256), (5, 10));
    let f = OverlayFrame::new(640, 384, 128, 128);
    assert_eq!(f.cell_pixel(0.0, 0.0, 640, 384), (24, 40));
    assert_eq!(f.cell_pixel(320.0, 192.0, 640, 384), (64, 64));
    assert_eq!(f.cell_pixel(639.0, 383.0, 640, 384), (103, 87));
}

/// A highlight ring on a city that is not square is centred on its position in the city's frame; scaling depth by
/// the width put it 25 pixels off the map under it.
#[test]
fn highlight_ring_is_centred_in_the_frame_of_a_rectangular_city() {
    let c = city(640, 384);
    ctx().set_city(Some(c.clone() as Rc<dyn CityInterface>));
    let view = view();
    view.put_highlight_rect_color(0);
    view.put_highlight_circle_color(0xffff_ffff);
    // The city's centre, with a radius of 1280 m: 10 pixels at 80 pixels for 10240 m.
    *view.highlights.borrow_mut() =
        vec![HighlightInfo { occupant: None, effect: None, intensity: 1280.0, position: [5120.0, 0.0, 3072.0] }];
    let b = buffer(128, 128);
    view.update_draw_highlights(&b, 128, 128);
    let px = pixels(&*b, 128, 128);
    for (x, y) in [(64, 54), (64, 74), (54, 64), (74, 64)] {
        assert_ne!(px[y][x], 0, "ring pixel ({x}, {y})");
    }
    assert_eq!(px[64][64], 0, "the centre stays clear");
    assert_eq!(px[28][64], 0, "nothing at the depth the width scale gave");
    ctx().set_city(None);
}
