//! The plain, `Send + Sync` data an extracted neighbour city is made of.

/// A resource key in group, type, instance order, as the occupants store it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExemplarKey {
    pub group: u32,
    pub type_id: u32,
    pub instance: u32,
}

/// The rectangle a city covers in the region, in region cells (one cell is 1024 m).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionRect {
    pub tile_x: i32,
    pub tile_y: i32,
    pub size_x: i32,
    pub size_y: i32,
}

/// A city's terrain: `vx * vz` vertices, indexed `vx * z + x`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainGrid {
    pub vx: usize,
    pub vz: usize,
    pub min_height: f32,
    pub max_height: f32,
    /// Altitude per vertex.
    pub heights: Vec<f32>,
    /// The four stored border strips, by edge id: 0 west, 1 north, 2 east, 3 south. `None` when the save has none.
    pub edges: [Option<Vec<f32>>; 4],
    /// Surface water depth per vertex; empty when the save has no water record.
    pub water_depth: Vec<f32>,
}

impl TerrainGrid {
    /// The border strip of edge `edge` taken from the altitude grid itself (west is column 0, north is row 0,
    /// east is the last column, south is the last row).
    pub fn edge_from_grid(&self, edge: usize) -> Vec<f32> {
        let (vx, vz) = (self.vx, self.vz);
        match edge {
            0 => (0..vz).map(|z| self.heights[vx * z]).collect(),
            1 => self.heights[..vx].to_vec(),
            2 => (0..vz).map(|z| self.heights[vx * z + vx - 1]).collect(),
            _ => self.heights[vx * (vz - 1)..vx * vz].to_vec(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Building {
    pub exemplar: ExemplarKey,
    pub building_type: u32,
    /// Bounding-box centre in x and z, lowest y.
    pub pos: [f32; 3],
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub orientation: i8,
    pub completion: f32,
    pub lit: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub exemplar: ExemplarKey,
    pub prop_type: u32,
    pub pos: [f32; 3],
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub orientation: i8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flora {
    pub exemplar: ExemplarKey,
    pub flora_type: u32,
    pub pos: [f32; 3],
    pub orientation: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub rgba: [u8; 4],
}

/// A network piece's ground quad.
#[derive(Clone, Debug, PartialEq)]
pub struct NetQuad {
    pub exemplar: ExemplarKey,
    /// Transform flags: bit 0 translation, bit 1 scale, bit 2 rotation.
    pub transform_flags: u8,
    /// Row-major rotation, identity when the transform stores none.
    pub rotation: [f32; 9],
    pub translation: [f32; 3],
    pub scale: f32,
    pub vertices: [NetVertex; 4],
    pub piece_id: i32,
    pub variation: u8,
    pub under_texture: u32,
    pub rot_flip: u8,
}

/// A network piece drawn from a prebuilt model (bridges, elevated pieces).
#[derive(Clone, Debug, PartialEq)]
pub struct PrebuiltNet {
    pub quad: NetQuad,
    pub model_offset: [f32; 3],
    pub shadow_id: u32,
    pub shadow_rot_flip: u8,
    pub support_model_id: u32,
    pub support_model_value: f32,
    pub support_model_offset: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct LotBaseTexture {
    pub exemplar: ExemplarKey,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub texture_ids: Vec<i32>,
}

/// Everything the backdrop needs from one neighbouring city.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NeighborSnapshot {
    pub rect: RegionRect,
    pub terrain: TerrainGrid,
    pub buildings: Vec<Building>,
    pub props: Vec<Prop>,
    pub flora: Vec<Flora>,
    pub net_quads: Vec<NetQuad>,
    pub net_prebuilt: Vec<PrebuiltNet>,
    pub lot_tex: Vec<LotBaseTexture>,
    /// Objects the extractor could not decode and left out.
    pub skipped_objects: usize,
}
