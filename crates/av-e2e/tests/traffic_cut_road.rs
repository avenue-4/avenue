//! Traffic over a cut road: the bulldozer removes the road cells that join an industrial block to
//! the rest of the Traffic template's grid, and the traffic month that follows differs.
//!
//! Boots its own game in a child process and skips without game data. Thresholds are directional.

use av_e2e::read::Area;
use av_e2e::{Menu, Net, e2e_test, original};

/// The tool class the bulldozer button makes current (crates/av-view/src/view3_d_win.rs).
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

/// The Traffic recipe (templates.rs) draws roads every 8 cells over 6..54 and zones block (bx, bz)
/// at 7+8*bx..+6; (bx + bz) % 3 == 2 is industrial. Block (2, 0) is x 23..29, z 7..13, ringed by the
/// roads x=22, x=30, z=6 (the grid edge) and z=14. The ring meets the rest of the grid at these
/// six mid-segment cells, so bulldozing them cuts the block off.
const CUTS: [(i32, i32); 6] = [(18, 6), (34, 6), (18, 14), (34, 14), (22, 18), (30, 18)];

e2e_test!(
    /// Cut the six road cells joining the I block (2,0) to the grid, run a month: the cut cells are
    /// no longer road, and the city's congestion sum is not what it was.
    fn cutting_the_roads_to_a_block_changes_the_traffic(g) {
        let conn = original!("cSC4TrafficSimulator::DoConnectionsChanged", "trips are routed only over connected networks; when the network's connections change the simulator rebuilds its routing, so a block cut off from the grid gets no trips through the removed cells");
        g.load_template(av_e2e::Template::Traffic)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(14, 2, 40, 24)?;
        let area = Area::new(16, 4, 36, 20);
        let before_roads = g.net_cells_of(Net::Road, area)?.len();
        for &(x, z) in &CUTS {
            g.ensure(
                !g.net_cells_of(Net::Road, Area::new(x, z, x, z))?.is_empty(),
                format!("no road at cell {x},{z} before the cut (the Traffic recipe changed?)"),
            )?;
        }
        g.run_months(1)?;
        let c0 = g.city().congestion()?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        for &(x, z) in &CUTS {
            g.drag_cells(&[(x, z), (x, z)])?;
        }
        g.cancel()?;
        let after_roads = g.net_cells_of(Net::Road, area)?.len();
        g.ensure(after_roads < before_roads, format!("{conn}: road pieces {before_roads} -> {after_roads}, the bulldozer removed none"))?;
        for &(x, z) in &CUTS {
            let left = g.net_cells_of(Net::Road, Area::new(x, z, x, z))?;
            g.ensure(left.is_empty(), format!("{conn}: road still at the cut cell {x},{z}"))?;
        }
        g.run_months(1)?;
        let c1 = g.city().congestion()?;
        g.note(format!("congestion {c0:?} -> {c1:?}"));
        g.ensure(c1 != c0, format!("{conn}: the congestion summary is unchanged by the cut: {c0:?}"))?;
        g.check_invariants()
    }
);
