//! Bug hunt: a deliberately stressed city, its advisors, the news window, and the offers a mayor accepts or declines.
//! A new tile gets zones of all three kinds on a road with no power line and no water, a coal plant left unconnected (air pollution), every department's funding at zero (low police and fire), the taxes at zero and little money (a negative budget). Months then pass with popup dialogs on, as in a player's game: an advisor popup (a modal dialog with an HTML pane and a Close button) or a notice the advice raises is closed by the queued closers. Then, with clicks: the news window (the news ticker's expand button), its HTML body clicked (link dispatch), the Advisors panel and the buttons it shows, the budget's loan offer declined and then accepted (modal sheet with Close and Accept), and a neighbour connection offer answered No and Yes.
//! What must hold: no panic and no modal window left open; the advisor system lists its advisors and every current advice has a priority; the clock goes on after each window (nothing freezes it); a declined loan changes nothing; an accepted one moves the funds by exactly what it adds to the total borrowed (the bond issuing step); a No to the connection question adds no connection; the city passes the invariants.

use std::collections::BTreeSet;

use av_e2e::input::Script;
use av_e2e::state::{TaxGroup, Zone};
use av_e2e::{Game, Net, e2e_test, ids, original};

/// The news ticker's expand button (NewsTickerWinProc ID_EXPAND_BTN_A), its close button and
/// the body frame and list of the News window (crates/av-ui/src/news_ticker_win_proc.rs).
const NEWS_EXPAND: u32 = av_ui::news_ticker_win_proc::ID_EXPAND_BTN_A;
const NEWS_CLOSE: u32 = av_ui::news_ticker_win_proc::ID_CLOSE_BTN;
const NEWS_BODY: u32 = av_ui::news_ticker_win_proc::ID_BODY_FRAME;
const NEWS_BODY_LIST: u32 = av_ui::news_ticker_win_proc::ID_BODY_LIST;
/// The info panel's Advisors button (scenarios/golden/advisor_faces.lua).
const ADVISORS: &str = "0xe9889775/0x49edf9b7";
/// The expanded budget sheet and its Loans page button (UIR.BUDGET.loans), the loan window and its
/// buttons (crates/av-ui/src/budget_ui_win_proc.rs: 0x0a4c3354 RemoveLoanWindow, LOAN_ACCEPT_BUTTON).
const FULL_SHEET: &str = "0xaa3ac001";
const LOANS_PAGE: &str = "0xaa3ac001/0xaa3ac50d";
/// The expanded sheet's collapse buttons set its expanded state to 0 (see `INIT_NOTIFY_IDS`).
const COLLAPSE: [&str; 3] = ["0xaa3ac001/0xaa3ac40f", "0xaa3ac001/0xaa3ac50f", "0xaa3ac001/0x4a8879db"];
const LOAN_CLOSE: &str = "0x4a4c3342/0x0a4c3354";
const LOAN_ACCEPT: &str = "0x4a4c3342/0xaa4c33e6";
/// The generic confirmation dialog's Yes and No buttons.
const CONFIRM_YES: &str = "0x8a8dfd4e";
const CONFIRM_NO: &str = "0x8a8dfd4a";

/// Closer rounds queued for a run of months with popups on: each `close_any_modal` round is ~28
/// pump turns and a sim month at the fastest speed ~140 frames (~4.5 frames a day, src/time.rs).
const CLOSER_ROUNDS_PER_MONTH: usize = 6;

fn hx(id: u32) -> String {
    format!("0x{id:08x}")
}

/// Closers for whatever modal a click may open (a no-op without one).
fn closers(rounds: usize) -> Script {
    let mut s = Script::new();
    for _ in 0..rounds {
        s = s.wait(8).close_any_modal();
    }
    s
}

/// Shows a Mayor-panel target: the Mayor tab toggles its panel, so it is clicked only when the
/// target is hidden, and once more when the first click hid it.
fn show_mayor_target(g: &Game, target: &str) -> Result<(), String> {
    for _ in 0..2 {
        if g.visible(target) {
            return Ok(());
        }
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(3);
    }
    g.ensure(g.visible(target), format!("{target} is not on screen after the Mayor tab"))
}

/// The clock moves: a few days pass at the fastest speed (a window that froze the simulator would
/// stop it, `run_while` reports where).
fn clock_moves(g: &Game, after: &str) -> Result<(), String> {
    let d0 = g.date()?;
    g.run_days(4)?;
    let d1 = g.date()?;
    g.ensure(d1.day_number > d0.day_number, format!("the clock froze after {after}: {d0:?} -> {d1:?}"))
}

/// Months at the fastest speed with popup dialogs on and closers queued for the dialogs the
/// advisors raise, then popups off again and the queue drained.
fn months_with_popups(g: &Game, months: i64) -> Result<(), String> {
    g.set_popups(true);
    let queued = g.schedule(closers(CLOSER_ROUNDS_PER_MONTH * months as usize + 2).ops());
    let run = queued.and_then(|()| g.run_months(months));
    let drained = g.settle(2);
    g.set_popups(false);
    run?;
    drained?;
    g.ensure(g.modal().is_none(), "a dialog is still open after the months")
}

/// Months run the way the original's recording of the stressed city runs them
/// (scenarios/evidence/original-weak/weak_probe.lua, case b0511_stressed, `popup_month`): popups on, then
/// `Game::run_months_with_paused_ends`, which gives the advisor system the recording's two paused passes at
/// every month end. `months_with_popups` instead runs all months at once and then drains its closers while
/// paused (some hundred passes), which moves the advisors' poll days. The closers for advisor dialogs are
/// queued once for all months; what is left of the queue at the end stays pending (a no-op without a modal)
/// until the caller drains it.
fn months_as_recorded(g: &Game, months: i64) -> Result<(), String> {
    g.set_popups(true);
    let queued = g.schedule(closers(CLOSER_ROUNDS_PER_MONTH * months as usize + 2).ops());
    let run = queued.and_then(|()| g.run_months_with_paused_ends(months));
    g.set_popups(false);
    run?;
    g.ensure(g.modal().is_none(), "a dialog is still open after the months")
}

/// Captions of the visible windows whose ancestor chain contains `root`.
fn captions_under(g: &Game, root: u32) -> Vec<String> {
    g.windows()
        .into_iter()
        .filter(|r| r.chain.contains(&root))
        .map(|r| g.caption(&r))
        .filter(|c| !c.trim().is_empty())
        .collect()
}

/// Paused frames after the stressed city is built, before the first month runs.
///
/// While the game is paused the advisor system still runs one rotation pass per frame, and each pass
/// moves its cursor over the advisors' advices by four places; the cursor's position when the first
/// month starts decides on which day each advice is polled again. The original's recording of this
/// city (scenarios/evidence/original-weak/weak_probe.lua, case b0511_stressed) spends 30 paused passes
/// on the founding day; this harness's founding and setup commands spend 20, so 10 frames are added to
/// the 3 the recipe already waits. With 20 passes the utilities advice 0x0a9ebf27 is polled for the
/// second time on another day than in the original and is still active after four months.
const PAUSED_FRAMES_AFTER_BUILD: u32 = 3 + 10;

/// The stressed city: zones of every kind on a road, nothing powered or watered, an unconnected
/// coal plant, all departments unfunded, no taxes and little money. Ends paused, after the same
/// number of paused frames as the original's recording (`PAUSED_FRAMES_AFTER_BUILD`).
fn build_stressed_city(g: &Game) -> Result<(), String> {
    let (w, h) = g.city_size()?;
    let (w, h) = (w as i32, h as i32);
    g.setup().funds(1_000_000)?;
    let (x1, x2) = (8, (w - 10).min(44));
    let road_z = h / 2;
    g.setup().place_network(Net::Road, x1, road_z, x2, road_z)?;
    g.setup().place_zone(Zone::ResLow, x1, road_z + 1, x2, road_z + 4)?;
    let mid = (x1 + x2) / 2;
    g.setup().place_zone(Zone::ComLow, x1, road_z - 4, mid - 1, road_z - 1)?;
    g.setup().place_zone(Zone::IndMedium, mid + 1, road_z - 4, x2, road_z - 1)?;
    // An unconnected coal plant far from the zones (its pollution, no power reaching them). Some
    // tiles refuse a lot there (slope, water): that is noted, the rest of the stress stays.
    let (cx, cz) = (x1 + 2, (road_z + 14).min(h - 6));
    if let Err(e) = g.setup().place_lot(ids::lot::COAL_POWER.1, cx, cz, 0) {
        g.note(format!("the coal plant was not placed at {cx},{cz}: {}", e.lines().next().unwrap_or("")));
    }
    for &id in g.city().departments()?.keys() {
        g.setup().department_funding(id as u32, 0.0)?;
    }
    for grp in [TaxGroup::Residential, TaxGroup::Commercial, TaxGroup::Industrial] {
        g.setup().tax_rate(grp, 0.0)?;
    }
    g.setup().funds(20_000)?;
    g.frames(PAUSED_FRAMES_AFTER_BUILD);
    g.check_state()
}

e2e_test!(
    /// Behaviour: the stressed city (unpowered, unfunded, untaxed) runs four months with popups on and its advisors raise exactly the original's advices: advisor 23 aa355e8d, 24 8bf08937, 25 6a74b73a, 26 2a625b47 and aa84b35d, all at priority 45; then the news window and the Advisors panel are opened and clicked, and the clock still moves after each.
    /// Why: each advisor activates the advices whose trigger holds; the original's list is in scenarios/evidence/original-weak/b0511_stressed.*.result.txt. The advisors poll each advice on a day that depends on how many paused rotation passes ran before (one per paused frame), so the run spends the recording's paused frames: 30 on the founding day (`PAUSED_FRAMES_AFTER_BUILD`) and two paused advisor passes at the end of every month (`months_as_recorded`). With more paused passes at the end (a closer queue drained while paused), the utilities advisor (21) polls its advice 0a9ebf27 on the fourth month's last day and shows it at priority 60 one month before the original does.
    fn stressed_city_advisors_news_and_html(g) {
        let advise = original!(
            "cSC4AdvisorSystem::GetAdvisors",
            "the advisor system lists its advisors in a running city; each current advice has a priority"
        );
        let news = original!(
            "cSC4NewsTickerWinProc::DoWinProcMessage",
            "the ticker's expand button shows the News window's body; its close button hides it"
        );
        let panel = original!(
            "cSC4View3DWin::ShowMayorSubPanel",
            "the info panel's Advisors button shows the advisors panel"
        );
        // Tile (0,6) like the original's recording: all its neighbours are empty, so the city gets no regional supply and the regional-demand city-planning advices (0a9f13a6, 8a9f13af) stay quiet. The smallest tile on screen, (3,6), borders the populated city (2,7) and would raise them.
        g.enter_new_city_named_at_tile("Stressville", 0, 6, 0)?;
        build_stressed_city(g)?;
        months_as_recorded(g, 4)?;
        g.check_state()?;

        // The advisors and what they say.
        let mayor = g.city().mayor()?;
        g.ensure(mayor.advisor_count > 0, format!("{advise}: no advisor in a running city"))?;
        let mut advising = BTreeSet::new();
        let mut guids: Vec<(i32, Vec<i32>)> = Vec::new();
        for id in g.city().advisor_ids()? {
            let advices = g.city().current_advices(id)?;
            if !advices.is_empty() {
                advising.insert(id);
                guids.push((id, advices.iter().map(|a| a.guid).collect()));
            }
            for a in &advices {
                g.ensure(a.priority == 45, format!("{advise}: advisor {id} advice {} has priority {}, the original has 45", a.guid, a.priority))?;
            }
        }
        // The original's advices after four months in this city (scenarios/evidence/original-weak/b0511_stressed.*.result.txt,
        // two runs, identical): five advices from four advisors, guids ascending as i32.
        let expected: Vec<(i32, Vec<i32>)> = vec![
            (23, vec![0xaa35_5e8du32 as i32]),
            (24, vec![0x8bf0_8937u32 as i32]),
            (25, vec![0x6a74_b73a]),
            (26, vec![0xaa84_b35du32 as i32, 0x2a62_5b47]),
        ];
        g.ensure(guids == expected, format!("{advise}: advices per advisor {guids:x?}, the original has {expected:x?}"))?;
        g.note(format!("advisors {} advising {advising:?}; advices {:?}; rating {}", mayor.advisor_count, mayor.advice_ids, mayor.rating));
        // Zones with no power reaching them, every department unfunded and zero taxes: the original's advisors
        // (utilities, finance among them) raise advice within the four months.
        let raise = original!(
            "cSC4Advisor::SimulateDay",
            "an advisor activates the advices whose trigger holds; an unpowered, unfunded city triggers some within four months"
        );
        g.ensure(!advising.is_empty(), format!("{raise}: no advisor raised an advice in four months (rating {})", mayor.rating))?;
        // The closers left from the months, now that the advices are read.
        g.settle(2)?;
        g.ensure(g.modal().is_none(), "a dialog is still open after the months' closers")?;

        // The News window: open, read, click its body (a link in it dispatches), close.
        show_mayor_target(g, &hx(NEWS_EXPAND))?;
        g.tap_then(&hx(NEWS_EXPAND), &closers(2))?;
        g.frames(10);
        if g.visible(&hx(NEWS_BODY)) {
            let text = captions_under(g, NEWS_BODY);
            g.note(format!("news body: {} captions, {} chars", text.len(), text.iter().map(String::len).sum::<usize>()));
            let list = format!("{}/{}", hx(NEWS_BODY), hx(NEWS_BODY_LIST));
            if g.visible(&list) {
                g.tap_then(&list, &closers(2))?;
                g.frames(5);
            }
            if g.visible(&hx(NEWS_CLOSE)) {
                g.tap_then(&hx(NEWS_CLOSE), &closers(1))?;
            } else {
                g.tap_then(&hx(NEWS_EXPAND), &closers(1))?;
            }
            g.frames(5);
            g.ensure(!g.visible(&hx(NEWS_BODY)), format!("{news}: the News window is still open after its close button"))?;
        } else {
            g.note(format!("{news}: the expand button showed no body frame {}", hx(NEWS_BODY)));
        }
        g.ensure(g.modal().is_none(), "a dialog is still open after the News window")?;
        clock_moves(g, "the News window")?;

        // The Advisors panel: open, read, click every button it added (faces, advice rows, the
        // links of its HTML), each with closers for a dialog it may open; then closed.
        show_mayor_target(g, ADVISORS)?;
        let before: BTreeSet<Vec<u32>> = g.windows().into_iter().map(|r| r.chain).collect();
        g.tap_then(ADVISORS, &closers(2))?;
        g.frames(30);
        let added: Vec<_> = g.windows().into_iter().filter(|r| !before.contains(&r.chain)).collect();
        g.ensure(!added.is_empty(), format!("{panel}: the Advisors button showed no window"))?;
        let texts: Vec<String> = added.iter().map(|r| g.caption(r)).filter(|c| !c.trim().is_empty()).collect();
        g.note(format!("advisors panel: {} windows, captions {:?}", added.len(), texts.iter().take(12).collect::<Vec<_>>()));
        let buttons: Vec<String> = added
            .iter()
            .filter(|r| r.kind == "btn" && r.enabled)
            .map(|r| r.chain.iter().map(|i| hx(*i)).collect::<Vec<_>>().join("/"))
            .take(10)
            .collect();
        for b in &buttons {
            if !g.visible(b) {
                continue;
            }
            g.tap_then(b, &closers(2))?;
            g.frames(4);
            g.ensure(g.modal().is_none(), format!("a dialog is still open after the advisors panel button {b}"))?;
            g.check_state()?;
        }
        g.note(format!("advisors panel: clicked {} buttons", buttons.len()));
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(3);
        clock_moves(g, "the Advisors panel")?;
        g.finish()?;
        g.check_invariants()
    }
);

/// Opens the loan window from the expanded budget sheet's Loans page and presses `answer` inside
/// its modal loop (closers after, for a window the press did not end).
fn open_loans(g: &Game, answer: &str) -> Result<(), String> {
    show_mayor_target(g, ids::budget::BUTTON)?;
    g.tap_path(ids::budget::BUTTON)?;
    g.frames(3);
    if !g.visible(FULL_SHEET) {
        g.ensure(g.visible(ids::budget::EXPAND), "the budget button showed neither budget sheet")?;
        g.tap_path(ids::budget::EXPAND)?;
        g.frames(3);
    }
    g.ensure(g.visible(LOANS_PAGE), format!("the loans page button {LOANS_PAGE} is not on screen"))?;
    let s = Script::new().wait(8).tap(answer).wait(6).close_any_modal();
    g.tap_then(LOANS_PAGE, &s)?;
    g.frames(4);
    g.ensure(g.modal().is_none(), "the loan window is still open after its button")?;
    // Collapse the sheet first, as a player does: hiding the sheet keeps its expanded choice, so a sheet only hidden by the Mayor tab comes back expanded when the Mayor panel replays its sub panel. The collapse buttons set the expanded state to 0.
    let collapse = COLLAPSE
        .iter()
        .find(|c| g.visible(c))
        .ok_or_else(|| format!("no collapse button ({}) on the expanded budget sheet", COLLAPSE.join(", ")))?;
    g.tap_path(collapse)?;
    g.frames(3);
    g.ensure(
        !g.visible(FULL_SHEET),
        format!("the expanded budget sheet is still open after its collapse button {collapse}"),
    )?;
    // The Mayor tab closes the panel with the summary sheet in it. A sheet left open covers the map (the later road drags), so it is checked here, where the cause is.
    g.tap_path(ids::tab::MAYOR)?;
    g.frames(3);
    g.ensure(
        !g.visible(FULL_SHEET),
        format!("the expanded budget sheet {FULL_SHEET} is still open after the Mayor tab (loan answer {answer})"),
    )
}

e2e_test!(
    /// The budget's loan offer declined then accepted, and a neighbour connection offer answered No
    /// then Yes, in the stressed city after two months.
    fn loan_and_connection_offers_declined_then_accepted(g) {
        let issue = original!(
            "cSC4BudgetSimulator::IssueBond",
            "an accepted loan adds its amount to the funds and to the total borrowed; a declined one changes nothing"
        );
        let ask = original!(
            "cSC4NeighborsSimulator::RequestCreateConnection",
            "a No to the connection question creates no connection"
        );
        g.enter_new_city_named("Offerton")?;
        build_stressed_city(g)?;
        months_with_popups(g, 2)?;

        // The loan window from the expanded budget sheet: Close, then Accept.
        g.pause();
        let b0 = g.city().budget()?;
        open_loans(g, LOAN_CLOSE)?;
        let b1 = g.city().budget()?;
        g.ensure(
            b1.loans.len() == b0.loans.len() && b1.total_borrowed == b0.total_borrowed && b1.funds == b0.funds,
            format!("{issue}: the declined loan changed the budget: loans {} -> {}, borrowed {} -> {}, funds {} -> {}", b0.loans.len(), b1.loans.len(), b0.total_borrowed, b1.total_borrowed, b0.funds, b1.funds),
        )?;
        open_loans(g, LOAN_ACCEPT)?;
        let b2 = g.city().budget()?;
        let lent = b2.total_borrowed - b1.total_borrowed;
        g.ensure(lent >= 0 && b2.loans.len() >= b1.loans.len(), format!("{issue}: the accepted loan lowered the debt: borrowed {} -> {}, loans {} -> {}", b1.total_borrowed, b2.total_borrowed, b1.loans.len(), b2.loans.len()))?;
        g.ensure(b2.funds - b1.funds == lent, format!("{issue}: the funds moved by {} while the borrowed total moved by {lent}", b2.funds - b1.funds))?;
        g.note(format!("loan accepted: {lent} borrowed, loans {} -> {}", b1.loans.len(), b2.loans.len()));
        clock_moves(g, "the loan window")?;

        // A road to the north and to the south edge with popups on: the connection question
        // answered No, then Yes (no dialog at all is noted: the tile may have no neighbour there).
        let (w, h) = g.city_size()?;
        let (w, h) = (w as i32, h as i32);
        let x = w / 2 + 3;
        for (to, yes) in [((x, 0), false), ((x, h - 1), true)] {
            let from = (x, if to.1 == 0 { h / 2 - 8 } else { h / 2 + 8 });
            let before = g.city().connections()?;
            g.show_cells(from.0 - 2, from.1.min(to.1), from.0 + 2, from.1.max(to.1))?;
            g.pick_net(Net::Road)?;
            // The Roads menu reopens the Mayor panel; the budget sheet closed with it (checked in
            // open_loans) must not come back over the map.
            g.ensure(
                !g.visible(FULL_SHEET),
                format!("reopening the Mayor panel for the Roads menu brought the expanded budget sheet {FULL_SHEET} back"),
            )?;
            g.set_popups(true);
            // The question opens inside the release's frame; without one (no neighbour there) the
            // tap finds no window and presses at the drag's end with the road tool (a click, no
            // drag), which the cancel below ends.
            let answer =Script::new().wait(4).tap(if yes { CONFIRM_YES } else { CONFIRM_NO }).wait(6).close_any_modal();
            let r = g.drag_cells_then(&[from, to], &answer);
            g.set_popups(false);
            r?;
            g.cancel()?;
            g.frames(3);
            g.ensure(g.modal().is_none(), "the connection question is still open")?;
            let after = g.city().connections()?;
            g.note(format!("edge {to:?} answered {}: connections {} -> {}", if yes { "Yes" } else { "No" }, before.len(), after.len()));
            if !yes {
                let near_new = after.iter().filter(|c| !before.contains(c)).filter(|c| (c.x - to.0).abs() <= 2 && (c.z - to.1).abs() <= 2).count();
                g.ensure(near_new == 0, format!("{ask}: {near_new} connections appeared at {to:?} after No"))?;
            }
            g.check_state()?;
        }
        clock_moves(g, "the connection questions")?;
        g.finish()?;
        g.check_invariants()
    }
);
