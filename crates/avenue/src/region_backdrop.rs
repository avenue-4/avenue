//! This exists only in Avenue: connects the region scene ([`av_render::region_scene`]) to the live game.
//!
//! When a city is open and the region scene is on, it reads where every city of the region lies (established or
//! not: an unfounded tile has a save too), works out which edge stretches are the region's outer edge, has a
//! background thread read the other cities' saves nearest first, and once per drawn frame lets the region scene take
//! what was read and build within its budget. The other cities' saved occupants are read with the game's own classes
//! ([`tile_occupants`]). The capture and the replay run inside the city's own draw
//! (`Render3D::port_draw_static`). While the scene is open, the camera's clip planes reach every neighbour drawn
//! ([`CameraControlImpl::set_world_extent`]) and a dashed line marks the open city's border on its ground
//! ([`ground_paint::region_border_dashes`]), laid again when the zoom or the ground along the border changes. The
//! moment the region scene turns off, or the city closes, everything is torn down and the open city's walls, clip
//! planes and ground are the original's again.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};

use av_iface::TerrainInterface;
use av_iface::prelude::ctx;
use av_region::backdrop::CityRect;
use av_region::region_tiles::{RegionTopology, read_tile_source_cached};
use av_render::region_scene::{self, TileArrival, TileDescriptor};
use av_render::render_3d::{DrawContextRef, Render3D, RenderDrawContext};
use av_terrain::ground_paint::{self, DashStyle, GroundPaintLayer, TerrainSurface};
use av_terrain::terrain_view3_d::EdgeWallMask;
use framework::cast::*;

use crate::camera_control::CameraControlImpl;
use crate::view3_d_win::View3DWin;

mod tile_occupants;

/// Metres in one region cell.
const REGION_CELL_M: f32 = 1024.0;

/// The city a region scene was opened for: its address, the app's city generation and whether the neighbours'
/// water is live (their scenes are captured with or without water, so a change opens the scene again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OpenedFor {
    city: usize,
    generation: u64,
    live_water: bool,
}

thread_local! {
    /// The city the region scene was last opened for (`None`: none, or it must be opened again).
    static OPENED: Cell<Option<OpenedFor>> = const { Cell::new(None) };
    /// The camera's view at the last tick, to tell a still camera from a moving one.
    static LAST_VIEW: Cell<Option<[[f32; 4]; 4]>> = const { Cell::new(None) };
    /// What the border line was last laid for: its width's bits and the ground along the border.
    static BORDER: Cell<Option<(u32, u64)>> = const { Cell::new(None) };
}

/// The camera control of the open city view; `None` with no city view.
fn camera_control() -> Option<Rc<CameraControlImpl>> {
    let view = View3DWin::concrete(&ctx().try_view3d()?)?;
    let camera = view.camera.borrow().clone()?;
    CameraControlImpl::concrete(&camera)
}

/// The open city's size, metres along X and Z.
fn city_size_m(terrain: &dyn TerrainInterface) -> [f32; 2] {
    let cell = terrain.cell_width();
    [terrain.cell_count_x().to_f32_lossy() * cell, terrain.cell_count_z().to_f32_lossy() * cell]
}

/// A fingerprint of the altitudes along the open city's border: it changes when the ground the line lies on does.
fn border_fingerprint(terrain: &dyn TerrainInterface) -> u64 {
    use std::hash::{Hash, Hasher};
    let (cx, cz) = (terrain.cell_count_x(), terrain.cell_count_z());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let ring = (0..=cx).flat_map(|x| [(x, 0), (x, cz)]).chain((1..cz).flat_map(|z| [(0, z), (cx, z)]));
    for (x, z) in ring {
        terrain.get_altitude_at_vertex(x, z).to_bits().hash(&mut hasher);
    }
    (cx, cz).hash(&mut hasher);
    hasher.finish()
}

/// Lays the border line again when the view's scale or the ground along the border changed since it was laid.
fn refresh_border(camera: Option<&CameraControlImpl>) {
    let Some(terrain) = ctx().try_terrain() else { return };
    let style = match camera {
        Some(cc) if cc.meters_per_pixel.get() > 0.0 => DashStyle::for_metres_per_pixel(cc.meters_per_pixel.get()),
        Some(cc) => DashStyle::for_zoom(cc.zoom.get()),
        None => DashStyle::for_zoom(0),
    };
    let key = (style.width_m.to_bits(), border_fingerprint(&*terrain));
    if BORDER.replace(Some(key)) == Some(key) {
        return;
    }
    let dashes = ground_paint::region_border_dashes_of(
        "region_backdrop",
        &TerrainSurface(&*terrain),
        city_size_m(&*terrain),
        style,
    );
    ground_paint::set_layer(GroundPaintLayer::RegionBorder, dashes);
}

/// Gives the open city its original clip planes and bare ground back.
fn restore_view() {
    BORDER.set(None);
    ground_paint::clear_layer(GroundPaintLayer::RegionBorder);
    if let Some(cc) = camera_control() {
        cc.set_world_extent(None);
    }
}

/// The region scene's plan for a region: the open city's wall mask (walls only where its edge is the region's outer
/// edge) and every other city as a tile to draw, nearest first, with the save it is read from.
#[must_use]
pub fn plan(topology: &RegionTopology) -> (EdgeWallMask, Vec<(TileDescriptor, PathBuf)>) {
    let active_walls = EdgeWallMask { segments: topology.edge_mask(topology.active) };
    let tiles = topology
        .neighbors()
        .into_iter()
        .filter_map(|n| {
            let city = &topology.tiles[n.tile];
            if city.path.as_os_str().is_empty() {
                return None;
            }
            let tile = TileDescriptor {
                id: u32::try_from(n.tile).ok()?,
                offset_m: n.offset_m,
                size_m: [city.w as f32 * REGION_CELL_M, city.h as f32 * REGION_CELL_M],
                edge_walls: EdgeWallMask { segments: topology.edge_mask(n.tile) },
                uv_shift: n.uv_shift,
                distance: n.distance,
            };
            Some((tile, city.path.clone()))
        })
        .collect();
    (active_walls, tiles)
}

/// Every city of the open region that has a save, as rectangles in region cells, and the open city's rectangle.
fn region_rects() -> Option<((i32, i32, i32, i32), Vec<CityRect>)> {
    let app = ctx().try_sc4()?;
    let region = app.get_region()?;
    let rect_of = |c: &Rc<dyn av_iface::RegionalCityInterface>| {
        let (mut x, mut z, mut w, mut h) = (0, 0, 0, 0);
        c.get_position(&mut x, &mut z);
        c.get_city_size(&mut w, &mut h);
        (x, z, w, h)
    };
    let active = rect_of(&app.get_regional_city()?);
    let mut all = Vec::new();
    region.get_all_cities(&mut all);
    let cities = all
        .iter()
        .filter_map(|c| {
            let mut path = framework::string::EngineString::new();
            c.get_city_save_file_path(&mut path);
            let (x, y, w, h) = rect_of(c);
            (path.strlen() > 0).then(|| CityRect { path: PathBuf::from(path.as_str()), x, y, w, h })
        })
        .collect();
    Some((active, cities))
}

/// Reads every tile's save on a background thread, in order, and sends each as it is read. The thread stops as
/// soon as the region scene has dropped its end of the channel.
fn spawn_reader(jobs: Vec<(u32, PathBuf)>, tx: Sender<TileArrival>) {
    let spawned = std::thread::Builder::new().name("endless-horizon-region".into()).spawn(move || {
        for (id, path) in jobs {
            let source = read_tile_source_cached(&path).map_err(|e| e.to_string());
            if tx.send(TileArrival { id, source }).is_err() {
                return;
            }
        }
    });
    if spawned.is_err() {
        crate::log_line!("[region_backdrop] could not start the region reader");
    }
}

/// Opens the region scene of the open city: its topology, its wall mask, its tiles and their reader.
fn open() {
    let Some((active, cities)) = region_rects() else { return };
    let topology = RegionTopology::new(&cities, active);
    let (active_walls, tiles) = plan(&topology);
    let (tx, rx) = channel();
    // The cities touching the open one are read right now and already queued when the scene opens, so they stand
    // in the first frame; the distant ones are read on the background thread.
    let mut jobs = Vec::new();
    for (t, path) in &tiles {
        if t.distance <= region_scene::TOUCHING_DISTANCE {
            let source = read_tile_source_cached(path).map_err(|e| e.to_string());
            let _ = tx.send(TileArrival { id: t.id, source });
        } else {
            jobs.push((t.id, path.clone()));
        }
    }
    region_scene::set_occupant_reader(Some(Rc::new(tile_occupants::read_class_stream)));
    if region_scene::open_city(active_walls, tiles.into_iter().map(|(t, _)| t).collect(), rx) {
        spawn_reader(jobs, tx);
    }
}

/// The city the region scene should be open for now: the open city while the region scene is on.
fn wanted_now() -> Option<OpenedFor> {
    if !region_scene::enabled() {
        return None;
    }
    let city = ctx().try_city()?;
    Some(OpenedFor {
        city: Rc::as_ptr(&city).cast::<()>().addr(),
        generation: crate::app::city_generation(),
        live_water: region_scene::live_water(),
    })
}

/// A city has finished opening: the next tick opens its region scene.
pub fn city_opened() {
    OPENED.set(None);
}

/// The city is closing: its region scene is torn down now and its tiles' scenes leave the pool.
pub fn city_closed() {
    OPENED.set(None);
    LAST_VIEW.set(None);
    region_scene::close_city();
    restore_view();
}

/// Once per drawn frame, before the city's draw: opens, keeps or closes the region scene, then lets it take what
/// the reader sent and build within its budget. Whenever the open city's edge walls change, its retained scenes
/// are marked stale so they are captured again with the new walls. The frame is drawn whole (the saved frame is not
/// restored) when the walls changed, the scene opened or closed, or a neighbour on screen can be captured, so
/// neighbours show as soon as they are built, with no camera move; once every neighbour on screen is captured the
/// saved frame is restored again. Nothing happens while the region scene is off and no scene is left open.
pub fn tick(render: &Render3D) {
    use av_iface::Render3DInterface as _;
    let wanted = wanted_now();
    let mut walls_changed = false;
    let mut redraw = false;
    if wanted != OPENED.get() {
        walls_changed |= region_scene::close_city();
        restore_view();
        LAST_VIEW.set(None);
        OPENED.set(wanted);
        if wanted.is_some() {
            open();
            walls_changed |= region_scene::is_open();
        }
    }
    if OPENED.get().is_some() {
        let view = render.port_frame_matrices().view;
        let still = LAST_VIEW.replace(Some(view)) == Some(view);
        let zoom = render.get_draw_context().map_or(0, |d| DrawContextRef(d).zoom());
        let outcome = region_scene::tick(still, zoom);
        walls_changed |= outcome.walls_changed;
        redraw |= outcome.needs_redraw;
        let camera = camera_control();
        if region_scene::is_open() {
            refresh_border(camera.as_deref());
            if let (Some(cc), Some(terrain)) = (&camera, ctx().try_terrain()) {
                cc.set_world_extent(region_scene::drawn_extent(city_size_m(&*terrain)));
            }
        } else {
            restore_view();
        }
    }
    if walls_changed {
        render.port_mark_static_dirty();
    }
    if walls_changed || redraw {
        render.port_redraw_whole_view();
    }
}

#[cfg(test)]
mod tests;
