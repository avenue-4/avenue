//! The city's calls: speed, modes and the Establish dialog, tools, camera, budget, views, advisors, the radio, the
//! tutorial and the mods' own buttons; the keys the HUD hands to the game; a click on the city.

use avenue_ui::call::{AdvisorAction, BudgetKind, CityMode, DealAction, GameCommand, LoanAction, MySimAction};
use avenue_ui::state::{
    BuildItem, ModButton, ModControls, ModPanel, ModWidget, ModalState, QueryRow, QueryTarget, ToolState,
    TutorialParagraph, TutorialState, Value,
};
use avenue_ui::{ThemeSet, UiCall, UiInput, UiKey};

use super::{Applied, PendingModal, PreviewCityState, strings};

/// The radio's stations and a track each: what `radioNext` steps through.
pub const STATIONS: [(&str, &str); 3] = [
    ("KSIM 104.2", "Late Shift on Elm Street"),
    ("Avenue FM 98.1", "Rush Hour Blues"),
    ("Region Jazz 88.7", "Quiet Harbour"),
];

/// The tutorial's windows, in order: a title, its paragraphs, its answers (the last one goes on).
pub const TUTORIAL: [(&str, &[&str], &[&str]); 3] = [
    (
        "Welcome, Mayor",
        &["Every city starts with roads and zones.", "Zone some homes near the highway."],
        &["Skip", "Next"],
    ),
    ("Power and water", &["Sims need power and water before they move in."], &["Skip", "Next"]),
    ("Watch it grow", &["Pick a speed and watch the city grow."], &["Done"]),
];

/// The keys the HUD hands to the game, and the call each stands for in the preview: the speeds by number, `p` to
/// pause, Escape to put the tool down.
pub const GAME_KEYS: [(&str, &str); 6] = [
    ("0", "sim.setSpeed(0)"),
    ("1", "sim.setSpeed(1)"),
    ("2", "sim.setSpeed(2)"),
    ("3", "sim.setSpeed(3)"),
    ("p", "sim.setSpeed(0)"),
    ("Escape", "tool.cancel()"),
];

/// The frame-rate badge's stand-in line.
pub const FPS_TEXT: &str = "60 FPS · 16.7 ms";

/// The camera's zoom levels.
pub const ZOOM_LEVELS: std::ops::RangeInclusive<i32> = 1..=6;
/// The range of a tax rate, in percent.
pub const TAX_RANGE: (f32, f32) = (0.0, 20.0);
/// The range of a department's funding, in percent.
pub const FUND_RANGE: (f32, f32) = (0.0, 120.0);
/// Funding under this shows the line as short of money.
pub const LOW_FUNDING: f32 = 85.0;

/// `sim.setSpeed(0..=3)`. Game ref: `hud.rs` `run_in_city`: 0 pauses (only a running city: it is no toggle), any
/// other speed runs at that speed.
pub(super) fn set_speed(state: &mut PreviewCityState, speed: u8) -> Applied {
    let speed = speed.min(3);
    state.snapshot.speed = speed;
    if speed == 0 { Applied::done("paused") } else { Applied::done(format!("speed {speed}")) }
}

/// `city.setMode(...)`. Game ref: `hud.rs` `run_in_city` (the mode buttons); before the city is founded the game's
/// Mayor mode key asks the Establish City question instead, and MySim mode is not there yet.
pub(super) fn set_mode(state: &mut PreviewCityState, mode: CityMode) -> Applied {
    if state.snapshot.city.mode == mode.name() {
        return Applied::done(format!("already in {} mode", mode.name()));
    }
    if !state.snapshot.city.established {
        match mode {
            CityMode::Mayor => {
                state.snapshot.modal = Some(ModalState {
                    title: state.text("establish_title"),
                    text: state.text("establish_text"),
                    buttons: vec![state.text("cancel"), state.text("establish")],
                    ..ModalState::default()
                });
                state.world.pending = Some(PendingModal::Establish);
                return Applied::done("asks to establish the city");
            }
            CityMode::MySim => return Applied::done("MySim mode needs a founded city: nothing changed"),
            CityMode::God => {}
        }
    }
    mode.name().clone_into(&mut state.snapshot.city.mode);
    Applied::done(format!("{} mode", mode.name()))
}

/// `camera.zoom(n)`: zoom 1..=6. Game ref: `hud.rs` `run_in_city` (`zoom_in` / `zoom_out`, which stop at the ends).
pub(super) fn zoom(state: &mut PreviewCityState, steps: i32) -> Applied {
    let camera = &mut state.snapshot.camera;
    camera.zoom = camera.zoom.saturating_add(steps).clamp(*ZOOM_LEVELS.start(), *ZOOM_LEVELS.end());
    Applied::done(format!("zoom {}", camera.zoom))
}

/// `camera.rotate(n)`: quarter turns 0..=3. Game ref: `hud.rs` `run_in_city` (`rotate_right` / `rotate_left`).
pub(super) fn rotate(state: &mut PreviewCityState, turns: i32) -> Applied {
    let camera = &mut state.snapshot.camera;
    camera.rotation = (camera.rotation + turns.rem_euclid(4)).rem_euclid(4);
    Applied::done(format!("rotation {}", camera.rotation))
}

/// The build item `kind`/`id` of the city's menus.
fn find_item<'a>(state: &'a PreviewCityState, kind: &str, id: &str) -> Option<&'a BuildItem> {
    state
        .snapshot
        .build_menu
        .iter()
        .flat_map(|category| &category.groups)
        .flat_map(|group| &group.items)
        .find(|item| item.kind == kind && item.id == id)
}

/// `tool.select({ kind, id })`. Game ref: `build.rs` `run` (an item of the menus; a classic menu key opens the
/// game's own menu; a locked item does nothing; an unknown one is logged) and `hud.rs` (query, bulldoze).
pub(super) fn tool_select(state: &mut PreviewCityState, kind: &str, id: &str) -> Applied {
    let name = match kind {
        "menu" | "emergency" => return Applied::done(format!("the game's own {kind} {id} opens")),
        "query" => "Query".to_owned(),
        "bulldoze" => "Bulldoze".to_owned(),
        _ => match find_item(state, kind, id) {
            None => return Applied::done(format!("no {kind} {id}: logged")),
            Some(item) if item.locked => return Applied::done(format!("{} is locked: nothing changed", item.label)),
            Some(item) => item.label.clone(),
        },
    };
    if kind == "daynight" {
        match id {
            "dn-night" => state.world.night = true,
            "dn-day" => state.world.night = false,
            _ => {}
        }
    }
    state.snapshot.active_tool = Some(ToolState { kind: kind.to_owned(), id: id.to_owned(), name: name.clone() });
    Applied::done(format!("{name} in hand"))
}

/// `tool.cancel()` and `query.close()`: an open query card closes first, else the tool is put down. Game ref:
/// `hud.rs` `run_in_city`, `query.rs` `run`.
pub(super) fn tool_cancel(state: &mut PreviewCityState) -> Applied {
    if state.snapshot.query_target.take().is_some() {
        return Applied::done("query card closed");
    }
    match state.snapshot.active_tool.take() {
        Some(tool) => Applied::done(format!("{} put down", tool.name)),
        None => Applied::done("no tool in hand"),
    }
}

/// The open state a toggle call asks for: the boolean sent, or the other one.
fn wanted(payload: &Value, now: bool) -> bool {
    payload.as_bool().unwrap_or(!now)
}

/// A widget of a mod's controls, children included.
fn widget_mut<'a>(widgets: &'a mut [ModWidget], action: &str) -> Option<&'a mut ModWidget> {
    for widget in widgets {
        if widget.action == action {
            return Some(widget);
        }
        if let Some(found) = widget_mut(&mut widget.children, action) {
            return Some(found);
        }
    }
    None
}

/// `mod.action(mod, action, payload)`. Game ref: `extras.rs` `mod_action` (handed to the mod). The preview plays the
/// mod: a toolbar key or a panel's id opens or closes the panel (lighting the key), a toggle flips, a slider takes
/// the value sent, a button is logged.
pub(super) fn mod_action(state: &mut PreviewCityState, mod_id: &str, action: &str, payload: &Value) -> Applied {
    let snapshot = &mut state.snapshot;
    if let Some(panel) = snapshot.mod_panels.iter_mut().find(|p| p.mod_id == mod_id && p.id == action) {
        panel.open = wanted(payload, panel.open);
        let open = panel.open;
        for key in snapshot.mod_toolbar.iter_mut().filter(|b| b.mod_id == mod_id && b.action == action) {
            key.active = open;
        }
        return Applied::done(format!("{mod_id} panel {action} {}", if open { "opened" } else { "closed" }));
    }
    let panel = action.split('/').next().unwrap_or_default();
    let controls = snapshot.mod_controls.get_mut(&format!("{mod_id}/{panel}"));
    let Some(widget) = controls.and_then(|c| widget_mut(&mut c.widgets, action)) else {
        return Applied::done(format!("handed to {mod_id}: {action}"));
    };
    match widget.kind.as_str() {
        "toggle" => {
            widget.on = wanted(payload, widget.on);
            Applied::done(format!("{action} {}", if widget.on { "on" } else { "off" }))
        }
        "slider" => match payload.as_f64() {
            #[allow(clippy::cast_possible_truncation)]
            Some(value) => {
                widget.value = (value as f32).clamp(widget.min.min(widget.max), widget.max.max(widget.min));
                Applied::done(format!("{action} = {}", widget.value))
            }
            None => Applied::done(format!("{action}: not a number")),
        },
        _ => Applied::done(format!("handed to {mod_id}: {action}")),
    }
}

/// `ui.setTheme(id)`: a built-in theme only. Game ref: `hud.rs` `run_anywhere` (a theme folder is not switched to
/// from the HUD).
pub(super) fn set_theme(id: &str) -> Applied {
    if ThemeSet::is_builtin(id) {
        Applied { reload_builtin: Some(id.to_owned()), ..Applied::done(format!("theme {id}")) }
    } else {
        Applied::unwired(format!("{id} is no built-in theme"))
    }
}

/// `game.command(...)`. Game ref: `media.rs` `run`, `region.rs` (over the region).
pub(super) fn game_command(state: &mut PreviewCityState, command: GameCommand) -> Applied {
    match command {
        GameCommand::Save => {
            state.toast("info", state.text("saved"));
            Applied::done("city saved")
        }
        GameCommand::Snapshot => {
            state.toast("info", state.text("snapshot"));
            Applied::done("snapshot taken")
        }
        GameCommand::ExitRegion | GameCommand::ExitRegionWithoutSaving => {
            super::region::show_region(state);
            Applied::done("back to the region")
        }
        GameCommand::Quit | GameCommand::QuitWithoutSaving => Applied::done("the game would quit: logged"),
        GameCommand::Undo => Applied::done("undo: logged"),
        GameCommand::DayNight => {
            state.world.night = !state.world.night;
            Applied::done(if state.world.night { "night" } else { "day" })
        }
        GameCommand::RadioToggle => {
            let radio = &mut state.snapshot.radio;
            radio.playing = !radio.playing;
            Applied::done(if radio.playing { "radio playing" } else { "radio paused" })
        }
        GameCommand::RadioNext => {
            state.world.radio = (state.world.radio + 1) % STATIONS.len();
            let (station, track) = STATIONS[state.world.radio];
            station.clone_into(&mut state.snapshot.radio.station);
            track.clone_into(&mut state.snapshot.radio.track);
            Applied::done(format!("radio {station}"))
        }
        GameCommand::MessageLog => Applied::done("message log: logged"),
    }
}

/// Remembers every budget line's value and amount as first seen: a stepped line's amount follows its value.
fn remember_budget(state: &mut PreviewCityState) {
    if !state.world.budget_base.is_empty() {
        return;
    }
    let budget = &state.snapshot.budget;
    for line in budget.tax_groups.iter().chain(&budget.taxes).chain(&budget.services) {
        state.world.budget_base.insert(line.id.clone(), (line.value, line.monthly));
    }
}

/// A line's amount at `value`, in proportion to the amount it had at the value first seen.
fn amount_at(base: Option<&(f32, i64)>, value: f32) -> i64 {
    match base {
        Some((at, monthly)) if *at > 0.0 => {
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            let amount = (*monthly as f64 * f64::from(value) / f64::from(*at)).round() as i64;
            amount
        }
        _ => 0,
    }
}

/// Sums the month's income and expense again, and the net.
pub fn recompute_funds(state: &mut PreviewCityState) {
    let budget = &state.snapshot.budget;
    let funds = &mut state.snapshot.funds;
    funds.monthly_income = budget.tax_groups.iter().map(|t| t.monthly).sum();
    funds.monthly_expense = budget.services.iter().map(|s| s.monthly).sum();
    funds.monthly_net = funds.monthly_income - funds.monthly_expense;
}

/// `budget.step(kind, id, delta)`. Game ref: `budget.rs` `run`: a tax group's rate is its zone's rates (0..=20 %),
/// a department's funding 0..=120 %.
pub(super) fn budget_step(state: &mut PreviewCityState, kind: BudgetKind, id: &str, delta: i32) -> Applied {
    remember_budget(state);
    #[allow(clippy::cast_precision_loss)]
    let delta = delta as f32;
    let base = state.world.budget_base.clone();
    let budget = &mut state.snapshot.budget;
    let value = match kind {
        BudgetKind::Tax => {
            let Some(group) = budget.tax_groups.iter_mut().find(|t| t.id == id) else {
                return Applied::done(format!("no tax {id}: nothing changed"));
            };
            group.value = (group.value + delta).clamp(TAX_RANGE.0, TAX_RANGE.1);
            group.monthly = amount_at(base.get(&group.id), group.value);
            let (zone, value) = (group.zone.clone(), group.value);
            for line in budget.taxes.iter_mut().filter(|t| t.zone == zone) {
                line.value = value;
                line.monthly = amount_at(base.get(&line.id), value);
            }
            value
        }
        BudgetKind::Fund => {
            let Some(line) = budget.services.iter_mut().find(|s| s.id == id) else {
                return Applied::done(format!("no department {id}: nothing changed"));
            };
            line.value = (line.value + delta).clamp(FUND_RANGE.0, FUND_RANGE.1);
            line.monthly = amount_at(base.get(&line.id), line.value);
            line.low = line.value < LOW_FUNDING;
            line.value
        }
    };
    recompute_funds(state);
    Applied::done(format!("{id} at {value}%"))
}

/// `budget.loan(action, id)`. Game ref: `budget.rs` `run`: a loan is taken once; repaying needs the money.
pub(super) fn budget_loan(state: &mut PreviewCityState, action: LoanAction, id: &str) -> Applied {
    let funds = &mut state.snapshot.funds;
    let Some(loan) = state.snapshot.budget.loans.iter_mut().find(|l| l.id == id) else {
        return Applied::done(format!("no loan {id}: nothing changed"));
    };
    match action {
        LoanAction::Take if loan.taken => Applied::done(format!("{id} already taken")),
        LoanAction::Take => {
            loan.taken = true;
            funds.balance += loan.amount;
            "10 years left".clone_into(&mut loan.left);
            Applied::done(format!("took {id}"))
        }
        LoanAction::Repay if !loan.taken => Applied::done(format!("{id} not taken")),
        LoanAction::Repay if funds.balance < loan.amount => Applied::done(format!("{id}: not enough money")),
        LoanAction::Repay => {
            loan.taken = false;
            loan.left.clear();
            funds.balance -= loan.amount;
            Applied::done(format!("repaid {id}"))
        }
    }
}

/// `map.dataView(id | 'none')`. Game ref: `views.rs` `run`: an id the game does not have changes nothing.
pub(super) fn data_view(state: &mut PreviewCityState, id: &str) -> Applied {
    let views = &mut state.snapshot.data_views;
    if id == "none" {
        views.active.clear();
        return Applied::done("data view off");
    }
    if views.views.iter().any(|v| v.id == id) {
        id.clone_into(&mut views.active);
        Applied::done(format!("data view {id}"))
    } else {
        Applied::done(format!("no data view {id}: nothing changed"))
    }
}

/// `advisor.act(id, action)`. Game ref: `advisors.rs` `run`: showing reads the briefing, dismissing takes the
/// advisor's notes away.
pub(super) fn advisor_act(state: &mut PreviewCityState, id: &str, action: AdvisorAction) -> Applied {
    match action {
        AdvisorAction::Show => match state.snapshot.advisors.iter_mut().find(|a| a.id == id) {
            Some(advisor) => {
                advisor.fresh = false;
                Applied::done(format!("{} read", advisor.name))
            }
            None => Applied::done(format!("no advisor {id}")),
        },
        AdvisorAction::Dismiss => {
            let before = state.snapshot.notes.len();
            state.snapshot.notes.retain(|n| n.advisor != id && n.id != id);
            Applied::done(format!("{} notes dismissed", before - state.snapshot.notes.len()))
        }
    }
}

/// `neighbor.deal(id, action)`. Game ref: `advisors.rs` `run`: a proposal waits for the neighbour; cancelling
/// ends the deal and its money.
pub(super) fn neighbor_deal(state: &mut PreviewCityState, id: &str, action: DealAction) -> Applied {
    let neighbors = &mut state.snapshot.neighbors;
    let Some(city) = neighbors.cities.iter_mut().find(|c| c.id == id) else {
        return Applied::done(format!("no neighbour {id}"));
    };
    let effect = match action {
        DealAction::Propose => {
            "Proposed".clone_into(&mut city.deal);
            format!("deal proposed to {}", city.name)
        }
        DealAction::Review => format!("deal with {} reviewed", city.name),
        DealAction::Cancel => {
            city.deal.clear();
            city.monthly = 0;
            format!("deal with {} cancelled", city.name)
        }
    };
    neighbors.monthly = neighbors.cities.iter().map(|c| c.monthly).sum();
    Applied::done(effect)
}

/// `modal.answer(k)`. Game ref: `media.rs` `modal_answer` (the answer of the question on screen). The preview's
/// own questions: the Establish City dialog founds the city on its second answer, the abandon question takes the
/// city away on its second answer; any other answer closes.
pub(super) fn modal_answer(state: &mut PreviewCityState, index: u8) -> Applied {
    if state.snapshot.modal.take().is_none() {
        return Applied::done("no dialog open: logged");
    }
    match (state.world.pending.take(), index) {
        (Some(PendingModal::Establish), 1) => {
            state.snapshot.city.established = true;
            "mayor".clone_into(&mut state.snapshot.city.mode);
            Applied::done("city established: mayor mode")
        }
        (Some(PendingModal::Abandon { city }), 1) => {
            super::region::abandon(state, &city);
            Applied::done(format!("{city} abandoned"))
        }
        _ => Applied::done(format!("dialog answered {index}")),
    }
}

/// `modal.check(on)`. Game ref: `media.rs` `modal_check`.
pub(super) fn modal_check(state: &mut PreviewCityState, on: bool) -> Applied {
    match &mut state.snapshot.modal {
        Some(modal) => {
            modal.checked = on;
            Applied::done(format!("check box {}", if on { "on" } else { "off" }))
        }
        None => Applied::done("no dialog open: logged"),
    }
}

/// The tutorial's window `step`.
fn tutorial_window(step: usize) -> Option<TutorialState> {
    let (title, paragraphs, buttons) = TUTORIAL.get(step)?;
    Some(TutorialState {
        title: (*title).to_owned(),
        paragraphs: paragraphs.iter().map(|text| TutorialParagraph { text: (*text).to_owned(), bold: false }).collect(),
        buttons: buttons.iter().map(|b| (*b).to_owned()).collect(),
    })
}

/// `tutorial.answer(k)`. Game ref: `extras.rs` `tutorial_answer`: the window's last answer goes on, the others end
/// the tutorial.
pub(super) fn tutorial_answer(state: &mut PreviewCityState, index: u8) -> Applied {
    let Some(window) = &state.snapshot.tutorial else { return Applied::done("no tutorial open: logged") };
    let goes_on = usize::from(index) + 1 == window.buttons.len();
    if goes_on && state.world.tutorial_step + 1 < TUTORIAL.len() {
        state.world.tutorial_step += 1;
        state.snapshot.tutorial = tutorial_window(state.world.tutorial_step);
        Applied::done(format!("tutorial step {}", state.world.tutorial_step + 1))
    } else {
        state.snapshot.tutorial = None;
        state.world.tutorial_step = 0;
        Applied::done("tutorial closed")
    }
}

/// `mysim.act(action, id)`. Game ref: `media.rs` `run`: following shows the Sim's way; moving in and evicting are
/// the game's own tools.
pub(super) fn mysim_act(state: &mut PreviewCityState, action: MySimAction, id: &str) -> Applied {
    match action {
        MySimAction::Follow => {
            let Some(sim) = state.snapshot.mysims.iter().find(|s| s.id == id) else {
                return Applied::done(format!("no Sim {id}"));
            };
            let text = state.text("following").replace("{name}", &sim.name);
            state.world.followed = Some(id.to_owned());
            state.toast("info", text);
            Applied::done(format!("following {id}"))
        }
        MySimAction::MoveIn => tool_select_named(state, "mysim", "sim-add", "Move In"),
        MySimAction::Evict => tool_select_named(state, "mysim", "sim-evict", "Evict"),
    }
}

/// Puts a tool in hand by name, for the tools the game arms itself.
fn tool_select_named(state: &mut PreviewCityState, kind: &str, id: &str, name: &str) -> Applied {
    let name = find_item(state, kind, id).map_or_else(|| name.to_owned(), |item| item.label.clone());
    state.snapshot.active_tool = Some(ToolState { kind: kind.to_owned(), id: id.to_owned(), name: name.clone() });
    Applied::done(format!("{name} in hand"))
}

/// Counts the toasts the preview raised down and takes the ones whose time is up away. True when one went.
pub(super) fn advance_toasts(state: &mut PreviewCityState, dt: f32) -> bool {
    if state.world.toasts.is_empty() {
        return false;
    }
    for (_, left) in &mut state.world.toasts {
        *left -= dt;
    }
    let gone: Vec<String> =
        state.world.toasts.iter().filter(|(_, left)| *left <= 0.0).map(|(id, _)| id.clone()).collect();
    if gone.is_empty() {
        return false;
    }
    state.world.toasts.retain(|(_, left)| *left > 0.0);
    state.snapshot.toasts.retain(|toast| !gone.contains(&toast.id));
    true
}

/// The call a key the HUD did not take stands for ([`GAME_KEYS`]).
pub(super) fn game_key(state: &PreviewCityState, input: &UiInput) -> Option<UiCall> {
    let _ = state;
    match input {
        UiInput::Char(c @ '0'..='3') => c.to_digit(10).and_then(|d| u8::try_from(d).ok()).map(UiCall::SimSetSpeed),
        UiInput::Char('p' | 'P') => Some(UiCall::SimSetSpeed(0)),
        UiInput::Key(UiKey::Escape) => Some(UiCall::ToolCancel),
        _ => None,
    }
}

/// A click on the city: with the query tool in hand it queries what is there.
pub(super) fn world_click(state: &mut PreviewCityState, x: f32, y: f32) -> bool {
    if state.snapshot.active_tool.as_ref().is_none_or(|tool| tool.kind != "query") {
        return false;
    }
    let row = |label: &str, value: &str, level: Option<f32>, tone: &str| QueryRow {
        label: label.to_owned(),
        value: value.to_owned(),
        level,
        tone: tone.to_owned(),
    };
    state.snapshot.query_target = Some(QueryTarget {
        title: "Maple Row Homes".to_owned(),
        kind: "res".to_owned(),
        sub: "Low density · §§ wealth".to_owned(),
        status: "Growing".to_owned(),
        rows: vec![
            row("Residents", "38", None, ""),
            row("Land value", "§ 41k", Some(0.62), "good"),
            row("Commute", "31 min", Some(0.45), ""),
            row("Pollution", "Low", Some(0.18), "good"),
        ],
        x,
        y,
    });
    true
}

/// Puts the build menus' and groups' labels in the state's language.
pub(super) fn relabel(state: &mut PreviewCityState) {
    let table = strings(state.world.locale);
    for category in &mut state.snapshot.build_menu {
        if let Some(label) = table.menu(&category.id) {
            category.label = label;
        }
        for group in &mut category.groups {
            if let Some(label) = table.group(&group.id) {
                group.label = label;
            }
        }
    }
}

/// The God mode terraform tools of a city not yet founded: a row long enough to scroll.
const TERRAFORM: [&str; 12] =
    ["Raise", "Lower", "Level", "Soften", "Plateau", "Mountain", "Valley", "Ridge", "Canyon", "Hill", "Mesa", "Crater"];

/// The city before it is founded: God mode, nothing to read or govern yet, named for a new city.
pub fn unfound(state: &mut PreviewCityState) {
    let snapshot = &mut state.snapshot;
    snapshot.city.name = strings(state.world.locale).text("new_city");
    snapshot.city.population = 0;
    snapshot.city.growth = 0;
    snapshot.city.rating = 0;
    snapshot.city.established = false;
    "god".clone_into(&mut snapshot.city.mode);
    snapshot.funds.balance = 100_000;
    snapshot.active_tool = None;
    snapshot.query_target = None;
    snapshot.rci = avenue_ui::state::RciState::default();
    snapshot.news.clear();
    snapshot.notes.clear();
    "city".clone_into(&mut snapshot.scene);
    if let Some(group) = snapshot.build_menu.iter_mut().find(|c| c.id == "terraform").and_then(|c| c.groups.first_mut())
    {
        group.items = TERRAFORM
            .iter()
            .map(|name| BuildItem {
                kind: "god".to_owned(),
                id: format!("preview-{}", name.to_lowercase()),
                label: (*name).to_owned(),
                ..BuildItem::default()
            })
            .collect();
    }
}

/// Opens the tutorial at its first window.
pub fn start_tutorial(state: &mut PreviewCityState) {
    state.world.tutorial_step = 0;
    state.snapshot.tutorial = tutorial_window(0);
}

/// Gives the city one mod's toolbar key, its panel and the panel's widgets (a toggle and a slider): what a running
/// mod puts on the HUD.
pub fn add_sample_mod_ui(state: &mut PreviewCityState) {
    let snapshot = &mut state.snapshot;
    snapshot.mod_toolbar = vec![ModButton {
        mod_id: "traffic_tint".to_owned(),
        action: "panel".to_owned(),
        label: "Traffic Tint".to_owned(),
        tooltip: "Traffic Tint: colour the roads by their traffic".to_owned(),
        icon: "c-mod".to_owned(),
        active: false,
    }];
    snapshot.mod_panels = vec![ModPanel {
        mod_id: "traffic_tint".to_owned(),
        id: "panel".to_owned(),
        title: "Traffic Tint".to_owned(),
        open: false,
        rows: vec![QueryRow {
            label: "Busiest road".to_owned(),
            value: "5th Avenue".to_owned(),
            ..QueryRow::default()
        }],
    }];
    let widget = |kind: &str, action: &str, text: &str| ModWidget {
        kind: kind.to_owned(),
        action: action.to_owned(),
        text: text.to_owned(),
        ..ModWidget::default()
    };
    snapshot.mod_controls.insert(
        "traffic_tint/panel".to_owned(),
        ModControls {
            menu: false,
            widgets: vec![
                widget("heading", "", "Road colours"),
                widget("toggle", "panel/overlay", "Show the overlay"),
                ModWidget {
                    value: 0.75,
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                    ..widget("slider", "panel/strength", "Strength")
                },
                widget("button", "panel/refresh", "Refresh"),
            ],
        },
    );
}

/// Shows an advisor's message box with a "don't show again" box, as the game's advisors raise them.
pub fn show_advisor_modal(state: &mut PreviewCityState) {
    state.world.pending = None;
    state.snapshot.modal = Some(ModalState {
        title: "Utilities advisor".to_owned(),
        text: "Power plant at 92% capacity. Build another plant or make a deal with a neighbour before the summer."
            .to_owned(),
        buttons: vec!["OK".to_owned()],
        advisor_role: "utilities".to_owned(),
        check: "Don't show this again".to_owned(),
        checked: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Locale;
    use crate::mods::SampleMods;
    use avenue_ui::UiKey;
    use avenue_ui::state::QueryTarget;
    use serde_json::json;

    fn sample() -> (PreviewCityState, SampleMods) {
        (PreviewCityState::sample(), SampleMods::new())
    }

    fn founded_god() -> (PreviewCityState, SampleMods) {
        let (mut state, mods) = sample();
        state.snapshot.city.mode = "god".into();
        (state, mods)
    }

    /// `sim.setSpeed(n)` sets the speed the strip lights; 0 is the pause.
    #[test]
    fn speed_call_sets_speed() {
        let (mut state, mut mods) = sample();
        for speed in [0, 1, 2, 3, 0] {
            let applied = state.apply(&UiCall::SimSetSpeed(speed), &mut mods);
            assert!(applied.wired);
            assert_eq!(state.snapshot.speed, speed);
        }
        assert!(state.apply(&UiCall::SimSetSpeed(0), &mut mods).effect.contains("pause"));
    }

    /// Before the city is founded, Mayor mode asks the game's Establish City question and stays in God mode; the
    /// second answer founds the city and enters Mayor mode, the first leaves it as it was.
    #[test]
    fn establish_asks_before_founding() {
        let (mut state, mut mods) = sample();
        unfound(&mut state);
        assert!(!state.snapshot.city.established && state.snapshot.city.mode == "god");
        state.apply(&UiCall::CitySetMode(CityMode::Mayor), &mut mods);
        let modal = state.snapshot.modal.clone().expect("the Establish City dialog");
        assert_eq!(modal.title, "Establish City");
        assert_eq!(modal.buttons, ["Cancel", "Establish"]);
        assert_eq!(state.snapshot.city.mode, "god");
        state.apply(&UiCall::ModalAnswer(0), &mut mods);
        assert!(state.snapshot.modal.is_none() && !state.snapshot.city.established);
        assert_eq!(state.snapshot.city.mode, "god");
        state.apply(&UiCall::CitySetMode(CityMode::Mayor), &mut mods);
        state.apply(&UiCall::ModalAnswer(1), &mut mods);
        assert!(state.snapshot.city.established && state.snapshot.city.mode == "mayor");
        assert!(state.snapshot.modal.is_none() && state.world.pending.is_none());
        // MySim needs a founded city: before that it changes nothing.
        unfound(&mut state);
        state.apply(&UiCall::CitySetMode(CityMode::MySim), &mut mods);
        assert_eq!(state.snapshot.city.mode, "god");
        assert!(state.snapshot.modal.is_none());
    }

    /// Once the city is founded the mode keys switch at once, with no question.
    #[test]
    fn mode_switch_after_founding_is_immediate() {
        let (mut state, mut mods) = founded_god();
        for mode in [CityMode::Mayor, CityMode::MySim, CityMode::God, CityMode::Mayor] {
            state.apply(&UiCall::CitySetMode(mode), &mut mods);
            assert_eq!(state.snapshot.city.mode, mode.name());
            assert!(state.snapshot.modal.is_none());
        }
    }

    /// A build item becomes the tool in hand under its own label; a locked one changes nothing; a classic menu key
    /// is the game's own business; an unknown item is logged.
    #[test]
    fn tool_select_names_the_item_and_skips_locked() {
        let (mut state, mut mods) = sample();
        let select = |kind: &str, id: &str| UiCall::ToolSelect { kind: kind.into(), id: id.into() };
        state.apply(&select("zone", "low-density-residential"), &mut mods);
        let tool = state.snapshot.active_tool.clone().expect("a tool");
        assert_eq!(
            (tool.kind.as_str(), tool.id.as_str(), tool.name.as_str()),
            ("zone", "low-density-residential", "Low Density")
        );
        let locked = state.apply(&select("building", "rw44x28_courthouse"), &mut mods);
        assert!(locked.wired && locked.effect.contains("locked"));
        assert_eq!(state.snapshot.active_tool.as_ref().map(|t| t.id.as_str()), Some("low-density-residential"));
        let menu = state.apply(&select("menu", "zones"), &mut mods);
        assert!(menu.wired && menu.effect.contains("menu"));
        assert_eq!(state.snapshot.active_tool.as_ref().map(|t| t.id.as_str()), Some("low-density-residential"));
        let missing = state.apply(&select("zone", "nope"), &mut mods);
        assert!(missing.wired && missing.effect.contains("no zone nope"));
        state.apply(&select("query", "query"), &mut mods);
        assert_eq!(state.snapshot.active_tool.as_ref().map(|t| t.name.as_str()), Some("Query"));
        state.apply(&select("bulldoze", "bulldoze"), &mut mods);
        assert_eq!(state.snapshot.active_tool.as_ref().map(|t| t.kind.as_str()), Some("bulldoze"));
        // The day/night tools of God mode turn the night on and off.
        state.apply(&select("daynight", "dn-night"), &mut mods);
        assert!(state.world.night);
        state.apply(&select("daynight", "dn-day"), &mut mods);
        assert!(!state.world.night);
    }

    /// Escape (or the card's close key) closes an open query card first and keeps the query tool; the next one
    /// puts the tool down.
    #[test]
    fn tool_cancel_closes_query_first() {
        let (mut state, mut mods) = sample();
        state.apply(&UiCall::ToolSelect { kind: "query".into(), id: "query".into() }, &mut mods);
        assert!(state.world_click(400.0, 300.0), "the query tool queries what is clicked");
        let card = state.snapshot.query_target.clone().expect("a query card");
        assert!(!card.title.is_empty() && !card.rows.is_empty());
        assert_eq!((card.x, card.y), (400.0, 300.0));
        state.apply(&UiCall::QueryClose, &mut mods);
        assert!(state.snapshot.query_target.is_none());
        assert!(state.snapshot.active_tool.is_some(), "the tool stays in hand");
        state.apply(&UiCall::ToolCancel, &mut mods);
        assert!(state.snapshot.active_tool.is_none());
        // Without the query tool a click on the city queries nothing.
        assert!(!state.world_click(10.0, 10.0));
        assert_eq!(state.snapshot.query_target, None::<QueryTarget>);
    }

    /// Zoom stays within 1..=6, rotation wraps around four quarter turns.
    #[test]
    fn camera_zoom_clamps_and_rotation_wraps() {
        let (mut state, mut mods) = sample();
        state.snapshot.camera.zoom = 6;
        state.apply(&UiCall::CameraZoom(1), &mut mods);
        assert_eq!(state.snapshot.camera.zoom, 6);
        state.snapshot.camera.zoom = 1;
        state.apply(&UiCall::CameraZoom(-1), &mut mods);
        assert_eq!(state.snapshot.camera.zoom, 1);
        state.apply(&UiCall::CameraZoom(2), &mut mods);
        assert_eq!(state.snapshot.camera.zoom, 3);
        state.snapshot.camera.rotation = 3;
        state.apply(&UiCall::CameraRotate(1), &mut mods);
        assert_eq!(state.snapshot.camera.rotation, 0);
        state.apply(&UiCall::CameraRotate(-1), &mut mods);
        assert_eq!(state.snapshot.camera.rotation, 3);
    }

    /// Tax rates stay within 0..=20 and funding within 0..=120; a stepped line's amount follows its value, and the
    /// month's income, expense and net are summed again.
    #[test]
    fn budget_steps_are_clamped_and_net_recomputed() {
        let (mut state, mut mods) = sample();
        let step = |kind, id: &str, delta| UiCall::BudgetStep { kind, id: id.into(), delta };
        let res = |state: &PreviewCityState| {
            state.snapshot.budget.tax_groups.iter().find(|t| t.id == "res").cloned().unwrap()
        };
        let before = res(&state);
        state.apply(&step(BudgetKind::Tax, "res", 1), &mut mods);
        let after = res(&state);
        assert_eq!(after.value, before.value + 1.0);
        assert!(after.monthly > before.monthly, "a higher rate brings in more");
        assert!(state.snapshot.budget.taxes.iter().filter(|t| t.zone == "res").all(|t| t.value == after.value));
        for _ in 0..30 {
            state.apply(&step(BudgetKind::Tax, "res", 1), &mut mods);
        }
        assert_eq!(res(&state).value, 20.0);
        let police = |state: &PreviewCityState| {
            state.snapshot.budget.services.iter().find(|s| s.id == "police").cloned().unwrap()
        };
        for _ in 0..15 {
            state.apply(&step(BudgetKind::Fund, "police", -10), &mut mods);
        }
        assert_eq!(police(&state).value, 0.0);
        assert_eq!(police(&state).monthly, 0);
        assert!(police(&state).low);
        for _ in 0..20 {
            state.apply(&step(BudgetKind::Fund, "police", 10), &mut mods);
        }
        assert_eq!(police(&state).value, 120.0);
        assert_eq!(police(&state).monthly, 6200 * 120 / 100, "the amount comes back with the funding");
        let funds = &state.snapshot.funds;
        let income: i64 = state.snapshot.budget.tax_groups.iter().map(|t| t.monthly).sum();
        let expense: i64 = state.snapshot.budget.services.iter().map(|s| s.monthly).sum();
        assert_eq!((funds.monthly_income, funds.monthly_expense), (income, expense));
        assert_eq!(funds.monthly_net, funds.monthly_income - funds.monthly_expense);
        assert!(!state.apply(&step(BudgetKind::Tax, "nope", 1), &mut mods).effect.is_empty());
    }

    /// Taking a loan adds its amount to the balance; repaying it takes it back while the city can pay.
    #[test]
    fn loan_take_and_repay() {
        let (mut state, mut mods) = sample();
        let balance = state.snapshot.funds.balance;
        let loan = |action, id: &str| UiCall::BudgetLoan { action, id: id.into() };
        let taken =
            |state: &PreviewCityState| state.snapshot.budget.loans.iter().find(|l| l.id == "loan-25000").unwrap().taken;
        state.apply(&loan(LoanAction::Take, "loan-25000"), &mut mods);
        assert!(taken(&state));
        assert_eq!(state.snapshot.funds.balance, balance + 25_000);
        state.apply(&loan(LoanAction::Take, "loan-25000"), &mut mods);
        assert_eq!(state.snapshot.funds.balance, balance + 25_000, "a loan is taken once");
        state.apply(&loan(LoanAction::Repay, "loan-25000"), &mut mods);
        assert!(!taken(&state));
        assert_eq!(state.snapshot.funds.balance, balance);
        state.snapshot.funds.balance = 10;
        state.apply(&loan(LoanAction::Take, "loan-5000"), &mut mods);
        state.apply(&loan(LoanAction::Repay, "loan-5000"), &mut mods);
        assert_eq!(state.snapshot.funds.balance, 10, "the 5000 loan was already taken: repaying needs the money");
        assert!(state.snapshot.budget.loans.iter().find(|l| l.id == "loan-5000").unwrap().taken);
    }

    /// Day and night is the world's: the snapshot does not change at all.
    #[test]
    fn day_night_changes_only_the_world() {
        let (mut state, mut mods) = sample();
        let mut last = state.snapshot.clone();
        state.apply(&UiCall::GameCommand(GameCommand::DayNight), &mut mods);
        assert!(state.world.night);
        assert!(state.snapshot.patch_into(&mut last).is_empty());
        state.apply(&UiCall::GameCommand(GameCommand::DayNight), &mut mods);
        assert!(!state.world.night);
    }

    /// The radio plays and pauses, and steps through its stations; save and snapshot say so in a toast that goes
    /// away by itself; quitting is logged and never quits.
    #[test]
    fn game_commands_radio_save_and_quit() {
        let (mut state, mut mods) = sample();
        let playing = state.snapshot.radio.playing;
        state.apply(&UiCall::GameCommand(GameCommand::RadioToggle), &mut mods);
        assert_eq!(state.snapshot.radio.playing, !playing);
        state.apply(&UiCall::GameCommand(GameCommand::RadioNext), &mut mods);
        assert_eq!(state.snapshot.radio.station, STATIONS[1].0);
        state.apply(&UiCall::GameCommand(GameCommand::Save), &mut mods);
        assert_eq!(state.snapshot.toasts.last().map(|t| t.text.as_str()), Some("City saved"));
        assert!(!state.advance(super::super::TOAST_SECONDS - 0.5));
        assert!(state.advance(1.0), "the toast went");
        assert!(state.snapshot.toasts.is_empty());
        let quit = state.apply(&UiCall::GameCommand(GameCommand::Quit), &mut mods);
        assert!(quit.wired && quit.effect.contains("quit"));
        assert_eq!(state.snapshot.scene, "city");
    }

    /// Leaving for the region keeps the city; the region shows.
    #[test]
    fn exit_region_shows_the_region() {
        let (mut state, mut mods) = sample();
        state.apply(&UiCall::GameCommand(GameCommand::ExitRegion), &mut mods);
        assert_eq!(state.snapshot.scene, "region");
        assert_eq!(state.world.city_kept.as_ref().map(|c| c.city.name.as_str()), Some("Big City"));
    }

    /// Data views switch and turn off; an advisor's briefing is read or dismissed; a deal is proposed and called
    /// off; a Sim is followed.
    #[test]
    fn views_advisors_neighbors_and_sims() {
        let (mut state, mut mods) = sample();
        state.apply(&UiCall::MapDataView("none".into()), &mut mods);
        assert_eq!(state.snapshot.data_views.active, "");
        let id = state.snapshot.data_views.views[1].id.clone();
        state.apply(&UiCall::MapDataView(id.clone()), &mut mods);
        assert_eq!(state.snapshot.data_views.active, id);
        state.apply(&UiCall::MapDataView("nope".into()), &mut mods);
        assert_eq!(state.snapshot.data_views.active, id, "an unknown view changes nothing");
        state.snapshot.advisors[1].fresh = true;
        let advisor = state.snapshot.advisors[1].id.clone();
        state.apply(&UiCall::AdvisorAct { id: advisor.clone(), action: AdvisorAction::Show }, &mut mods);
        assert!(!state.snapshot.advisors[1].fresh);
        let note_by = state.snapshot.notes[0].advisor.clone();
        state.apply(&UiCall::AdvisorAct { id: note_by.clone(), action: AdvisorAction::Dismiss }, &mut mods);
        assert!(state.snapshot.notes.iter().all(|n| n.advisor != note_by));
        state.apply(&UiCall::NeighborDeal { id: "oak-valley".into(), action: DealAction::Cancel }, &mut mods);
        let oak = state.snapshot.neighbors.cities.iter().find(|n| n.id == "oak-valley").unwrap();
        assert_eq!((oak.deal.as_str(), oak.monthly), ("", 0));
        let sum: i64 = state.snapshot.neighbors.cities.iter().map(|n| n.monthly).sum();
        assert_eq!(state.snapshot.neighbors.monthly, sum);
        state.apply(&UiCall::NeighborDeal { id: "oak-valley".into(), action: DealAction::Propose }, &mut mods);
        assert_eq!(state.snapshot.neighbors.cities.iter().find(|n| n.id == "oak-valley").unwrap().deal, "Proposed");
        state.apply(&UiCall::MySimAct { action: MySimAction::Follow, id: "sim-2".into() }, &mut mods);
        assert_eq!(state.world.followed.as_deref(), Some("sim-2"));
        assert!(state.snapshot.toasts.last().is_some_and(|t| t.text.contains("Tom Okafor")));
    }

    /// The tutorial moves on with its last answer and ends after its last window; any other answer ends it.
    #[test]
    fn tutorial_steps_and_ends() {
        let (mut state, mut mods) = sample();
        assert!(!state.apply(&UiCall::TutorialAnswer(0), &mut mods).effect.is_empty(), "no tutorial: logged");
        start_tutorial(&mut state);
        assert_eq!(state.snapshot.tutorial.as_ref().map(|t| t.title.as_str()), Some(TUTORIAL[0].0));
        state.apply(&UiCall::TutorialAnswer(1), &mut mods);
        assert_eq!(state.snapshot.tutorial.as_ref().map(|t| t.title.as_str()), Some(TUTORIAL[1].0));
        state.apply(&UiCall::TutorialAnswer(1), &mut mods);
        state.apply(&UiCall::TutorialAnswer(0), &mut mods);
        assert!(state.snapshot.tutorial.is_none(), "the last window's only answer ends it");
        start_tutorial(&mut state);
        state.apply(&UiCall::TutorialAnswer(0), &mut mods);
        assert!(state.snapshot.tutorial.is_none(), "Skip ends it");
    }

    /// A mod's key lights and goes dark with its panel; a widget's toggle flips, a slider takes the value sent.
    #[test]
    fn mod_action_toggles_its_key_panel_and_widgets() {
        let (mut state, mut mods) = sample();
        add_sample_mod_ui(&mut state);
        let action = |a: &str, payload| UiCall::ModAction { mod_id: "traffic_tint".into(), action: a.into(), payload };
        state.apply(&action("panel", json!(null)), &mut mods);
        assert!(state.snapshot.mod_toolbar[0].active && state.snapshot.mod_panels[0].open);
        state.apply(&action("panel/overlay", json!(true)), &mut mods);
        let widgets = &state.snapshot.mod_controls["traffic_tint/panel"].widgets;
        assert!(widgets.iter().find(|w| w.action == "panel/overlay").unwrap().on);
        state.apply(&action("panel/strength", json!(0.25)), &mut mods);
        let widgets = &state.snapshot.mod_controls["traffic_tint/panel"].widgets;
        assert_eq!(widgets.iter().find(|w| w.action == "panel/strength").unwrap().value, 0.25);
        state.apply(&action("panel", json!(false)), &mut mods);
        assert!(!state.snapshot.mod_toolbar[0].active && !state.snapshot.mod_panels[0].open);
    }

    /// Only a built-in theme can be switched to, as in the game; a folder's id is refused.
    #[test]
    fn ui_set_theme_reloads_builtin_only() {
        let (mut state, mut mods) = sample();
        let builtin = state.apply(&UiCall::UiSetTheme("modern-l".into()), &mut mods);
        assert_eq!(builtin.reload_builtin.as_deref(), Some("modern-l"));
        assert!(builtin.wired);
        let folder = state.apply(&UiCall::UiSetTheme("my-folder".into()), &mut mods);
        assert_eq!(folder.reload_builtin, None);
        assert!(!folder.wired);
    }

    /// The keys the HUD hands over: the digits set the speed, `p` pauses, Escape puts the tool down; anything else
    /// is nothing to the preview.
    #[test]
    fn game_keys_set_speed_and_cancel() {
        let (state, _) = sample();
        assert_eq!(state.game_key(&UiInput::Char('3')), Some(UiCall::SimSetSpeed(3)));
        assert_eq!(state.game_key(&UiInput::Char('0')), Some(UiCall::SimSetSpeed(0)));
        assert_eq!(state.game_key(&UiInput::Char('p')), Some(UiCall::SimSetSpeed(0)));
        assert_eq!(state.game_key(&UiInput::Key(UiKey::Escape)), Some(UiCall::ToolCancel));
        assert_eq!(state.game_key(&UiInput::Char('4')), None);
        assert_eq!(state.game_key(&UiInput::Key(UiKey::Left)), None);
        assert_eq!(GAME_KEYS.len(), 6);
    }

    /// In Portuguese the build menus' and groups' labels are the Portuguese ones; back in English they are the
    /// English ones again.
    #[test]
    fn locale_relabels_the_build_menus() {
        let (mut state, mods) = sample();
        state.set_locale(Locale::PtBr, &mods);
        let zones = state.snapshot.build_menu.iter().find(|c| c.id == "zones").unwrap();
        assert_eq!(zones.label, "Zonas");
        assert_eq!(zones.groups[0].label, "Residencial");
        state.set_locale(Locale::En, &mods);
        assert_eq!(state.snapshot.build_menu.iter().find(|c| c.id == "zones").unwrap().label, "Zones");
    }

    /// An unfounded city: God mode, not established, a new name; the dialog's text follows the language.
    #[test]
    fn unfound_and_the_establish_dialog_in_another_language() {
        let (mut state, mut mods) = sample();
        unfound(&mut state);
        assert_eq!(state.snapshot.city.name, "New City");
        assert_eq!(state.snapshot.city.population, 0);
        state.set_locale(Locale::De, &mods);
        state.apply(&UiCall::CitySetMode(CityMode::Mayor), &mut mods);
        assert_eq!(state.snapshot.modal.as_ref().map(|m| m.title.as_str()), Some("Stadt gründen"));
    }

    /// The God mode tray has a row long enough to scroll.
    #[test]
    fn unfounded_terraform_row_has_twelve_tools() {
        let (mut state, _) = sample();
        unfound(&mut state);
        let terraform = state.snapshot.build_menu.iter().find(|c| c.id == "terraform").unwrap();
        assert_eq!(terraform.groups[0].items.len(), 12);
    }

    /// The modal's check box follows the call.
    #[test]
    fn modal_check_flips_the_box() {
        let (mut state, mut mods) = sample();
        show_advisor_modal(&mut state);
        state.apply(&UiCall::ModalCheck(true), &mut mods);
        assert!(state.snapshot.modal.as_ref().unwrap().checked);
        state.apply(&UiCall::ModalAnswer(0), &mut mods);
        assert!(state.snapshot.modal.is_none());
    }
}
