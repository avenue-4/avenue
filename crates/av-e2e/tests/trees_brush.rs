//! The tree tool end to end on the flat empty template: pick the first item of the Trees menu and
//! drag over an area. Skips without game data; the assertion is directional (more than before).

use av_e2e::{Menu, e2e_test, ids, original};

e2e_test!(
    /// Dragging the tree tool (Trees menu, item 0) over a 6x6 area places flora occupants there.
    /// Why: the flora input handler's mouse-down path places trees on the cells the brush covers, so the occupant count (dump `occupants total`) and the occupied cells in the area must grow (B0376).
    fn tree_brush_places_flora(g) {
        let why = original!(
            "cSC4ViewInputControlFlora::OnMouseDownL",
            "a press with the flora tool places trees (flora occupants) on the brushed cells"
        );
        g.load_template(av_e2e::Template::FlatEmpty)?;
        let total = |g: &av_e2e::Game| -> Result<i64, String> {
            let b = g.dump()?;
            // The record is the whole line, `occupants total N`.
            let s = b.get("occupants total").ok_or("no `occupants total` record")?;
            let n = s.split(' ').next_back().unwrap_or_default();
            n.parse::<i64>().map_err(|e| format!("occupants total {s:?}: {e}"))
        };
        let before = total(g)?;
        g.open_menu(Menu::Trees)?;
        let first = match g.catalog().first() {
            Some(c) => c.id,
            None => return g.err(format!("{why}: the Trees menu shows no items")),
        };
        g.pick_item((Menu::Trees, first))?;
        g.ensure(
            g.current_tool().as_deref() == Some(ids::tool::FLORA),
            format!("{why}: the tool is {:?} after picking the first tree item", g.current_tool()),
        )?;
        let (x0, z0) = (30, 30);
        g.drag_cells(&[(x0, z0), (x0 + 5, z0 + 5)])?;
        g.cancel()?;
        let after = total(g)?;
        g.ensure(after > before, format!("{why}: occupants {before} -> {after}, no trees placed"))?;
        let cells = g.dump_cells()?;
        let mut occupied = 0;
        for x in x0 - 2..=x0 + 7 {
            for z in z0 - 2..=z0 + 7 {
                if let Some(c) = cells.cell(x, z)
                    && !c.contains("occ=0") {
                        occupied += 1;
                    }
            }
        }
        g.ensure(occupied > 0, format!("{why}: no occupied cell in the dragged area"))?;
        Ok(())
    }
);
