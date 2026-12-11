//! The city read cell by cell, for drawing maps of it: the terrain's heights and water, the zone grid, the network
//! pieces by type, the lots, the simulators' per-tract grids and the ground under the camera's view.
//!
//! Everything is read from the sources the classic minimap and data views read: the terrain's vertex altitudes and
//! water depths, the zone manager, the occupant manager's network pieces, the lot manager, the simulators' maps, the
//! data view exemplars and the renderer's camera. The QA tools' `city_map` and the HTML HUD's minimap both read the
//! city through this module.

use std::ops::Range;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::*;
use framework::cast::*;

/// One network piece of a cell: a cell holds one per network type it carries (a road crossing a rail is two).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct NetworkPiece {
    pub x: u32,
    pub z: u32,
    /// The network type: 0 road, 1 rail, 2 elevated highway, 3 street, 4 pipe, 5 power line, 6 avenue, 7 subway,
    /// 8 light rail, 9 monorail, 10 one-way road, 11 dirt road, 12 ground highway.
    pub kind: u32,
    /// The piece's edge configuration for that type: one byte per side of the cell, 0 where nothing connects.
    pub edges: u32,
}

/// One lot: its cells and what stands on it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LotInfo {
    /// The first and last cell, `[x1, z1, x2, z2]`.
    pub rect: [i32; 4],
    /// The lot's zone type (the zone grid's numbering).
    pub zone: i32,
    /// The occupants' wealth, 0 none, 1 low, 2 medium, 3 high.
    pub wealth: u32,
    /// The lot's habitation state.
    pub state: u32,
    /// Whether a building stands on it.
    pub built: bool,
    /// The building's kind when it is not a zoned building: park, landmark, civic, utility or transport; else empty.
    pub kind: &'static str,
}

/// A data view of the city: one value a tract, a tract being a square of cells.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MapLayer {
    pub name: String,
    /// Tracts along x and z.
    pub tracts: (u32, u32),
    /// The values, 0..255, rows of x for each z.
    pub values: Vec<u8>,
}

/// The city read cell by cell, enough to draw a minimap outside the game. Grids are flat, a row of x for each z.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CityMap {
    pub name: String,
    /// Cells along x and z.
    pub cells: (u32, u32),
    /// The city's size in world units (16 a cell).
    pub size: (f32, f32),
    pub sea_level: f32,
    /// The view's quarter turn, 0..3, and its zoom, 1 (farthest) to 6.
    pub rotation: i32,
    pub zoom: i32,
    /// Terrain altitude of every vertex, `(cells.0 + 1) * (cells.1 + 1)` values.
    pub altitude: Vec<f32>,
    /// Water depth of every vertex, the same layout.
    pub water: Vec<f32>,
    /// Zone type of every cell: 0 none, 1..3 residential low/medium/high density, 4..6 commercial, 7 agriculture,
    /// 8 and 9 industrial medium and high density, 10 military, 11 airport, 12 seaport, 13 spaceport, 14 landfill,
    /// 15 a building placed without a zone.
    pub zones: Vec<i32>,
    pub networks: Vec<NetworkPiece>,
    pub lots: Vec<LotInfo>,
    pub layers: Vec<MapLayer>,
    /// The ground under the view's four corners, `[x, z]` in world units, clockwise from the top left; none when the
    /// view is not up.
    pub view: Option<[[f32; 2]; 4]>,
}

/// The occupant type of a network piece.
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772_bf98;
/// The occupant type of a building.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// The network types a piece's flags carry, one bit each (bit n = type n).
const NETWORK_TYPES: u32 = 13;
/// The occupant groups that name a building that is not a zoned one, the first match wins.
const BUILDING_KINDS: [(u32, &str); 5] =
    [(0x1006, "park"), (0x150a, "landmark"), (0x1005, "civic"), (0x1004, "utility"), (0x1003, "transport")];

/// Reads the whole city: what `city_map` writes.
pub fn read() -> Result<CityMap, String> {
    let mut map = header()?;
    read_terrain(&mut map);
    let (cx, cz) = (map.cells.0.cast_signed(), map.cells.1.cast_signed());
    map.zones = zones(cx, cz);
    map.networks = networks(cx, cz);
    map.lots = lots(cx, cz);
    map.layers = layers();
    if let Some((rotation, zoom)) = camera() {
        map.rotation = rotation;
        map.zoom = zoom;
    }
    map.view = view_corners();
    Ok(map)
}

/// The city's name, cell counts, size and sea level, with no grid read yet.
pub fn header() -> Result<CityMap, String> {
    let city = ctx().try_city().ok_or("no city (enter a city first)")?;
    let terrain = ctx().try_terrain().ok_or("the city has no terrain yet")?;
    let (cx, cz) = (terrain.cell_count_x(), terrain.cell_count_z());
    if cx <= 0 || cz <= 0 {
        return Err("the city has no cells".into());
    }
    let mut map = CityMap::default();
    let mut name = framework::string::EngineString::new();
    city.get_city_name(&mut name);
    name.as_str().clone_into(&mut map.name);
    map.cells = (cx.cast_unsigned(), cz.cast_unsigned());
    map.size = (city.size_x(), city.size_z());
    map.sea_level = terrain.get_sea_level();
    Ok(map)
}

/// Fills the map's vertex altitudes and water depths from the terrain.
pub fn read_terrain(map: &mut CityMap) {
    let Some(terrain) = ctx().try_terrain() else { return };
    let (cx, cz) = (map.cells.0.cast_signed(), map.cells.1.cast_signed());
    let row = cx + 1;
    let vertices = usize::try_from(row * (cz + 1)).unwrap_or(0);
    let all = GridRect { x1: 0, y1: 0, x2: cx, y2: cz };
    map.altitude = vec![0.0; vertices];
    terrain.get_altitudes(&all, &mut map.altitude, i64::from(row), 1);
    map.water = vec![0.0; vertices];
    terrain.get_water_depths(&all, &mut map.water, i64::from(row), 1);
}

/// The zone type of every cell, a row of x for each z; empty when the city has no zone manager.
#[must_use]
pub fn zones(cx: i32, cz: i32) -> Vec<i32> {
    zones_in(cx, 0..cz)
}

/// The zone type of every cell of the rows `rows` of a city `cx` cells wide, a row of x for each z; empty when the
/// city has no zone manager.
#[must_use]
pub fn zones_in(cx: i32, rows: Range<i32>) -> Vec<i32> {
    let Some(zones) = ctx().try_zone_manager() else { return Vec::new() };
    rows.flat_map(|z| (0..cx).map(move |x| (x, z))).map(|(x, z)| zones.get_zone_type(x, z)).collect()
}

/// Every network piece of the city, one per cell and type it carries, sorted by row, column and type.
#[must_use]
pub fn networks(cx: i32, cz: i32) -> Vec<NetworkPiece> {
    networks_in(cx, cz, 0..cz)
}

/// The network pieces on the rows `rows` of a city `cx` by `cz` cells, one per cell and type, sorted by row,
/// column and type.
#[must_use]
pub fn networks_in(cx: i32, cz: i32, rows: Range<i32>) -> Vec<NetworkPiece> {
    let Some(om) = ctx().try_occupant_manager() else { return Vec::new() };
    let rows = rows.start.max(0)..rows.end.min(cz);
    if rows.is_empty() || cx <= 0 {
        return Vec::new();
    }
    let (first, last) = ([0, rows.start], [cx - 1, rows.end - 1]);
    let mut found: Vec<Rc<dyn OccupantInterface>> = Vec::new();
    om.get_occupants_by_standard_city_cells(&mut found, Some(&first), Some(&last), OCCUPANT_TYPE_NETWORK, u32::MAX);
    let mut pieces = Vec::new();
    // An occupant over several cells comes once a cell: each piece is kept once, the first time it is seen.
    let mut seen = std::collections::HashSet::new();
    for occupant in &found {
        let Some(net) = occupant.as_network_occupant() else { continue };
        let (mut x, mut z) = (0u32, 0u32);
        net.get_occupied_cell(&mut x, &mut z);
        if x >= cx.cast_unsigned() || !rows.contains(&z.cast_signed()) {
            continue;
        }
        let flags = net.get_network_flag();
        for kind in (0..NETWORK_TYPES).filter(|t| flags & (1 << t) != 0) {
            let edges = net.get_edge_types_flag(NetworkManager_eNetworkType(kind)).cast_unsigned();
            let piece = NetworkPiece { x, z, kind, edges };
            if seen.insert(piece) {
                pieces.push(piece);
            }
        }
    }
    om.release_occupant_list(&mut found);
    pieces.sort_by_key(|p| (p.z, p.x, p.kind));
    pieces
}

/// Every lot of the city.
#[must_use]
pub fn lots(cx: i32, cz: i32) -> Vec<LotInfo> {
    lots_in(cx, 0..cz)
}

/// The lots whose place (the cell the lot manager keeps them at) is on the rows `rows` of a city `cx` cells wide:
/// reading the city a band of rows at a time gives each lot once.
#[must_use]
pub fn lots_in(cx: i32, rows: Range<i32>) -> Vec<LotInfo> {
    let Some(lm) = ctx().try_lot_manager() else { return Vec::new() };
    if rows.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    lm.get_lots_in_cell_rect(&mut found, 0, rows.start, cx - 1, rows.end - 1, true);
    found
        .iter()
        .map(|lot| {
            let mut r = GridRect::default();
            lot.get_bounding_rect(&mut r);
            let building = lot.get_building();
            let kind = building
                .as_ref()
                .map(|b| b.as_occupant())
                .and_then(|o| BUILDING_KINDS.iter().find(|(group, _)| o.is_occupant_group(*group)))
                .map_or("", |(_, kind)| kind);
            LotInfo {
                rect: [r.x1, r.y1, r.x2, r.y2],
                zone: lot.get_zone_type(),
                wealth: lot.get_occupant_wealth().0,
                state: lot.get_state().0,
                built: building.is_some(),
                kind,
            }
        })
        .collect()
}

/// The land value and crime simulators' maps, as `city_map` writes them.
#[must_use]
pub fn layers() -> Vec<MapLayer> {
    let land_value = ctx().try_land_value_sim().and_then(|s| s.get_total_land_value_map());
    let crime = ctx().try_crime_sim().and_then(|s| s.get_crime_grid());
    [("Land value", land_value), ("Crime", crime)]
        .into_iter()
        .filter_map(|(name, grid)| layer(name, grid.as_ref()?))
        .collect()
}

/// A simulator map as a data view.
fn layer(name: &str, grid: &Rc<dyn SimGridInterface<u8>>) -> Option<MapLayer> {
    let (values, tracts) = tract_values(grid, |v| v)?;
    Some(MapLayer { name: name.to_owned(), tracts, values })
}

/// Every tract of a simulator grid turned into a byte, a row of x for each z, and the tract counts.
fn tract_values<T: 'static>(
    grid: &Rc<dyn SimGridInterface<T>>,
    byte: impl Fn(T) -> u8,
) -> Option<(Vec<u8>, (u32, u32))> {
    let (tx, tz) = (grid.get_tract_count_x(), grid.get_tract_count_z());
    if tx <= 0 || tz <= 0 {
        return None;
    }
    let values = (0..tz).flat_map(|z| (0..tx).map(move |x| (x, z))).map(|(x, z)| byte(grid.get_tract_value(x, z)));
    Some((values.collect(), (tx.cast_unsigned(), tz.cast_unsigned())))
}

/// The camera's quarter turn (0..3) and zoom (1, the farthest, to 6); none without a renderer.
#[must_use]
pub fn camera() -> Option<(i32, i32)> {
    let control = ctx().try_renderer()?.get_camera_control()?;
    Some((control.get_rotation(), control.get_zoom() + 1))
}

/// The camera's eye rays through the city view's four corner pixels, clockwise from the top left: origin and
/// direction of each. They only change when the camera moves.
#[must_use]
pub fn view_rays() -> Option<[([f32; 3], [f32; 3]); 4]> {
    let camera = ctx().try_renderer()?.get_camera()?;
    let view = ctx().try_view3d_win()?;
    let (w, h) = ((view.get_w() - 1).to_f32_lossy(), (view.get_h() - 1).to_f32_lossy());
    let mut rays = [([0f32; 3], [0f32; 3]); 4];
    for (ray, corner) in rays.iter_mut().zip([[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]) {
        *ray = camera.borrow_mut().eye_ray(corner);
    }
    Some(rays)
}

/// The ground under the four rays, `[x, z]` in world units: where the terrain picks them, as the classic minimap
/// finds the corners of its view outline.
#[must_use]
pub fn ground_under(rays: &[([f32; 3], [f32; 3]); 4]) -> Option<[[f32; 2]; 4]> {
    let renderer = ctx().try_renderer()?;
    let mut corners = [[0f32; 2]; 4];
    for (corner, (origin, dir)) in corners.iter_mut().zip(rays) {
        let mut hit = [0f32; 3];
        renderer.pick_terrain_always(origin, dir, &mut hit, true);
        *corner = [hit[0], hit[2]];
    }
    Some(corners)
}

/// The ground under the city view's four corners: the camera's eye ray through each corner pixel, picked against
/// the terrain.
#[must_use]
pub fn view_corners() -> Option<[[f32; 2]; 4]> {
    ground_under(&view_rays()?)
}

// ---- Data views ----------------------------------------------------------------------------------------------------

/// Resource key parts of a data view exemplar; its instance is the map view's current view instance.
const DATA_VIEW_TYPE: u32 = 0x6534_284a;
const DATA_VIEW_GROUP: u32 = 0x690f_693f;
/// Data view exemplar properties: the colour ramp (index and colour pairs), the grid the view paints, the scale
/// divisor of its 16-bit grids and the developer map mode of its desirability grids.
const PROP_COLOR_RAMP: u32 = 0x4a0b_47e4;
const PROP_GRID_VIEW: u32 = 0x4a0b_47e5;
const PROP_SCALE_DIVISOR: u32 = 0x4a0b_47ec;
const PROP_GRID_MODE: u32 = 0x4a0b_47ed;
/// The variant types of a list of unsigned and of signed 32-bit values.
const UINT32_LIST: u32 = 0x8006;
const SINT32_LIST: u32 = 0x8007;
/// The developer types of the desirability grids, by grid view from 64 on.
const DEVELOPER_TYPES: [u32; 12] =
    [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300, 0x4400];

/// What a data view paints on the map: one colour index (0..255) a tract, and the view's colour ramp.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DataGrid {
    /// The grid the view paints, the number the classic map view's update switches on.
    pub grid_view: u32,
    /// Tracts along x and z.
    pub tracts: (u32, u32),
    /// The colour index of every tract, a row of x for each z.
    pub values: Vec<u8>,
    /// The view's colour ramp: `(index, 0xAARRGGBB)` stops in rising index order.
    pub ramp: Vec<(u8, u32)>,
}

/// The single value of an exemplar property, converted to unsigned (the first one of a list); none when the
/// exemplar does not have it or it does not convert. Single values keep no count, so [`property_values`] does not
/// see them.
fn property_value(holder: &dyn PropertyHolderInterface, id: u32) -> Option<u32> {
    if let Some(&first) = property_values(holder, id).first() {
        return Some(first);
    }
    let value = holder.get_property(id)?.get_property_value();
    let mut out = 0;
    (value.get_val_uint32(&mut out) != 0).then_some(out)
}

/// The values of an exemplar property holding a list of unsigned values; empty when the exemplar does not have
/// it or it is not such a list.
fn property_values(holder: &dyn PropertyHolderInterface, id: u32) -> Vec<u32> {
    let Some(property) = holder.get_property(id) else { return Vec::new() };
    let value = property.get_property_value();
    if !matches!(value.get_type(), UINT32_LIST | SINT32_LIST) {
        return Vec::new();
    }
    let (data, count) = (value.ref_uint32(), value.get_count() as usize);
    if data.is_null() || count == 0 {
        return Vec::new();
    }
    // SAFETY: the variant holds `count` values at `data`.
    unsafe { std::slice::from_raw_parts(data, count) }.to_vec()
}

/// The `(index, colour)` stops of a colour ramp property (index and colour pairs), sorted by index.
#[must_use]
pub fn ramp_stops(values: &[u32]) -> Vec<(u8, u32)> {
    let mut stops: Vec<(u8, u32)> =
        values.as_chunks::<2>().0.iter().map(|[index, colour]| ((*index).min(255).trunc::<u8>(), *colour)).collect();
    stops.sort_by_key(|s| s.0);
    stops
}

/// A 16-bit signed value as the classic map view turns it into a colour index: scaled by `scale` (a 16.16 factor)
/// and centred on 128, saturating.
#[must_use]
pub fn signed16_index(value: i16, scale: i64) -> u8 {
    let v = ((scale.wrapping_mul(i64::from(value)).cast_unsigned()) >> 16).trunc::<u32>();
    let b = v.wrapping_add(128);
    if b > 255 { ((-129i32).wrapping_sub(v.cast_signed()) >> 31).trunc::<u8>() } else { b.trunc::<u8>() }
}

/// A 16-bit unsigned value as the classic map view turns it into a colour index: scaled by `scale` (a 16.16
/// factor), saturating at 255.
#[must_use]
pub fn unsigned16_index(value: u16, scale: u64) -> u8 {
    let v = (scale.wrapping_mul(u64::from(value)) >> 16).trunc::<u32>();
    if v >= 255 { 0xff } else { v.trunc::<u8>() }
}

/// The scale factors of a view's 16-bit grids from its scale divisor (none: 256, a factor of 1/256).
#[must_use]
pub fn scales(divisor: Option<u32>) -> (u64, i64) {
    match divisor {
        Some(d) if d.wrapping_sub(2) <= 0x00ff_fffd => {
            (u64::from(0x00ff_ff00 / d), i64::from((0x007f_ff00i64 / i64::from(d.cast_signed())).trunc::<i32>()))
        }
        _ => (256, 256),
    }
}

/// What a data view exemplar says about the picture it paints.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewSettings {
    /// The grid the view paints, the number the classic map view's update switches on.
    pub grid_view: u32,
    /// The view's colour ramp: `(index, 0xAARRGGBB)` stops in rising index order.
    pub ramp: Vec<(u8, u32)>,
    /// The scale divisor of its 16-bit grids, if it gives one.
    pub divisor: Option<u32>,
    /// The developer map mode of its desirability grids (1 when it gives none).
    pub mode: u32,
}

/// The settings of the data view exemplar of the map view's view `instance`; none when there is no such exemplar or
/// it names no grid.
#[must_use]
pub fn view_settings(instance: u32) -> Option<ViewSettings> {
    let key =
        av_iface::PersistResourceKey { type_id: DATA_VIEW_TYPE, group_id: DATA_VIEW_GROUP, instance_id: instance };
    let exemplar = av_iface::sl::get_resource::<dyn ResExemplarInterface>(&key)?;
    settings_of(&*exemplar.as_isc_property_holder()?)
}

/// A data view exemplar's settings, read the way the classic map view reads them.
fn settings_of(holder: &dyn PropertyHolderInterface) -> Option<ViewSettings> {
    let grid_view = property_value(holder, PROP_GRID_VIEW)?;
    let ramp = ramp_stops(&property_values(holder, PROP_COLOR_RAMP));
    let divisor = property_value(holder, PROP_SCALE_DIVISOR);
    let mode = property_value(holder, PROP_GRID_MODE).unwrap_or(1);
    Some(ViewSettings { grid_view, ramp, divisor, mode })
}

/// What the view `settings` paint now: the grid's colour indices and the view's colours. None for a view whose
/// picture is not a per-tract grid (zones, traffic volume, growth), whose simulator is not up, or without colours.
#[must_use]
pub fn data_grid(settings: &ViewSettings) -> Option<DataGrid> {
    if settings.ramp.is_empty() {
        return None;
    }
    let (values, tracts) = grid_of(settings.grid_view, settings.divisor, settings.mode)?;
    Some(DataGrid { grid_view: settings.grid_view, tracts, values, ramp: settings.ramp.clone() })
}

/// The data view of the map view's view `instance`: the grid it paints and its colours.
#[must_use]
pub fn data_view(instance: u32) -> Option<DataGrid> {
    data_grid(&view_settings(instance)?)
}

/// The colour indices of the grid the classic map view paints for `grid_view`, as its update reads them.
fn grid_of(grid_view: u32, divisor: Option<u32>, mode: u32) -> Option<(Vec<u8>, (u32, u32))> {
    let (scale16, signed_scale16) = scales(divisor);
    let bytes = |g: Option<Rc<dyn SimGridInterface<u8>>>| tract_values(&g?, |v| v);
    let signed16 = |g: Option<Rc<dyn SimGridInterface<i16>>>| tract_values(&g?, |v| signed16_index(v, signed_scale16));
    let pollution =
        |t: u32| signed16(ctx().try_pollution_sim()?.get_pollution_grid(PollutionSimulator_PollutionType(t)));
    let quality = |hq: bool| {
        let res = ctx().try_residential_sim()?;
        let mut grid = None;
        if hq {
            res.get_average_hq_grid(&mut grid, None, None);
        } else {
            res.get_average_eq_grid(&mut grid, None, None);
        }
        tract_values(&grid?, |v: f32| framework::x86::cvttss2si(v).trunc::<u8>())
    };
    match grid_view {
        1 => tract_values(&ctx().try_aura_sim()?.get_aura_grid()?, |v: i8| v.cast_unsigned() ^ 0x80),
        2 => bytes(ctx().try_land_value_sim()?.get_total_land_value_map()),
        3 => bytes(ctx().try_police_sim()?.get_police_power_grid()),
        4 => bytes(ctx().try_crime_sim()?.get_crime_grid()),
        5 => bytes(ctx().try_fire_protection_sim()?.get_fire_protection_grid()),
        6 => bytes(ctx().try_flammability_sim()?.get_flammability_grid()),
        7 => bytes(ctx().try_power_sim()?.get_powered_grid_mut()),
        8 => pollution(0),
        24 => pollution(1),
        25 => pollution(2),
        26 => pollution(3),
        9 => bytes(ctx().try_traffic_sim()?.get_congestion_map()),
        10 => bytes(ctx().try_plumbing_sim()?.get_watered_grid()),
        12 => signed16(ctx().try_aura_sim()?.get_park_map()),
        27 => quality(false),
        28 => quality(true),
        30 => bytes(ctx().try_residential_sim()?.get_average_age_map()),
        64..=75 => {
            let kind = DEVELOPER_TYPES[(grid_view - 64).wrap::<usize>()];
            let developer = ctx()
                .try_building_development_sim()?
                .get_developer_by_type(BuildingDevelopmentSimulator_DeveloperType(kind))?;
            match mode {
                2 => tract_values(&developer.get_capacity_map()?, |v| unsigned16_index(v, scale16)),
                3 | 4 => signed16(developer.get_population_map()),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A colour ramp property is index and colour pairs; an odd last value is dropped and the stops come sorted.
    #[test]
    fn ramp_stops_pair_indices_with_colours() {
        assert_eq!(ramp_stops(&[255, 0xff00_ff00, 0, 0x8000_0000, 7]), [(0, 0x8000_0000), (255, 0xff00_ff00)]);
        assert_eq!(ramp_stops(&[300, 1]), [(255, 1)]);
        assert_eq!(ramp_stops(&[]), []);
    }

    /// A data view exemplar keeps its grid view, scale divisor and grid mode as single values and its colour ramp as
    /// a list of index and colour pairs; the classic map view's `SetDataView` reads the single values straight from
    /// the variant and the ramp from its list.
    #[test]
    fn a_view_exemplar_gives_its_grid_divisor_mode_and_ramp() {
        let holder = ::av_lib::property::PropertyHolder::new();
        holder.add_property_value(PROP_GRID_VIEW, |v| {
            v.set_val_uint32(2);
        });
        holder.add_property_value(PROP_SCALE_DIVISOR, |v| {
            v.set_val_uint32(64);
        });
        holder.add_property_value(PROP_GRID_MODE, |v| {
            v.set_val_uint32(3);
        });
        let ramp = [255, 0xff00_ff00, 0, 0xff00_0000];
        holder.add_property_value(PROP_COLOR_RAMP, |v| v.ref_uint32_2(ramp.as_ptr(), 4));
        let settings = settings_of(&holder).expect("the exemplar names a grid");
        assert_eq!(
            settings,
            ViewSettings { grid_view: 2, ramp: vec![(0, 0xff00_0000), (255, 0xff00_ff00)], divisor: Some(64), mode: 3 }
        );
        // No divisor and no mode: none and 1, as the classic's defaults.
        let plain = ::av_lib::property::PropertyHolder::new();
        plain.add_property_value(PROP_GRID_VIEW, |v| {
            v.set_val_uint32(4);
        });
        assert_eq!(settings_of(&plain), Some(ViewSettings { grid_view: 4, ramp: Vec::new(), divisor: None, mode: 1 }));
        // No grid view: the exemplar paints no grid.
        assert_eq!(settings_of(&::av_lib::property::PropertyHolder::new()), None);
    }

    /// A simulator grid is indexed `[x][z]` and counts its tracts from the city's cells shifted by the tract size;
    /// the values come out a row of x for each z, the order the picture walks.
    #[test]
    fn a_simulator_grid_gives_its_tracts_a_row_of_x_for_each_z() {
        struct City;
        impl ::av_lib::sim_grid::SimGridCity for City {
            fn cell_count_x(&self) -> i32 {
                64
            }
            fn cell_count_z(&self) -> i32 {
                32
            }
            fn cell_width_x(&self) -> f32 {
                16.0
            }
            fn cell_width_z(&self) -> f32 {
                16.0
            }
        }
        let grid = ::av_lib::sim_grid::SimGrid::<u8>::new();
        grid.set_tract_size_on(16, &City);
        grid.set_tract_value(3, 0, 30);
        grid.set_tract_value(0, 1, 1);
        grid.set_tract_value(2, 1, 21);
        let grid: Rc<dyn SimGridInterface<u8>> = grid;
        let (values, tracts) = tract_values(&grid, |v| v).expect("the grid has tracts");
        assert_eq!(tracts, (4, 2));
        assert_eq!(values, [0, 0, 0, 30, 1, 0, 21, 0]);
        // A grid the simulator has not sized yet has no tracts.
        let empty: Rc<dyn SimGridInterface<u8>> = ::av_lib::sim_grid::SimGrid::<u8>::new();
        assert_eq!(tract_values(&empty, |v| v), None);
    }

    /// The 16-bit grids become colour indices the way the classic map view scales them: a divisor sets a 16.16
    /// factor, signed values are centred on 128, and both saturate.
    #[test]
    fn sixteen_bit_grids_scale_like_the_map_view() {
        assert_eq!(scales(None), (256, 256));
        assert_eq!(scales(Some(1)), (256, 256), "a divisor under 2 is ignored");
        let (u, s) = scales(Some(256));
        assert_eq!((u, s), (0xffff, 0x7fff));
        assert_eq!(signed16_index(0, 256), 128);
        assert_eq!(signed16_index(256 * 10, 256), 138);
        assert_eq!(signed16_index(-256 * 10, 256), 118);
        assert_eq!(signed16_index(i16::MAX, 0x7fff), 255);
        assert_eq!(signed16_index(i16::MIN, 0x7fff), 0);
        assert_eq!(unsigned16_index(256 * 7, 256), 7);
        assert_eq!(unsigned16_index(u16::MAX, 0xffff), 255);
    }
}
