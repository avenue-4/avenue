//! Neighbor connections and deals: NeighborsSimulatorInterface (NeighborsSimulator),
//! NeighborConnectionInterface (NeighborConnection) and NeighborDealInterface (NeighborDeal).

use super::{City, R};
use crate::{leaf_diff, snapshot};

/// A neighbor connection (NeighborConnectionInterface).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConnectionInfo {
    /// Connection type, valid range 1..=12. The simulator only uses 2..6, 8..10 and 12 (see isc4_neighbors_simulator.rs).
    pub kind: i32,
    /// The city's edge cell where the connection attaches.
    pub x: i32,
    pub z: i32,
    /// The region cell on the other side of the connection.
    pub other_x: i32,
    pub other_z: i32,
    /// Whether the connection is currently active.
    pub active: bool,
}

/// A neighbor deal (NeighborDealInterface).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DealInfo {
    /// Deal type. Odd values are income deals and even values are expense deals.
    pub kind: i32,
    /// The deal's amount.
    pub amount: i32,
    /// The portion of the deal's amount already used.
    pub amount_used: i32,
    /// The deal's cost.
    pub cost: i64,
    /// The deal's flags.
    pub flags: i32,
    /// The region cell on the city side of the connection.
    pub city_x: i32,
    pub city_z: i32,
    /// The region cell on the other side of the deal's connection.
    pub other_x: i32,
    pub other_z: i32,
}

leaf_diff!(ConnectionInfo, DealInfo);

snapshot! {
    /// Neighbor connections and deals of the city.
    pub struct NeighborsState {
        /// All connections, in sorted order.
        pub connections: Vec<ConnectionInfo>,
        /// Number of connections per connection type (index = type, 0..=12).
        pub connections_by_kind: Vec<u32>,
        /// All deals, in sorted order.
        pub deals: Vec<DealInfo>,
        /// Total monthly income from neighbour deals.
        pub monthly_deal_income: i64,
        /// Total monthly expense from neighbour deals.
        pub monthly_deal_expense: i64,
    }
}

impl City {
    /// Returns every connection with its fields decoded, in sorted order.
    pub fn connections(&self) -> R<Vec<ConnectionInfo>> {
        let ns = self.get("neighbors simulator", |c| c.get_neighbors_simulator())?;
        let mut raw = Vec::new();
        ns.get_all_connections(&mut raw);
        let mut out: Vec<ConnectionInfo> = raw
            .iter()
            .map(|c| {
                let (mut x, mut z, mut ox, mut oz) = (0, 0, 0, 0);
                c.get_connection_cell(&mut x, &mut z);
                c.get_region_cell_on_other_side_of_connection(&mut ox, &mut oz);
                ConnectionInfo { kind: c.get_type(), x, z, other_x: ox, other_z: oz, active: c.get_is_active() }
            })
            .collect();
        out.sort();
        Ok(out)
    }

    /// Whether a connection of `kind` (the raw connection type) exists at cell (x, z).
    pub fn has_connection(&self, kind: u32, x: i32, z: i32) -> R<bool> {
        let ns = self.get("neighbors simulator", |c| c.get_neighbors_simulator())?;
        Ok(ns.has_connection(av_iface::NeighborsSimulator_ConnectionType(kind), x, z))
    }

    /// Returns every deal with its fields decoded, in sorted order.
    pub fn deals(&self) -> R<Vec<DealInfo>> {
        let ns = self.get("neighbors simulator", |c| c.get_neighbors_simulator())?;
        let mut raw = Vec::new();
        ns.find_deals_all(&mut raw);
        let mut out: Vec<DealInfo> = raw
            .iter()
            .map(|d| {
                let (mut cx, mut cz, mut ox, mut oz) = (0, 0, 0, 0);
                d.get_region_cell_on_city_side_of_connection(&mut cx, &mut cz);
                d.get_region_cell_on_other_side_of_connection(&mut ox, &mut oz);
                DealInfo {
                    kind: d.get_type(),
                    amount: d.get_amount(),
                    amount_used: d.get_amount_used(),
                    cost: d.get_cost(),
                    flags: d.get_flags(),
                    city_x: cx,
                    city_z: cz,
                    other_x: ox,
                    other_z: oz,
                }
            })
            .collect();
        out.sort();
        Ok(out)
    }

    /// Neighbor connections and deals of the city.
    pub fn neighbors(&self) -> R<NeighborsState> {
        let ns = self.get("neighbors simulator", |c| c.get_neighbors_simulator())?;
        let connections = self.connections()?;
        let mut by_kind = vec![0u32; 13];
        for c in &connections {
            let k = c.kind;
            if !(0..=12).contains(&k) {
                return Err(format!("connection type {k} outside 0..=12"));
            }
            by_kind[k as usize] += 1;
        }
        Ok(NeighborsState {
            connections,
            connections_by_kind: by_kind,
            deals: self.deals()?,
            monthly_deal_income: ns.get_total_monthly_neighbor_deal_income(),
            monthly_deal_expense: ns.get_total_monthly_neighbor_deal_expense(),
        })
    }
}
