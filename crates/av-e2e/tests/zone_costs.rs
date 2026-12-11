//! Zoning costs money: each zone drag is charged through the zone tool.
//!
//! Each test boots its own game in a child process and skips without game data. Thresholds are
//! directional; the original's behaviour, not the port's numbers.

use av_e2e::{Game, Menu, Template, e2e_test, ids, original};

/// Zones the box with the zone tool of `it` (a press-drag-release on two corner cells).
fn zone_box(g: &Game, it: (Menu, u32), a: (i32, i32), b: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::ZONE),
        format!("the tool is {:?} after picking the zone {:?}", g.current_tool(), it),
    )?;
    g.drag_cells(&[a, b])?;
    g.cancel()
}

/// The funds spent by zoning the 8x8 box at (x, z) with `it`.
fn cost_of(g: &Game, it: (Menu, u32), x: i32, z: i32) -> Result<i64, String> {
    let before = g.funds()?;
    zone_box(g, it, (x, z), (x + 7, z + 7))?;
    Ok(before - g.funds()?)
}

e2e_test!(
    /// Zoning an 8x8 box lowers the funds by a positive cost, the same for equal boxes of the same
    /// zone type; the high residential and industrial zones are charged too.
    fn zoning_charges_a_positive_equal_cost_per_type(g) {
        let charge = original!(
            "cISC4ZoneManager::PlaceZone",
            "PlaceZone returns the cost in its long long* out param"
        );
        let up = original!(
            "cSC4ViewInputControlZone::OnMouseUpL",
            "releasing the zone tool charges the cost PlaceZone returned"
        );
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(2, 2, 42, 22)?;
        let low_a = cost_of(g, ids::zone::RES_LOW, 4, 4)?;
        let low_b = cost_of(g, ids::zone::RES_LOW, 20, 4)?;
        let high = cost_of(g, ids::zone::RES_HIGH, 4, 14)?;
        let ind = cost_of(g, ids::zone::IND_HIGH, 20, 14)?;
        g.note(format!("costs: res low {low_a} {low_b}, res high {high}, ind high {ind}"));
        g.ensure(low_a > 0, format!("{up}: zoning RES_LOW cost {low_a}, funds did not drop"))?;
        g.ensure(high > 0, format!("{up}: zoning RES_HIGH cost {high}, funds did not drop"))?;
        g.ensure(ind > 0, format!("{up}: zoning IND_HIGH cost {ind}, funds did not drop"))?;
        g.ensure(low_a == low_b, format!("{charge}: equal RES_LOW boxes cost {low_a} and {low_b}"))?;
        g.check_invariants()
    }
);
