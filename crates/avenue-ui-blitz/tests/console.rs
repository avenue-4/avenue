//! The Console theme through the Blitz backend: every screen builds without errors, the holes the game draws into
//! are where they belong, and the keys route to the right calls or open the right panels.
mod common;

use avenue_ui::{
    AdvisorAction, BudgetKind, CityMode, GameCommand, RegionAction, Size, ThemeSet, UiCall, UiInput, UiKey, UiSession,
    UiStateSnapshot,
};
use avenue_ui_blitz::BlitzBackend;
use common::{paint, pixel};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;

/// The Console's sample state: a city in full swing, and its region.
fn sample() -> UiStateSnapshot {
    serde_json::from_str(include_str!("common/console.json")).expect("the sample state reads")
}

fn console(state: &UiStateSnapshot) -> UiSession<BlitzBackend> {
    console_at(state, WIDTH, HEIGHT)
}

fn console_at(state: &UiStateSnapshot, width: u32, height: u32) -> UiSession<BlitzBackend> {
    let size = Size { width, height };
    let mut session = UiSession::new(BlitzBackend::new(size, 1.0), ThemeSet::builtin("default"), size, 1.0);
    session.set_state(state);
    session
}

fn count(session: &mut UiSession<BlitzBackend>, selector: &str) -> usize {
    session.query(selector).len()
}

fn click(session: &mut UiSession<BlitzBackend>, selector: &str) -> Vec<UiCall> {
    session.click(selector).unwrap_or_else(|| panic!("nothing matches {selector}"))
}

fn tool(kind: &str, id: &str) -> UiCall {
    UiCall::ToolSelect { kind: kind.into(), id: id.into() }
}

/// The widest part of every node a selector matches.
fn width_of(session: &mut UiSession<BlitzBackend>, selector: &str) -> f32 {
    session.query(selector).iter().map(|n| n.rect.width).fold(0.0, f32::max)
}

/// On smaller screens the bar slims down and every key stays on the screen; below 1550 px the readouts move from
/// the bar into the strip, and the notes stand above an open build menu.
#[test]
fn the_bar_fits_smaller_screens() {
    for (width, height) in [(1920, 1080), (1600, 1200), (1280, 1024)] {
        let mut session = console_at(&sample(), width, height);
        let right = session.query(".bar .key").iter().map(|n| n.rect.x + n.rect.width).fold(0.0, f32::max);
        assert!(right <= width as f32, "{width}: the last key ends at {right}");
        let strip_readouts = width_of(&mut session, ".strip .s-mini") > 0.0;
        let bar_readouts = width_of(&mut session, ".bar .stats") > 0.0;
        assert_eq!((strip_readouts, bar_readouts), (width < 1550, width >= 1550), "{width}");
    }
    let mut session = console_at(&sample(), 1280, 1024);
    let low = session.query(".notes").first().map(|n| n.rect.y).expect("the notes are shown");
    click(&mut session, ".key[data-key=zones]");
    let raised = session.query(".notes").first().map(|n| n.rect.y).expect("the notes are shown");
    assert!(raised < low - 200.0, "the notes rise over the build menu: {low} -> {raised}");
    let tray = session.query(".tray").first().map(|n| n.rect.x).expect("the build menu is open");
    let block = session.query(".mapblock").first().map(|n| n.rect.x + n.rect.width).expect("the map block is shown");
    assert!(tray >= block, "the build menu clears the map block: {tray} < {block}");
}

/// The city HUD has every part of the design, built from the theme's own templates with no error.
#[test]
fn the_city_console_builds_every_part() {
    let mut session = console(&sample());
    assert_eq!(session.errors(), Vec::new());
    for part in [
        ".strip",
        ".strip .speed",
        ".s-date",
        ".s-city",
        ".ticker",
        ".radio",
        ".bar",
        ".stats",
        ".keys.build",
        ".rci",
        ".keys.mayor",
    ] {
        assert_eq!(count(&mut session, part), 1, "{part}");
    }
    assert_eq!(count(&mut session, ".mapblock"), 1);
    assert_eq!(count(&mut session, ".hump .modes button"), 3);
    assert_eq!(count(&mut session, ".strip .speed button"), 4);
    // Mayor mode: five build menus, three tool keys; five views and the budget.
    assert_eq!(count(&mut session, ".keys.build .key"), 8);
    assert_eq!(count(&mut session, ".keys.mayor .key"), 6);
    assert_eq!(count(&mut session, ".rci .rc .bi i"), 3);
    assert_eq!(count(&mut session, ".s-rating .segs i.on"), 7);
    assert_eq!(count(&mut session, ".notes .note"), 3);
    assert_eq!(count(&mut session, ".key[data-key=civic] .pip"), 1, "a fresh menu shows its pip");
    // The news lamps: one urgent line, one good line.
    assert_eq!(count(&mut session, ".ticker .lamp.bad"), 1);
    assert_eq!(count(&mut session, ".ticker .lamp.good"), 1);
    assert!(
        session.query(".s-funds").first().is_some_and(|n| n.text.contains("§1,248,300") && n.text.contains("+4,120"))
    );
    // Nothing that opens on demand is open yet.
    for closed in [".tray", ".panel", ".win", ".scrim", ".pop"] {
        assert_eq!(count(&mut session, closed), 0, "{closed}");
    }
}

/// The game draws the minimap and the advisors' heads: each has its own hole, inside the part that frames it.
#[test]
fn the_minimap_and_the_advisor_faces_are_holes() {
    let mut session = console(&sample());
    let regions = session.view_regions();
    let minimap = regions.iter().find(|r| r.name == "minimap").expect("the minimap hole");
    let block = session.query(".mapblock")[0].rect;
    assert!(minimap.rect.width >= 130.0, "{:?}", minimap.rect);
    assert_eq!(minimap.rect.width, minimap.rect.height, "the map is square, so is its hole: {:?}", minimap.rect);
    assert!(minimap.rect.x >= block.x && minimap.rect.x + minimap.rect.width <= block.x + block.width);
    assert!(minimap.rect.y >= block.y && minimap.rect.y + minimap.rect.height <= block.y + block.height);
    let faces: Vec<&str> = regions.iter().filter_map(|r| r.name.strip_prefix("advisor-face:")).collect();
    assert_eq!(faces, ["transport", "finance", "safety"], "one face per advisor note");

    // The advisors' view: seven faces in the roster and the picked advisor's portrait.
    session.click(".key[data-key=advisors]");
    let regions = session.view_regions();
    let faces = regions.iter().filter(|r| r.name.starts_with("advisor-face:")).count();
    assert_eq!(faces, 3 + 7 + 1);
    // The budget's "Ask advisors" key and a question asked by an advisor have faces too.
    session.click(".key[data-key=budget]");
    assert!(session.view_regions().iter().any(|r| r.name == "advisor-face:finance" && r.rect.width < 30.0));
    let mut state = sample();
    state.modal = Some(avenue_ui::state::ModalState {
        title: "Reconcile city edges?".into(),
        text: "The edges of your city are at different altitudes.".into(),
        buttons: vec!["Cancel".into(), "Reconcile now".into()],
        advisor_role: "assistant".into(),
        ..Default::default()
    });
    session.set_state(&state);
    assert!(session.view_regions().iter().any(|r| r.name == "advisor-face:assistant" && r.rect.width > 60.0));
}

/// An open window hides the advisor notes (`display: none` on `.notes`); their faces are holes inside the notes, so
/// they go with them, and come back when the window closes. A hole the game still fills with a head while its note
/// is hidden would draw bare grey heads over the city, beside the window.
#[test]
fn hidden_notes_leave_no_face_holes() {
    let mut session = console(&sample());
    let faces = |session: &mut UiSession<BlitzBackend>| {
        session.view_regions().into_iter().filter(|r| r.name.starts_with("advisor-face:")).count()
    };
    assert_eq!(faces(&mut session), 3, "one face per note");
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(3)");
    assert_eq!(count(&mut session, ".win.options"), 1);
    assert_eq!(faces(&mut session), 0, "the options window hides the notes and their faces");
    assert!(session.view_regions().iter().any(|r| r.name == "minimap"), "a hole that is shown stays");
    click(&mut session, ".win.options .k[data-key=close]");
    assert_eq!(faces(&mut session), 3, "back with the notes");
}

/// Avenue-only. Only a shown `<av-view>` is cut out of the picture: with the options window up, the faces of the
/// notes it hides leave no see-through spot in the dimmed screen. Why: the game draws nothing into a hidden hole, so
/// a cut one shows the bare city through the scrim, out of place in a corner of the screen.
#[test]
fn hidden_holes_are_not_cut_out_of_the_picture() {
    let mut session = console(&sample());
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(3)");
    let layer = paint(&mut session);
    let shown = session.view_regions();
    let width = layer.width as usize;
    let stray: Vec<(usize, usize)> = layer
        .pixels
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, rgba)| rgba[3] == 0)
        .map(|(at, _)| (at % width, at / width))
        .filter(|&(x, y)| !shown.iter().any(|hole| hole.rect.contains(x as f32 + 0.5, y as f32 + 0.5)))
        .collect();
    assert!(
        stray.is_empty(),
        "{} see-through pixels outside the shown holes, the first at {:?}",
        stray.len(),
        stray.first()
    );
}

/// While the game draws no heads, a face is the advisors' icon in the bezel instead of a hole: a hole nobody fills
/// would show the city through the HUD.
#[test]
fn without_heads_the_faces_are_icons_not_holes() {
    let mut state = sample();
    state.advisor_faces = false;
    let mut session = console(&state);
    session.click(".key[data-key=advisors]");
    assert!(!session.view_regions().iter().any(|r| r.name.starts_with("advisor-face:")));
    assert_eq!(count(&mut session, ".head .av-icon"), 3 + 7);
    assert_eq!(count(&mut session, ".portrait .av-icon"), 1);
}

/// The strip, the map block and the mode switch call the game directly.
#[test]
fn speed_mode_and_camera_keys_call_the_game() {
    let mut session = console(&sample());
    assert_eq!(click(&mut session, ".speed button[data-speed=\"0\"]"), [UiCall::SimSetSpeed(0)]);
    assert_eq!(click(&mut session, ".speed button[data-speed=\"3\"] svg"), [UiCall::SimSetSpeed(3)]);
    assert_eq!(click(&mut session, ".modes button[data-mode=god]"), [UiCall::CitySetMode(CityMode::God)]);
    assert_eq!(click(&mut session, ".modes button[data-mode=mysim]"), [UiCall::CitySetMode(CityMode::MySim)]);
    assert_eq!(click(&mut session, "[data-cam=zoom-in]"), [UiCall::CameraZoom(1)]);
    assert_eq!(click(&mut session, "[data-cam=zoom-out]"), [UiCall::CameraZoom(-1)]);
    assert_eq!(click(&mut session, "[data-cam=rotate-ccw]"), [UiCall::CameraRotate(-1)]);
    assert_eq!(click(&mut session, "[data-cam=rotate-cw]"), [UiCall::CameraRotate(1)]);
    assert_eq!(count(&mut session, ".k[data-key=undo]"), 0, "the game has no undo, so the map block shows no key");
    assert_eq!(click(&mut session, ".k[data-key=day-night]"), [UiCall::GameCommand(GameCommand::DayNight)]);
    assert_eq!(click(&mut session, ".k[data-key=radio-next]"), [UiCall::GameCommand(GameCommand::RadioNext)]);
    assert_eq!(click(&mut session, ".key[data-key=query]"), [tool("query", "query")]);
    assert_eq!(click(&mut session, ".key[data-key=bulldoze]"), [tool("bulldoze", "bulldoze")]);
}

/// The pause key lights when the game reports the pause, and only then: a click only asks the game to pause, the
/// lamp waits for the game's next state, and a pause the game makes by itself (a key, a dialog) lights it too.
/// Why: the speed keys show the simulator's speed (0 paused, 1 slow, 2 medium, 3 fast), as the game's own pause
/// button follows the simulator's pause state rather than the click.
#[test]
fn the_pause_key_lights_with_the_games_pause() {
    let mut state = sample();
    state.speed = 2;
    let mut session = console(&state);
    let lit = |session: &mut UiSession<BlitzBackend>| {
        (0..4).filter(|s| count(session, &format!(".speed button.on[data-speed=\"{s}\"]")) == 1).collect::<Vec<_>>()
    };
    assert_eq!(lit(&mut session), [2]);
    assert_eq!(click(&mut session, ".speed button[data-speed=\"0\"]"), [UiCall::SimSetSpeed(0)]);
    assert_eq!(lit(&mut session), [2], "the click alone does not light the pause key");
    state.speed = 0;
    session.set_state(&state);
    assert_eq!(lit(&mut session), [0], "the game paused");
    state.speed = 3;
    session.set_state(&state);
    assert_eq!(lit(&mut session), [3], "the game resumed at another speed");
    state.speed = 0;
    session.set_state(&state);
    assert_eq!(lit(&mut session), [0], "a pause the game made by itself");
}

/// A build key opens its menu over the bar; a tab picks a group; a tile picks the tool; the key closes it again.
#[test]
fn build_keys_open_their_menu_and_tiles_pick_tools() {
    let mut session = console(&sample());
    assert_eq!(click(&mut session, ".key[data-key=transport]"), []);
    assert_eq!(count(&mut session, ".tray[data-menu=transport]"), 1);
    assert_eq!(count(&mut session, ".key[data-key=transport].on"), 1);
    assert_eq!(count(&mut session, ".tray .tiles[data-group=roads] .tile"), 6);
    assert_eq!(count(&mut session, ".tray .groups button"), 6);
    assert_eq!(click(&mut session, ".tray .tile:nth-child(2)"), [tool("network", "roads")]);
    click(&mut session, ".groups button[data-group=rail]");
    // A group longer than the plate keeps all its tiles in one row that scrolls across, with a rail under it.
    assert_eq!(count(&mut session, ".tray .tiles[data-group=rail] .tile"), 11);
    assert_eq!(count(&mut session, ".tray .rail[data-rail=rail]"), 1);
    assert!(session.query(".tray .tray-title")[0].text.contains("Rail"));
    // Another menu remembers nothing of this one's tab.
    click(&mut session, ".key[data-key=utilities]");
    assert_eq!(count(&mut session, ".tray[data-menu=utilities] .tiles[data-group=power]"), 1);
    click(&mut session, ".key[data-key=transport]");
    assert_eq!(count(&mut session, ".tray .tiles[data-group=rail]"), 1, "the transport menu kept its tab");
    click(&mut session, ".key[data-key=transport]");
    assert_eq!(count(&mut session, ".tray"), 0);

    // Zones: the groups sit side by side under captions, without tabs.
    click(&mut session, ".key[data-key=zones]");
    assert_eq!(count(&mut session, ".tray .zg"), 4);
    assert_eq!(count(&mut session, ".tray .zcap"), 4);
    assert_eq!(count(&mut session, ".tray .groups"), 0);
    assert_eq!(click(&mut session, ".zg[data-group=commercial] .tile"), [tool("zone", "low-density-commercial")]);
}

/// The mayor keys are small keys in a grid three across inside their recess on the bar: two rows of three in Mayor
/// mode, filled row by row from the advisors to the budget, and one row of three in MySim mode. They keep the
/// advisors' pip and the sunk state of the large keys, and leave the build keys centred on the screen, where the
/// build menu stands.
#[test]
fn the_mayor_keys_make_a_small_grid() {
    let distinct = |mut values: Vec<f32>| {
        values.sort_by(f32::total_cmp);
        values.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        values
    };
    let mut state = sample();
    let mut session = console(&state);
    let recess = session.query(".keys.mayor").first().map(|n| n.rect).expect("the mayor keys");
    let large = width_of(&mut session, ".keys.build .key");
    assert_eq!(count(&mut session, ".keys.mayor .key"), 6);
    let order = ["advisors", "opinion", "data", "graphs", "neighbors", "budget"];
    let keys: Vec<_> = order
        .iter()
        .map(|key| {
            let found = session.query(&format!(".keys.mayor .key[data-key={key}]"));
            found.first().map(|n| n.rect).unwrap_or_else(|| panic!("no {key} key"))
        })
        .collect();
    let columns = distinct(keys.iter().map(|r| r.x).collect());
    let rows = distinct(keys.iter().map(|r| r.y).collect());
    assert_eq!((columns.len(), rows.len()), (3, 2), "three across, two high: {keys:?}");
    for (i, (key, r)) in order.iter().zip(&keys).enumerate() {
        assert_eq!((r.x, r.y), (columns[i % 3], rows[i / 3]), "{key} fills the grid row by row");
        assert!(r.width < large * 0.75, "{key} is a small key: {} against {large}", r.width);
        assert!(r.x >= recess.x && r.x + r.width <= recess.x + recess.width, "{key} inside the recess {recess:?}");
        assert!(r.y >= recess.y && r.y + r.height <= recess.y + recess.height, "{key} inside the recess {recess:?}");
    }
    assert_eq!(count(&mut session, ".keys.mayor .key[data-key=advisors] .pip"), 1, "the notes light the advisors' pip");
    let build = session.query(".keys.build").first().map(|n| n.rect).expect("the build keys");
    let middle = build.x + build.width / 2.0;
    assert!((middle - WIDTH as f32 / 2.0).abs() <= 1.0, "the build keys are centred on the screen: {middle}");
    click(&mut session, ".keys.mayor .key[data-key=graphs]");
    assert_eq!(count(&mut session, ".keys.mayor .key.on"), 1);
    assert_eq!(count(&mut session, ".keys.mayor .key.on[data-key=graphs]"), 1);

    state.city.mode = "mysim".into();
    session.set_state(&state);
    let keys: Vec<_> = session.query(".keys.mayor .key").iter().map(|n| n.rect).collect();
    assert_eq!(keys.len(), 3);
    assert_eq!(distinct(keys.iter().map(|r| r.y).collect()).len(), 1, "one row: {keys:?}");
    let centre = |r: &avenue_ui::Rect| r.y + r.height / 2.0;
    assert!((centre(&keys[0]) - centre(&recess)).abs() <= 1.0, "the row is centred in the recess: {keys:?}");
}

/// The mayor keys open one view of the panel at a time; the same key or the close key shuts it.
#[test]
fn mayor_keys_open_and_close_the_panel() {
    let mut session = console(&sample());
    for (key, inside) in [
        ("opinion", ".poll"),
        ("data", ".pick.cols2 button"),
        ("graphs", ".plot svg line"),
        ("neighbors", ".deal"),
        ("advisors", ".adv"),
    ] {
        assert_eq!(click(&mut session, &format!(".key[data-key={key}]")), []);
        assert_eq!(count(&mut session, &format!(".panel[data-panel={key}]")), 1, "{key}");
        assert!(count(&mut session, &format!(".panel {inside}")) > 0, "{key} shows {inside}");
        assert_eq!(count(&mut session, ".panel"), 1);
    }
    assert_eq!(count(&mut session, ".notes.over-panel"), 1, "the notes stand above an open panel");
    click(&mut session, ".panel .k[data-key=close-panel]");
    assert_eq!(count(&mut session, ".panel"), 0);
    // The demand meters open the detailed demand.
    click(&mut session, ".rci");
    assert_eq!(count(&mut session, ".panel[data-panel=demand] .db"), 14);
    click(&mut session, ".rci");
    assert_eq!(count(&mut session, ".panel"), 0);
    // Picking a data view and a graph.
    click(&mut session, ".key[data-key=data]");
    assert_eq!(click(&mut session, ".panel [data-view-id=crime]"), [UiCall::MapDataView("crime".into())]);
    click(&mut session, ".key[data-key=graphs]");
    click(&mut session, ".panel button[data-graph=crime]");
    assert_eq!(count(&mut session, ".plotbox[data-graph=crime] .empty-plot"), 1, "a graph without months says so");
    // An advisor's briefing and its keys.
    click(&mut session, ".key[data-key=advisors]");
    click(&mut session, ".adv[data-advisor=safety]");
    assert!(session.query(".briefing .br-text")[0].text.contains("Fire coverage is thin"));
    assert_eq!(
        click(&mut session, ".briefing .gbtn"),
        [UiCall::AdvisorAct { id: "safety".into(), action: AdvisorAction::Show }]
    );
}

/// The budget window: its tabs, its steppers and loans, and the keys that close it.
#[test]
fn the_budget_window_opens_steps_and_closes() {
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=budget]");
    assert_eq!(count(&mut session, ".win.budget"), 1);
    assert_eq!(count(&mut session, ".grid.taxes .gr"), 3);
    assert_eq!(count(&mut session, ".grid.services .gr.warn"), 1);
    assert_eq!(
        click(&mut session, ".gr[data-tax=res] .step button:last-child"),
        [UiCall::BudgetStep { kind: BudgetKind::Tax, id: "res".into(), delta: 1 }]
    );
    click(&mut session, ".win.budget [data-tab=taxes]");
    assert_eq!(count(&mut session, ".grid.taxes .gr"), 9);
    click(&mut session, ".win.budget [data-tab=loans]");
    assert_eq!(count(&mut session, ".grid.loans .gr"), 4);
    assert_eq!(
        click(&mut session, ".gr[data-loan=loan-25000] .gbtn"),
        [UiCall::BudgetLoan { action: avenue_ui::LoanAction::Take, id: "loan-25000".into() }]
    );
    click(&mut session, ".win.budget .k[data-key=close]");
    assert_eq!(count(&mut session, ".win"), 0);
}

/// The options list of the map block, the options window and the questions it leads to.
#[test]
fn options_and_dialogs_open_and_close() {
    let mut session = console(&sample());
    click(&mut session, ".k[data-key=options]");
    assert_eq!(count(&mut session, ".pop.options-pop"), 1);
    assert_eq!(click(&mut session, ".options-pop button:first-child"), [UiCall::GameCommand(GameCommand::Save)]);
    assert_eq!(count(&mut session, ".pop"), 0, "a command from the list closes it in the same click");
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(5)");
    assert_eq!(count(&mut session, ".pop"), 0, "opening a dialog closes the list");
    assert_eq!(count(&mut session, ".scrim [data-dialog=quit]"), 1);
    assert_eq!(click(&mut session, "[data-dialog=quit] .btn.primary"), [UiCall::GameCommand(GameCommand::Quit)]);
    click(&mut session, "[data-dialog=quit] .btn:not(.primary)");
    assert_eq!(count(&mut session, ".scrim"), 0);
    // The options window: three tabs of settings the game reports.
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(3)");
    assert_eq!(count(&mut session, ".win.options [data-setting]"), 4);
    assert_eq!(
        click(&mut session, ".win.options [data-setting=cityNames]"),
        [UiCall::SettingsSet { id: "cityNames".into(), value: serde_json::json!(false) }]
    );
    click(&mut session, ".win.options [data-tab=audio]");
    assert_eq!(count(&mut session, ".win.options .slider-row"), 2);
    // Hiding the console leaves only the key that brings it back.
    click(&mut session, ".win.options .k[data-key=close]");
    click(&mut session, ".k[data-key=hide]");
    assert_eq!(count(&mut session, ".bar") + count(&mut session, ".strip"), 0);
    click(&mut session, ".unhide .k");
    assert_eq!(count(&mut session, ".bar"), 1);
}

/// A question the game asks answers with the index of the chosen button.
#[test]
fn the_game_dialog_answers_by_index() {
    let mut state = sample();
    state.modal = Some(avenue_ui::state::ModalState {
        title: "Reconcile city edges?".into(),
        text: "Reconciling smooths the border terrain.".into(),
        buttons: vec!["Cancel".into(), "Reconcile now".into()],
        advisor_role: String::new(),
        ..Default::default()
    });
    let mut session = console(&state);
    assert_eq!(count(&mut session, ".scrim [data-dialog=game] .btn.primary"), 1);
    assert_eq!(click(&mut session, "[data-answer=\"1\"]"), [UiCall::ModalAnswer(1)]);
    assert_eq!(click(&mut session, "[data-answer=\"0\"]"), [UiCall::ModalAnswer(0)]);
}

/// A question with nothing to say but its answers and no title (the tutorial's exit question) shows no empty text
/// well and no empty title bar: the dialog is its buttons. A question with a check box shows it under the text, and
/// a click on it asks for the other state.
#[test]
fn the_game_dialog_drops_an_empty_body_and_shows_its_check_box() {
    let body = |session: &mut UiSession<BlitzBackend>| {
        let found = session.query(".scrim [data-dialog=game] .dialog-body");
        assert_eq!(found.len(), 1);
        found[0].rect.height
    };
    let head =
        |session: &mut UiSession<BlitzBackend>| session.query(".scrim [data-dialog=game] .win-head")[0].rect.height;
    let mut state = sample();
    state.modal = Some(avenue_ui::state::ModalState {
        buttons: vec!["Cancel".into(), "Exit and Play City".into(), "Exit to Region".into()],
        ..Default::default()
    });
    let mut session = console(&state);
    assert_eq!(count(&mut session, ".scrim [data-dialog=game] .btn"), 3);
    assert_eq!(body(&mut session), 0.0, "no body without text");
    assert_eq!(head(&mut session), 0.0, "no head without a title");
    assert_eq!(count(&mut session, "[data-modal-check]"), 0);
    state.modal = Some(avenue_ui::state::ModalState {
        title: "Edges".into(),
        text: "The edges of your city are at different altitudes.".into(),
        buttons: vec!["Cancel".into(), "Reconcile now".into()],
        check: "Don't prompt me again".into(),
        ..Default::default()
    });
    session.set_state(&state);
    assert!(body(&mut session) > 40.0, "the text and the check box");
    assert!(head(&mut session) > 0.0, "a titled dialog keeps its head");
    let check = session.query("[data-modal-check]");
    assert_eq!(check.len(), 1);
    assert!(check[0].text.contains("Don't prompt me again"));
    assert!(!check[0].class.split(' ').any(|c| c == "on"));
    assert_eq!(click(&mut session, "[data-modal-check]"), [UiCall::ModalCheck(true)]);
    state.modal.as_mut().unwrap().checked = true;
    session.set_state(&state);
    assert!(session.query("[data-modal-check]")[0].class.split(' ').any(|c| c == "on"));
    assert_eq!(click(&mut session, "[data-modal-check]"), [UiCall::ModalCheck(false)]);
}

/// The tutorial's window is a card with its text and the answers; each answer routes to the game by index, and an
/// open window takes the advisor notes out of its way.
#[test]
fn the_tutorial_card_renders_and_answers() {
    let mut state = sample();
    assert_eq!(count(&mut console(&state), "[data-tutorial]"), 0);
    state.tutorial = Some(avenue_ui::state::TutorialState {
        title: "So You Want a Big, Rich City".into(),
        paragraphs: vec![
            avenue_ui::state::TutorialParagraph {
                text: "This tutorial assumes that you know how.".into(),
                bold: false,
            },
            avenue_ui::state::TutorialParagraph { text: "Click Continue to Begin.".into(), bold: true },
        ],
        buttons: vec!["Exit Tutorial".into(), "Continue".into()],
    });
    let mut session = console(&state);
    assert_eq!(count(&mut session, "[data-tutorial] p"), 2);
    assert_eq!(count(&mut session, "[data-tutorial] p.strong"), 1);
    assert_eq!(count(&mut session, "[data-tutorial] .gbtn.primary"), 1);
    assert_eq!(click(&mut session, "[data-tutorial-answer=\"1\"]"), [UiCall::TutorialAnswer(1)]);
    assert_eq!(click(&mut session, "[data-tutorial-answer=\"0\"]"), [UiCall::TutorialAnswer(0)]);
    state.tutorial = None;
    session.set_state(&state);
    assert_eq!(count(&mut session, "[data-tutorial]"), 0);
}

/// The tutorial card never covers what the player is told to use: the advisor notes step aside while it is up, and
/// an open window (the budget) sends the card down to the corner above the key bar.
#[test]
fn the_tutorial_card_keeps_out_of_the_way() {
    let mut state = sample();
    state.tutorial = Some(avenue_ui::state::TutorialState {
        title: "Turn This City Around".into(),
        paragraphs: vec![avenue_ui::state::TutorialParagraph {
            text: "Raise the funding of schools.".into(),
            bold: false,
        }],
        buttons: vec!["Exit Tutorial".into(), "Continue".into()],
    });
    let mut session = console_at(&state, 1600, 1200);
    let visible = |session: &mut UiSession<BlitzBackend>, sel: &str| {
        session.query(sel).first().is_some_and(|n| n.rect.width > 0.0 && n.rect.height > 0.0)
    };
    assert!(visible(&mut session, "[data-tutorial]"));
    assert!(!visible(&mut session, ".notes"), "the notes step aside while the tutorial is up");
    session.click(".key[data-key=budget]");
    let card = session.query("[data-tutorial]")[0].rect;
    let window = session.query(".win.budget")[0].rect;
    let apart = card.x >= window.x + window.width
        || window.x >= card.x + card.width
        || card.y >= window.y + window.height
        || window.y >= card.y + card.height;
    assert!(apart, "the card covers the budget: {card:?} {window:?}");
}

/// Before the game reports its build menus, the usual keys of the mode stand on the bar and ask the game for its own
/// menus.
#[test]
fn without_menus_the_usual_build_keys_ask_the_game() {
    let mut state = sample();
    state.build_menu.clear();
    let mut session = console(&state);
    assert_eq!(count(&mut session, ".keys.build .key"), 8);
    assert_eq!(click(&mut session, ".key[data-key=civic]"), [tool("menu", "civic")]);
    state.city.mode = "god".into();
    session.set_state(&state);
    assert_eq!(click(&mut session, ".key[data-key=disasters]"), [tool("menu", "disasters")]);
}

/// God and MySim modes put their own menus on the build keys and MySim adds its roster.
#[test]
fn each_mode_has_its_own_keys() {
    let mut state = sample();
    state.city.mode = "god".into();
    let mut session = console(&state);
    assert_eq!(count(&mut session, ".keys.build .key[data-key=terraform]"), 1);
    assert_eq!(count(&mut session, ".keys.build .key[data-key=zones]"), 0);
    assert_eq!(count(&mut session, ".keys.build .key[data-key=emergency]"), 0);
    click(&mut session, ".key[data-key=disasters]");
    assert_eq!(click(&mut session, ".tray .tile:first-child"), [tool("disaster", "dis-fire")]);
    state.city.mode = "mysim".into();
    session.set_state(&state);
    assert_eq!(count(&mut session, ".hump .modes button.on[data-mode=mysim]"), 1);
    click(&mut session, ".key[data-key=mysim]");
    assert_eq!(count(&mut session, ".panel[data-panel=mysim] .sim"), 2);
}

/// The region: one strip along the top, the key plate hanging from it, the tags, outlines and the city card.
#[test]
fn the_region_view_builds_and_routes() {
    let mut state = sample();
    state.scene = "region".into();
    let mut session = console(&state);
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(count(&mut session, ".bar") + count(&mut session, ".mapblock"), 0);
    assert_eq!(count(&mut session, ".strip.top"), 1);
    assert_eq!(count(&mut session, ".hanger .mk"), 6);
    assert_eq!(count(&mut session, ".tag"), 8, "the picked city's tag gives way to its card");
    assert_eq!(count(&mut session, "svg.outline") + count(&mut session, ".outlines"), 0, "the map draws its grid");
    let strip = session.query(".strip.top")[0].rect;
    assert!(strip.y < 1.0 && strip.height >= 33.0, "{strip:?}");
    // The card is pinned above the picked tile.
    let card = session.query(".rcard .q-plate")[0].rect;
    assert!(card.y + card.height < 640.0 && card.x < 816.0 && card.x + card.width > 816.0, "{card:?}");
    assert_eq!(
        click(&mut session, ".rcard .btn.primary"),
        [UiCall::RegionAct { action: RegionAction::Play, id: "big-city".into() }]
    );
    assert_eq!(
        click(&mut session, ".tag[data-city=northgate]"),
        [UiCall::RegionAct { action: RegionAction::Pick, id: "northgate".into() }]
    );
    assert_eq!(
        click(&mut session, ".mk[data-key=names]"),
        [UiCall::RegionAct { action: RegionAction::ToggleNames, id: String::new() }]
    );
    assert_eq!(count(&mut session, ".mk.tg.on"), 2);
    // The region menu and its dialogs.
    click(&mut session, ".mk[data-key=region]");
    assert_eq!(count(&mut session, ".region-pop [data-region]"), 4);
    click(&mut session, ".region-pop [data-key=delete-region]");
    assert_eq!(count(&mut session, ".pop"), 0);
    assert_eq!(
        click(&mut session, "[data-dialog=delete] .btn.danger"),
        [UiCall::RegionAct { action: RegionAction::Delete, id: String::new() }]
    );
    assert_eq!(count(&mut session, ".scrim"), 0, "the answer closes the question in the same click");
    click(&mut session, ".mk[data-key=region]");
    click(&mut session, ".region-pop [data-key=delete-region]");
    click(&mut session, "[data-dialog=delete] .btn:not(.danger)");
    assert_eq!(count(&mut session, ".scrim"), 0);
    // Unclaimed land offers to found a city.
    state.region.picked.as_mut().unwrap().city = String::new();
    state.region.picked.as_mut().unwrap().text = "Nobody has founded a city here yet.".into();
    session.set_state(&state);
    click(&mut session, ".rcard [data-key=found]");
    assert_eq!(count(&mut session, ".scrim [data-dialog=found]"), 1);
    assert_eq!(
        click(&mut session, "[data-dialog=found] .btn.primary"),
        [UiCall::RegionAct { action: RegionAction::Found, id: String::new() }]
    );
}

/// The enamel's grain is the theme's own picture, served from the theme: a flat stretch of the strip is not one
/// flat colour.
#[test]
fn the_grain_picture_loads_from_the_theme() {
    let mut session = console(&sample());
    let layer = paint(&mut session);
    let y = HEIGHT - 6;
    let mut colours: Vec<[u8; 4]> = (900..1000).map(|x| pixel(&layer, x, y)).collect();
    assert!(colours.iter().all(|px| px[3] == 255), "the strip is opaque");
    colours.sort_unstable();
    colours.dedup();
    assert!(colours.len() > 4, "the grain shows: {} shades", colours.len());
}

/// The theme names its font by its family; Blitz must find Barlow Semi Condensed, not fall back to another font.
#[test]
fn barlow_is_found_by_its_family_name() {
    let barlow = ThemeSet::builtin("default").fonts();
    let fonts: Vec<(&str, &[u8])> = barlow.iter().map(|f| (f.name.as_str(), f.bytes.as_slice())).collect();
    let html = "<span id=\"b\" style=\"font-family: 'Barlow Semi Condensed'; font-weight: 500\">Population 182,440</span><br/>\
                <span id=\"f\" style=\"font-family: Figtree\">Population 182,440</span>";
    let mut session = common::page("span { font-size: 20px; }", html, &fonts, 400, 100);
    let barlow_width = session.query("#b")[0].rect.width;
    let figtree_width = session.query("#f")[0].rect.width;
    assert!(barlow_width > 50.0, "Barlow drew the text");
    assert!(
        barlow_width < figtree_width * 0.92,
        "a semi-condensed face is narrower: {barlow_width} vs {figtree_width}"
    );
}

/// The relief draws a soft lit edge with an inset shadow of negative spread: the top rows of a cap are lighter
/// than its middle, and the edge fades instead of being a solid line.
#[test]
fn inset_shadows_with_negative_spread_draw_a_soft_edge() {
    let css = ".cap { position: absolute; left: 10px; top: 10px; width: 80px; height: 40px; background: rgb(60, 70, 90); \
               box-shadow: inset 0 2px 2px -1px rgba(255, 255, 255, 0.3), inset 0 -3px 4px -2px rgba(0, 0, 0, 0.3); }";
    let mut session = common::page(css, "<div class=\"cap\"></div>", &[], 100, 60);
    let layer = paint(&mut session);
    let middle = pixel(&layer, 50, 30);
    let edge = pixel(&layer, 50, 11);
    let below = pixel(&layer, 50, 13);
    assert!(edge[0] > middle[0] + 8, "the top edge is lit: {edge:?} vs {middle:?}");
    assert!(below[0] < edge[0], "the light fades: {below:?} after {edge:?}");
    assert!(pixel(&layer, 50, 48)[0] < middle[0], "the foot is shaded");
}

/// A round hole keeps what is drawn outside its circle: the bezel around an advisor's face stays, and only the
/// round face is left to the game. Radii in percent count as well as in pixels.
#[test]
fn round_holes_keep_their_corners() {
    let css = ".bezel { position: absolute; left: 10px; top: 10px; width: 60px; height: 60px; background: rgb(90, 90, 90); } \
               .bezel .av-view { position: absolute; left: 0; top: 0; width: 60px; height: 60px; border-radius: 50%; }";
    let mut session =
        common::page(css, "<div class=\"bezel\"><av-view name=\"advisor-face:safety\"/></div>", &[], 80, 80);
    let layer = paint(&mut session);
    assert_eq!(pixel(&layer, 40, 40)[3], 0, "the middle is the game's");
    assert_eq!(pixel(&layer, 12, 12)[3], 255, "the corner outside the circle keeps the bezel");
}

fn type_text(session: &mut UiSession<BlitzBackend>, text: &str) {
    for c in text.chars() {
        session.input(&UiInput::Char(c));
    }
}

/// The build menu's search filters the menu's items by name, in any letter case, across its groups; the clear
/// key and Escape empty it, and a key typed with no field in focus stays the game's.
#[test]
fn the_build_menu_search_filters_by_name() {
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=transport]");
    assert_eq!(count(&mut session, ".tray .search"), 1);
    assert_eq!(session.input(&UiInput::Char('x')).0, avenue_ui::Disposition::PassToGame, "no field has the keyboard");
    assert_eq!(count(&mut session, ".tray .tiles[data-group=roads] .tile"), 6);

    click(&mut session, ".tray .search");
    assert_eq!(count(&mut session, ".tray .search.on"), 1);
    assert_eq!(session.input(&UiInput::Char('S')).0, avenue_ui::Disposition::Consumed);
    type_text(&mut session, "TA");
    // Seven stations, from the rail and the rail group alone: found across the groups, whatever the case.
    assert_eq!(count(&mut session, ".tray .results .tile"), 7);
    assert!(session.query(".tray .tray-count")[0].text.contains("7 results"));
    assert_eq!(count(&mut session, ".tray .tiles[data-group=roads]"), 0);
    session.input(&UiInput::Key(UiKey::Backspace));
    session.input(&UiInput::Key(UiKey::Backspace));
    session.input(&UiInput::Char('t'));
    assert!(count(&mut session, ".tray .results .tile") >= 9, "ST matches more than STA");
    type_text(&mut session, "zzz");
    assert_eq!(count(&mut session, ".tray .results .tile"), 0);
    assert_eq!(count(&mut session, ".tray .results .none"), 1);

    // The clear key empties it and the menu shows its group again.
    click(&mut session, ".tray .search .clear");
    assert_eq!(count(&mut session, ".tray .results"), 0);
    assert_eq!(count(&mut session, ".tray .tiles[data-group=roads] .tile"), 6);
    assert_eq!(count(&mut session, ".tray .search.on"), 1, "clearing keeps the field in focus");

    // Escape clears it and leaves the field; the next key is the game's again.
    type_text(&mut session, "rail");
    assert!(count(&mut session, ".tray .results .tile") > 0);
    assert_eq!(session.input(&UiInput::Key(UiKey::Escape)).0, avenue_ui::Disposition::Consumed);
    assert_eq!(count(&mut session, ".tray .results"), 0);
    assert_eq!(count(&mut session, ".tray .search.on"), 0);
    assert_eq!(session.input(&UiInput::Key(UiKey::Escape)).0, avenue_ui::Disposition::PassToGame);

    // A click elsewhere takes the keyboard away; a group tab drops the search.
    click(&mut session, ".tray .search");
    type_text(&mut session, "bus");
    assert_eq!(count(&mut session, ".tray .results .tile"), 1);
    click(&mut session, ".groups button[data-group=rail]");
    assert_eq!(count(&mut session, ".tray .results"), 0);
    assert_eq!(count(&mut session, ".tray .tiles[data-group=rail] .tile"), 11);
    click(&mut session, ".tray .search");
    click(&mut session, ".tray-title");
    assert_eq!(count(&mut session, ".tray .search.on"), 0);
}

/// The funds row keeps its change clear of the balance and inside the readout, even for a big balance, and the
/// change shares the text's baseline.
#[test]
fn the_funds_change_does_not_touch_the_balance() {
    for (width, height) in [(1920, 1080), (1600, 1200)] {
        let mut state = sample();
        state.funds.balance = 1_042_036;
        state.funds.monthly_net = 6_702;
        let mut session = console_at(&state, width, height);
        let value = session.query(".s-funds b")[0].rect;
        let delta = session.query(".s-funds em")[0].rect;
        let stats = session.query(".bar .stats")[0].rect;
        assert!(
            delta.x >= value.x + value.width + 4.0,
            "{width}: the change starts at {} after the balance ends at {}",
            delta.x,
            value.x + value.width
        );
        assert!(delta.x + delta.width <= stats.x + stats.width, "{width}: the change ends inside the readout");
        assert!(
            (delta.y + delta.height / 2.0 - (value.y + value.height / 2.0)).abs() <= 3.0,
            "{width}: {delta:?} {value:?}"
        );
    }
}

/// Every part that stands on the bar is one body with it: its two bottom corners are concave fillets, and the bar's
/// lit edge follows their curve instead of ending in a vertical joint.
#[test]
fn parts_on_the_bar_join_it_with_lit_fillets() {
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=transport]");
    click(&mut session, ".key[data-key=opinion]");
    for selector in [".tray", ".panel", ".mapblock", ".hump"] {
        assert!(
            session.query(selector).iter().any(|n| n.class.contains("riser")),
            "{selector} stands on the bar as a riser"
        );
    }
    let css: String = session.themes().stylesheets().iter().map(|s| s.css.as_str()).collect();
    let fillet = css.split(".riser::before { left").nth(1).expect("the riser has a fillet").split('}').next().unwrap();
    assert!(
        fillet.contains("radial-gradient") && fillet.contains("var(--lit)"),
        "the fillet carries the lit edge: {fillet}"
    );
}

/// The fillet is a true quarter circle at every pixel density: open to the city inside the bend, lit along the arc
/// and the same grained enamel as the plate outside it. A radius that does not follow the scale leaves a dark step.
#[test]
fn the_fillets_keep_their_shape_on_high_density_screens() {
    for scale in [1.0_f32, 2.0] {
        let size = Size { width: (1920.0 * scale) as u32, height: (1080.0 * scale) as u32 };
        let mut session = UiSession::new(BlitzBackend::new(size, scale), ThemeSet::builtin("default"), size, scale);
        session.set_state(&sample());
        click(&mut session, ".key[data-key=transport]");
        session.input(&UiInput::PointerLeave);
        let tray = session.query(".tray")[0].rect;
        let layer = paint(&mut session);
        // The left fillet is a 16px square beside the tray, ending on the bar's lit row; its arc is centred on the
        // square's top left corner.
        let (cx, cy) = (tray.x.round() - 16.0, tray.y.round() + tray.height.round() - 17.0);
        let at = |radius: f32| {
            let step = radius * std::f32::consts::FRAC_1_SQRT_2;
            pixel(&layer, ((cx + step) * scale) as u32, ((cy + step) * scale) as u32)
        };
        for radius in [4.0, 9.0, 12.0, 13.5] {
            assert!(at(radius)[3] < 24, "{scale}x r={radius}: the bend is open to the city: {:?}", at(radius));
        }
        let (arc, enamel) = (at(15.5), at(18.5));
        assert!(enamel[3] > 250, "{scale}x: enamel outside the bend: {enamel:?}");
        assert!(arc[0] > enamel[0] + 15, "{scale}x: the arc is lit: {arc:?} against {enamel:?}");
        // The same enamel as the plate, grain included: the mean of a small patch (3px square) matches.
        let side = (3.0 * scale) as u32;
        let mean = |x: f32, y: f32| {
            let mut sum = 0.0;
            for dx in 0..side {
                for dy in 0..side {
                    sum += f32::from(pixel(&layer, (x * scale) as u32 + dx, (y * scale) as u32 + dy)[2]);
                }
            }
            sum / (side * side) as f32
        };
        let (fillet, plate) = (mean(cx + 13.0, cy + 12.0), mean(tray.x + 3.0, cy + 12.0));
        assert!((fillet - plate).abs() <= 1.5, "{scale}x: fillet {fillet} and plate {plate} differ in shade");
    }
}

/// A Console with mod parts: two keys (the desk's lit, its panel open) and an open menu, plus a fragment in each of
/// the Console's own slots. Built with `width` x 1080.
fn modded_console(width: u32, state: &mut UiStateSnapshot) -> UiSession<BlitzBackend> {
    use avenue_ui::state::{ModButton, ModControls, ModPanel, ModWidget, QueryRow};
    let label = |text: &str| ModWidget { kind: "label".into(), text: text.into(), ..ModWidget::default() };
    let control = |kind: &str, action: &str, text: &str| ModWidget {
        kind: kind.into(),
        action: action.into(),
        text: text.into(),
        ..ModWidget::default()
    };
    let key = |action: &str, label: &str, tooltip: &str, active: bool| ModButton {
        mod_id: "ex".into(),
        action: action.into(),
        label: label.into(),
        tooltip: tooltip.into(),
        active,
        ..ModButton::default()
    };
    state.mod_toolbar = vec![key("desk", "Desk", "Open the City Desk", true), key("menu", "Tools", "", false)];
    let panel = |id: &str, title: &str, rows: Vec<QueryRow>| ModPanel {
        mod_id: "ex".into(),
        id: id.into(),
        title: title.into(),
        open: true,
        rows,
    };
    state.mod_panels = vec![panel("desk", "City Desk", vec![QueryRow::default()]), panel("menu", "Tools", Vec::new())];
    let desk = vec![
        ModWidget { kind: "row".into(), children: vec![label("Funds"), label("§1,000")], ..ModWidget::default() },
        control("separator", "", ""),
        control("button", "desk/grant", "Grant"),
        ModWidget { on: false, ..control("toggle", "desk/auto", "Monthly grant") },
        ModWidget { value: 9.0, min: 0.0, max: 20.0, step: 0.5, ..control("slider", "desk/ctax", "Commercial tax") },
    ];
    state.mod_controls.insert("ex/desk".into(), ModControls { menu: false, widgets: desk });
    let menu = vec![control("button", "menu/hello", "Say hello"), control("button", "menu/grant", "Grant")];
    state.mod_controls.insert("ex/menu".into(), ModControls { menu: true, widgets: menu });

    let mut themes = ThemeSet::builtin("default");
    for slot in ["key-bar", "mayor-view", "status-strip", "region-top"] {
        themes.add_fragment("ex", slot, &format!("<b class=\"in-{slot}\">{slot}</b>")).unwrap();
    }
    let size = Size { width, height: HEIGHT };
    let mut session = UiSession::new(BlitzBackend::new(size, 1.0), themes, size, 1.0);
    session.set_state(state);
    session
}

/// A mod's keys stand on the key bar, lit while their panel is open, and call the mod. An open panel shows its
/// controls, each calling the mod with `<panel>/<widget>` and the new value; the close key asks the mod to close it.
/// A panel of buttons alone drops from its key as a menu. The Console's own slots each take a fragment.
#[test]
fn mod_keys_panels_menus_and_slots() {
    let mut state = sample();
    let mut session = modded_console(WIDTH, &mut state);
    assert_eq!(session.errors(), Vec::new());
    let action = |action: &str, payload: serde_json::Value| UiCall::ModAction {
        mod_id: "ex".into(),
        action: action.into(),
        payload,
    };
    assert_eq!(count(&mut session, ".bar .keys.mods .key"), 2);
    assert_eq!(count(&mut session, ".keys.mods .key.on[data-key=\"ex/desk\"]"), 1);
    // A mod's key shows its icon; its label and tooltip are the tooltip's name and detail.
    assert_eq!(texts(&mut session, ".keys.mods .key"), ["", ""]);
    assert_eq!(tip_of(&mut session, ".key[data-key=\"ex/desk\"]"), ["Desk", "Open the City Desk"]);
    assert_eq!(tip_of(&mut session, ".key[data-key=\"ex/menu\"]"), ["Tools"]);
    session.input(&UiInput::PointerLeave);
    assert_eq!(click(&mut session, ".key[data-key=\"ex/desk\"]"), [action("desk", serde_json::Value::Null)]);

    assert_eq!(count(&mut session, ".cx-mod-panels .modp"), 1, "the menu is not a floating panel");
    assert_eq!(count(&mut session, ".modp .modw-row .modw-label"), 2);
    assert_eq!(count(&mut session, ".modp .modw-sep"), 1);
    assert_eq!(
        click(&mut session, ".modp [data-action=\"desk/grant\"]"),
        [action("desk/grant", serde_json::Value::Null)]
    );
    assert_eq!(click(&mut session, ".modp [data-action=\"desk/auto\"]"), [action("desk/auto", true.into())]);
    assert_eq!(
        click(&mut session, ".modp [data-action=\"desk/ctax\"] [data-step=up]"),
        [action("desk/ctax", 9.5.into())]
    );
    assert_eq!(
        click(&mut session, ".modp [data-action=\"desk/ctax\"] [data-step=down]"),
        [action("desk/ctax", 8.5.into())]
    );
    assert_eq!(click(&mut session, ".modp [data-key=close-mod-panel]"), [action("desk", false.into())]);

    assert_eq!(count(&mut session, ".mod-key .mod-menu .pick button"), 2);
    assert_eq!(
        click(&mut session, ".mod-menu [data-action=\"menu/hello\"]"),
        [action("menu/hello", serde_json::Value::Null)]
    );

    for (slot, inside) in [("key-bar", ".bar"), ("mayor-view", ".cx-city"), ("status-strip", ".strip .status")] {
        assert_eq!(count(&mut session, &format!("{inside} [data-av-slot={slot}] .in-{slot}")), 1, "{slot}");
    }
    state.scene = "region".into();
    session.set_state(&state);
    assert_eq!(count(&mut session, ".strip.top [data-av-slot=region-top] .in-region-top"), 1);
}

/// With mod keys on the bar, screens narrower than 1800 px move the readouts to the strip so every key fits.
#[test]
fn mod_keys_fit_the_bar() {
    for width in [1920, 1600] {
        let mut state = sample();
        let mut session = modded_console(width, &mut state);
        let right = session.query(".bar .key").iter().map(|n| n.rect.x + n.rect.width).fold(0.0, f32::max);
        assert!(right <= width as f32, "{width}: the last key ends at {right}");
        let strip_readouts = width_of(&mut session, ".strip .s-mini") > 0.0;
        let bar_readouts = width_of(&mut session, ".bar .stats") > 0.0;
        assert_eq!((strip_readouts, bar_readouts), (width < 1800, width >= 1800), "{width}");
    }
}

/// A mod menu that opens after the HUD is painted shows whole at once: the repaint covers the area the menu drops
/// into, not only the small key it drops from.
#[test]
fn an_opening_mod_menu_is_repainted_whole() {
    let mut state = sample();
    let mut session = modded_console(WIDTH, &mut state);
    state.mod_panels[1].open = false;
    session.set_state(&state);
    let mut layer = paint(&mut session);
    state.mod_panels[1].open = true;
    session.set_state(&state);
    assert!(session.paint(&mut layer));
    let stats = session.backend().stats();
    assert!(!stats.full, "opening a menu repaints a part: {stats:?}");
    let menu = session.query(".mod-menu")[0].rect;
    let [x, y, w, h] = stats.area.map(|v| v as f32);
    let covered = x <= menu.x && y <= menu.y && x + w >= menu.x + menu.width && y + h >= menu.y + menu.height;
    assert!(covered, "the repaint {stats:?} leaves out the menu at {menu:?}");
}

/// The texts of every node a selector matches.
fn texts(session: &mut UiSession<BlitzBackend>, selector: &str) -> Vec<String> {
    session.query(selector).into_iter().map(|n| n.text.trim().to_owned()).collect()
}

/// What the tooltip of the first control a selector matches says, name then detail: the pointer rests on it.
fn tip_of(session: &mut UiSession<BlitzBackend>, selector: &str) -> Vec<String> {
    let rect = session.query(selector).first().unwrap_or_else(|| panic!("nothing matches {selector}")).rect;
    let (x, y) = rect.center();
    session.input(&UiInput::PointerMove { x, y });
    session.tick(1.0);
    texts(session, ".tip b, .tip span")
}

/// The controls show icons and no names, because names change length with every language; each names itself in its
/// tooltip instead. Item names, numbers and window titles keep their text.
#[test]
fn controls_show_icons_and_name_themselves_in_tooltips() {
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=transport]");
    click(&mut session, ".modes button[data-mode=mayor]");
    session.input(&UiInput::PointerLeave);
    for selector in [".bar .keys .key", ".modes button", ".map-view", ".tray .groups button"] {
        let texts = texts(&mut session, selector);
        assert!(!texts.is_empty() && texts.iter().all(String::is_empty), "{selector} shows {texts:?}");
        assert!(count(&mut session, &format!("{selector} .av-icon")) >= texts.len(), "{selector} has icons");
    }
    assert_eq!(tip_of(&mut session, ".key[data-key=zones]"), ["Zones"]);
    assert_eq!(tip_of(&mut session, ".key[data-key=emergency]"), ["Emergency", "send police or fire"]);
    assert_eq!(tip_of(&mut session, ".modes button[data-mode=mysim]"), ["MySim mode", "move your Sims into town"]);
    assert_eq!(tip_of(&mut session, ".map-view"), ["Map view", "Zones"]);
    assert_eq!(tip_of(&mut session, ".tray .groups button[data-group=rail]"), ["Rail", "11 items"]);
    assert_eq!(tip_of(&mut session, ".bar .s-rating"), ["Mayor rating"]);
    assert_eq!(texts(&mut session, ".bar .s-funds b"), ["§1,248,300"]);

    click(&mut session, ".key[data-key=advisors]");
    let faces = texts(&mut session, ".roster .adv");
    assert!(!faces.is_empty() && faces.iter().all(String::is_empty), "the roster shows faces only: {faces:?}");
    click(&mut session, ".key[data-key=budget]");
    assert_eq!(texts(&mut session, ".btn.ask"), [""]);
    assert_eq!(tip_of(&mut session, ".btn.ask"), ["Ask advisors about the budget"]);

    let mut state = sample();
    state.scene = "region".into();
    session.set_state(&state);
    let keys = texts(&mut session, ".hanger .key");
    assert_eq!(keys, ["", "", "", "", "", ""], "the region's keys show icons only");
    assert_eq!(tip_of(&mut session, ".hanger [data-key=borders]"), ["City borders", "show or hide"]);
    assert_eq!(texts(&mut session, ".rc-actions button"), ["", ""]);
    assert_eq!(tip_of(&mut session, ".rc-actions [data-key=play]"), ["Play this city"]);
}

/// The controls show no names: Blitz draws no `title`, so the HUD draws its own tooltip. After a short pause over a
/// control one plate by it shows the control's name, and the detail after the name's colon. It stands over the
/// control, or under it near the top of the screen; a press or leaving the HUD takes it away.
#[test]
fn a_hovered_control_shows_its_tooltip_after_a_pause() {
    use avenue_ui::PointerButton;
    let mut session = console(&sample());
    let hover = |session: &mut UiSession<BlitzBackend>, selector: &str| {
        let rect = session.query(selector).first().unwrap_or_else(|| panic!("nothing matches {selector}")).rect;
        let (x, y) = rect.center();
        session.input(&UiInput::PointerMove { x, y });
        rect
    };
    let key = hover(&mut session, ".keys.build .key[data-key=transport]");
    session.tick(0.2);
    assert_eq!(count(&mut session, ".tip"), 0, "no plate before the pause");
    session.tick(0.2);
    assert_eq!(texts(&mut session, ".tip b"), ["Transport"]);
    let tip = session.query(".tip").first().expect("the plate shows after the pause").rect;
    assert!(tip.y + tip.height <= key.y, "the plate stands over the key: {tip:?} over {key:?}");
    assert!((tip.center().0 - key.center().0).abs() <= 1.5, "the plate is centred on the key: {tip:?} {key:?}");

    hover(&mut session, ".modes button[data-mode=god]");
    assert_eq!(count(&mut session, ".tip"), 0, "another control waits for its own pause");
    session.tick(0.4);
    assert_eq!(texts(&mut session, ".tip b, .tip span"), ["God mode", "shape the land, weather and disasters"]);

    let row = hover(&mut session, ".bar .s-funds");
    session.tick(0.4);
    assert_eq!(texts(&mut session, ".tip b"), ["Funds"]);
    let (x, y) = row.center();
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    assert_eq!(count(&mut session, ".tip"), 0, "a press takes the plate away");
    session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary });
    session.input(&UiInput::PointerMove { x: x + 1.0, y });
    session.tick(0.5);
    assert_eq!(count(&mut session, ".tip"), 0, "and it stays away while the pointer stays on the control");

    hover(&mut session, ".keys.build .key[data-key=transport]");
    session.tick(0.4);
    assert_eq!(count(&mut session, ".tip"), 1);
    session.input(&UiInput::PointerLeave);
    assert_eq!(count(&mut session, ".tip"), 0, "leaving the HUD takes the plate away");

    let mut state = sample();
    state.scene = "region".into();
    session.set_state(&state);
    let save = hover(&mut session, ".hanger [data-key=save]");
    session.tick(0.4);
    assert_eq!(texts(&mut session, ".tip b"), ["Save the region"]);
    let tip = session.query(".tip").first().expect("the plate shows").rect;
    assert!(tip.y >= save.y + save.height, "near the top the plate hangs under the key: {tip:?} under {save:?}");
}

/// The first click after a tooltip showed must work: the tooltip plate appearing (and going away on the press) only
/// adds and removes its own placeholder, so it never rebuilds the HUD under the pointer, and the repaint it causes
/// stays small.
#[test]
fn the_first_click_after_a_tooltip_is_not_swallowed() {
    use avenue_ui::PointerButton;
    let mut session = console(&sample());
    let mut layer = avenue_ui::UiLayer::default();
    session.paint(&mut layer);
    let key = session.query(".keys.build .key[data-key=transport]")[0].rect;
    let (x, y) = key.center();
    session.input(&UiInput::PointerMove { x, y });
    session.tick(0.4);
    assert_eq!(count(&mut session, ".tip"), 1, "the plate is up");
    session.paint(&mut layer);
    let stats = session.backend().stats();
    assert!(!stats.full, "a tooltip repaints its own area only: {stats:?}");
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    let (_, calls) = session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary });
    assert!(calls.is_empty(), "a build key opens its menu, it calls nothing: {calls:?}");
    assert_eq!(count(&mut session, ".tray"), 1, "the very first click opened the menu");
    assert_eq!(count(&mut session, ".tip"), 0);
}

/// A press that began on a control survives a change of the HUD under the pointer: the release still clicks it.
#[test]
fn a_press_survives_a_hud_change_under_it() {
    use avenue_ui::PointerButton;
    let mut session = console(&sample());
    let (x, y) = session.query(".speed button[data-speed=\"3\"]")[0].rect.center();
    session.input(&UiInput::PointerMove { x, y });
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    let mut state = sample();
    state.funds.balance += 500;
    state.news.clear();
    state.notes.clear();
    session.set_state(&state);
    let (_, calls) = session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary });
    assert_eq!(calls, [UiCall::SimSetSpeed(3)]);
}

/// A tooltip belongs to the control under the pointer: when the game takes that control away (a mod's key goes when
/// the mod is turned off), its tooltip goes with it, whether it was on show or still waiting for its pause.
#[test]
fn a_control_that_goes_away_takes_its_tooltip_along() {
    use avenue_ui::state::ModButton;
    let mut state = sample();
    let desk = ModButton {
        mod_id: "ex".into(),
        action: "desk".into(),
        label: "Desk".into(),
        tooltip: "Open the City Desk".into(),
        ..ModButton::default()
    };
    state.mod_toolbar = vec![desk.clone()];
    let mut session = console(&state);
    let key = ".key[data-key=\"ex/desk\"]";
    let point = |session: &mut UiSession<BlitzBackend>| {
        let (x, y) = session.query(key).first().expect("the mod's key").rect.center();
        session.input(&UiInput::PointerMove { x, y });
    };
    // On show.
    point(&mut session);
    session.tick(0.5);
    assert_eq!(texts(&mut session, ".tip b"), ["Desk"], "the tooltip shows first");
    state.mod_toolbar.clear();
    session.set_state(&state);
    assert_eq!(count(&mut session, key), 0);
    assert_eq!(count(&mut session, ".tip"), 0, "the tooltip of a key that went away");
    session.tick(0.5);
    assert_eq!(count(&mut session, ".tip"), 0, "and it does not come back");
    // Still waiting for its pause.
    session.input(&UiInput::PointerLeave);
    state.mod_toolbar = vec![desk];
    session.set_state(&state);
    point(&mut session);
    session.tick(0.1);
    state.mod_toolbar.clear();
    session.set_state(&state);
    session.tick(0.5);
    assert_eq!(count(&mut session, ".tip"), 0, "the pending tooltip of a key that went away");
}

/// A list of news rows, each a button for its own item, for the press-and-shrink tests.
fn news_list(titles: &[&str]) -> (UiSession<BlitzBackend>, UiStateSnapshot) {
    let css = ".list { position: absolute; left: 10px; top: 10px; width: 200px; height: 120px; overflow-y: auto; } \
               .row { height: 30px; }";
    let html = "<div class=\"list\"><div class=\"row\" av-for=\"n in news\" \
                on:click=\"call('advisor.act', n.title, 'show')\">{{ n.title }}</div></div>";
    let mut session = common::page(css, html, &[], 400, 300);
    let mut state = UiStateSnapshot::default();
    state.news = titles.iter().map(|title| news_item(title)).collect();
    session.set_state(&state);
    (session, state)
}

fn news_item(title: &str) -> avenue_ui::state::NewsItem {
    avenue_ui::state::NewsItem { title: title.into(), urgent: false, good: false }
}

/// Presses the row showing `title`, lets `change` edit the list under the held button, then releases at the same
/// point: the calls the release made.
fn press_through(titles: &[&str], title: &str, change: impl FnOnce(&mut UiStateSnapshot)) -> Vec<UiCall> {
    use avenue_ui::PointerButton;
    let (mut session, mut state) = news_list(titles);
    let row = session.query(".row").into_iter().find(|row| row.text == title).expect("the pressed row");
    let (x, y) = row.rect.center();
    session.input(&UiInput::PointerMove { x, y });
    session.input(&UiInput::PointerDown { x, y, button: PointerButton::Primary });
    change(&mut state);
    session.set_state(&state);
    session.input(&UiInput::PointerUp { x, y, button: PointerButton::Primary }).1
}

/// When the list shrinks under a held row and another item slides into its place, the release is not a click on
/// that other item: the player pressed one message and never touched the one now under the pointer.
#[test]
fn a_press_on_a_row_the_list_hands_to_another_item_clicks_nothing() {
    let show = |id: &str| UiCall::AdvisorAct { id: id.into(), action: AdvisorAction::Show };
    // Nothing changes: the release is a click on the pressed item.
    assert_eq!(press_through(&["n0", "n1", "n2"], "n1", |_| {}), [show("n1")]);
    // The list grows at its end: the pressed row still stands for its item.
    assert_eq!(press_through(&["n0", "n1", "n2"], "n1", |state| state.news.push(news_item("n3"))), [show("n1")]);
    // The row before it goes away: `n2` slides under the pointer.
    assert_eq!(press_through(&["n0", "n1", "n2"], "n1", |state| drop(state.news.remove(0))), []);
    // The list is cut to fewer rows than the pressed one's place.
    assert_eq!(press_through(&["n0", "n1", "n2"], "n2", |state| state.news.truncate(1)), []);
    // The whole list is another one of the same length.
    assert_eq!(
        press_through(&["n0", "n1", "n2"], "n1", |state| state.news = vec![news_item("m0"), news_item("m1")]),
        []
    );
}

/// The wheel over a bar that does not scroll is the game's (it zooms the map); over a control that wants the wheel
/// it is the HUD's.
#[test]
fn the_wheel_over_a_plain_hud_bar_goes_to_the_game() {
    use avenue_ui::Disposition;
    let mut session = console(&sample());
    let (x, y) = session.query(".bar")[0].rect.center();
    let (disposition, calls) = session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -1.0 });
    assert_eq!(disposition, Disposition::PassToGame);
    assert!(calls.is_empty());
    // The pointer is still over the HUD for everything else.
    assert_eq!(session.hit_test(x, y), Disposition::Consumed);
}

/// The map itself marks the picked tile; the card is anchored by a dot, not by the city card's reticle, and a card
/// near the screen's edge stays inside it.
#[test]
fn the_picked_tile_has_a_dot_and_a_clamped_card() {
    let mut state = sample();
    state.scene = "region".into();
    let mut session = console(&state);
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(count(&mut session, "svg.outline") + count(&mut session, ".outlines"), 0, "no contour over the map");
    assert_eq!(count(&mut session, ".rcard .q-reticle"), 0);
    assert_eq!(count(&mut session, ".rcard .q-dot"), 1);
    state.region.picked.as_mut().unwrap().x = 20.0;
    session.set_state(&state);
    let card = session.query(".rcard .q-plate")[0].rect;
    assert!(card.x >= 11.5, "the card keeps 12px from the left edge: {card:?}");
    state.region.picked.as_mut().unwrap().x = WIDTH as f32 - 10.0;
    session.set_state(&state);
    let card = session.query(".rcard .q-plate")[0].rect;
    assert!(card.x + card.width <= WIDTH as f32 - 11.5, "and from the right edge: {card:?}");
}

/// Whether `inner` lies inside `outer`, to within a pixel.
fn inside(inner: avenue_ui::Rect, outer: avenue_ui::Rect) -> bool {
    inner.x >= outer.x - 1.0
        && inner.y >= outer.y - 1.0
        && inner.x + inner.width <= outer.x + outer.width + 1.0
        && inner.y + inner.height <= outer.y + outer.height + 1.0
}

/// The boxes of every node a selector matches.
fn rects(session: &mut UiSession<BlitzBackend>, selector: &str) -> Vec<avenue_ui::Rect> {
    session.query(selector).iter().map(|n| n.rect).collect()
}

/// Avenue-only. The build keys' recess is as wide as the keys of the mode: God mode's few keys get a short one.
#[test]
fn build_recess_fits_its_keys() {
    let mut state = sample();
    let mut widths = Vec::new();
    for mode in ["mayor", "god"] {
        state.city.mode = mode.into();
        let mut session = console(&state);
        let recess = rects(&mut session, ".keys.build")[0];
        for key in rects(&mut session, ".keys.build .key") {
            assert!(inside(key, recess), "{mode}: {key:?} outside {recess:?}");
        }
        widths.push(recess.width);
    }
    assert!(widths[1] < widths[0] - 100.0, "God's recess {} against Mayor's {}", widths[1], widths[0]);
}

/// Two seconds of frames: long enough for any wheel glide to come to rest (the theme's own animations may run on).
fn settle(session: &mut UiSession<BlitzBackend>) {
    for _ in 0..120 {
        session.tick(1.0 / 60.0);
    }
}

/// God mode before the city is founded, with a Terraform menu of twelve tools.
fn unfounded() -> UiStateSnapshot {
    let mut state = sample();
    state.city.mode = "god".into();
    state.city.established = false;
    let terraform = state.build_menu.iter_mut().find(|m| m.id == "terraform").expect("the sample has Terraform");
    let item = terraform.groups[0].items[0].clone();
    terraform.groups[0].items = (0..12)
        .map(|i| avenue_ui::state::BuildItem { id: format!("tf-{i}"), label: format!("Tool {i}"), ..item.clone() })
        .collect();
    state
}

/// Avenue-only. Every build menu's plate is one size, centred, and the map beside it stays the game's: Day and Night's
/// three tiles and Terraform's twelve stand on the same plate, so it never jumps when another menu opens. The zones'
/// four runs fit their plate without scrolling, each caption as wide as its tiles.
#[test]
fn every_build_menu_has_one_width() {
    let mut session = console(&unfounded());
    click(&mut session, ".key[data-key=daynight]");
    assert_eq!(count(&mut session, ".tray .tile"), 3);
    let day_night = rects(&mut session, ".tray")[0];
    click(&mut session, ".key[data-key=terraform]");
    assert_eq!(count(&mut session, ".tray .tile"), 12);
    let terraform = rects(&mut session, ".tray")[0];
    assert_eq!(day_night.width, terraform.width, "3 tiles {day_night:?} against 12 tiles {terraform:?}");
    assert_eq!((day_night.x, day_night.height), (terraform.x, terraform.height), "the plate holds still");
    let middle = terraform.x + terraform.width / 2.0;
    assert!((middle - WIDTH as f32 / 2.0).abs() <= 1.0, "the menu is centred: {middle}");
    let beside = (terraform.x - 60.0, terraform.y + terraform.height / 2.0);
    assert_eq!(session.hit_test(beside.0, beside.1), avenue_ui::Disposition::PassToGame, "beside the menu");
    // Ten tiles show whole; the rest are past the row's edge, to scroll to.
    let row = rects(&mut session, ".tray .tiles")[0];
    let shown = rects(&mut session, ".tray .tile").into_iter().filter(|t| inside(*t, row)).count();
    assert_eq!(shown, 10, "ten whole tiles in {row:?}");

    let mut session = console(&sample());
    let mut widths = Vec::new();
    for (key, group) in [("transport", None), ("transport", Some("rail")), ("zones", None), ("civic", Some("parks"))] {
        click(&mut session, &format!(".key[data-key={key}]"));
        if let Some(group) = group {
            click(&mut session, &format!(".groups button[data-group={group}]"));
        }
        let plate = rects(&mut session, ".tray")[0];
        assert_eq!((plate.y, plate.height), (terraform.y, terraform.height), "{key} {group:?} is one height");
        widths.push(plate.width);
        click(&mut session, &format!(".key[data-key={key}]"));
    }
    assert!(widths.iter().all(|w| *w == terraform.width), "one width for every menu: {widths:?}");

    click(&mut session, ".key[data-key=zones]");
    let row = rects(&mut session, ".tray .tiles")[0];
    assert!(rects(&mut session, ".tray .tile").into_iter().all(|t| inside(t, row)), "zone tiles inside {row:?}");
    let (captions, groups) = (rects(&mut session, ".tray .zcap"), rects(&mut session, ".tray .zg"));
    assert_eq!((captions.len(), groups.len()), (4, 4));
    for (caption, group) in captions.iter().zip(&groups) {
        // A group after the first is set apart by a margin, not by its width.
        assert!((caption.width - group.width).abs() <= 1.0, "caption {caption:?} over group {group:?}");
    }
}

/// Avenue-only. A build menu's row longer than its plate scrolls across, and smoothly: a mouse wheel turned up and down
/// (the only way most wheels turn) and a sideways wheel or trackpad swipe all move it. A wheel notch glides over a few
/// frames instead of jumping; a trackpad moves the row point for point. The rail's thumb follows the row, a press on
/// the rail sends the row there and a drag pulls it along.
#[test]
fn the_build_menu_row_scrolls_across() {
    use avenue_ui::{Disposition, PointerButton};
    let mut session = console(&unfounded());
    click(&mut session, ".key[data-key=terraform]");
    let row = rects(&mut session, ".tray .tiles")[0];
    let first = |session: &mut UiSession<BlitzBackend>| rects(session, ".tray .tile")[0].x;
    let start = first(&mut session);
    let (x, y) = rects(&mut session, ".tray .tile")[3].center();
    let thumb = rects(&mut session, ".tray .rail b")[0];
    let rail = rects(&mut session, ".tray .rail")[0];
    assert!(thumb.width > 0.5 * rail.width && thumb.width < rail.width, "the thumb shows ten of twelve: {thumb:?}");
    assert!((thumb.x - rail.x).abs() < 0.5, "the thumb starts at the left: {thumb:?} in {rail:?}");

    // One notch of an up-and-down wheel scrolls the row across: gliding, not in one jump.
    assert_eq!(session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 }), (Disposition::Consumed, Vec::new()));
    session.tick(1.0 / 60.0);
    let partway = first(&mut session);
    assert!(partway < start - 1.0 && partway > start - 47.0, "the row glides: {start} -> {partway}");
    settle(&mut session);
    assert!((start - first(&mut session) - 48.0).abs() < 0.01, "a notch is 48px: {}", first(&mut session));
    let moved = rects(&mut session, ".tray .rail b")[0];
    assert!(moved.x > thumb.x + 1.0, "the thumb follows the row: {thumb:?} -> {moved:?}");
    // A sideways wheel, then a sideways and an up-and-down trackpad swipe, point for point.
    session.input(&UiInput::Wheel { x, y, dx: -100.0, dy: 0.0 });
    settle(&mut session);
    assert!((start - first(&mut session) - 96.0).abs() < 0.01);
    assert_eq!(session.input(&UiInput::Pan { x, y, dx: -10.0, dy: 1.0 }).0, Disposition::Consumed);
    assert!((start - first(&mut session) - 106.0).abs() < 0.01);
    session.input(&UiInput::Pan { x, y, dx: 0.0, dy: -4.0 });
    assert!((start - first(&mut session) - 110.0).abs() < 0.01);
    // Far back it stops at the start, and far on at the end: the last tile ends at the row's edge.
    for _ in 0..20 {
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: 100.0 });
    }
    settle(&mut session);
    assert_eq!(first(&mut session), start);
    for _ in 0..20 {
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    }
    settle(&mut session);
    let last = *rects(&mut session, ".tray .tile").last().expect("tiles");
    assert!((last.x + last.width - (row.x + row.width)).abs() < 0.5, "{last:?} ends the row {row:?}");
    let end = rects(&mut session, ".tray .rail b")[0];
    assert!((end.x + end.width - (rail.x + rail.width)).abs() < 0.5, "the thumb is at the end: {end:?}");

    // A press at the rail's left end sends the row back to its start; a drag to the right end pulls it along at once.
    let (left, right, middle) = (rail.x + 1.0, rail.x + rail.width - 1.0, rail.y + rail.height / 2.0);
    session.input(&UiInput::PointerDown { x: left, y: middle, button: PointerButton::Primary });
    settle(&mut session);
    assert_eq!(first(&mut session), start, "a press on the rail's start scrolls back");
    session.input(&UiInput::PointerMove { x: right, y: middle });
    let dragged = *rects(&mut session, ".tray .tile").last().expect("tiles");
    assert!((dragged.x + dragged.width - (row.x + row.width)).abs() < 0.5, "the drag pulled the row: {dragged:?}");
    assert_eq!(session.input(&UiInput::PointerUp { x: right, y: middle, button: PointerButton::Primary }).1, []);
    session.input(&UiInput::PointerMove { x: left, y: middle });
    let after = *rects(&mut session, ".tray .tile").last().expect("tiles");
    assert_eq!(after.x, dragged.x, "released, the rail lets go");

    // Another group starts at its start again.
    click(&mut session, ".key[data-key=terraform]");
    click(&mut session, ".key[data-key=terraform]");
    assert_eq!(first(&mut session), start);
}

/// Before the city is founded God mode shows only what shapes the land and the view: no funds, population, rating,
/// demand, mayor views, budget or MySim, and one Establish City key, which asks the game for Mayor mode (the game's
/// own Establish City dialog). Once the city is founded, God mode shows the city's readouts again.
#[test]
fn before_the_city_is_founded_god_mode_offers_establish_city() {
    for layout in ["horizontal", "vertical"] {
        let mut state = unfounded();
        if layout == "vertical" {
            state.hud_layout = "vertical".into();
        }
        let mut session = console(&state);
        assert_eq!(session.errors(), Vec::new());
        for gone in [
            ".stats",
            ".rci",
            ".keys.mayor",
            ".strip .s-mini",
            ".strip .k[data-key=message-log]",
            ".hump .modes button[data-mode=mysim]",
            ".map-view",
            ".notes",
            ".strip .news",
            ".ticker",
        ] {
            assert_eq!(count(&mut session, gone), 0, "{layout}: {gone}");
        }
        for kept in [
            ".key[data-key=terraform]",
            ".key[data-key=disasters]",
            ".key[data-key=daynight]",
            ".rocker.zoom",
            ".rocker.rotate",
            ".k[data-key=options]",
            ".hump .modes button[data-mode=god]",
            ".hump .modes button[data-mode=mayor]",
        ] {
            assert_eq!(count(&mut session, kept), 1, "{layout}: {kept}");
        }
        assert!(session.view_regions().iter().any(|r| r.name == "minimap"), "{layout}: the minimap stays");
        let cta = session.query(".establish");
        assert_eq!(cta.len(), 1, "{layout}");
        assert_eq!(cta[0].text.trim(), "Establish City");
        assert!(cta[0].rect.width >= 140.0 && cta[0].rect.height >= 40.0, "{layout}: a key to see: {:?}", cta[0].rect);
        assert!(cta[0].rect.x + cta[0].rect.width <= WIDTH as f32, "{layout}: on the screen: {:?}", cta[0].rect);
        assert_eq!(click(&mut session, ".establish"), [UiCall::CitySetMode(CityMode::Mayor)], "{layout}");
        // A mayor view left open from before stays closed.
        click(&mut session, ".key[data-key=disasters]");
        assert_eq!(count(&mut session, ".panel"), 0, "{layout}");

        state.city.established = true;
        session.set_state(&state);
        assert_eq!(count(&mut session, ".establish"), 0, "{layout}");
        for back in [".stats", ".rci", ".keys.mayor", ".hump .modes button[data-mode=mysim]", ".notes", ".ticker"] {
            assert_eq!(count(&mut session, back), 1, "{layout}: {back}");
        }
    }
}

/// Avenue-only. The console is compact: the strip and the key bar take at most 112 px of a 1080 px screen and the map
/// block 200 px, so most of the screen is the city, while the readouts keep a legible size.
#[test]
fn the_console_is_compact() {
    let mut session = console(&sample());
    let (strip, bar) = (rects(&mut session, ".strip")[0], rects(&mut session, ".bar")[0]);
    assert!(HEIGHT as f32 - bar.y <= 112.0, "the strip {strip:?} and the bar {bar:?}");
    let block = rects(&mut session, ".mapblock")[0];
    assert!(block.height <= 200.0, "the map block {block:?}");
    let key = rects(&mut session, ".keys.build .key")[0];
    assert!(key.width >= 40.0 && key.width <= 50.0, "a build key {key:?}");
    let funds = session.query(".s-funds b")[0].rect;
    assert!(funds.height >= 15.0, "the funds read at a legible size: {funds:?}");
}

/// Avenue-only. More than three mod keys stand as small keys in two rows, inside a recess that stays on the screen.
#[test]
fn many_mod_keys_widen_their_recess() {
    let mut state = sample();
    let mut session = modded_console(WIDTH, &mut state);
    let few = rects(&mut session, ".keys.mods")[0];
    let first = state.mod_toolbar[0].clone();
    state.mod_toolbar =
        (0..8).map(|i| avenue_ui::state::ModButton { action: format!("k{i}"), ..first.clone() }).collect();
    session.set_state(&state);
    let recess = rects(&mut session, ".keys.mods")[0];
    let keys = rects(&mut session, ".keys.mods .key");
    assert_eq!(keys.len(), 8);
    assert!(keys.iter().all(|k| inside(*k, recess)), "{keys:?} inside {recess:?}");
    assert!(recess.x + recess.width <= WIDTH as f32, "the recess ends on the screen: {recess:?}");
    assert!(recess.width > few.width, "eight keys {} against two {}", recess.width, few.width);
    assert!(keys[1].y > keys[0].y && keys[2].y == keys[0].y, "two rows, filled by columns: {keys:?}");
}

/// The sample state in the vertical layout.
fn vertical() -> UiStateSnapshot {
    let mut state = sample();
    state.hud_layout = "vertical".into();
    state
}

/// A left click at a point, and the calls it made.
fn click_at(session: &mut UiSession<BlitzBackend>, x: f32, y: f32) -> Vec<UiCall> {
    session.input(&UiInput::PointerDown { x, y, button: avenue_ui::PointerButton::Primary });
    session.input(&UiInput::PointerUp { x, y, button: avenue_ui::PointerButton::Primary }).1
}

/// Avenue-only. The options window's display tab offers the HUD layout and asks the game to change it.
#[test]
fn the_options_offer_the_hud_layout() {
    use avenue_ui::state::{SettingChoice, SettingState};
    let mut state = sample();
    let choice = |value: &str| SettingChoice { value: serde_json::json!(value), label: value.into() };
    state.settings.push(SettingState {
        id: "hudLayout".into(),
        tab: "display".into(),
        label: "HUD layout".into(),
        kind: "choice".into(),
        value: serde_json::json!("horizontal"),
        choices: vec![choice("horizontal"), choice("vertical")],
    });
    let mut session = console(&state);
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(3)");
    assert_eq!(
        click(&mut session, ".win.options [data-setting=hudLayout] .sel button:nth-child(2)"),
        [UiCall::SettingsSet { id: "hudLayout".into(), value: serde_json::json!("vertical") }]
    );
}

/// Avenue-only. The vertical layout replaces the bar with three separate plates on the left (a rail of build and tool
/// icons, the picked category's group icons and the picked group's catalog) and a compact dock in the bottom-left
/// corner. Every key of the bar is still there.
#[test]
fn the_vertical_layout_has_three_separate_levels() {
    let mut session = console(&vertical());
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(count(&mut session, ".bar") + count(&mut session, ".tray"), 0);
    assert_eq!(count(&mut session, ".side-menu"), 1);
    assert_eq!(count(&mut session, ".side-sub") + count(&mut session, ".side-cat"), 0);
    assert!(width_of(&mut session, ".side-menu") <= 96.0, "the menu is a slim rail");

    click(&mut session, ".side-menu [data-key=transport]");
    assert_eq!(count(&mut session, ".side-sub[data-menu=transport]"), 1);
    assert_eq!(count(&mut session, ".side-cat[data-menu=transport]"), 1);
    let (menu, sub, cat) = (
        rects(&mut session, ".side-menu")[0],
        rects(&mut session, ".side-sub")[0],
        rects(&mut session, ".side-cat")[0],
    );
    assert!((sub.x - (menu.x + menu.width)).abs() <= 1.0, "menu {menu:?} touches submenu {sub:?}");
    assert!((cat.x - (sub.x + sub.width)).abs() <= 1.0, "submenu {sub:?} touches catalog {cat:?}");
    let map = rects(&mut session, ".hump")[0];
    for plate in [menu, sub, cat] {
        assert!(plate.y + plate.height <= map.y, "{plate:?} stands over the mode switch {map:?}");
    }
    assert_eq!(count(&mut session, ".side-sub button[data-group]"), 6);
    assert_eq!(count(&mut session, ".side-cat .cat-grid .tile"), 6);
    click(&mut session, ".side-sub [data-group=rail]");
    assert_eq!(count(&mut session, ".side-cat .cat-grid .tile"), 11, "the whole group, no pages");
    click(&mut session, ".side-sub [data-group=roads]");
    assert_eq!(click(&mut session, ".side-cat .tile:nth-child(2)"), [tool("network", "roads")]);

    // The catalog's own search stays within the category.
    click(&mut session, ".side-cat .search");
    type_text(&mut session, "bus");
    assert_eq!(count(&mut session, ".side-cat .cat-grid .tile"), 1);
    click(&mut session, ".side-sub [data-group=rail]");
    assert_eq!(count(&mut session, ".side-cat .cat-grid .tile"), 11, "picking a group drops the search");

    // The rail's search key floats a field beside the rail that looks through every build menu of the mode.
    click(&mut session, ".side-menu [data-key=side-search]");
    assert_eq!(count(&mut session, ".side-cat.results .search.on"), 1, "the field takes the keyboard at once");
    assert_eq!(count(&mut session, ".side-cat.results .tile"), 0, "nothing is listed before typing");
    type_text(&mut session, "po");
    assert_eq!(count(&mut session, ".side-cat.results"), 1);
    assert_eq!(count(&mut session, ".side-sub"), 0);
    assert!(count(&mut session, ".side-cat.results .cat-cap") >= 2, "results of more than one menu");
    assert!(count(&mut session, ".side-cat.results .tile") >= 2);
    type_text(&mut session, "zzz");
    assert_eq!(count(&mut session, ".side-cat.results .tile"), 0);
    assert!(rects(&mut session, ".side-cat.results .none")[0].height > 0.0, "an empty search says so");
    session.input(&UiInput::Key(UiKey::Escape));
    assert_eq!(count(&mut session, ".side-cat.results"), 0);
    assert_eq!(count(&mut session, ".side-cat[data-menu=transport]"), 1, "the open menu comes back");
    click(&mut session, ".side-menu [data-key=side-search]");
    click(&mut session, ".side-menu [data-key=side-search]");
    assert_eq!(count(&mut session, ".side-cat.results"), 0, "the key closes its own search");

    // Zones show their groups in the submenu too.
    click(&mut session, ".side-menu [data-key=zones]");
    assert_eq!(count(&mut session, ".side-sub button[data-group]"), 4);
    click(&mut session, ".side-sub [data-group=commercial]");
    assert_eq!(click(&mut session, ".side-cat .tile"), [tool("zone", "low-density-commercial")]);
    click(&mut session, ".side-menu [data-key=zones]");
    assert_eq!(count(&mut session, ".side-sub") + count(&mut session, ".side-cat"), 0, "the row closes its menu");

    // Tools, city views, the budget, demand and the modes still work.
    assert_eq!(click(&mut session, ".side-menu [data-key=query]"), [tool("query", "query")]);
    assert_eq!(click(&mut session, ".side-menu [data-key=bulldoze]"), [tool("bulldoze", "bulldoze")]);
    assert_eq!(click(&mut session, ".modes button[data-mode=god]"), [UiCall::CitySetMode(CityMode::God)]);
    click(&mut session, ".vdock [data-key=advisors]");
    assert_eq!(count(&mut session, ".panel[data-panel=advisors]"), 1);
    click(&mut session, ".vdock .rci");
    assert_eq!(count(&mut session, ".panel[data-panel=demand]"), 1);

    // The layout follows the state, and the open menu carries over to the dock.
    click(&mut session, ".side-menu [data-key=transport]");
    session.set_state(&sample());
    assert_eq!(count(&mut session, ".side-menu") + count(&mut session, ".vdock"), 0);
    assert_eq!(count(&mut session, ".tray[data-menu=transport] .tiles[data-group=rail]"), 1);
}

/// Avenue-only. The wheel scrolls the list under the pointer, and clicks land on what is shown after the scroll; a
/// newly picked group starts at its top.
#[test]
fn vertical_lists_scroll_with_the_wheel() {
    use avenue_ui::Disposition;
    let mut session = console_at(&vertical(), 1280, 720);
    click(&mut session, ".side-menu [data-key=civic]");
    click(&mut session, ".side-sub [data-group=parks]");
    let body = rects(&mut session, ".side-cat .cat-body")[0];
    let first = rects(&mut session, ".side-cat .tile")[0];
    let (x, y) = first.center();
    assert!(body.height < 400.0 && body.y + body.height < 720.0, "the catalog is a window on its list: {body:?}");
    let before = click_at(&mut session, x, y);
    for _ in 0..3 {
        let (disposition, calls) = session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
        assert_eq!((disposition, calls), (Disposition::Consumed, Vec::new()));
    }
    settle(&mut session);
    let moved = rects(&mut session, ".side-cat .tile")[0];
    assert!(moved.y < first.y - 100.0, "the list moved up: {first:?} -> {moved:?}");
    let after = click_at(&mut session, x, y);
    assert_eq!((before.len(), after.len()), (1, 1));
    assert_ne!(before, after, "the same point picks another item after the scroll");
    // Far past the end it stops, and far back it stops at the top.
    for _ in 0..50 {
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: 100.0 });
    }
    settle(&mut session);
    assert_eq!(rects(&mut session, ".side-cat .tile")[0].y, first.y);

    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    settle(&mut session);
    click(&mut session, ".side-sub [data-group=education]");
    // The catalog follows the clicked group, so its top is measured inside the list.
    let top = rects(&mut session, ".side-cat .tile")[0].y - rects(&mut session, ".side-cat .cat-body")[0].y;
    assert_eq!(top, first.y - body.y, "another group starts at its top");
}

/// Avenue-only. The vertical layout's menu and submenu show icons and no names at every width; the tooltips name them.
#[test]
fn vertical_rails_are_icons_only() {
    for (width, height) in [(1920, 1080), (1600, 900), (1280, 720)] {
        let mut session = console_at(&vertical(), width, height);
        click(&mut session, ".side-menu [data-key=transport]");
        session.input(&UiInput::PointerLeave);
        for (plate, keys) in [(".side-menu", ".side-menu .key"), (".side-sub", ".side-sub button[data-group]")] {
            assert!(width_of(&mut session, plate) <= 96.0, "{width}: {plate} is slim");
            assert_eq!(texts(&mut session, plate), [""], "{width}: {plate} shows no text");
            let buttons = count(&mut session, keys);
            assert!(buttons > 0 && count(&mut session, &format!("{keys} .av-icon")) >= buttons, "{keys} have icons");
        }
    }
    let mut session = console(&vertical());
    assert_eq!(tip_of(&mut session, ".side-menu [data-key=side-search]"), ["Search every build menu by name"]);
    assert_eq!(tip_of(&mut session, ".side-menu [data-key=zones]"), ["Zones"]);
    click(&mut session, ".side-menu [data-key=transport]");
    assert_eq!(tip_of(&mut session, ".side-sub [data-group=rail]"), ["Rail", "11 items"]);
}

/// Whether two rectangles share any area.
fn overlap(a: avenue_ui::Rect, b: avenue_ui::Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Avenue-only. The bottom-left dock stands right of the minimap and holds the readouts, the demand meters and the
/// mayor key grid, in that order. It and the strip are only as wide as what they hold: the city shows to their right.
#[test]
fn the_vertical_dock_is_compact_and_ordered() {
    for (width, height) in [(1920, 1080), (1600, 900), (1280, 720)] {
        let mut session = console_at(&vertical(), width, height);
        assert_eq!(session.errors(), Vec::new());
        let one = |session: &mut UiSession<BlitzBackend>, selector: &str| {
            let all = rects(session, selector);
            assert_eq!(all.len(), 1, "{width}: {selector}");
            all[0]
        };
        let map = one(&mut session, ".mapblock");
        let dock = one(&mut session, ".vdock");
        let strip = one(&mut session, ".strip");
        let stats = one(&mut session, ".vdock .stats");
        let rci = one(&mut session, ".vdock .rci");
        let mayor = one(&mut session, ".vdock .keys.mayor");
        assert!(stats.x >= map.x + map.width, "{width}: readouts {stats:?} right of the map {map:?}");
        assert!(rci.x >= stats.x + stats.width, "{width}: demand {rci:?} right of {stats:?}");
        assert!(mayor.x >= rci.x + rci.width, "{width}: mayor keys {mayor:?} right of {rci:?}");
        for part in [stats, rci, mayor] {
            assert!(inside(part, dock), "{width}: {part:?} inside {dock:?}");
        }
        assert!(dock.y + dock.height <= strip.y + 3.0, "{width}: the dock {dock:?} stands on the strip {strip:?}");
        // The strip carries the dock and the fillet at the dock's right foot.
        assert!(dock.x + dock.width + 16.0 <= strip.x + strip.width, "{width}: {strip:?} under {dock:?}");
        assert!(strip.x + strip.width < width as f32 * 0.7, "{width}: the strip is not full width {strip:?}");
        assert_eq!(session.hit_test(width as f32 - 20.0, height as f32 - 20.0), avenue_ui::Disposition::PassToGame);
        for selector in [".strip .speed", ".strip .s-date", ".strip .s-city", ".strip [data-key=radio-next]"] {
            assert!(inside(one(&mut session, selector), strip), "{width}: {selector} inside {strip:?}");
        }
        assert!(width_of(&mut session, ".strip .news") >= 90.0, "{width}: the ticker has room");
        assert_eq!(width_of(&mut session, ".strip .s-mini"), 0.0, "{width}: the readouts are not repeated");
        let keys = rects(&mut session, ".vdock .keys.mayor .key");
        assert_eq!(keys.len(), 6, "{width}");
        assert!(keys.iter().all(|k| inside(*k, mayor)), "{width}: {keys:?}");
        assert!(keys[2].y == keys[0].y && keys[3].y > keys[0].y, "{width}: three across, two rows {keys:?}");
        assert_eq!(texts(&mut session, ".vdock .stats .s-funds b"), ["§1,248,300"]);
        // A pop-up list from the map block opens over the dock, not on it.
        click(&mut session, ".k[data-key=options]");
        let pop = one(&mut session, ".options-pop");
        assert!(!overlap(pop, dock), "{width}: {pop:?} clear of {dock:?}");
    }
}

/// Avenue-only. No plate of the vertical layout covers the mode switch, the map block or the dock, an open mayor panel
/// stays clear of the dock, and everything is on the screen.
#[test]
fn the_vertical_plates_never_overlap() {
    for (width, height) in [(1920, 1080), (1600, 900), (1280, 720)] {
        let mut session = console_at(&vertical(), width, height);
        click(&mut session, ".side-menu [data-key=civic]");
        click(&mut session, ".vdock [data-key=data]");
        let hump = rects(&mut session, ".hump")[0];
        let others: Vec<_> = [".hump", ".mapblock", ".vdock", ".strip"].map(|s| rects(&mut session, s)[0]).to_vec();
        let plates: Vec<_> =
            [".side-menu", ".side-sub", ".side-cat", ".panel"].map(|s| rects(&mut session, s)[0]).to_vec();
        for (i, plate) in plates.iter().enumerate() {
            // The mayor view (the last plate) stands on the strip, 2px into it like every raised part.
            let solid = if i == 3 { &others[..3] } else { &others[..] };
            assert!(solid.iter().all(|o| !overlap(*plate, *o)), "{width}x{height}: {plate:?} over {others:?}");
            assert!(plates[i + 1..].iter().all(|o| !overlap(*plate, *o)), "{width}x{height}: {plates:?}");
            assert!(plate.x >= 0.0 && plate.y >= 0.0 && plate.x + plate.width <= width as f32, "{plate:?}");
        }
        for plate in &plates[..3] {
            assert!(plate.y + plate.height <= hump.y - 8.0, "{width}x{height}: {plate:?} clear above {hump:?}");
        }
        assert!((plates[1].x - (plates[0].x + plates[0].width)).abs() <= 1.0, "{plates:?}");
        assert!((plates[2].x - (plates[1].x + plates[1].width)).abs() <= 1.0, "{plates:?}");
        let menu = plates[0];
        let search = rects(&mut session, ".side-menu [data-key=side-search]")[0];
        assert!(inside(search, menu), "{width}: {search:?} inside {menu:?}");
        click(&mut session, ".side-menu [data-key=side-search]");
        let results = rects(&mut session, ".side-cat.results")[0];
        assert!((results.x - (menu.x + menu.width)).abs() <= 1.0, "{results:?} beside {menu:?}");
        assert!(others.iter().all(|o| !overlap(results, *o)), "{width}x{height}: {results:?}");
    }
}

/// Avenue-only. Keys scrolled out of the rail take no clicks: the search key over the list and the mods' keys under it
/// stay the ones that answer, wherever the list is scrolled.
#[test]
fn scrolled_rail_keys_do_not_steal_clicks() {
    let mut session = console_at(&vertical(), 1024, 768);
    click(&mut session, ".side-menu [data-key=zones]");
    let (x, y) = rects(&mut session, ".side-menu .side-list")[0].center();
    for notch in 0..8 {
        let (px, py) = rects(&mut session, ".side-menu [data-key=side-search]")[0].center();
        click_at(&mut session, px, py);
        assert_eq!(count(&mut session, ".side-cat.results .search.on"), 1, "notch {notch}: the search key answers");
        click_at(&mut session, px, py);
        assert_eq!(count(&mut session, ".side-cat[data-menu=zones]"), 1, "notch {notch}: zones stays open");
        // A third of a notch, so some key stops right under the search key.
        session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -40.0 });
        settle(&mut session);
    }
    // Scrolled to its end, the list's last tools still answer.
    assert_eq!(click(&mut session, ".side-menu [data-key=bulldoze]"), [tool("bulldoze", "bulldoze")]);
    click(&mut session, ".side-menu [data-key=emergency]");
    assert_eq!(count(&mut session, ".side-menu [data-key=emergency].on"), 1);
}

/// Avenue-only. On screens too narrow for the mayor panel beside the dock, the panel and the notes stand over it.
#[test]
fn the_mayor_panel_clears_the_dock_on_small_screens() {
    let mut session = console_at(&vertical(), 1024, 768);
    let dock = rects(&mut session, ".vdock")[0];
    let notes = rects(&mut session, ".notes")[0];
    assert!(!overlap(notes, dock), "{notes:?} over {dock:?}");
    click(&mut session, ".vdock [data-key=advisors]");
    let panel = rects(&mut session, ".panel")[0];
    // Like every raised part, it sinks 2px into the body it stands on.
    assert!(panel.y + panel.height <= dock.y + 2.0, "{panel:?} over {dock:?}");
    click(&mut session, ".vdock [data-key=advisors]");
    assert_eq!(count(&mut session, ".panel"), 0, "the same key closes it");
}

/// Avenue-only. In the vertical layout the mods' keys stand at the menu's foot, a mod menu drops beside its key with
/// its picks clickable over the other plates, and the mods' key-bar fragments stand in the dock beside the mayor keys.
#[test]
fn the_sidebar_keeps_the_mods_parts() {
    let mut state = vertical();
    let mut session = modded_console(WIDTH, &mut state);
    assert_eq!(count(&mut session, ".side-menu .side-mods .key"), 2);
    assert_eq!(count(&mut session, ".vdock .in-key-bar"), 1);
    let (mayor, fragment) =
        (rects(&mut session, ".vdock .keys.mayor")[0], rects(&mut session, ".vdock .in-key-bar")[0]);
    assert!(fragment.x >= mayor.x + mayor.width, "{fragment:?} beside {mayor:?}");
    click(&mut session, ".side-menu [data-key=transport]");
    let menu = rects(&mut session, ".side-menu")[0];
    let drop = rects(&mut session, ".side-menu .mod-menu")[0];
    assert!(drop.x >= menu.x && drop.y >= 0.0 && drop.x + drop.width <= WIDTH as f32, "{drop:?} on the screen");
    let (cat, panel) = (rects(&mut session, ".side-cat")[0], rects(&mut session, ".cx-mod-panels .modp")[0]);
    assert!(!overlap(cat, panel), "the mod's panel {panel:?} clear of the catalog {cat:?}");
    assert_eq!(
        click(&mut session, ".side-menu .mod-menu [data-action=\"menu/hello\"]"),
        [UiCall::ModAction { mod_id: "ex".into(), action: "menu/hello".into(), payload: serde_json::Value::Null }]
    );
}

/// Avenue-only. The FPS badge is absent unless asked for; asked for, it stands at the top right of the city (in both
/// layouts) and of the region (under its top strip), and lets the pointer through to the game.
#[test]
fn the_fps_badge_stands_at_the_top_right() {
    let mut hidden = sample();
    hidden.fps_text = "120 FPS · 8.3 ms".into();
    assert_eq!(count(&mut console(&hidden), ".fps-pill"), 0);
    for (scene, layout) in [("city", "horizontal"), ("city", "vertical"), ("region", "horizontal")] {
        let mut state = sample();
        state.scene = scene.into();
        state.hud_layout = layout.into();
        state.show_fps = true;
        state.fps_text = "120 FPS · 8.3 ms".into();
        let mut session = console(&state);
        assert_eq!(session.errors(), Vec::new());
        let pills = session.query(".fps-pill");
        assert_eq!(pills.len(), 1, "{scene} {layout}");
        assert_eq!(pills[0].text.trim(), "120 FPS · 8.3 ms");
        let pill = pills[0].rect;
        assert_eq!(pill.x + pill.width, WIDTH as f32 - 12.0, "{scene} {layout}: {pill:?}");
        if scene == "region" {
            let strip = session.query(".strip.top")[0].rect;
            assert!(pill.y >= strip.y + strip.height, "{pill:?} under {strip:?}");
        } else {
            assert_eq!(pill.y, 12.0, "{layout}: {pill:?}");
        }
        let (x, y) = (pill.x + pill.width / 2.0, pill.y + pill.height / 2.0);
        assert_eq!(session.hit_test(x, y), avenue_ui::Disposition::PassToGame, "{scene} {layout}");
    }
}

/// Avenue-only. The badge stands aside from the tutorial card.
#[test]
fn the_fps_badge_clears_the_tutorial_card() {
    let mut state = sample();
    state.show_fps = true;
    state.fps_text = "120 FPS · 8.3 ms".into();
    state.tutorial = Some(Default::default());
    let mut session = console(&state);
    let (pill, card) = (session.query(".fps-pill")[0].rect, session.query(".tutorial")[0].rect);
    assert!(pill.x + pill.width <= card.x, "{pill:?} beside {card:?}");
}

/// Avenue-only. The options window's display tab offers "Show FPS" and asks the game to change it.
#[test]
fn the_options_offer_the_fps_badge() {
    let mut state = sample();
    state.settings.push(avenue_ui::state::SettingState {
        id: "showFps".into(),
        tab: "display".into(),
        label: "Show FPS".into(),
        kind: "toggle".into(),
        value: serde_json::json!(false),
        choices: Vec::new(),
    });
    let mut session = console(&state);
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(3)");
    assert_eq!(
        click(&mut session, ".win.options [data-setting=showFps]"),
        [UiCall::SettingsSet { id: "showFps".into(), value: serde_json::json!(true) }]
    );
}

/// A key that opens a build menu is only offered where the mode has that menu: dispatch is the mayor's.
#[test]
fn the_emergency_key_is_offered_only_where_it_opens_a_menu() {
    let mut state = sample();
    for (mode, offered) in [("mayor", 1), ("mysim", 0), ("god", 0)] {
        state.city.mode = mode.into();
        for layout in ["horizontal", "vertical"] {
            state.hud_layout = layout.into();
            let mut session = console(&state);
            assert_eq!(count(&mut session, ".key[data-key=emergency]"), offered, "{mode} {layout}");
        }
    }
}

/// The budget's "Ask advisors" leaves the window and opens the finance advisor, not whoever was picked before.
#[test]
fn asking_about_the_budget_opens_the_finance_advisor() {
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=advisors]");
    click(&mut session, "button.adv[data-advisor=safety]");
    click(&mut session, ".key[data-key=budget]");
    click(&mut session, ".budget button.ask");
    assert_eq!(count(&mut session, ".budget"), 0);
    assert_eq!(count(&mut session, "[data-panel=advisors] button.adv.on[data-advisor=finance]"), 1);
}

/// "Show me" on an advisor's note opens that advisor's briefing and tells the game the message was read.
#[test]
fn show_me_on_a_note_opens_its_advisor() {
    let mut session = console(&sample());
    assert_eq!(
        click(&mut session, ".note[data-note=n3] .note-actions .gbtn:first-child"),
        [UiCall::AdvisorAct { id: "safety".into(), action: AdvisorAction::Show }]
    );
    assert_eq!(count(&mut session, "[data-panel=advisors] button.adv.on[data-advisor=safety]"), 1);
}

/// The build menu's plate is ten tiles wide: on a narrow screen the tiles get slimmer and the plate stays on the
/// screen. Ten tiles show whole inside the row and the rest of a longer group are reached by scrolling, so a player can
/// click every one of them.
#[test]
fn every_tile_of_a_row_can_be_reached_on_narrow_screens() {
    let mut state = sample();
    let item = state.build_menu[0].groups[0].items[0].clone();
    for menu in &mut state.build_menu {
        // The game's zones: three runs of three and the de-zone tool; any other group may hold more than a row.
        let sizes: &[usize] = if menu.side_by_side { &[3, 3, 3, 1] } else { &[14] };
        let group = menu.groups[0].clone();
        menu.groups = sizes
            .iter()
            .enumerate()
            .map(|(g, n)| {
                let mut group = group.clone();
                group.id = format!("g{g}");
                group.items =
                    (0..*n).map(|i| avenue_ui::state::BuildItem { id: format!("{g}-{i}"), ..item.clone() }).collect();
                group
            })
            .collect();
    }
    for (width, height) in [(1024, 768), (1152, 864), (1280, 1024)] {
        for menu in ["zones", "transport"] {
            let mut session = console_at(&state, width, height);
            click(&mut session, &format!(".key[data-key={menu}]"));
            let body = session.query(".tray-body")[0].rect;
            let row = session.query(".tray .tiles")[0].rect;
            let tiles: Vec<avenue_ui::Rect> = session.query(".tray .tile").iter().map(|t| t.rect).collect();
            assert_eq!(tiles.len(), if menu == "zones" { 10 } else { 14 }, "{menu}");
            assert_eq!(
                tiles.iter().filter(|t| inside(**t, row)).count(),
                10,
                "{width} {menu}: ten whole tiles in {row:?}"
            );
            assert!(body.x + body.width <= width as f32, "{width} {menu}: {body:?}");
            // The last tile of a longer group comes into the row once it is scrolled to its end.
            let (x, y) = tiles[0].center();
            for _ in 0..10 {
                session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
            }
            settle(&mut session);
            let last = *rects(&mut session, ".tray .tile").last().expect("tiles");
            assert!(inside(last, row), "{width} {menu}: the last tile {last:?} scrolls into {row:?}");
        }
    }
}

/// No button that does nothing: a loan runs to its term and a deal's terms are already in its row, so a taken loan
/// has no "Pay off" and a running deal no "Review".
#[test]
fn the_budget_and_neighbours_offer_no_dead_buttons() {
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=budget]");
    click(&mut session, ".win.budget [data-tab=loans]");
    assert_eq!(count(&mut session, ".gr[data-loan=loan-5000] button"), 0);
    assert_eq!(count(&mut session, ".gr[data-loan=loan-25000] button"), 1);
    click(&mut session, ".win.budget .k[data-key=close]");
    click(&mut session, ".key[data-key=neighbors]");
    assert_eq!(count(&mut session, ".deal[data-neighbor=riverside-east] button"), 0);
    assert_eq!(count(&mut session, ".deal[data-neighbor=north-bay] button"), 1);
}

/// Avenue-only. In the vertical layout the submenu and the catalog start level with the top of the menu rail and run
/// its full height, so the three touching columns make one frame with no notch in its edge.
#[test]
fn vertical_menus_start_at_the_rails_top() {
    for (width, height) in [(1920, 1080), (1600, 900), (1280, 720)] {
        let mut session = console_at(&vertical(), width, height);
        for menu in ["zones", "transport", "utilities", "civic", "landscape", "emergency"] {
            click(&mut session, &format!(".side-menu [data-key={menu}]"));
            if count(&mut session, ".side-sub") == 0 {
                continue;
            }
            let rail = rects(&mut session, ".side-menu")[0];
            let sub = rects(&mut session, ".side-sub")[0];
            let floor = rects(&mut session, ".hump")[0].y - 8.0;
            assert!((sub.y - rail.y).abs() <= 1.0, "{width} {menu}: submenu {sub:?} starts at the rail {rail:?}");
            assert!(sub.y + sub.height <= floor, "{width} {menu}: {sub:?} above the mode switch");
            assert!(
                (sub.height - rail.height).abs() <= 1.0,
                "{width} {menu}: submenu {sub:?} runs the rail's height {rail:?}"
            );
            let groups = count(&mut session, ".side-sub button[data-group]");
            for n in 1..=groups {
                let group = format!(".side-sub button[data-group]:nth-child({n})");
                // A group scrolled out of a short rail cannot be clicked.
                let button = rects(&mut session, &group)[0];
                if button.y + button.height > sub.y + sub.height {
                    continue;
                }
                click(&mut session, &group);
                let cat = rects(&mut session, ".side-cat")[0];
                assert!(
                    (cat.y - rail.y).abs() <= 1.0,
                    "{width} {menu} {n}: catalog {cat:?} starts at the rail {rail:?}"
                );
                assert!(cat.height >= rail.height - 1.0, "{width} {menu} {n}: catalog {cat:?} runs the rail's height");
                assert!((cat.x - (sub.x + sub.width)).abs() <= 1.0, "{cat:?} touching {sub:?}");
                let tiles = rects(&mut session, ".side-cat .tile");
                assert!(tiles.iter().all(|t| t.x == tiles[0].x), "{width} {menu} {n}: one column: {tiles:?}");
            }
        }
    }
}

/// The brightness of a pixel: the mean of its red, green and blue.
fn brightness(layer: &avenue_ui::UiLayer, x: u32, y: u32) -> f32 {
    let [r, g, b, _] = pixel(layer, x, y);
    (f32::from(r) + f32::from(g) + f32::from(b)) / 3.0
}

/// The mean brightness of the 2x2 pixels from `x`, `y`, so the plates' grain does not decide a test.
fn shade(layer: &avenue_ui::UiLayer, x: f32, y: f32) -> f32 {
    let (x, y) = (x as u32, y as u32);
    [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(dx, dy)| brightness(layer, x + dx, y + dy)).sum::<f32>() / 4.0
}

/// How dark the joint of two touching columns is at a row: the darker of the pixel columns either side of the
/// boundary at `x`, each over three rows. A wall between the columns is dark; an open tab has the deeper column's shade.
fn joint(layer: &avenue_ui::UiLayer, x: f32, y: f32) -> f32 {
    let (x, y) = (x.round() as u32, y.round() as u32);
    [x - 1, x]
        .into_iter()
        .map(|x| (y - 1..=y + 1).map(|y| brightness(layer, x, y)).sum::<f32>() / 3.0)
        .fold(f32::MAX, f32::min)
}

/// The middle row of the first node a selector matches.
fn middle_of(session: &mut UiSession<BlitzBackend>, selector: &str) -> f32 {
    let rect = rects(session, selector)[0];
    rect.y + rect.height / 2.0
}

/// Avenue-only. The vertical menu is drawn as folder tabs: each column has its own shade (lighter the deeper it
/// opens: about 40, 58 and 78 here), a dark wall stands between touching columns, and the open key of a column is the
/// tab of the next, so at that key's row the wall is open and the key's cap has the next column's shade, flaring
/// into the wall above and below it. The tab follows the key itself, so it is there however the menu was opened (here on the
/// key bar, before the layout changed) and for the first key of a list too; while the rail's search is up, the search
/// key is the tab of the results and the hidden menu's key is none.
#[test]
fn vertical_menu_tabs_open_the_wall_at_the_open_key() {
    let (open_sub, open_cat, closed) = (48.0, 66.0, 35.0);
    let mut session = console(&sample());
    click(&mut session, ".key[data-key=transport]");
    session.set_state(&vertical());
    let layer = paint(&mut session);
    let (sub, cat) = (rects(&mut session, ".side-sub")[0], rects(&mut session, ".side-cat")[0]);
    let at = middle_of(&mut session, ".side-menu [data-key=transport]");
    assert!(joint(&layer, sub.x, at) >= open_sub, "Transport opens into the submenu: {}", joint(&layer, sub.x, at));
    let at = middle_of(&mut session, ".side-menu [data-key=bulldoze]");
    assert!(joint(&layer, sub.x, at) <= closed, "a wall beside Bulldoze: {}", joint(&layer, sub.x, at));
    let at = middle_of(&mut session, ".side-sub [data-group=roads]");
    assert!(joint(&layer, cat.x, at) >= open_cat, "Roads opens into the catalog: {}", joint(&layer, cat.x, at));
    let at = middle_of(&mut session, ".side-sub [data-group=rail]");
    assert!(joint(&layer, cat.x, at) <= closed, "a wall beside Rail: {}", joint(&layer, cat.x, at));

    // The first key of each list has room for the flare over it.
    let mut session = console(&vertical());
    click(&mut session, ".side-menu [data-key=zones]");
    let layer = paint(&mut session);
    let (sub, cat) = (rects(&mut session, ".side-sub")[0], rects(&mut session, ".side-cat")[0]);
    // Just over the tab (the cap, sunk 2px), by the wall.
    let zones = rects(&mut session, ".side-menu [data-key=zones] .cap")[0];
    let flare = shade(&layer, sub.x - 2.0, zones.y);
    assert!(flare >= open_sub, "the flare over Zones: {flare}");
    let first = rects(&mut session, ".side-sub [data-group=residential] .cap")[0];
    let flare = shade(&layer, cat.x - 2.0, first.y);
    assert!(flare >= open_cat, "the flare over the first group: {flare}");

    // The rail's search.
    let mut session = console(&vertical());
    click(&mut session, ".side-menu [data-key=transport]");
    click(&mut session, ".side-menu [data-key=side-search]");
    let layer = paint(&mut session);
    let results = rects(&mut session, ".side-cat.results")[0];
    let at = middle_of(&mut session, ".side-menu [data-key=side-search]");
    assert!(
        joint(&layer, results.x, at) >= open_cat,
        "search opens into the results: {}",
        joint(&layer, results.x, at)
    );
    let at = middle_of(&mut session, ".side-menu [data-key=transport]");
    assert!(joint(&layer, results.x, at) <= closed, "Transport is no tab meanwhile: {}", joint(&layer, results.x, at));
}

/// The vertical sample state with the game's real usage hints: transport's three make the longest line of any menu.
fn vertical_with_game_hints() -> UiStateSnapshot {
    use avenue_ui::state::KeyHint;
    let mut state = vertical();
    let hint = |key: &str, text: &str| KeyHint { key: key.into(), text: text.into() };
    for menu in &mut state.build_menu {
        match menu.id.as_str() {
            "transport" => {
                menu.hints = vec![hint("Drag", "lay"), hint("Shift", "straight and diagonal"), hint("Ctrl", "precise")]
            }
            "zones" => menu.hints = vec![hint("Drag", "zone"), hint("Hold", "fill the area")],
            "utilities" => menu.hints = vec![hint("Drag", "lines and pipes")],
            _ => {}
        }
    }
    state
}

/// Avenue-only. The open key of a column is a folder tab of the next column, not a key sunk in its own: its cap runs
/// square-cornered across the rest of its column to the wall, which it covers, and its whole face takes the next
/// column's shade, with no sunken box nor any strip of its own column's shade or the wall between the two.
#[test]
fn vertical_menu_tabs_run_flush_into_the_next_column() {
    let (open_sub, open_cat) = (48.0, 66.0);
    for (width, height) in [(1440, 900), (1920, 1080), (1280, 720)] {
        let mut session = console_at(&vertical(), width, height);
        click(&mut session, ".side-menu [data-key=transport]");
        let layer = paint(&mut session);
        let (sub, cat) = (rects(&mut session, ".side-sub")[0], rects(&mut session, ".side-cat")[0]);
        for (tab, next, open) in
            [(".side-menu .key.tab.on .cap", sub, open_sub), (".side-sub .key.tab.on .cap", cat, open_cat)]
        {
            let cap = rects(&mut session, tab)[0];
            let right = cap.x + cap.width;
            assert!(right >= next.x - 0.5, "{width}: {tab} {cap:?} reaches the next column {next:?}");
            assert!(right <= next.x + 1.5, "{width}: {tab} {cap:?} stops at the next column {next:?}");
            // The band over the icon, where a sunken key would show its inner shadow, from past the round left
            // corners to the next column: the next column's shade all the way.
            let y = cap.y + 5.0;
            let mut x = cap.x + 12.0;
            while x < next.x + 2.0 {
                let seen = shade(&layer, x, y);
                assert!(seen >= open, "{width}: {tab} at ({x}, {y}) has the next column's shade: {seen}");
                x += 3.0;
            }
        }
    }
}

/// Avenue-only. The catalog's usage hints wrap between whole hints inside the plate instead of running past its edge,
/// where the last one was cut off in the middle of a word: every key and every word stays inside the plate, clear of
/// its edges.
#[test]
fn the_catalog_hint_line_fits_its_plate() {
    for (width, height) in [(1440, 900), (1920, 1080), (1280, 720)] {
        let mut session = console_at(&vertical_with_game_hints(), width, height);
        for menu in ["transport", "zones", "utilities"] {
            click(&mut session, &format!(".side-menu [data-key={menu}]"));
            let cat = rects(&mut session, ".side-cat")[0];
            let foot = rects(&mut session, ".side-cat .cat-foot")[0];
            let parts = rects(&mut session, ".side-cat .cat-foot .hint .hk > span");
            assert!(!parts.is_empty(), "{width} {menu}: the hints are shown");
            for part in parts {
                assert!(part.width > 0.0, "{width} {menu}: {part:?} is shown");
                assert!(part.x >= cat.x + 4.0, "{width} {menu}: {part:?} clear of the plate's left edge {cat:?}");
                assert!(
                    part.x + part.width <= cat.x + cat.width - 4.0,
                    "{width} {menu}: {part:?} clear of the plate's right edge {cat:?}"
                );
                assert!(inside(part, foot), "{width} {menu}: {part:?} inside the foot {foot:?}");
            }
            assert!(foot.y + foot.height <= cat.y + cat.height, "{width} {menu}: {foot:?} inside {cat:?}");
            click(&mut session, &format!(".side-menu [data-key={menu}]"));
        }
    }
}

/// Avenue-only. The vertical menu is one frame with rounded outer corners: the rail alone is rounded on its free side
/// too, and with a menu open its right side is the joint with the submenu. One soft shadow falls under the whole frame,
/// so no column darkens the one beside it: the submenu's shade is even up to its wall with the catalog.
#[test]
fn the_vertical_menu_is_one_frame() {
    let mut session = console(&vertical());
    let layer = paint(&mut session);
    let rail = rects(&mut session, ".side-menu")[0];
    let corner = |layer: &avenue_ui::UiLayer, x: f32, y: f32| pixel(layer, x as u32, y as u32)[3];
    let (right, top, bottom) = (rail.x + rail.width - 1.0, rail.y, rail.y + rail.height - 1.0);
    assert!(corner(&layer, right, top) < 128, "the lone rail's top right corner is round");
    assert!(corner(&layer, right, bottom) < 128, "and so is its bottom right corner");

    click(&mut session, ".side-menu [data-key=zones]");
    let layer = paint(&mut session);
    assert_eq!(corner(&layer, right, top), 255, "the rail's right side is the joint with the submenu");
    let cat = rects(&mut session, ".side-cat")[0];
    assert!(corner(&layer, cat.x + cat.width - 1.0, cat.y) < 128, "the frame's top right corner is round");

    // Under the submenu's last key: a strip by its left side against a strip by its wall with the catalog.
    let (sub, last) = (rects(&mut session, ".side-sub")[0], rects(&mut session, ".side-sub .key"));
    let (from, to) = ((last[last.len() - 1].y + 70.0) as u32, (sub.y + sub.height - 20.0) as u32);
    assert!(to > from + 40, "room under the keys: {sub:?}");
    let strip = |x: f32| {
        let x = x as u32;
        (from..to).flat_map(|y| [x, x + 1].map(|x| brightness(&layer, x, y))).sum::<f32>() / (2 * (to - from)) as f32
    };
    let (left, by_wall) = (strip(sub.x + 2.0), strip(sub.x + sub.width - 4.0));
    assert!((left - by_wall).abs() <= 1.5, "the submenu's shade is even: {left} by the rail, {by_wall} by the wall");
}

/// Avenue-only. The mayor views are part of the footer: on the key bar in the horizontal layout, and in the vertical
/// one standing on the strip against the dock's right side.
#[test]
fn the_mayor_views_are_joined_to_the_footer() {
    for (width, height) in [(1920, 1080), (1600, 900), (1280, 720)] {
        for view in ["opinion", "advisors", "data", "graphs", "neighbors"] {
            let mut session = console_at(&sample(), width, height);
            click(&mut session, &format!(".keys.mayor [data-key={view}]"));
            let panel = rects(&mut session, ".panel")[0];
            let bar = rects(&mut session, ".bar")[0];
            assert!((panel.y + panel.height - bar.y).abs() <= 3.0, "{width} {view}: {panel:?} on {bar:?}");
            assert!((panel.x + panel.width - width as f32).abs() <= 1.0, "{width} {view}: flush right");

            let mut session = console_at(&vertical(), width, height);
            click(&mut session, &format!(".vdock [data-key={view}]"));
            let panel = rects(&mut session, ".panel")[0];
            let dock = rects(&mut session, ".vdock")[0];
            let strip = rects(&mut session, ".strip")[0];
            assert!((panel.x - (dock.x + dock.width)).abs() <= 2.0, "{width} {view}: {panel:?} against {dock:?}");
            assert!((panel.y + panel.height - strip.y).abs() <= 3.0, "{width} {view}: {panel:?} on {strip:?}");
            assert!(strip.x + strip.width >= panel.x + panel.width, "{width} {view}: {strip:?} carries {panel:?}");
        }
    }
}

/// Avenue-only. On a 1024x768 screen a trackpad over the vertical catalog moves a list longer than its window point
/// for point. A group that fits its window (the five police stations) has nothing to scroll and stays put.
#[test]
fn a_trackpad_scrolls_the_vertical_catalog_point_for_point() {
    let mut session = console_at(&vertical(), 1024, 768);
    let pan = |session: &mut UiSession<BlitzBackend>| {
        let first = rects(session, ".side-cat .tile")[0].y;
        let (x, y) = rects(session, ".side-cat .cat-body")[0].center();
        for dy in [-7.0, -6.0] {
            assert_eq!(session.input(&UiInput::Pan { x, y, dx: 0.0, dy }).0, avenue_ui::Disposition::Consumed);
        }
        first - rects(session, ".side-cat .tile")[0].y
    };
    click(&mut session, ".side-menu [data-key=civic]");
    let (body, grid) = (rects(&mut session, ".side-cat .cat-body")[0], rects(&mut session, ".side-cat .cat-grid")[0]);
    assert!(grid.height < body.height, "the police list {grid:?} fits its window {body:?}");
    assert_eq!(pan(&mut session), 0.0);
    click(&mut session, ".side-sub [data-group=parks]");
    let (body, grid) = (rects(&mut session, ".side-cat .cat-body")[0], rects(&mut session, ".side-cat .cat-grid")[0]);
    assert!(grid.height > body.height + 13.0, "the parks list {grid:?} is longer than its window {body:?}");
    assert!((pan(&mut session) - 13.0).abs() < 0.01);
}

/// Avenue-only. While the Giant City mod runs, the region's top strip offers to convert the region into one mega
/// city; the button asks the game to open its one-time dialog, whose answers are the game's to act on. A converted
/// region shows only a small badge by its name.
#[test]
fn the_region_offers_the_mega_city_until_it_is_one() {
    let mut state = sample();
    state.scene = "region".into();
    let mut session = console(&state);
    assert_eq!(count(&mut session, "[data-key=mega-city]"), 0, "no button without the mod");
    assert_eq!(count(&mut session, ".mega-badge"), 0);

    state.region.large_city_available = true;
    session.set_state(&state);
    assert_eq!(session.errors(), Vec::new());
    let button = session.query(".strip.top [data-key=mega-city]");
    assert_eq!(button.len(), 1);
    assert_eq!(button[0].text.trim(), "Convert region to mega city");
    assert_eq!(count(&mut session, ".strip.top [data-key=mega-city] .av-icon"), 1, "the button has its icon");
    assert_eq!(
        click(&mut session, ".strip.top [data-key=mega-city]"),
        [UiCall::RegionAct { action: RegionAction::MegaCity, id: String::new() }]
    );
    assert_eq!(count(&mut session, "[data-dialog=mega-city]"), 0, "the game opens the dialog");

    state.region.large_confirm_open = true;
    session.set_state(&state);
    assert_eq!(count(&mut session, ".scrim [data-dialog=mega-city]"), 1);
    let words = texts(&mut session, "[data-dialog=mega-city] p").join(" ");
    assert!(words.contains("one mega city"), "the dialog names what it makes: {words}");
    assert!(!words.contains("Giant City"), "one name for one thing, the mod's name is not the city's: {words}");
    assert_eq!(
        click(&mut session, "[data-dialog=mega-city] .btn.primary"),
        [UiCall::RegionAct { action: RegionAction::MegaCityConfirm, id: String::new() }]
    );
    assert_eq!(texts(&mut session, "[data-dialog=mega-city] .btn.primary"), ["Convert & Backup Once"]);
    assert_eq!(
        click(&mut session, "[data-dialog=mega-city] .btn:not(.primary)"),
        [UiCall::RegionAct { action: RegionAction::MegaCityCancel, id: String::new() }]
    );
    // While the backup and the conversion run, the dialog only says so; a failure says why.
    state.region.giant_working = true;
    session.set_state(&state);
    assert_eq!(count(&mut session, "[data-dialog=mega-city] .btn"), 0);
    assert_eq!(count(&mut session, "[data-dialog=mega-city] .mega-state"), 1);
    state.region.giant_working = false;
    state.region.giant_error = "The disk is full".into();
    session.set_state(&state);
    assert_eq!(texts(&mut session, "[data-dialog=mega-city] .mega-state.bad"), ["The disk is full"]);

    state.region.large_confirm_open = false;
    state.region.giant_error.clear();
    state.region.is_large_city = true;
    session.set_state(&state);
    assert_eq!(count(&mut session, "[data-key=mega-city]"), 0, "a mega city is not converted again");
    assert_eq!(texts(&mut session, ".s-region .mega-badge"), ["Mega City"]);
}

/// Avenue-only. The region's restore dialog asks twice, as the classic Restore Backup does: a click on a backup's
/// Restore opens a confirmation naming when the backup was made, without calling the game; only its Restore button
/// starts the restore of that backup, and its Cancel closes both questions. Why: a restore replaces the whole region
/// (it is kept as a new backup first), so the HUD asks as often as the game's own panel.
#[test]
fn the_restore_dialog_asks_before_it_restores() {
    use avenue_ui::state::RegionBackupEntry;
    let mut state = sample();
    state.scene = "region".into();
    state.region.has_backups = true;
    state.region.restore_open = true;
    let backup =
        |id: &str, made: &str| RegionBackupEntry { id: id.into(), made: made.into(), tiles: "16 tiles".into() };
    state.region.backups = vec![
        backup("Timbuktu-20261205-080000", "2026-12-05 08:00:00"),
        backup("Timbuktu-20261201-101500", "2026-12-01 10:15:00"),
    ];
    let mut session = console(&state);
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(count(&mut session, ".scrim [data-dialog=restore-backup] [data-backup]"), 2);
    assert_eq!(click(&mut session, "[data-backup=Timbuktu-20261201-101500]"), [], "the first click only asks");
    assert_eq!(count(&mut session, ".scrim [data-dialog=restore-confirm]"), 1);
    assert_eq!(count(&mut session, "[data-dialog=restore-backup]"), 0, "one question at a time");
    let words = texts(&mut session, "[data-dialog=restore-confirm] p").join(" ");
    assert!(words.contains("2026-12-01 10:15:00") && words.contains("new backup"), "{words}");
    let restore = |id: &str| UiCall::RegionAct { action: RegionAction::RestoreBackupConfirm, id: id.into() };
    assert_eq!(
        click(&mut session, "[data-dialog=restore-confirm] .btn.primary"),
        [restore("Timbuktu-20261201-101500")]
    );
    assert_eq!(count(&mut session, "[data-dialog=restore-confirm]"), 0);

    state.region.restore_working = true;
    session.set_state(&state);
    assert_eq!(count(&mut session, "[data-dialog=restore-backup] .mega-state"), 1, "the list says it is restoring");
    state.region.restore_working = false;
    session.set_state(&state);
    click(&mut session, "[data-backup=Timbuktu-20261205-080000]");
    assert_eq!(
        click(&mut session, "[data-dialog=restore-confirm] .btn:not(.primary)"),
        [UiCall::RegionAct { action: RegionAction::RestoreBackupCancel, id: String::new() }]
    );
    assert_eq!(count(&mut session, "[data-dialog=restore-confirm]"), 0);
}

/// Three loaded mods for the options window's Mods tab: one with a setting of every kind, one with a pinned setting
/// and one with nothing to set.
fn mods_with_settings() -> Vec<avenue_ui::state::ModSettingsEntry> {
    use avenue_ui::state::{ModSettingControl, ModSettingsEntry, SettingChoice, Value};
    let control = |key: &str, kind: &str, value: Value| ModSettingControl {
        key: key.into(),
        label: key.into(),
        kind: kind.into(),
        value,
        ..ModSettingControl::default()
    };
    let choices = ["off", "daily", "monthly"]
        .iter()
        .enumerate()
        .map(|(i, label)| SettingChoice { value: Value::from(i), label: (*label).into() })
        .collect();
    vec![
        ModSettingsEntry {
            id: "sample_a".into(),
            name: "Autosave".into(),
            summary: "Saves the city every few months.".into(),
            version: "0.0.1".into(),
            author: "Avenue".into(),
            kind: "native".into(),
            monogram: "A".into(),
            badge: "official".into(),
            running: true,
            controls: vec![
                control("enabled", "bool", Value::Bool(true)),
                ModSettingControl { min: 1.0, max: 120.0, step: 1.0, ..control("interval", "int", Value::from(120)) },
                ModSettingControl { min: 0.0, max: 1.0, step: 0.25, ..control("volume", "float", Value::from(0.5)) },
                ModSettingControl { choices, ..control("copies", "enum", Value::from(1)) },
                control("prefix", "string", Value::from("auto")),
            ],
        },
        ModSettingsEntry {
            id: "tint".into(),
            name: "Traffic Tint".into(),
            summary: String::new(),
            version: "1.2.0".into(),
            author: "Ana, Bo".into(),
            kind: "wasm".into(),
            monogram: "TT".into(),
            badge: "curated".into(),
            running: true,
            controls: vec![ModSettingControl { pinned: true, ..control("overlay", "bool", Value::Bool(false)) }],
        },
        ModSettingsEntry {
            id: "clarity".into(),
            name: "Visual Clarity".into(),
            summary: "Sharper outlines on the city.".into(),
            version: "0.0.1".into(),
            author: String::new(),
            kind: "content".into(),
            monogram: "VC".into(),
            badge: "local".into(),
            running: false,
            controls: Vec::new(),
        },
    ]
}

/// A console showing `state` on a screen of `width` x `height` logical pixels at `scale`, with the options window
/// open on its first tab.
fn options_open(state: &UiStateSnapshot, width: u32, height: u32, scale: f32) -> UiSession<BlitzBackend> {
    let size = Size { width: (width as f32 * scale) as u32, height: (height as f32 * scale) as u32 };
    let mut session = UiSession::new(BlitzBackend::new(size, scale), ThemeSet::builtin("default"), size, scale);
    session.set_state(state);
    click(&mut session, ".k[data-key=options]");
    click(&mut session, ".options-pop button:nth-child(3)");
    assert_eq!(count(&mut session, ".win.options"), 1);
    session
}

/// The options window on its Mods tab.
fn mods_tab(state: &UiStateSnapshot) -> UiSession<BlitzBackend> {
    let mut session = options_open(state, WIDTH, HEIGHT, 1.0);
    click(&mut session, ".win.options [data-tab=mods]");
    assert_eq!(session.errors(), Vec::new());
    session
}

fn rect_of(session: &mut UiSession<BlitzBackend>, selector: &str) -> avenue_ui::Rect {
    session.query(selector).first().unwrap_or_else(|| panic!("nothing matches {selector}")).rect
}

/// Avenue-only. The options window is one large plate of one size on every tab, hung at a fixed height from the top
/// of the screen: switching between Display, Audio, Game and Mods moves neither the plate, nor its tabs, nor its
/// buttons; only the body inside it changes (and scrolls when it is long). Why: a window that is centred on its
/// content jumps on every tab change, and its tabs move away from under the pointer.
#[test]
fn the_options_window_holds_still_across_its_tabs() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    for (width, height) in [(1920, 1080), (1440, 900), (1280, 720)] {
        let mut session = options_open(&state, width, height, 1.0);
        let place = |session: &mut UiSession<BlitzBackend>| {
            [".win.options", ".win.options .win-head .tabs", ".win.options .win-foot", ".win.options .win-body"]
                .map(|selector| rect_of(session, selector))
        };
        let first = place(&mut session);
        for tab in ["audio", "game", "mods", "display", "mods"] {
            click(&mut session, &format!(".win.options [data-tab={tab}]"));
            assert_eq!(session.errors(), Vec::new(), "{tab}");
            assert_eq!(place(&mut session), first, "{width}x{height}: the {tab} tab moved the window");
        }
        let plate = first[0];
        assert!(plate.y >= 0.0 && plate.y + plate.height <= height as f32, "{width}x{height}: on the screen {plate:?}");
        assert!(plate.x >= 0.0 && plate.x + plate.width <= width as f32, "{width}x{height}: on the screen {plate:?}");
        assert!(((plate.x + plate.width / 2.0) - width as f32 / 2.0).abs() <= 1.0, "centred across: {plate:?}");
        if height >= 900 {
            assert!(plate.width >= 900.0 && plate.height >= 600.0, "{width}x{height}: a large plate: {plate:?}");
        } else {
            assert!(plate.height >= 560.0, "{width}x{height}: still tall on a small screen: {plate:?}");
        }
        let (body, foot) = (first[3], first[2]);
        assert!(body.y + body.height <= foot.y + 0.5, "the body ends above the buttons: {body:?} {foot:?}");
    }
    // Hung from the top: on a taller screen the plate keeps its place from the top instead of sinking to the middle.
    let low = rect_of(&mut options_open(&state, 1920, 1080, 1.0), ".win.options");
    let high = rect_of(&mut options_open(&state, 1920, 1400, 1.0), ".win.options");
    assert_eq!(low.height, high.height);
    assert!(high.y < (1400.0 - high.height) / 2.0 - 40.0, "not centred top to bottom: {high:?}");
}

/// Avenue-only. On the smallest screens the game offers (1024x768 and 800x600) the options window still fits the
/// screen whole, holds still across its tabs, and keeps its body above its buttons with room for several lines.
/// Why: the window's height follows the screen (`calc(100vh - 120px)`), so the floor of the larger screens (560 px)
/// cannot hold at 600 px; what must hold is that nothing is cut off and nothing moves.
#[test]
fn the_options_window_fits_the_smallest_screens() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    for (width, height) in [(1024, 768), (800, 600)] {
        let mut session = options_open(&state, width, height, 1.0);
        let place = |session: &mut UiSession<BlitzBackend>| {
            [".win.options", ".win.options .win-head .tabs", ".win.options .win-foot", ".win.options .win-body"]
                .map(|selector| rect_of(session, selector))
        };
        let first = place(&mut session);
        for tab in ["audio", "game", "mods", "display"] {
            click(&mut session, &format!(".win.options [data-tab={tab}]"));
            assert_eq!(session.errors(), Vec::new(), "{tab}");
            assert_eq!(place(&mut session), first, "{width}x{height}: the {tab} tab moved the window");
        }
        let [plate, tabs, foot, body] = first;
        assert!(plate.x >= 0.0 && plate.x + plate.width <= width as f32, "{width}x{height}: across {plate:?}");
        assert!(plate.y >= 0.0 && plate.y + plate.height <= height as f32, "{width}x{height}: down {plate:?}");
        assert!(tabs.y >= plate.y && foot.y + foot.height <= plate.y + plate.height + 0.5, "{width}x{height}");
        assert!(body.y + body.height <= foot.y + 0.5, "{width}x{height}: the body ends above the buttons");
        assert!(body.height >= 240.0, "{width}x{height}: room for several lines: {body:?}");
    }
}

/// Avenue-only. The Mods tab is split in two: on the left the list of loaded mods, each with its mark, name,
/// version and where it comes from; on the right the page of the chosen mod (the first one at first): its mark,
/// name, version, authors, origin, summary, the Recommended and Disable all buttons, and its settings. A click on
/// another mod shows its page, and the list does not move. A mod with nothing to set still shows its page, with a
/// note instead of settings. Why: the player picks a mod to read about it, not only to change its settings.
#[test]
fn the_mods_tab_lists_the_mods_beside_the_chosen_ones_page() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    let mut session = mods_tab(&state);
    assert_eq!(texts(&mut session, ".mod-list .mod-row b"), ["Autosave", "Traffic Tint", "Visual Clarity"]);
    assert_eq!(texts(&mut session, ".mod-list .mod-row .mono"), ["A", "TT", "VC"]);
    assert_eq!(count(&mut session, ".mod-list .mod-row.on"), 1);
    assert_eq!(count(&mut session, ".mod-list .mod-row.on[data-mod=sample_a]"), 1, "the first mod is chosen");
    assert_eq!(count(&mut session, ".mod-detail"), 1, "one page at a time");
    assert_eq!(texts(&mut session, ".mod-detail .mod-card b"), ["Autosave"]);
    assert_eq!(texts(&mut session, ".mod-detail .mod-card .mono"), ["A"]);
    assert_eq!(texts(&mut session, ".mod-detail .mod-summary"), ["Saves the city every few months."]);
    let meta = texts(&mut session, ".mod-detail .mod-meta").join(" ");
    assert!(meta.contains("Avenue") && meta.contains("0.0.1"), "{meta}");
    assert_eq!(texts(&mut session, ".mod-detail .mod-badge"), ["Official"]);

    let list = rect_of(&mut session, ".win.options .mod-list");
    let page = rect_of(&mut session, ".win.options .mod-detail");
    assert!(list.x + list.width <= page.x, "the list stands left of the page: {list:?} {page:?}");
    assert!((240.0..=300.0).contains(&list.width), "a narrow list: {list:?}");
    assert!(page.width > 1.8 * list.width, "a wide page: {page:?}");

    assert_eq!(
        click(&mut session, ".mod-detail [data-key=recommended]"),
        [UiCall::ModResetSettings("sample_a".into())]
    );
    assert_eq!(
        click(&mut session, ".mod-detail [data-key=disable-all]"),
        [UiCall::ModDisableSettings("sample_a".into())]
    );

    assert_eq!(click(&mut session, ".mod-list .mod-row[data-mod=tint]"), []);
    assert_eq!(count(&mut session, ".mod-list .mod-row.on[data-mod=tint]"), 1);
    assert_eq!(texts(&mut session, ".mod-detail .mod-card b"), ["Traffic Tint"]);
    assert!(texts(&mut session, ".mod-detail .mod-meta").join(" ").contains("Ana, Bo"));
    assert_eq!(click(&mut session, ".mod-detail [data-key=disable-all]"), [UiCall::ModDisableSettings("tint".into())]);
    assert_eq!(rect_of(&mut session, ".win.options .mod-list"), list, "the list holds still");

    click(&mut session, ".mod-list .mod-row[data-mod=clarity]");
    assert_eq!(texts(&mut session, ".mod-detail .mod-card b"), ["Visual Clarity"]);
    assert_eq!(texts(&mut session, ".mod-detail .mod-summary"), ["Sharper outlines on the city."]);
    assert_eq!(texts(&mut session, ".mod-detail .mod-controls .empty"), ["This mod has no settings to change"]);
    assert_eq!(count(&mut session, ".mod-detail [data-key=recommended]"), 0, "nothing to reset");

    state.mod_settings.clear();
    session.set_state(&state);
    assert_eq!(texts(&mut session, ".win.options .mods-split .empty"), ["No mods are loaded"]);
}

/// Avenue-only. When the chosen mod leaves the list (it was unloaded), the Mods tab falls back to the first mod: its
/// row is lit and its page shown, never a blank column; once the chosen mod is back it is chosen again. Why: the
/// choice (`local.omod`) outlives a change of the game's state, and a choice no row matched lit nothing and showed
/// no page.
#[test]
fn the_mods_tab_falls_back_to_the_first_mod_when_the_chosen_one_leaves() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    let mut session = mods_tab(&state);
    click(&mut session, ".mod-list .mod-row[data-mod=tint]");
    assert_eq!(count(&mut session, ".mod-detail[data-mod=tint]"), 1);
    let all = state.mod_settings.clone();
    state.mod_settings.retain(|m| m.id != "tint");
    session.set_state(&state);
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(count(&mut session, ".mod-detail"), 1, "a page is shown");
    assert_eq!(count(&mut session, ".mod-detail[data-mod=sample_a]"), 1, "the first mod's page");
    assert_eq!(count(&mut session, ".mod-list .mod-row.on"), 1);
    assert_eq!(count(&mut session, ".mod-list .mod-row.on[data-mod=sample_a]"), 1, "the first mod's row is lit");
    state.mod_settings = all;
    session.set_state(&state);
    assert_eq!(count(&mut session, ".mod-detail[data-mod=tint]"), 1, "the chosen mod back is chosen again");
    assert_eq!(count(&mut session, ".mod-list .mod-row.on[data-mod=tint]"), 1);
}

/// Avenue-only. With a long list of mods each column of the Mods tab scrolls by itself: a wheel over the list moves
/// its rows and leaves the chosen mod's page where it is, and the window body around them does not scroll. Why: the
/// template promises that each column scrolls by itself; a body that scrolled would carry the page away with the
/// list.
#[test]
fn a_long_mod_list_scrolls_by_itself() {
    let mut state = sample();
    let first = mods_with_settings().remove(0);
    state.mod_settings = (0..25)
        .map(|n| avenue_ui::state::ModSettingsEntry {
            id: format!("mod{n:02}"),
            name: format!("Mod {n:02}"),
            ..first.clone()
        })
        .collect();
    let mut session = mods_tab(&state);
    let list = rect_of(&mut session, ".win.options .mod-list");
    let rows = rects(&mut session, ".mod-list .mod-row");
    let last = rows.last().copied().expect("rows");
    assert!(last.y + last.height > list.y + list.height, "25 rows run past the list: {last:?} {list:?}");
    let body = rect_of(&mut session, ".win.options .win-body");
    let page = rect_of(&mut session, ".mod-detail .mod-card");
    let (x, y) = list.center();
    assert!(session.backend_mut().scrolls_at(x, y), "the list scrolls");
    session.input(&UiInput::Wheel { x, y, dx: 0.0, dy: -100.0 });
    settle(&mut session);
    let moved = rects(&mut session, ".mod-list .mod-row")[0];
    assert!(moved.y < rows[0].y - 1.0, "the rows moved up: {:?} -> {moved:?}", rows[0]);
    assert_eq!(rect_of(&mut session, ".win.options .mod-list"), list, "the list's box holds still");
    assert_eq!(rect_of(&mut session, ".mod-detail .mod-card"), page, "the page holds still");
    assert_eq!(rect_of(&mut session, ".win.options .win-body"), body, "the body holds still");
}

/// Avenue-only. The settings of the chosen mod are drawn by kind and a change asks the game to set that mod's
/// setting: a check box, steppers held to the setting's range, a selector of choices and a line of text that is
/// applied. A setting another mod pins is shown but not offered.
#[test]
fn the_options_mods_tab_sets_mod_settings() {
    use serde_json::json;
    let set = |key: &str, value: serde_json::Value| UiCall::ModSetSetting {
        mod_id: "sample_a".into(),
        key: key.into(),
        value,
    };
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    let mut session = options_open(&state, WIDTH, HEIGHT, 1.0);
    assert_eq!(count(&mut session, ".win.options .mod-detail"), 0, "the first tab is the game's");
    click(&mut session, ".win.options [data-tab=mods]");
    assert_eq!(session.errors(), Vec::new());
    assert_eq!(count(&mut session, ".win.options [data-setting=cityNames]"), 0, "the game's options give way");
    let page = ".mod-detail[data-mod=sample_a]";
    assert_eq!(count(&mut session, &format!("{page} [data-setting]")), 5);

    assert_eq!(click(&mut session, &format!("{page} .check")), [set("enabled", json!(false))]);
    assert_eq!(
        click(&mut session, &format!("{page} .field[data-setting='sample_a.interval'] [data-step=up]")),
        [set("interval", json!(120.0))],
        "held to its maximum (the bound as the game gave it; the game makes an integer of it)"
    );
    assert_eq!(
        click(&mut session, &format!("{page} .field[data-setting='sample_a.interval'] [data-step=down]")),
        [set("interval", json!(119))]
    );
    assert_eq!(
        click(&mut session, &format!("{page} .field[data-setting='sample_a.volume'] [data-step=up]")),
        [set("volume", json!(0.75))]
    );
    assert_eq!(click(&mut session, &format!("{page} .sel button[data-value=\"2\"]")), [set("copies", json!(2))]);
    assert_eq!(count(&mut session, &format!("{page} .sel button.on[data-value=\"1\"]")), 1);
    // A line of text: typed into its field, then applied.
    assert_eq!(count(&mut session, &format!("{page} .mod-text + .btn")), 0, "nothing typed, nothing to apply");
    click(&mut session, &format!("{page} .mod-text"));
    type_text(&mut session, "city");
    assert_eq!(click(&mut session, &format!("{page} [data-key=apply]")), [set("prefix", json!("city"))]);
    assert_eq!(count(&mut session, &format!("{page} [data-key=apply]")), 0, "the field empties once applied");
    // Pinned by another mod: shown, not offered.
    click(&mut session, ".mod-list .mod-row[data-mod=tint]");
    assert_eq!(count(&mut session, ".mod-detail[data-mod=tint] .field.pinned"), 1);
    assert_eq!(count(&mut session, ".mod-detail[data-mod=tint] .mod-controls button"), 0);

    // The game's new value is what the tab shows next.
    click(&mut session, ".mod-list .mod-row[data-mod=sample_a]");
    state.mod_settings[0].controls[0].value = json!(false);
    session.set_state(&state);
    assert_eq!(count(&mut session, &format!("{page} .check.on")), 0);
}

/// Avenue-only. A number setting shows its value in a box beside its steppers; a click in the box gives it the
/// keyboard, and the quantity typed there is sent to the game on Enter or when the player clicks elsewhere (the
/// game reads it, holds it to the range and rounds it). Escape drops it; the box then shows the game's value again.
/// Why: stepping one by one to a far value is slow; the player can type the exact quantity.
#[test]
fn a_number_setting_takes_a_typed_quantity() {
    use serde_json::json;
    let set = |key: &str, value: &str| UiCall::ModSetSetting {
        mod_id: "sample_a".into(),
        key: key.into(),
        value: json!(value),
    };
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    let mut session = mods_tab(&state);
    let interval = ".mod-detail .field[data-setting='sample_a.interval'] .numbox";
    let volume = ".mod-detail .field[data-setting='sample_a.volume'] .numbox";
    assert_eq!(texts(&mut session, interval), ["120"]);
    assert_eq!(texts(&mut session, volume), ["0.50"]);

    assert_eq!(click(&mut session, interval), []);
    assert_eq!(count(&mut session, &format!("{interval}.on")), 1, "the box has the keyboard");
    type_text(&mut session, "45");
    assert_eq!(texts(&mut session, interval), ["45"]);
    assert_eq!(session.input(&UiInput::Key(UiKey::Enter)).1, [set("interval", "45")]);
    assert_eq!(count(&mut session, &format!("{interval}.on")), 0);
    assert_eq!(texts(&mut session, interval), ["120"], "the game's value until it answers");

    click(&mut session, volume);
    type_text(&mut session, "0.3");
    assert_eq!(click(&mut session, ".mod-detail .mod-summary"), [set("volume", "0.3")], "a click elsewhere commits");

    click(&mut session, interval);
    type_text(&mut session, "7");
    assert_eq!(click(&mut session, volume), [set("interval", "7")], "moving to the other box commits the first");
    type_text(&mut session, "1");
    assert_eq!(session.input(&UiInput::Key(UiKey::Escape)).1, []);
    assert_eq!(texts(&mut session, volume), ["0.50"]);
}

/// Avenue-only. The tick of a ticked check box sits in the middle of its box, on standard and high-density
/// screens: the lit pixels of the tick span as far left of the box's middle as right of it, and as far above as
/// below. Why: an off-centre tick reads as a rendering fault.
#[test]
fn the_tick_sits_in_the_middle_of_its_box() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    for scale in [1.0_f32, 2.0] {
        let mut session = options_open(&state, 1440, 900, scale);
        click(&mut session, ".win.options [data-tab=mods]");
        let rect = rect_of(&mut session, ".mod-detail .check.on .box");
        let layer = paint(&mut session);
        let (x0, y0) = ((rect.x * scale).floor() as u32, (rect.y * scale).floor() as u32);
        let (x1, y1) = (((rect.x + rect.width) * scale).ceil() as u32, ((rect.y + rect.height) * scale).ceil() as u32);
        // The lit tick is the lamp colour: much more red than blue. The box itself is a dark grey well.
        let lit = |x: u32, y: u32| {
            let [r, _, b, _] = pixel(&layer, x, y);
            (i32::from(r) - i32::from(b)).max(0)
        };
        let brightest = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| lit(x, y)).max().unwrap_or(0);
        assert!(brightest > 120, "scale {scale}: a tick is drawn");
        let (mut left, mut right, mut top, mut bottom) = (u32::MAX, 0, u32::MAX, 0);
        for y in y0..y1 {
            for x in x0..x1 {
                if lit(x, y) * 2 >= brightest {
                    (left, right, top, bottom) = (left.min(x), right.max(x + 1), top.min(y), bottom.max(y + 1));
                }
            }
        }
        let tick_x = f64::from(left + right) / 2.0;
        let tick_y = f64::from(top + bottom) / 2.0;
        let middle_x = f64::from((rect.x + rect.width / 2.0) * scale);
        let middle_y = f64::from((rect.y + rect.height / 2.0) * scale);
        let off = ((tick_x - middle_x).abs(), (tick_y - middle_y).abs());
        assert!(
            off.0 <= f64::from(scale) && off.1 <= f64::from(scale),
            "scale {scale}: the tick spans x {left}..{right}, y {top}..{bottom}: {off:?} px off the middle of its box {rect:?}"
        );
    }
}

/// Avenue-only. A yes/no setting another mod pins stays a check box on the Mods tab, ticked or not as the pinned
/// value is, but locked: it is not a button and no click reaches the game. Why: the player reads a check box for a
/// yes/no setting everywhere else on the tab, so a pinned one must not turn into a bare word like "false".
#[test]
fn a_pinned_yes_no_setting_is_a_locked_check_box() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    let mut session = mods_tab(&state);
    click(&mut session, ".mod-list .mod-row[data-mod=tint]");
    let pinned = ".mod-detail[data-mod=tint] .field.pinned";
    assert_eq!(count(&mut session, &format!("{pinned} .check")), 1, "a check box, not a word");
    assert_eq!(count(&mut session, &format!("{pinned} .check.on")), 0, "the pinned value is off");
    assert_eq!(count(&mut session, &format!("{pinned} .check.locked")), 1);
    assert_eq!(count(&mut session, ".mod-detail[data-mod=tint] .mod-controls button"), 0, "nothing to press");
    assert!(
        !texts(&mut session, pinned).iter().any(|text| text.contains("false")),
        "{:?}",
        texts(&mut session, pinned)
    );
    assert_eq!(click(&mut session, &format!("{pinned} .check")), []);

    state.mod_settings[1].controls[0].value = serde_json::json!(true);
    session.set_state(&state);
    assert_eq!(count(&mut session, &format!("{pinned} .check.on")), 1, "ticked once the pinned value is on");
}

/// Avenue-only. Each mod's page shows its summary under its name, as the game resolved it for the player's
/// language (`summary` arrives already translated), and a mod without one says so. Why: the summary is the one line
/// that says what a mod is for, and the mod's locale files translate it.
#[test]
fn the_options_mods_tab_shows_each_mods_summary() {
    let mut state = sample();
    state.mod_settings = mods_with_settings();
    state.mod_settings[0].name = "Salvamento".into();
    state.mod_settings[0].summary = "Salva a cidade a cada poucos meses.".into();
    let mut session = mods_tab(&state);
    assert_eq!(texts(&mut session, ".mod-detail .mod-summary"), ["Salva a cidade a cada poucos meses."]);
    assert_eq!(texts(&mut session, ".mod-detail[data-mod=sample_a] .mod-card b"), ["Salvamento"]);
    assert_eq!(texts(&mut session, ".mod-row[data-mod=sample_a] b"), ["Salvamento"]);
    click(&mut session, ".mod-list .mod-row[data-mod=tint]");
    assert_eq!(count(&mut session, ".mod-detail .mod-summary"), 0, "no summary, no line");
    assert_eq!(texts(&mut session, ".mod-detail .mod-summary-none"), ["This mod gives no description"]);
    // The English text the game falls back to for another language.
    click(&mut session, ".mod-list .mod-row[data-mod=sample_a]");
    state.mod_settings[0].name = "Autosave".into();
    state.mod_settings[0].summary = "Saves the city every few months.".into();
    session.set_state(&state);
    assert_eq!(texts(&mut session, ".mod-detail .mod-summary"), ["Saves the city every few months."]);
}

/// Avenue-only. The build menu stands centred over the build keys it opens from, on narrower screens too, as long
/// as it clears the map block; once it would not, it starts right after the map block.
#[test]
fn the_build_menu_stands_centred_over_the_build_keys() {
    for (width, height) in [(1920, 1080), (1440, 900), (1280, 1024)] {
        let mut session = console_at(&sample(), width, height);
        click(&mut session, ".key[data-key=zones]");
        let tray = session.query(".tray")[0].rect;
        let keys = session.query(".bar > .keys.build")[0].rect;
        let block = session.query(".mapblock")[0].rect;
        let offset = (tray.x + tray.width / 2.0) - (keys.x + keys.width / 2.0);
        assert!(tray.x >= block.x + block.width, "{width}: the build menu clears the map block: {tray:?}");
        let centred = (width as f32 - tray.width) / 2.0 >= block.x + block.width + 24.0;
        if centred {
            assert!(offset.abs() <= 1.0, "{width}: the menu is {offset} px off the build keys' centre");
        } else {
            assert!(offset > 0.0 && offset < 40.0, "{width}: the menu moves right only to clear the map: {offset} px");
        }
    }
}
