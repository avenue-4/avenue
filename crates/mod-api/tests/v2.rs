//! The v0.2 surface: every command, query, reply, event, answer and control crosses the wire unchanged, the numbers
//! compiled mods carry are pinned, and the size caps hold.

use avenue_mod_api::chunked::CHUNK_BYTES;
use avenue_mod_api::command::{CHEAT_LINE_BYTES, EXPORT_BYTES, MAX_BATCH_DEPTH, MAX_BATCH_OPS};
use avenue_mod_api::query::*;
use avenue_mod_api::sim::GridValueKind;
use avenue_mod_api::testing::{TestHost, TestRegistrar};
use avenue_mod_api::*;

fn round<T: Wire + PartialEq + std::fmt::Debug>(value: T) -> Vec<u8> {
    let bytes = wire::to_bytes(&value);
    assert_eq!(wire::from_bytes::<T>(&bytes), Ok(value));
    // Every shorter prefix is refused, never read past.
    for end in 0..bytes.len().min(64) {
        assert!(wire::from_bytes::<T>(&bytes[..end]).is_err(), "prefix of {end}");
    }
    bytes
}

const CELL: CellXZ = CellXZ { x: 3, z: 4 };
const RECT: CellRect = CellRect { x0: 1, z0: 2, x1: 3, z1: 4 };
const TGI: Tgi = Tgi { type_id: 1, group_id: 2, instance_id: 3 };
const OBJECT: ObjRef = ObjRef::from_raw(77);

fn date() -> Date {
    Date { day_number: 400, day: 5, month: 2, year: 2001 }
}

fn overlay() -> GridOverlay {
    GridOverlay {
        origin: CELL,
        width: 2,
        height: 1,
        cell_span: 4,
        values: vec![0, 255],
        palette: vec![[1, 2, 3, 4]],
        opacity: 200,
        order: -3,
    }
}

fn controls() -> Vec<UiWidget> {
    let id = || "c".to_owned();
    vec![
        UiWidget::Separator,
        UiWidget::TextInput { id: id(), label: "Name".into(), value: "x".into(), max_len: 16 },
        UiWidget::Choice { id: id(), label: "Mode".into(), options: vec!["a".into(), "b".into()], selected: 1 },
        UiWidget::Progress { id: id(), label: "Done".into(), value: 0.5 },
        UiWidget::Table { id: id(), columns: vec!["k".into()], rows: vec![vec!["v".into()]] },
        UiWidget::Icon { id: id(), icon: TGI, tooltip: "tip".into() },
        UiWidget::Swatch { id: id(), label: "Low".into(), rgba: [9, 8, 7, 6] },
    ]
}

/// Every command of every v0.2 group, with the top-level tag each must carry.
fn commands() -> Vec<(u8, Command)> {
    let edits = vec![
        PropertyEdit { property: 5, value: Some(PropertyValue::U32(vec![1, 2])) },
        PropertyEdit { property: 6, value: None },
    ];
    let tools = [
        ToolRef::PlopLot { lot: LotConfigId(1) },
        ToolRef::Network { kind: NetworkKind::Rail, puzzle_piece: Some(4) },
        ToolRef::Flora { flora: TGI },
        ToolRef::Prop { prop: TGI },
        ToolRef::Zone { zone: ZoneKind::CommercialLow },
        ToolRef::Query,
        ToolRef::Bulldoze,
    ];
    let mut all = vec![
        (
            0,
            Command::Batch(vec![
                Command::Economy(EconomyCommand::Deposit(Money(1))),
                Command::Batch(vec![Command::Storage(StorageCommand::RequestAutoSave)]),
            ]),
        ),
        (1, Command::Lots(LotCommand::PlaceProp { request: 1, prop: TGI, position: [1.0, 2.0, 3.0], rotation: 2 })),
        (1, Command::Lots(LotCommand::PlaceFlora { request: 2, flora: TGI, position: [1.0, 2.0] })),
        (1, Command::Lots(LotCommand::PlopLot { request: 3, lot: LotConfigId(9), cell: CELL, facing: Edge::East })),
        (1, Command::Lots(LotCommand::Bulldoze { rect: RECT, kinds: OccupantKinds::ALL })),
        (1, Command::Lots(LotCommand::RemoveOccupant { object: OBJECT })),
        (1, Command::Lots(LotCommand::SetHistorical { cell: CELL, historical: true })),
        (1, Command::Lots(LotCommand::SetActiveStyles { styles: vec![0x2000, 0x2001], one_at_a_time: true })),
        (
            3,
            Command::Terrain(TerrainCommand::SetAltitudes {
                origin: CELL,
                width: 2,
                height: 1,
                heights: vec![1.0, 2.0],
            }),
        ),
        (3, Command::Terrain(TerrainCommand::Flatten { rect: RECT, height: 260.0 })),
        (3, Command::Terrain(TerrainCommand::Smooth { rect: RECT, strength: 0.5 })),
        (
            3,
            Command::Terrain(TerrainCommand::ApplyBrush {
                brush: TerrainBrush::Lower,
                center: [8.0, 8.0],
                radius: 32.0,
                strength: 1.0,
            }),
        ),
        (5, Command::Overlay(OverlayCommand::SetGridOverlay { id: 1, overlay: Box::new(overlay()) })),
        (5, Command::Overlay(OverlayCommand::ClearGridOverlay { id: 1 })),
        (5, Command::Overlay(OverlayCommand::ClearGridOverlays)),
        (6, Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: 9.0 })),
        (6, Command::Economy(EconomyCommand::SetFunding { department: 4, pct: 80 })),
        (6, Command::Economy(EconomyCommand::SetOrdinance { id: 5, enabled: true })),
        (6, Command::Economy(EconomyCommand::IssueBond { amount: Money(5000) })),
        (8, Command::Ui(UiCommand::SetWidgets { panel_id: "p".into(), tab_id: "t".into(), widgets: controls() })),
        (8, Command::Ui(UiCommand::UpdateWidget { panel_id: "p".into(), widget: Box::new(controls().remove(3)) })),
        (8, Command::Ui(UiCommand::ClearWidgets { panel_id: "p".into(), tab_id: "t".into() })),
        (9, Command::Env(EnvCommand::SetSimSpeed(2))),
        (9, Command::Env(EnvCommand::SetPaused(true))),
        (9, Command::Env(EnvCommand::SetTimeOfDay { hour: 18.5 })),
        (10, Command::Audio(AudioCommand::SuppressSounds { ids: vec![1, 2], scope: SoundScope::NetworkConstruction })),
        (11, Command::Tool(ToolCommand::Disarm)),
        (12, Command::Cheat(CheatCommand::Execute { line: "weaknesspays".into() })),
        (13, Command::Region(RegionCommand::OpenCity { tile: [2, 3] })),
        (13, Command::Region(RegionCommand::RefreshThumbnail)),
        (14, Command::Resources(ResourceCommand::PatchExemplar { target: TGI, edits })),
        (14, Command::Resources(ResourceCommand::RegisterBuildingStyle { id: 0x2004, name: "Brick".into() })),
        (14, Command::Resources(ResourceCommand::RegisterOrdinance { exemplar: TGI })),
        (14, Command::Resources(ResourceCommand::RegisterQueryToken { token: "my_token".into() })),
        (14, Command::Resources(ResourceCommand::SetScriptGlobal { name: "g".into(), value: SettingValue::Int(1) })),
        (15, Command::Export(ExportCommand::WriteFile { name: "census.csv".into(), bytes: vec![1, 2, 3] })),
    ];
    all.extend(tools.map(|tool| (11, Command::Tool(ToolCommand::Arm(tool)))));
    all
}

#[test]
fn every_v2_command_round_trips_under_its_group_tag() {
    for (tag, command) in commands() {
        assert_eq!(round(command.clone())[0], tag, "{command:?}");
    }
}

#[test]
fn a_command_stays_small() {
    assert!(size_of::<Command>() <= 112, "{} bytes", size_of::<Command>());
}

fn nested(depth: usize) -> Command {
    (0..depth).fold(Command::Storage(StorageCommand::RequestAutoSave), |inner, _| Command::Batch(vec![inner]))
}

#[test]
fn batches_are_bounded_in_depth_and_total() {
    round(nested(MAX_BATCH_DEPTH));
    let deep = wire::to_bytes(&nested(MAX_BATCH_DEPTH + 1));
    assert_eq!(wire::from_bytes::<Command>(&deep), Err(WireError::TooLarge));
    // A forged run of batch headers is refused at the cap, not on the stack.
    let forged: Vec<u8> = [0, 1, 0, 0, 0].repeat(100_000);
    assert_eq!(wire::from_bytes::<Command>(&forged), Err(WireError::TooLarge));
    let half = Command::Batch(vec![Command::Storage(StorageCommand::RequestAutoSave); MAX_BATCH_OPS / 2]);
    let over = wire::to_bytes(&Command::Batch(vec![half.clone(), half]));
    assert_eq!(wire::from_bytes::<Command>(&over), Err(WireError::TooLarge), "the total counts across batches");
    // A count the bytes cannot hold is refused before anything is reserved for it.
    assert_eq!(wire::from_bytes::<Command>(&[0, 255, 255, 255, 255]), Err(WireError::TooLarge));
}

#[test]
fn the_command_checks_refuse_what_is_out_of_bounds() {
    assert!(overlay().check().is_ok());
    assert!(GridOverlay { values: vec![0, 1], ..overlay() }.check().is_err(), "no such colour");
    assert!(GridOverlay { cell_span: 3, ..overlay() }.check().is_err());
    assert!(GridOverlay { width: 3, ..overlay() }.check().is_err());
    let altitudes = TerrainCommand::SetAltitudes { origin: CELL, width: 200, height: 1, heights: vec![0.0; 200] };
    assert!(altitudes.check().is_err());
    assert!(TerrainCommand::Flatten { rect: RECT, height: f32::NAN }.check().is_err());
    assert!(LotCommand::Bulldoze { rect: RECT, kinds: OccupantKinds::NONE }.check().is_err());
    assert!(EnvCommand::SetSimSpeed(0).check().is_err());
    assert!(EnvCommand::SetTimeOfDay { hour: 24.0 }.check().is_err());
    assert!(EconomyCommand::IssueBond { amount: Money(0) }.check().is_err());
    for line in ["", "   ", "two\nlines", &"x".repeat(CHEAT_LINE_BYTES + 1)] {
        assert!(CheatCommand::Execute { line: line.to_owned() }.check().is_err(), "{line:?}");
    }
    let file = |name: &str, len: usize| ExportCommand::WriteFile { name: name.to_owned(), bytes: vec![0; len] };
    assert!(file("report-1.csv", 10).check().is_ok());
    for name in ["", "../x", "a/b", "a\\b", ".hidden", "x.", "CON", "nul.txt", "c:x", "space name"] {
        assert!(file(name, 1).check().is_err(), "{name:?}");
    }
    assert!(file("big.bin", EXPORT_BYTES + 1).check().is_err());
}

#[test]
fn the_ui_widgets_are_numbered_from_zero() {
    for (tag, control) in [4u8, 6, 7, 8, 9, 10, 11].into_iter().zip(controls()) {
        assert!(control.check().is_ok(), "{control:?}");
        assert_eq!(round(control)[0], tag);
    }
    assert_eq!(wire::from_bytes::<UiWidget>(&[12]), Err(WireError::BadTag(12)));
    let id = || "c".to_owned();
    assert!(UiWidget::Progress { id: id(), label: id(), value: 1.5 }.check().is_err());
    assert!(UiWidget::Choice { id: id(), label: id(), options: vec![id()], selected: 1 }.check().is_err());
    assert!(UiWidget::Table { id: id(), columns: vec![id()], rows: vec![vec![]] }.check().is_err());
    assert!(UiWidget::TextInput { id: id(), label: id(), value: "long".into(), max_len: 2 }.check().is_err());
}

fn queries() -> Vec<Query> {
    vec![
        Query::HeightField { rect: RECT },
        Query::SeaLevel,
        Query::LotAt { cell: CELL },
        Query::LotsInRect { rect: RECT },
        Query::OccupantsInRect { rect: RECT, kinds: OccupantKinds::NONE.with(OccupantKind::Prop) },
        Query::BudgetSummary,
        Query::DemandDetail { id: 0x1010 },
        Query::Ordinances,
        Query::RegionInfo,
        Query::Clock,
        Query::Exemplar(TGI),
        Query::NetworkTilesInRect { rect: RECT },
        Query::ResourceList { type_id: 1, group_id: Some(2), cursor: 3 },
        Query::OccupantProperty { object: OBJECT, property: 4 },
        Query::BuildingStyles,
        Query::LanePolylines { rect: RECT },
        Query::MenuCatalog { menu: 5 },
        Query::Grid { kind: query::SimGrid::Desirability(Developer::HighTechIndustry) },
        Query::PlacedObjects { request: 6 },
    ]
}

fn replies() -> Vec<QueryReply> {
    let lot = LotInfo {
        lot: OBJECT,
        rect: RECT,
        zone: ZoneKind::ResidentialLow,
        wealth: 2,
        state: 1,
        historical: true,
        facing: Edge::South,
        land_value: 90,
        building: Some(TGI),
        lot_config: LotConfigId(8),
        population: 10,
        jobs: 0,
        powered: true,
        watered: false,
        road_access: true,
    };
    let city = RegionCity {
        name: "Town".into(),
        tile: [1, 2],
        size: 64,
        residents_by_wealth: [3, 2, 1],
        commercial_jobs: 4,
        industrial_jobs: 5,
        funds: Money(6),
        mayor_rating: -7,
        date: date(),
        established: true,
        current: false,
    };
    vec![
        QueryReply::HeightField(HeightField { origin: CELL, width: 1, height: 2, heights: vec![1.0, 2.0] }),
        QueryReply::SeaLevel(250.0),
        QueryReply::Lot(Some(lot.clone())),
        QueryReply::Lots(vec![lot]),
        QueryReply::Occupants(vec![OccupantInfo {
            id: OBJECT,
            kind: OccupantKind::Flora,
            exemplar: TGI,
            position: [1.0; 3],
            rotation: 3,
            bounds: [[0.0; 3], [1.0; 3]],
        }]),
        QueryReply::Budget(BudgetSummary {
            funds: Money(1),
            monthly_income: Money(2),
            monthly_expense: Money(3),
            departments: vec![DepartmentLine { department: 1, funding_pct: 100, expense: Money(4) }],
            bonds: vec![BondLine { principal: Money(5), monthly_payment: Money(6), months_left: 7 }],
        }),
        QueryReply::Demand(Some(DemandDetail {
            id: 1,
            raw: 2.0,
            active: 3.0,
            supply: 4.0,
            cap: 5.0,
            cap_relief_by_source: vec![CapRelief { source: 6, amount: 7.0 }],
        })),
        QueryReply::Ordinances(vec![OrdinanceInfo {
            id: 1,
            name: "o".into(),
            available: true,
            on: false,
            monthly: Money(-5),
        }]),
        QueryReply::Region(RegionInfo { name: "R".into(), cities: vec![city] }),
        QueryReply::Clock(ClockInfo { hour: 12.0, paused: true, speed: 1 }),
        QueryReply::Exemplar(Some(ExemplarData {
            tgi: TGI,
            properties: vec![
                Property { id: 1, value: PropertyValue::Bool(vec![true]) },
                Property { id: 2, value: PropertyValue::U8(vec![1]) },
                Property { id: 3, value: PropertyValue::U16(vec![1]) },
                Property { id: 4, value: PropertyValue::I32(vec![-1]) },
                Property { id: 5, value: PropertyValue::I64(vec![-1]) },
                Property { id: 6, value: PropertyValue::F32(vec![1.5]) },
                Property { id: 7, value: PropertyValue::Text("t".into()) },
            ],
        })),
        QueryReply::NetworkTiles(vec![NetworkTile {
            cell: CELL,
            kind: NetworkKind::Road,
            piece: 1,
            rotation: 2,
            flipped: true,
            elevation: 3.0,
            edges: [1, 2, 3, 4],
        }]),
        QueryReply::Resources(ResourcePage { items: vec![TGI], next: Some(1) }),
        QueryReply::OccupantProperty(Some(PropertyValue::U32(vec![9]))),
        QueryReply::BuildingStyles(BuildingStyles {
            catalogue: vec![BuildingStyle { id: 1, name: "s".into() }],
            active: vec![1],
            one_at_a_time: false,
            years_between: 5,
        }),
        QueryReply::Lanes(vec![LanePolyline {
            cell: CELL,
            kind: NetworkKind::Avenue,
            path_type: 1,
            entry: Edge::West,
            exit: Edge::East,
            points: vec![[0.0; 3], [16.0, 0.0, 0.0]],
        }]),
        QueryReply::Menu(vec![MenuItem { id: 1, label: "m".into(), icon: None, submenu: Some(2) }]),
        QueryReply::Grid(GridData::new(1, 1, 0, GridValueKind::F32, 1.5f32.to_le_bytes().to_vec())),
        QueryReply::Objects(vec![OBJECT]),
    ]
}

#[test]
fn every_query_and_its_reply_share_a_pinned_number() {
    let (queries, replies) = (queries(), replies());
    assert_eq!((queries.len(), replies.len()), (19, 19));
    for (number, (query, reply)) in (19u8..).zip(queries.into_iter().zip(replies)) {
        assert_eq!(round(query)[0], number);
        assert!(reply.within_caps());
        assert_eq!(round(reply)[0], number);
    }
    for (tag, reply) in [QueryReply::Unsupported, QueryReply::Denied, QueryReply::TooLarge].into_iter().enumerate() {
        assert_eq!(usize::from(round(reply)[0]), tag);
    }
    assert!(!QueryReply::Lots(Vec::new()).eq(&QueryReply::Unsupported));
    assert!(!QueryReply::Objects(vec![OBJECT; MAX_ITEMS + 1]).within_caps());
}

#[test]
fn every_grid_kind_round_trips_and_the_first_twelve_are_the_old_maps() {
    use query::SimGrid as G;
    let plain = [
        G::LandValue,
        G::Crime,
        G::AirPollution,
        G::WaterPollution,
        G::Garbage,
        G::Radiation,
        G::TrafficCongestion,
        G::Flammability,
        G::Power,
        G::Water,
        G::FireCoverage,
        G::PoliceCoverage,
        G::TrafficVolume,
        G::Education,
        G::Health,
        G::MayorRating,
        G::Aura,
        G::Altitude,
        G::Zone,
        G::ParkEffect,
        G::LandmarkEffect,
        G::AverageAge,
        G::TripLength,
        G::CommercialTraffic,
        G::AirPollutingTraffic,
        G::IntrinsicLandValue,
        G::Slope,
        G::BodyOfWater,
        G::Moisture,
        G::MaxCapacity,
    ];
    for (tag, kind) in plain.into_iter().enumerate() {
        assert_eq!(wire::to_bytes(&kind), [u8::try_from(tag).unwrap()]);
        round(kind);
        assert_eq!(kind.as_map(), GridMap::ALL.get(tag).copied());
    }
    for developer in Developer::ALL {
        for kind in [G::Desirability(developer), G::Population(developer), G::Capacity(developer)] {
            round(kind);
        }
    }
}

#[test]
fn wide_grid_values_read_back() {
    let floats = GridData::new(256, 256, 0, GridValueKind::F32, vec![0; 256 * 256 * 4]).expect("a whole city of f32");
    assert_eq!((floats.get(0, 0), floats.get_f32(0, 0)), (None, Some(0.0)));
    round(floats);
    let words = GridData::new(1, 1, 0, GridValueKind::U16, vec![0xff, 0xff]).unwrap();
    assert_eq!(words.get(0, 0), Some(65_535));
    assert!(GridData::new(257, 256, 0, GridValueKind::U16, vec![0; 257 * 256 * 2]).is_none());
}

#[test]
fn every_new_event_and_answer_round_trips() {
    let rule = RuleCell { network: NetworkKind::Road, edge_flags: 0x0200_0200, piece: 5, rotation: 1, flipped: false };
    round(LotEvent { lot: OBJECT, rect: RECT, zone: ZoneKind::Landfill, lot_config: LotConfigId(1) });
    round(ZoneChangedEvent { rect: RECT, zone: ZoneKind::None });
    round(NetworkChangedEvent { rect: RECT, networks: NetworkSet::EMPTY.with(NetworkKind::Road) });
    round(DisasterEvent { disaster: 3, cell: CELL });
    round(BudgetClosedEvent { date: date(), income: Money(1), expense: Money(2), funds: Money(3) });
    round(BuildingPlacedEvent { building: OBJECT, exemplar: TGI, rect: RECT });
    round(GrowthCandidateEvent {
        tract: RECT,
        lot: Some(OBJECT),
        occupied_wealth_mask: 0b101,
        current_stage: 2,
        candidate: Candidate {
            building: TGI,
            lot_config: LotConfigId(2),
            wealth: 1,
            stage: 3,
            styles: vec![0x2000],
            wall_to_wall: true,
        },
    });
    for target in [
        QueryTarget::Occupant { id: OBJECT, exemplar: TGI, kind: OccupantKind::Building },
        QueryTarget::Network { cell: CELL, kind: NetworkKind::Rail },
        QueryTarget::Lot { id: OBJECT },
    ] {
        round(QueryEvent { target, tooltip: true });
    }
    round(vec![QueryLine { section: "s".into(), label: "l".into(), value: "v".into() }]);
    round(BuildMenuEvent { menu: 1, items: vec![2, 3] });
    round(vec![
        MenuEdit::AddSubmenu { id: 1, label: "a".into(), icon: Some(TGI) },
        MenuEdit::MoveInto { item: 2, submenu: 1 },
        MenuEdit::Hide { item: 3 },
        MenuEdit::AddTool { label: "t".into(), icon: None, tool: ToolRef::Query },
    ]);
    round(ExemplarLoadedEvent { tgi: TGI, properties: vec![Property { id: 1, value: PropertyValue::U8(vec![2]) }] });
    round(ResourceEvent { tgi: TGI });
    round(OrdinanceMonthlyEvent { id: 1, date: date() });
    round(OrdinanceAvailableEvent { id: 1 });
    round(OrdinanceChangedEvent { id: 1, on: true });
    round(PlacementConflictEvent {
        placing: TGI,
        placing_kind: OccupantKind::Network,
        blocking: vec![Blocker { object: OBJECT, kind: OccupantKind::Prop }],
        cause: 4,
    });
    for answer in [ConflictAnswer::Keep, ConflictAnswer::Remove, ConflictAnswer::Refuse] {
        round(answer);
    }
    round(NetworkTilePairEvent { a: rule, b: rule, dir: Edge::North });
    round(PairAnswer::Patch { a: rule, b: rule });
    round(PairAnswer::Forbid);
}

/// The 1.1 hooks take the list past one `u64` (81 ids with 1.2's palette, 1.3's receipt, provider, object, grid page
/// and interface hooks): a host keeps a mod's subscriptions in a `u128`.
#[test]
fn the_hook_set_fits_two_words_and_gather_hooks_cannot_command() {
    assert_eq!(Hook::ALL.len(), 81);
    assert!(Hook::ALL.len() <= 128);
    let count = |kind| Hook::ALL.into_iter().filter(|hook| hook.kind() == kind).count();
    assert_eq!(count(HookKind::Gather), 7);
    assert!(Hook::ALL.into_iter().filter(|h| h.kind() == HookKind::Gather).all(Hook::is_view_only));
    assert_eq!(Hook::ALL.into_iter().filter(|h| h.is_native_only()).collect::<Vec<_>>(), [Hook::NetworkTilePair]);
    assert_eq!(Hook::GrowthCandidate.kind(), HookKind::Cancellable);
    assert_eq!((Hook::GrowthCandidate.wire_id(), Hook::NetworkTilePair.wire_id()), (40, 52));
}

#[test]
fn this_crate_is_the_one_line_1_3() {
    assert_eq!(API, ApiLine::new(1, 3));
    assert_eq!(API.packed(), (1 << 16) | 3);
    assert_eq!(ApiLine::from_packed(API.packed()), API);
    assert_eq!(API.to_string(), "1.3");
    assert!((0..=2).all(|minor| API.serves(ApiLine::new(1, minor))));
    assert!(!API.serves(ApiLine::new(1, 4)));
}

avenue_mod_api::chunked_attachment!(static STROKES: "painter", "strokes", version = 3, chunks = 4);

struct Chunky;

impl Hooks for Chunky {
    fn register(&self, r: &mut dyn Registrar) {
        STROKES.register(r);
    }
}

/// Applies the attachment commands a hook queued, as the game does after the hook returns.
fn apply(host: &mut TestHost) {
    for command in host.take_commands() {
        match command {
            Command::Storage(StorageCommand::SetAttachment { holder, name, bytes }) => {
                host.seed_attachment(holder, &name, &bytes);
            }
            Command::Storage(StorageCommand::ClearAttachment { holder, name }) => {
                host.command(Command::Storage(StorageCommand::ClearAttachment { holder, name }));
                host.take_commands();
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_chunked_attachment_declares_its_names_and_round_trips() {
    let registrar = TestRegistrar::of(&Chunky);
    let names: Vec<&str> = registrar.attachments().iter().map(|(_, name)| *name).collect();
    assert_eq!(names, ["strokes", "strokes.0", "strokes.1", "strokes.2", "strokes.3"]);
    assert_eq!(STROKES.capacity(), 4 * CHUNK_BYTES);

    let payload: Vec<u8> = (0..CHUNK_BYTES * 2 + 17).map(|i| u8::try_from(i % 251).unwrap()).collect();
    let mut host = TestHost::new();
    STROKES.set(&mut host, Holder::City, &payload).expect("it fits");
    let sizes: Vec<usize> = host
        .commands()
        .iter()
        .filter_map(|c| match c {
            Command::Storage(StorageCommand::SetAttachment { bytes, .. }) => Some(bytes.len()),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [CHUNK_BYTES, CHUNK_BYTES, 17, 13]);
    apply(&mut host);
    assert_eq!(STROKES.get(&host, Holder::City), Some(payload.clone()));
    assert_eq!(STROKES.get_versioned(&host, Holder::City).map(|(v, _)| v), Some(3));

    // A damaged chunk reads as nothing, never as other bytes.
    host.seed_attachment(Holder::City, "strokes.1", &vec![0; CHUNK_BYTES]);
    assert_eq!(STROKES.get(&host, Holder::City), None);

    assert!(STROKES.set(&mut host, Holder::City, &vec![0; STROKES.capacity() + 1]).is_err());
    assert!(host.commands().is_empty(), "nothing is queued for a payload that does not fit");
}

#[test]
fn an_unseeded_query_is_unsupported_and_query_into_encodes_the_reply() {
    let mut host = TestHost::new();
    assert_eq!(host.query(&Query::SeaLevel), QueryReply::Unsupported);
    host.seed_query(Query::SeaLevel, QueryReply::SeaLevel(250.0));
    let mut buffer = vec![9; 3];
    host.query_into(&Query::SeaLevel, &mut buffer);
    assert_eq!(wire::from_bytes::<QueryReply>(&buffer), Ok(QueryReply::SeaLevel(250.0)));
}
