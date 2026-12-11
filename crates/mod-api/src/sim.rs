//! The simulation a mod with the `sim-read` / `sim-write` capabilities sees and changes: the city's
//! maps, the tax rates, the department funding, the ordinances and the demand.
//!
//! Exists only in Avenue: the original game has no mod API. The host reads each value through the
//! same interfaces the game's own code uses for budget, ordinance, demand and grid simulation, and
//! every bound below is a host safety bound, not a rule of the original game.

use std::ops::RangeInclusive;

use crate::types::CellRect;

/// The tax rates a mod may set, in percent. The game's own window offers 0..=20 % (the taxes slider).
pub const TAX_RATE: RangeInclusive<f32> = 0.0..=20.0;
/// The department funding a mod may set, in percent of the full funding. The game's own window offers 0..=120 %.
pub const FUNDING_PCT: RangeInclusive<u32> = 0..=120;
/// The most bytes one [`GridData`] carries: a whole 256×256-cell city of `i16` at one cell per tract. A read past
/// it answers nothing and a decode past it fails before anything is allocated, so a guest cannot make the host
/// (or itself) hold more.
pub const GRID_BYTES: usize = 256 * 256 * 2;
/// The most bytes any grid carries: a whole city of `f32`, the widest value kind ([`GridValueKind::cap`]).
pub const MAX_GRID_BYTES: usize = 256 * 256 * 4;

/// The tax groups of [`crate::EconomyCommand::SetTaxRate`] and [`crate::SimView::tax_rate`], one per column of the taxes window.
pub const TAX_RESIDENTIAL: u32 = 0;
pub const TAX_COMMERCIAL: u32 = 1;
pub const TAX_INDUSTRIAL: u32 = 2;

/// One of the city's maps, as the data views show them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridMap {
    /// Total land value map (u8 values).
    LandValue,
    /// Crime grid (u8 values).
    Crime,
    /// Air pollution grid (i16 values).
    AirPollution,
    /// Water pollution grid (i16 values).
    WaterPollution,
    /// Garbage pollution grid (i16 values).
    GarbagePollution,
    /// Radiation pollution grid (i16 values).
    RadiationPollution,
    /// Traffic congestion map (u8 values).
    Traffic,
    /// Flammability grid (u8 values).
    Flammability,
    /// Powered grid (u8 values).
    Power,
    /// Watered grid (u8 values).
    Water,
    /// Fire protection grid (u8 values).
    FireCoverage,
    /// Police power grid (u8 values).
    PoliceCoverage,
}

impl GridMap {
    /// Every map, in wire-tag order.
    pub const ALL: [GridMap; 12] = [
        GridMap::LandValue,
        GridMap::Crime,
        GridMap::AirPollution,
        GridMap::WaterPollution,
        GridMap::GarbagePollution,
        GridMap::RadiationPollution,
        GridMap::Traffic,
        GridMap::Flammability,
        GridMap::Power,
        GridMap::Water,
        GridMap::FireCoverage,
        GridMap::PoliceCoverage,
    ];
}

/// The type of one tract's value in a [`GridData`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GridValueKind {
    U8,
    I8,
    I16,
    U16,
    /// Floating point values; read them with [`GridData::get_f32`].
    F32,
}

impl GridValueKind {
    /// The bytes one tract takes.
    #[must_use]
    pub const fn size(self) -> usize {
        match self {
            GridValueKind::U8 | GridValueKind::I8 => 1,
            GridValueKind::I16 | GridValueKind::U16 => 2,
            GridValueKind::F32 => 4,
        }
    }

    /// The most bytes a grid of this kind carries.
    #[must_use]
    pub const fn cap(self) -> usize {
        match self {
            GridValueKind::F32 => MAX_GRID_BYTES,
            _ => GRID_BYTES,
        }
    }
}

/// A rectangle of one map, one value per tract, rows of `width` tracts from the north-west corner (index
/// `z * width + x`), each value little-endian. `tract_shift` is the map's: a tract covers `1 << tract_shift` cells
/// per side.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct GridData {
    width: u32,
    height: u32,
    tract_shift: u8,
    kind: GridValueKind,
    bytes: Vec<u8>,
}

/// The bytes `width × height` tracts of `kind` take, `None` past the kind's cap.
fn grid_len(width: u32, height: u32, kind: GridValueKind) -> Option<usize> {
    let cells = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    cells.checked_mul(kind.size()).filter(|len| *len <= kind.cap())
}

impl GridData {
    /// A grid whose bytes are exactly `width × height` values of `kind`; `None` when they are not, or when they
    /// pass [`GRID_BYTES`].
    #[must_use]
    pub fn new(width: u32, height: u32, tract_shift: u8, kind: GridValueKind, bytes: Vec<u8>) -> Option<GridData> {
        (grid_len(width, height, kind)? == bytes.len()).then_some(GridData { width, height, tract_shift, kind, bytes })
    }

    /// The tracts of the map `rect` covers (cells, both corners inclusive) when a tract covers `1 << tract_shift`
    /// cells and the map has `tracts` tracts per side: `(x0, z0, width, height)`, or `None` when the rectangle
    /// misses the map or is turned around. Hosts use it to size a read before they make it.
    #[must_use]
    pub fn tracts_of(rect: CellRect, tract_shift: u8, tracts: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        if rect.x1 < rect.x0 || rect.z1 < rect.z0 || rect.x1 < 0 || rect.z1 < 0 || tract_shift > 16 {
            return None;
        }
        let tract = |cell: i32| u32::try_from(cell.max(0)).unwrap_or(0) >> tract_shift;
        let (x0, z0) = (tract(rect.x0), tract(rect.z0));
        let x1 = tract(rect.x1).min(tracts.0.checked_sub(1)?);
        let z1 = tract(rect.z1).min(tracts.1.checked_sub(1)?);
        (x0 <= x1 && z0 <= z1).then(|| (x0, z0, x1 - x0 + 1, z1 - z0 + 1))
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[must_use]
    pub fn tract_shift(&self) -> u8 {
        self.tract_shift
    }

    #[must_use]
    pub fn kind(&self) -> GridValueKind {
        self.kind
    }

    /// The raw values, little-endian.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The value of the tract `(x, z)` of any kind, as a float; `None` outside the rectangle.
    #[must_use]
    pub fn get_f32(&self, x: u32, z: u32) -> Option<f32> {
        let bytes = self.value_bytes(x, z)?;
        Some(match self.kind {
            GridValueKind::U8 => f32::from(bytes[0]),
            GridValueKind::I8 => f32::from(bytes[0].cast_signed()),
            GridValueKind::I16 => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])),
            GridValueKind::U16 => f32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
            GridValueKind::F32 => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        })
    }

    /// The bytes of the tract `(x, z)`; `None` outside the rectangle.
    fn value_bytes(&self, x: u32, z: u32) -> Option<&[u8]> {
        if x >= self.width || z >= self.height {
            return None;
        }
        let index = (usize::try_from(z).ok()? * usize::try_from(self.width).ok()? + usize::try_from(x).ok()?)
            * self.kind.size();
        self.bytes.get(index..index + self.kind.size())
    }

    /// The value of the tract `(x, z)` of the rectangle, widened; `None` outside it and for an `F32` grid.
    #[must_use]
    pub fn get(&self, x: u32, z: u32) -> Option<i32> {
        let bytes = self.value_bytes(x, z)?;
        Some(match self.kind {
            GridValueKind::F32 => return None,
            GridValueKind::U16 => i32::from(u16::from_le_bytes([bytes[0], bytes[1]])),
            GridValueKind::U8 => i32::from(bytes[0]),
            GridValueKind::I8 => i32::from(bytes[0].cast_signed()),
            GridValueKind::I16 => i32::from(i16::from_le_bytes([bytes[0], bytes[1]])),
        })
    }
}

/// The tax rate a command asks for, as the host applies it: `None` when it is not a number, otherwise pulled into
/// [`TAX_RATE`].
#[must_use]
pub fn clamp_tax_rate(rate: f32) -> Option<f32> {
    rate.is_finite().then(|| rate.clamp(*TAX_RATE.start(), *TAX_RATE.end()))
}

/// The funding a command asks for, pulled into [`FUNDING_PCT`].
#[must_use]
pub fn clamp_funding(pct: u32) -> u32 {
    pct.min(*FUNDING_PCT.end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_holds_exactly_its_values_and_no_more_than_the_cap() {
        assert!(GridData::new(2, 2, 0, GridValueKind::I16, vec![0; 8]).is_some());
        assert!(GridData::new(2, 2, 0, GridValueKind::I16, vec![0; 7]).is_none());
        assert!(GridData::new(256, 256, 0, GridValueKind::I16, vec![0; GRID_BYTES]).is_some());
        assert!(GridData::new(257, 256, 0, GridValueKind::I16, vec![0; 257 * 256 * 2]).is_none());
        assert!(GridData::new(u32::MAX, u32::MAX, 0, GridValueKind::U8, Vec::new()).is_none());
    }

    #[test]
    fn values_read_back_widened() {
        let grid = GridData::new(2, 1, 1, GridValueKind::I16, vec![0xff, 0xff, 0x34, 0x12]).unwrap();
        assert_eq!(grid.get(0, 0), Some(-1));
        assert_eq!(grid.get(1, 0), Some(0x1234));
        assert_eq!(grid.get(2, 0), None);
        let grid = GridData::new(1, 1, 0, GridValueKind::I8, vec![0x80]).unwrap();
        assert_eq!(grid.get(0, 0), Some(-128));
    }

    #[test]
    fn a_rectangle_maps_to_the_tracts_it_covers_inside_the_map() {
        let rect = CellRect { x0: -5, z0: 2, x1: 9, z1: 3 };
        assert_eq!(GridData::tracts_of(rect, 1, (64, 64)), Some((0, 1, 5, 1)));
        let rect = CellRect { x0: 100, z0: 100, x1: 1000, z1: 1000 };
        assert_eq!(GridData::tracts_of(rect, 2, (64, 64)), Some((25, 25, 39, 39)));
        assert_eq!(GridData::tracts_of(CellRect { x0: 3, z0: 0, x1: 2, z1: 0 }, 0, (8, 8)), None);
        assert_eq!(GridData::tracts_of(CellRect { x0: 0, z0: 0, x1: 2, z1: 2 }, 0, (0, 8)), None);
        assert_eq!(GridData::tracts_of(CellRect { x0: 900, z0: 0, x1: 950, z1: 2 }, 0, (8, 8)), None);
    }

    #[test]
    fn rates_and_funding_are_pulled_into_their_ranges() {
        assert_eq!(clamp_tax_rate(f32::NAN), None);
        assert_eq!(clamp_tax_rate(f32::INFINITY), None);
        assert_eq!(clamp_tax_rate(-3.0), Some(0.0));
        assert_eq!(clamp_tax_rate(99.0), Some(20.0));
        assert_eq!(clamp_tax_rate(9.5), Some(9.5));
        assert_eq!(clamp_funding(500), 120);
        assert_eq!(clamp_funding(80), 80);
    }
}
