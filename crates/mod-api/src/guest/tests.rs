//! The guest side of `export!`, run natively against `fake_host`.

use std::cell::RefCell;

use super::fake_host;
use super::{
    DECLARE_DECIDE, DECLARE_IMMEDIATE, DECLARE_PROVIDER, DECLARE_SYSTEM, GuestSimHost, QUERY_DATE, QUERY_FUNDS, abi_v2,
    decide, declare_provider, dispatch, register,
};
use crate::command::Command;
use crate::decide::{DecisionSet, DecisionSite};
use crate::events::{
    BridgeSpanEvent, BridgeStep, BudgetRecalculatingEvent, CitySavedEvent, CliCommandEvent, ConfirmAnsweredEvent,
    DecideBytesEvent, DemandEvent, EdgeTableEvent, HeightOp, LocaleEvent, MapColour, NetworkRulesEvent, PiecePlacement,
    PuzzlePieceEvent, RegionButtonEvent, RegionConvertedEvent, Rul2Line, SlopeCell, SlopeCellsEvent, TerrainChunkEvent,
    TileCandidate, TileEdit, TileSubsetsEvent, TransportMapPaletteEvent, WeatherEvent, WeekEvent,
};
use crate::hooks::{Hook, Hooks};
use crate::host::{SimHost, SimView};
use crate::query::{Query, QueryReply};
use crate::registrar::Registrar;
use crate::rules::{Rule, RuleCommand, RuleKind};
use crate::types::{CellXZ, Date, Money};
use crate::wire::{from_bytes, to_bytes};

thread_local! {
    /// What the probe's hooks saw, in call order.
    static SEEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn seen(line: String) {
    SEEN.with(|seen| seen.borrow_mut().push(line));
}

fn take_seen() -> Vec<String> {
    SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()))
}

/// A mod that subscribes to every hook of API 1.1 up to `EdgeTable` and writes down each call.
#[derive(Default)]
struct Probe;

impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in &Hook::ALL[54..62] {
            r.subscribe(*hook);
        }
        r.immediate(Hook::WeatherChanged);
        r.immediate(Hook::WeekReady);
    }
    fn week_ready(&self, _host: &mut dyn SimHost, e: &mut WeekEvent) {
        seen(format!("week_ready {}", e.date.day_number));
    }
    fn city_saved(&self, _host: &mut dyn SimHost, e: &mut CitySavedEvent) {
        seen(format!("city_saved {}", e.ok));
    }
    fn city_ready(&self, _host: &mut dyn SimHost) {
        seen("city_ready".to_owned());
    }
    fn region_converted(&self, _host: &mut dyn SimHost, e: &mut RegionConvertedEvent) {
        seen(format!("region_converted {} {}", e.tiles, e.ok));
    }
    fn weather_changed(&self, _host: &mut dyn SimHost, e: &mut WeatherEvent) {
        seen(format!("weather_changed {} {}", e.season, e.temperature));
    }
    fn demand_updated(&self, view: &dyn SimView, e: &DemandEvent) {
        seen(format!("demand_updated {} {}", e.date.day_number, view.funds().0));
    }
    fn locale_changed(&self, _host: &mut dyn SimHost, e: &mut LocaleEvent) {
        seen(format!("locale_changed {}", e.tag));
    }
    fn edge_table(&self, _view: &dyn SimView, e: &EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
        seen(format!("edge_table {} {} {}", e.cell.x, e.cell.z, e.travel));
        (e.travel == 1).then_some([[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16]])
    }
}

fn day(day_number: u32) -> Date {
    Date { day_number, ..Date::default() }
}

/// Behaviour: a read whose query the host leaves unanswered gives the type's default and logs one line naming the
/// query; the guest goes on.
/// Why: it used to `expect` the answer, so one host bug (a view not lent to a hook) trapped the guest and the host
/// then cut the whole mod.
#[test]
fn ask_known_without_answer_logs_not_panics() {
    let date = GuestSimHost.date();
    assert_eq!(date, Date::default());
    let logs = fake_host::with(|host| std::mem::take(&mut host.logs));
    assert_eq!(logs.len(), 1, "{logs:?}");
    assert!(logs[0].contains(&format!("query {QUERY_DATE}")), "{logs:?}");

    let answered = Date { day_number: 9, day: 2, month: 3, year: 2001 };
    fake_host::with(|host| host.answer(QUERY_FUNDS, Vec::new(), to_bytes(&Money(77))));
    fake_host::with(|host| host.answer(QUERY_DATE, Vec::new(), to_bytes(&answered)));
    assert_eq!(GuestSimHost.funds(), Money(77));
    assert_eq!(GuestSimHost.date(), answered);
    assert!(fake_host::with(|host| host.logs.is_empty()), "an answered read logs nothing");
}

/// Behaviour: a guest subscribes to the API 1.1 hooks by their wire ids, and each one's event reaches its method;
/// `edge_table` answers its 4×4 table, the bare value with no `Option` tag, and nothing when it declines.
/// Why: the host calls a guest only through `mod_call(hook, event)`; a hook without a dispatch arm would never run.
#[test]
fn the_1_1_hooks_reach_their_methods() {
    register(|| Box::new(Probe));
    let subscribed = fake_host::with(|host| std::mem::take(&mut host.subscribed));
    assert_eq!(subscribed, (54..=61).collect::<Vec<u32>>());
    fake_host::with(|host| host.answer(QUERY_FUNDS, Vec::new(), to_bytes(&Money(5))));

    let mut out = Vec::new();
    let mut call = |hook: Hook, event: Vec<u8>| -> Option<Vec<u8>> {
        dispatch(hook.wire_id(), &event, &mut out).then(|| out.clone())
    };
    assert_eq!(call(Hook::WeekReady, to_bytes(&WeekEvent { date: day(7) })), None);
    assert_eq!(call(Hook::CitySaved, to_bytes(&CitySavedEvent { ok: true })), None);
    assert_eq!(call(Hook::CityReady, Vec::new()), None);
    assert_eq!(call(Hook::RegionConverted, to_bytes(&RegionConvertedEvent { tiles: 12, ok: false })), None);
    let weather = WeatherEvent { date: day(8), season: 2, temperature: 21.5, humidity: 0.5, wind: 3.0 };
    assert_eq!(call(Hook::WeatherChanged, to_bytes(&weather)), None);
    assert_eq!(call(Hook::DemandUpdated, to_bytes(&DemandEvent { date: day(9) })), None);
    assert_eq!(call(Hook::LocaleChanged, to_bytes(&LocaleEvent { tag: "pt-BR".to_owned() })), None);
    let table = call(Hook::EdgeTable, to_bytes(&EdgeTableEvent { cell: CellXZ { x: 3, z: -4 }, travel: 1 }));
    let table = table.expect("a table");
    assert_eq!(table.len(), 32, "sixteen u16, no tag");
    assert_eq!(from_bytes::<[[u16; 4]; 4]>(&table).expect("decodes")[2], [9, 10, 11, 12]);
    assert_eq!(call(Hook::EdgeTable, to_bytes(&EdgeTableEvent { cell: CellXZ { x: 0, z: 0 }, travel: 2 })), None);

    assert_eq!(
        take_seen(),
        [
            "week_ready 7",
            "city_saved true",
            "city_ready",
            "region_converted 12 false",
            "weather_changed 2 21.5",
            "demand_updated 9 5",
            "locale_changed pt-BR",
            "edge_table 3 -4 1",
            "edge_table 0 0 2",
        ]
    );
}

/// Behaviour: an id no hook has, an event that does not decode, and the native-only hook answer nothing and call
/// no method.
/// Why: a host newer than the guest may pass an id the guest does not know; it must get "no answer", not a trap.
#[test]
fn an_unknown_hook_or_a_bad_event_answers_nothing() {
    register(|| Box::new(Probe));
    let mut out = vec![1, 2, 3];
    assert!(!dispatch(u32::try_from(Hook::COUNT).expect("fits"), &[], &mut out));
    assert!(!dispatch(Hook::BudgetRecalculating.wire_id(), &[1], &mut out), "an event that does not decode");
    assert!(!dispatch(u32::MAX, &[], &mut out));
    assert!(!dispatch(Hook::EdgeTable.wire_id(), &[1, 2], &mut out));
    assert!(!dispatch(Hook::NetworkTilePair.wire_id(), &[], &mut out));
    assert!(out.is_empty(), "the answer buffer is cleared");
    assert!(take_seen().is_empty());
}

/// Behaviour: `Registrar::immediate` reaches the host as one `declare` of kind `DECLARE_IMMEDIATE` whose payload is
/// the hook's wire id.
/// Why: a mod opts a notice out of per-tick batching this way; the host keeps the set with its subscriptions.
#[test]
fn a_guest_declares_its_immediate_hooks() {
    register(|| Box::new(Probe));
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    assert_eq!(
        declared,
        [
            (DECLARE_IMMEDIATE, to_bytes(&Hook::WeatherChanged.wire_id())),
            (DECLARE_IMMEDIATE, to_bytes(&Hook::WeekReady.wire_id())),
        ]
    );
}

/// Behaviour: `SimView::text` asks the typed query `Text` and gives back the host's string; with no answer it is
/// `None`.
/// Why: a mod's toasts and panels read their words from its `locales/<tag>.toml` through this one query.
#[test]
fn text_is_asked_as_a_typed_query() {
    let argument = to_bytes(&Query::Text { key: "toast.saving".to_owned() })[1..].to_vec();
    assert_eq!(GuestSimHost.text("toast.saving"), None);
    fake_host::with(|host| {
        host.answer(38, argument, to_bytes(&QueryReply::Text(Some("Salvando a cidade".to_owned()))));
    });
    assert_eq!(GuestSimHost.text("toast.saving").as_deref(), Some("Salvando a cidade"));
    assert_eq!(GuestSimHost.text("other"), None);
    assert_eq!(fake_host::with(|host| std::mem::take(&mut host.asked)), [38, 38, 38]);
}

/// A mod that answers every hook API 1.1 adds after `EdgeTable`, decides two sites and sets rules when enabled.
#[derive(Default)]
struct Extended;

impl Hooks for Extended {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in &Hook::ALL[62..=72] {
            r.subscribe(*hook);
        }
        r.decide(&[DecisionSite::GrowthReplaceOccupied, DecisionSite::AdvicesKeptOnLoad]);
    }
    fn enabled(&self, host: &mut dyn SimHost) {
        host.command(Command::Rules(RuleCommand::Set(Rule::MaxCitySide(1024))));
        host.command(Command::Rules(RuleCommand::Set(Rule::ExemplarPatching(true))));
        host.command(Command::Rules(RuleCommand::Reset(RuleKind::ExemplarPatching)));
    }
    fn budget_recalculating(&self, _host: &mut dyn SimHost, e: &mut BudgetRecalculatingEvent) {
        seen(format!("budget_recalculating {:?}", e.department));
    }
    fn terrain_cell_diagonals(&self, _view: &dyn SimView, e: &TerrainChunkEvent) -> Option<Vec<u8>> {
        seen(format!("terrain_cell_diagonals {}", e.heights.len()));
        Some(vec![0b1010])
    }
    fn bridge_far_abutment(&self, _view: &dyn SimView, e: &BridgeSpanEvent) -> Option<u32> {
        seen(format!("bridge_far_abutment {}", e.steps.len()));
        u32::try_from(e.steps.len()).ok()
    }
    fn network_rules_loaded(&self, _host: &mut dyn SimHost, e: &mut NetworkRulesEvent) {
        seen(format!("network_rules_loaded {} {}", e.chunk, e.lines.len()));
    }
    fn adjust_tile_subsets(&self, _view: &dyn SimView, e: &TileSubsetsEvent) -> Vec<TileEdit> {
        seen(format!("adjust_tile_subsets {}", e.candidates.len()));
        vec![TileEdit { index: 0, piece_id: 9, rot_flip: 1 }]
    }
    fn network_slope_constraints(&self, _view: &dyn SimView, e: &SlopeCellsEvent) -> Vec<HeightOp> {
        seen(format!("network_slope_constraints {}", e.cells.len()));
        Vec::new()
    }
    fn puzzle_piece_placement(&self, _view: &dyn SimView, e: &PuzzlePieceEvent) -> Option<PiecePlacement> {
        seen(format!("puzzle_piece_placement {}", e.piece_id));
        Some(PiecePlacement { cell: e.cursor, rot_flip: e.rot_flip, piece_id: e.piece_id + 1 })
    }
    fn region_button_pressed(&self, _host: &mut dyn SimHost, e: &mut RegionButtonEvent) {
        seen(format!("region_button_pressed {}", e.id));
    }
    fn confirm_answered(&self, _host: &mut dyn SimHost, e: &mut ConfirmAnsweredEvent) {
        seen(format!("confirm_answered {} {}", e.id, e.yes));
    }
    fn cli_command(&self, _host: &mut dyn SimHost, e: &CliCommandEvent) -> Option<i32> {
        seen(format!("cli_command {}", e.args.join(" ")));
        Some(3)
    }
    fn decide(&self, site: DecisionSite, args: [i64; 4], current: i64) -> i64 {
        match site {
            DecisionSite::GrowthReplaceOccupied => i64::from(args[0] & args[1] != 0 && current != 0),
            _ => current,
        }
    }
    fn decide_bytes(&self, site: DecisionSite, input: &[u8]) -> Option<Vec<u8>> {
        seen(format!("decide_bytes {site:?} {}", input.len()));
        (site == DecisionSite::AdvicesKeptOnLoad).then(|| input.iter().copied().filter(|id| id % 2 == 0).collect())
    }
}

/// Behaviour: a guest subscribes to hooks 62..=72 by their wire ids and each event reaches its method; a
/// replacement answers its bare value, a gather its list, and a declined replacement nothing.
/// Why: the host calls a guest only through `mod_call(hook, event)`; a hook without a dispatch arm would never run.
#[test]
fn the_extension_hooks_reach_their_methods() {
    register(|| Box::new(Extended));
    let subscribed = fake_host::with(|host| std::mem::take(&mut host.subscribed));
    assert_eq!(subscribed, (62..=72).collect::<Vec<u32>>());

    let mut out = Vec::new();
    let mut call = |hook: Hook, event: Vec<u8>| -> Option<Vec<u8>> {
        dispatch(hook.wire_id(), &event, &mut out).then(|| out.clone())
    };
    let cell = CellXZ { x: 3, z: -4 };
    let budget = BudgetRecalculatingEvent { date: day(1), department: Some(7) };
    assert_eq!(call(Hook::BudgetRecalculating, to_bytes(&budget)), None);
    let chunk = TerrainChunkEvent { chunk_x: 1, chunk_z: 2, width: 1, height: 1, heights: vec![1.0; 4] };
    assert_eq!(call(Hook::TerrainCellDiagonals, to_bytes(&chunk)), Some(to_bytes(&vec![0b1010u8])));
    let step = BridgeStep { alt: 10.0, ground: 1.0, water: 2.0, obstructs: false };
    let span = BridgeSpanEvent { steps: vec![step; 3] };
    assert_eq!(call(Hook::BridgeFarAbutment, to_bytes(&span)), Some(to_bytes(&3u32)));
    let rules = NetworkRulesEvent { chunk: 4, last: false, lines: vec![Rul2Line { file: 0, text: "x".into() }] };
    assert_eq!(call(Hook::NetworkRulesLoaded, to_bytes(&rules)), None);
    let candidate = TileCandidate { x: 1, z: 2, network_mask: 1, rot_flip: 0, piece_id: 8 };
    let subsets = TileSubsetsEvent { candidates: vec![candidate] };
    let edits = vec![TileEdit { index: 0, piece_id: 9, rot_flip: 1 }];
    assert_eq!(call(Hook::AdjustTileSubsets, to_bytes(&subsets)), Some(to_bytes(&edits)));
    let slopes = SlopeCellsEvent { cells: vec![SlopeCell { x: 1, z: 2, network_type: 6, height: 3.0 }] };
    assert_eq!(call(Hook::NetworkSlopeConstraints, to_bytes(&slopes)), Some(to_bytes(&Vec::<HeightOp>::new())));
    let piece = PuzzlePieceEvent { piece_id: 41, cursor: cell, rot_flip: 2, neighbours: [0; 8] };
    let placed = PiecePlacement { cell, rot_flip: 2, piece_id: 42 };
    assert_eq!(call(Hook::PuzzlePiecePlacement, to_bytes(&piece)), Some(to_bytes(&placed)));
    assert_eq!(call(Hook::RegionButtonPressed, to_bytes(&RegionButtonEvent { id: "go".into() })), None);
    let answered = ConfirmAnsweredEvent { id: "go".into(), yes: true };
    assert_eq!(call(Hook::ConfirmAnswered, to_bytes(&answered)), None);
    let cli = CliCommandEvent { args: vec!["convert".into(), "--all".into()] };
    assert_eq!(call(Hook::CliCommand, to_bytes(&cli)), Some(to_bytes(&3i32)));
    let advices = DecideBytesEvent { site: DecisionSite::AdvicesKeptOnLoad.id(), input: vec![1, 2, 3, 4] };
    assert_eq!(call(Hook::Decide, to_bytes(&advices)), Some(to_bytes(&vec![2u8, 4])));
    let declined = DecideBytesEvent { site: DecisionSite::CursorType.id(), input: vec![1] };
    assert_eq!(call(Hook::Decide, to_bytes(&declined)), None);
    let unknown = DecideBytesEvent { site: 999, input: vec![1] };
    assert_eq!(call(Hook::Decide, to_bytes(&unknown)), None, "a site the guest does not know");

    assert_eq!(
        take_seen(),
        [
            "budget_recalculating Some(7)",
            "terrain_cell_diagonals 4",
            "bridge_far_abutment 3",
            "network_rules_loaded 4 1",
            "adjust_tile_subsets 1",
            "network_slope_constraints 1",
            "puzzle_piece_placement 41",
            "region_button_pressed go",
            "confirm_answered go true",
            "cli_command convert --all",
            "decide_bytes AdvicesKeptOnLoad 4",
            "decide_bytes CursorType 1",
        ]
    );
}

/// A mod that styles network 11 of the transport map: its own colour when the setting gives one, else the
/// fallback of the SDK.
struct Styler(Option<u32>);

impl Hooks for Styler {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::TransportMapPalette);
    }
    fn transport_map_palette(&self, _view: &dyn SimView, e: &TransportMapPaletteEvent) -> Vec<MapColour> {
        seen(format!("transport_map_palette {}", e.revision));
        e.networks()
            .filter(|&nt| nt == 11)
            .map(|network_type| MapColour { network_type, argb: e.colour_or_fallback(self.0) })
            .collect()
    }
}

/// Behaviour: a guest subscribes to the palette hook of API 1.2 by its wire id 73; the event reaches its method and
/// its colours come back as a list; a network the event does not list gets no colour.
/// Why: the host calls a guest only through `mod_call(hook, event)`; a hook without a dispatch arm would never run.
#[test]
fn the_palette_hook_reaches_its_method() {
    let mut base = [0xff00_0000; 14];
    base[crate::events::MAP_HIGHWAY_COLOUR] = 0x0000_0000;
    base[crate::events::MAP_ROAD_COLOUR] = 0xff11_2233;
    let event = TransportMapPaletteEvent { revision: 5, base, extra_networks: (1 << 7) | (1 << 11) };
    let mut out = Vec::new();
    let own: fn() -> Box<dyn Hooks> = || Box::new(Styler(Some(0xff00_ff00)));
    let fallback: fn() -> Box<dyn Hooks> = || Box::new(Styler(None));
    for (styler, want) in [(own, 0xff00_ff00), (fallback, 0xff11_2233)] {
        register(styler);
        let subscribed = fake_host::with(|host| std::mem::take(&mut host.subscribed));
        assert_eq!(subscribed, [73]);
        assert!(dispatch(Hook::TransportMapPalette.wire_id(), &to_bytes(&event), &mut out));
        assert_eq!(out, to_bytes(&vec![MapColour { network_type: 11, argb: want }]));
    }
    let none = TransportMapPaletteEvent { extra_networks: 1 << 7, ..event };
    assert!(dispatch(Hook::TransportMapPalette.wire_id(), &to_bytes(&none), &mut out));
    assert_eq!(out, to_bytes(&Vec::<MapColour>::new()));
    assert_eq!(take_seen(), ["transport_map_palette 5"; 3]);
}

/// A mod that listens to the receipts of its refused commands.
struct Receiver;

impl Hooks for Receiver {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CommandReceipt);
    }
    fn command_receipt(&self, _host: &mut dyn SimHost, e: &mut crate::events::CommandReceiptEvent) {
        seen(format!("command_receipt {} {} {:?} {:?}", e.system.0, e.command, e.status(), e.reason()));
    }
}

/// Behaviour: a guest subscribes to the receipt hook of API 1.3 by its wire id 74 and the event reaches its method;
/// a notice has no answer. Why: the host calls a guest only through `mod_call(hook, event)`.
#[test]
fn the_receipt_hook_reaches_its_method() {
    use crate::events::{CommandReceiptEvent, ReceiptReason};
    register(|| Box::new(Receiver));
    let subscribed = fake_host::with(|host| std::mem::take(&mut host.subscribed));
    assert_eq!(subscribed, [74]);
    let event = CommandReceiptEvent::refused(crate::types::SystemId(9), 2, ReceiptReason::NoHandler);
    let mut out = Vec::new();
    assert!(!dispatch(Hook::CommandReceipt.wire_id(), &to_bytes(&event), &mut out));
    assert!(out.is_empty());
    assert_eq!(take_seen(), ["command_receipt 9 2 Some(Refused) Some(NoHandler)"]);
}

/// Behaviour: `Registrar::decide` reaches the host as one `declare` of kind `DECLARE_DECIDE` whose payload is the
/// set of sites; the `avenue_decide` export answers through the registered instance's `decide`, and a site id the
/// guest does not know keeps the game's answer.
/// Why: the host calls the scalar export straight from a decision site, with no event and no allocation.
#[test]
fn the_decide_export_answers_through_the_registered_instance() {
    register(|| Box::new(Extended));
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    let sites = DecisionSet::EMPTY.with(DecisionSite::GrowthReplaceOccupied).with(DecisionSite::AdvicesKeptOnLoad);
    assert_eq!(declared, [(DECLARE_DECIDE, to_bytes(&sites))]);

    let replace = u32::from(DecisionSite::GrowthReplaceOccupied.id());
    assert_eq!(decide(replace, 0b001, 0b110, 0, 0, 1), 0, "no wealth in common: the occupant stays");
    assert_eq!(decide(replace, 0b011, 0b010, 0, 0, 1), 1);
    assert_eq!(decide(u32::from(DecisionSite::CursorType.id()), 0, 0, 0, 0, 7), 7);
    assert_eq!(decide(999, 1, 1, 1, 1, -5), -5, "a site the guest does not know");
}

/// Behaviour: the rule commands a guest sends cross the `command` import as `Command::Rules`, and the fake host's
/// rule set folds them like the game: the last value per kind wins and a reset drops the kind.
/// Why: a wasm mod sets its rules from `enabled` or `register`; a native test sees what the host would merge.
#[test]
fn the_fake_host_keeps_the_rules_a_guest_sends() {
    register(|| Box::new(Extended));
    let mut out = Vec::new();
    assert!(!dispatch(Hook::Enabled.wire_id(), &[], &mut out));
    let rules = fake_host::with(|host| host.rules());
    assert_eq!(rules.get(RuleKind::MaxCitySide), Some(&Rule::MaxCitySide(1024)));
    assert_eq!(rules.get(RuleKind::ExemplarPatching), None);
    assert_eq!(rules.len(), 1);
    let commands = fake_host::with(|host| host.decoded_commands());
    assert_eq!(commands.len(), 3);
    assert_eq!(commands[2], Command::Rules(RuleCommand::Reset(RuleKind::ExemplarPatching)));
}

/// Declares its decision sites in two calls.
#[derive(Default)]
struct TwoCalls;

impl Hooks for TwoCalls {
    fn register(&self, r: &mut dyn Registrar) {
        r.decide(&[DecisionSite::CursorType]);
        r.decide(&[DecisionSite::PortStageSwap]);
    }
}

/// Behaviour: `Registrar::decide` calls add up: each guest declaration carries every site declared so far, so the
/// host's last one is the whole set; the test registrar keeps the same union.
/// Why: a mod may declare sites from several places in `register`; the host keeps one set per mod, and a later
/// call that replaced an earlier one would silently stop the game asking the first sites.
#[test]
fn decision_sites_declared_in_several_calls_add_up() {
    register(|| Box::new(TwoCalls));
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    let first = DecisionSet::EMPTY.with(DecisionSite::CursorType);
    let both = first.with(DecisionSite::PortStageSwap);
    assert_eq!(declared, [(DECLARE_DECIDE, to_bytes(&first)), (DECLARE_DECIDE, to_bytes(&both))]);
    assert_eq!(crate::testing::TestRegistrar::of(&TwoCalls).decisions(), both);
}

/// A mod for the ABI v2 calls: answers the density of a cell from its x, and writes down the lots it is told about.
#[derive(Default)]
struct Inboxed;

impl Hooks for Inboxed {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::EdgeDensity);
        r.subscribe(Hook::LotDeveloped);
        r.subscribe(Hook::LotDemolished);
    }
    fn edge_density(&self, _view: &dyn SimView, e: &crate::events::EdgeDensityEvent) -> Option<f32> {
        (e.cell.x > 0).then(|| f32::from(u8::try_from(e.cell.x).unwrap_or(0)) / 2.0)
    }
    fn lot_developed(&self, _host: &mut dyn SimHost, e: &mut crate::world_events::LotEvent) {
        seen(format!("developed {}", e.lot.raw()));
    }
    fn lot_demolished(&self, _host: &mut dyn SimHost, e: &mut crate::world_events::LotEvent) {
        seen(format!("demolished {}", e.lot.raw()));
    }
}

fn density(x: i32) -> Vec<u8> {
    use crate::types::Edge;
    to_bytes(&crate::events::EdgeDensityEvent {
        cell: CellXZ { x, z: 0 },
        from: Edge::West,
        to: Edge::East,
        travel: 0,
        both: false,
    })
}

fn lot(id: u64) -> crate::world_events::LotEvent {
    crate::world_events::LotEvent {
        lot: crate::types::ObjRef::from_raw(id),
        rect: crate::types::CellRect::default(),
        zone: crate::ZoneKind::None,
        lot_config: crate::types::LotConfigId(0),
    }
}

/// Behaviour: a v2 guest says revision 2 with batched notices, and its inbox has the agreed capacity at a fixed
/// address. Why: the host reads both once after `mod_register` and writes every later event there.
#[test]
fn a_v2_guest_answers_its_revision_and_inbox() {
    use crate::abi::{ABI_V2, INBOX_BYTES, batches_notices, revision, unpack};
    assert_eq!(revision(abi_v2::abi()), ABI_V2);
    assert!(batches_notices(abi_v2::abi()));
    let (pointer, capacity) = unpack(abi_v2::inbox());
    assert_eq!(capacity, INBOX_BYTES);
    assert_eq!(pointer, abi_v2::inbox_address());
    assert_eq!(abi_v2::inbox(), abi_v2::inbox(), "the inbox does not move");
}

/// Behaviour: `call2` runs the hook on the event the host wrote into the inbox and leaves the bare answer in the
/// outbox, packed with its length; a declined replacement answers 0. The outbox is reused: after the first answer,
/// later ones land in the same buffer. Why: one crossing and no guest allocation per call is the point of v2.
#[test]
fn call2_answers_from_the_inbox_into_a_reused_outbox() {
    register(|| Box::new(Inboxed));
    let event = density(3);
    abi_v2::write_inbox(&event);
    let packed = abi_v2::call2(Hook::EdgeDensity.wire_id(), u32::try_from(event.len()).expect("fits"));
    assert_eq!(crate::abi::unpack(packed).1, 4, "a bare f32");
    assert_eq!(abi_v2::outbox(), to_bytes(&1.5f32));
    let buffer = abi_v2::outbox_buffer();
    for x in 1..10 {
        abi_v2::write_inbox(&density(x));
        assert_ne!(abi_v2::call2(Hook::EdgeDensity.wire_id(), u32::try_from(event.len()).expect("fits")), 0);
        assert_eq!(abi_v2::outbox_buffer(), buffer, "the same buffer");
    }
    abi_v2::write_inbox(&density(0));
    assert_eq!(abi_v2::call2(Hook::EdgeDensity.wire_id(), u32::try_from(event.len()).expect("fits")), 0);
    assert!(abi_v2::outbox().is_empty());
    assert_eq!(abi_v2::call2(Hook::EdgeDensity.wire_id(), 3), 0, "a cut event does not decode");
}

/// Behaviour: `call2(BATCH_HOOK, length)` delivers every record of a batch to its notice method in order and answers
/// 0; a batch with a hook that is never batched stops there and logs why, after the records before it ran.
/// Why: the host gathers a tick's notices into one crossing only for a guest that says it takes batches.
#[test]
fn call2_delivers_a_batch_of_notices_in_order() {
    use crate::abi::{BATCH_HOOK, push_batch};
    register(|| Box::new(Inboxed));
    let mut batch = Vec::new();
    push_batch(&mut batch, Hook::LotDeveloped, &[lot(1), lot(2)]);
    push_batch(&mut batch, Hook::LotDemolished, &[lot(3)]);
    abi_v2::write_inbox(&batch);
    assert_eq!(abi_v2::call2(BATCH_HOOK, u32::try_from(batch.len()).expect("fits")), 0);
    assert_eq!(take_seen(), ["developed 1", "developed 2", "demolished 3"]);

    let mut bad = Vec::new();
    push_batch(&mut bad, Hook::LotDeveloped, &[lot(4)]);
    push_batch(&mut bad, Hook::Month, &[crate::events::MonthEvent { date: day(1) }]);
    abi_v2::write_inbox(&bad);
    assert_eq!(abi_v2::call2(BATCH_HOOK, u32::try_from(bad.len()).expect("fits")), 0);
    assert_eq!(take_seen(), ["developed 4"]);
    let logs = fake_host::with(|host| std::mem::take(&mut host.logs));
    assert_eq!(logs, [format!("hook {} is never batched", Hook::Month.wire_id())]);
}

/// Behaviour: a provider declaration reaches the host as one `declare` of kind 6 (`DECLARE_PROVIDER`) whose payload is
/// the encoded `ProviderDecl`.
/// Why: the loader checks the module's own declaration against the manifest's `[[providers]]` before activation; a
/// name alone never claims a slot.
#[test]
fn a_guest_declares_its_provider() {
    use crate::provider::schema::ProviderDecl;
    let decl = ProviderDecl {
        slot: "traffic.routes".to_owned(),
        major: 1,
        contract: 1,
        workspace_bytes: 4 << 20,
        columns: 0b1111,
    };
    fake_host::with(|host| host.declared.clear());
    declare_provider(&decl);
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    assert_eq!(DECLARE_PROVIDER, 6);
    assert_eq!(declared, [(DECLARE_PROVIDER, to_bytes(&decl))]);
}

/// Behaviour: the provider hook never reaches `Hooks`: until the SDK's driver lands it answers nothing, and the
/// answer buffer is cleared.
#[test]
fn provider_hooks_do_not_reach_hooks() {
    register(|| Box::new(Probe));
    let _ = take_seen();
    let mut out = vec![1, 2, 3];
    assert!(!dispatch(Hook::Provider.wire_id(), &[0; 68], &mut out));
    assert!(out.is_empty() && take_seen().is_empty(), "the answer buffer is cleared");
}

/// A pricer and dashboard: adds 5 minutes to edge 400 and records each committed route.
struct RouteMod;

impl Hooks for RouteMod {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::RouteCostTransform);
        r.subscribe(Hook::RouteCommitted);
    }
    fn route_cost_transform(
        &self,
        _view: &dyn SimView,
        e: &crate::events::RouteCostTransformEvent,
    ) -> Vec<crate::events::CostDelta> {
        seen(format!("route_cost_transform {} {} {}", e.city, e.graph, e.inputs));
        vec![crate::events::CostDelta { edge: 400, delta_ms: 300_000 }]
    }
    fn route_committed(&self, _host: &mut dyn SimHost, e: &mut crate::events::RouteCommittedEvent) {
        seen(format!("route_committed {} {} {}", e.request, e.edges, e.cost_ms));
    }
}

/// Behaviour: a guest subscribes to the two route hooks of 1.3 by their wire ids 77 and 76; the transform's list comes
/// back as its answer and the committed route reaches its method.
/// Why: the host calls a guest only through `mod_call(hook, event)`; a hook without a dispatch arm would never run.
#[test]
fn the_route_hooks_reach_their_methods() {
    register(|| Box::new(RouteMod));
    let subscribed = fake_host::with(|host| std::mem::take(&mut host.subscribed));
    assert_eq!(subscribed, [77, 76]);
    let _ = take_seen();
    let mut out = Vec::new();
    let transform = crate::events::RouteCostTransformEvent { city: 1, graph: 2, inputs: 3 };
    assert!(dispatch(Hook::RouteCostTransform.wire_id(), &to_bytes(&transform), &mut out));
    assert_eq!(out, to_bytes(&vec![crate::events::CostDelta { edge: 400, delta_ms: 300_000 }]));
    let committed = crate::events::RouteCommittedEvent {
        city: 1,
        sequence: 2,
        request: 3,
        system: crate::types::SystemId(4),
        edges: 5,
        cost_ms: 6,
        transfers: 0,
    };
    dispatch(Hook::RouteCommitted.wire_id(), &to_bytes(&committed), &mut out);
    assert_eq!(take_seen(), ["route_cost_transform 1 2 3", "route_committed 3 5 6"]);
}

/// Behaviour: an interface handler reaches the host as one `declare` of kind 8 (`DECLARE_INTERFACE_HANDLER`) whose
/// payload is the interface's name then its major, `(String, u16)` on the wire.
/// Why: the host delivers a mod's interface messages only for the interfaces it opted in to this way.
#[test]
fn a_guest_declares_its_interface_handler() {
    fake_host::with(|host| host.declared.clear());
    super::GuestRegistrar::default().interface_handler("transit.fares", 1);
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    assert_eq!(super::DECLARE_INTERFACE_HANDLER, 8);
    let golden = [13, 0, 0, 0, b't', b'r', b'a', b'n', b's', b'i', b't', b'.', b'f', b'a', b'r', b'e', b's', 1, 0];
    assert_eq!(declared, [(8, golden.to_vec())]);
}

/// Behaviour: the replacement a provider module implements is registered by the SDK when the mod did not register it:
/// a mod whose `register` declares no system gets one `declare` of kind `DECLARE_SYSTEM` naming the given system and
/// slot, and a mod that registered a system replacing that slot by hand keeps only its own (the hand registration
/// wins, nothing is declared twice). Why: the host takes a provider declaration only after a system of the same
/// module replacing its slot, and `export!(Mod, economy = Model)` must boot a guest that only implements the model.
#[test]
fn the_sdk_registers_a_providers_replacement_once() {
    use crate::registrar::SystemSpec;
    #[derive(Default)]
    struct Bare;
    impl Hooks for Bare {
        fn register(&self, _r: &mut dyn Registrar) {}
    }
    #[derive(Default)]
    struct ByHand;
    impl Hooks for ByHand {
        fn register(&self, r: &mut dyn Registrar) {
            r.system(SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
        }
    }
    let system = |name: &str, replaces: &str| {
        let mut out = to_bytes(&name.to_owned());
        out.extend(to_bytes(&replaces.to_owned()));
        (DECLARE_SYSTEM, out)
    };
    fake_host::with(|host| host.declared.clear());
    register(|| Box::new(Bare));
    crate::provider::guest::claim_slot("flat_demand", "economy.demand@1");
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    assert_eq!(declared, [system("flat_demand", "economy.demand@1")]);

    register(|| Box::new(ByHand));
    crate::provider::guest::claim_slot("time_min", "traffic.routes@1");
    let declared = fake_host::with(|host| std::mem::take(&mut host.declared));
    assert_eq!(declared, [system("router", "traffic.routes@1")], "the mod's own registration wins");
}
