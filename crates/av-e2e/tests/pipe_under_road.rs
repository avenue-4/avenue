//! A pipe drawn along a road is a separate, underground network layer: both networks hold the cells.
//!
//! Boots its own game in a child process and skips without game data. Assertions are directional.

use av_e2e::read::Area;
use av_e2e::{Game, Net, e2e_test, original};

/// Cells of `net` in `row`, as (x, z) pairs sorted.
fn cells(g: &Game, net: Net, row: Area) -> Result<usize, String> {
    Ok(g.net_cells_of(net, row)?.len())
}

e2e_test!(
    /// A road drawn, then a pipe along the same cells: both layers hold the cells (the pipe does not
    /// replace the road) and the funds drop once per drag.
    fn pipe_is_drawn_under_a_road(g) {
        let pipe = original!("cSC4NetworkManager::FindPipeConnectionOccupant", "pipes are a separate network layer from surface networks: a pipe on a road cell finds only pipe occupants, so the road stays");
        let cost = original!("cSC4ViewInputControlNetworkTool::OnMouseUpL", "dropping a network drag builds the pieces and takes their cost from the funds, once per drag");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(6, 6, 24, 14)?;
        let row = Area::new(10, 10, 20, 10);
        let f0 = g.funds()?;
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(10, 10), (20, 10)])?;
        g.cancel()?;
        let f1 = g.funds()?;
        let roads = cells(g, Net::Road, row)?;
        g.ensure(roads >= 11, format!("the road drawn has {roads} pieces"))?;
        g.ensure(cells(g, Net::Pipe, row)? == 0, "pipes exist before any pipe was drawn")?;
        g.pick_net(Net::Pipe)?;
        g.drag_cells(&[(10, 10), (20, 10)])?;
        g.cancel()?;
        let f2 = g.funds()?;
        let (roads2, pipes) = (cells(g, Net::Road, row)?, cells(g, Net::Pipe, row)?);
        g.ensure(pipes >= 11, format!("{pipe}: the pipe drawn has {pipes} pieces on the road cells"))?;
        g.ensure(roads2 >= roads, format!("{pipe}: the road went from {roads} to {roads2} pieces after the pipe"))?;
        g.ensure(f1 < f0, format!("{cost}: the road did not cost anything ({f0} -> {f1})"))?;
        g.ensure(f2 < f1, format!("{cost}: the pipe did not cost anything ({f1} -> {f2})"))?;
        g.check_invariants()
    }
);
