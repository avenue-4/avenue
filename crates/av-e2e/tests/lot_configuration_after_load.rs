//! Lot configurations after loading a grown city (Fulham, London): the original leaves 131 of the
//! 661 lots without a configuration and no further lot loses its own while the game runs, and
//! the lot developer's first-day water test sees the real configuration (B0647, B0648; evidence in
//! `scenarios/evidence/original-neighbors/fulham_order/original/cities.Fulham/`,
//! `fulham.b0647c.README.txt` and `fulham.abandon.*`).

use av_e2e::state::lots::{LotInfo, LotState};
use av_e2e::{Game, e2e_test};

/// The original's lots without a configuration, as sorted `(x, z)` cells, read from the evidence
/// list next to this file.
fn original_unconfigured() -> Vec<(i32, i32)> {
    let mut cells: Vec<(i32, i32)> = include_str!("lot_configuration_after_load.unconfigured.txt")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut it = l.split_whitespace().map(|n| n.parse::<i32>().expect("cell coordinate"));
            (it.next().expect("x"), it.next().expect("z"))
        })
        .collect();
    cells.sort();
    cells
}

fn open_fulham(g: &Game) -> Result<(), String> {
    g.load_city_from_data("London", "City - Fulham.sc4", "Fulham")
}

/// How many lots have a configuration with a non-zero id.
fn configured(lots: &[LotInfo]) -> usize {
    lots.iter().filter(|l| l.config != 0).count()
}

e2e_test!(
    /// Behaviour: after loading Fulham, and again after 3 days, exactly the 131 lots listed in
    /// `lot_configuration_after_load.unconfigured.txt` have no configuration (id 0) and every other
    /// lot keeps its configuration; the industrial lot at 35,37 is abandoned on the first sim day
    /// for lack of water.
    /// Why: in the original 131 of Fulham's 661 lots have no configuration from the first dump on
    /// (list taken from `scenarios/evidence/original-neighbors/fulham_order/original/cities.Fulham/dump-001.txt`,
    /// summary in `fulham.b0647c.README.txt`). Each lot holds a counted reference on its
    /// configuration, so nothing that only reads a configuration (the ambience growth-stage
    /// filters do, right after the load) can shut it down and make the count grow (B0647); with
    /// its real growth stage the lot at 35,37 needs water, its cell
    /// is not watered, and LotDeveloper::UpdateLot abandons it on day 2454265.
    fn loaded_lots_keep_their_configurations(g) {
        open_fulham(g)?;
        let before = g.city().lots()?;
        let with_before = configured(&before);
        g.ensure(with_before > 0, "Fulham has lots with a configuration after the load")?;
        g.run_days(3)?;
        let after = g.city().lots()?;
        // A lot still on the same cell whose configuration now reads id 0 lost it (a shut-down
        // configuration answers id 0).
        let lost: Vec<(i32, i32)> = before
            .iter()
            .filter(|b| b.config != 0)
            .filter(|b| after.iter().any(|a| (a.x, a.z) == (b.x, b.z) && a.config == 0))
            .map(|b| (b.x, b.z))
            .collect();
        g.note(format!(
            "{with_before} lots with a configuration after the load, {} after 3 days; {} lost it",
            configured(&after),
            lost.len()
        ));
        g.ensure(lost.is_empty(), format!("lots whose configuration reads id 0 after 3 days: {lost:?}"))?;
        // The lots without a configuration are exactly the original's, on both reads, so the
        // number does not grow over the days.
        let expected = original_unconfigured();
        g.ensure(expected.len() == 131, format!("evidence list has {} lots, expected 131", expected.len()))?;
        for (when, lots) in [("after the load", &before), ("after 3 days", &after)] {
            let mut zero: Vec<(i32, i32)> = lots.iter().filter(|l| l.config == 0).map(|l| (l.x, l.z)).collect();
            zero.sort();
            g.ensure(
                zero == expected,
                format!(
                    "{} lots without a configuration {when}, the original has {}; port-only: {:?}; original-only: {:?}",
                    zero.len(),
                    expected.len(),
                    zero.iter().filter(|p| !expected.contains(p)).collect::<Vec<_>>(),
                    expected.iter().filter(|p| !zero.contains(p)).collect::<Vec<_>>()
                ),
            )?;
        }
        let lot = after.iter().find(|l| (l.x, l.z) == (35, 37)).ok_or("no lot at 35,37 after 3 days")?;
        g.ensure(
            lot.state == LotState::ABANDONED,
            format!("the lot at 35,37 is abandoned for lack of water, as in the original (state {:?})", lot.state),
        )
    }
);
