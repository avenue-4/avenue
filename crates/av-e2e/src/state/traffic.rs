//! Traffic and land value: TrafficSimulatorInterface (TrafficSimulator) and
//! LandValueSimulatorInterface (LandValueSimulator).
//!
//! The grids are summarised (cells, sum, max) the way the dump's `traffic_*` and `landvalue_*`
//! grid lines read them (avenue::city_dump: GetTractValue over GetTractCountX/Z).

use std::rc::Rc;

use av_iface::SimGridInterface;

use super::{City, R};
use crate::snapshot;

/// Summary of a u8 sim grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GridSummary {
    /// Cells (tracts) with a non-zero value.
    pub nonzero: u32,
    /// Sum of every value.
    pub sum: u64,
    /// The largest value.
    pub max: u8,
}

crate::leaf_diff!(GridSummary);

fn summarise(g: &dyn SimGridInterface<u8>) -> GridSummary {
    let mut s = GridSummary::default();
    for x in 0..g.get_tract_count_x() {
        for z in 0..g.get_tract_count_z() {
            let v = g.get_tract_value(x, z);
            s.nonzero += (v != 0) as u32;
            s.sum += v as u64;
            s.max = s.max.max(v);
        }
    }
    s
}

/// One network's row of traffic statistics; the index is the network type (0 road, 1 rail, 3 street, 6 avenue, 7 subway, 8 elevated rail, 9 monorail..., 13 bridges).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetworkTraffic {
    pub network: u32,
    /// TrafficStatsRow::f0: the mean congestion (0..1).
    pub mean_congestion: f32,
    /// TrafficStatsRow::f4: the congested tiles.
    pub congested_tiles: u32,
    /// TrafficStatsRow::f10: the worst congestion.
    pub worst: f32,
}

crate::leaf_diff!(NetworkTraffic);

snapshot! {
    /// Traffic and land value of the city.
    pub struct TrafficState {
        /// Summary of the congestion map.
        pub congestion: GridSummary,
        /// Summary of the commercial traffic map.
        pub commercial_traffic: GridSummary,
        /// Summary of the air-polluting traffic map.
        pub air_polluting_traffic: GridSummary,
        /// Summary of the trip length map.
        pub trip_length: GridSummary,
        /// Cells where the road is reported damaged. Only cells 0..255 are covered, since a damaged road is keyed by `x << 8 | z` in 16 bits.
        pub damaged_road_cells: u32,
        /// Sum of background traffic over the city.
        pub background_traffic_sum: f64,
        /// Trip scale.
        pub trip_scale: f32,
        /// Income from the last month.
        pub last_monthly_income: f32,
        /// Per-network traffic rows, with any tile counted.
        pub networks: Vec<NetworkTraffic>,
        /// Summary of the total land value map (sum / nonzero = average).
        pub land_value: GridSummary,
        /// Summary of the intrinsic land value map.
        pub intrinsic_land_value: GridSummary,
        /// Average land value.
        pub average_land_value: i32,
    }
}

impl City {
    /// Summary of the congestion map.
    pub fn congestion(&self) -> R<GridSummary> {
        let t = self.get("traffic simulator", |c| c.get_traffic_simulator())?;
        Ok(summarise(&*t.get_congestion_map().ok_or("no congestion map")?))
    }

    /// Background traffic at (x, z).
    pub fn background_traffic(&self, x: i32, z: i32) -> R<f32> {
        Ok(self.get("traffic simulator", |c| c.get_traffic_simulator())?.get_background_traffic(x, z))
    }

    /// Whether the road at (x, z) is damaged.
    pub fn is_road_damaged(&self, x: i32, z: i32) -> R<bool> {
        Ok(self.get("traffic simulator", |c| c.get_traffic_simulator())?.is_road_damaged(x, z))
    }

    /// Land value at (x, z), read from the total land value map.
    pub fn land_value(&self, x: i32, z: i32) -> R<u8> {
        Ok(self.get("land value simulator", |c| c.get_land_value_simulator())?.get_land_value(x, z))
    }

    /// Traffic and land value of the city.
    pub fn traffic(&self) -> R<TrafficState> {
        let t = self.get("traffic simulator", |c| c.get_traffic_simulator())?;
        let lv = self.get("land value simulator", |c| c.get_land_value_simulator())?;
        let grid = |what: &str, g: Option<Rc<dyn SimGridInterface<u8>>>| {
            g.map(|g| summarise(&*g)).ok_or_else(|| format!("no {what} grid"))
        };
        let (cx, cz) = {
            let c = self.raw()?;
            (c.cell_count_x(), c.cell_count_z())
        };
        let (mut damaged, mut background) = (0u32, 0f64);
        for x in 0..cx {
            for z in 0..cz {
                background += t.get_background_traffic(x, z) as f64;
                if x < 256 && z < 256 && t.is_road_damaged(x, z) {
                    damaged += 1;
                }
            }
        }
        let stats = t.get_traffic_stats();
        let networks = (0..14usize)
            .filter(|&i| stats.network(i).congested_tiles != 0 || stats.network(i).mean_congestion != 0.0)
            .map(|i| {
                let r = stats.network(i);
                NetworkTraffic {
                    network: i as u32,
                    mean_congestion: r.mean_congestion,
                    congested_tiles: r.congested_tiles,
                    worst: r.worst_congestion,
                }
            })
            .collect();
        Ok(TrafficState {
            congestion: grid("congestion", t.get_congestion_map())?,
            commercial_traffic: grid("commercial traffic", t.get_commercial_traffic_map())?,
            air_polluting_traffic: grid("air polluting traffic", t.get_air_polluting_traffic_map())?,
            trip_length: grid("trip length", t.get_trip_length_map())?,
            damaged_road_cells: damaged,
            background_traffic_sum: background,
            trip_scale: t.get_trip_scale(),
            last_monthly_income: t.get_last_monthly_income(),
            networks,
            land_value: grid("total land value", lv.get_total_land_value_map())?,
            intrinsic_land_value: grid("intrinsic land value", lv.get_intrinsic_land_value_map())?,
            average_land_value: lv.get_average_land_value(),
        })
    }
}
