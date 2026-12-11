//! This exists only in Avenue: the terrain view's per-point colour and alpha fills done in bulk.
//!
//! The surface drawing copies three colour bytes of every drawn vertex into its point before each pass, and the
//! alpha of each texture into the points of every span it draws. Vertex by vertex that is a dynamic call, a borrow
//! of the vertex list and a 36-byte record per point, which on a whole-region terrain (a million vertices) dominates
//! the frame. Here the terrain's vertices (and its seamless edge colours) are borrowed once per fill and read as
//! plain slices, and a large fill is split by rows across the job pool ([`framework::threads`]).
//!
//! Every point has exactly one writer, each value is a pure function of its vertex (no floats are computed, nothing
//! is accumulated), and the bands only decide which thread writes which rows, so the points come out byte for byte
//! as the vertex-by-vertex loop leaves them, whatever the thread count.
//!
//! The split is a live-only speed-up. Splitting a fill allocates its bands on the calling thread, the game thread,
//! whose allocation order the test kernel fixes so that objects sit at the same addresses in every run. So a
//! deterministic run fills on the calling thread ([`fill_threads`]), and a fill on one thread allocates nothing: the
//! game thread allocates exactly what the vertex-by-vertex loops did, whatever `AVENUE_THREADS` says.

use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use super::{TerrainRenderTerrain, TerrainViewTerrain, ViewPoint, texture_alpha_at};
use crate::terrain::{TVertex, Terrain};
use framework::cast::*;

/// The fewest points a fill must cover before it is split across the job pool; a smaller fill runs on the calling
/// thread, where it costs less than waking the pool. A span of one texture's alpha covers at most one vertex row, so
/// only the per-pass colour fills of a large view are split.
pub const PARALLEL_FILL_MIN_POINTS: usize = 4096;

/// Which three colour bytes of a vertex's record a surface pass draws with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexColours {
    /// The diffuse colour (record bytes 0x10 to 0x12), the textured pass's.
    Diffuse,
    /// The haze colour (record bytes 0x13 to 0x15), the untextured pass's.
    Haze,
}

impl VertexColours {
    /// The offset of the three bytes in the vertex's 36-byte record ([`TerrainRenderTerrain::vertex_record`]).
    #[must_use]
    pub const fn record_offset(self) -> usize {
        match self {
            Self::Diffuse => 0x10,
            Self::Haze => 0x13,
        }
    }

    /// The offset of the three bytes in the vertex's six-byte colour record ([`TVertex::colour_record`]), which is
    /// the record from byte 0x10 on.
    const fn colour_record_offset(self) -> usize {
        self.record_offset() - 0x10
    }
}

/// A rectangle of the view's point grid: rows `rows` and columns `cols` of a grid `stride` points wide. Point
/// `(row, col)` is the point (and the terrain vertex) at index `row * stride + col`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointRect {
    pub stride: usize,
    pub rows: Range<usize>,
    pub cols: Range<usize>,
}

impl PointRect {
    /// How many points the rectangle covers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len() * self.cols.len()
    }

    /// Whether the rectangle covers no point.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The index of the first point of `row` in the rectangle.
    fn row_first(&self, row: usize) -> usize {
        row * self.stride + self.cols.start
    }
}

/// The thread count a fill of `points` points runs with: every worker of the pool for a large fill, the calling
/// thread alone for a small one ([`PARALLEL_FILL_MIN_POINTS`]) and for any fill of a deterministic run (module doc).
#[must_use]
pub fn fill_threads(points: usize) -> usize {
    if points < PARALLEL_FILL_MIN_POINTS || framework::clock::deterministic() { 1 } else { framework::threads::count() }
}

/// Runs `work` on each of `parts` across the job pool, each part on one thread at a time. The parts are disjoint
/// (each owns its own points), so the threads never share a point; the lock around each part is only how a shared
/// closure hands each band its own mutable part, and no two bands ever ask for the same one.
fn run_disjoint<P, F>(parts: Vec<P>, work: F)
where
    P: Send,
    F: Fn(&mut P) + Sync,
{
    let parts: Vec<Mutex<P>> = parts.into_iter().map(Mutex::new).collect();
    let n = parts.len();
    framework::threads::bands_with(n, n, |band| {
        for part in &parts[band] {
            work(&mut part.lock().unwrap_or_else(PoisonError::into_inner));
        }
    });
}

/// Calls `fill(first, row_points)` for every row of `rect`, where `row_points` are the row's points
/// `first..first + rect.cols.len()` of `points`. With `threads` above 1 the rows are split into that many bands of
/// consecutive rows, each band filled on its own thread over its own window of `points`.
///
/// The rows are only split when no row reaches past the stride (so the windows are disjoint) and the last row lies
/// inside `points`; otherwise they are filled one after the other on the calling thread, which fails on a point past
/// the end just as a point-by-point loop does. Filled on the calling thread, the rows allocate nothing.
pub fn fill_rows<F>(threads: usize, points: &mut [ViewPoint], rect: &PointRect, fill: F)
where
    F: Fn(usize, &mut [ViewPoint]) + Sync,
{
    let width = rect.cols.len();
    if width == 0 || rect.rows.is_empty() {
        return;
    }
    let last_end = rect.row_first(rect.rows.end - 1) + width;
    let disjoint = rect.cols.end <= rect.stride && last_end <= points.len();
    if threads <= 1 || rect.rows.len() <= 1 || !disjoint {
        for row in rect.rows.clone() {
            let first = rect.row_first(row);
            fill(first, &mut points[first..first + width]);
        }
        return;
    }
    let bands = framework::threads::split(rect.rows.len(), threads);
    // Each band owns the points from its first row's first column to its last row's last column. No row reaches
    // past the stride, so a band's window ends before the next band's begins.
    let mut windows = Vec::with_capacity(bands.len());
    let mut rest = points;
    let mut consumed = 0;
    for band in bands {
        let rows = rect.rows.start + band.start..rect.rows.start + band.end;
        let start = rect.row_first(rows.start);
        let end = rect.row_first(rows.end - 1) + width;
        let (_, tail) = std::mem::take(&mut rest).split_at_mut(start - consumed);
        let (window, tail) = tail.split_at_mut(end - start);
        rest = tail;
        consumed = end;
        windows.push((rows, start, window));
    }
    run_disjoint(windows, |(rows, start, window)| {
        for row in rows.clone() {
            let first = rect.row_first(row);
            let local = first - *start;
            fill(first, &mut window[local..local + width]);
        }
    });
}

/// Calls `fill(first + offset, part)` over `out`, the points of the run of vertices from `first`, in parts that
/// tile it: one part on the calling thread (allocating nothing) when `threads` is 1 or the run is a single point,
/// otherwise up to `threads` parts of consecutive points, each filled on its own thread.
pub fn fill_run<F>(threads: usize, first: usize, out: &mut [ViewPoint], fill: F)
where
    F: Fn(usize, &mut [ViewPoint]) + Sync,
{
    if threads <= 1 || out.len() <= 1 {
        fill(first, out);
        return;
    }
    let bands = framework::threads::split(out.len(), threads);
    let mut parts = Vec::with_capacity(bands.len());
    let mut rest = out;
    for band in bands {
        let (part, tail) = std::mem::take(&mut rest).split_at_mut(band.len());
        parts.push((first + band.start, part));
        rest = tail;
    }
    run_disjoint(parts, |(first, part)| fill(*first, part));
}

/// The vertex-by-vertex colour fill: the colour bytes of each vertex of `rect`, read through
/// [`TerrainRenderTerrain::vertex_record`], into the first three colour bytes of its point. What a terrain without a
/// bulk fill of its own does.
pub fn fill_vertex_colours_per_vertex<T>(
    terrain: &T,
    colours: VertexColours,
    rect: &PointRect,
    points: &mut [ViewPoint],
) where
    T: TerrainRenderTerrain + ?Sized,
{
    let off = colours.record_offset();
    for row in rect.rows.clone() {
        let first = rect.row_first(row);
        for (i, point) in (first..).zip(&mut points[first..first + rect.cols.len()]) {
            let record = terrain.vertex_record(i.wrap::<i64>());
            point.color[..3].copy_from_slice(&record[off..off + 3]);
        }
    }
}

/// The vertex-by-vertex alpha fill: the alpha of `texture` at each vertex from `first` ([`texture_alpha_at`]) into
/// the alpha byte of its point in `out`. What a terrain without a bulk fill of its own does.
pub fn fill_texture_alpha_per_vertex<T>(terrain: &T, texture: u32, first: usize, out: &mut [ViewPoint])
where
    T: TerrainViewTerrain + ?Sized,
{
    for (i, point) in (first..).zip(out.iter_mut()) {
        point.color[3] = texture_alpha_at(terrain, i.wrap::<i64>(), texture);
    }
}

impl Terrain {
    /// The bulk colour fill ([`TerrainRenderTerrain::fill_vertex_colours`]) on `threads` threads: the vertices and the
    /// seamless edge colours are borrowed once, and each point takes the colour bytes `colours` of its vertex's
    /// colour record, or of its seamless colour where [`Self::drawn_seam_colour`] has one.
    pub fn fill_vertex_colours_with(
        &self,
        threads: usize,
        colours: VertexColours,
        rect: &PointRect,
        points: &mut [ViewPoint],
    ) {
        let vertices = self.vertices.borrow();
        let vertices: &[TVertex] = &vertices;
        let seam_table = self.seam_colours.borrow();
        let seam = self.drawn_seam(seam_table.as_ref());
        let bytes = colours.colour_record_offset()..colours.colour_record_offset() + 3;
        fill_rows(threads, points, rect, |first, out| {
            let records = vertices[first..first + out.len()].iter().map(TVertex::colour_record);
            match seam {
                None => {
                    for (point, record) in out.iter_mut().zip(records) {
                        point.color[..3].copy_from_slice(&record[bytes.clone()]);
                    }
                }
                Some(seam) => {
                    for ((point, record), seamless) in out.iter_mut().zip(records).zip(seam.colours_from(first)) {
                        point.color[..3].copy_from_slice(&seamless.unwrap_or(record)[bytes.clone()]);
                    }
                }
            }
        });
    }

    /// The bulk alpha fill ([`TerrainViewTerrain::fill_texture_alpha`]) on `threads` threads: the vertices of the
    /// run are borrowed once, and each point's alpha byte takes [`TVertex::texture_alpha`] of its vertex.
    pub fn fill_texture_alpha_with(&self, threads: usize, texture: u32, first: usize, out: &mut [ViewPoint]) {
        let vertices = self.vertices.borrow();
        let run: &[TVertex] = &vertices[first..first + out.len()];
        fill_run(threads, 0, out, |offset, part| {
            let vertices = &run[offset..offset + part.len()];
            for (point, vertex) in part.iter_mut().zip(vertices) {
                point.color[3] = vertex.texture_alpha(texture);
            }
        });
    }
}
