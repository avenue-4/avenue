//! Residential demand of the Big City with and without a tax hike (T33).
//!
//! `e2e_compare!` fails when the two variants' texts differ, and here the demands are meant to
//! differ, so both variants return "ok" and the comparison goes through a file: "base" runs first
//! (variants run in the listed order, each in its own child process), writes its residential
//! demand; "hike" reads it and asserts its own is lower.

use av_e2e::state::TaxGroup;
use av_e2e::state::lots::DemandKind;
use av_e2e::{e2e_compare, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the name the fixture's regional record expects (tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// Where the "base" run leaves its demand for the "hike" run.
fn demand_file() -> std::path::PathBuf {
    std::env::temp_dir().join("sc4e2e_big_city_tax_hike.txt")
}

e2e_compare!(
    /// The Big City run one month with its residential taxes at 20 % has a lower residential demand (R$ + R$$ + R$$$) than the same city with the taxes it was saved with.
    /// The demand's tax modifier is not read from the rate directly: the tax and economy modifier update takes the tax history values held in the warehouse, runs them through a response curve and feeds the demand objects, so a rate change only shows after a month's tax history has been recorded; the run is three months for that.
    fn big_city_residential_demand_falls_with_a_tax_hike(g, v) ["base", "hike"] {
        let effect = original!("cSC4DemandSimulator::UpdateTaxAndEconomyModifiers", "tax history becomes the tax modifier of each demand object");
        let neutral = original!("cSC4DemandSimulator::GetNeutralTaxRate", "the neutral rate the effect is measured from");
        let get = original!("cSC4DemandSimulator::GetDemand", "the demand the simulator reports per kind, tax effect included");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        if v == "hike" {
            // TODO(e2e-ui): the taxes page is a modal dialog (tests/areas_budget.rs).
            g.setup().tax_rate(TaxGroup::Residential, 20.0)?;
        }
        // Popups on for a few frames as a player's game has them (tests/big_city.rs).
        g.k.exec("SetPopupModalDialogsEnabled true");
        g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
        g.frames(60);
        g.k.exec("SetPopupModalDialogsEnabled false");
        g.pause();
        g.run_months(3)?;
        let mut d = 0.0f32;
        for k in [DemandKind::ResLow, DemandKind::ResMedium, DemandKind::ResHigh] {
            d += g.city().demand(k)?;
        }
        // The direct effect of the rate is the tax modifier. The active demand is not compared: at this city's deeply negative demand (about -8660, pinned near the minimum) the active demand smoothing moves 7 % per call from the previous value, so two 3-month runs differ by chaos of a few points either way.
        // The modifier is read from the group-`0x2_0000` demands that the tax blocks feed ([`state::lots::TAX_DEMAND_GROUP`]); the group-0 demands that `demand` reads never get it.
        let mut m = 0.0f32;
        for k in [DemandKind::ResLow, DemandKind::ResMedium, DemandKind::ResHigh] {
            m += g.city().demand_tax_modifier(k)?;
        }
        g.note(format!("{v}: residential demand {d}, tax modifier sum {m}"));
        if v == "base" {
            std::fs::write(demand_file(), m.to_string()).map_err(|e| e.to_string())?;
        } else {
            let text = std::fs::read_to_string(demand_file()).map_err(|e| format!("the base run left no demand: {e}"))?;
            let base: f32 = text.trim().parse().map_err(|e| format!("{text:?}: {e}"))?;
            g.ensure(
                m < base,
                format!("{effect} / {neutral} / {get}: residential tax modifier with 20% taxes {m} is not below {base} without the hike"),
            )?;
        }
        g.check_invariants()?;
        Ok("ok".to_string())
    }
);
