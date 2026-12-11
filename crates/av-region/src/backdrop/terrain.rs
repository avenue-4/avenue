//! Decoders for the regional header and the terrain records.

use super::bytes::Cursor;
use super::snapshot::{RegionRect, TerrainGrid};

/// Most vertices per side the decoder accepts; far above a 512 cell city (513) so a corrupt count cannot drive a
/// huge allocation.
const MAX_VERTICES_PER_SIDE: u32 = 4097;

pub(crate) fn parse_regional_header(b: &[u8]) -> Option<RegionRect> {
    let mut c = Cursor::new(b);
    c.u16()?;
    let ver = c.u16()?;
    if ver > 13 {
        return None;
    }
    let rect = RegionRect { tile_x: c.i32()?, tile_y: c.i32()?, size_x: c.i32()?, size_y: c.i32()? };
    (rect.size_x > 0 && rect.size_y > 0).then_some(rect)
}

/// The misc record: vertex counts and the height range.
pub(crate) fn parse_terrain_misc(b: &[u8]) -> Option<(usize, usize, f32, f32)> {
    let mut c = Cursor::new(b);
    if c.u16()? != 2 {
        return None;
    }
    let (vx, vz) = (c.u32()?, c.u32()?);
    if vx < 2 || vz < 2 || vx > MAX_VERTICES_PER_SIDE || vz > MAX_VERTICES_PER_SIDE {
        return None;
    }
    c.i32()?;
    Some((vx as usize, vz as usize, c.f32()?, c.f32()?))
}

pub(crate) fn parse_altitudes(b: &[u8], vx: usize, vz: usize) -> Option<Vec<f32>> {
    let mut c = Cursor::new(b);
    if c.u16()? != 2 {
        return None;
    }
    c.f32s(vx * vz)
}

pub(crate) fn parse_edge(b: &[u8]) -> Option<Vec<f32>> {
    let mut c = Cursor::new(b);
    if c.u16()? != 1 {
        return None;
    }
    let n = c.u32()? as usize;
    c.f32s(n)
}

/// Per-vertex water depth. Each entry is 32 bytes whose first float is the depth.
pub(crate) fn parse_water(b: &[u8]) -> Option<Vec<f32>> {
    let mut c = Cursor::new(b);
    if c.u16()? > 1 {
        return None;
    }
    let n = c.u32()? as usize;
    if n.checked_mul(32)? > c.remaining() {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let entry = c.take(32)?;
        out.push(f32::from_bits(u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]])));
    }
    Some(out)
}

/// Assembles a terrain grid from the decoded records.
pub(crate) fn build_grid(
    misc: (usize, usize, f32, f32),
    heights: Vec<f32>,
    edges: [Option<Vec<f32>>; 4],
    water_depth: Vec<f32>,
) -> TerrainGrid {
    TerrainGrid { vx: misc.0, vz: misc.1, min_height: misc.2, max_height: misc.3, heights, edges, water_depth }
}
