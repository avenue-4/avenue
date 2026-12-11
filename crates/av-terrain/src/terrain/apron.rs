//! This exists only in Avenue: the seam between two cities of a region drawn side by side.
//!
//! Each city's save holds its own copy of the vertices on the edge it shares with its neighbour. Where the two copies
//! agree (within [`SEAM_MATCH_EPS_M`]) the cities were made from one landscape, and the seam must not show: both
//! copies take the same altitude (the seam's owner's), and each city's edge normals also count the faces of the
//! neighbour's first cell row, as one terrain spanning both would. Where the copies disagree the two saves really
//! differ (one city was terraformed alone), and nothing is bent or blended there: the step is drawn as it is.

use std::collections::BTreeMap;

use av_iface::{GridRect, LightingManagerInterface, Vector3};

use super::{COLOUR_RECORD_BYTES, K_ONE, Terrain};

/// Metres within which two cities' copies of a shared edge vertex count as one vertex.
pub const SEAM_MATCH_EPS_M: f32 = 0.1;

/// The altitudes of the vertex row just past each edge of a terrain, taken from the neighbouring cities, for the edge
/// normals. Each side holds one value per vertex along the edge, in grid order; `NaN` (or a missing entry) where no
/// neighbour lies across or where the seam does not connect there ([`connected_beyond_row`]).
///
/// Sides are named as the region names them: `north` is the row before `z = 0`, `south` the row after the last
/// `z`, `west` the column before `x = 0` and `east` the column after the last `x`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainApron {
    /// The `x = -1` column, one value per `z`.
    pub west: Vec<f32>,
    /// The `z = -1` row, one value per `x`.
    pub north: Vec<f32>,
    /// The `x = vertex_count_x` column, one value per `z`.
    pub east: Vec<f32>,
    /// The `z = vertex_count_z` row, one value per `x`.
    pub south: Vec<f32>,
}

impl TerrainApron {
    /// Whether no side holds a usable altitude.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        [&self.west, &self.north, &self.east, &self.south].iter().all(|side| side.iter().all(|h| !h.is_finite()))
    }

    /// The altitude of vertex `(x, z)` of a `vx` x `vz` terrain with `altitude(x, z)` inside it and this apron one
    /// vertex outside it; `None` further out, at the corners and where the apron holds no usable value.
    fn altitude(&self, x: i64, z: i64, vx: i64, vz: i64, inside: &dyn Fn(usize) -> f32) -> Option<f32> {
        let in_x = (0..vx).contains(&x);
        let in_z = (0..vz).contains(&z);
        let index = |i: i64| usize::try_from(i).ok();
        let value = match (in_x, in_z) {
            (true, true) => return index(z * vx + x).map(inside),
            (false, true) if x == -1 => self.west.get(index(z)?),
            (false, true) if x == vx => self.east.get(index(z)?),
            (true, false) if z == -1 => self.north.get(index(x)?),
            (true, false) if z == vz => self.south.get(index(x)?),
            _ => None,
        };
        value.copied().filter(|h| h.is_finite())
    }
}

/// The seamless edge colours a draw shows in place of the stored ones ([`Terrain::drawn_seam`]), borrowed once
/// for a whole fill; it answers for every vertex what [`Terrain::drawn_seam_colour`] answers for one. It holds
/// only shared borrows of plain data, so the threads of a banded fill can all read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DrawnSeam<'a> {
    table: &'a BTreeMap<usize, [u8; COLOUR_RECORD_BYTES]>,
    /// The terrain's vertex count along X (at least 1) and along Z: the edge test's grid.
    vx: usize,
    vz: usize,
}

impl<'a> DrawnSeam<'a> {
    /// The seamless colour of vertex `i`, at column `x` and row `z` of the terrain: only a vertex on the first or
    /// last column or row (a corner is on both) can have one, and only if the table holds it.
    fn colour_at(&self, i: usize, x: usize, z: usize) -> Option<[u8; COLOUR_RECORD_BYTES]> {
        if x != 0 && x + 1 != self.vx && z != 0 && z + 1 != self.vz {
            return None;
        }
        self.table.get(&i).copied()
    }

    /// The seamless colour of vertex `i` ([`Terrain::drawn_seam_colour`] with the borrows already taken).
    #[cfg(test)]
    pub(crate) fn colour(&self, i: usize) -> Option<[u8; COLOUR_RECORD_BYTES]> {
        self.colour_at(i, i % self.vx, i / self.vx)
    }

    /// The seamless colour of each vertex from `first` on, in index order. The column and row step along with the
    /// index (wrapping to the next row past the last column), so only the first vertex pays a division.
    pub(crate) fn colours_from(self, first: usize) -> impl Iterator<Item = Option<[u8; COLOUR_RECORD_BYTES]>> + 'a {
        let (mut x, mut z) = (first % self.vx, first / self.vx);
        (first..).map(move |i| {
            let colour = self.colour_at(i, x, z);
            x += 1;
            if x == self.vx {
                x = 0;
                z += 1;
            }
            colour
        })
    }
}

/// Whether two copies of one edge vertex are the same vertex.
#[must_use]
pub fn seam_connects(a: f32, b: f32) -> bool {
    (a - b).abs() <= SEAM_MATCH_EPS_M
}

/// One side of an apron: the neighbour's altitudes one vertex past the seam (`their_beyond`), kept only where the
/// neighbour's copy of the seam vertex (`their_seam`) matches this terrain's (`own_seam`); `NaN` elsewhere, so a
/// real step between two saves is never blended over.
#[must_use]
pub fn connected_beyond_row(own_seam: &[f32], their_seam: &[f32], their_beyond: &[f32]) -> Vec<f32> {
    own_seam
        .iter()
        .enumerate()
        .map(|(i, &own)| match (their_seam.get(i), their_beyond.get(i)) {
            (Some(&seam), Some(&beyond)) if seam_connects(own, seam) => beyond,
            _ => f32::NAN,
        })
        .collect()
}

/// Gives this terrain's copies of the seam vertices (`own_seam`) the owner's altitudes (`owner_seam`) where the two
/// connect; where they do not, the saved altitude stays (a real step). `NaN` owner values are skipped. Answers how
/// many vertices took the owner's altitude.
pub fn register_seam_to_owner(own_seam: &mut [f32], owner_seam: &[f32]) -> usize {
    let mut moved = 0;
    for (own, &owner) in own_seam.iter_mut().zip(owner_seam) {
        if owner.is_finite() && seam_connects(*own, owner) && own.to_bits() != owner.to_bits() {
            *own = owner;
            moved += 1;
        }
    }
    moved
}

/// The two face normals of a cell from its corner altitudes, exactly as the normal pass computes them: `base` at
/// `(x, z)`, `right` at `(x + 1, z)`, `up` at `(x, z + 1)` and `up_right` at `(x + 1, z + 1)`. The first face is the
/// triangle `(x, z)`, `(x, z + 1)`, `(x + 1, z + 1)`; the second `(x, z)`, `(x + 1, z)`, `(x + 1, z + 1)`.
#[must_use]
pub fn cell_face_normals(base: f32, right: f32, up: f32, up_right: f32) -> [Vector3; 2] {
    let dh_a = up - base;
    let dh_b = up_right - base;
    let dh_c = right - base;
    let dh_b_scaled = dh_b * 16.0;
    let dh_a_scaled = dh_a * 16.0;
    let zero_scaled = dh_b * 0.0;
    let dh_c_scaled = dh_c * 16.0;
    let edge_x = zero_scaled - dh_c_scaled;
    let edge_z = dh_c_scaled - dh_b_scaled;
    let face_x = dh_a_scaled - dh_b_scaled;
    let face_z = zero_scaled - dh_a_scaled;
    let inv_len_a = K_ONE / (face_x * face_x + 65536.0 + face_z * face_z).sqrt();
    let a = Vector3 { x: face_x * inv_len_a, y: inv_len_a * 256.0, z: face_z * inv_len_a };
    let inv_len_b = K_ONE / (edge_x * edge_x + 65536.0 + edge_z * edge_z).sqrt();
    let b = Vector3 { x: edge_x * inv_len_b, y: inv_len_b * 256.0, z: edge_z * inv_len_b };
    [a, b]
}

impl Terrain {
    /// The normal pass ([`Self::calculate_normals_and_assign_cliff_textures`]) with the neighbours' faces counted at
    /// the edges: after the pass, every edge vertex in `r` that has a neighbour's cell next to it in `apron` takes the
    /// normal it would have in one terrain spanning both cities. Cliff marks and every other vertex are the pass's
    /// own. `None`, or an apron with nothing usable next to a vertex, leaves the pass's result untouched.
    pub fn calculate_normals_and_assign_cliff_textures_with_apron(
        &self,
        r: &GridRect<i32>,
        apron: Option<&TerrainApron>,
    ) {
        self.calculate_normals_and_assign_cliff_textures_core(r);
        if self.render_only.get() {
            self.clear_last_row_normals(r);
        }
        let Some(apron) = apron else { return };
        // The normal pass leaves the last vertex row unlit (it has no cell above it); with a neighbour's row beyond
        // it the apron has those cells, so the seam there lights as on the other side.
        let normals = self.apron_edge_normals(r, apron);
        let mut vertices = self.vertices.borrow_mut();
        for (i, n) in normals {
            vertices[i].normal_and_color[..3].copy_from_slice(&n.map(f32::to_bits));
        }
    }

    /// Gives the last vertex row's vertices in `r` back the zero normal the normal pass leaves there (it has no cell
    /// above it), as a lone terrain's: a render-only terrain's apron lights that row where a neighbour's row lies
    /// beyond it, and a changed or cleared apron must not leave those normals behind.
    fn clear_last_row_normals(&self, r: &GridRect<i32>) {
        let (vx, vz) = (self.vert_count_x.get().cast_signed(), self.vert_count_z.get().cast_signed());
        if vx < 1 || vz < 1 || r.y2 < vz - 1 {
            return;
        }
        let row = usize::try_from((vz - 1) * vx).unwrap_or(usize::MAX);
        let (x1, x2) = (r.x1.max(0), r.x2.min(vx - 1));
        let mut vertices = self.vertices.borrow_mut();
        for x in x1..=x2 {
            vertices[row + usize::try_from(x).unwrap_or(0)].normal_and_color[..3].fill(0);
        }
    }

    /// The apron the edges count (set while the region is drawn around the open city, and on render-only terrains).
    #[must_use]
    pub fn seam_apron(&self) -> Option<TerrainApron> {
        self.seam_apron.borrow().clone()
    }

    /// Sets the apron the edges count. A render-only terrain recomputes its edge normals with it. The open city's
    /// stored normals and colours stay its own (the simulation and the thumbnails read them): its seamless edge
    /// colours are dropped, to be lit for the new apron before the next draw that wants them
    /// ([`Self::light_seam_if_due`]). Answers the vertex rectangle whose drawing changes (the whole terrain's);
    /// `None` when the apron did not change.
    pub fn set_seam_apron(&self, apron: Option<TerrainApron>) -> Option<GridRect<i32>> {
        let apron = apron.filter(|a| !a.is_empty());
        if *self.seam_apron.borrow() == apron {
            return None;
        }
        *self.seam_apron.borrow_mut() = apron;
        *self.seam_colours.borrow_mut() = None;
        let whole = self.terrain_rect.get();
        if self.render_only.get() {
            self.calculate_normals_and_assign_cliff_textures(&whole);
        }
        Some(whole)
    }

    /// Whether the open city's edges are drawn with its seamless colours now: a live terrain (a render-only one
    /// stores its apron normals) with an apron, while the region horizon is drawn or the `seam_apron` rule is on.
    /// Thumbnails, readbacks and deterministic runs draw the city's own colours, as the original does.
    #[must_use]
    pub fn seam_lighting_active(&self) -> bool {
        !self.render_only.get() && crate::horizon_rules::seam_apron() && self.seam_apron.borrow().is_some()
    }

    /// Whether the open city's seamless edge colours must be lit before it is drawn: they are wanted now
    /// ([`Self::seam_lighting_active`]) and were not lit since the apron last changed.
    #[must_use]
    pub fn seam_colours_due(&self) -> bool {
        self.seam_lighting_active() && self.seam_colours.borrow().is_none()
    }

    /// Lights the open city's whole seamless edge when [`Self::seam_colours_due`].
    pub fn light_seam_if_due(&self, lm: &dyn LightingManagerInterface) {
        if self.seam_colours_due() {
            self.light_seam_edges(lm, &self.terrain_rect.get());
        }
    }

    /// Lights the open city's edge vertices in `r` that have a neighbour's cell next to them with the normals of one
    /// terrain spanning both cities, into [`Self::seam_colours`]; the stored colours are left as they are. A rect
    /// covering the whole terrain lights every such vertex anew; a part updates the edges already lit (and nothing
    /// before the first whole lighting). Render-only terrains, and terrains without an apron, light nothing.
    pub fn light_seam_edges(&self, lm: &dyn LightingManagerInterface, r: &GridRect<i32>) {
        if self.render_only.get() {
            return;
        }
        let Some(apron) = self.seam_apron.borrow().clone() else { return };
        let (vx, vz) = (self.vert_count_x.get().cast_signed(), self.vert_count_z.get().cast_signed());
        let whole = r.x1 <= 0 && r.y1 <= 0 && r.x2 >= vx - 1 && r.y2 >= vz - 1;
        if !whole && self.seam_colours.borrow().is_none() {
            return;
        }
        // The last vertex row too, where a neighbour's row lies beyond it.
        let edge = self.apron_edge_normals(r, &apron);
        let row_len = usize::try_from(vx).unwrap_or(usize::MAX).max(1);
        let mut lit = BTreeMap::new();
        // Consecutive vertices of one row are lit in one call, as the stored colours are.
        for run in edge.chunk_by(|(a, _), (b, _)| *b == a + 1 && b % row_len != 0) {
            let first = run[0].0;
            let normals: Vec<Vector3> = run.iter().map(|&(_, [x, y, z])| Vector3 { x, y, z }).collect();
            let mut records: Vec<u8> = {
                let vertices = self.vertices.borrow();
                run.iter().flat_map(|&(i, _)| vertices[i].colour_record()).collect()
            };
            let (Ok(z), Ok(x1), Ok(count)) =
                (i32::try_from(first / row_len), i32::try_from(first % row_len), i32::try_from(run.len()))
            else {
                continue;
            };
            lm.get_terrain_vertex_colors(
                z,
                x1,
                count,
                normals.as_ptr(),
                12,
                records.as_mut_ptr(),
                COLOUR_RECORD_BYTES as i32,
            );
            for (&(i, _), record) in run.iter().zip(records.chunks_exact(COLOUR_RECORD_BYTES)) {
                lit.insert(i, record.try_into().expect("a whole colour record"));
            }
        }
        let mut table = self.seam_colours.borrow_mut();
        match table.as_mut() {
            Some(table) if !whole => table.extend(lit),
            _ => *table = Some(lit),
        }
    }

    /// The colour record vertex `i` is drawn with in place of its stored one: its seamless colour, for an edge vertex
    /// next to a neighbour's cell while [`Self::seam_lighting_active`].
    #[must_use]
    pub fn drawn_seam_colour(&self, i: usize) -> Option<[u8; COLOUR_RECORD_BYTES]> {
        let colour = {
            let table = self.seam_colours.borrow();
            let table = table.as_ref().filter(|t| !t.is_empty())?;
            let vx = usize::try_from(self.vert_count_x.get()).ok()?.max(1);
            let vz = usize::try_from(self.vert_count_z.get()).ok()?;
            let (x, z) = (i % vx, i / vx);
            if x != 0 && x + 1 != vx && z != 0 && z + 1 != vz {
                return None;
            }
            *table.get(&i)?
        };
        self.seam_lighting_active().then_some(colour)
    }

    /// The seamless edge colours drawn now, read from `table` (the borrowed [`Self::seam_colours`]) once for a whole
    /// fill: `Some` exactly when [`Self::drawn_seam_colour`] can answer a colour for some vertex (the horizon draws
    /// the seam and the table holds any), `None` when every vertex is drawn with its stored colour.
    #[must_use]
    pub(crate) fn drawn_seam<'a>(
        &self,
        table: Option<&'a BTreeMap<usize, [u8; COLOUR_RECORD_BYTES]>>,
    ) -> Option<DrawnSeam<'a>> {
        let table = table.filter(|t| !t.is_empty())?;
        let vx = usize::try_from(self.vert_count_x.get()).ok()?.max(1);
        let vz = usize::try_from(self.vert_count_z.get()).ok()?;
        self.seam_lighting_active().then_some(DrawnSeam { table, vx, vz })
    }

    /// The seamless normals of the edge vertices in `r` ([`Self::light_seam_edges`]); empty without an apron.
    #[cfg(test)]
    pub(crate) fn seam_edge_normals(&self, r: &GridRect<i32>) -> Vec<(usize, [f32; 3])> {
        self.seam_apron.borrow().as_ref().map(|apron| self.apron_edge_normals(r, apron)).unwrap_or_default()
    }

    /// The normal of every edge vertex in `r` that has a neighbour's cell next to it, summing the same six faces in
    /// the same order as the normal pass does inside the grid, and normalised as it does. Indexed by vertex.
    fn apron_edge_normals(&self, r: &GridRect<i32>, apron: &TerrainApron) -> Vec<(usize, [f32; 3])> {
        let vx = i64::from(self.vert_count_x.get());
        let vz = i64::from(self.vert_count_z.get());
        let mut normals = Vec::new();
        if vx < 2 || vz < 2 {
            return normals;
        }
        let (cx, cz) = (vx - 1, vz - 1);
        let x_range = i64::from(r.x1.max(0))..=i64::from(r.x2).min(cx);
        let z_range = i64::from(r.y1.max(0))..=i64::from(r.y2).min(cz);
        let vertices = self.vertices.borrow();
        let inside = |i: usize| vertices[i].altitude;
        let h = |x: i64, z: i64| apron.altitude(x, z, vx, vz, &inside);
        let faces = |x: i64, z: i64| -> Option<[Vector3; 2]> {
            Some(cell_face_normals(h(x, z)?, h(x + 1, z)?, h(x, z + 1)?, h(x + 1, z + 1)?))
        };
        let outside = |x: i64, z: i64| !(0..cx).contains(&x) || !(0..cz).contains(&z);
        for z in z_range {
            for x in x_range.clone() {
                if x != 0 && x != cx && z != 0 && z != cz {
                    continue;
                }
                let cells = [(x - 1, z), (x - 1, z - 1), (x, z), (x, z - 1)];
                if !cells.iter().any(|&(fx, fz)| outside(fx, fz) && faces(fx, fz).is_some()) {
                    continue;
                }
                let mut n = Vector3::default();
                let mut add = |f: &Vector3| {
                    n.x += f.x;
                    n.y += f.y;
                    n.z += f.z;
                };
                if let Some([_, b]) = faces(x - 1, z) {
                    add(&b);
                }
                if let Some([a, b]) = faces(x - 1, z - 1) {
                    add(&b);
                    add(&a);
                }
                if let Some([a, b]) = faces(x, z) {
                    add(&a);
                    add(&b);
                }
                if let Some([a, _]) = faces(x, z - 1) {
                    add(&a);
                }
                let (mut nx, mut ny, mut nz) = (n.x, n.y, n.z);
                if (nx * nx + ny * ny + nz * nz).sqrt() == 0.0 {
                    (nx, ny, nz) = (1.0, 1.0, 1.0);
                }
                let inv = K_ONE / (nz * nz + (nx * nx + ny * ny)).sqrt();
                let i = usize::try_from(z * vx + x).unwrap_or(usize::MAX);
                normals.push((i, [nx * inv, ny * inv, inv * nz]));
            }
        }
        normals
    }
}
