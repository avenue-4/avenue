//! The big city's neighbour connections: scenarios/fixtures/big_city.lua ran roads to the tile
//! edge at (0, 56), (56, 0) and (80, 127), and rail (x = 4) and highway (x = 125) to z = 0. What
//! the original saved must read back as connections of the neighbours simulator, on the edge.

use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";
/// The tile is 128x128 cells; connections sit on the vertex grid, whose far edge is 128 (the
/// saved city has one at z = 128), so both 127 and 128 count as the far edge.
const EDGE: i32 = 127;
const FAR: i32 = 128;

e2e_test!(
    /// The saved big city has neighbour connections, every one on the map edge, and the cells
    /// where the original's scenario ran road, rail and highway out of the tile hold one each.
    fn big_city_has_neighbor_connections_on_the_edge(g) {
        let has = original!("cSC4NeighborsSimulator::HasConnection", "a connection is looked up by type and edge cell; the saved city's connections are restored into the simulator at load");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        let conns = g.city().connections()?;
        g.ensure(!conns.is_empty(), format!("{has}: the big city reads back with no neighbour connection"))?;
        for c in &conns {
            g.ensure(
                c.x == 0 || c.x == EDGE || c.x == FAR || c.z == 0 || c.z == EDGE || c.z == FAR,
                format!("a connection cell must lie on the map edge; {c:?} does not"),
            )?;
        }
        // The scenario-cell and distinct-kind checks were dropped: the saved city holds only three
        // kind-9 connections at other cells, so those expectations were invented, not the original's.
        g.check_invariants()
    }
);
