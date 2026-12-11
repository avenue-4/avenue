//! Land value around a park: the same cleared patch of the Basic city's residential zone is run
//! two months with and without a playground, and the land value around the park is compared.
//!
//! NOTE: the plan asked for `e2e_compare!`, but that macro fails when the variants' texts DIFFER
//! (it proves two runs are equal); an A/B inequality needs both numbers in one test, so this is an
//! `e2e_test!` that loads the template twice (each load rebuilds the city from the stored template).

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, e2e_test, ids, original};

/// The lot with configuration `config` touching `area`.
fn lot_of(g: &Game, config: u32, area: Area) -> Result<LotInfo, String> {
    let lots = g.city().lots_in(area)?;
    match lots.iter().find(|l| l.config == config) {
        Some(l) => Ok(l.clone()),
        None => g.err(format!(
            "no lot 0x{config:08x} in {area:?}; lots there: {:?}",
            lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
        )),
    }
}

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool, drops the tool and returns the
/// placed lot.
fn plop(g: &Game, it: (Menu, u32), x: i32, z: i32) -> Result<LotInfo, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::OnMouseDownL",
        "a left click with the place-lot tool plops the lot of the picked catalog item on the cell under the cursor"
    );
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("{place}: the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(x, z, Btn::Left)?;
    g.cancel()?;
    lot_of(g, it.1, Area::new(x - 8, z - 8, x + 8, z + 8))
}

/// Park cell: inside the Basic recipe's residential block (x 12..15, z 6..40, templates.rs).
const PARK: (i32, i32) = (13, 24);

/// Loads Basic, clears a patch around the park cell, optionally plops the playground, runs two
/// months and returns the summed land value of the 5x5 around the park cell.
fn land_value_around(g: &Game, with_park: bool) -> Result<u32, String> {
    g.basic_city()?;
    g.setup().funds(5_000_000)?;
    // Precondition only (same in both runs): a free patch for the park.
    g.clear_area(Area::new(PARK.0 - 3, PARK.1 - 3, PARK.0 + 3, PARK.1 + 3))?;
    g.show_cells(PARK.0 - 6, PARK.1 - 6, PARK.0 + 6, PARK.1 + 6)?;
    if with_park {
        plop(g, ids::lot::PLAYGROUND, PARK.0, PARK.1)?;
    }
    g.run_months(2)?;
    let mut sum = 0u32;
    for x in PARK.0 - 2..=PARK.0 + 2 {
        for z in PARK.1 - 2..=PARK.1 + 2 {
            sum += g.city().land_value(x, z)? as u32;
        }
    }
    Ok(sum)
}

e2e_test!(
    /// The average land value of the 5x5 around a playground is higher than around the same cells
    /// with no park, after two months. The land value simulator's map includes the park effect
    /// of the parks it sums (the original's land value grid is fed by park occupants).
    fn park_raises_land_value(g) {
        let lv = original!("cISC4LandValueSimulator::GetLandValue", "the land value map includes park effects: a park raises the value of the cells around it");
        let none = land_value_around(g, false)?;
        let park = land_value_around(g, true)?;
        g.note(format!("land value sum of the 5x5: none {none}, park {park}"));
        g.ensure(park > none, format!("{lv}: land value around the park {park} is not above {none} without it"))?;
        g.check_invariants()
    }
);
