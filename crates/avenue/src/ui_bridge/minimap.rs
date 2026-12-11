//! The HUD's minimap: the city drawn by [`super::map_draw`] into the `<av-view name="minimap">` hole, kept up to date
//! with the city, and a click on it turned into a camera move.
//!
//! What it reads, and when:
//! - the ground: once per city, and again after the game says the terrain or its water changed;
//! - zones, lots and networks: again when the game says occupants came or went or zones changed, at most every
//!   [`READ_EVERY`] frames, [`ROWS_A_FRAME`] rows of cells a frame;
//! - the data view's values: every [`READ_EVERY`] frames while one is on (its exemplar once, when it is picked);
//! - the camera's view: every frame (four eye rays), the frame redrawn only when they moved.
//!
//! A repaint bigger than [`PIXELS_A_FRAME`] is spread over the next frames.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use avenue_ui::{ThemeSet, UiLayer};
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use super::map_draw::{Cover, DataLayer, Grid, Ground, Picture, Style, click_target};
use crate::map_data::{self, DataGrid, LotInfo, NetworkPiece, ViewSettings};
use crate::view3_d_win::View3DWin;

/// Frames between two reads of the cells, or of the data view's values, while they change.
const READ_EVERY: u32 = 30;
/// Rows of cells a frame reads while the cells are read again; the first read of a city takes them all.
const ROWS_A_FRAME: usize = 24;
/// About how many map pixels a frame paints again; a bigger repaint goes on in the next frames.
const PIXELS_A_FRAME: usize = 6144;
/// The theme's data file with the minimap's look.
const STYLE_FILE: &str = "minimap.toml";
/// Set to print the minimap's cost every [`COST_EVERY`] frames.
const COST_ENV: &str = "AVENUE_MAP_COST";
const COST_EVERY: u32 = 600;

const OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
const OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
const ZONE_CHANGE: u32 = <msg::ZoneChange as MessageId>::ID;
const TERRAIN_EDIT_A: u32 = <msg::TerrainEditA as MessageId>::ID;
const TERRAIN_EDIT_B: u32 = <msg::TerrainEditB as MessageId>::ID;
const WATER_CHANGED: u32 = <msg::RectChangedB as MessageId>::ID;
const CITY_POST_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
/// The messages that change what the map shows.
const WATCHED: [u32; 7] =
    [OCCUPANT_INSERTED, OCCUPANT_REMOVED, ZONE_CHANGE, TERRAIN_EDIT_A, TERRAIN_EDIT_B, WATER_CHANGED, CITY_POST_INIT];

/// What the game said changed since the map last read the city.
#[derive(Default)]
struct Changes {
    cells: Cell<bool>,
    ground: Cell<bool>,
}

impl MessageTarget2Interface for Changes {
    fn do_message(&self, message: &MessageRef) -> bool {
        match message.get_type() {
            OCCUPANT_INSERTED | OCCUPANT_REMOVED => {
                let kind = message.get_data(3).trunc::<u32>();
                if kind == map_data::OCCUPANT_TYPE_NETWORK || kind == map_data::OCCUPANT_TYPE_BUILDING {
                    self.cells.set(true);
                }
            }
            ZONE_CHANGE => self.cells.set(true),
            TERRAIN_EDIT_A | TERRAIN_EDIT_B | WATER_CHANGED => self.ground.set(true),
            CITY_POST_INIT => {
                self.cells.set(true);
                self.ground.set(true);
            }
            _ => {}
        }
        true
    }
}

/// Where one frame of the minimap spent its time.
#[derive(Default, Clone, Copy)]
struct Spent {
    ground: Duration,
    zones: Duration,
    networks: Duration,
    lots: Duration,
    /// Turning the cells read into the map's cover and finding what changed.
    cover: Duration,
    data: Duration,
    /// The camera's eye rays and the ground under them.
    view: Duration,
    render: Duration,
}

/// The minimap's cost: time spent in [`MapView::update`] over the frames since the last report, and where the
/// slowest frame spent it.
#[derive(Default)]
struct Cost {
    frames: u32,
    total: Duration,
    worst: Duration,
    /// The slowest frame's number and where it spent its time.
    worst_at: u32,
    worst_spent: Spent,
    /// This frame so far.
    spent: Spent,
    /// Reads of the cells (zones, lots, networks).
    reads: u32,
}

/// Runs `f`, adding its time to `slot`.
fn timed<R>(slot: &mut Duration, f: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let result = f();
    *slot += started.elapsed();
    result
}

/// The `<av-view name="minimap">` hole of the layer and the map drawn into it.
#[derive(Default)]
pub(super) struct MapView {
    /// The hole in physical pixels: x, y, width, height.
    pub(super) rect: [u32; 4],
    /// Which pixels of `rect` are the hole (the painter leaves them transparent; its rounded corners are not).
    mask: Vec<bool>,
    picture: Picture,
    /// The message target that hears about changes, once subscribed.
    changes: Option<Rc<Changes>>,
    /// The theme's `minimap.toml` the style was last read from (empty when the theme has none), once read.
    style_source: Option<String>,
    /// The city's size in world units.
    size: (f32, f32),
    frames: u32,
    cells_read: u32,
    data_read: u32,
    /// The read of the cells under way, if one is.
    cover_read: Option<CoverRead>,
    /// The data view instance shown, its exemplar's settings and the values last read for it.
    data_instance: u32,
    data_settings: Option<ViewSettings>,
    data_grid: Option<DataGrid>,
    /// The camera's eye rays and quarter turn the frame was drawn for.
    rays: Option<[([f32; 3], [f32; 3]); 4]>,
    rot: i32,
    cost: Cost,
}

pub(super) fn intersect(a: [u32; 4], b: [u32; 4]) -> Option<[u32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

pub(super) fn union(a: Option<[u32; 4]>, b: [u32; 4]) -> [u32; 4] {
    let Some(a) = a else { return b };
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
    [x0, y0, x1 - x0, y1 - y0]
}

/// The map view instance (`0x4a0b6800 + view`) of the data view the game paints now; 0 when none is.
fn data_view_instance(view: &View3DWin) -> u32 {
    super::views::current_view_instance(view)
}

/// The city's ground and its size in world units.
fn read_ground() -> Option<(Ground, (f32, f32))> {
    let mut map = map_data::header().ok()?;
    map_data::read_terrain(&mut map);
    let cells = (map.cells.0.wrap::<usize>(), map.cells.1.wrap::<usize>());
    Some((Ground::new(cells, map.sea_level, map.altitude, map.water)?, map.size))
}

/// What stands on some rows of the city's cells: their zones (a row of x for each z), network pieces and lots.
#[derive(Debug, Default, PartialEq)]
struct Band {
    zones: Vec<i32>,
    networks: Vec<NetworkPiece>,
    lots: Vec<LotInfo>,
}

impl Band {
    /// The rows `rows` of a city `cells` wide, read from the game, with the time each read took added to `spent`.
    fn read(cells: (usize, usize), rows: Range<usize>, spent: &mut Spent) -> Band {
        let (cx, cz) = (cells.0.trunc::<i32>(), cells.1.trunc::<i32>());
        let rows = rows.start.trunc::<i32>()..rows.end.trunc::<i32>();
        Band {
            zones: timed(&mut spent.zones, || map_data::zones_in(cx, rows.clone())),
            networks: timed(&mut spent.networks, || map_data::networks_in(cx, cz, rows.clone())),
            lots: timed(&mut spent.lots, || map_data::lots_in(cx, rows)),
        }
    }
}

/// A read of the city's cells under way, a band of rows at a time.
struct CoverRead {
    cells: (usize, usize),
    /// The rows read so far.
    rows: usize,
    band: Band,
}

impl CoverRead {
    fn new(cells: (usize, usize)) -> CoverRead {
        CoverRead { cells, rows: 0, band: Band::default() }
    }

    /// Reads up to `rows` more rows with `read`; true once every row is read.
    fn read_rows(&mut self, rows: usize, read: impl FnOnce(Range<usize>) -> Band) -> bool {
        let end = self.cells.1.min(self.rows + rows.max(1));
        let band = read(self.rows..end);
        self.band.zones.extend(band.zones);
        self.band.networks.extend(band.networks);
        self.band.lots.extend(band.lots);
        self.rows = end;
        end >= self.cells.1
    }

    /// The cover of the cells read.
    fn into_cover(self) -> Cover {
        Cover::new(self.cells, self.band.zones, &self.band.networks, &self.band.lots)
    }
}

impl MapView {
    /// After a paint of `painted`: the hole's pixels inside it are transparent again, so the mask is read from
    /// the layer there. True when the hole has to be drawn again.
    pub(super) fn after_paint(&mut self, layer: &UiLayer, rect: [u32; 4], painted: [u32; 4]) -> bool {
        let moved = rect != self.rect;
        if moved {
            self.rect = rect;
            self.mask = vec![false; rect[2] as usize * rect[3] as usize];
        }
        let Some([x, y, w, h]) = intersect(rect, painted) else { return moved };
        for py in y..y + h {
            for px in x..x + w {
                let alpha = layer.pixels[(py as usize * layer.width as usize + px as usize) * 4 + 3];
                self.mask[(py - rect[1]) as usize * rect[2] as usize + (px - rect[0]) as usize] = alpha == 0;
            }
        }
        true
    }

    /// Whether the map has a picture of the city.
    pub(super) fn available(&self) -> bool {
        !self.picture.pixels().is_empty()
    }

    /// The map's square inside the hole: its left, top and side in physical pixels.
    fn square(&self) -> (u32, u32, u32) {
        let [x, y, w, h] = self.rect;
        let side = w.min(h);
        (x + (w - side) / 2, y + (h - side) / 2, side)
    }

    /// The message target, subscribed to the messages that change the map the first time it is asked for.
    fn changes(&mut self) -> Rc<Changes> {
        if let Some(changes) = &self.changes {
            return changes.clone();
        }
        let changes = Rc::new(Changes::default());
        if let Some(server) = ctx().try_ms2() {
            let target: TargetRef = changes.clone();
            for id in WATCHED {
                server.add_notification(&target, id);
            }
        }
        self.changes = Some(changes.clone());
        changes
    }

    /// The style the theme's `minimap.toml` picks, read again when the file changed; a file that does not read is
    /// reported and the built-in style is used.
    fn read_style(&mut self, themes: &ThemeSet) {
        let text = themes.data(STYLE_FILE).unwrap_or_default();
        if self.style_source.as_deref() == Some(text) {
            return;
        }
        self.style_source = Some(text.to_owned());
        let style = if text.is_empty() { Ok(Style::default()) } else { Style::from_toml(text) };
        let style = style.unwrap_or_else(|e| {
            crate::log_line!("avenue: html ui: {STYLE_FILE}: {e}");
            Style::default()
        });
        self.picture.set_style(style);
    }

    /// One frame over a city: reads what changed, repaints what it touches and copies the picture into the hole
    /// (all of it when the HUD has just `repainted` the hole). Returns the part of the layer it wrote.
    pub(super) fn update(
        &mut self,
        layer: &mut UiLayer,
        view: &View3DWin,
        data_view: bool,
        themes: &ThemeSet,
        scale: u32,
        repainted: bool,
    ) -> Option<[u32; 4]> {
        let started = Instant::now();
        let written =
            self.refresh(view, data_view, themes, scale, repainted).and_then(|rect| self.copy_into(layer, rect));
        self.count(started.elapsed());
        written
    }

    /// Reads what changed and renders; the map pixels to copy into the hole: those that changed, or all of them when
    /// the hole was `repainted`. None when there is no map to show or nothing to copy.
    fn refresh(
        &mut self,
        view: &View3DWin,
        data_view: bool,
        themes: &ThemeSet,
        scale: u32,
        repainted: bool,
    ) -> Option<[usize; 4]> {
        let (_, _, span) = self.square();
        let (rot, _) = map_data::camera()?;
        if span == 0 {
            return None;
        }
        self.frames = self.frames.wrapping_add(1);
        let changes = self.changes();
        self.picture.set_grid(Grid { n: span.wrap::<usize>(), rot, hi_dpi: scale >= 2 });
        self.read_style(themes);
        let due = self.frames.wrapping_sub(self.cells_read) >= READ_EVERY;
        let spent = &mut self.cost.spent;
        if self.picture.ground().is_none() || (changes.ground.get() && due) {
            changes.ground.set(false);
            let (ground, size) = timed(&mut spent.ground, read_ground)?;
            self.size = size;
            self.picture.set_ground(ground);
            changes.cells.set(true);
        }
        let cells = self.picture.ground()?.cells;
        let first = self.picture.pixels().is_empty();
        if self.cover_read.as_ref().is_some_and(|read| read.cells != cells) {
            self.cover_read = None;
        }
        if self.cover_read.is_none() && (first || (changes.cells.get() && due)) {
            changes.cells.set(false);
            self.cells_read = self.frames;
            self.cost.reads += 1;
            self.cover_read = Some(CoverRead::new(cells));
        }
        if let Some(read) = &mut self.cover_read {
            let rows = if first { cells.1 } else { ROWS_A_FRAME };
            if read.read_rows(rows, |rows| Band::read(cells, rows, spent))
                && let Some(read) = self.cover_read.take()
            {
                timed(&mut spent.cover, || self.picture.set_cover(read.into_cover()));
            }
        }
        let instance = if data_view { data_view_instance(view) } else { 0 };
        let switched = instance != self.data_instance;
        if switched || (instance != 0 && self.frames.wrapping_sub(self.data_read) >= READ_EVERY) {
            let started = Instant::now();
            if switched {
                self.data_instance = instance;
                self.data_settings = (instance != 0).then(|| map_data::view_settings(instance)).flatten();
            }
            self.data_read = self.frames;
            let grid = self.data_settings.as_ref().and_then(map_data::data_grid);
            if switched && instance != 0 && grid.is_none() {
                crate::log_line!(
                    "avenue: html ui: minimap: data view {instance:#x} has no values a tract; the zones stay"
                );
            }
            if grid != self.data_grid {
                self.picture.set_data(grid.as_ref().and_then(DataLayer::new));
                self.data_grid = grid;
            }
            spent.data += started.elapsed();
        }
        let rays = timed(&mut spent.view, map_data::view_rays);
        if rays != self.rays || rot != self.rot {
            self.rays = rays;
            self.rot = rot;
            let corners = timed(&mut spent.view, || rays.as_ref().and_then(map_data::ground_under));
            self.picture.set_view(corners.map(|c| (c, self.size)));
        }
        let painted = timed(&mut spent.render, || self.picture.render_within(PIXELS_A_FRAME));
        let n = self.picture.grid().n;
        if repainted { Some([0, 0, n, n]) } else { painted }
    }

    /// Copies the map pixels of `rect` (`[x0, y0, x1, y1]`, end exclusive) into the hole, where the hole's mask
    /// lets them; the part of the layer written.
    fn copy_into(&self, layer: &mut UiLayer, rect: [usize; 4]) -> Option<[u32; 4]> {
        let pixels = self.picture.pixels();
        let n = self.picture.grid().n;
        let (left, top, side) = self.square();
        if pixels.len() != n * n || side.wrap::<usize>() != n || rect[2] <= rect[0] || rect[3] <= rect[1] {
            return None;
        }
        let [hx, hy, hw, _] = self.rect.map(IntCast::wrap::<usize>);
        let (left, top) = (left.wrap::<usize>(), top.wrap::<usize>());
        let width = layer.width.wrap::<usize>();
        for py in rect[1]..rect[3] {
            for px in rect[0]..rect[2] {
                let (lx, ly) = (left + px, top + py);
                if !self.mask.get((ly - hy) * hw + (lx - hx)).copied().unwrap_or(false) {
                    continue;
                }
                let at = (ly * width + lx) * 4;
                layer.pixels[at..at + 4].copy_from_slice(&pixels[py * n + px]);
            }
        }
        let [x0, y0, x1, y1] = rect.map(IntCast::trunc::<u32>);
        Some([left.trunc::<u32>() + x0, top.trunc::<u32>() + y0, x1 - x0, y1 - y0])
    }

    /// Centres the city view on the point of the map under `(x, y)` (the HUD's window coordinates, `scale` physical
    /// pixels each), as the classic minimap's click does. False when the point is not on the map.
    pub(super) fn centre_on(&self, x: i32, y: i32, scale: u32) -> bool {
        let (left, top, side) = self.square();
        let (px, py) = (x.to_f32_lossy() * scale.to_f32_lossy(), y.to_f32_lossy() * scale.to_f32_lossy());
        let (mx, my) = (px - left.to_f32_lossy(), py - top.to_f32_lossy());
        let side = side.to_f32_lossy();
        if side <= 0.0 || mx < 0.0 || my < 0.0 || mx >= side || my >= side {
            return false;
        }
        let (Some(renderer), Some(city), Some(terrain)) = (ctx().try_renderer(), ctx().try_city(), ctx().try_terrain())
        else {
            return false;
        };
        let Some(camera) = renderer.get_camera_control() else { return false };
        let (fx, fz) = click_target(mx, my, side, camera.get_rotation());
        let (wx, wz) = (city.size_x() * fx, city.size_z() * fz);
        let wy = terrain.get_altitude(wx, wz);
        camera.set_view_target_position(&av_iface::Vector3 { x: wx, y: wy, z: wz })
    }

    /// Adds one frame's time to the cost, and prints the cost every [`COST_EVERY`] frames when [`COST_ENV`] is set.
    fn count(&mut self, frame: Duration) {
        let cost = &mut self.cost;
        cost.frames += 1;
        cost.total += frame;
        if frame > cost.worst {
            cost.worst = frame;
            cost.worst_at = self.frames;
            cost.worst_spent = cost.spent;
        }
        cost.spent = Spent::default();
        if cost.frames >= COST_EVERY {
            if std::env::var_os(COST_ENV).is_some() {
                let (w, t) = (cost.worst_spent, self.picture.times);
                crate::log_line!(
                    "avenue: html ui: minimap {} us/frame on average, {} us at worst over {} frames, {} cell reads; \
                     worst frame (number {}): ground read {} us, zones {} us, networks {} us, lots {} us, cover {} \
                     us, data {} us, view {} us, render {} us; last passes: ground {} us, raster {} us, lines {} us, \
                     frame {} us ({} px)",
                    (cost.total / cost.frames).as_micros(),
                    cost.worst.as_micros(),
                    cost.frames,
                    cost.reads,
                    cost.worst_at,
                    w.ground.as_micros(),
                    w.zones.as_micros(),
                    w.networks.as_micros(),
                    w.lots.as_micros(),
                    w.cover.as_micros(),
                    w.data.as_micros(),
                    w.view.as_micros(),
                    w.render.as_micros(),
                    t.ground.as_micros(),
                    t.raster.as_micros(),
                    t.lines.as_micros(),
                    t.frame.as_micros(),
                    self.picture.grid().n,
                );
            }
            *cost = Cost::default();
        }
    }
}

impl Drop for MapView {
    fn drop(&mut self) {
        let Some(changes) = self.changes.take() else { return };
        let Some(server) = ctx().try_ms2() else { return };
        let target: TargetRef = changes;
        for id in WATCHED {
            server.remove_notification(&target, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cells of rows `rows` of a 2-cell-wide city: a zone a cell, a network piece and a lot a row.
    fn fake_band(rows: Range<usize>) -> Band {
        let row = |z: usize| z.trunc::<i32>();
        Band {
            zones: rows.clone().flat_map(|z| [row(z) * 10, row(z) * 10 + 1]).collect(),
            networks: rows.clone().map(|z| NetworkPiece { x: 0, z: z.trunc::<u32>(), kind: 0, edges: 0 }).collect(),
            lots: rows.map(|z| LotInfo { rect: [0, row(z), 1, row(z)], ..LotInfo::default() }).collect(),
        }
    }

    /// A read of the cells goes on a band of rows a frame, so no frame pays for the whole city, and ends with what
    /// one read of the whole city gives.
    #[test]
    fn the_cells_are_read_a_band_of_rows_a_frame() {
        let mut read = CoverRead::new((2, 5));
        let mut bands = Vec::new();
        while !read.read_rows(2, |rows| {
            bands.push(rows.clone());
            fake_band(rows)
        }) {
            assert!(bands.len() < 5, "{bands:?}");
        }
        assert_eq!(bands, [0..2, 2..4, 4..5]);
        assert_eq!(read.band, fake_band(0..5));
    }

    /// the HUD's own pixels; a partial repaint refreshes the mask only where it painted.
    #[test]
    fn the_minimap_mask_follows_the_painted_hole() {
        let mut layer = UiLayer { width: 4, height: 4, pixels: vec![255; 64], damage: None };
        // A 2x2 hole at (1, 1) whose top-left pixel is a (rounded) corner of the HUD.
        for (x, y) in [(2, 1), (1, 2), (2, 2)] {
            layer.pixels[(y * 4 + x) * 4 + 3] = 0;
        }
        let mut map = MapView::default();
        assert!(map.after_paint(&layer, [1, 1, 2, 2], [0, 0, 4, 4]));
        assert_eq!(map.mask, [false, true, true, true]);
        // The hole now holds the map (opaque); a repaint elsewhere must not lose the mask.
        layer.pixels.fill(255);
        assert!(!map.after_paint(&layer, [1, 1, 2, 2], [0, 0, 1, 1]));
        assert_eq!(map.mask, [false, true, true, true]);
        assert_eq!(intersect([0, 0, 2, 2], [1, 1, 4, 4]), Some([1, 1, 1, 1]));
        assert_eq!(intersect([0, 0, 1, 1], [1, 1, 4, 4]), None);
        assert_eq!(union(Some([0, 0, 1, 1]), [2, 2, 2, 2]), [0, 0, 4, 4]);
    }
}
