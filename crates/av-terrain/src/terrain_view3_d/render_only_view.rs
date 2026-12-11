//! This exists only in Avenue: a terrain view that draws a render-only terrain (a neighbouring city of the region)
//! with the same code as the open city's, from its own [`TerrainGeometry`].
//!
//! The view is built and drawn inside a [`TerrainGeometryScope`], so everything it writes goes to its own geometry and
//! the open city's comes back untouched. It reads no game service, subscribes to nothing, adds nothing to the
//! renderer, and never initialises or shuts down the shared view state: it draws with what the open city's view set
//! up.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::GridRect;

use crate::overlay_manager::OverlayDrawContext;

use super::{
    EdgeWallMask, TEX_SPAN_INFO_DIRTY, TerrainGeometry, TerrainGeometryScope, TerrainRenderContext,
    TerrainRenderTerrain, TerrainView3D, TerrainViewTerrain, TerrainViewWater, WATER_POINTS, lock_points,
    set_terrain_size_with, with_view_statics,
};
use crate::overlay_manager::OverlayManager;
use crate::surface_water::SurfaceWater;
use crate::terrain::Terrain;

/// The texture span rows every view keeps at least: one per row of the largest city.
const MIN_SPAN_ROWS: usize = 256;

/// A terrain view over a render-only terrain and its water, with its own geometry and overlay managers.
///
/// It is never registered anywhere: whoever owns it draws it through [`Self::draw_in_scope`], once per pass, and
/// drops it when the neighbour goes away. Dropping it shuts nothing down.
pub struct RenderOnlyTerrainView {
    /// The view, never initialised as the open city's is (so its drop leaves the shared state alone).
    view: Rc<RefCell<TerrainView3D>>,
    /// The view's own terrain-view face, never published: what the tile's lot textures drape themselves through.
    face: Rc<super::TerrainView3DCom>,
    /// This view's geometry while no scope is open; the open city's while one is.
    geometry: TerrainGeometry,
    terrain: Rc<Terrain>,
    water: Rc<SurfaceWater>,
}

impl TerrainView3D {
    /// This exists only in Avenue: builds the view of a render-only terrain. It mirrors `init` for the terrain's own
    /// geometry (the sizes, the heights, the water, the edge walls, the triangle indices) and leaves out everything
    /// that ties a view to the open city: the city and its zone and lot managers, the selected area, the water
    /// ripple, the message server, the renderer, the grid texture and the preferences.
    ///
    /// `edge_walls` says which edge stretches get the brown cross-section wall; `uv_shift` is where the terrain's
    /// origin sits in the open city's world (metres along X and Z), so its texture tiling continues the open city's.
    #[must_use]
    pub fn new_render_only(
        terrain: Rc<Terrain>,
        water: Rc<SurfaceWater>,
        overlays: [Rc<OverlayManager>; 4],
        edge_walls: EdgeWallMask,
        uv_shift: [f32; 2],
    ) -> RenderOnlyTerrainView {
        let mut geometry = TerrainGeometry::for_render_only();
        geometry.edge_walls = edge_walls;
        geometry.uv_shift = uv_shift;
        geometry.uv_frame_size = active_frame_size();
        let mut view = TerrainView3D::new();
        view.terrain = Some(Rc::clone(&terrain) as Rc<dyn TerrainViewTerrain>);
        view.terrain_render = Some(Rc::clone(&terrain) as Rc<dyn TerrainRenderTerrain>);
        view.water = Some(Rc::clone(&water) as Rc<dyn TerrainViewWater>);
        for (slot, manager) in view.overlay_managers.iter_mut().zip(overlays) {
            *slot = Some(manager);
        }
        {
            let _scope = TerrainGeometryScope::enter(&mut geometry);
            view.init_render_only();
        }
        let view = Rc::new(RefCell::new(view));
        let face = super::TerrainView3DCom::unpublished(Rc::clone(&view));
        RenderOnlyTerrainView { view, face, geometry, terrain, water }
    }

    /// The part of `init` that builds the installed geometry from the terrain.
    fn init_render_only(&mut self) {
        let terrain = self.render_terrain();
        let (cells_x, cells_z) = (terrain.cell_count_x(), terrain.cell_count_z());
        let rows = (cells_z as usize + 1).max(MIN_SPAN_ROWS);
        with_view_statics(|s| {
            let pixel = s.water_box_gradient.as_ref().map_or(0, |g| g.get_pixel(0, 0));
            // Sizing a geometry reloads the shared water glare mask; the open city's stays the one in use.
            let glare = (s.water_glare_mask.clone(), s.water_glare_mask_buf);
            set_terrain_size_with(s, cells_x, cells_z, || pixel);
            (s.water_glare_mask, s.water_glare_mask_buf) = glare;
            s.geom.cur_rotation = 4;
            s.geom.cur_zoom = 5;
            s.geom.texture_spans_for_rows.resize_with(rows, Vec::new);
        });
        let whole = GridRect { x1: 0, y1: 0, x2: cells_x.cast_signed(), y2: cells_z.cast_signed() };
        self.obtain_height_field_info(&whole);
        let gradient = with_view_statics(|s| s.water_color_depth_gradient.clone());
        self.obtain_water_surface_info_with(&whole, &|x, y| gradient.as_ref().map_or(0, |g| g.get_pixel(x, y)));
        self.set_lighting_update_rect(Some(&whole));
        {
            let mut dirty = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            dirty.resize(rows, false);
            dirty[..cells_z as usize].fill(true);
        }
        self.set_triangle_indices_for_all_rows();
        with_view_statics(|s| {
            let n = s.geom.size.vertex_count_x.wrapping_mul(s.geom.size.cell_count_z) as usize;
            for v in s.geom.indices.all_level_cell_indices.iter_mut().take(n) {
                *v = 0;
            }
            if let Some(q) = s.geom.level_cell_quads.as_mut() {
                q.iter_mut().for_each(Vec::clear);
            }
            if let Some(q) = s.geom.level_cell_infos.as_mut() {
                q.iter_mut().for_each(Vec::clear);
            }
        });
        let vertices = with_view_statics(|s| s.geom.size.num_vertices) as usize;
        for p in lock_points(&WATER_POINTS).iter_mut().take(vertices) {
            p.color[3] = 0;
        }
    }
}

impl RenderOnlyTerrainView {
    /// The terrain drawn.
    #[must_use]
    pub fn terrain(&self) -> &Rc<Terrain> {
        &self.terrain
    }

    /// The terrain's surface water.
    #[must_use]
    pub fn water(&self) -> &Rc<SurfaceWater> {
        &self.water
    }

    /// The overlay manager in `slot` (0 to 3), as the open city's view numbers them.
    #[must_use]
    pub fn overlay_manager(&self, slot: usize) -> Option<Rc<OverlayManager>> {
        self.view.borrow().overlay_managers.get(slot).and_then(Option::clone)
    }

    /// The view's terrain-view face, which reaches nothing of the open city's: the draw context takes it while the
    /// tile's models are drawn, so the lot textures among them drape over this terrain.
    #[must_use]
    pub fn face(&self) -> Rc<dyn av_iface::TerrainViewInterface> {
        Rc::clone(&self.face) as Rc<dyn av_iface::TerrainViewInterface>
    }

    /// The view itself, shared with its face.
    #[must_use]
    pub fn face_view(&self) -> Rc<RefCell<TerrainView3D>> {
        Rc::clone(&self.view)
    }

    /// Runs `f` with this view's geometry installed and the view itself free, so models drawn inside `f` reach it
    /// through [`Self::face`]; the open city's geometry comes back afterwards, also when `f` panics.
    pub fn with_geometry<R>(&mut self, f: impl FnOnce() -> R) -> R {
        let _scope = TerrainGeometryScope::enter(&mut self.geometry);
        f()
    }

    /// Draws the overlays (decals and shadows) of the overlay managers in `slots`, in order, over this view's
    /// geometry.
    pub fn draw_overlays_in_scope(&mut self, slots: &[usize], dc: &dyn OverlayDrawContext) {
        self.with_scope(|view| {
            for &slot in slots {
                if let Some(manager) = view.overlay_managers.get(slot).and_then(Option::clone) {
                    manager.update(view, dc);
                }
            }
        });
    }

    /// This view's own geometry.
    #[must_use]
    pub fn geometry(&self) -> &TerrainGeometry {
        &self.geometry
    }

    /// Which edge stretches get the brown cross-section wall.
    #[must_use]
    pub fn edge_walls(&self) -> EdgeWallMask {
        self.geometry.edge_walls
    }

    /// Changes which edge stretches get the wall (a neighbour of this neighbour appeared or went away).
    pub fn set_edge_walls(&mut self, edge_walls: EdgeWallMask) {
        self.geometry.edge_walls = edge_walls;
    }

    /// Sets, per side, the walk cells walled although their segment is open: where this terrain stands above the
    /// neighbouring city by a real step (see [`TerrainGeometry::step_walls`]).
    pub fn set_step_walls(&mut self, step_walls: [Vec<u64>; 4]) {
        self.geometry.step_walls = step_walls;
    }

    /// The walk cells walled although their segment is open, per side.
    #[must_use]
    pub fn step_walls(&self) -> &[Vec<u64>; 4] {
        &self.geometry.step_walls
    }

    /// Marks the whole terrain for relighting, as the open city's view does when the lighting changes: the land's
    /// vertex colours, the border cliffs and the water colours are recomputed at the next draw, and the water takes
    /// `night_factor` (0 by day), the night factor the open city's view received with the same change. The overlay
    /// managers take the game's shadow settings again, which they hear of through no message.
    pub fn relight(&mut self, night_factor: f32) {
        self.with_scope(|view| {
            view.set_lighting_update_rect(None);
            view.set_water_color_update_rect(None);
            view.night_factor_bits = night_factor.to_bits().cast_signed();
            for manager in view.overlay_managers.iter().flatten() {
                manager.read_shadow_settings();
            }
        });
    }

    /// Runs `f` on the view with this view's geometry installed; the open city's comes back afterwards, also when
    /// `f` panics.
    pub fn with_scope<R>(&mut self, f: impl FnOnce(&mut TerrainView3D) -> R) -> R {
        let _scope = TerrainGeometryScope::enter(&mut self.geometry);
        f(&mut self.view.borrow_mut())
    }

    /// Draws one pass of the terrain (the land, the cliffs, the water box and the water surface, as the pass asks)
    /// with this view's geometry installed. When the open city's size changed since the last draw, the texture
    /// coordinates are recomputed against the new size.
    pub fn draw_in_scope(&mut self, dc: &dyn TerrainRenderContext) -> bool {
        let frame = active_frame_size();
        self.with_scope(|view| {
            with_view_statics(|s| {
                if s.geom.uv_frame_size != frame {
                    s.geom.uv_frame_size = frame;
                    s.geom.cur_rotation = 4;
                    s.geom.texture_rotation = 4;
                }
            });
            view.update(dc)
        })
    }
}

/// The installed (open city's) size in metres, which a render-only terrain's texture mapping continues; `None`
/// before a city is loaded.
fn active_frame_size() -> Option<[f32; 2]> {
    let size = with_view_statics(|s| [s.geom.size.city_size_x, s.geom.size.city_size_z]);
    (size != [0.0; 2]).then_some(size)
}
