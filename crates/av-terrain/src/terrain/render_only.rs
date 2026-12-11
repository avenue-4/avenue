//! This exists only in Avenue: a terrain built from a city's saved records only to be drawn, for the neighbouring
//! cities of the region around the open city.
//!
//! A render-only terrain runs the same post-load texturing as the open city's (normals and cliff textures, then the
//! surface cover with its moisture, snow, rock, sand, grass and beach rules), reads no game service, subscribes to
//! nothing, registers with nothing, and leaves the terrain's shared random generator where it was.

use std::rc::Rc;

use av_iface::GridRect;
use framework::cast::*;

use super::{TVertex, Terrain, TerrainApron, read_statics_19d};
use crate::surface_water::{SurfaceWater, TWaterInfo};

/// The moisture type (0 to 15) at a world position (x, z), as a city's weather simulator answers it.
pub type MoistureLookup = Rc<dyn Fn(f32, f32) -> i32>;

/// What a render-only terrain is built from: the terrain records of a city's save and the setting the surface cover
/// depends on.
pub struct RenderTerrainRecords {
    /// The vertex counts along X and Z (the misc terrain record): one more than the cell counts.
    pub vertex_count_x: u32,
    pub vertex_count_z: u32,
    /// The lowest and highest altitude, and the third float of the misc terrain record.
    pub min_height: f32,
    pub max_height: f32,
    pub misc_value: f32,
    /// The city size type (0 small, 1 medium, 2 large, 3 giant).
    pub size_type: i32,
    /// One altitude per vertex, row by row (the altitudes record).
    pub altitudes: Vec<f32>,
    /// One flag word per vertex (the vertex properties record); empty when the save has none.
    pub flags: Vec<u16>,
    /// The city's sea level.
    pub sea_level: f32,
    /// One 32-byte water record per vertex (the surface water record); `None` when the city has no water record, and
    /// the water is then filled to the sea level as a city that never simulated its water starts.
    pub water: Option<Vec<TWaterInfo>>,
    /// The zoom the surface textures are chosen for: the open city's view zoom.
    pub zoom: i32,
    /// The city's moisture, read by the surface cover in place of its weather simulator; `None` reads moisture type 0.
    pub moisture: Option<MoistureLookup>,
    /// The neighbouring cities' altitudes just past the edges, counted by the edge normals where the seams connect;
    /// `None` lights the edges as a lone city's.
    pub apron: Option<TerrainApron>,
}

impl Terrain {
    /// Builds a terrain from a city's saved records only to be drawn. It mirrors `init` and `load` with the sizes
    /// taken from the records, then the post-city-init texturing, and never touches the city, the message server,
    /// the simulator, the command server, the animation ticks or the brushes.
    ///
    /// The texture family grids the surface cover picks from are shared by every terrain. When they do not yet cover
    /// a terrain this wide, they are built as `init` builds them, from the shared generator, whose state is then put
    /// back, so the open city's random draws stay as they were.
    #[must_use]
    pub fn new_render_only(records: RenderTerrainRecords) -> Rc<Terrain> {
        let t = Rc::new_cyclic(|me| {
            let t = Terrain::new();
            *t.me.borrow_mut() = me.clone();
            t
        });
        t.render_only.set(true);
        let (vx, vz) = (records.vertex_count_x, records.vertex_count_z);
        let (cx, cz) = (vx.saturating_sub(1), vz.saturating_sub(1));
        t.cell_count_x.set(cx.cast_signed());
        t.cell_count_z.set(cz.cast_signed());
        t.last_cell_x.set(cx.wrapping_sub(1));
        t.last_cell_z.set(cz.wrapping_sub(1));
        t.vert_count_x.set(vx);
        t.vert_count_z.set(vz);
        let n = vx.wrapping_mul(vz);
        t.vertex_count.set(n);
        Terrain::ensure_texture_family_grids(vx.max(vz));
        t.double_cell_count_x.set(cx << 1);
        t.double_cell_count_x_minus_1.set(((cx << 1).cast_signed()).wrapping_sub(1));
        t.terrain_rect.set(GridRect { x1: 0, y1: 0, x2: cx.cast_signed(), y2: cz.cast_signed() });
        t.world_size_x.set(cx.to_f32_lossy() * 16.0);
        t.world_size_z.set(cz.to_f32_lossy() * 16.0);
        t.city_size_type.set(records.size_type);
        t.misc_terrain_value.set(records.misc_value);
        let rs = read_statics_19d();
        let range = (rs.k_water_proximity_range_factor * 64.0).trunc_sat::<i32>();
        t.water_proximity_range.set(range.clamp(0, 255).trunc::<u8>());
        *t.water_proximity.borrow_mut() = vec![vec![0; vx as usize]; vz as usize];
        t.triangle_grid_iterator.set([1, 16]);
        t.sea_level.set(records.sea_level);
        let w = vx.cast_signed();
        t.neighbor_offsets.set([
            -1,
            !w,
            w.wrapping_neg(),
            1i32.wrapping_sub(w),
            1,
            w.wrapping_add(1),
            w,
            w.wrapping_sub(1),
        ]);
        {
            let mut v = t.vertices.borrow_mut();
            *v = vec![TVertex::default(); n as usize];
            for (vertex, altitude) in v.iter_mut().zip(&records.altitudes) {
                vertex.altitude = *altitude;
            }
            for (vertex, flags) in v.iter_mut().zip(&records.flags) {
                vertex.flags = *flags;
            }
        }
        t.min_height.set(records.min_height);
        t.max_height.set(records.max_height);
        t.terrain_type.set(0);
        t.normals_a.borrow_mut().resize((cx << 1) as usize, av_iface::Vector3::default());
        t.normals_b.borrow_mut().resize((cx << 1) as usize, av_iface::Vector3::default());
        *t.water_levels_temp.borrow_mut() = vec![0.0; n as usize];
        t.brush_index.set(records.zoom);
        *t.render_moisture.borrow_mut() = records.moisture;
        *t.seam_apron.borrow_mut() = records.apron.filter(|a| !a.is_empty());
        t.loaded.set(true);
        let water = SurfaceWater::new_render_only(&t, records.water);
        *t.surface_water.borrow_mut() = Some(water);
        let whole = t.terrain_rect.get();
        t.calculate_normals_and_assign_cliff_textures(&whole);
        let mut whole = t.terrain_rect.get();
        t.assign_surface_textures_and_colors(&mut whole);
        t
    }
}
