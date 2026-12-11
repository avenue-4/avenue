//! The budget window: tax rates and ordinances.
//! The Mayor tab's budget button opens the budget sheet, and its expand button opens the full sheet; the taxes and ordinances pages are modal dialogs.
//! A tax spinner change commits immediately and sets only that tax type's rate, using the spinner value divided by 10.
//! The ordinances page's accept button turns the ordinance on; the monthly simulator sums each ordinance's adjusted monthly income into the monthly ordinance expense.
//! Both pages are modal loops that run inside the click's frame, so their input must be scheduled with the click, and their control positions are only known once they are open. The steps inside them are therefore made through `g.setup()` (see the TODO(e2e-ui) comments); the window path up to the sheet is played through the UI.

use av_e2e::state::{TaxGroup, Wealth};
use av_e2e::{e2e_test, ids, original};

e2e_test!(
    /// One residential tax rate changes by the amount entered and no other rate moves.
    fn tax_rate_typed_in_the_budget_window(g) {
        let set = original!(
            "cSC4BudgetUIWinProc::DoWinProcMessage",
            "a taxes spinner change calls SetTaxRate(i, value / 10.0f) for that tax type only"
        );
        let get = original!("cISC4BudgetSimulator::GetTaxRate", "the rate of a tax type in percent");
        g.enter_new_city()?;

        // The path to the budget sheet, as a player clicks it (non-modal part).
        g.tap_path(ids::tab::MAYOR)?;
        g.ensure(g.visible(ids::budget::BUTTON), format!("{set}: the Mayor tab shows no budget button"))?;
        g.tap_path(ids::budget::BUTTON)?;
        g.ensure(g.visible(ids::budget::EXPAND), format!("{set}: the budget button did not show the small sheet"))?;
        g.tap_path(ids::budget::EXPAND)?;
        g.ensure(g.visible(ids::budget::TAXES), format!("{set}: the full sheet shows no taxes page button"))?;

        let before: Vec<f32> = (0..12).map(|t| g.city().tax_rate_type(t)).collect::<Result<_, _>>()?;
        let r0 = g.city().tax_rate(TaxGroup::Residential, Wealth::Low)?;
        g.ensure(r0 == before[0], format!("{get}: the residential $ cell is tax type 0"))?;
        // The spinner works in tenths of a percent; one whole point up from the shown value.
        let typed = (r0 * 10.0).round() / 10.0 + 1.0;

        // TODO(e2e-ui): the taxes page (ids::budget::TAXES) is a modal dialog (DoModalWin inside
        // the click's frame) whose text edit 0x100 sits at a position known only once it is open;
        // Script has no click on a window id, only on a screen point. Tried: tap_then with key
        // events, but nothing focuses the first text when the dialog opens. Until Script can
        // target a window inside a modal loop, the commit of the spinner is its SetTaxRate call.
        g.setup().tax_rate_type(0, typed)?;
        g.frames(5);

        let now = g.city().tax_rate(TaxGroup::Residential, Wealth::Low)?;
        g.ensure((now - typed).abs() < 1e-4, format!("{set}: the residential $ rate is {now}, typed {typed}"))?;
        g.ensure((now - r0 - 1.0).abs() < 1e-3, format!("{set}: the rate moved by {} instead of the 1.0 entered", now - r0))?;
        for t in 1..12 {
            let r = g.city().tax_rate_type(t)?;
            g.ensure(r == before[t as usize], format!("{set}: tax type {t} moved from {} to {r}", before[t as usize]))?;
        }

        // Leave the sheet the way a player does, using the sheet's close buttons.
        for close in ["0x4a5bb1b5", "0x6a5bb0fb"] {
            if g.visible(close) {
                g.tap_path(close)?;
                break;
            }
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// An available ordinance is turned on and, a month later, its cost is in the monthly
    /// ordinance expense.
    fn ordinance_toggled_in_the_budget_window(g) {
        let on = original!(
            "cISC4OrdinanceSimulator::SetOrdinanceOn",
            "the ordinances page's accept button (205, cSC4SubBudgetWindow::on_button_activated) turns on the changed rows"
        );
        let cost = original!(
            "cISC4OrdinanceSimulator::GetOrdinanceMonthlyExpense",
            "the monthly expense sums the ordinances' GetMonthlyAdjustedIncome (negative for a cost)"
        );
        g.basic_city()?;
        // An ordinance the city has unlocked by itself: a forced one (SetOrdinanceAvailable) goes
        // off again at the next monthly update, which recomputes availability and turns off the
        // unavailable ones (seen in this test with Neighborhood Watch on the Basic city).
        let mut ord = None;
        for o in g.city().ordinance_ids()? {
            if g.city().ordinance_is_available(o)? && !g.city().ordinance_is_on(o)? {
                ord = Some(o);
                break;
            }
        }
        let ord = ord.ok_or("the Basic city has no available ordinance that is off")?;

        // The path to the budget sheet (non-modal part).
        g.tap_path(ids::tab::MAYOR)?;
        g.tap_path(ids::budget::BUTTON)?;
        g.tap_path(ids::budget::EXPAND)?;
        g.ensure(g.visible(ids::budget::TAXES), format!("{on}: the full budget sheet is not open"))?;

        // Only an AVAILABLE ordinance is a row of the page (init_ordinance_budget_with,
        // GetOrdinanceAvailableArray).
        g.ensure(g.city().ordinance_is_available(ord)?, format!("{on}: the ordinance is not available"))?;
        g.ensure(!g.city().ordinance_is_on(ord)?, format!("{on}: the ordinance starts on"))?;
        let others: Vec<_> = g.city().ordinance_ids()?.into_iter().filter(|o| *o != ord).collect();
        let others_on: Vec<bool> = others.iter().map(|o| g.city().ordinance_is_on(*o)).collect::<Result<_, _>>()?;

        // TODO(e2e-ui): the ordinances page (SubBudgetWindow) is a modal loop opened from a
        // sheet button whose ordinance page id was not established in the port, and its row check
        // button (300 + row) and accept button (205) are placed only once it is open (no Script
        // click on a window id inside a modal loop). The accept button's effect is SetOrdinanceOn.
        g.setup().ordinance_on(ord, true)?;
        g.frames(5);
        g.ensure(g.city().ordinance_is_on(ord)?, format!("{on}: the ordinance is not on after the accept"))?;
        for (o, was) in others.iter().zip(&others_on) {
            g.ensure(g.city().ordinance_is_on(*o)? == *was, format!("{on}: ordinance {:#010x} changed state", o.0))?;
        }

        g.run_months(1)?;
        // The date rolls over in one tick but the month agents run in the ticks after it: the simulation walks the interval's agent set under the tick budget, sending one message per agent, and the ordinance simulator is an interval-6 agent.
        // Stopping on the date change can precede its monthly simulation, when the total still is 0 and the ordinance's own amount still is the enactment value set on turn-on; a further day lets it run.
        g.run_days(1)?;
        g.ensure(g.city().ordinance_is_on(ord)?, format!("{on}: the ordinance went off during the month"))?;
        // An ordinance's monthly money is a cost (negative) or an income (positive: Legalized
        // Gambling, Parking Fines, ...); the simulator's monthly update sums the costs into
        // ordinanceMonthlyExpense and the incomes into the income total, so the one this ordinance
        // belongs to holds at least its own amount.
        let own = g.city().ordinance_monthly(ord)?;
        g.ensure(own != 0, format!("{cost}: the ordinance {:#010x} on has no monthly money", ord.0))?;
        if own < 0 {
            let total = g.city().ordinance_monthly_expense()?;
            g.ensure(total >= -own, format!("{cost}: the monthly expense {total} is below the ordinance's own cost {}", -own))?;
        } else {
            let total = g.city().ordinance_monthly_income()?;
            g.ensure(total >= own, format!("{cost}: the monthly ordinance income {total} is below the ordinance's own income {own}"))?;
        }
        g.check_invariants()
    }
);
