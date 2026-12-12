//! City maps and terrain heights for the typed queries (`Query::Grid`, `Query::GridRect`, `Query::HeightField`,
//! `Query::SeaLevel`).
//!
//! A map read is kept until the simulation moves ([`Stamp`]), so mods that ask for the same map again within one
//! simulation step get the stored copy instead of a new walk over the city.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{
    BuildingDevelopmentSimulator_DeveloperType as DeveloperType, CityInterface,
    PollutionSimulator_PollutionType as Pollution, SimGridInterface,
};
use avenue_mod_api::query::{GRID_PAGE_CELLS, HeightField, MAX_HEIGHT_SIDE};
use avenue_mod_api::{CellRect, CellXZ, Developer, GridData, GridValueKind as Value, QueryReply, SimGrid as Map};
use framework::cast::ToFloat;

/// What a stored map was read from. Any difference makes it stale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Stamp {
    /// The city's serial number.
    pub city: i32,
    /// The simulated day.
    pub day: i32,
    /// The city's funds: the player's paid edits move them while the day stands still.
    pub funds: i64,
    /// Goes up when a mod's own command changes the city within a day ([`invalidate`]).
    pub revision: u64,
}

/// Maps read at one [`Stamp`].
#[derive(Default)]
pub(super) struct Cache {
    stamp: Stamp,
    maps: HashMap<Map, Rc<GridData>>,
}

impl Cache {
    /// The map of `kind` at `stamp`: the stored one, or what `read` gives now. A map `read` cannot give is not stored.
    pub(super) fn get(
        &mut self,
        stamp: Stamp,
        kind: Map,
        read: impl FnOnce() -> Option<GridData>,
    ) -> Option<Rc<GridData>> {
        if self.stamp != stamp {
            self.maps.clear();
            self.stamp = stamp;
        }
        if let Some(held) = self.maps.get(&kind) {
            return Some(Rc::clone(held));
        }
        let data = Rc::new(read()?);
        self.maps.insert(kind, Rc::clone(&data));
        Some(data)
    }
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
    static REVISION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Drops the stored maps: the city changed within the current simulated day.
pub(super) fn invalidate() {
    REVISION.set(REVISION.get().wrapping_add(1));
}

fn stamp(city: &Rc<dyn CityInterface>) -> Stamp {
    Stamp {
        city: city.get_city_serial_number(),
        day: city.get_simulator().map_or(0, |s| s.get_sim_date_number()),
        funds: city.get_budget_simulator().map_or(0, |b| b.get_total_funds()),
        revision: REVISION.get(),
    }
}

/// The game's developer type of a demand kind.
pub(super) fn developer_type(developer: Developer) -> DeveloperType {
    match developer {
        Developer::ResidentialLowWealth => DeveloperType::P1_W1,
        Developer::ResidentialMediumWealth => DeveloperType::P1_W2,
        Developer::ResidentialHighWealth => DeveloperType::P1_W3,
        Developer::ServicesLowWealth => DeveloperType::P2_W1,
        Developer::ServicesMediumWealth => DeveloperType::P2_W2,
        Developer::ServicesHighWealth => DeveloperType::P2_W3,
        Developer::OfficeMediumWealth => DeveloperType::P3_W2,
        Developer::OfficeHighWealth => DeveloperType::P3_W3,
        Developer::Agriculture => DeveloperType::P5,
        Developer::DirtyIndustry => DeveloperType::P6,
        Developer::ManufacturingIndustry => DeveloperType::P7,
        Developer::HighTechIndustry => DeveloperType::P8,
    }
}

/// A `width × height` map of `value`s, one every `1 << shift` cells, row by row; `put` appends the value at (x, z).
fn build(
    width: u32,
    height: u32,
    shift: u8,
    value: Value,
    mut put: impl FnMut(i32, i32, &mut Vec<u8>),
) -> Option<GridData> {
    let len = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(value.size())?;
    if len == 0 || len > avenue_mod_api::sim::MAX_GRID_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(len);
    for z in 0..i32::try_from(height).ok()? {
        for x in 0..i32::try_from(width).ok()? {
            put(x, z, &mut bytes);
        }
    }
    GridData::new(width, height, shift, value, bytes)
}

/// The part of a map a read covers: all of it, or what lies under a rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Whole,
    Cells(CellRect),
}

/// A simulation grid under `window`, one value per tract.
fn tracts<T: 'static>(
    grid: Option<Rc<dyn SimGridInterface<T>>>,
    value: Value,
    put: impl Fn(T, &mut Vec<u8>),
    window: Window,
) -> Option<GridData> {
    let grid = grid?;
    let shift = u8::try_from(grid.get_tract_shift()).ok().filter(|s| *s <= 16)?;
    let count_x = u32::try_from(grid.get_tract_count_x()).ok()?;
    let count_z = u32::try_from(grid.get_tract_count_z()).ok()?;
    let (x0, z0, width, height) = span(window, shift, (count_x, count_z))?;
    let (x0, z0) = (i32::try_from(x0).ok()?, i32::try_from(z0).ok()?);
    build(width, height, shift, value, |x, z, out| put(grid.get_cell_value((x0 + x) << shift, (z0 + z) << shift), out))
}

fn bytes_of(grid: Option<Rc<dyn SimGridInterface<u8>>>, window: Window) -> Option<GridData> {
    tracts(grid, Value::U8, |v, out| out.push(v), window)
}

fn signed_bytes_of(grid: Option<Rc<dyn SimGridInterface<i8>>>, window: Window) -> Option<GridData> {
    tracts(grid, Value::I8, |v, out| out.extend_from_slice(&v.to_le_bytes()), window)
}

fn shorts_of(grid: Option<Rc<dyn SimGridInterface<i16>>>, window: Window) -> Option<GridData> {
    tracts(grid, Value::I16, |v, out| out.extend_from_slice(&v.to_le_bytes()), window)
}

fn words_of(grid: Option<Rc<dyn SimGridInterface<u16>>>, window: Window) -> Option<GridData> {
    tracts(grid, Value::U16, |v, out| out.extend_from_slice(&v.to_le_bytes()), window)
}

fn floats_of(grid: Option<Rc<dyn SimGridInterface<f32>>>, window: Window) -> Option<GridData> {
    tracts(grid, Value::F32, |v, out| out.extend_from_slice(&v.to_le_bytes()), window)
}

/// The first value and the size of the part of a map of `count` values (x, z), each covering `1 << shift` cells a
/// side, that `window` covers; `None` when it misses the map.
fn span(window: Window, shift: u8, count: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    match window {
        Window::Whole => Some((0, 0, count.0, count.1)),
        Window::Cells(rect) => GridData::tracts_of(rect, shift, count),
    }
}

/// The trips through a cell: every travel direction of every network tile on it, saturating.
pub(super) fn trip_volume(tiles: impl IntoIterator<Item = [[u16; 4]; 4]>) -> u16 {
    tiles.into_iter().flatten().flatten().fold(0u16, u16::saturating_add)
}

/// Reads the part of one map under `window` from the open city.
fn read(city: &Rc<dyn CityInterface>, kind: Map, window: Window) -> Option<GridData> {
    let cells_x = u32::try_from(city.cell_count_x()).ok()?;
    let cells_z = u32::try_from(city.cell_count_z()).ok()?;
    let pollution = |kind: Pollution| city.get_pollution_simulator().and_then(|p| p.get_pollution_grid(kind));
    let traffic = || city.get_traffic_simulator();
    let residential = || city.get_residential_simulator();
    let aura = || city.get_aura_simulator();
    let land = || city.get_land_value_simulator();
    let developer = |kind: Developer| {
        city.get_building_development_simulator().and_then(|s| s.get_developer_by_type(developer_type(kind)))
    };
    match kind {
        Map::LandValue => bytes_of(land().and_then(|s| s.get_total_land_value_map()), window),
        Map::IntrinsicLandValue => bytes_of(land().and_then(|s| s.get_intrinsic_land_value_map()), window),
        Map::Slope => floats_of(land().and_then(|s| s.get_slope_map()), window),
        Map::Crime => bytes_of(city.get_crime_simulator().and_then(|s| s.get_crime_grid()), window),
        Map::AirPollution => shorts_of(pollution(Pollution::AIR), window),
        Map::WaterPollution => shorts_of(pollution(Pollution::WATER), window),
        Map::Garbage => shorts_of(pollution(Pollution::GARBAGE), window),
        Map::Radiation => shorts_of(pollution(Pollution::RADIATION), window),
        Map::TrafficCongestion => bytes_of(traffic().and_then(|s| s.get_congestion_map()), window),
        Map::CommercialTraffic => bytes_of(traffic().and_then(|s| s.get_commercial_traffic_map()), window),
        Map::AirPollutingTraffic => bytes_of(traffic().and_then(|s| s.get_air_polluting_traffic_map()), window),
        Map::TripLength => bytes_of(traffic().and_then(|s| s.get_trip_length_map()), window),
        Map::TrafficVolume => {
            let network = city.get_traffic_network()?;
            let (x0, z0, width, height) = span(window, 0, (cells_x, cells_z))?;
            build(width, height, 0, Value::U16, |x, z, out| {
                let (x, z) = (x + x0.cast_signed(), z + z0.cast_signed());
                let mut tile = network.safe_get_tile_info_at_cell(x, z);
                let volume = trip_volume(std::iter::from_fn(|| {
                    let info = tile.take()?;
                    tile = info.next();
                    Some(info.trip_edge_density())
                }));
                out.extend_from_slice(&volume.to_le_bytes());
            })
        }
        Map::Flammability => {
            bytes_of(city.get_flammability_simulator().and_then(|s| s.get_flammability_grid()), window)
        }
        Map::Power => bytes_of(city.get_power_simulator().and_then(|s| s.get_powered_grid()), window),
        Map::Water => bytes_of(city.get_plumbing_simulator().and_then(|s| s.get_watered_grid()), window),
        Map::FireCoverage => {
            bytes_of(city.get_fire_protection_simulator().and_then(|s| s.get_fire_protection_grid()), window)
        }
        Map::PoliceCoverage => bytes_of(city.get_police_simulator().and_then(|s| s.get_police_power_grid()), window),
        Map::Education => floats_of(residential().and_then(|s| s.get_school_average_grade_map()), window),
        Map::Health => floats_of(residential().and_then(|s| s.get_hospital_average_grade_map()), window),
        Map::AverageAge => bytes_of(residential().and_then(|s| s.get_average_age_map()), window),
        // The rating of each place is the aura map; `Aura` is the short-lived effects laid over it.
        Map::MayorRating => signed_bytes_of(aura().and_then(|s| s.get_aura_grid()), window),
        Map::Aura => signed_bytes_of(aura().and_then(|s| s.get_transient_aura_grid()), window),
        Map::ParkEffect => shorts_of(aura().and_then(|s| s.get_park_map()), window),
        Map::LandmarkEffect => shorts_of(aura().and_then(|s| s.get_landmark_map()), window),
        Map::Altitude => {
            let terrain = city.get_terrain()?;
            let width = terrain.cell_width();
            let (x0, z0, cells_wide, cells_deep) = span(window, 0, (cells_x, cells_z))?;
            build(cells_wide, cells_deep, 0, Value::F32, |x, z, out| {
                let (x, z) = (x + x0.cast_signed(), z + z0.cast_signed());
                let center = |cell: i32| (cell.to_f32_lossy() + 0.5) * width;
                out.extend_from_slice(&terrain.get_altitude(center(x), center(z)).to_le_bytes());
            })
        }
        Map::Moisture => {
            let weather = city.get_weather_simulator()?;
            let (x0, z0, width, height) = span(window, 0, (cells_x, cells_z))?;
            build(width, height, 0, Value::U8, |x, z, out| {
                let (x, z) = (x + x0.cast_signed(), z + z0.cast_signed());
                let (mut px, mut pz) = (0.0, 0.0);
                city.cell_center_to_position(x, z, &mut px, &mut pz);
                out.push(u8::try_from(weather.get_moisture_value(px, pz).clamp(0, 255)).unwrap_or(0));
            })
        }
        Map::Zone => signed_bytes_of(city.get_zone_manager().and_then(|s| s.get_zone_grid()), window),
        Map::BodyOfWater => words_of(city.get_surface_water().and_then(|s| s.get_body_of_water_map()), window),
        Map::MaxCapacity => words_of(city.get_lot_manager().and_then(|s| s.get_maximum_capacity_grid()), window),
        Map::Desirability(kind) => shorts_of(developer(kind).and_then(|d| d.get_desirability_map()), window),
        Map::Population(kind) => shorts_of(developer(kind).and_then(|d| d.get_population_map()), window),
        Map::Capacity(kind) => words_of(developer(kind).and_then(|d| d.get_capacity_map()), window),
    }
}

/// `Query::Grid`: the whole map, from the cache when the simulation has not moved. The empty answer is `Grid(None)`
/// (no city open, or the city has no such map).
pub(super) fn grid(kind: Map) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Grid(None) };
    let held = CACHE.with_borrow_mut(|cache| cache.get(stamp(&city), kind, || read(&city, kind, Window::Whole)));
    // The reply owns its bytes: this is the one copy a cached read makes.
    QueryReply::Grid(held.map(|data| (*data).clone()))
}

/// `Query::GridRect`: the part of one map under `rect`, read straight from the city (a page is small; the whole map
/// is not read for it). The empty answer is `GridRect(None)` (no city open, no such map, or a rectangle that misses
/// the city); a rectangle wider or deeper than [`GRID_PAGE_CELLS`] cells is `TooLarge`.
pub(super) fn grid_rect(kind: Map, rect: CellRect) -> QueryReply {
    let side = |first: i32, last: i32| i64::from(last) - i64::from(first) + 1;
    if side(rect.x0, rect.x1) > i64::from(GRID_PAGE_CELLS) || side(rect.z0, rect.z1) > i64::from(GRID_PAGE_CELLS) {
        return QueryReply::TooLarge;
    }
    let Some(city) = ctx().try_city() else { return QueryReply::GridRect(None) };
    QueryReply::GridRect(read(&city, kind, Window::Cells(rect)))
}

/// The terrain vertices of `rect` (cells, corners inclusive) in a city of `cells`: the first vertex and the number of
/// vertices per side. A rectangle of n cells has n + 1 vertices. `None` when the rectangle misses the city.
pub(super) fn height_window(rect: CellRect, cells: (i32, i32)) -> Option<(CellXZ, u32, u32)> {
    if rect.x1 < rect.x0 || rect.z1 < rect.z0 || rect.x1 < 0 || rect.z1 < 0 || rect.x0 >= cells.0 || rect.z0 >= cells.1
    {
        return None;
    }
    let origin = CellXZ { x: rect.x0.max(0), z: rect.z0.max(0) };
    let side = |first: i32, last: i32, count: i32| u32::try_from(last.min(count - 1) + 2 - first).ok();
    Some((origin, side(origin.x, rect.x1, cells.0)?, side(origin.z, rect.z1, cells.1)?))
}

/// `Query::HeightField`.
pub(super) fn height_field(rect: CellRect) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let Some(terrain) = city.get_terrain() else { return QueryReply::Unsupported };
    let Some((origin, width, height)) = height_window(rect, (city.cell_count_x(), city.cell_count_z())) else {
        return QueryReply::HeightField(HeightField {
            origin: CellXZ::default(),
            width: 0,
            height: 0,
            heights: Vec::new(),
        });
    };
    if width > MAX_HEIGHT_SIDE || height > MAX_HEIGHT_SIDE {
        return QueryReply::TooLarge;
    }
    let mut heights = Vec::with_capacity(width as usize * height as usize);
    for z in 0..height.cast_signed() {
        for x in 0..width.cast_signed() {
            heights.push(terrain.get_altitude_at_vertex(origin.x + x, origin.z + z));
        }
    }
    QueryReply::HeightField(HeightField { origin, width, height, heights })
}

/// `Query::SeaLevel`, in metres.
pub(super) fn sea_level() -> QueryReply {
    ctx()
        .try_city()
        .and_then(|c| c.get_terrain())
        .map_or(QueryReply::Unsupported, |t| QueryReply::SeaLevel(t.get_sea_level()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: u8) -> Option<GridData> {
        GridData::new(1, 1, 0, Value::U8, vec![value])
    }

    #[test]
    fn a_map_is_read_once_per_simulation_step() {
        let mut cache = Cache::default();
        let now = Stamp { city: 7, day: 100, funds: 500, revision: 0 };
        let first = cache.get(now, Map::Crime, || map(1)).expect("read");
        let again = cache.get(now, Map::Crime, || panic!("read twice")).expect("held");
        assert!(Rc::ptr_eq(&first, &again));
        let other = cache.get(now, Map::Power, || map(2)).expect("another map is read on its own");
        assert_eq!(other.bytes(), [2]);
    }

    #[test]
    fn a_new_day_a_new_city_or_a_change_drops_the_held_maps() {
        let mut cache = Cache::default();
        let mut now = Stamp { city: 7, day: 100, funds: 500, revision: 0 };
        cache.get(now, Map::Crime, || map(1));
        for (value, step) in [
            (2, Stamp { day: 101, ..now }),
            (3, Stamp { city: 8, day: 101, ..now }),
            (4, Stamp { city: 8, day: 101, funds: 400, revision: 0 }),
            (5, Stamp { city: 8, day: 101, funds: 400, revision: 1 }),
        ] {
            now = step;
            assert_eq!(cache.get(now, Map::Crime, || map(value)).expect("read").bytes(), [value]);
        }
    }

    #[test]
    fn a_map_that_cannot_be_read_is_not_held() {
        let mut cache = Cache::default();
        let now = Stamp::default();
        assert!(cache.get(now, Map::Crime, || None).is_none());
        assert_eq!(cache.get(now, Map::Crime, || map(5)).expect("read later").bytes(), [5]);
    }

    #[test]
    fn built_maps_are_row_by_row() {
        let data =
            build(3, 2, 0, Value::U8, |x, z, out| out.push(u8::try_from(10 * z + x).expect("small"))).expect("a map");
        assert_eq!(data.bytes(), [0, 1, 2, 10, 11, 12]);
        assert!(build(0, 4, 0, Value::U8, |_, _, _| {}).is_none());
        assert!(build(1024, 1024, 0, Value::F32, |_, _, _| {}).is_none());
    }

    #[test]
    fn trip_volume_adds_every_tile_and_saturates() {
        assert_eq!(trip_volume([[[1; 4]; 4], [[2; 4]; 4]]), 48);
        assert_eq!(trip_volume([[[u16::MAX; 4]; 4]]), u16::MAX);
        assert_eq!(trip_volume(std::iter::empty::<[[u16; 4]; 4]>()), 0);
    }

    #[test]
    fn a_rectangle_of_cells_has_one_more_vertex_per_side() {
        let rect = |x0, z0, x1, z1| CellRect { x0, z0, x1, z1 };
        assert_eq!(height_window(rect(0, 0, 63, 63), (64, 64)), Some((CellXZ { x: 0, z: 0 }, 65, 65)));
        assert_eq!(height_window(rect(-5, 60, 2, 200), (64, 64)), Some((CellXZ { x: 0, z: 60 }, 4, 5)));
        assert_eq!(height_window(rect(64, 0, 70, 3), (64, 64)), None);
        assert_eq!(height_window(rect(3, 3, 2, 3), (64, 64)), None);
    }

    #[test]
    fn each_demand_kind_has_its_own_developer() {
        let types: std::collections::BTreeSet<u32> = Developer::ALL.iter().map(|d| developer_type(*d).0).collect();
        assert_eq!(types.len(), Developer::ALL.len());
    }

    #[test]
    fn invalidation_advances_the_cache_revision() {
        let before = REVISION.get();
        invalidate();
        assert_eq!(REVISION.get(), before.wrapping_add(1));
    }

    /// A grid of a `cells` × `cells` city with tracts of `tract` cells, each tract holding `10 * z + x`.
    fn numbered(cells: i32, tract: i32) -> Rc<dyn SimGridInterface<u8>> {
        struct City(i32);
        impl av_lib::sim_grid::SimGridCity for City {
            fn cell_count_x(&self) -> i32 {
                self.0
            }
            fn cell_count_z(&self) -> i32 {
                self.0
            }
            fn cell_width_x(&self) -> f32 {
                16.0
            }
            fn cell_width_z(&self) -> f32 {
                16.0
            }
        }
        let grid = av_lib::SimGrid::<u8>::new();
        grid.set_tract_size_on(tract, &City(cells));
        for x in 0..grid.get_tract_count_x() {
            for z in 0..grid.get_tract_count_z() {
                grid.set_tract_value(x, z, u8::try_from(10 * z + x).expect("small"));
            }
        }
        grid
    }

    /// Behaviour: `GridRect` of a rectangle of cells answers exactly the tracts under it: as many values as tracts,
    /// each equal to the matching value of the whole map `Grid` answers, with the map's tract shift; a rectangle
    /// clipped by the city edge answers its part inside, one that misses the city answers nothing.
    /// Why: a mod reads a big city page by page; a page must hold the values the whole map holds there, and only
    /// those.
    #[test]
    fn grid_rect_returns_exactly_the_subrect() {
        for (tract, rect, expect) in [
            // Tracts of 2 cells: cells 2..=7 × 4..=5 are tracts 1..=3 × 2.
            (2, CellRect { x0: 2, z0: 4, x1: 7, z1: 5 }, (1, 2, 3, 1)),
            // Tracts of 1 cell.
            (1, CellRect { x0: 3, z0: 1, x1: 4, z1: 3 }, (3, 1, 2, 3)),
            // Clipped by the east and south edges of a 16-cell city.
            (4, CellRect { x0: 9, z0: 13, x1: 40, z1: 30 }, (2, 3, 2, 1)),
        ] {
            let grid = numbered(16, tract);
            let put = |v: u8, out: &mut Vec<u8>| out.push(v);
            let whole = tracts(Some(Rc::clone(&grid)), Value::U8, put, Window::Whole).expect("the whole map");
            let part = tracts(Some(Rc::clone(&grid)), Value::U8, put, Window::Cells(rect)).expect("the rectangle");
            let (x0, z0, width, height) = expect;
            assert_eq!((part.width(), part.height(), part.tract_shift()), (width, height, whole.tract_shift()));
            assert_eq!(part.bytes().len(), (width * height) as usize, "{rect:?}: only the tracts under it");
            for z in 0..height {
                for x in 0..width {
                    assert_eq!(part.get_f32(x, z), whole.get_f32(x0 + x, z0 + z), "{rect:?} tract ({x}, {z})");
                }
            }
        }
        let grid = numbered(16, 2);
        let outside = Window::Cells(CellRect { x0: 16, z0: 0, x1: 20, z1: 3 });
        assert!(tracts(Some(grid), Value::U8, |v, out| out.push(v), outside).is_none());
    }

    /// Behaviour: a one-byte map of a 1024-cell city (1 MiB, past `MAX_GRID_BYTES`) is not given whole, yet each of
    /// its 16 blocks of `GRID_PAGE_CELLS` cells is given by one rectangle read, holding exactly the values there.
    /// Why: the grid page notice compares such a map block by block (`av-mods` `runtime/grid_pages.rs`); this is the
    /// host half it relies on.
    #[test]
    fn a_map_past_the_whole_read_cap_is_read_block_by_block() {
        struct City;
        impl av_lib::sim_grid::SimGridCity for City {
            fn cell_count_x(&self) -> i32 {
                1024
            }
            fn cell_count_z(&self) -> i32 {
                1024
            }
            fn cell_width_x(&self) -> f32 {
                16.0
            }
            fn cell_width_z(&self) -> f32 {
                16.0
            }
        }
        let value = |x: i32, z: i32| u8::try_from((x * 7 + z * 13) % 251).expect("small");
        let grid = av_lib::SimGrid::<u8>::new();
        grid.set_tract_size_on(1, &City);
        for z in 0..1024 {
            for x in 0..1024 {
                grid.set_tract_value(x, z, value(x, z));
            }
        }
        let grid: Rc<dyn SimGridInterface<u8>> = grid;
        assert!(bytes_of(Some(Rc::clone(&grid)), Window::Whole).is_none(), "1 MiB is past the whole read cap");
        let side = i32::try_from(GRID_PAGE_CELLS).expect("small");
        for block in 0..16 {
            let (x0, z0) = ((block % 4) * side, (block / 4) * side);
            let rect = CellRect { x0, z0, x1: x0 + side - 1, z1: z0 + side - 1 };
            let part = bytes_of(Some(Rc::clone(&grid)), Window::Cells(rect)).expect("a block");
            assert_eq!((part.width(), part.height()), (GRID_PAGE_CELLS, GRID_PAGE_CELLS));
            for (at, got) in part.bytes().iter().enumerate() {
                let at = i32::try_from(at).expect("small");
                assert_eq!(*got, value(x0 + at % side, z0 + at / side), "block {block} value {at}");
            }
        }
    }

    #[test]
    fn with_no_city_the_map_reads_are_empty() {
        assert_eq!(grid(Map::Crime), QueryReply::Grid(None));
        let rect = CellRect { x0: 0, z0: 0, x1: 15, z1: 15 };
        assert_eq!(grid_rect(Map::Crime, rect), QueryReply::GridRect(None));
        assert_eq!(height_field(CellRect { x0: 0, z0: 0, x1: 1, z1: 1 }), QueryReply::Unsupported);
        assert_eq!(sea_level(), QueryReply::Unsupported);
    }
}
