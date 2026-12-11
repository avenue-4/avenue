//! Air pollution falls when its source goes: the Basic city's coal plant is bulldozed.

use av_e2e::read::Area;
use av_e2e::state::pollution::Pollution;
use av_e2e::{Game, Menu, e2e_test, original};

/// The tool class the bulldozer button makes current (crates/av-view/src/view3_d_win.rs).
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

/// The largest value of one pollution layer in `area`.
fn max_pollution(g: &Game, kind: Pollution, area: Area) -> Result<i32, String> {
    let mut m = 0;
    for x in area.x1..=area.x2 {
        for z in area.z1..=area.z2 {
            m = m.max(g.city().pollution_at(kind, x, z)?);
        }
    }
    Ok(m)
}

e2e_test!(
    /// After the coal plant is bulldozed and two months run, the largest air pollution around its
    /// site is strictly lower than before.
    fn air_pollution_falls_after_the_plant_is_bulldozed(g) {
        let air = original!("cISC4PollutionSimulator::GetPollutionValue", "the air layer is fed by polluting occupants; with its source demolished the layer decays month by month");
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the demolish tool over a region demolishes the occupants in it");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        // The Basic recipe's plant lot is at 8..11 x 4..7 (templates.rs).
        let around = Area::new(6, 2, 13, 9);
        g.show_cells(2, 0, 20, 14)?;
        let before = max_pollution(g, Pollution::Air, around)?;
        g.ensure(before > 0, format!("{air}: no air pollution at the coal plant to begin with"))?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(8, 4), (11, 7)])?;
        g.cancel()?;
        let lots_left = g.city().lots_in(Area::new(8, 4, 11, 7))?.len();
        g.note(format!("lots left on the plant site: {lots_left}"));
        g.run_months(2)?;
        let after = max_pollution(g, Pollution::Air, around)?;
        g.note(format!("max air pollution around the plant {before} -> {after}"));
        g.ensure(after < before, format!("{air}: air pollution around the demolished plant {before} -> {after}, not lower ({doze})"))?;
        g.check_invariants()
    }
);
