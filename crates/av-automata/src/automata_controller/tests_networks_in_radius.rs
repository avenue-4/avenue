//! Behaviour: `GetNetworksInRadius` reads the network occupant at offset zero of each `TileInfo` for every traffic tile in the ring and keeps the cells whose occupant has the flags.
//! The read is a plain memory load with no hook. An earlier version went through a thread-local reader that production never installed, so the first generator of a real city panicked with "`set_tile_occupant_of`" (B0283).
//! This test drives the production body (`spCity`, `GetTrafficNetwork`, `SafeGetTileInfoAtCell`) with nothing installed.
use super::*;
use av_iface::prelude::ctx;

/// A network occupant that carries every network flag.
struct Occ;
impl Object for Occ {}
impl FakeNetworkOccupantInterface for Occ {
    fn has_any_network_flag(&self, _flags: u32) -> bool {
        true
    }
}

/// A traffic network map whose every cell holds the same tile.
struct Net(Rc<dyn av_iface::TrafficTileInfo>);
impl Object for Net {}
impl FakeTrafficNetworkMapInterface for Net {
    fn safe_get_tile_info_at_cell(&self, _x: i32, _z: i32) -> Option<Rc<av_iface::TrafficNetworkMap_TileInfo>> {
        Some(self.0.clone())
    }
}

/// A city that only knows its traffic network.
struct City(Rc<dyn TrafficNetworkMapInterface>);
impl Object for City {}
impl FakeCityInterface for City {
    fn get_traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        Some(self.0.clone())
    }
}

struct Tile(Rc<dyn NetworkOccupantInterface>);
impl av_iface::TrafficTileInfo for Tile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Some(self.0.clone())
    }
    fn automata(&self) -> Vec<Rc<av_iface::TrafficAutomaton>> {
        unreachable!()
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        unreachable!()
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!()
    }
    fn next(&self) -> Option<Rc<dyn av_iface::TrafficTileInfo>> {
        unreachable!()
    }
}

#[test]
fn get_networks_in_radius_reads_tile_occupant_without_a_hook() {
    let tile: Rc<dyn av_iface::TrafficTileInfo> = Rc::new(Tile(Rc::new(Occ)));
    let city = Rc::new(City(Rc::new(Net(tile))));
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    let mut t = ControllerTemplate::new_generator();
    t.controller_type = CONTROLLER_TYPE_GENERATOR;
    t.radius = 32.0;
    t.ext = Some(ControllerTemplateExt::Generator(GeneratorTemplateExt { radius: 32.0, ..Default::default() }));
    let g = AutomataGenerator::zeroed(0);
    *g.base.template.borrow_mut() = Some(Rc::new(t));
    g.base.put_position([160.0, 0.0, 160.0]);
    g.base.put_flags(0x20);
    let mut out = Vec::new();
    g.get_networks_in_radius(&mut out, 1);
    ctx().set_city(None);
    // The generator sits at (160, 160), i.e. cell (10, 10) with 16-unit cells, and its outer radius is
    // 32 units (2 cells), so the outer box spans cells 8..=12 in x and z: 5 * 5 = 25 cells. The inner
    // box is the single cell (10, 10) (the minimum radius equals the outer one, so it is not grown),
    // and a cell is only left out when it lies strictly inside the inner box, which a one-cell box
    // has no room for. Every tile has a flagged occupant, so all 25 cells come back.
    assert_eq!(out.len(), 25, "every tile has a flagged occupant: the whole outer box must come back");
    let want: Vec<GridPoint<i32>> = (8..=12).flat_map(|z| (8..=12).map(move |x| GridPoint { x, y: z })).collect();
    assert_eq!(out, want, "cells come back row by row, from the lowest z and x");
}
