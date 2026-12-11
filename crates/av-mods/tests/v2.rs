//! The wider host: the gather hooks, the new hooks' capabilities, the command groups with their
//! capabilities and quotas, and the typed queries.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use av_mods::{
    ChoiceStore, Choices, GATHER_ITEMS, Linked, LoadOptions, ModError, ModId, ModPaths, ModStatus, Mods, Order,
    RunState, SERVED, Timing, UiInput, WorldView, quota_per_frame, run_inline,
};
use avenue_mod_api::SimGrid;
use avenue_mod_api::command::{MAX_BATCH_DEPTH, MAX_BATCH_OPS};
use avenue_mod_api::{
    API, AudioCommand, CellRect, CellXZ, CheatCommand, Command, Date, EconomyCommand, EnvCommand, ExportCommand, Flow,
    GridData, GridMap, GridOverlay, Hook, Hooks, LotCommand, Money, MonthEvent, NativeMod, ObjRef, OccupantKinds,
    OverlayCommand, PanelSpec, PropertyEdit, Query, QueryEvent, QueryLine, QueryReply, QueryTarget, Registrar,
    ResourceCommand, SimHost, SimView, SoundScope, StorageCommand, TabSpec, TerrainCommand, ToolCommand, UiCommand,
    UiWidget, ZoneType,
};

/// What the test mods send on their next `Month` and in `PluginsLoaded`, and what they last read.
static SCRIPT: Mutex<Vec<Command>> = Mutex::new(Vec::new());
static ASKED: Mutex<Vec<Query>> = Mutex::new(Vec::new());
static REPLIES: Mutex<Vec<QueryReply>> = Mutex::new(Vec::new());
/// The tests that use the statics above take turns.
static TURN: Mutex<()> = Mutex::new(());

fn lock<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Scripted;

impl Hooks for Scripted {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::PluginsLoaded);
        r.subscribe(Hook::UiAction);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        for command in lock(&SCRIPT).drain(..) {
            host.command(command);
        }
        let replies: Vec<QueryReply> = lock(&ASKED).iter().map(|q| host.query(q)).collect();
        *lock(&REPLIES) = replies;
    }
    fn plugins_loaded(&self, host: &mut dyn SimHost) {
        for command in lock(&SCRIPT).drain(..) {
            host.command(command);
        }
    }
}

/// A mod whose gather answers are `N` lines naming it, and which cancels a growth candidate.
struct Lines<const N: usize, const TAG: u8>;

impl<const N: usize, const TAG: u8> Hooks for Lines<N, TAG> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::QueryLines);
    }
    fn query_lines(&self, view: &dyn SimView, _e: &QueryEvent) -> Vec<QueryLine> {
        let line = |n: usize| QueryLine {
            section: char::from(TAG).to_string(),
            label: n.to_string(),
            value: view.funds().0.to_string(),
        };
        (0..N).map(line).collect()
    }
}

struct Grower;

impl Hooks for Grower {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::GrowthCandidate);
        r.subscribe(Hook::ResourceOverride);
    }
    fn growth_candidate(&self, _host: &mut dyn SimHost, e: &mut avenue_mod_api::GrowthCandidateEvent) -> Flow {
        if e.occupied_wealth_mask > 1 { Flow::Cancel } else { Flow::Continue }
    }
    fn resource_override(&self, _view: &dyn SimView, e: &avenue_mod_api::ResourceEvent) -> Option<Vec<u8>> {
        (e.tgi.instance_id == 1).then(|| vec![1])
    }
}

fn scripted() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Scripted) } }
}
fn two_lines() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Lines::<2, b'a'>) } }
}
fn one_line() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Lines::<1, b'b'>) } }
}
fn flood() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Lines::<{ GATHER_ITEMS + 5 }, b'f'>) } }
}
fn grower() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Grower) } }
}

const ALL_CAPABILITIES: &str = "\"funds\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"audio\", \"ui\", \"input\", \"cheats\", \"world-write\", \"resources\", \"export\"";

fn manifest(id: &str, capabilities: &str, after: &str) -> &'static str {
    let load = if after.is_empty() { String::new() } else { format!("[load]\nafter = [\"{after}\"]\n") };
    Box::leak(
        format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"{API}\"\nkind = \"native\"\ncapabilities = [{capabilities}]\n{load}[native]\nbuild = \"test\"\n"
        )
        .into_boxed_str(),
    )
}

#[derive(Default)]
struct World {
    handed: Mutex<Vec<(String, Command)>>,
}

impl World {
    fn handed(&self) -> Vec<Command> {
        self.handed.lock().expect("not poisoned").iter().map(|(_, command)| command.clone()).collect()
    }
}

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(1_000)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (4, 4)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
    fn grid(&self, map: GridMap, rect: CellRect) -> Option<GridData> {
        let width = u32::try_from(rect.x1 - rect.x0 + 1).ok()?;
        (map == GridMap::Power)
            .then(|| GridData::new(width, 1, 0, avenue_mod_api::GridValueKind::U8, vec![7; 4]))
            .flatten()
    }
    fn query(&self, q: &Query) -> QueryReply {
        match q {
            Query::SeaLevel => QueryReply::SeaLevel(250.0),
            Query::LotsInRect { .. } => {
                QueryReply::Objects(vec![ObjRef::from_raw(0); avenue_mod_api::query::MAX_ITEMS + 1])
            }
            _ => QueryReply::Unsupported,
        }
    }
    fn placed_objects(&self, owner: &str, request: u32) -> QueryReply {
        QueryReply::Objects(vec![ObjRef::from_raw(u64::from(request) + owner.len() as u64)])
    }
    fn apply_command(&self, owner: &str, command: &Command) -> Result<(), String> {
        self.handed.lock().expect("not poisoned").push((owner.to_owned(), command.clone()));
        Ok(())
    }
}

fn start(dir: &Path, linked: Vec<Linked>, ids: &[&str], timing: Timing) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for id in ids {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions { paths: Some(paths), linked, build: "test".to_owned(), timing, spawn: run_inline() })
}

fn query_event() -> QueryEvent {
    QueryEvent { target: QueryTarget::Lot { id: ObjRef::from_raw(1) }, tooltip: false }
}

fn log_of(mods: &Mods, id: &str) -> String {
    mods.log_lines(id).join("\n")
}

#[test]
fn gather_joins_every_answer_in_load_order() {
    assert_eq!(SERVED, API);
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: manifest("old", "\"ui\"", "new"), entry: one_line },
        Linked { locales: &[], manifest: manifest("new", "\"ui\"", ""), entry: two_lines },
    ];
    let mut mods = start(dir.path(), linked, &["old", "new"], Timing::Deterministic);
    let lines = mods.query_lines(&World::default(), &query_event(), &mut Vec::new());
    let got: Vec<(&str, &str, &str)> =
        lines.iter().map(|l| (l.section.as_str(), l.label.as_str(), l.value.as_str())).collect();
    assert_eq!(got, [("a", "0", "1000"), ("a", "1", "1000"), ("b", "0", "1000")]);
}

#[test]
fn one_mod_cannot_flood_a_gather() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: manifest("flood", "\"ui\"", ""), entry: flood }];
    let mut mods = start(dir.path(), linked, &["flood"], Timing::Deterministic);
    assert_eq!(mods.query_lines(&World::default(), &query_event(), &mut Vec::new()).len(), GATHER_ITEMS);
    assert!(log_of(&mods, "flood").contains("over the cap"));
}

#[test]
fn the_new_hooks_need_their_capabilities() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: manifest("bare", "", ""), entry: grower }];
    let mods = start(dir.path(), linked, &["bare"], Timing::Deterministic);
    assert!(!mods.wants(Hook::GrowthCandidate) && !mods.wants(Hook::ResourceOverride));
    let problems: Vec<String> =
        mods.problems().iter().filter(|p| matches!(p, ModError::Declaration { .. })).map(ToString::to_string).collect();
    assert!(problems.iter().any(|p| p.contains("growth_candidate") && p.contains("sim-write")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("resource_override") && p.contains("resources")), "{problems:?}");
}

#[test]
fn the_new_cancellable_and_replacement_sites_ask_their_subscribers() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked =
        vec![Linked { locales: &[], manifest: manifest("g", "\"sim-write\", \"resources\"", ""), entry: grower }];
    let mut mods = start(dir.path(), linked, &["g"], Timing::Deterministic);
    let world = World::default();
    let mut event = avenue_mod_api::GrowthCandidateEvent {
        tract: CellRect::default(),
        lot: None,
        occupied_wealth_mask: 3,
        current_stage: 1,
        candidate: avenue_mod_api::Candidate {
            building: avenue_mod_api::Tgi::default(),
            lot_config: avenue_mod_api::LotConfigId(1),
            wealth: 1,
            stage: 1,
            styles: Vec::new(),
            wall_to_wall: false,
        },
    };
    assert_eq!(mods.growth_candidate(&world, &mut event, &mut Vec::new()), Flow::Cancel);
    event.occupied_wealth_mask = 0;
    assert_eq!(mods.growth_candidate(&world, &mut event, &mut Vec::new()), Flow::Continue);
    let mut resource =
        avenue_mod_api::ResourceEvent { tgi: avenue_mod_api::Tgi { type_id: 0, group_id: 0, instance_id: 1 } };
    assert_eq!(mods.resource_override(&world, &resource, &mut Vec::new()), Some(vec![1]));
    resource.tgi.instance_id = 2;
    assert_eq!(mods.resource_override(&world, &resource, &mut Vec::new()), None);
}

/// One mod with `capabilities`, loaded, that sends `commands` on a month. The orders it owes the game are kept in
/// `out` and handed to the world as the site does.
struct Run {
    mods: Mods,
    world: World,
    out: Vec<Order>,
    dir: tempfile::TempDir,
    _turn: MutexGuard<'static, ()>,
}

impl Run {
    fn new(capabilities: &str, timing: Timing) -> Run {
        let turn = lock(&TURN);
        lock(&SCRIPT).clear();
        lock(&ASKED).clear();
        let dir = tempfile::tempdir().expect("a temp folder");
        let linked = vec![Linked { locales: &[], manifest: manifest("s", capabilities, ""), entry: scripted }];
        let mods = start(dir.path(), linked, &["s"], timing);
        Run { mods, world: World::default(), out: Vec::new(), dir, _turn: turn }
    }

    fn send(&mut self, commands: Vec<Command>) {
        *lock(&SCRIPT) = commands;
        let mut event = MonthEvent { date: Date::default() };
        let before = self.out.len();
        self.mods.month(&self.world, &mut event, &mut self.out);
        self.hand_over(before);
        assert!(self.mods.rows().iter().any(|r| r.status == ModStatus::Loaded(RunState::Running)));
    }

    /// Hands the orders queued since `from` to the world, in order, as the game's site does after a call.
    fn hand_over(&self, from: usize) {
        for order in &self.out[from..] {
            self.world.apply_command(&order.owner, &order.command).expect("the world takes it");
        }
    }

    /// The commands of the orders queued so far.
    fn owed(&self) -> Vec<Command> {
        self.out.iter().map(|order| order.command.clone()).collect()
    }

    fn log(&self) -> String {
        log_of(&self.mods, "s")
    }
}

/// One command of each group that reaches the world.
fn world_commands() -> Vec<Command> {
    let rect = CellRect { x0: 0, z0: 0, x1: 1, z1: 1 };
    vec![
        Command::Lots(LotCommand::Bulldoze { rect, kinds: OccupantKinds::ALL }),
        Command::Terrain(TerrainCommand::Flatten { rect, height: 260.0 }),
        Command::Economy(EconomyCommand::IssueBond { amount: Money(100) }),
        Command::Env(EnvCommand::SetPaused(true)),
        Command::Tool(ToolCommand::Disarm),
        Command::Cheat(CheatCommand::Execute { line: "fund".into() }),
        Command::Region(avenue_mod_api::RegionCommand::RefreshThumbnail),
        Command::Resources(ResourceCommand::RegisterQueryToken { token: "t".into() }),
    ]
}

#[test]
fn every_group_is_dropped_without_its_capability() {
    let mut run = Run::new("", Timing::Play);
    let mut commands = world_commands();
    commands.extend([
        Command::Overlay(OverlayCommand::ClearGridOverlays),
        Command::Audio(AudioCommand::SuppressSounds { ids: vec![1], scope: SoundScope::Everywhere }),
        Command::Ui(UiCommand::ClearWidgets { panel_id: "p".into(), tab_id: "t".into() }),
        Command::Export(ExportCommand::WriteFile { name: "a.txt".into(), bytes: vec![1] }),
        Command::Batch(vec![Command::Economy(EconomyCommand::Deposit(Money(1)))]),
    ]);
    let count = commands.len();
    run.send(commands);
    assert!(run.world.handed().is_empty() && run.out.is_empty());
    assert!(!run.mods.is_sound_suppressed(1, SoundScope::Zoning));
    assert!(!run.dir.path().join("ModData").exists());
    assert_eq!(run.log().matches("was dropped").count(), count, "{}", run.log());
}

#[test]
fn terrain_edits_need_world_write_beside_the_ground_shape_capability() {
    let mut run = Run::new("\"terrain\"", Timing::Play);
    run.send(vec![Command::Terrain(TerrainCommand::Flatten { rect: CellRect::default(), height: 1.0 })]);
    assert!(run.world.handed().is_empty());
    assert!(run.log().contains("world-write"), "{}", run.log());
}

#[test]
fn allowed_commands_reach_the_world_in_order() {
    let mut run = Run::new(ALL_CAPABILITIES, Timing::Play);
    run.send(world_commands());
    assert_eq!(run.world.handed(), world_commands(), "{}", run.log());
}

#[test]
fn a_deterministic_run_ignores_the_live_only_groups() {
    let mut run = Run::new(ALL_CAPABILITIES, Timing::Deterministic);
    run.send(vec![
        Command::Env(EnvCommand::SetSimSpeed(3)),
        Command::Region(avenue_mod_api::RegionCommand::OpenCity { tile: [0, 0] }),
        Command::Export(ExportCommand::WriteFile { name: "a.txt".into(), bytes: vec![1] }),
    ]);
    assert!(run.world.handed().is_empty());
    assert!(!run.dir.path().join("ModData").exists());
}

#[test]
fn bad_values_and_cells_outside_the_city_are_dropped() {
    let mut run = Run::new(ALL_CAPABILITIES, Timing::Play);
    let outside = CellRect { x0: 0, z0: 0, x1: 4, z1: 0 };
    run.send(vec![
        Command::Lots(LotCommand::Bulldoze { rect: outside, kinds: OccupantKinds::ALL }),
        Command::Env(EnvCommand::SetSimSpeed(9)),
        Command::Cheat(CheatCommand::Execute { line: "a\nb".into() }),
        Command::Export(ExportCommand::WriteFile { name: "../escape".into(), bytes: vec![1] }),
    ]);
    assert!(run.world.handed().is_empty());
    assert!(!run.dir.path().join("escape").exists());
    assert_eq!(run.log().matches("was dropped").count(), 4, "{}", run.log());
}

#[test]
fn the_economy_group_is_clamped_before_it_reaches_the_game() {
    let mut run = Run::new("\"sim-write\"", Timing::Deterministic);
    run.send(vec![
        Command::Economy(EconomyCommand::SetTaxRate { zone: 0, wealth: 1, rate: 99.0 }),
        Command::Economy(EconomyCommand::SetFunding { department: 2, pct: 500 }),
        Command::Economy(EconomyCommand::SetOrdinance { id: 3, enabled: true }),
    ]);
    assert_eq!(
        run.owed(),
        [
            Command::Economy(EconomyCommand::SetTaxRate { zone: 0, wealth: 1, rate: 20.0 }),
            Command::Economy(EconomyCommand::SetFunding { department: 2, pct: 120 }),
            Command::Economy(EconomyCommand::SetOrdinance { id: 3, enabled: true }),
        ]
    );
}

#[test]
fn a_batch_applies_in_order_within_its_caps() {
    let mut run = Run::new("\"funds\"", Timing::Deterministic);
    let nested = |depth| {
        (0..depth).fold(Command::Economy(EconomyCommand::Deposit(Money(9))), |inner, _| Command::Batch(vec![inner]))
    };
    run.send(vec![
        Command::Batch(vec![
            Command::Economy(EconomyCommand::Deposit(Money(1))),
            Command::Batch(vec![Command::Economy(EconomyCommand::Deposit(Money(2)))]),
        ]),
        nested(MAX_BATCH_DEPTH + 1),
    ]);
    assert_eq!(
        run.owed(),
        [Command::Economy(EconomyCommand::Deposit(Money(1))), Command::Economy(EconomyCommand::Deposit(Money(2)))]
    );
    assert!(run.log().contains("nested deeper"));

    drop(run);
    // A group with no quota, so only the batch caps count.
    let mut run = Run::new("\"persistence\"", Timing::Play);
    let save = || Command::Storage(StorageCommand::RequestAutoSave);
    run.send(vec![Command::Batch(vec![save(); MAX_BATCH_OPS]), Command::Batch(vec![save()])]);
    assert_eq!(run.out.len(), MAX_BATCH_OPS, "the total is per call, across batches");
    assert!(run.log().contains("batched commands"));
}

#[test]
fn a_quota_drops_the_excess_once_per_frame_and_resets_with_the_step() {
    let mut run = Run::new("\"cheats\"", Timing::Deterministic);
    let cheat = || Command::Cheat(CheatCommand::Execute { line: "x".into() });
    let quota = quota_per_frame(&cheat()).expect("counted") as usize;
    assert_eq!(
        quota_per_frame(&Command::Camera(avenue_mod_api::CameraCommand::SetMode(avenue_mod_api::CameraMode::Free))),
        None,
        "a group with no quota"
    );
    run.send(vec![cheat(); quota + 10]);
    run.send(vec![cheat()]);
    assert_eq!(run.world.handed().len(), quota, "the same step is the same frame");
    assert_eq!(run.log().matches("in one frame").count(), 1);
    let mut tick = avenue_mod_api::TickEvent { date: Date::default(), speed: 1 };
    let before = run.out.len();
    run.mods.tick(&run.world, &mut tick, 1000.0, &mut run.out);
    run.hand_over(before);
    run.send(vec![cheat()]);
    assert_eq!(run.world.handed().len(), quota + 1);
}

#[test]
fn an_exemplar_is_patched_only_while_the_plugins_load() {
    let patch = || {
        Command::Resources(ResourceCommand::PatchExemplar {
            target: avenue_mod_api::Tgi::default(),
            edits: vec![PropertyEdit { property: 1, value: None }],
        })
    };
    let mut run = Run::new("\"resources\"", Timing::Deterministic);
    run.send(vec![patch()]);
    assert!(run.world.handed().is_empty());
    assert!(run.log().contains("while the plugins load"));
    *lock(&SCRIPT) = vec![patch()];
    let before = run.out.len();
    run.mods.notify_plugins_loaded(&run.world, &mut run.out);
    run.hand_over(before);
    assert_eq!(run.world.handed(), [patch()]);
}

#[test]
fn overlays_and_silenced_sounds_are_kept_by_the_host_until_the_mod_or_city_goes() {
    let mut run = Run::new("\"terrain\", \"audio\"", Timing::Deterministic);
    let overlay = GridOverlay {
        origin: CellXZ::default(),
        width: 1,
        height: 1,
        cell_span: 1,
        values: vec![0],
        palette: vec![[255; 4]],
        opacity: 128,
        order: 0,
    };
    let set = |id| Command::Overlay(OverlayCommand::SetGridOverlay { id, overlay: Box::new(overlay.clone()) });
    let mut commands: Vec<Command> = (0..17).map(set).collect();
    commands
        .push(Command::Audio(AudioCommand::SuppressSounds { ids: vec![7], scope: SoundScope::NetworkConstruction }));
    run.send(commands);
    assert_eq!(run.mods.grid_overlays().count(), 16, "{}", run.log());
    assert!(run.mods.is_sound_suppressed(7, SoundScope::NetworkConstruction));
    assert!(!run.mods.is_sound_suppressed(7, SoundScope::Zoning));
    let before = run.mods.grid_overlay_revision();
    run.mods.city_closed();
    assert_eq!(run.mods.grid_overlays().count(), 0);
    assert!(run.mods.grid_overlay_revision() > before);
}

#[test]
fn an_export_lands_in_the_mods_own_folder() {
    let mut run = Run::new("\"export\"", Timing::Play);
    run.send(vec![Command::Export(ExportCommand::WriteFile { name: "census.csv".into(), bytes: b"a,b".to_vec() })]);
    let file = run.dir.path().join("ModData/s/exports/census.csv");
    assert_eq!(std::fs::read(file).expect("written"), b"a,b", "{}", run.log());
}

#[test]
fn extra_widgets_are_kept_with_their_panel_and_report_what_the_player_does() {
    let mut run = Run::new("\"ui\"", Timing::Deterministic);
    let panel = PanelSpec {
        id: "p".into(),
        title: "P".into(),
        tabs: vec![TabSpec { id: "t".into(), title: "T".into(), widgets: Vec::new() }],
        width: 100,
        height: 100,
        open: true,
    };
    let choice =
        UiWidget::Choice { id: "c".into(), label: "C".into(), options: vec!["a".into(), "b".into()], selected: 0 };
    let set = |tab: &str| {
        Command::Ui(UiCommand::SetWidgets { panel_id: "p".into(), tab_id: tab.into(), widgets: vec![choice.clone()] })
    };
    run.send(vec![Command::Ui(UiCommand::RegisterPanel(panel)), set("t"), set("missing")]);
    assert_eq!(run.mods.ui_state().extra_widgets().len(), 1);
    assert!(run.log().contains("no tab missing"), "{}", run.log());

    let owner = ModId::new("s").expect("valid");
    let pick = |index| UiInput::ChoicePicked { panel: "p".into(), widget: "c".into(), index };
    assert!(run.mods.ui_input(&run.world, &owner, &pick(1), &mut run.out));
    assert!(!run.mods.ui_input(&run.world, &owner, &pick(2), &mut run.out), "no such option");
    let held = &run.mods.ui_state().extra_widgets()[0].spec.widgets[0];
    assert!(matches!(held, UiWidget::Choice { selected: 1, .. }));
}

#[test]
fn queries_are_gated_capped_and_fall_back_to_the_old_maps() {
    let mut run = Run::new("\"sim-read\"", Timing::Deterministic);
    *lock(&ASKED) = vec![
        Query::SeaLevel,
        Query::Clock,
        Query::LotsInRect { rect: CellRect::default() },
        Query::Grid { kind: SimGrid::Power },
        Query::Grid { kind: SimGrid::Moisture },
        Query::PlacedObjects { request: 4 },
    ];
    run.send(Vec::new());
    let grid = GridData::new(4, 1, 0, avenue_mod_api::GridValueKind::U8, vec![7; 4]);
    assert_eq!(
        *lock(&REPLIES),
        [
            QueryReply::SeaLevel(250.0),
            QueryReply::Unsupported,
            QueryReply::TooLarge,
            QueryReply::Grid(grid),
            QueryReply::Unsupported,
            QueryReply::Objects(vec![ObjRef::from_raw(5)]),
        ]
    );
    drop(run);

    let mut run = Run::new("", Timing::Deterministic);
    *lock(&ASKED) = vec![Query::SeaLevel];
    run.send(Vec::new());
    assert_eq!(*lock(&REPLIES), [QueryReply::Denied]);
}

#[test]
fn declarative_tables_are_listed_for_the_running_mods() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let text = manifest("net", "\"networks\", \"resources\", \"ui\"", "")
        .replace("[native]", "[resources]\npatches = true\n[network_policy]\ndiagonal_streets = true\n[native]");
    let linked = vec![Linked { locales: &[], manifest: text.leak(), entry: two_lines }];
    let mods = start(dir.path(), linked, &["net"], Timing::Deterministic);
    assert!(mods.network_policies().all(|(id, p)| id.as_str() == "net" && p.diagonal_streets));
    assert_eq!(mods.network_policies().count(), 1);
    assert_eq!(mods.resource_patch_mods().map(ModId::as_str).collect::<Vec<_>>(), ["net"]);
}

/// A mod with one setting declared only in its manifest.
fn levelled(dir: &Path) -> Mods {
    let text = format!(
        "{}[settings.level]\nkind = \"int\"\ndefault = 5\nmin = 0\nmax = 10\nlabel = \"Level\"\n",
        manifest("rev", ALL_CAPABILITIES, "")
    );
    let linked = vec![Linked { locales: &[], manifest: text.leak(), entry: scripted }];
    lock(&SCRIPT).clear();
    lock(&ASKED).clear();
    start(dir, linked, &["rev"], Timing::Deterministic)
}

/// Behaviour: every change a cached reader must see moves `Mods::revision`: a settings edit, a reset, a setting a
/// mod sets by command, a scope change, a live disable and enable.
/// Why: the engine toggles read mod settings every frame; they keep `(revision, value)` and read again only when
/// the revision moved.
#[test]
fn revision_changes_on_setting_write() {
    let _turn = lock(&TURN);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = levelled(dir.path());
    let world = World::default();
    let mut seen = vec![mods.revision()];
    let mut moved = |mods: &Mods, what: &str| {
        assert!(!seen.contains(&mods.revision()), "{what} kept the revision {}", mods.revision());
        seen.push(mods.revision());
    };
    mods.edit_setting(&world, "rev", "level", avenue_mod_api::SettingValue::Int(7), &mut Vec::new())
        .expect("a good value");
    moved(&mods, "an edit");
    mods.reset_settings(&world, "rev", &mut Vec::new()).expect("the defaults");
    moved(&mods, "a reset");
    mods.set_scope(avenue_mod_api::Scope::Region);
    moved(&mods, "a scope change");
    mods.disable_live("rev").expect("it goes off");
    moved(&mods, "a live disable");
    mods.enable_live("rev").expect("it comes back");
    moved(&mods, "a live enable");
    *lock(&SCRIPT) = vec![Command::Ui(UiCommand::SetSetting {
        key: "level".to_owned(),
        value: avenue_mod_api::SettingValue::Int(3),
    })];
    mods.set_scope(avenue_mod_api::Scope::City);
    moved(&mods, "a scope change back");
    let mut event = MonthEvent { date: Date::default() };
    let mut out = Vec::new();
    mods.month(&world, &mut event, &mut out);
    assert_eq!(
        mods.effective_settings("rev").expect("loaded").get("level"),
        Some(&avenue_mod_api::SettingValue::Int(3))
    );
    moved(&mods, "a setting set by command");
}

/// Behaviour: frames, ticks, scope writes of the same scope and reads leave `Mods::revision` alone.
/// Why: a revision that moved every frame would make every cached reader read again every frame.
#[test]
fn revision_stable_across_frames() {
    let _turn = lock(&TURN);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = levelled(dir.path());
    let world = World::default();
    let before = mods.revision();
    for _ in 0..5 {
        mods.set_scope(avenue_mod_api::Scope::City);
        let mut out = Vec::new();
        mods.tick(&world, &mut avenue_mod_api::TickEvent { date: Date::default(), speed: 1 }, 16.0, &mut out);
        assert!(mods.effective_settings("rev").is_some());
        assert!(mods.settings_page("rev").is_ok());
        assert!(mods.wants(Hook::Month) || !mods.wants(Hook::Month));
    }
    assert_eq!(mods.revision(), before);
}

/// Behaviour: `Mods::subscribed_bits` is the union of the running mods' hooks, wire id `n` at bit `n`, and follows
/// a live disable.
/// Why: the call sites mirror it in atomics to skip a hook nobody listens to before they build its event.
#[test]
fn subscribed_bits_follow_the_running_set() {
    let _turn = lock(&TURN);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = levelled(dir.path());
    let bits = mods.subscribed_bits();
    for hook in Hook::ALL {
        assert_eq!(bits & (1 << hook.wire_id()) != 0, mods.wants(hook), "{hook:?}");
    }
    assert_ne!(bits, 0);
    mods.disable_live("rev").expect("it goes off");
    assert_eq!(mods.subscribed_bits(), 0);
}
