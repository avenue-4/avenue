//! The city's ground as a mod with the `sim-read` capability sees it (what is on each cell: networks, zone, water,
//! a lot) and the kinds a build command names: the network a [`crate::NetworkCommand::Drag`] lays and the zone a
//! [`crate::LotCommand::PlaceZoneCells`] paints.
//!
//! This exists only in Avenue (no original function matches this layer): the original has no mod API. The host
//! reads each cell through the interfaces the game's own tools use and builds through the game's own network and
//! zoning code, so a mod never touches the city's objects. Every bound below is a host safety bound, not a constant
//! of the original.

use crate::types::{CellRect, CellXZ};

/// The most cells one [`CellGrid`] carries: a whole 256×256-cell city. A read past it answers nothing and a decode
/// past it fails before anything is allocated.
pub const GRID_CELLS: usize = 256 * 256;
/// The most cells one [`crate::LotCommand::PlaceZoneCells`] names; the host drops a longer list.
pub const MAX_ZONE_CELLS: usize = 4096;
/// The longest name [`crate::SimView::plugin_file_loaded`] takes, in bytes.
pub const MAX_PLUGIN_NAME_BYTES: usize = 128;

/// A transport or utility network, in the order the game lists them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum NetworkKind {
    Road,
    Rail,
    Highway,
    Street,
    Pipe,
    PowerLine,
    Avenue,
    Subway,
    LightRail,
    Monorail,
    OneWayRoad,
    DirtRoad,
    GroundHighway,
}

impl NetworkKind {
    /// Every network, in wire-tag order.
    pub const ALL: [NetworkKind; 13] = [
        NetworkKind::Road,
        NetworkKind::Rail,
        NetworkKind::Highway,
        NetworkKind::Street,
        NetworkKind::Pipe,
        NetworkKind::PowerLine,
        NetworkKind::Avenue,
        NetworkKind::Subway,
        NetworkKind::LightRail,
        NetworkKind::Monorail,
        NetworkKind::OneWayRoad,
        NetworkKind::DirtRoad,
        NetworkKind::GroundHighway,
    ];

    /// The network's position in [`NetworkKind::ALL`].
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// The network at a position of [`NetworkKind::ALL`].
    #[must_use]
    pub fn from_index(index: u8) -> Option<NetworkKind> {
        NetworkKind::ALL.get(usize::from(index)).copied()
    }

    /// Whether [`crate::NetworkCommand::Drag`] may lay it: the surface transport networks a player drags.
    #[must_use]
    pub const fn is_draggable(self) -> bool {
        matches!(
            self,
            NetworkKind::Road
                | NetworkKind::Rail
                | NetworkKind::Highway
                | NetworkKind::Street
                | NetworkKind::Avenue
                | NetworkKind::OneWayRoad
        )
    }

    /// Whether the network runs below the ground (it does not stand in the way of a zone or a road).
    #[must_use]
    pub const fn is_underground(self) -> bool {
        matches!(self, NetworkKind::Pipe | NetworkKind::Subway)
    }

    /// The name shown to the player.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            NetworkKind::Road => "Road",
            NetworkKind::Rail => "Rail",
            NetworkKind::Highway => "Highway",
            NetworkKind::Street => "Street",
            NetworkKind::Pipe => "Pipe",
            NetworkKind::PowerLine => "Power Line",
            NetworkKind::Avenue => "Avenue",
            NetworkKind::Subway => "Subway",
            NetworkKind::LightRail => "Light Rail",
            NetworkKind::Monorail => "Monorail",
            NetworkKind::OneWayRoad => "One-Way Road",
            NetworkKind::DirtRoad => "Dirt Road",
            NetworkKind::GroundHighway => "Ground Highway",
        }
    }
}

/// The networks on one cell: one bit per [`NetworkKind`], at its index.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct NetworkSet(u16);

impl NetworkSet {
    /// The bits a set may hold.
    const MASK: u16 = (1 << NetworkKind::ALL.len()) - 1;
    /// The bits of the networks that run below the ground.
    const UNDERGROUND: u16 = 1 << NetworkKind::Pipe as u16 | 1 << NetworkKind::Subway as u16;

    /// No network.
    pub const EMPTY: NetworkSet = NetworkSet(0);

    /// A set from its bits; bits past the last network are dropped.
    #[must_use]
    pub const fn from_bits(bits: u16) -> NetworkSet {
        NetworkSet(bits & NetworkSet::MASK)
    }

    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub const fn contains(self, kind: NetworkKind) -> bool {
        self.0 >> kind as u16 & 1 != 0
    }

    /// The set with `kind` added.
    #[must_use]
    pub const fn with(self, kind: NetworkKind) -> NetworkSet {
        NetworkSet(self.0 | 1 << kind as u16)
    }

    /// The networks of the set that stand on the ground.
    #[must_use]
    pub const fn surface(self) -> NetworkSet {
        NetworkSet(self.0 & !NetworkSet::UNDERGROUND)
    }

    /// The networks of the set, in [`NetworkKind::ALL`] order.
    pub fn iter(self) -> impl Iterator<Item = NetworkKind> {
        NetworkKind::ALL.into_iter().filter(move |kind| self.contains(*kind))
    }
}

/// A zone, in the order the game lists them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum ZoneKind {
    /// No zone; as the zone of a [`crate::LotCommand::PlaceZoneCells`], it removes the zone.
    #[default]
    None,
    ResidentialLow,
    ResidentialMedium,
    ResidentialHigh,
    CommercialLow,
    CommercialMedium,
    CommercialHigh,
    Agriculture,
    IndustrialMedium,
    IndustrialHigh,
    Military,
    Airport,
    Seaport,
    Spaceport,
    Landfill,
    /// The ground of a building the player placed directly.
    Plopped,
}

impl ZoneKind {
    /// Every zone, in wire-tag order.
    pub const ALL: [ZoneKind; 16] = [
        ZoneKind::None,
        ZoneKind::ResidentialLow,
        ZoneKind::ResidentialMedium,
        ZoneKind::ResidentialHigh,
        ZoneKind::CommercialLow,
        ZoneKind::CommercialMedium,
        ZoneKind::CommercialHigh,
        ZoneKind::Agriculture,
        ZoneKind::IndustrialMedium,
        ZoneKind::IndustrialHigh,
        ZoneKind::Military,
        ZoneKind::Airport,
        ZoneKind::Seaport,
        ZoneKind::Spaceport,
        ZoneKind::Landfill,
        ZoneKind::Plopped,
    ];

    /// The zone's position in [`ZoneKind::ALL`].
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// The zone at a position of [`ZoneKind::ALL`].
    #[must_use]
    pub fn from_index(index: u8) -> Option<ZoneKind> {
        ZoneKind::ALL.get(usize::from(index)).copied()
    }

    /// Whether [`crate::LotCommand::PlaceZoneCells`] may paint it: no zone (a dezone) and the residential, commercial
    /// and industrial zones of the zoning menus.
    #[must_use]
    pub const fn is_placeable(self) -> bool {
        (self as u8) <= ZoneKind::IndustrialHigh as u8
    }

    /// The name shown to the player.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ZoneKind::None => "No Zone",
            ZoneKind::ResidentialLow => "Low Residential",
            ZoneKind::ResidentialMedium => "Medium Residential",
            ZoneKind::ResidentialHigh => "High Residential",
            ZoneKind::CommercialLow => "Low Commercial",
            ZoneKind::CommercialMedium => "Medium Commercial",
            ZoneKind::CommercialHigh => "High Commercial",
            ZoneKind::Agriculture => "Agriculture",
            ZoneKind::IndustrialMedium => "Medium Industrial",
            ZoneKind::IndustrialHigh => "High Industrial",
            ZoneKind::Military => "Military",
            ZoneKind::Airport => "Airport",
            ZoneKind::Seaport => "Seaport",
            ZoneKind::Spaceport => "Spaceport",
            ZoneKind::Landfill => "Landfill",
            ZoneKind::Plopped => "Plopped",
        }
    }
}

/// What is on one cell of the city.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct CellInfo {
    /// Every network with a piece on the cell.
    pub networks: NetworkSet,
    pub zone: ZoneKind,
    /// The cell is under water.
    pub is_water: bool,
    /// A lot (a zoned parcel or a placed building's ground) covers the cell.
    pub is_occupied_lot: bool,
}

impl CellInfo {
    /// Whether a network stands on the cell's ground (pipes and subways below it do not count).
    #[must_use]
    pub const fn has_network(&self) -> bool {
        !self.networks.surface().is_empty()
    }

    /// The first network on the cell's ground, in [`NetworkKind::ALL`] order.
    #[must_use]
    pub fn network_kind(&self) -> Option<NetworkKind> {
        self.networks.surface().iter().next()
    }

    /// Whether nothing is on the cell: dry ground with no surface network, no zone and no lot.
    #[must_use]
    pub const fn is_free(&self) -> bool {
        !self.has_network() && !self.is_water && !self.is_occupied_lot && matches!(self.zone, ZoneKind::None)
    }
}

/// A rectangle of the city's cells, rows of `width` cells from the corner `origin` (index `z * width + x`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CellGrid {
    origin: CellXZ,
    width: u32,
    height: u32,
    cells: Vec<CellInfo>,
}

/// The cells of a `width × height` rectangle, `None` past [`GRID_CELLS`].
pub(crate) fn cell_count(width: u32, height: u32) -> Option<usize> {
    let cells = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?;
    (cells <= GRID_CELLS).then_some(cells)
}

impl CellGrid {
    /// A grid whose cells are exactly `width × height`; `None` when they are not, or when they pass
    /// [`GRID_CELLS`].
    #[must_use]
    pub fn new(origin: CellXZ, width: u32, height: u32, cells: Vec<CellInfo>) -> Option<CellGrid> {
        (cell_count(width, height)? == cells.len()).then_some(CellGrid { origin, width, height, cells })
    }

    /// The part of `rect` (both corners inclusive) inside a city of `city` cells: `(origin, width, height)`, or
    /// `None` when the rectangle misses the city or is turned around. Hosts use it to size a read before they
    /// make it.
    #[must_use]
    pub fn clip(rect: CellRect, city: (u32, u32)) -> Option<(CellXZ, u32, u32)> {
        if rect.x1 < rect.x0 || rect.z1 < rect.z0 {
            return None;
        }
        let last_x = i32::try_from(city.0.checked_sub(1)?).unwrap_or(i32::MAX);
        let last_z = i32::try_from(city.1.checked_sub(1)?).unwrap_or(i32::MAX);
        let (x0, z0) = (rect.x0.max(0), rect.z0.max(0));
        let (x1, z1) = (rect.x1.min(last_x), rect.z1.min(last_z));
        if x1 < x0 || z1 < z0 {
            return None;
        }
        Some((CellXZ { x: x0, z: z0 }, (x1 - x0).cast_unsigned() + 1, (z1 - z0).cast_unsigned() + 1))
    }

    /// The city cell of the grid's first cell.
    #[must_use]
    pub fn origin(&self) -> CellXZ {
        self.origin
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The city cells the grid covers, both corners inclusive; `None` for an empty grid.
    #[must_use]
    pub fn rect(&self) -> Option<CellRect> {
        let w = i32::try_from(self.width.checked_sub(1)?).ok()?;
        let h = i32::try_from(self.height.checked_sub(1)?).ok()?;
        Some(CellRect {
            x0: self.origin.x,
            z0: self.origin.z,
            x1: self.origin.x.checked_add(w)?,
            z1: self.origin.z.checked_add(h)?,
        })
    }

    /// The cells, row by row.
    #[must_use]
    pub fn cells(&self) -> &[CellInfo] {
        &self.cells
    }

    /// What is on a city cell; `None` outside the grid.
    #[must_use]
    pub fn get(&self, cell: CellXZ) -> Option<CellInfo> {
        let x = u32::try_from(i64::from(cell.x) - i64::from(self.origin.x)).ok()?;
        let z = u32::try_from(i64::from(cell.z) - i64::from(self.origin.z)).ok()?;
        if x >= self.width || z >= self.height {
            return None;
        }
        let index = usize::try_from(z).ok()? * usize::try_from(self.width).ok()? + usize::try_from(x).ok()?;
        self.cells.get(index).copied()
    }
}

/// Whether `cell` is inside a city of `city` cells.
#[must_use]
pub fn in_city(cell: CellXZ, city: (u32, u32)) -> bool {
    u32::try_from(cell.x).is_ok_and(|x| x < city.0) && u32::try_from(cell.z).is_ok_and(|z| z < city.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_keep_their_position_in_the_list() {
        for (index, kind) in NetworkKind::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(kind.index()), index);
            assert_eq!(NetworkKind::from_index(kind.index()), Some(kind));
        }
        for (index, zone) in ZoneKind::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(zone.index()), index);
            assert_eq!(ZoneKind::from_index(zone.index()), Some(zone));
        }
        assert_eq!(NetworkKind::from_index(13), None);
        assert_eq!(ZoneKind::from_index(16), None);
    }

    #[test]
    fn only_the_dragged_networks_and_the_menu_zones_can_be_built() {
        let draggable: Vec<_> = NetworkKind::ALL.into_iter().filter(|k| k.is_draggable()).collect();
        assert_eq!(
            draggable,
            [
                NetworkKind::Road,
                NetworkKind::Rail,
                NetworkKind::Highway,
                NetworkKind::Street,
                NetworkKind::Avenue,
                NetworkKind::OneWayRoad
            ]
        );
        assert!(ZoneKind::None.is_placeable() && ZoneKind::IndustrialHigh.is_placeable());
        assert!(!ZoneKind::Military.is_placeable() && !ZoneKind::Plopped.is_placeable());
    }

    #[test]
    fn a_network_set_holds_kinds_and_tells_the_surface_ones() {
        let set = NetworkSet::EMPTY.with(NetworkKind::Pipe).with(NetworkKind::Avenue);
        assert!(set.contains(NetworkKind::Pipe) && set.contains(NetworkKind::Avenue));
        assert!(!set.contains(NetworkKind::Road));
        assert_eq!(set.iter().collect::<Vec<_>>(), [NetworkKind::Pipe, NetworkKind::Avenue]);
        assert_eq!(set.surface().iter().collect::<Vec<_>>(), [NetworkKind::Avenue]);
        assert_eq!(NetworkSet::from_bits(u16::MAX).bits(), 0x1fff);
        let piped = CellInfo { networks: NetworkSet::EMPTY.with(NetworkKind::Subway), ..CellInfo::default() };
        assert!(!piped.has_network() && piped.is_free() && piped.network_kind().is_none());
        let road = CellInfo { networks: set, ..CellInfo::default() };
        assert!(road.has_network() && !road.is_free());
        assert_eq!(road.network_kind(), Some(NetworkKind::Avenue));
    }

    #[test]
    fn a_cell_grid_holds_exactly_its_cells_and_no_more_than_the_cap() {
        let origin = CellXZ { x: 3, z: 4 };
        assert!(CellGrid::new(origin, 2, 2, vec![CellInfo::default(); 4]).is_some());
        assert!(CellGrid::new(origin, 2, 2, vec![CellInfo::default(); 3]).is_none());
        assert!(CellGrid::new(origin, 256, 256, vec![CellInfo::default(); GRID_CELLS]).is_some());
        assert!(CellGrid::new(origin, 257, 256, vec![CellInfo::default(); 257 * 256]).is_none());
        assert!(CellGrid::new(origin, u32::MAX, u32::MAX, Vec::new()).is_none());
    }

    #[test]
    fn cells_are_read_by_their_city_coordinates() {
        let water = CellInfo { is_water: true, ..CellInfo::default() };
        let grid = CellGrid::new(CellXZ { x: 10, z: 20 }, 2, 2, vec![CellInfo::default(), water, water, water])
            .expect("four cells");
        assert_eq!(grid.get(CellXZ { x: 10, z: 20 }), Some(CellInfo::default()));
        assert_eq!(grid.get(CellXZ { x: 11, z: 20 }), Some(water));
        assert_eq!(grid.get(CellXZ { x: 9, z: 20 }), None);
        assert_eq!(grid.get(CellXZ { x: 12, z: 21 }), None);
        assert_eq!(grid.get(CellXZ { x: i32::MIN, z: i32::MAX }), None);
        assert_eq!(grid.rect(), Some(CellRect { x0: 10, z0: 20, x1: 11, z1: 21 }));
    }

    #[test]
    fn a_rectangle_is_clipped_to_the_city() {
        let rect = CellRect { x0: -5, z0: 2, x1: 9, z1: 300 };
        assert_eq!(CellGrid::clip(rect, (64, 64)), Some((CellXZ { x: 0, z: 2 }, 10, 62)));
        assert_eq!(CellGrid::clip(CellRect { x0: 3, z0: 0, x1: 2, z1: 0 }, (8, 8)), None);
        assert_eq!(CellGrid::clip(CellRect { x0: 0, z0: 0, x1: 2, z1: 2 }, (0, 8)), None);
        assert_eq!(CellGrid::clip(CellRect { x0: 900, z0: 0, x1: 950, z1: 2 }, (8, 8)), None);
        assert_eq!(CellGrid::clip(CellRect { x0: -9, z0: -9, x1: -1, z1: 4 }, (8, 8)), None);
        assert!(in_city(CellXZ { x: 7, z: 0 }, (8, 8)));
        assert!(!in_city(CellXZ { x: 8, z: 0 }, (8, 8)) && !in_city(CellXZ { x: 0, z: -1 }, (8, 8)));
    }
}
