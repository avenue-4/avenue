//! The typed reads: one [`Query`] names what is asked, one [`QueryReply`] carries the answer.
//!
//! A query's number is its first byte on the wire and what a wasm guest passes to the `view` and `view_into`
//! imports; the numbers 0..=18 are the plain `SimView` reads and these continue from [`FIRST_QUERY`]; they are
//! append-only, and the reply to a query carries the query's number. A world that cannot answer yet says
//! [`QueryReply::Unsupported`], so a mod must handle it.

use crate::ledger::LedgerLine;
use crate::rules::{Rule, RuleKind};
use crate::sim::{GridData, GridMap};
use crate::types::{BuildingTypeId, CellRect, CellXZ, Date, Edge, LotConfigId, Money, ObjRef, Tgi};
use crate::wire::{Wire, WireError, wire_enum, wire_struct, wire_tag};
use crate::world::{NetworkKind, NetworkSet, ZoneKind};

/// The most lots one [`QueryReply::Lots`] carries.
pub const MAX_LOTS: usize = 4096;
/// The most items of one list reply (occupants, resources, network tiles, lanes).
pub const MAX_ITEMS: usize = 16_384;
/// The most cities of one [`RegionInfo`].
pub const MAX_REGION_CITIES: usize = 1024;
/// The most bytes of the values of one [`PropertyValue`].
pub const MAX_PROPERTY_BYTES: usize = 4096;
/// The most terrain vertices per side of one [`HeightField`]: a whole 256-cell city.
pub const MAX_HEIGHT_SIDE: u32 = 257;

/// A kind of developer demand is computed for, by wealth ($ to $$$) and sector.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Developer {
    ResidentialLowWealth,
    ResidentialMediumWealth,
    ResidentialHighWealth,
    ServicesLowWealth,
    ServicesMediumWealth,
    ServicesHighWealth,
    OfficeMediumWealth,
    OfficeHighWealth,
    Agriculture,
    DirtyIndustry,
    ManufacturingIndustry,
    HighTechIndustry,
}

impl Developer {
    pub const ALL: [Developer; 12] = [
        Developer::ResidentialLowWealth,
        Developer::ResidentialMediumWealth,
        Developer::ResidentialHighWealth,
        Developer::ServicesLowWealth,
        Developer::ServicesMediumWealth,
        Developer::ServicesHighWealth,
        Developer::OfficeMediumWealth,
        Developer::OfficeHighWealth,
        Developer::Agriculture,
        Developer::DirtyIndustry,
        Developer::ManufacturingIndustry,
        Developer::HighTechIndustry,
    ];
}

/// Which simulation map [`Query::Grid`] reads. Not to be confused with [`crate::sim::GridValueKind`], the type of one
/// value inside the answer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SimGrid {
    LandValue,
    Crime,
    AirPollution,
    WaterPollution,
    Garbage,
    Radiation,
    TrafficCongestion,
    Flammability,
    Power,
    Water,
    FireCoverage,
    PoliceCoverage,
    TrafficVolume,
    Education,
    Health,
    MayorRating,
    Aura,
    Altitude,
    Zone,
    ParkEffect,
    LandmarkEffect,
    AverageAge,
    TripLength,
    CommercialTraffic,
    AirPollutingTraffic,
    IntrinsicLandValue,
    Slope,
    BodyOfWater,
    Moisture,
    MaxCapacity,
    Desirability(Developer),
    Population(Developer),
    Capacity(Developer),
}

impl SimGrid {
    /// The simulation map with the same values, for the first twelve kinds.
    #[must_use]
    pub const fn as_map(self) -> Option<GridMap> {
        Some(match self {
            SimGrid::LandValue => GridMap::LandValue,
            SimGrid::Crime => GridMap::Crime,
            SimGrid::AirPollution => GridMap::AirPollution,
            SimGrid::WaterPollution => GridMap::WaterPollution,
            SimGrid::Garbage => GridMap::GarbagePollution,
            SimGrid::Radiation => GridMap::RadiationPollution,
            SimGrid::TrafficCongestion => GridMap::Traffic,
            SimGrid::Flammability => GridMap::Flammability,
            SimGrid::Power => GridMap::Power,
            SimGrid::Water => GridMap::Water,
            SimGrid::FireCoverage => GridMap::FireCoverage,
            SimGrid::PoliceCoverage => GridMap::PoliceCoverage,
            _ => return None,
        })
    }
}

/// The kinds of things that occupy the city.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OccupantKind {
    Building,
    Prop,
    Flora,
    Network,
    Vehicle,
    Other,
}

/// A set of [`OccupantKind`]s, one bit each.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct OccupantKinds(u8);

impl OccupantKinds {
    pub const NONE: OccupantKinds = OccupantKinds(0);
    pub const ALL: OccupantKinds = OccupantKinds(0b11_1111);

    #[must_use]
    pub const fn with(self, kind: OccupantKind) -> OccupantKinds {
        OccupantKinds(self.0 | 1 << kind as u8)
    }

    #[must_use]
    pub const fn contains(self, kind: OccupantKind) -> bool {
        self.0 & 1 << kind as u8 != 0
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// A rectangle of terrain heights in metres: `width × height` vertices from the vertex `origin`, row by row.
#[derive(Clone, PartialEq, Debug)]
pub struct HeightField {
    pub origin: CellXZ,
    pub width: u32,
    pub height: u32,
    pub heights: Vec<f32>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct LotInfo {
    pub lot: ObjRef,
    pub rect: CellRect,
    pub zone: ZoneKind,
    /// 0 none, 1..=3.
    pub wealth: u8,
    /// The game's development state of the lot.
    pub state: u8,
    pub historical: bool,
    pub facing: Edge,
    pub land_value: u8,
    pub building: Option<Tgi>,
    pub lot_config: LotConfigId,
    pub population: u32,
    pub jobs: u32,
    pub powered: bool,
    pub watered: bool,
    pub road_access: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct OccupantInfo {
    pub id: ObjRef,
    pub kind: OccupantKind,
    pub exemplar: Tgi,
    /// World metres.
    pub position: [f32; 3],
    pub rotation: u8,
    /// The bounding box: minimum and maximum corner, world metres.
    pub bounds: [[f32; 3]; 2],
}

/// The values of one exemplar property.
#[derive(Clone, PartialEq, Debug)]
pub enum PropertyValue {
    Bool(Vec<bool>),
    U8(Vec<u8>),
    U16(Vec<u16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    I64(Vec<i64>),
    F32(Vec<f32>),
    Text(String),
}

impl PropertyValue {
    /// The bytes the values take.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        match self {
            PropertyValue::Bool(v) => v.len(),
            PropertyValue::U8(v) => v.len(),
            PropertyValue::U16(v) => v.len() * 2,
            PropertyValue::U32(v) => v.len() * 4,
            PropertyValue::I32(v) => v.len() * 4,
            PropertyValue::I64(v) => v.len() * 8,
            PropertyValue::F32(v) => v.len() * 4,
            PropertyValue::Text(v) => v.len(),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Property {
    pub id: u32,
    pub value: PropertyValue,
}

/// A change to one property: a new value, or `None` to remove it.
#[derive(Clone, PartialEq, Debug)]
pub struct PropertyEdit {
    pub property: u32,
    pub value: Option<PropertyValue>,
}

impl PropertyEdit {
    /// Whether the value is within [`MAX_PROPERTY_BYTES`].
    ///
    /// # Errors
    /// Why the edit is refused.
    pub fn check(&self) -> Result<(), String> {
        match &self.value {
            Some(value) if value.byte_len() > MAX_PROPERTY_BYTES => {
                Err(format!("the property {:#010x} is over {MAX_PROPERTY_BYTES} bytes", self.property))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct ExemplarData {
    pub tgi: Tgi,
    pub properties: Vec<Property>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DepartmentLine {
    pub department: u32,
    pub funding_pct: u32,
    pub expense: Money,
}

#[derive(Clone, PartialEq, Debug)]
pub struct BondLine {
    pub principal: Money,
    pub monthly_payment: Money,
    pub months_left: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct BudgetSummary {
    pub funds: Money,
    pub monthly_income: Money,
    pub monthly_expense: Money,
    pub departments: Vec<DepartmentLine>,
    pub bonds: Vec<BondLine>,
}

/// How much one source raises a demand cap.
#[derive(Clone, PartialEq, Debug)]
pub struct CapRelief {
    pub source: u32,
    pub amount: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DemandDetail {
    pub id: u32,
    /// Demand before caps.
    pub raw: f32,
    pub active: f32,
    pub supply: f32,
    pub cap: f32,
    pub cap_relief_by_source: Vec<CapRelief>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct OrdinanceInfo {
    pub id: u32,
    pub name: String,
    pub available: bool,
    pub on: bool,
    /// Income (positive) or cost (negative) per month.
    pub monthly: Money,
}

/// The census of one city of the region.
#[derive(Clone, PartialEq, Debug)]
pub struct RegionCity {
    pub name: String,
    /// The region tile of its north-west corner.
    pub tile: [u32; 2],
    /// Cells per side.
    pub size: u32,
    pub residents_by_wealth: [u32; 3],
    pub commercial_jobs: u32,
    pub industrial_jobs: u32,
    pub funds: Money,
    pub mayor_rating: i32,
    pub date: Date,
    pub established: bool,
    /// The city that is open.
    pub current: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct RegionInfo {
    pub name: String,
    pub cities: Vec<RegionCity>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ClockInfo {
    pub hour: f32,
    pub paused: bool,
    pub speed: u8,
}

#[derive(Clone, PartialEq, Debug)]
pub struct NetworkTile {
    pub cell: CellXZ,
    pub kind: NetworkKind,
    pub piece: u32,
    pub rotation: u8,
    pub flipped: bool,
    pub elevation: f32,
    /// The edge flags, west, north, east, south.
    pub edges: [u8; 4],
}

/// The path of one lane through a tile.
#[derive(Clone, PartialEq, Debug)]
pub struct LanePolyline {
    pub cell: CellXZ,
    pub kind: NetworkKind,
    /// The path type (1 = car).
    pub path_type: u32,
    pub entry: Edge,
    pub exit: Edge,
    /// World metres.
    pub points: Vec<[f32; 3]>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ResourcePage {
    pub items: Vec<Tgi>,
    /// The `cursor` of the next page; `None` on the last one.
    pub next: Option<u32>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct BuildingStyle {
    pub id: u32,
    pub name: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct BuildingStyles {
    pub catalogue: Vec<BuildingStyle>,
    pub active: Vec<u32>,
    pub one_at_a_time: bool,
    pub years_between: u32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct MenuItem {
    pub id: u32,
    pub label: String,
    pub icon: Option<Tgi>,
    /// The menu the item opens.
    pub submenu: Option<u32>,
}

/// One line item of a budget department.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LineItem {
    pub id: u32,
    /// The expense at full funding.
    pub full_expense: Money,
    pub expense: Money,
    pub income: Money,
}

/// The last months of one budget line, oldest first: at most [`crate::command::YEAR_MONTHS`] values.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BudgetHistoryLine {
    pub line: u32,
    pub values: Vec<Money>,
}

/// How many buildings of one type stand in the city.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BuildingTypeCount {
    pub building_type: BuildingTypeId,
    pub count: u32,
}

/// Which occupants [`Query::OccupantsIn`] lists: those of `kinds`, and of the network occupants only those of
/// `networks` (an empty set keeps every network).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OccupantFilter {
    pub kinds: OccupantKinds,
    pub networks: NetworkSet,
}

/// What the game knows of one network type.
#[derive(Clone, PartialEq, Debug)]
pub struct NetworkTypeData {
    pub network_type: u32,
    pub name: String,
    /// The steepest slope a piece may climb, rise over run.
    pub max_slope: f32,
    /// The largest change of slope between two pieces.
    pub max_slope_change: f32,
    /// The travel types that may use it, one bit each.
    pub travel_types: u64,
}

/// One question about the world.
#[derive(Clone, PartialEq, Debug)]
pub enum Query {
    HeightField {
        rect: CellRect,
    },
    SeaLevel,
    LotAt {
        cell: CellXZ,
    },
    LotsInRect {
        rect: CellRect,
    },
    OccupantsInRect {
        rect: CellRect,
        kinds: OccupantKinds,
    },
    BudgetSummary,
    DemandDetail {
        id: u32,
    },
    Ordinances,
    RegionInfo,
    Clock,
    Exemplar(Tgi),
    NetworkTilesInRect {
        rect: CellRect,
    },
    ResourceList {
        type_id: u32,
        group_id: Option<u32>,
        cursor: u32,
    },
    OccupantProperty {
        object: ObjRef,
        property: u32,
    },
    BuildingStyles,
    LanePolylines {
        rect: CellRect,
    },
    MenuCatalog {
        menu: u32,
    },
    /// A whole city map. A city wider or deeper than 256 cells may pass the answer cap ([`QueryReply::TooLarge`]):
    /// read it in pages with [`Query::GridRect`].
    Grid {
        kind: SimGrid,
    },
    /// The objects the mod's placement `request` made ([`crate::command::LotCommand`]).
    PlacedObjects {
        request: u32,
    },
    /// API 1.1: the mod's text for `key` (its `locales/<tag>.toml` `[strings]` table) in the player's language,
    /// falling back to English. No capability needed. Read it with [`crate::SimView::text`].
    Text {
        key: String,
    },
    /// API 1.1: one map under a rectangle of cells, at most [`GRID_PAGE_CELLS`] per side; [`grid_pages`] gives the
    /// pages of a whole city.
    GridRect {
        kind: SimGrid,
        rect: CellRect,
    },
    /// API 1.1: the line items of one budget department.
    BudgetLineItems {
        department: u32,
    },
    /// API 1.1: the last twelve months of every budget line.
    BudgetHistory,
    /// API 1.1: every building type standing in the city, with its count.
    OccupiedBuildingTypes,
    /// API 1.1: the occupants under a rectangle, filtered by kind and network.
    OccupantsIn {
        rect: CellRect,
        filter: OccupantFilter,
    },
    /// API 1.1: what the game knows of one network type.
    NetworkTypeInfo {
        network_type: u32,
    },
    /// API 1.1: one of the game's traffic tables as the game currently uses it, a mod's rule included.
    TrafficTable {
        kind: RuleKind,
    },
    /// API 1.3: every line of the city's mod ledger with its year to date ([`crate::ledger`]), by mod then line.
    LedgerLines,
    /// API 1.3: the read model `provider` last published for `interface@major`
    /// ([`crate::InterfaceCommand::Publish`]), as of the start of the tick: a publish is readable from the tick after
    /// it was sent, and gone once its provider stops running or the city closes.
    ReadModel {
        provider: String,
        interface: String,
        major: u16,
    },
}

/// The number of the first typed query.
pub const FIRST_QUERY: u32 = 19;

/// The side of one page of [`Query::GridRect`], in cells: a page of the widest values (`f32`) fills
/// [`crate::sim::MAX_GRID_BYTES`] exactly.
pub const GRID_PAGE_CELLS: u32 = 256;

/// The rectangles that cover a city of `cells` (x, z) in pages of at most [`GRID_PAGE_CELLS`] per side, row by row
/// from the north-west corner; the pages at the east and south edges are clipped to the city. Ask
/// [`Query::GridRect`] once per page to read a map of a city too big for [`Query::Grid`].
pub fn grid_pages(cells: (u32, u32)) -> impl Iterator<Item = CellRect> {
    let (width, height) = cells;
    let corner = |cell: u32| i32::try_from(cell).unwrap_or(i32::MAX);
    let across = width.div_ceil(GRID_PAGE_CELLS);
    let down = height.div_ceil(GRID_PAGE_CELLS);
    (0..down).flat_map(move |row| {
        (0..across).map(move |column| {
            let (x, z) = (column * GRID_PAGE_CELLS, row * GRID_PAGE_CELLS);
            CellRect {
                x0: corner(x),
                z0: corner(z),
                x1: corner((x + GRID_PAGE_CELLS).min(width) - 1),
                z1: corner((z + GRID_PAGE_CELLS).min(height) - 1),
            }
        })
    })
}

/// The answer of a [`Query`].
#[derive(Clone, PartialEq, Debug)]
pub enum QueryReply {
    /// The game cannot answer this query.
    Unsupported,
    /// The manifest lacks the capability the query needs.
    Denied,
    /// The answer passes its size cap.
    TooLarge,
    HeightField(HeightField),
    SeaLevel(f32),
    Lot(Option<LotInfo>),
    Lots(Vec<LotInfo>),
    Occupants(Vec<OccupantInfo>),
    Budget(BudgetSummary),
    Demand(Option<DemandDetail>),
    Ordinances(Vec<OrdinanceInfo>),
    Region(RegionInfo),
    Clock(ClockInfo),
    Exemplar(Option<ExemplarData>),
    NetworkTiles(Vec<NetworkTile>),
    Resources(ResourcePage),
    OccupantProperty(Option<PropertyValue>),
    BuildingStyles(BuildingStyles),
    Lanes(Vec<LanePolyline>),
    Menu(Vec<MenuItem>),
    Grid(Option<GridData>),
    Objects(Vec<ObjRef>),
    /// API 1.1: the answer of [`Query::Text`].
    Text(Option<String>),
    /// API 1.1: the answer of [`Query::GridRect`].
    GridRect(Option<GridData>),
    /// API 1.1: the answer of [`Query::BudgetLineItems`].
    LineItems(Vec<LineItem>),
    /// API 1.1: the answer of [`Query::BudgetHistory`].
    BudgetHistory(Vec<BudgetHistoryLine>),
    /// API 1.1: the answer of [`Query::OccupiedBuildingTypes`].
    BuildingTypes(Vec<BuildingTypeCount>),
    /// API 1.1: the answer of [`Query::OccupantsIn`].
    OccupantsIn(Vec<OccupantInfo>),
    /// API 1.1: the answer of [`Query::NetworkTypeInfo`]; `None` for a type the game does not know.
    NetworkType(Option<NetworkTypeData>),
    /// API 1.1: the answer of [`Query::TrafficTable`]; `None` for a table that is not a traffic table.
    TrafficTable(Option<Rule>),
    /// API 1.3: the answer of [`Query::LedgerLines`].
    LedgerLines(Vec<LedgerLine>),
    /// API 1.3: the answer of [`Query::ReadModel`]; `None` while the provider has published nothing readable.
    ReadModel(Option<ReadModelData>),
}

/// A provider's read model of one interface ([`QueryReply::ReadModel`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ReadModelData {
    /// Counts the provider's publishes of the interface, from 1: a reader that saw this revision has seen these bytes.
    pub revision: u64,
    /// At most [`crate::command::MAX_READ_MODEL_BYTES`].
    pub bytes: Vec<u8>,
}

impl QueryReply {
    /// Whether the reply keeps the list caps above.
    #[must_use]
    pub fn within_caps(&self) -> bool {
        match self {
            QueryReply::HeightField(field) => {
                field.width <= MAX_HEIGHT_SIDE
                    && field.height <= MAX_HEIGHT_SIDE
                    && usize::try_from(u64::from(field.width) * u64::from(field.height)) == Ok(field.heights.len())
            }
            QueryReply::Lots(lots) => lots.len() <= MAX_LOTS,
            QueryReply::Occupants(items) | QueryReply::OccupantsIn(items) => items.len() <= MAX_ITEMS,
            QueryReply::NetworkTiles(items) => items.len() <= MAX_ITEMS,
            QueryReply::Lanes(items) => items.len() <= MAX_ITEMS,
            QueryReply::Resources(page) => page.items.len() <= MAX_ITEMS,
            QueryReply::Menu(items) => items.len() <= MAX_ITEMS,
            QueryReply::Objects(items) => items.len() <= MAX_ITEMS,
            QueryReply::LineItems(items) => items.len() <= MAX_ITEMS,
            QueryReply::BuildingTypes(items) => items.len() <= MAX_ITEMS,
            QueryReply::LedgerLines(lines) => lines.len() <= MAX_ITEMS,
            QueryReply::ReadModel(Some(model)) => model.bytes.len() <= crate::command::MAX_READ_MODEL_BYTES,
            QueryReply::BudgetHistory(lines) => {
                lines.len() <= MAX_ITEMS && lines.iter().all(|line| line.values.len() <= crate::command::YEAR_MONTHS)
            }
            QueryReply::Region(region) => region.cities.len() <= MAX_REGION_CITIES,
            QueryReply::OccupantProperty(Some(value)) => value.byte_len() <= MAX_PROPERTY_BYTES,
            _ => true,
        }
    }
}

wire_tag!(Developer {
    ResidentialLowWealth = 0,
    ResidentialMediumWealth = 1,
    ResidentialHighWealth = 2,
    ServicesLowWealth = 3,
    ServicesMediumWealth = 4,
    ServicesHighWealth = 5,
    OfficeMediumWealth = 6,
    OfficeHighWealth = 7,
    Agriculture = 8,
    DirtyIndustry = 9,
    ManufacturingIndustry = 10,
    HighTechIndustry = 11,
});
wire_enum!(SimGrid {
    0 => LandValue, 1 => Crime, 2 => AirPollution, 3 => WaterPollution, 4 => Garbage, 5 => Radiation,
    6 => TrafficCongestion, 7 => Flammability, 8 => Power, 9 => Water, 10 => FireCoverage, 11 => PoliceCoverage,
    12 => TrafficVolume, 13 => Education, 14 => Health, 15 => MayorRating, 16 => Aura, 17 => Altitude, 18 => Zone,
    19 => ParkEffect, 20 => LandmarkEffect, 21 => AverageAge, 22 => TripLength, 23 => CommercialTraffic,
    24 => AirPollutingTraffic, 25 => IntrinsicLandValue, 26 => Slope, 27 => BodyOfWater, 28 => Moisture,
    29 => MaxCapacity, 30 => Desirability(developer), 31 => Population(developer), 32 => Capacity(developer),
});
wire_tag!(OccupantKind { Building = 0, Prop = 1, Flora = 2, Network = 3, Vehicle = 4, Other = 5 });

impl Wire for OccupantKinds {
    fn encode(&self, out: &mut Vec<u8>) {
        out.push(self.0);
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let bits = u8::decode(input)?;
        if bits & !OccupantKinds::ALL.0 != 0 {
            return Err(WireError::BadTag(bits));
        }
        Ok(OccupantKinds(bits))
    }
}

wire_struct!(HeightField { origin, width, height, heights });
wire_struct!(LotInfo {
    lot,
    rect,
    zone,
    wealth,
    state,
    historical,
    facing,
    land_value,
    building,
    lot_config,
    population,
    jobs,
    powered,
    watered,
    road_access,
});
wire_struct!(OccupantInfo { id, kind, exemplar, position, rotation, bounds });
wire_enum!(PropertyValue {
    0 => Bool(v), 1 => U8(v), 2 => U16(v), 3 => U32(v), 4 => I32(v), 5 => I64(v), 6 => F32(v), 7 => Text(v),
});
wire_struct!(Property { id, value });
wire_struct!(PropertyEdit { property, value });
wire_struct!(ExemplarData { tgi, properties });
wire_struct!(DepartmentLine { department, funding_pct, expense });
wire_struct!(BondLine { principal, monthly_payment, months_left });
wire_struct!(BudgetSummary { funds, monthly_income, monthly_expense, departments, bonds });
wire_struct!(CapRelief { source, amount });
wire_struct!(DemandDetail { id, raw, active, supply, cap, cap_relief_by_source });
wire_struct!(OrdinanceInfo { id, name, available, on, monthly });
wire_struct!(RegionCity {
    name,
    tile,
    size,
    residents_by_wealth,
    commercial_jobs,
    industrial_jobs,
    funds,
    mayor_rating,
    date,
    established,
    current,
});
wire_struct!(RegionInfo { name, cities });
wire_struct!(ClockInfo { hour, paused, speed });
wire_struct!(NetworkTile { cell, kind, piece, rotation, flipped, elevation, edges });
wire_struct!(LanePolyline { cell, kind, path_type, entry, exit, points });
wire_struct!(ResourcePage { items, next });
wire_struct!(BuildingStyle { id, name });
wire_struct!(BuildingStyles { catalogue, active, one_at_a_time, years_between });
wire_struct!(MenuItem { id, label, icon, submenu });
wire_struct!(LineItem { id, full_expense, expense, income });
wire_struct!(BudgetHistoryLine { line, values });
wire_struct!(BuildingTypeCount { building_type, count });
wire_struct!(OccupantFilter { kinds, networks });
wire_struct!(ReadModelData { revision, bytes });
wire_struct!(NetworkTypeData { network_type, name, max_slope, max_slope_change, travel_types });

wire_enum!(Query {
    19 => HeightField { rect },
    20 => SeaLevel,
    21 => LotAt { cell },
    22 => LotsInRect { rect },
    23 => OccupantsInRect { rect, kinds },
    24 => BudgetSummary,
    25 => DemandDetail { id },
    26 => Ordinances,
    27 => RegionInfo,
    28 => Clock,
    29 => Exemplar(tgi),
    30 => NetworkTilesInRect { rect },
    31 => ResourceList { type_id, group_id, cursor },
    32 => OccupantProperty { object, property },
    33 => BuildingStyles,
    34 => LanePolylines { rect },
    35 => MenuCatalog { menu },
    36 => Grid { kind },
    37 => PlacedObjects { request },
    38 => Text { key },
    39 => GridRect { kind, rect },
    40 => BudgetLineItems { department },
    41 => BudgetHistory,
    42 => OccupiedBuildingTypes,
    43 => OccupantsIn { rect, filter },
    44 => NetworkTypeInfo { network_type },
    45 => TrafficTable { kind },
    46 => LedgerLines,
    47 => ReadModel { provider, interface, major },
});

// A data reply carries the number of the query it answers.
wire_enum!(QueryReply {
    0 => Unsupported,
    1 => Denied,
    2 => TooLarge,
    19 => HeightField(v),
    20 => SeaLevel(v),
    21 => Lot(v),
    22 => Lots(v),
    23 => Occupants(v),
    24 => Budget(v),
    25 => Demand(v),
    26 => Ordinances(v),
    27 => Region(v),
    28 => Clock(v),
    29 => Exemplar(v),
    30 => NetworkTiles(v),
    31 => Resources(v),
    32 => OccupantProperty(v),
    33 => BuildingStyles(v),
    34 => Lanes(v),
    35 => Menu(v),
    36 => Grid(v),
    37 => Objects(v),
    38 => Text(v),
    39 => GridRect(v),
    40 => LineItems(v),
    41 => BudgetHistory(v),
    42 => BuildingTypes(v),
    43 => OccupantsIn(v),
    44 => NetworkType(v),
    45 => TrafficTable(v),
    46 => LedgerLines(v),
    47 => ReadModel(v),
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{GridValueKind, MAX_GRID_BYTES};
    use crate::wire::{from_bytes, to_bytes};

    fn round_trip<T: Wire + PartialEq + std::fmt::Debug>(value: &T) -> Vec<u8> {
        let bytes = to_bytes(value);
        assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(value));
        bytes
    }

    /// Behaviour: `Text` is query 38, the number after `PlacedObjects`, its argument the key as a string; its reply
    /// carries the same number and the text, `None` for a key no locale file has.
    /// Why: query numbers are append-only (a 1.0 guest keeps its numbers), and a reply names the query it answers.
    #[test]
    fn text_query_round_trips() {
        assert_eq!(to_bytes(&Query::PlacedObjects { request: 0 })[0], 37);
        let bytes = round_trip(&Query::Text { key: "toast.saving".to_owned() });
        assert_eq!(bytes[..5], [38, 12, 0, 0, 0]);
        assert_eq!(&bytes[5..], b"toast.saving");
        assert_eq!(round_trip(&QueryReply::Text(Some("Oi".to_owned()))), [38, 1, 2, 0, 0, 0, b'O', b'i']);
        assert_eq!(round_trip(&QueryReply::Text(None)), [38, 0]);
        assert_eq!(from_bytes::<QueryReply>(&[38, 2]), Err(WireError::BadTag(2)));
    }

    /// Behaviour: a 1024×768 city is covered by twelve pages of at most 256×256 cells, row by row, each cell once;
    /// one page of the widest values fits a grid answer while the whole city does not; `GridRect` is query 39 and
    /// its reply carries 39.
    /// Why: `Grid` reads a whole city, which for a giant city passes the answer cap; the rectangle is a new query
    /// number, never a field added to `Grid` (an older guest's `Grid` keeps its layout).
    #[test]
    fn grid_query_rect_paginates_large_city() {
        let (width, height) = (1024u32, 768u32);
        let pages: Vec<CellRect> = grid_pages((width, height)).collect();
        assert_eq!(pages.len(), 12);
        assert_eq!(pages[0], CellRect { x0: 0, z0: 0, x1: 255, z1: 255 });
        assert_eq!(pages[1], CellRect { x0: 256, z0: 0, x1: 511, z1: 255 });
        assert_eq!(pages[4], CellRect { x0: 0, z0: 256, x1: 255, z1: 511 });
        assert_eq!(pages[11], CellRect { x0: 768, z0: 512, x1: 1023, z1: 767 });
        let mut covered = vec![0u8; (width * height) as usize];
        for page in &pages {
            let (page_width, page_height) = (page.x1 - page.x0 + 1, page.z1 - page.z0 + 1);
            assert!(page_width <= 256 && page_height <= 256, "{page:?}");
            for z in page.z0..=page.z1 {
                for x in page.x0..=page.x1 {
                    covered[usize::try_from(z).unwrap() * width as usize + usize::try_from(x).unwrap()] += 1;
                }
            }
        }
        assert!(covered.iter().all(|&count| count == 1), "every cell is in exactly one page");

        let whole = usize::try_from(width * height * 4).unwrap();
        assert!(GridData::new(width, height, 0, GridValueKind::F32, vec![0; whole]).is_none(), "the city is too big");
        let page = GridData::new(256, 256, 0, GridValueKind::F32, vec![0; MAX_GRID_BYTES]).expect("a page fits");

        let query = Query::GridRect { kind: SimGrid::Desirability(Developer::Agriculture), rect: pages[11] };
        let bytes = round_trip(&query);
        assert_eq!(bytes[..3], [39, 30, 8], "number, kind, developer");
        assert_eq!(bytes.len(), 3 + 16);
        assert_eq!(round_trip(&QueryReply::GridRect(Some(page)))[..2], [39, 1]);
        assert_eq!(round_trip(&QueryReply::GridRect(None)), [39, 0]);
    }

    /// Behaviour: `LedgerLines` is query 46 with no argument; its reply carries 46 and the lines (owner, line, year
    /// to date). Why: query numbers are append-only and a reply names the query it answers.
    #[test]
    fn ledger_lines_query_round_trips() {
        assert_eq!(round_trip(&Query::LedgerLines), [46]);
        let line = LedgerLine { owner: "m".to_owned(), line: "l".to_owned(), year_to_date: 1200 };
        let bytes = round_trip(&QueryReply::LedgerLines(vec![line]));
        assert_eq!(bytes[..5], [46, 1, 0, 0, 0]);
        assert_eq!(bytes[5..], [1, 0, 0, 0, b'm', 1, 0, 0, 0, b'l', 0xb0, 0x04, 0, 0, 0, 0, 0, 0]);
        assert!(
            !QueryReply::LedgerLines(vec![
                LedgerLine { owner: String::new(), line: String::new(), year_to_date: 0 };
                MAX_ITEMS + 1
            ])
            .within_caps()
        );
    }

    /// Behaviour: `ReadModel` is query 47 with the provider, the interface and the major; its reply carries 47 and the
    /// model (revision, bytes), or nothing. A model past the publish cap is over the reply caps.
    /// Why: query numbers are append-only and a reply names the query it answers.
    #[test]
    fn read_model_query_round_trips() {
        let query = Query::ReadModel { provider: "f".to_owned(), interface: "a.b".to_owned(), major: 2 };
        assert_eq!(round_trip(&query), [47, 1, 0, 0, 0, b'f', 3, 0, 0, 0, b'a', b'.', b'b', 2, 0]);
        let model = ReadModelData { revision: 5, bytes: vec![7, 8] };
        assert_eq!(round_trip(&QueryReply::ReadModel(Some(model))), [47, 1, 5, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 7, 8]);
        assert_eq!(round_trip(&QueryReply::ReadModel(None)), [47, 0]);
        let cap = crate::command::MAX_READ_MODEL_BYTES;
        assert!(QueryReply::ReadModel(Some(ReadModelData { revision: 1, bytes: vec![0; cap] })).within_caps());
        assert!(!QueryReply::ReadModel(Some(ReadModelData { revision: 1, bytes: vec![0; cap + 1] })).within_caps());
    }

    /// Behaviour: a city whose sides are not multiples of a page gets narrower pages at its east and south edges; a
    /// city with no cells gets none.
    #[test]
    fn grid_pages_clip_to_the_city() {
        let pages: Vec<CellRect> = grid_pages((300, 100)).collect();
        assert_eq!(pages, [CellRect { x0: 0, z0: 0, x1: 255, z1: 99 }, CellRect { x0: 256, z0: 0, x1: 299, z1: 99 }]);
        assert_eq!(grid_pages((256, 256)).count(), 1);
        assert_eq!(grid_pages((257, 1)).count(), 2);
        assert_eq!(grid_pages((0, 5)).count(), 0);
        assert_eq!(grid_pages((5, 0)).count(), 0);
    }
}
