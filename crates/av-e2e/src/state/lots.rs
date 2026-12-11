//! Lots, zones, population and demand: LotManager (LotManager), LotInterface (LotImpl),
//! ZoneManagerInterface (ZoneManager), ResidentialSimulatorInterface and DemandSimulatorInterface.
//!
//! This replaces the dump-text readers of `read.rs` (`Game::lots`, `zones`, `zone`, `population`):
//! the same game calls the dump makes (avenue::city_dump `lot`, `zone` grid and `population`
//! records), called directly.

use std::collections::BTreeMap;

use av_iface::LotInterface;

use super::{City, R, Zone};
use crate::read::Area;
use crate::{leaf_diff, snapshot};

/// The lot's development state, from `l.get_state()`. Known values when set: 1 cleared, 2 under construction, 3 occupied (the livable state), 4 abandoned, 6 being demolished. Capacity is available in states 2 and 3; states 2, 3, 4 and 6 are demolishable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LotState(pub u32);

impl LotState {
    /// 1: cleared.
    pub const CLEARED: LotState = LotState(1);
    /// 2: under construction.
    pub const UNDER_CONSTRUCTION: LotState = LotState(2);
    /// 3: occupied, the livable state.
    pub const OCCUPIED: LotState = LotState(3);
    /// 4: abandoned.
    pub const ABANDONED: LotState = LotState(4);
    /// 6: being demolished.
    pub const DEMOLISHING: LotState = LotState(6);
}

/// The building condition, from `l.get_condition()`. Values 0, 1 and 6 are the ones seen being set; their names are not known yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LotCondition(pub u32);

/// A demand in the demand simulator, identified by its id within the demand map. Ids match the DEMANDS table in scenarios/lua/play.lua.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DemandKind {
    /// 0x1010 residential low wealth (R$).
    ResLow,
    /// 0x1020 residential medium wealth (R$$).
    ResMedium,
    /// 0x1030 residential high wealth (R$$$).
    ResHigh,
    /// 0x3110 commercial services low (Cs$).
    ComServiceLow,
    /// 0x3120 commercial services medium (Cs$$).
    ComServiceMedium,
    /// 0x3130 commercial services high (Cs$$$).
    ComServiceHigh,
    /// 0x3320 commercial office medium (Co$$).
    ComOfficeMedium,
    /// 0x3330 commercial office high (Co$$$).
    ComOfficeHigh,
    /// 0x4100 industrial: agriculture (I-R).
    IndAgriculture,
    /// 0x4200 industrial: dirty (I-D).
    IndDirty,
    /// 0x4300 industrial: manufacturing (I-M).
    IndManufacturing,
    /// 0x4400 industrial: high tech (I-HT).
    IndHighTech,
}

impl DemandKind {
    pub const ALL: [DemandKind; 12] = [
        DemandKind::ResLow,
        DemandKind::ResMedium,
        DemandKind::ResHigh,
        DemandKind::ComServiceLow,
        DemandKind::ComServiceMedium,
        DemandKind::ComServiceHigh,
        DemandKind::ComOfficeMedium,
        DemandKind::ComOfficeHigh,
        DemandKind::IndAgriculture,
        DemandKind::IndDirty,
        DemandKind::IndManufacturing,
        DemandKind::IndHighTech,
    ];

    /// The id in the demand map.
    pub fn id(self) -> u32 {
        match self {
            DemandKind::ResLow => 0x1010,
            DemandKind::ResMedium => 0x1020,
            DemandKind::ResHigh => 0x1030,
            DemandKind::ComServiceLow => 0x3110,
            DemandKind::ComServiceMedium => 0x3120,
            DemandKind::ComServiceHigh => 0x3130,
            DemandKind::ComOfficeMedium => 0x3320,
            DemandKind::ComOfficeHigh => 0x3330,
            DemandKind::IndAgriculture => 0x4100,
            DemandKind::IndDirty => 0x4200,
            DemandKind::IndManufacturing => 0x4300,
            DemandKind::IndHighTech => 0x4400,
        }
    }
}

/// The demand group is added to a [`DemandKind`] id to form the map key (`group + id`). Tax and daily-simulation demands use ids such as 0x2_1010 and 0x2_1020 (see `TAX_BLOCKS` and `DAILY_DEMANDS`).
pub const TAX_DEMAND_GROUP: u32 = 0x2_0000;

leaf_diff!(LotState, LotCondition, DemandKind);

/// The building of a lot (BuildingOccupantInterface).
#[derive(Clone, Debug, PartialEq)]
pub struct BuildingInfo {
    /// The building type, i.e. the lot configuration or building exemplar id.
    pub building_type: i32,
    /// The building's age.
    pub age: i32,
    /// Completion, on a 0..1 or 0..100 scale as the game stores it.
    pub completion: f32,
}

/// One lot (the dump's `lot` record plus what is cheap to read).
#[derive(Clone, Debug, PartialEq)]
pub struct LotInfo {
    /// The lot's anchor cell (x), as reported by its location; not the min corner of a rotated lot.
    pub x: i32,
    pub z: i32,
    /// Unrotated lot size, in cells.
    pub w: i32,
    pub d: i32,
    /// The cells the lot covers after its facing is applied, as inclusive `(x1, z1, x2, z2)`.
    pub rect: (i32, i32, i32, i32),
    /// The id of the lot's configuration, or 0 when there is none.
    pub config: u32,
    /// The lot's zone type.
    pub zone: Zone,
    /// The lot's state.
    pub state: LotState,
    /// The lot's building condition.
    pub condition: LotCondition,
    /// Whether the lot is historical.
    pub historical: bool,
    /// Whether the lot has power.
    pub has_power: bool,
    /// Total population of the lot, summed over every developer type.
    pub population: u32,
    /// The lot's building, when it has one.
    pub building: Option<BuildingInfo>,
}

snapshot! {
    /// Lots, zones, population and demand of the city.
    pub struct LotsState {
        /// Lot count reported by the lot manager.
        pub lot_count: i32,
        /// Lots per zone type.
        pub lots_by_zone: BTreeMap<Zone, u32>,
        /// Lots per state.
        pub lots_by_state: BTreeMap<LotState, u32>,
        /// Number of lots that have a building.
        pub building_count: u32,
        /// Sum of the lots' populations.
        pub lot_population: u64,
        /// Residential population, as reported by the residential simulator.
        pub population: i64,
        /// Sum of each residential population grid: low, medium and high wealth.
        pub residential_by_wealth: Vec<u64>,
        /// Zone count per zone type, non-zero entries only.
        pub zone_counts: BTreeMap<Zone, u32>,
        /// Abandoned tile count.
        pub abandoned_tiles: i32,
        /// Undeveloped tile count.
        pub undeveloped_tiles: i32,
        /// Active value of each demand.
        pub demand: BTreeMap<DemandKind, f32>,
    }
}

impl City {
    /// The city's size in cells.
    fn lot_city_size(&self) -> R<(i32, i32)> {
        let c = self.raw()?;
        Ok((c.cell_count_x(), c.cell_count_z()))
    }

    fn lot_info(l: &dyn LotInterface) -> LotInfo {
        let (mut x, mut z) = (0, 0);
        l.get_location(&mut x, &mut z);
        let (mut sx, mut sz) = (0u8, 0u8);
        l.get_size(&mut sx, &mut sz);
        let mut r = av_iface::GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        l.get_bounding_rect(&mut r);
        let population = l.get_populations().iter().flat_map(|m| m.values()).map(|&v| v as u32).sum();
        let building = l.get_building().map(|b| BuildingInfo {
            building_type: b.get_building_type(),
            age: b.get_building_age(),
            completion: b.get_completion_percent().0,
        });
        LotInfo {
            x,
            z,
            w: sx as i32,
            d: sz as i32,
            rect: (r.x1, r.y1, r.x2, r.y2),
            config: l.get_lot_configuration().map(|c| c.get_id() as u32).unwrap_or(0),
            zone: Zone::from_raw(l.get_zone_type()),
            state: LotState(l.get_state().0),
            condition: LotCondition(l.get_condition().0),
            historical: l.is_historical(),
            has_power: l.get_has_power(),
            population,
            building,
        }
    }

    /// Lots whose rectangle touches `area`, sorted by (z, x), one entry per location. Each is read for its location, size, zone, state, condition, historical flag, population and building.
    pub fn lots_in(&self, area: Area) -> R<Vec<LotInfo>> {
        let lm = self.get("lot manager", |c| c.get_lot_manager())?;
        let (cx, cz) = self.lot_city_size()?;
        let (x1, z1, x2, z2) = (area.x1.max(0), area.z1.max(0), area.x2.min(cx - 1), area.z2.min(cz - 1));
        let mut raw = Vec::new();
        if x1 <= x2 && z1 <= z2 {
            lm.get_lots_in_cell_rect(&mut raw, x1, z1, x2, z2, false);
        }
        let mut out: Vec<LotInfo> = raw.iter().map(|l| Self::lot_info(&**l)).collect();
        out.sort_by_key(|l| (l.z, l.x));
        out.dedup_by_key(|l| (l.z, l.x));
        Ok(out)
    }

    /// The first cell covered by two distinct lot objects, with how many lots cover it. Each lot is counted once by identity, marking the cells from its location and size. None when every cell has at most one lot; this is the invariant `Game::check_state` asserts.
    pub fn overlapping_lot_cell(&self) -> R<Option<(i32, i32, u32)>> {
        let lm = self.get("lot manager", |c| c.get_lot_manager())?;
        let (cx, cz) = self.lot_city_size()?;
        let mut raw = Vec::new();
        lm.get_lots_in_cell_rect(&mut raw, 0, 0, cx - 1, cz - 1, false);
        let mut seen = std::collections::HashSet::new();
        let mut cover: BTreeMap<(i32, i32), u32> = BTreeMap::new();
        for l in &raw {
            if !seen.insert(std::rc::Rc::as_ptr(l) as *const () as usize) {
                continue;
            }
            // The lot's cells after applying its facing; the size is the unrotated width and depth. Inclusive.
            let mut r = av_iface::GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            l.get_bounding_rect(&mut r);
            for z in r.y1..=r.y2 {
                for x in r.x1..=r.x2 {
                    *cover.entry((x, z)).or_insert(0) += 1;
                }
            }
        }
        Ok(cover.into_iter().find(|(_, n)| *n > 1).map(|((x, z), n)| (x, z, n)))
    }

    /// Every lot of the city, sorted by (z, x) (the dump's `lot` records).
    pub fn lots(&self) -> R<Vec<LotInfo>> {
        let (cx, cz) = self.lot_city_size()?;
        self.lots_in(Area::new(0, 0, cx - 1, cz - 1))
    }

    /// Number of lots, as reported by the lot manager.
    pub fn lot_count(&self) -> R<i32> {
        Ok(self.get("lot manager", |c| c.get_lot_manager())?.get_lot_count())
    }

    /// The zone type of one cell; errors outside the city.
    pub fn zone_at(&self, x: i32, z: i32) -> R<Zone> {
        let zm = self.get("zone manager", |c| c.get_zone_manager())?;
        let (cx, cz) = self.lot_city_size()?;
        if x < 0 || z < 0 || x >= cx || z >= cz {
            return Err(format!("cell {x},{z} is outside the {cx}x{cz} city"));
        }
        Ok(Zone::from_raw(zm.get_zone_type(x, z)))
    }

    /// The zoned cells of `area` (non-None only), clipped to the city.
    pub fn zones_in(&self, area: Area) -> R<BTreeMap<(i32, i32), Zone>> {
        let zm = self.get("zone manager", |c| c.get_zone_manager())?;
        let (cx, cz) = self.lot_city_size()?;
        let mut out = BTreeMap::new();
        for x in area.x1.max(0)..=area.x2.min(cx - 1) {
            for z in area.z1.max(0)..=area.z2.min(cz - 1) {
                let zone = Zone::from_raw(zm.get_zone_type(x, z));
                if zone != Zone::None {
                    out.insert((x, z), zone);
                }
            }
        }
        Ok(out)
    }

    /// Zone count for each zone type 1..15, non-zero only; index 0 is the unzoned count and is left out.
    pub fn zone_counts(&self) -> R<BTreeMap<Zone, u32>> {
        let zm = self.get("zone manager", |c| c.get_zone_manager())?;
        let mut out = BTreeMap::new();
        for i in 1..16 {
            let n = zm.get_zone_count(i);
            if n != 0 {
                out.insert(Zone::from_raw(i), n as u32);
            }
        }
        Ok(out)
    }

    /// Number of tiles the zone manager currently counts as abandoned.
    pub fn abandoned_tiles(&self) -> R<i32> {
        Ok(self.get("zone manager", |c| c.get_zone_manager())?.get_abandoned_tile_count())
    }

    /// Number of tiles the zone manager currently counts as undeveloped.
    pub fn undeveloped_tiles(&self) -> R<i32> {
        Ok(self.get("zone manager", |c| c.get_zone_manager())?.get_undeveloped_tile_count())
    }

    /// Population, read from the `population` record of the city dump.
    pub fn population(&self) -> R<i64> {
        Ok(self.get("residential simulator", |c| c.get_residential_simulator())?.get_population() as i64)
    }

    /// Residents per wealth level (low, medium, high): the sum of each of the three residential population grids (`respop1..3`) in the city dump.
    pub fn residential_by_wealth(&self) -> R<Vec<u64>> {
        let r = self.get("residential simulator", |c| c.get_residential_simulator())?;
        let (mut a, mut b, mut c) = (None, None, None);
        r.get_population_grids(&mut a, &mut b, &mut c);
        let mut out = Vec::new();
        for (i, g) in [a, b, c].into_iter().enumerate() {
            let g = g.ok_or_else(|| format!("no residential population grid {}", i + 1))?;
            let mut sum = 0u64;
            for x in 0..g.get_tract_count_x() {
                for z in 0..g.get_tract_count_z() {
                    sum += g.get_tract_value(x, z) as u64;
                }
            }
            out.push(sum);
        }
        Ok(out)
    }

    /// Active value of the demand of the given `kind`, looked up in the group-0 demand (id 0). This is the value the dump prints as `active=`.
    pub fn demand(&self, kind: DemandKind) -> R<f32> {
        let ds = self.get("demand simulator", |c| c.get_demand_simulator())?;
        let d = ds.get_demand(kind.id(), 0).ok_or_else(|| format!("no demand {:#06x} ({kind:?})", kind.id()))?;
        Ok(d.query_active_demand_value())
    }

    /// Tax modifier of the demand of the given `kind`, as set by the tax-history update. That update writes the modifier to the demands in [`TAX_DEMAND_GROUP`], not to the group-0 demand that [`Self::demand`] reads, so that demand's tax modifier stays at its initial value.
    pub fn demand_tax_modifier(&self, kind: DemandKind) -> R<f32> {
        let ds = self.get("demand simulator", |c| c.get_demand_simulator())?;
        let d = ds
            .get_demand(kind.id(), TAX_DEMAND_GROUP)
            .ok_or_else(|| format!("no demand {:#06x} in group {TAX_DEMAND_GROUP:#x} ({kind:?})", kind.id()))?;
        Ok(d.get_tax_modifier())
    }

    /// Every [`DemandKind`]'s active demand.
    pub fn demands(&self) -> R<BTreeMap<DemandKind, f32>> {
        DemandKind::ALL.iter().map(|&k| Ok((k, self.demand(k)?))).collect()
    }

    /// Lots, zones, population and demand of the city.
    pub fn lots_state(&self) -> R<LotsState> {
        let lots = self.lots()?;
        let mut lots_by_zone = BTreeMap::new();
        let mut lots_by_state = BTreeMap::new();
        let mut building_count = 0;
        let mut lot_population = 0u64;
        for l in &lots {
            *lots_by_zone.entry(l.zone).or_insert(0u32) += 1;
            *lots_by_state.entry(l.state).or_insert(0u32) += 1;
            building_count += l.building.is_some() as u32;
            lot_population += l.population as u64;
        }
        Ok(LotsState {
            lot_count: self.lot_count()?,
            lots_by_zone,
            lots_by_state,
            building_count,
            lot_population,
            population: self.population()?,
            residential_by_wealth: self.residential_by_wealth()?,
            zone_counts: self.zone_counts()?,
            abandoned_tiles: self.abandoned_tiles()?,
            undeveloped_tiles: self.undeveloped_tiles()?,
            demand: self.demands()?,
        })
    }
}
