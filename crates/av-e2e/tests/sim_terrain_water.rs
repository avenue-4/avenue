//! Water and terraforming cost: a cell has water when any of its four corner vertices lies under
//! the sea, so digging a hole floods the cells that touch it, no more, and filling it dries them.
//! Each test boots its own game and skips without game data.

use av_e2e::{Game, Template, e2e_test, original};

/// Loads the flat tile; returns (flat altitude, sea level).
fn flat(g: &Game) -> Result<(f32, f32), String> {
    g.load_template(Template::FlatEmpty)?;
    Ok((g.altitude(10, 10)?, g.city().terrain()?.sea_level))
}

/// Digs the cell rectangle to `depth` metres under the sea.
fn dig(g: &Game, x1: i32, z1: i32, x2: i32, z2: i32, depth: f32, sea: f32) -> Result<(), String> {
    g.setup().flatten(x1, z1, x2, z2, sea - depth)
}

e2e_test!(
    /// Behaviour: digging a 3x3 block of cells under the sea floods exactly the 5x5 cells that
    /// touch a dug vertex. Why: a cell has water when any one of its four corners is under the sea.
    fn a_hole_floods_every_cell_touching_it(g) {
        let o = original!("cSTETerrain::CellHasWater", "true when any of the cell's four corner vertices has water over it");
        let (_, sea) = flat(g)?;
        dig(g, 30, 30, 32, 32, 5.0, sea)?;
        let wet = g.city().terrain()?.water_cells;
        g.ensure(wet == 25, format!("{o}: {wet} water cells for a 3x3 hole, expected 25"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: the ring of cells touching the hole is wet and the next ring is dry. Why: the
    /// flood stops at the vertices; a cell with no wet corner has no water.
    fn the_flood_stops_one_cell_past_the_hole(g) {
        let o = original!("cSTETerrain::CellHasWater", "a cell next to a dug vertex has water, a cell two away does not");
        let (_, sea) = flat(g)?;
        dig(g, 30, 30, 32, 32, 5.0, sea)?;
        for (x, z) in [(31, 31), (29, 31), (33, 31), (31, 29), (31, 33), (29, 29), (33, 33)] {
            g.ensure(g.has_water(x, z)?, format!("{o}: cell ({x}, {z}) touching the hole is dry"))?;
        }
        for (x, z) in [(28, 31), (34, 31), (31, 28), (31, 34), (28, 28), (34, 34)] {
            g.ensure(!g.has_water(x, z)?, format!("{o}: cell ({x}, {z}) two cells from the hole is wet"))?;
        }
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a bigger hole floods more cells than a smaller one. Why: the water cells are
    /// the cells touching the dug vertices, and a larger rectangle touches more.
    fn a_bigger_hole_floods_more_cells(g) {
        let o = original!("cSTETerrain::CellHasWater", "the wet cells are those touching a vertex under the sea");
        let (_, sea) = flat(g)?;
        dig(g, 20, 20, 21, 21, 5.0, sea)?;
        let small = g.city().terrain()?.water_cells;
        dig(g, 40, 40, 45, 45, 5.0, sea)?;
        let both = g.city().terrain()?.water_cells;
        g.ensure(small == 16, format!("{o}: a 2x2 hole floods {small} cells, expected 16"))?;
        g.ensure(both - small == 64, format!("{o}: a 6x6 hole added {} cells, expected 64", both - small))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a hole whose floor is above the sea stays dry. Why: only vertices under the sea
    /// have water, however low the ground has been dug.
    fn a_hole_above_the_sea_is_dry(g) {
        let o = original!("cSTETerrain::CellHasWater", "no vertex under the sea, no water");
        let (_, sea) = flat(g)?;
        g.setup().flatten(30, 30, 34, 34, sea + 2.0)?;
        let t = g.city().terrain()?;
        g.ensure(t.water_cells == 0, format!("{o}: {} water cells with the floor 2 m above the sea", t.water_cells))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: raising the floor of a hole back above the sea removes its water. Why: water
    /// follows the vertices; nothing keeps a lake where the land is above the sea.
    fn filling_a_hole_dries_it(g) {
        let o = original!("cSTETerrain::CellHasWater", "water only where a vertex is under the sea");
        let (base, sea) = flat(g)?;
        dig(g, 30, 30, 34, 34, 5.0, sea)?;
        let wet = g.city().terrain()?.water_cells;
        g.setup().flatten(30, 30, 34, 34, base)?;
        let dry = g.city().terrain()?.water_cells;
        g.ensure(wet > 0 && dry == 0, format!("{o}: water cells {wet} while dug, {dry} after filling"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: the surface water depth is positive in the middle of a hole and zero on land.
    /// Why: the surface water reads how far the sea stands over each cell.
    fn water_depth_is_positive_only_in_the_hole(g) {
        let o = original!("cSTESurfaceWater::GetWaterDepthForCell", "metres of water over a cell: positive over sunken ground, zero over dry land");
        let (_, sea) = flat(g)?;
        dig(g, 30, 30, 36, 36, 6.0, sea)?;
        g.run_days(2)?;
        let (inside, outside) = (g.city().water_depth(33, 33)?, g.city().water_depth(10, 10)?);
        g.ensure(inside > 0.0 && outside == 0.0, format!("{o}: depth inside {inside}, on land {outside}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a deeper hole has deeper water than a shallow one. Why: the depth over a cell
    /// is the sea level minus the ground under it.
    fn a_deeper_hole_has_deeper_water(g) {
        let o = original!("cSTESurfaceWater::GetWaterDepthForCell", "the depth grows as the ground sinks under the sea");
        let (_, sea) = flat(g)?;
        dig(g, 20, 20, 26, 26, 3.0, sea)?;
        dig(g, 40, 40, 46, 46, 12.0, sea)?;
        g.run_days(2)?;
        let (shallow, deep) = (g.city().water_depth(23, 23)?, g.city().water_depth(43, 43)?);
        g.ensure(deep > shallow && shallow > 0.0, format!("{o}: shallow {shallow}, deep {deep}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a dug lake keeps its cells through two simulated months. Why: standing sea
    /// water in a basin does not drain or spread without a source of change.
    fn a_lake_persists_through_the_months(g) {
        let o = original!("cSTESurfaceWater::GetWaterDepthForCell", "water in a basin below the sea stays");
        let (_, sea) = flat(g)?;
        dig(g, 30, 30, 36, 36, 6.0, sea)?;
        let w0 = g.city().terrain()?.water_cells;
        g.run_months(2)?;
        let w1 = g.city().terrain()?.water_cells;
        g.ensure(w0 > 0 && w1 == w0, format!("{o}: water cells {w0} -> {w1} after two months"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: an unknown brush costs 32 per application. Why: the original's cost lookup
    /// returns 32 when the brush id is not in its brush table.
    fn unknown_brush_costs_thirty_two(g) {
        let o = original!("cSTETerrain::GetCostPerBrushApplication", "a brush id missing from the brush table costs 32");
        flat(g)?;
        let c = g.city().brush_cost(0xDEAD_BEEF)?;
        g.ensure(c == 32, format!("{o}: cost {c}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: the default raise/lower step is the shipped tuning's 40.
    /// Why: the original's `GetDefaultTerrainRaiseLowerAmount` returns `kTerrainRaiseLowerAmount`, which
    /// `ReadTuningParameters` sets from property 0x48cd7b73 of the terrain tuning exemplar (40 in the shipped data),
    /// not the static's compiled-in 20 (B0305).
    fn terrain_step_is_the_shipped_tuning(g) {
        let o = original!("cSTETerrain::GetDefaultTerrainRaiseLowerAmount", "kTerrainRaiseLowerAmount, read from tuning property 0x48cd7b73 (40 shipped)");
        flat(g)?;
        let a = g.city().terrain_raise_lower_amount()?;
        g.ensure(a == 40.0, format!("{o}: amount {a}"))?;
        g.check_state()
    }
);
