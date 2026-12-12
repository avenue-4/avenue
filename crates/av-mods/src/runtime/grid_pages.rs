//! The grid page change notice (API 1.3, hook 79): which pages of the maps the mods read changed since the last tick.
//!
//! The simulators keep no record of the cells they write, so the host compares instead. A map becomes watched when a
//! mod with `sim-read` reads it (`Query::Grid` or `Query::GridRect`, [`GridPages::note_read`]). While a running mod
//! listens to hook 79, the host compares each watched map with the copy it kept, at the start of each tick, and lists
//! the pages of [`GRID_PAGE_SIDE`] cells holding a value that moved, sorted by map then page, in events of at most
//! [`MAX_GRID_PAGES`] that share one revision. A first copy reports nothing.
//!
//! - **A map the game gives whole** (`Query::Grid`, answered from the game's per-step map cache) is read and compared
//!   whole on every tick. Its first copy is kept when it is first read while a mod listens, else at the next tick.
//! - **A map too big to give whole** (a city past the grid answer cap, `MAX_GRID_BYTES`) is compared in blocks of
//!   [`GRID_PAGE_CELLS`] cells a side, each one `Query::GridRect` read (at most `MAX_GRID_BYTES`). Every tick
//!   compares the next [`BLOCKS_PER_TICK`] blocks of all such maps, round robin, so a change is reported within
//!   `ceil(blocks / BLOCKS_PER_TICK)` ticks (16 blocks of a 1024-cell city: 4 ticks), each page once. The bound per
//!   tick is [`BLOCKS_PER_TICK`] reads of at most `MAX_GRID_BYTES` each, whatever the city's size; the kept blocks
//!   together hold one copy of the map, and a tick with nothing changed allocates only the blocks it reads. When a
//!   mod's `GridRect` read touches a block that has no copy yet, the block is copied at once (at most the 2×2 blocks
//!   one read can cover, each once per city), so a change made after that read is reported. Such a map is asked for
//!   whole once only, to learn that it cannot be given.
//!
//! Nothing of this runs while no running mod listens: no map is read or kept, and the kept copies are dropped. Only
//! the names of the maps read are noted. Closing the city forgets everything.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{
    CellRect, GRID_PAGE_CELLS, GRID_PAGE_SIDE, GridData, GridPage, GridPagesChangedEvent, Hook, MAX_GRID_PAGES, Query,
    QueryReply, SimGrid,
};

use super::mods::Mods;
use crate::world::{Order, WorldView};

/// A map as the watch keys it: its wire bytes, which order the maps as `Query::Grid` numbers them.
type Key = Vec<u8>;

/// The most blocks of the maps too big to read whole that one tick reads and compares.
pub(crate) const BLOCKS_PER_TICK: usize = 4;

/// The side of a block in cells: the most one `Query::GridRect` reads.
const BLOCK_CELLS: u32 = GRID_PAGE_CELLS;

/// How a watched map is compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    /// Not known yet: no listener asked for it whole since it was first read.
    Unknown,
    /// Read and compared whole.
    Whole,
    /// Too big to read whole: read and compared block by block.
    Blocks,
}

/// A watched map.
#[derive(Clone, Copy, Debug)]
struct Watched {
    kind: SimGrid,
    read: Read,
}

/// The watched maps and their last copies, for one host.
#[derive(Default)]
pub(crate) struct GridPages {
    /// The maps the mods read since the city opened. Noted through a view, which holds a shared borrow.
    watched: RefCell<BTreeMap<Key, Watched>>,
    /// The last copy of each map read whole, kept only while a mod listens.
    seen: RefCell<BTreeMap<Key, GridData>>,
    /// The last copy of each block of the maps read block by block, kept only while a mod listens.
    blocks: RefCell<BTreeMap<(Key, u32), GridData>>,
    /// The next block of the round robin over the maps read block by block.
    next_block: usize,
    /// A running mod listens to hook 79, as of the start of the tick.
    listening: bool,
    /// Moves on every tick that reports changed pages.
    revision: u64,
}

impl GridPages {
    /// Notes the map `query` reads, if it reads one. While a mod listens, keeps its first copy now (for a map read
    /// block by block, the blocks under the rectangle read that have none yet), so a change made after this read is
    /// reported.
    pub(crate) fn note_read(&self, world: &dyn WorldView, query: &Query) {
        let (kind, rect) = match query {
            Query::Grid { kind } => (*kind, None),
            Query::GridRect { kind, rect } => (*kind, Some(*rect)),
            _ => return,
        };
        let key = to_bytes(&kind);
        let known = self.watched.borrow().get(&key).map(|w| w.read);
        let read = match known {
            Some(Read::Whole) => return,
            Some(read) => read,
            None => Read::Unknown,
        };
        let read = if self.listening && read == Read::Unknown {
            match whole(world, kind) {
                Some(map) => {
                    self.seen.borrow_mut().insert(key.clone(), map);
                    Read::Whole
                }
                None => Read::Blocks,
            }
        } else {
            read
        };
        self.watched.borrow_mut().insert(key.clone(), Watched { kind, read });
        let (true, Read::Blocks, Some(rect)) = (self.listening, read, rect) else { return };
        let cells = world.city_cells();
        for block in blocks_under(rect, cells) {
            let at = (key.clone(), block);
            if self.blocks.borrow().contains_key(&at) {
                continue;
            }
            if let Some(data) = block_of(world, kind, block, cells) {
                self.blocks.borrow_mut().insert(at, data);
            }
        }
    }

    /// The city closed: nothing of its maps stays.
    pub(crate) fn city_closed(&mut self) {
        self.watched.get_mut().clear();
        self.seen.get_mut().clear();
        self.blocks.get_mut().clear();
        self.next_block = 0;
    }

    /// No mod listens: the copies go (the maps stay watched).
    fn forget_copies(&mut self) {
        self.seen.get_mut().clear();
        self.blocks.get_mut().clear();
    }

    /// Reads every watched map read whole and the next [`BLOCKS_PER_TICK`] blocks of the others, keeps them, and
    /// gives the pages that changed since the copies kept before, sorted by map then page.
    fn changed(&mut self, world: &dyn WorldView) -> Vec<GridPage> {
        let cells = world.city_cells();
        let mut changed: BTreeMap<Key, (SimGrid, BTreeSet<u32>)> = BTreeMap::new();
        let seen = self.seen.get_mut();
        for (key, watched) in self.watched.get_mut().iter_mut() {
            if watched.read == Read::Blocks {
                continue;
            }
            let Some(now) = whole(world, watched.kind) else {
                seen.remove(key);
                if watched.read == Read::Unknown {
                    watched.read = Read::Blocks;
                }
                continue;
            };
            watched.read = Read::Whole;
            let Some(before) = seen.insert(key.clone(), now) else { continue };
            let pages = changed_pages(&before, &seen[key], cells);
            if !pages.is_empty() {
                changed.insert(key.clone(), (watched.kind, pages));
            }
        }
        self.compare_blocks(world, cells, &mut changed);
        changed
            .into_values()
            .flat_map(|(kind, pages)| pages.into_iter().map(move |page| GridPage { kind, page }))
            .collect()
    }

    /// Reads and compares the next [`BLOCKS_PER_TICK`] blocks of the maps read block by block, round robin over
    /// every block of every such map, adding the pages that changed to `changed`.
    fn compare_blocks(
        &mut self,
        world: &dyn WorldView,
        cells: (u32, u32),
        changed: &mut BTreeMap<Key, (SimGrid, BTreeSet<u32>)>,
    ) {
        let per_map = usize::try_from(block_count(cells)).unwrap_or(usize::MAX);
        let watched = self.watched.get_mut();
        let maps = watched.values().filter(|w| w.read == Read::Blocks).count();
        let total = maps.saturating_mul(per_map);
        if total == 0 {
            return;
        }
        let start = self.next_block % total;
        let count = BLOCKS_PER_TICK.min(total);
        let blocks = self.blocks.get_mut();
        for step in 0..count {
            let at = (start + step) % total;
            let Some((key, w)) = watched.iter().filter(|(_, w)| w.read == Read::Blocks).nth(at / per_map) else {
                continue;
            };
            let block = u32::try_from(at % per_map).unwrap_or(u32::MAX);
            let slot = (key.clone(), block);
            let Some(now) = block_of(world, w.kind, block, cells) else {
                blocks.remove(&slot);
                continue;
            };
            let origin = block_origin(block, cells, now.tract_shift());
            let Some(before) = blocks.insert(slot.clone(), now) else { continue };
            let pages =
                changed_pages_from(&before, &blocks[&slot], origin, cells).unwrap_or_else(|| block_pages(block, cells));
            if !pages.is_empty() {
                changed.entry(key.clone()).or_insert_with(|| (w.kind, BTreeSet::new())).1.extend(pages);
            }
        }
        self.next_block = (start + count) % total;
    }
}

/// The whole map `kind` as the world gives it now; `None` when it cannot.
fn whole(world: &dyn WorldView, kind: SimGrid) -> Option<GridData> {
    match world.query(&Query::Grid { kind }) {
        QueryReply::Grid(map) => map,
        _ => None,
    }
}

/// The blocks across and down a city of `cells`.
fn blocks_across(cells: (u32, u32)) -> (u32, u32) {
    (cells.0.div_ceil(BLOCK_CELLS), cells.1.div_ceil(BLOCK_CELLS))
}

/// The number of blocks of a city of `cells`.
fn block_count(cells: (u32, u32)) -> u32 {
    let (across, down) = blocks_across(cells);
    across.saturating_mul(down)
}

/// The cells of `block` (numbered row by row): x0, z0, x1, z1, both corners inclusive, clipped to the city.
fn block_cells(block: u32, cells: (u32, u32)) -> (u32, u32, u32, u32) {
    let across = blocks_across(cells).0.max(1);
    let (x0, z0) = ((block % across) * BLOCK_CELLS, (block / across) * BLOCK_CELLS);
    let last = |first: u32, count: u32| (first + BLOCK_CELLS - 1).min(count.saturating_sub(1));
    (x0, z0, last(x0, cells.0), last(z0, cells.1))
}

/// The part of the map `kind` under `block`, as the world gives it now; `None` when it cannot.
fn block_of(world: &dyn WorldView, kind: SimGrid, block: u32, cells: (u32, u32)) -> Option<GridData> {
    let (x0, z0, x1, z1) = block_cells(block, cells);
    let cell = |c: u32| i32::try_from(c).ok();
    let rect = CellRect { x0: cell(x0)?, z0: cell(z0)?, x1: cell(x1)?, z1: cell(z1)? };
    match world.query(&Query::GridRect { kind, rect }) {
        QueryReply::GridRect(map) => map,
        _ => None,
    }
}

/// The first tract (x, z) of a read of `block` for a map whose tracts cover `1 << shift` cells a side.
fn block_origin(block: u32, cells: (u32, u32), shift: u8) -> (u32, u32) {
    let (x0, z0, _, _) = block_cells(block, cells);
    let shift = u32::from(shift);
    (x0.checked_shr(shift).unwrap_or(0), z0.checked_shr(shift).unwrap_or(0))
}

/// Every page of `block`.
fn block_pages(block: u32, cells: (u32, u32)) -> BTreeSet<u32> {
    let across = cells.0.div_ceil(GRID_PAGE_SIDE);
    let (x0, z0, x1, z1) = block_cells(block, cells);
    let rows = z0 / GRID_PAGE_SIDE..=z1 / GRID_PAGE_SIDE;
    rows.flat_map(|z| (x0 / GRID_PAGE_SIDE..=x1 / GRID_PAGE_SIDE).map(move |x| z * across + x)).collect()
}

/// The blocks a `rect` of cells read in one `Query::GridRect` covers in a city of `cells`: none for a rectangle the
/// host refuses (wider or deeper than [`GRID_PAGE_CELLS`]) or that misses the city, else at most 2×2.
fn blocks_under(rect: CellRect, cells: (u32, u32)) -> Vec<u32> {
    // The first and last block a side of the rectangle covers, clipped to the city.
    let span = |first: i32, last: i32, count: u32| {
        let wide = i64::from(last) - i64::from(first) + 1;
        let (first, last) = (i64::from(first).max(0), i64::from(last).min(i64::from(count) - 1));
        let block = |cell: i64| u32::try_from(cell).ok().map(|cell| cell / BLOCK_CELLS);
        if wide > i64::from(GRID_PAGE_CELLS) || first > last { None } else { Some((block(first)?, block(last)?)) }
    };
    let (Some((x0, x1)), Some((z0, z1))) = (span(rect.x0, rect.x1, cells.0), span(rect.z0, rect.z1, cells.1)) else {
        return Vec::new();
    };
    let across = blocks_across(cells).0;
    (z0..=z1).flat_map(|z| (x0..=x1).map(move |x| z * across + x)).collect()
}

/// The pages of a city of `cells` (x, z) holding a value of `now` that differs from `before`; every page when the
/// two maps differ in shape.
pub(crate) fn changed_pages(before: &GridData, now: &GridData, cells: (u32, u32)) -> BTreeSet<u32> {
    changed_pages_from(before, now, (0, 0), cells).unwrap_or_else(|| {
        let pages = cells.0.div_ceil(GRID_PAGE_SIDE) * cells.1.div_ceil(GRID_PAGE_SIDE);
        (0..pages).collect()
    })
}

/// The pages of a city of `cells` (x, z) holding a value of `now` that differs from `before`, two reads of the same
/// part of a map whose first tract is `origin` (x, z); `None` when the two reads differ in shape.
fn changed_pages_from(
    before: &GridData,
    now: &GridData,
    origin: (u32, u32),
    cells: (u32, u32),
) -> Option<BTreeSet<u32>> {
    let across = cells.0.div_ceil(GRID_PAGE_SIDE);
    let down = cells.1.div_ceil(GRID_PAGE_SIDE);
    let same_shape = before.width() == now.width()
        && before.height() == now.height()
        && before.tract_shift() == now.tract_shift()
        && before.kind() == now.kind();
    if !same_shape {
        return None;
    }
    let size = now.kind().size();
    let shift = u32::from(now.tract_shift());
    let mut pages = BTreeSet::new();
    let values = before.bytes().chunks_exact(size).zip(now.bytes().chunks_exact(size));
    for (at, _) in values.enumerate().filter(|(_, (a, b))| a != b) {
        let at = u32::try_from(at).unwrap_or(u32::MAX);
        let (x, z) = (origin.0 + at % now.width(), origin.1 + at / now.width());
        // The cells of the tract, clipped to the city, and the pages they lie in.
        let first = |tract: u32| (tract << shift) / GRID_PAGE_SIDE;
        let last =
            |tract: u32, count: u32| ((((tract + 1) << shift) - 1).min(count.saturating_sub(1))) / GRID_PAGE_SIDE;
        for page_z in first(z)..=last(z, cells.1).min(down.saturating_sub(1)) {
            for page_x in first(x)..=last(x, cells.0).min(across.saturating_sub(1)) {
                pages.insert(page_z * across + page_x);
            }
        }
    }
    Some(pages)
}

impl Mods {
    /// The tick boundary of the grid page notice: while a running mod listens, the changed pages of the watched maps
    /// in events of at most [`MAX_GRID_PAGES`]; none when nothing changed. Called once per tick, after the interface
    /// messages.
    pub(crate) fn deliver_grid_pages(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        let listening = self.wants(Hook::GridPagesChanged);
        let watch = &mut self.session.grid_pages;
        watch.listening = listening;
        if !listening {
            watch.forget_copies();
            return;
        }
        let pages = watch.changed(world);
        if pages.is_empty() {
            return;
        }
        watch.revision += 1;
        let revision = watch.revision;
        for part in pages.chunks(MAX_GRID_PAGES) {
            let mut event = GridPagesChangedEvent { revision, pages: part.to_vec() };
            self.notice(world, Hook::GridPagesChanged, &mut event, out, |hooks, host, e| {
                hooks.grid_pages_changed(host, e);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::GridValueKind;

    use super::*;

    fn map(width: u32, height: u32, shift: u8, bytes: Vec<u8>) -> GridData {
        GridData::new(width, height, shift, GridValueKind::U8, bytes).expect("a map")
    }

    /// Behaviour: one changed cell of a cell map is one page; one changed tract of 2 cells is the page it lies in;
    /// a tract wider than a page marks every page it covers; nothing changed is no page; a new shape is every page.
    #[test]
    fn a_changed_value_marks_the_pages_its_cells_lie_in() {
        let cells = (40, 20);
        let before = map(40, 20, 0, vec![0; 800]);
        let mut now = before.clone().bytes().to_vec();
        now[17 * 40 + 33] = 1;
        assert_eq!(changed_pages(&before, &map(40, 20, 0, now), cells), BTreeSet::from([5]));
        assert!(changed_pages(&before, &before, cells).is_empty());

        let tracts = map(20, 10, 1, vec![0; 200]);
        let mut now = tracts.bytes().to_vec();
        now[3 * 20 + 8] = 9;
        assert_eq!(changed_pages(&tracts, &map(20, 10, 1, now), cells), BTreeSet::from([1]));

        let wide = map(2, 1, 5, vec![0, 0]);
        assert_eq!(changed_pages(&wide, &map(2, 1, 5, vec![0, 7]), (64, 32)), BTreeSet::from([2, 3, 6, 7]));

        assert_eq!(changed_pages(&before, &tracts, cells).len(), 6);
    }

    /// Behaviour: a page read lies in one block; a read across block edges covers up to 2×2 blocks, clipped to the
    /// city; a read the host refuses (wider than a page read may be) or one that misses the city covers none; a
    /// block's pages and the first tract of its read follow the block's place in the city.
    #[test]
    fn a_read_copies_only_the_blocks_it_covers() {
        let rect = |x0, z0, x1, z1| CellRect { x0, z0, x1, z1 };
        let cells = (1024, 600);
        assert_eq!(blocks_under(rect(0, 0, 15, 15), cells), [0]);
        assert_eq!(blocks_under(rect(250, 250, 300, 260), cells), [0, 1, 4, 5]);
        assert_eq!(blocks_under(rect(1000, 590, 1100, 700), cells), [11]);
        assert!(blocks_under(rect(0, 0, 256, 3), cells).is_empty());
        assert!(blocks_under(rect(1024, 0, 1030, 3), cells).is_empty());
        assert!(blocks_under(rect(5, 0, 3, 3), cells).is_empty());

        assert_eq!(block_cells(11, cells), (768, 512, 1023, 599));
        assert_eq!(block_origin(11, cells, 1), (384, 256));
        let pages = block_pages(11, cells);
        assert_eq!(pages.len(), 16 * 6);
        assert_eq!(pages.first(), Some(&(32 * 64 + 48)));
        assert_eq!(pages.last(), Some(&(37 * 64 + 63)));
    }
}
