//! Bug hunt: the control panel's mode tabs and the MySim panel in a lived-in city.
//! Kensington (London) has houses. The God, Mayor and MySim tabs are clicked in turn and back; each mode's panel should show.
//! In the MySim panel, an empty slot's button opens the pick-sim dialog modally. Inside its loop a sim's image is picked and Move In pressed.
//! A move-in that waits for a house is given a click on a finished, occupied house (the tool takes no other building); a house whose click is caught by something in front of it is passed for the next one, as a player would. A path the city does not offer (no empty slot, no tool) is noted and the rest goes on. Then the sim's name button, the Mayor tab again, and two months.
//! What must hold: each tab shows its panel; the pick dialog opens modal from the empty slot and closes; the active MySims never exceed five (the add button is enabled only below five) nor drop after a move-in; no modal is left open; the clock moves two months after; the city passes the invariants.

use std::cell::RefCell;
use std::rc::Rc;

use av_e2e::input::Script;
use av_e2e::read::Area;
use av_e2e::state::lots::LotState;
use av_e2e::{Btn, Game, e2e_test, ids, original};
use av_ui::my_sim_win_proc::{DIALOG_STATES, ID_ADD_SIM, NAME_BUTTONS_ID, NAME_BUTTONS_ID_E};
use av_ui::pick_sim_win_proc::{DIALOG_ID as PICK_DIALOG, HEAD_BUTTONS, ID_MOVE_IN};
use framework::cast::*;

/// The God mode's column: established city (0x0a78827a) or the unestablished one (0xc991eda8).
const GOD_PANELS: [u32; 2] = [0x0a78_827a, 0xc991_eda8];
/// The Mayor mode's build bar (src/ids.rs, Menu paths).
const MAYOR_BAR: u32 = 0x69e4_0a1f;

fn hx(id: u32) -> String {
    format!("0x{id:08x}")
}

/// The MSG_BEGIN_MODAL broadcasts (the window id in p1), as in
/// crates/av-test/tests/contract_options_dialogs.rs: which modal dialogs a click opened.
#[derive(Default)]
struct ModalLog(RefCell<Vec<u32>>);

impl av_win::rz::MessageTarget for ModalLog {
    fn do_message(&self, msg: &mut av_win::Message) -> bool {
        if msg.msg_type == av_win::ids::MSG_BEGIN_MODAL {
            self.0.borrow_mut().push(msg.p1.trunc::<u32>());
        }
        true
    }
}

impl ModalLog {
    fn install() -> Result<Rc<ModalLog>, String> {
        let log = Rc::new(ModalLog::default());
        let target: Rc<dyn av_win::rz::MessageTarget> = log.clone();
        av_win::services::ms().ok_or("RZ::MS()")?.add_notification(&target, av_win::ids::MSG_BEGIN_MODAL);
        Ok(log)
    }

    fn len(&self) -> usize {
        self.0.borrow().len()
    }

    fn since(&self, n: usize) -> Vec<u32> {
        self.0.borrow()[n..].to_vec()
    }
}

/// How many houses the move-in click tries before giving up.
const MOVE_IN_TRIES: usize = 6;

/// The active MySims.
fn my_sims() -> Result<usize, String> {
    let agent = av_iface::prelude::ctx()
        .try_city()
        .and_then(|c| c.get_my_sim_agent_simulator())
        .ok_or("no MySim agent simulator")?;
    let mut v = Vec::new();
    agent.get_active_my_sims(&mut v);
    Ok(v.len())
}

/// Clicks a mode tab and checks that one of `panels` shows; a tab that toggled its panel off (it
/// was already up) is clicked once more.
fn mode(g: &Game, tab: &str, name: &str, panels: &[u32]) -> Result<(), String> {
    let shown = |g: &Game| panels.iter().any(|p| g.visible(&hx(*p)));
    for _ in 0..2 {
        g.tap_then(tab, &Script::new().wait(6).close_any_modal())?;
        g.frames(5);
        if shown(g) {
            g.note(format!("{name} tab: panel up"));
            return Ok(());
        }
    }
    g.err(format!("the {name} tab {tab} showed none of {:?}", panels.iter().map(|p| hx(*p)).collect::<Vec<_>>()))
}

e2e_test!(
    /// God, Mayor and MySim tabs in turn; a MySim picked and moved in from the panel's empty
    /// slot; back to Mayor; two months.
    fn mode_tabs_and_mysim_move_in(g) {
        let tabs = original!(
            "cSC4View3DWin::DoPanelCommandGUI",
            "each mode tab shows its mode's panel"
        );
        let add = original!(
            "cSC4MySimWinProc::AddSim",
            "an empty slot's button opens the pick-sim dialog 0x6a243d9e modal"
        );
        let move_in = original!(
            "cSC4PickSimWinProc::MoveIn",
            "Move In closes the dialog and hands the picked sim to the agent simulator; the active sims stay at most five"
        );
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        g.pause();
        let (w, h) = g.city_size()?;
        let (w, h) = (w as i32, h as i32);
        // The houses the move-in tool accepts: a finished building on an occupied residential lot whose
        // condition is 3 or lower (the tool's residence filter). The biggest first, as they are the
        // easiest to point at.
        let mut houses: Vec<_> = g
            .lots(Area::new(0, 0, w - 1, h - 1))?
            .into_iter()
            .filter(|l| {
                l.zone.is_residential()
                    && l.state == LotState::OCCUPIED
                    && l.condition.0 <= 3
                    && l.building.as_ref().is_some_and(|b| b.completion >= 1.0)
            })
            .collect();
        houses.sort_by_key(|l| std::cmp::Reverse(l.w * l.d));
        g.ensure(!houses.is_empty(), "Kensington has no finished, occupied house")?;
        let log = ModalLog::install()?;
        let d0 = g.date()?;

        // The three modes, twice round.
        let mysim_panels: Vec<u32> = [DIALOG_STATES[0], ID_ADD_SIM].into_iter().chain(NAME_BUTTONS_ID).chain(NAME_BUTTONS_ID_E).collect();
        for round in 0..2 {
            mode(g, ids::tab::GOD, "God", &GOD_PANELS).map_err(|e| format!("{tabs}: {e}"))?;
            mode(g, ids::tab::MAYOR, "Mayor", &[MAYOR_BAR]).map_err(|e| format!("{tabs}: {e}"))?;
            mode(g, ids::tab::MYSIM, "MySim", &mysim_panels).map_err(|e| format!("{tabs}: {e}"))?;
            g.ensure(g.modal().is_none(), format!("a dialog is open after mode round {round}"))?;
            g.check_state()?;
        }

        // The MySim panel is up: an empty slot opens the pick dialog; pick the first sim, Move In.
        let sims0 = my_sims()?;
        g.ensure(sims0 <= 5, format!("{move_in}: {sims0} active MySims"))?;
        g.note(format!("active MySims before: {sims0}"));
        let empty_slot = NAME_BUTTONS_ID_E.iter().map(|id| hx(*id)).find(|t| g.visible(t));
        match &empty_slot {
            Some(slot) => {
                let n = log.len();
                let pick = Script::new()
                    .wait(10)
                    // The first face's button (its image lies under it).
                    .tap(&hx(HEAD_BUTTONS[0]))
                    .wait(4)
                    .tap(&hx(ID_MOVE_IN))
                    .wait(8)
                    // A dialog left up (no sim image to pick, Move In disabled) is closed by its Cancel button, which ends the dialog. `close_any_modal` finds it. No plain tap here, since a tap whose window is gone presses wherever the cursor is.
                    .close_any_modal();
                g.tap_then(slot, &pick)?;
                g.frames(6);
                let opened = log.since(n);
                g.ensure(opened.contains(&PICK_DIALOG), format!("{add}: the slot {slot} opened {:?}", opened.iter().map(|i| hx(*i)).collect::<Vec<_>>()))?;
                g.ensure(g.modal().is_none(), "the pick-sim dialog is still open")?;
                let tool = g.current_tool();
                g.note(format!("after Move In: tool {tool:?}, active MySims {}", my_sims()?));
                // A move-in waiting for its house: click the middle of a house. The tool takes the
                // building under the cursor, so a click caught by a tree or a taller building in
                // front leaves the tool up for the next house.
                if tool.is_some() && my_sims()? == sims0 {
                    for l in houses.iter().take(MOVE_IN_TRIES) {
                        let (x1, z1, x2, z2) = l.rect;
                        let (cx, cz) = ((x1 + x2) / 2, (z1 + z2) / 2);
                        g.show_cells((x1 - 2).max(0), (z1 - 2).max(0), (x2 + 2).min(w - 1), (z2 + 2).min(h - 1))?;
                        let s = Script::new().wait(6).close_any_modal();
                        g.schedule(s.ops())?;
                        g.map_click(cx, cz, Btn::Left)?;
                        g.settle(4)?;
                        let n = my_sims()?;
                        g.note(format!("move-in click on the house at {cx},{cz}: active MySims {n}"));
                        if n != sims0 {
                            break;
                        }
                    }
                    if g.current_tool().is_some() {
                        g.cancel()?;
                        g.frames(3);
                    }
                }
                let sims1 = my_sims()?;
                // A slot is on screen, so fewer than five sims are active, and the pick dialog was opened and Move In
                // pressed: exactly one more sim must now be active.
                g.ensure(sims1 == sims0 + 1, format!("{move_in}: active MySims {sims0} -> {sims1}, expected {}", sims0 + 1))?;
            }
            None => {
                eprintln!("NOTE mode_tabs_and_mysim_move_in: no empty MySim slot on screen ({sims0} active); the pick dialog round skipped");
            }
        }

        // A sim's name button (its status window), when one is listed.
        if let Some(b) = NAME_BUTTONS_ID.iter().map(|id| hx(*id)).find(|t| g.visible(t)) {
            g.tap_then(&b, &Script::new().wait(6).close_any_modal())?;
            g.frames(6);
            let texts: Vec<String> = g.windows().into_iter().filter(|r| r.chain.contains(&DIALOG_STATES[0]) || mysim_panels.iter().any(|p| r.chain.contains(p))).map(|r| g.caption(&r)).filter(|c| !c.trim().is_empty()).take(8).collect();
            g.note(format!("MySim status via {b}: {texts:?}"));
            g.ensure(g.modal().is_none(), format!("a dialog is open after the name button {b}"))?;
        } else {
            g.note("no MySim name button listed");
        }

        // Back to Mayor; two months; nothing froze the clock.
        mode(g, ids::tab::MAYOR, "Mayor", &[MAYOR_BAR]).map_err(|e| format!("{tabs}: {e}"))?;
        let d1 = g.date()?;
        g.run_months(2)?;
        let d2 = g.date()?;
        // `run_months` stops at the second month boundary, not after ~60 days: from the last day
        // of a month (Mar 31 -> May 1) that is only 31 days, so compare month indices.
        g.ensure(
            d2.month_index() >= d1.month_index() + 2 && d2.day_number > d1.day_number,
            format!("the clock did not run two months: {d1:?} -> {d2:?}"),
        )?;
        g.ensure(d1.day_number >= d0.day_number, format!("the date went back: {d0:?} -> {d1:?}"))?;
        g.ensure(my_sims()? <= 5, "more than five active MySims after two months")?;
        g.finish()?;
        g.check_invariants()
    }
);
