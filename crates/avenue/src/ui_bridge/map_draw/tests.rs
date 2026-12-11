//! Tests of the minimap picture: the colour and ramp math, the style file, the map's geometry, the raster pass
//! against the approved POC's own output, and the whole picture of a tiny city.

use super::*;
use crate::map_data::{DataGrid, LotInfo, NetworkPiece};

// ---- A tiny city ---------------------------------------------------------------------------------------------------

/// A 6 x 5 cell city with a slope, a hill, a lake in its top-left corner, every zone type, lots of every sort, a
/// road, a highway and a lone rail piece. The POC golden below is its raster as the POC paints it.
fn tiny_city() -> (Ground, Cover) {
    let (cx, cz, sea) = (6usize, 5usize, 100.0f32);
    let vw = cx + 1;
    let mut altitude = vec![0.0; vw * (cz + 1)];
    for z in 0..=cz {
        for x in 0..=cx {
            let hill = if x == 3 && z == 2 { 12.0 } else { 0.0 };
            let ridge = if x >= 5 && z >= 4 { 30.0 } else { 0.0 };
            altitude[z * vw + x] = 96.0 + 3.0 * x.to_f32_lossy() + 2.0 * z.to_f32_lossy() + hill + ridge;
        }
    }
    let water = altitude.iter().map(|a| (sea - a).max(0.0)).collect();
    let ground = Ground::new((cx, cz), sea, altitude, water).expect("the grids fit the cells");
    #[rustfmt::skip]
    let zones = vec![
        1, 2, 3, 4, 5, 6,
        7, 8, 9, 10, 11, 15,
        0, 2, 2, 15, 0, 14,
        5, 5, 0, 3, 3, 0,
        0, 0, 13, 12, 0, 1,
    ];
    let lot = |rect: [i32; 4], zone: i32, built: bool, kind: &'static str| LotInfo {
        rect,
        zone,
        wealth: 1,
        state: 1,
        built,
        kind,
    };
    let lots = [
        lot([1, 2, 2, 2], 2, true, ""),
        lot([3, 2, 3, 2], 15, true, "park"),
        lot([0, 3, 1, 3], 5, false, ""),
        lot([3, 3, 4, 3], 3, true, "civic"),
        lot([5, 1, 5, 1], 15, true, ""),
    ];
    let mut networks: Vec<NetworkPiece> = (0..6).map(|x| NetworkPiece { x, z: 4, kind: 0, edges: 0 }).collect();
    // A highway down column 2 whose pieces say they connect north (byte 1) and south (byte 3).
    networks.extend((0..5).map(|z| NetworkPiece { x: 2, z, kind: 2, edges: 0xff00_ff00 }));
    networks.push(NetworkPiece { x: 5, z: 0, kind: 1, edges: 0 });
    (ground.clone(), Cover::new(ground.cells, zones, &networks, &lots))
}

/// The console theme's `minimap.toml` with `style` set to `name`.
fn preset(name: &str) -> Style {
    let set = avenue_ui::ThemeSet::builtin("default");
    let text = set.data("minimap.toml").expect("the console theme has a minimap.toml");
    Style::from_toml(&text.replacen("style = \"calm\"", &format!("style = \"{name}\""), 1)).expect(name)
}

fn raster(ground: &Ground, cover: &Cover, style: &Style, grid: Grid) -> Vec<[u8; 4]> {
    let samples = ground_samples(ground, style, grid);
    let mut pixels = vec![[0u8; 4]; grid.n * grid.n];
    let source = RasterSource { samples: &samples, cells: ground.cells, cover, data: None, style, grid };
    source.paint(&mut pixels, [0, 0, grid.n, grid.n]);
    pixels
}

fn close<const N: usize>(a: [f32; N], b: [f32; N]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
}

// ---- Colour --------------------------------------------------------------------------------------------------------

/// The style file's colours are CSS colours, read as a browser reads them (the POC's colours are written so).
#[test]
fn css_colours_read_as_a_browser_reads_them() {
    assert_eq!(parse_color("#fff7e4"), Some([255.0, 247.0, 228.0, 1.0]));
    assert_eq!(parse_color(" #0f08 "), Some([0.0, 255.0, 0.0, 136.0 / 255.0]));
    assert_eq!(parse_color("rgba(70, 60, 40, 0.32)"), Some([70.0, 60.0, 40.0, 0.32]));
    assert_eq!(parse_color("rgb(1,2,3)"), Some([1.0, 2.0, 3.0, 1.0]));
    for bad in ["", "white", "#12", "#gggggg", "rgb(1, 2)", "rgba(1, 2, 3)", "hsl(1, 2%)"] {
        assert_eq!(parse_color(bad), None, "{bad:?}");
    }
    // hsl() as CSS defines it (the references are Python's colorsys).
    assert!(close(hsl(0.0, 100.0, 50.0), [255.0, 0.0, 0.0]));
    assert!(close(hsl(211.0, 34.0, 80.0), [186.66, 203.422, 221.34]));
    assert!(close(hsl(100.0, 33.0, 74.0), [181.407, 210.579, 166.821]));
    assert!(close(hsl(34.0, 44.0, 58.0), [195.024, 154.183, 100.776]));
    let [r, g, b, a] = parse_color("hsla(211, 34%, 80%, 0.5)").unwrap();
    assert!(close([r, g, b], hsl(211.0, 34.0, 80.0)) && a == 0.5);
    assert!(close(grey([100.0, 200.0, 50.0]), [153.5; 3]));
    assert_eq!(mix([0.0, 100.0, 200.0], [100.0, 100.0, 0.0], 0.25), [25.0, 100.0, 150.0]);
}

/// The ground's and water's colours are bands between stops: the first colour before them, the last after them,
/// straight blends between.
#[test]
fn bands_blend_between_their_stops() {
    let stops = [(0.0, [0.0, 0.0, 0.0]), (10.0, [100.0, 200.0, 0.0]), (30.0, [100.0, 0.0, 255.0])];
    assert_eq!(band(&stops, -5.0), [0.0, 0.0, 0.0]);
    assert_eq!(band(&stops, 5.0), [50.0, 100.0, 0.0]);
    assert_eq!(band(&stops, 20.0), [100.0, 100.0, 127.5]);
    assert_eq!(band(&stops, 99.0), [100.0, 0.0, 255.0]);
    assert_eq!(band(&[], 1.0), [0.0; 3]);
}

/// A data view's colours are its exemplar's ramp spread over the 256 values the way the game spreads them, and a
/// value between whole values blends the two; its place along the legend sets how strongly it shows.
#[test]
fn data_views_paint_with_their_own_ramp() {
    let palette = ramp_palette(&[(10, 0xff00_0000), (20, 0x80ff_0000), (20, 0xff00_00ff)]);
    assert_eq!(palette.len(), 256);
    assert_eq!(palette[0], [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(palette[10], [0.0, 0.0, 0.0, 1.0]);
    assert!(close(palette[15], [127.5, 0.0, 0.0, 191.5 / 255.0]));
    assert!(close(palette[20], [255.0, 0.0, 0.0, 128.0 / 255.0]));
    assert_eq!(palette[21], [0.0, 0.0, 255.0, 1.0]);
    assert_eq!(palette[255], [0.0, 0.0, 255.0, 1.0]);

    let grid = DataGrid {
        grid_view: 2,
        tracts: (3, 3),
        values: vec![200; 9],
        ramp: vec![(0, 0xff00_0000), (255, 0xff00_ff00)],
    };
    let layer = DataLayer::new(&grid).expect("a 3 x 3 grid with a ramp");
    for (u, v) in [(0.0, 0.0), (2.5, 4.9), (5.9, 1.0)] {
        assert!((layer.sample(u, v, (6, 5)) - 200.0).abs() < 1e-4);
    }
    let (colour, place) = layer.colour(200.5);
    assert!(close(rgb(colour), [0.0, 200.5, 0.0]) && colour[3] == 1.0);
    assert!((place - 200.5 / 255.0).abs() < 1e-6);
    // A value grid softened: one hot tract spreads to its neighbours, the total shape kept.
    let mut hot = grid.clone();
    hot.values = vec![0, 0, 0, 0, 160, 0, 0, 0, 0];
    let layer = DataLayer::new(&hot).unwrap();
    assert_eq!(layer.values[4], 40.0);
    assert_eq!(layer.values[0], 160.0 / 9.0);
    assert_eq!(DataLayer::new(&DataGrid { tracts: (1, 1), values: vec![1], ..grid.clone() }), None);
    assert_eq!(DataLayer::new(&DataGrid { ramp: Vec::new(), ..grid }), None);
}

// ---- The style file ------------------------------------------------------------------------------------------------

/// The console theme's `minimap.toml` picks `calm`, and its `calm` is the built-in style (the look the HUD falls
/// back to when a theme has no file).
#[test]
fn the_console_style_file_is_the_built_in_calm() {
    assert_eq!(preset("calm"), Style::default());
}

/// The other presets: what a preset leaves out comes from `calm`, a line's look as a whole (ink's highway has no
/// casing), and a table such as `[ink.frame]` key by key (ink's frame keeps calm's widths).
#[test]
fn presets_take_what_they_leave_out_from_calm() {
    let calm = Style::default();
    let ink = preset("ink");
    assert_eq!(ink.relief, 0.5);
    assert_eq!(ink.land[0], (0.0, [27.0, 36.0, 49.0]));
    assert_eq!(ink.lines[4].casing, None);
    assert_eq!(ink.frame.line, [255.0, 181.0, 71.0, 1.0]);
    assert_eq!((ink.frame.width, ink.frame.halo_width), (calm.frame.width, calm.frame.halo_width));
    let contours = ink.contours.expect("ink draws contours");
    assert_eq!((contours.every, contours.major), (10.0, 50.0));
    assert!(close(contours.major_color, [140.0, 175.0, 220.0, 0.2]));
    assert_eq!(ink.zone[0][0], [92.0, 194.0, 74.0, 0.16]);
    assert_eq!(ink.seams, 0.0);
    assert_eq!((ink.data.grey, ink.data.amount, ink.data.alpha), (0.0, 0.0, [0.26, 0.6]));

    let satellite = preset("satellite");
    assert_eq!((satellite.seams, satellite.empty, satellite.relief), (0.16, 0.22, 1.5));
    assert_eq!(satellite.land.len(), 7);
    assert_eq!(satellite.contours, None);
    assert_eq!(satellite.lines[4].casing, Some([30.0, 30.0, 30.0, 0.3]));
    assert_eq!(satellite.data.tint, [214.0, 212.0, 204.0]);
}

/// A file that names a style it does not have, or gives a wrong value, is refused with what is wrong.
#[test]
fn a_wrong_style_file_says_what_is_wrong() {
    assert!(Style::from_toml("style = \"nope\"\n[calm]\n").unwrap_err().contains("[nope]"));
    let error = Style::from_toml("[calm.lines]\nroad = { color = \"blue-ish\" }\n").unwrap_err();
    assert!(error.contains("color"), "{error}");
    assert!(Style::from_toml("[calm]\nrelief = \"high\"\n").unwrap_err().contains("relief"));
    assert!(Style::from_toml("[calm.zone]\nresidential = [\"#fff\"]\n").unwrap_err().contains("residential"));
    // No file content at all is the built-in style; `shore = false` turns the shoreline off.
    assert_eq!(Style::from_toml("[calm]\n"), Ok(Style::default()));
    assert_eq!(Style::from_toml("[calm]\nshore = false\n").unwrap().shore, None);
}

// ---- Geometry ------------------------------------------------------------------------------------------------------

/// The map turns with the camera as the classic minimap does: its view frame corners land where the classic's own
/// `view_corner` puts them, and a click goes back to the world point under it.
#[test]
fn the_map_turns_like_the_classic_minimap() {
    let size = (96.0f32, 80.0f32);
    let n = 40usize;
    let ground = [[10.0, 8.0], [70.0, 12.0], [66.0, 60.0], [24.0, 58.0]];
    for rot in 0..4 {
        let corners = frame_corners(&ground, size, rot, n);
        for ([x, z], (px, py)) in ground.iter().zip(corners) {
            let (cx, cy) = view_corner(*x, *z, size.0, size.1, rot, 40, 0, 0);
            assert_eq!((px, py), (cx + 0.5, cy + 0.5));
            // The same place as the map's own projection (the classic divides by size - 1 and floors).
            let (mx, my) = world_to_map(x / size.0, z / size.1, rot);
            assert!((mx * 39.0 - cx).abs() <= 1.5 && (my * 39.0 - cy).abs() <= 1.5, "rot {rot}");
        }
        for (mx, my) in [(0.1, 0.2), (0.5, 0.5), (0.9, 0.35), (0.25, 0.75)] {
            let (fx, fz) = map_to_world(mx, my, rot);
            let back = world_to_map(fx, fz, rot);
            assert!((back.0 - mx).abs() < 1e-6 && (back.1 - my).abs() < 1e-6);
            // The click: the classic's own formula is the inverse of the projection.
            let (cx, cz) = click_target(mx * 200.0, my * 200.0, 200.0, rot);
            assert!((cx - fx).abs() < 1e-6 && (cz - fz).abs() < 1e-6, "rot {rot}");
        }
        // A click is kept inside the city.
        let (cx, cz) = click_target(-20.0, 500.0, 200.0, rot);
        assert!((0.0..=1.0).contains(&cx) && (0.0..=1.0).contains(&cz));
    }
    // A quarter turn puts the city's north-west corner at the map's bottom left.
    assert_eq!(world_to_map(0.0, 0.0, 0), (0.0, 0.0));
    assert_eq!(world_to_map(0.0, 0.0, 1), (0.0, 1.0));
    assert_eq!(world_to_map(0.0, 0.0, 2), (1.0, 1.0));
    assert_eq!(world_to_map(0.0, 0.0, 3), (1.0, 0.0));
}

/// The view frame: the outline on whole pixels in its colour, mitred corners, a halo just outside, a light fill
/// inside; a view that is not a convex outline is still outlined.
#[test]
fn the_view_frame_is_drawn_on_whole_pixels() {
    let style = Style::default();
    let n = 20;
    let ground_colour = [100u8, 120, 90, 255];
    let mut pixels = vec![ground_colour; n * n];
    let grid = Grid { n, rot: 0, hi_dpi: false };
    let corners = [(5.5, 5.5), (15.5, 5.5), (15.5, 15.5), (5.5, 15.5)];
    let area = draw_frame(&mut pixels, n, corners, &style.frame, grid);
    let at = |x: usize, y: usize| pixels[y * n + x];
    for p in [(10, 5), (5, 5), (15, 15), (5, 10), (15, 9)] {
        assert_eq!(at(p.0, p.1), [255, 250, 240, 255], "{p:?} is on the outline");
    }
    let halo = |c: u8, h: f32| byte(lerp(f32::from(c), h, 0.55));
    let expected = [halo(100, 20.0), halo(120, 24.0), halo(90, 30.0), 255];
    for p in [(10, 4), (4, 4), (16, 16), (4, 10)] {
        assert_eq!(at(p.0, p.1), expected, "{p:?} is in the halo");
    }
    let fill = |c: u8| byte(lerp(f32::from(c), 255.0, 0.12));
    assert_eq!(at(10, 10), [fill(100), fill(120), fill(90), 255]);
    assert_eq!(at(10, 2), ground_colour);
    assert!(area[0] <= 3 && area[1] <= 3 && area[2] >= 18 && area[3] >= 18);
    // At 2x the outline is two pixels wide, on pixel edges.
    let mut pixels = vec![ground_colour; n * n];
    draw_frame(&mut pixels, n, corners, &style.frame, Grid { hi_dpi: true, ..grid });
    assert_eq!(pixels[5 * n + 10], [255, 250, 240, 255]);
    assert_eq!(pixels[6 * n + 10], [255, 250, 240, 255]);
    // A bow tie (not convex) is outlined all the same.
    let mut pixels = vec![ground_colour; n * n];
    draw_frame(&mut pixels, n, [(5.5, 5.5), (15.5, 15.5), (15.5, 5.5), (5.5, 15.5)], &style.frame, grid);
    assert_eq!(pixels[5 * n + 10], ground_colour);
    assert_eq!(pixels[10 * n + 10], [255, 250, 240, 255]);
}

/// Network lines: a road along a row of cells is one straight line through the cells' centres; a highway whose
/// pieces say they connect north and south runs down its column; a piece with nothing to connect to is a short dash.
#[test]
fn network_lines_follow_the_connections() {
    let (_, cover) = tiny_city();
    let grid = Grid { n: 60, rot: 0, hi_dpi: false };
    // A cell is 10 x 12 pixels. Road (class 2) along row 4: its pieces connect to their neighbours west and east,
    // the row's ends one side only; one pixel wide, on the centres of pixel row 54.
    let road = network_segments(&cover, 2, grid, 1.0);
    assert_eq!(road.len(), 10);
    assert!(road.iter().all(|s| s[1] == 54.5 && s[3] == 54.5));
    // Highway (class 4) down column 2: through the column's middle, two pixels wide, on the pixel edge at 25.
    let highway = network_segments(&cover, 4, grid, 2.0);
    assert_eq!(highway.len(), 10);
    assert!(highway.iter().all(|s| s[0] == 25.0 && s[2] == 25.0));
    // Rail: class 1, one lone piece.
    let rail = network_segments(&cover, 1, grid, 1.0);
    assert_eq!(rail.len(), 1);
    // Stroked in white: the road's pixel row is covered from the first cell's centre to the last's, round caps
    // included, and the rows next to it are not touched.
    let (black, white) = ([0u8, 0, 0, 255], [255u8, 255, 255, 255]);
    let mut pixels = vec![black; 60 * 60];
    stroke(&mut pixels, 60, &road, 1.0, [255.0, 255.0, 255.0, 1.0], 1.0, [0, 0, 60, 60]);
    let at = |pixels: &[[u8; 4]], x: usize, y: usize| pixels[y * 60 + x];
    assert!((5..=55).all(|x| at(&pixels, x, 54) == white));
    assert!(at(&pixels, 4, 54) == black && at(&pixels, 56, 54) == black);
    assert!((0..60).all(|x| at(&pixels, x, 53) == black && at(&pixels, x, 55) == black));
    // Clipped: nothing outside the clip changes.
    let mut clipped = vec![black; 60 * 60];
    stroke(&mut clipped, 60, &road, 1.0, [255.0, 255.0, 255.0, 1.0], 1.0, [0, 0, 30, 60]);
    assert!((5..30).all(|x| at(&clipped, x, 54) == white) && (30..60).all(|x| at(&clipped, x, 54) == black));
}

// ---- The raster against the POC ------------------------------------------------------------------------------------

/// The raster pass is the approved POC's own (its `paintRaster` routine): the tiny city painted by
/// the POC in its calm and satellite looks, at two quarter turns, is what this port paints, to a unit of a channel
/// (the POC computes in doubles, the port in floats).
#[test]
fn the_raster_is_the_pocs() {
    let (ground, cover) = tiny_city();
    let satellite = preset("satellite");
    let calm = Style::default();
    let cases: [(&Style, i32, &[&str]); 4] = [
        (&calm, 0, &POC_CALM_0),
        (&calm, 1, &POC_CALM_1),
        (&satellite, 0, &POC_SATELLITE_0),
        (&satellite, 1, &POC_SATELLITE_1),
    ];
    for (style, rot, golden) in cases {
        let golden = golden.concat();
        let expected: Vec<u8> =
            (0..golden.len()).step_by(2).map(|i| u8::from_str_radix(&golden[i..i + 2], 16).unwrap()).collect();
        let pixels = raster(&ground, &cover, style, Grid { n: 12, rot, hi_dpi: false });
        let got: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        assert_eq!(got.len(), expected.len());
        let worst = got.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 1, "rot {rot}: a channel differs from the POC's by {worst}");
    }
}

// ---- The whole picture ---------------------------------------------------------------------------------------------

/// A picture of the tiny city with its lines and a view frame.
fn picture(style: Style, rot: i32, hi_dpi: bool) -> Picture {
    let (ground, cover) = tiny_city();
    let mut picture = Picture::default();
    picture.set_grid(Grid { n: 36, rot, hi_dpi });
    picture.set_style(style);
    picture.set_ground(ground);
    picture.set_cover(cover);
    picture.set_view(Some(([[20.0, 10.0], [70.0, 12.0], [66.0, 60.0], [24.0, 58.0]], (96.0, 80.0))));
    picture
}

fn fnv(pixels: &[[u8; 4]]) -> u64 {
    pixels.iter().flatten().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3))
}

/// Writes the picture as a PPM when `MAP_DRAW_DUMP` names a folder, to look at it.
fn dump(name: &str, picture: &Picture) {
    let Some(dir) = std::env::var_os("MAP_DRAW_DUMP") else { return };
    let n = picture.grid().n;
    let mut bytes = format!("P6 {n} {n} 255\n").into_bytes();
    bytes.extend(picture.pixels().iter().flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), bytes).unwrap();
}

/// The golden picture of the tiny city in every look: its pixels' hash is fixed, so any change to how the map is
/// drawn shows here.
#[test]
fn the_tiny_city_golden_pictures() {
    let looks = [
        ("calm", Style::default(), 0, false),
        ("calm-rot1-2x", Style::default(), 1, true),
        ("ink", preset("ink"), 0, false),
        ("satellite", preset("satellite"), 3, false),
    ];
    let hashes: Vec<String> = looks
        .into_iter()
        .map(|(name, style, rot, hi_dpi)| {
            let mut picture = picture(style, rot, hi_dpi);
            assert_eq!(picture.render(), Some([0, 0, 36, 36]));
            dump(name, &picture);
            format!("{name}: {:016x}", fnv(picture.pixels()))
        })
        .collect();
    assert_eq!(hashes, GOLDEN);
}

/// Only what changed is painted again, and the result is the picture painted from scratch: a camera move redraws
/// the frame alone, a changed cell its neighbourhood, a data view the whole map; nothing changed, nothing painted.
#[test]
fn a_change_repaints_only_what_it_touches() {
    let mut live = picture(Style::default(), 0, false);
    live.render();
    assert_eq!(live.render(), None, "nothing changed");

    let moved = ([[30.0, 20.0], [80.0, 22.0], [76.0, 70.0], [34.0, 68.0]], (96.0, 80.0));
    live.set_view(Some(moved));
    let area = live.render().expect("the frame moved");
    assert!(area != [0, 0, 36, 36]);
    let mut fresh = picture(Style::default(), 0, false);
    fresh.set_view(Some(moved));
    fresh.render();
    assert!(live.pixels() == fresh.pixels(), "a moved frame looks as one drawn from scratch");

    // A lot gets its building: only the pixels around it are painted again.
    let (ground, mut cover) = tiny_city();
    let lot = cover.lot_of[3 * 6].unwrap();
    cover.lots[lot].built = true;
    live.set_cover(cover.clone());
    let area = live.render().expect("a cell changed");
    assert!(area[2] - area[0] < 36 && area[3] - area[1] < 36, "{area:?}");
    let mut fresh = picture(Style::default(), 0, false);
    fresh.set_view(Some(moved));
    fresh.set_ground(ground);
    fresh.set_cover(cover);
    fresh.render();
    assert!(live.pixels() == fresh.pixels(), "a repainted cell looks as one painted from scratch");

    // A data view paints the whole map, under lines at their data-view opacity.
    let grid = DataGrid {
        grid_view: 2,
        tracts: (3, 3),
        values: vec![128; 9],
        ramp: vec![(0, 0xff00_0000), (255, 0xff00_ff00)],
    };
    live.set_data(DataLayer::new(&grid));
    assert_eq!(live.render(), Some([0, 0, 36, 36]));
    let land = live.pixels()[17 * 36 + 8];
    assert!(land[1] > land[0] && land[1] > land[2], "the view's green shows: {land:?}");
}

/// A data view's values read again repaint only around the tracts whose value changed, and the result is the
/// picture painted from scratch with the new values.
#[test]
fn new_data_view_values_repaint_only_the_tracts_that_changed() {
    let grid = |hot: u8| DataGrid {
        grid_view: 2,
        tracts: (6, 5),
        values: (0..30).map(|i| if i == 0 { hot } else { 100 }).collect(),
        ramp: vec![(0, 0xff00_0000), (255, 0xff00_ff00)],
    };
    let mut live = picture(Style::default(), 0, false);
    live.set_data(DataLayer::new(&grid(100)));
    live.render();
    live.set_data(DataLayer::new(&grid(250)));
    let area = live.render().expect("a tract changed");
    assert!(area[2] < 36 && area[3] < 36, "only the top-left corner: {area:?}");
    let mut fresh = picture(Style::default(), 0, false);
    fresh.set_data(DataLayer::new(&grid(250)));
    fresh.render();
    assert!(live.pixels() == fresh.pixels(), "the repainted tracts look as ones painted from scratch");
    live.set_data(DataLayer::new(&grid(250)));
    assert_eq!(live.render(), None, "the same values paint nothing");
}

/// A repaint bigger than a frame's share is spread over the next renders, a band of rows each, and ends as the
/// picture painted at once.
#[test]
fn a_big_repaint_is_spread_over_frames() {
    let mut whole = picture(Style::default(), 0, false);
    whole.render();
    let mut banded = picture(Style::default(), 0, false);
    let mut renders = 0;
    while let Some(area) = banded.render_within(36 * 10) {
        renders += 1;
        assert!(renders <= 4, "36 rows, 10 a render: {area:?}");
    }
    assert_eq!(renders, 4);
    assert!(banded.pixels() == whole.pixels(), "the bands make the picture painted at once");
}

/// The hashes of the golden pictures (FNV-1a of their RGBA bytes).
const GOLDEN: [&str; 4] = [
    "calm: 5a6941c18a455463",
    "calm-rot1-2x: ba13f4db85e9e049",
    "ink: 2868741c761bbc93",
    "satellite: 56c94eac35451bf3",
];

/// The POC's raster of the tiny city (its `paintRaster` routine, 12 x 12 pixels, RGB in hex).
const POC_CALM_0: [&str; 9] = [
    "92bbc99ac1cea0c5d0b7d0a6afce92b1d094cedac9cdd9c8becec2bfcec2b0c3bcb0c4bd96becc9dc4cfb2cdabbbd2a0",
    "b0cf94b4d396d1ddcbcfdacabecec2bfcec2b0c3bcb0c4bd9bc1ceafcbc3c6d0a0c9d2a2c2cc96c6cf99ced7c4cbd4c1",
    "c1ccbcc2cdbdbec8c4bec8c59ec4d0c1d3bbd6d1a3d9d4a6d5c899d6c99ac9cfbac2c8b4c0c5b2c4cab6cccccccccccc",
    "c8d6b7d3dbb3cbd4a0ced7a2cbcd98cacc98b9cbb2adbfa8bac0a9c8ceb5cbcdc7cbcdc8d4deb4d7e0b6a7d792a9d994",
    "a8d993a4d4908fc7a08bc29cd0d6afe3e9bfcdd2bdcdd2bdd6dfb6d8e0b7a6d691a7d792a5d5919fcd8b8bc29c8fc7a0",
    "e0e6bdeaf0c5cfd4bfd0d5bfc3d2bec4d2beb7cfb5b8d0b5c8d9aab9c99eb3b9c4bdc3cfd6d0dcd9d3dee9eec8e9edc8",
    "bdcdc1bdcdc1becdc1becec2d8dfb6d1d7b0cabfdcd0c5e2d3c8e6d5c9e8fbfcd1f9facfcbd7bccbd7bcccd8bdccd8bd",
    "d0d6b8d0d6b7cccacecfcdd1e3dfd9eae4def1f7cceff4cbd9e1b8dae1b8dae2b9dbe2b9c6ccb7c6ccb7cbd1bbced4be",
    "f2f6cbfefed3e1edc3e0ecc2d9e1b8dae2b8dbe2b9dce3b9c6ccb7c6ccb8cbd1bcced4bef1f5cafbfbd1e0ebc1dee9c0",
];
const POC_CALM_1: [&str; 9] = [
    "95a8a696a8a6a5afaeb5b5b5b4b5b1bfc4b1c8cdb9dfe3bfe9eac2dee3bcccd8b1bac5a295a8a695a8a6a5afaeb5b5b5",
    "b3b5b1bfc4b1c8cdb9dce0bddddeb8ccd2aeb9c4a1abb795a4b2aca4b3aca8b2a7afb4a4b6bca6d1d7b0dce2bacec7d2",
    "bdb3ceb3aeaca7a78b9b9b81a4b2aba4b2aba9b3a8b7bdabc4cab2d4dab3cfd5afbeb8c2ada4bda19d9c96987e93957b",
    "b4bfb3b8c3b6b8c0b1bbc1aeb4c7ae8cc39d84b7939fa5afa69eb59f9da39a9e929a9e92b7c2b6c0cbbdc1c9b8bbc1ae",
    "acbda682b5917bac8a9ba0aaa89fb7a5a3a9a1a698a1a6989bb981a3c288b7c08cc0b287acac7e8cb47a89b078929f7c",
    "9ea385aaaf97abb0a1abb0a198b67f9bb981abb382b2a47ba3a3778ab2798cb57b9eac86a7ad8dabb199abb0a1abb0a1",
    "a4bd96a4ba8daeb68bb4af87a7ad818bb47a8fb87d9fb5a0a4b2aba8b39fadb392aeb393a0c5d0a3be9eb0b88db9b48b",
    "adb38690b97e91bb7f9fb5a0a3b2aba8b29eadb392adb3929ac1ce9dc4cfa8c4bdb1c2aeb4bb99a9b08faab190a5b2a4",
    "a3b2aba7b29eacb292acb39292bbc996becc9bc1ce9ec4d0adbaa1a5ac8ca8af8fa4b1a4a2b2aaa7b29eabb291acb291",
];
const POC_SATELLITE_0: [&str; 9] = [
    "4f8e9d5e9aa367a2a6cccca5c3c799a3b9819bb97f9ab77e96b37c97b47c95b17b95b17b5694a0639ea5c1c7a8d0cc9d",
    "b1c08c9eb97d9fbd829cb98097b47c97b47c95b17b96b27b5e9aa394b5a6d8d0a3c0c5919fb77c9db97aa0bd809bb77c",
    "96b27998b37aa5b090a5b09065a0a5b8c7a2cecc9cb0c0859ab5769cb6779db77a93ac7390a87196af76c0bab1c0bab1",
    "d4d7acdad7a0bbbc91a6b481a0b07d9fae7c88a56b799460839a6694ae72b1b39db1b39df1e7b2d4d79dbcac9bc5b5a3",
    "c4b4a2b8a9985e8f4c5a8a498ba9659ebf72a2bc7ea2bc7ee4e0a8bccb8bbaab9ac2b2a1bfb09ead9f8f5a89495e8f4c",
    "9bbc70a5c878a5c080a6c080c8ce9ea3bb829aad7f9aad7f94aa70839664acb199bfc5aadadcbcd8dbbbaccb7dacca7d",
    "b1c19097b47d95b37c96b37c93b46b8baa66e2dacbf6eeddfdf4e3f5eddcb7d481b5d17f9fba7c95b57495b57496b675",
    "96b47296b372bdc7a0c4cea6ccd8a7d1daa9bcd185b9ce8395b86e94b76d95b86d96b86e98b27799b2779fba7ca4bf7f",
    "aece7cbad582b9cb85b8c98494b76d95b86d96b86e96b86e98b27799b278a0ba7ca4bf7fadcc7bb7d180b7c883b4c582",
];
const POC_SATELLITE_1: [&str; 9] = [
    "7084607084608289739c98908e907f8fa5709cb479a1bd75a4bd73a4b6759ba870808b5d7084607084608189739c9890",
    "8e907f8ea46f9bb4799eba7398af6a8e9e657e895c6b734e72876172876174875f798c607d92618caa6597b76ec6c9ab",
    "ccc5b78d92745e6b42525d397286617286617589618499688fa96e8ead688aa764b2b59ab7b1a4787d654e5c374a5835",
    "778c657c926881976989a06c829f675b8b4a527d438f947faaa4997b7e6a5b674b5b674b7c926888a1718da6728aa06d",
    "77915e507a4149703c868a77a6a195828670657352657352829269879d6c89a06c7d9160747d5c8c8073867b6f586343",
    "576a406a7e5274855c74855d979a788d97717d8e636a7952686f538d827590857765734d6177476c805373855c73855c",
    "a3a486a09c7a8e906c757d5a6c72558f8476968a7c7784657286616c8256677e4b677e4b67a2a69fa78ea6a07e949271",
    "85846892867995897b7784657186616c8256667e4b677e4b5e9aa3639ea582a59893a4889e9c7390926a808b5f778962",
    "7287626b8256667e4b667e4b4f8e9d5694a05e9aa365a0a59aa082a09a769a977291967584906f72855b667e4b657e4b",
];
