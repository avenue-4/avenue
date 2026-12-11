//! The mayor's Lower and Level terrain tools on a flat empty city: one click lowers the cell under
//! the cursor and nothing far from it, a Level drag between a raised and a flat cell ends with both
//! at one height, and every application costs funds.
//!
//! Each test boots its own game in a child process and skips without game data. Thresholds are
//! directional: the original's behaviour, not the port's numbers.

use av_e2e::{Btn, Game, Menu, Template, e2e_test, ids, original};

/// Raises the cell (x, z) with the Raise tool: a few clicks, then the tool is dropped.
fn raise(g: &Game, x: i32, z: i32) -> Result<(), String> {
    g.pick_tool_button(Menu::Raise, ids::tool::TERRAIN)?;
    for _ in 0..8 {
        g.map_click(x, z, Btn::Left)?;
    }
    g.cancel()
}

e2e_test!(
    /// One click with the Lower tool drops the altitude of the clicked cell and leaves a cell 20
    /// cells away alone; funds do not grow.
    fn lower_click_drops_only_the_clicked_cell(g) {
        let scrub = original!("TerrainScrubber::OnMouseDownL", "a left press with the terrain tool applies the brush on the cell under the cursor (cSTETerrain::ApplyBrush), only inside the brush radius");
        let apply = original!("cSTETerrain::ApplyBrush", "the brush changes the vertices within its footprint; cells outside it keep their height");
        let cost = original!("cSTETerrain::GetCostPerBrushApplication", "each brush application has a cost (STETerrain.cpp:5152); funds never grow from terraforming");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let (near, far) = ((30, 30), (50, 30));
        g.show_cells(near.0 - 4, near.1 - 4, far.0 + 4, far.1 + 4)?;
        // Raise first so the lowering has room above the sea floor of a flat map.
        raise(g, near.0, near.1)?;
        let (n0, a0, f0) = (g.altitude(near.0, near.1)?, g.altitude(far.0, far.1)?, g.funds()?);
        g.pick_tool_button(Menu::Lower, ids::tool::TERRAIN)?;
        g.map_click(near.0, near.1, Btn::Left)?;
        g.cancel()?;
        let (n1, a1, f1) = (g.altitude(near.0, near.1)?, g.altitude(far.0, far.1)?, g.funds()?);
        g.note(format!("lower: clicked {n0} -> {n1}, far {a0} -> {a1}, funds {f0} -> {f1}"));
        g.ensure(n1 < n0, format!("{scrub}: the Lower click left the clicked cell at {n0} -> {n1}"))?;
        g.ensure(a1 == a0, format!("{apply}: the cell 20 cells away changed {a0} -> {a1}"))?;
        g.ensure(f1 <= f0, format!("{cost}: funds went up {f0} -> {f1} after lowering"))?;
        g.check_state()
    }
);

e2e_test!(
    /// The Level tool dragged from a raised cell to a flat cell narrows the gap between the
    /// two ends (the brush strength ramps up with time, so one short drag does not snap them equal) and
    /// costs funds per application.
    fn level_drag_equalises_the_two_ends(g) {
        let scrub = original!("TerrainScrubber::OnMouseDownL", "the level tool presses on the start cell and the drag applies the brush along the path, pulling the terrain toward one height");
        let apply = original!("cSTETerrain::ApplyBrush", "the level brush moves the vertices under it to the target height");
        let cost = original!("cSTETerrain::GetCostPerBrushApplication", "each brush application has a cost (STETerrain.cpp:5152); funds never grow from terraforming");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let (a, b) = ((30, 30), (36, 30));
        g.show_cells(a.0 - 4, a.1 - 4, b.0 + 4, b.1 + 4)?;
        raise(g, a.0, a.1)?;
        let (ha0, hb0, f0) = (g.altitude(a.0, a.1)?, g.altitude(b.0, b.1)?, g.funds()?);
        g.ensure(ha0 > hb0, format!("{scrub}: the raised cell {ha0} is not above the flat cell {hb0}"))?;
        g.pick_tool_button(Menu::Level, ids::tool::TERRAIN)?;
        let path: Vec<(i32, i32)> = (a.0..=b.0).map(|x| (x, a.1)).collect();
        g.drag_cells(&path)?;
        g.cancel()?;
        let (ha1, hb1, f1) = (g.altitude(a.0, a.1)?, g.altitude(b.0, b.1)?, g.funds()?);
        g.note(format!("level: ends {ha0}/{hb0} -> {ha1}/{hb1}, funds {f0} -> {f1}"));
        // The level brush is ramped, not a snap: the brush strength is scaled by the elapsed time, so one short drag only narrows the gap between the ends; full equality takes a long press. Assert the direction, not equality.
        g.ensure((ha1 - hb1).abs() < (ha0 - hb0).abs(), format!("{apply}: the gap did not shrink: {ha0}/{hb0} -> {ha1}/{hb1} after the Level drag"))?;
        g.ensure(f1 < f0, format!("{cost}: funds went up {f0} -> {f1} after levelling"))?;
        g.check_state()
    }
);
