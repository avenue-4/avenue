//! The event API 1.3 adds for paged city maps (hook 79): which pages of the maps a mod reads changed.
//!
//! A city is cut in square pages of [`GRID_PAGE_SIDE`] cells, numbered row by row from the north-west corner
//! ([`grid_page_rect`] gives the cells of one). The host watches the maps the mods read with
//! [`crate::Query::Grid`] or [`crate::Query::GridRect`] while a mod with `sim-read` listens, and at the start of each
//! tick lists the pages whose values moved since the last tick. A mod then reads again only those pages.

use crate::query::SimGrid;
use crate::wire::wire_struct;
use crate::{CellRect, CellXZ};

/// The side of one page of [`GridPagesChangedEvent`], in cells.
pub const GRID_PAGE_SIDE: u32 = 16;

/// The most pages one [`GridPagesChangedEvent`] lists; more changed pages come in further events of the same tick,
/// with the same revision.
pub const MAX_GRID_PAGES: usize = 4096;

/// One page of one map.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct GridPage {
    pub kind: SimGrid,
    /// Row by row from the north-west corner: `(z / 16) * pages_across + x / 16`, where `pages_across` is the city's
    /// width in cells divided by [`GRID_PAGE_SIDE`], rounded up.
    pub page: u32,
}

wire_struct!(GridPage { kind, page });

/// The pages of the watched maps that changed since the last tick (hook 79), sorted by map then page, at most
/// [`MAX_GRID_PAGES`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct GridPagesChangedEvent {
    /// Moves on every tick that has changed pages; the events of one tick share it.
    pub revision: u64,
    pub pages: Vec<GridPage>,
}

wire_struct!(GridPagesChangedEvent { revision, pages });

/// The page that holds `cell` in a city of `cells` (x, z); `None` outside the city.
#[must_use]
pub fn grid_page_of(cell: CellXZ, cells: (u32, u32)) -> Option<u32> {
    let (x, z) = (u32::try_from(cell.x).ok()?, u32::try_from(cell.z).ok()?);
    if x >= cells.0 || z >= cells.1 {
        return None;
    }
    Some((z / GRID_PAGE_SIDE) * cells.0.div_ceil(GRID_PAGE_SIDE) + x / GRID_PAGE_SIDE)
}

/// The cells of `page` in a city of `cells` (x, z), clipped to the city: what to ask [`crate::Query::GridRect`] for.
/// `None` for a page past the city.
#[must_use]
pub fn grid_page_rect(page: u32, cells: (u32, u32)) -> Option<CellRect> {
    let across = cells.0.div_ceil(GRID_PAGE_SIDE);
    if across == 0 || page / across >= cells.1.div_ceil(GRID_PAGE_SIDE) {
        return None;
    }
    let (x, z) = ((page % across) * GRID_PAGE_SIDE, (page / across) * GRID_PAGE_SIDE);
    let corner = |cell: u32| i32::try_from(cell).unwrap_or(i32::MAX);
    Some(CellRect {
        x0: corner(x),
        z0: corner(z),
        x1: corner((x + GRID_PAGE_SIDE).min(cells.0) - 1),
        z1: corner((z + GRID_PAGE_SIDE).min(cells.1) - 1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::Developer;
    use crate::wire::{from_bytes, to_bytes};

    /// Behaviour: the event encodes to exactly these bytes: the revision, then the page list (count, then each page's
    /// map, as `Query::Grid` names it, and number). Why: the layout is frozen for 1.x once it ships.
    #[test]
    fn grid_pages_changed_golden_bytes() {
        let event = GridPagesChangedEvent {
            revision: 3,
            pages: vec![
                GridPage { kind: SimGrid::Power, page: 5 },
                GridPage { kind: SimGrid::Population(Developer::Agriculture), page: 0x0102 },
            ],
        };
        let golden = [
            3, 0, 0, 0, 0, 0, 0, 0, // revision
            2, 0, 0, 0, // two pages
            8, 5, 0, 0, 0, // Power, page 5
            31, 8, 2, 1, 0, 0, // Population(Agriculture), page 0x102
        ];
        assert_eq!(to_bytes(&event), golden);
        assert_eq!(from_bytes::<GridPagesChangedEvent>(&golden), Ok(event));
    }

    /// Behaviour: a 40×20 city has 3×2 pages; a cell's page and the page's rectangle agree, the east and south pages
    /// are clipped, and nothing lies past the city.
    #[test]
    fn pages_number_the_city_row_by_row() {
        let cells = (40, 20);
        assert_eq!(grid_page_of(CellXZ { x: 0, z: 0 }, cells), Some(0));
        assert_eq!(grid_page_of(CellXZ { x: 39, z: 0 }, cells), Some(2));
        assert_eq!(grid_page_of(CellXZ { x: 17, z: 19 }, cells), Some(4));
        assert_eq!(grid_page_of(CellXZ { x: 40, z: 0 }, cells), None);
        assert_eq!(grid_page_of(CellXZ { x: -1, z: 0 }, cells), None);
        assert_eq!(grid_page_rect(4, cells), Some(CellRect { x0: 16, z0: 16, x1: 31, z1: 19 }));
        assert_eq!(grid_page_rect(2, cells), Some(CellRect { x0: 32, z0: 0, x1: 39, z1: 15 }));
        assert_eq!(grid_page_rect(6, cells), None);
        assert_eq!(grid_page_rect(0, (0, 0)), None);
    }
}
