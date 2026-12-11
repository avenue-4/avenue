//! The test harness a mod author runs on their own machine (`avenue_mod_api::testing`): what `TestHost` answers before and
//! after seeding, which commands change a later read, what it records, and what `TestRegistrar` keeps of a
//! registration. A mod's own tests rely on these answers matching the game's defaults.

use avenue_mod_api::testing::{SpawnedJob, TestHost, TestRegistrar, with_host};
use avenue_mod_api::{
    AnyAttachment, BuildingPart, BuildingTypeId, CameraCommand, CameraPose, CellXZ, Command, Date, EconomyCommand,
    Hook, Hooks, JobId, JobKind, LotConfigId, LotPart, Money, NetworkPart, NetworkType, Query, QueryReply, Registrar,
    SettingKind, SettingSpec, SettingValue, SimHost, SimView, SystemSpec, UiCommand, VehiclePart, VehicleType,
    ZoneType,
};

fn pose(distance: f32) -> CameraPose {
    CameraPose { target: [1.0, 2.0, 3.0], distance, yaw: 0.5, pitch: 0.25, roll: 0.0, zoom_stage: None, zoom_mult: 1.0 }
}

/// An unseeded host answers as a new city on 1 January 2000: no funds, no residents, a 64 x 64 city, no camera,
/// no cursor, no ground, nothing loaded, every typed query unsupported.
#[test]
fn an_unseeded_host_answers_as_a_new_empty_city() {
    let host = TestHost::new();
    assert_eq!(host.date(), Date { day_number: 0, day: 1, month: 0, year: 2000 });
    assert_eq!(SimView::funds(&host), Money(0));
    assert_eq!(host.residential_population(), 0);
    assert_eq!(host.city_cells(), (64, 64));
    assert_eq!(host.camera_pose(), None);
    assert_eq!(host.hovered_cell(), None);
    assert_eq!(host.tax_rate(1, 1), None);
    assert_eq!(host.funding(0), None);
    assert!(!host.ordinance_active(0));
    assert_eq!(host.demand(0), 0.0);
    assert!(!host.resource_loaded(1, 2, 3));
    assert!(!host.plugin_file_loaded("sample_e"));
    assert_eq!(host.query(&Query::SeaLevel), QueryReply::Unsupported);
    assert!(host.commands().is_empty() && host.logs().is_empty() && host.jobs().is_empty());
}

/// The plain seeds read back through the view a mod is lent.
#[test]
fn the_plain_seeds_read_back_through_the_view() {
    let date = Date { day_number: 400, day: 5, month: 1, year: 2001 };
    let mut host = TestHost::new();
    host.set_date(date)
        .set_funds(Money(9_000))
        .set_residential_population(1_234)
        .set_city_cells(256, 128)
        .set_ordinance(0x42, true)
        .set_funding(3, 80)
        .set_hovered_cell(Some(CellXZ { x: 4, z: 5 }))
        .set_camera_pose(Some(pose(500.0)));
    assert_eq!(host.date(), date);
    assert_eq!(host.funds(), Money(9_000));
    assert_eq!(host.residential_population(), 1_234);
    assert_eq!(host.city_cells(), (256, 128));
    assert!(host.ordinance_active(0x42));
    assert!(!host.ordinance_active(0x43), "only the seeded ordinance is on");
    assert_eq!(host.funding(3), Some(80));
    assert_eq!(host.hovered_cell(), Some(CellXZ { x: 4, z: 5 }));
    assert_eq!(host.camera_pose(), Some(pose(500.0)));
    host.set_camera_pose(None).set_hovered_cell(None);
    assert_eq!((host.camera_pose(), host.hovered_cell()), (None, None));
}

/// A typed query answers exactly what was seeded for it; seeding the same query again replaces the reply, and a query
/// with another argument stays unsupported.
#[test]
fn a_seeded_query_answers_only_itself_and_a_second_seed_replaces_the_first() {
    let mut host = TestHost::new();
    host.seed_query(Query::SeaLevel, QueryReply::SeaLevel(250.0));
    assert_eq!(host.query(&Query::SeaLevel), QueryReply::SeaLevel(250.0));
    host.seed_query(Query::SeaLevel, QueryReply::Denied);
    assert_eq!(host.query(&Query::SeaLevel), QueryReply::Denied, "the second seed wins");
    host.seed_query(Query::DemandDetail { id: 1 }, QueryReply::TooLarge);
    assert_eq!(host.query(&Query::DemandDetail { id: 1 }), QueryReply::TooLarge);
    assert_eq!(host.query(&Query::DemandDetail { id: 2 }), QueryReply::Unsupported);
    assert_eq!(host.query(&Query::Clock), QueryReply::Unsupported);
}

/// Residents are seeded per wealth 1..=3; a wealth outside that range is ignored by the seed and reads as none.
#[test]
fn residents_by_wealth_outside_one_to_three_are_ignored() {
    let mut host = TestHost::new();
    host.set_population_by_wealth(1, 10).set_population_by_wealth(3, 30);
    host.set_population_by_wealth(0, 99).set_population_by_wealth(4, 99).set_population_by_wealth(u32::MAX, 99);
    assert_eq!([0, 1, 2, 3, 4, u32::MAX].map(|wealth| host.population_by_wealth(wealth)), [0, 10, 0, 30, 0, 0]);
}

/// A resource is loaded only for its exact type, group and instance; a plugin file matches by a part of its name,
/// letter case ignored, and an empty part matches nothing.
#[test]
fn resources_match_exactly_and_plugin_files_match_by_part_ignoring_case() {
    let mut host = TestHost::new();
    host.add_resource(0x6534_284A, 0x1, 0x2).add_plugin_file("z_NAM_Controller.dat");
    assert!(host.resource_loaded(0x6534_284A, 0x1, 0x2));
    assert!(!host.resource_loaded(0x6534_284A, 0x2, 0x1), "group and instance are not interchangeable");
    assert!(host.plugin_file_loaded("nam_controller"));
    assert!(host.plugin_file_loaded("Z_nam"));
    assert!(!host.plugin_file_loaded("controller.dll"));
    assert!(!host.plugin_file_loaded(""));
}

/// The economy and camera commands a mod sends change what it reads next, as the game would: a tax rate, a funding,
/// an ordinance and the camera pose.
#[test]
fn economy_and_camera_commands_change_the_next_read() {
    let mut host = TestHost::new();
    host.command(Command::Economy(EconomyCommand::SetTaxRate { zone: 1, wealth: 2, rate: 9.5 }));
    host.command(Command::Economy(EconomyCommand::SetFunding { department: 4, pct: 120 }));
    host.command(Command::Economy(EconomyCommand::SetOrdinance { id: 7, enabled: true }));
    host.command(Command::Camera(CameraCommand::SetPose(pose(80.0))));
    assert_eq!(host.tax_rate(1, 2), Some(9.5));
    assert_eq!(host.funding(4), Some(120));
    assert!(host.ordinance_active(7));
    assert_eq!(host.camera_pose(), Some(pose(80.0)));
    host.command(Command::Economy(EconomyCommand::SetOrdinance { id: 7, enabled: false }));
    assert!(!host.ordinance_active(7), "a later command turns it off again");
    assert_eq!(host.commands().len(), 5, "every command is recorded as well as applied");
}

/// Deposits and withdrawals saturate at the ends of `i64` instead of wrapping, so a mod's overflow test sees the
/// clamp the city's books would.
#[test]
fn deposits_and_withdrawals_saturate_at_the_ends_of_the_amount() {
    let mut host = TestHost::new();
    host.set_funds(Money(i64::MAX - 1));
    host.command(Command::Economy(EconomyCommand::Deposit(Money(10))));
    assert_eq!(host.funds(), Money(i64::MAX));
    host.set_funds(Money(i64::MIN + 1));
    host.command(Command::Economy(EconomyCommand::Withdraw(Money(10))));
    assert_eq!(host.funds(), Money(i64::MIN));
}

/// `take_commands` hands the queue over in order and leaves it empty; `commands_where` filters without taking.
#[test]
fn taken_commands_come_out_in_order_and_leave_the_queue_empty() {
    let mut host = TestHost::new();
    let toast = Command::Ui(UiCommand::ShowToast { text: "hi".into(), seconds: 1.0 });
    host.command(Command::Economy(EconomyCommand::Deposit(Money(1))));
    host.command(toast.clone());
    host.command(Command::Economy(EconomyCommand::Deposit(Money(2))));
    assert_eq!(host.commands_where(|c| matches!(c, Command::Ui(_))), [&toast]);
    assert_eq!(host.commands().len(), 3, "filtering takes nothing");
    let taken = host.take_commands();
    assert_eq!(taken[0], Command::Economy(EconomyCommand::Deposit(Money(1))));
    assert_eq!(taken[1], toast);
    assert!(host.commands().is_empty());
    assert_eq!(host.funds(), Money(3), "taking the commands keeps what they changed");
}

/// `reset` forgets what the mod did (commands, logs, setting updates, jobs) but keeps the seeds and what the commands
/// changed; the next job id keeps counting.
#[test]
fn reset_forgets_what_the_mod_did_but_keeps_the_seeds() {
    let mut host = TestHost::new();
    host.set_string("name", "Avenue").seed_attachment(avenue_mod_api::Holder::City, "m.note", b"x");
    host.log("line");
    let first = host.spawn_job(JobKind(1), b"in", 0);
    host.command(Command::Ui(UiCommand::SetSetting { key: "n".into(), value: SettingValue::Int(3) }));
    host.reset();
    assert!(host.logs().is_empty() && host.jobs().is_empty() && host.setting_updates().is_empty());
    assert_eq!(host.setting("name"), Some(SettingValue::Text("Avenue".into())));
    assert_eq!(host.setting("n"), Some(SettingValue::Int(3)), "the setting the command wrote stays");
    assert_eq!(host.attachment(avenue_mod_api::Holder::City, "m.note"), Some(b"x".to_vec()));
    let second = host.spawn_job(JobKind(1), b"", 0);
    assert_eq!((first, second), (JobId(1), JobId(2)), "job ids are not reused after a reset");
}

/// Job ids start at 1 and each spawn records its kind, input and delay as given.
#[test]
fn jobs_are_numbered_from_one_and_recorded_as_given() {
    let mut host = TestHost::new();
    let a = host.spawn_job(JobKind(5), &[1, 2, 3], 10);
    let b = host.spawn_job(JobKind(6), &[], 0);
    assert_eq!((a, b), (JobId(1), JobId(2)));
    assert_eq!(
        host.jobs(),
        [
            SpawnedJob { id: JobId(1), kind: JobKind(5), input: vec![1, 2, 3], join_after_ticks: 10 },
            SpawnedJob { id: JobId(2), kind: JobKind(6), input: vec![], join_after_ticks: 0 },
        ]
    );
}

/// A seed of 0 would stick the xorshift generator at zero forever; it is taken as 1, so the numbers still move and
/// match a seed of 1.
#[test]
fn a_zero_seed_is_taken_as_one_so_the_generator_never_sticks() {
    let rolls = |seed| {
        with_host(|host| {
            host.seed_rand(seed);
            [host.rand(), host.rand(), host.rand()]
        })
    };
    let zero = rolls(0);
    assert!(zero.iter().all(|roll| *roll != 0), "{zero:?}");
    assert_eq!(zero, rolls(1));
    assert_ne!(zero[0], zero[1]);
}

/// The defaults of every kind of declared setting are seeded as the game would show them to a new player: a float as
/// its default, a text as its default text.
#[test]
fn the_defaults_of_float_and_text_settings_are_seeded() {
    struct Configured;
    impl Hooks for Configured {
        fn register(&self, r: &mut dyn Registrar) {
            r.setting(SettingSpec {
                key: "ratio",
                label: "Ratio",
                kind: SettingKind::Float { default: 0.75, min: 0.0, max: 1.0 },
            });
            r.setting(SettingSpec { key: "title", label: "Title", kind: SettingKind::Text { default: "Mayor" } });
        }
    }
    let mut host = TestHost::new();
    host.with_defaults_of(&TestRegistrar::of(&Configured));
    assert_eq!(host.setting("ratio"), Some(SettingValue::Float(0.75)));
    assert_eq!(host.setting("title"), Some(SettingValue::Text("Mayor".into())));
    assert_eq!(host.setting("missing"), None);
}

/// A record type a mod registers; only its id and name matter to the registrar.
struct Note;

impl AnyAttachment for Note {
    fn mod_id(&self) -> &'static str {
        "harness"
    }
    fn name(&self) -> &'static str {
        "note"
    }
}

static NOTE: Note = Note;

struct Watch;
impl LotPart for Watch {}
impl BuildingPart for Watch {}
impl NetworkPart for Watch {}
impl VehiclePart for Watch {}

/// A mod that declares one of everything the registrar keeps.
struct Declares;

impl Hooks for Declares {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::Month);
        r.share(0.02);
        r.attachment(&NOTE);
        r.job_kind(JobKind(3));
        r.job_kind(JobKind(4));
        r.system(SystemSpec { name: "census", replaces: None });
        r.system(SystemSpec { name: "traffic", replaces: Some("traffic") });
        r.lot_part(LotConfigId(1), Box::new(Watch));
        r.building_part(BuildingTypeId(2), Box::new(Watch));
        r.building_part(BuildingTypeId(3), Box::new(Watch));
        r.network_part(NetworkType(4), Box::new(Watch));
        r.vehicle_part(VehicleType(5), Box::new(Watch));
        r.vehicle_part(VehicleType(6), Box::new(Watch));
        r.vehicle_part(VehicleType(7), Box::new(Watch));
    }
}

/// The registrar keeps every declaration in the order made: hooks, shares, record types by (mod id, name), job kinds,
/// systems, and how many Parts of each kind.
#[test]
fn the_registrar_keeps_every_declaration_in_order() {
    let r = TestRegistrar::of(&Declares);
    assert_eq!(r.hooks(), [Hook::Tick, Hook::Month]);
    assert_eq!(r.shares(), [0.02]);
    assert_eq!(r.attachments(), [("harness", "note")]);
    assert_eq!(r.job_kinds(), [JobKind(3), JobKind(4)]);
    assert_eq!(
        r.systems(),
        [SystemSpec { name: "census", replaces: None }, SystemSpec { name: "traffic", replaces: Some("traffic") },]
    );
    assert_eq!(r.part_counts(), (1, 2, 1, 3));
    assert!(r.settings().is_empty());
}

/// A mod that declares nothing leaves an empty registrar: nothing subscribed, no share asked.
#[test]
fn a_mod_that_declares_nothing_leaves_the_registrar_empty() {
    struct Silent;
    impl Hooks for Silent {
        fn register(&self, _r: &mut dyn Registrar) {}
    }
    let r = TestRegistrar::of(&Silent);
    assert!(r.hooks().is_empty() && r.shares().is_empty() && r.attachments().is_empty());
    assert!(r.job_kinds().is_empty() && r.systems().is_empty() && r.settings().is_empty());
    assert!(!r.subscribed(Hook::Tick));
    assert_eq!(r.part_counts(), (0, 0, 0, 0));
}

/// A zone seed reads back only on its own cell.
#[test]
fn a_zone_reads_back_only_on_its_cell() {
    let mut host = TestHost::new();
    host.set_zone(CellXZ { x: -1, z: 0 }, ZoneType(4));
    assert_eq!(host.zone_at(CellXZ { x: -1, z: 0 }), Some(ZoneType(4)));
    assert_eq!(host.zone_at(CellXZ { x: 0, z: -1 }), None);
}

/// Behaviour: `SimView::text` answers what the host gives for the typed query `Text`: `None` unseeded, the seeded
/// string after `set_text`, and `None` for another key.
/// Why: a mod's words come from its locale files through this one query (API 1.1); a mod's own tests seed them
/// the way the game would answer.
#[test]
fn text_reads_the_strings_the_test_seeded() {
    let mut host = TestHost::new();
    assert_eq!(host.text("toast.saving"), None);
    host.set_text("toast.saving", "Salvando a cidade");
    assert_eq!(host.text("toast.saving").as_deref(), Some("Salvando a cidade"));
    assert_eq!(host.text("toast.saved"), None);
    assert_eq!(
        host.query(&Query::Text { key: "toast.saving".to_owned() }),
        QueryReply::Text(Some("Salvando a cidade".to_owned()))
    );
    host.set_text("toast.saving", "Saving the city");
    assert_eq!(host.text("toast.saving").as_deref(), Some("Saving the city"), "a later seed replaces the text");
}

/// Behaviour: `Registrar::immediate` is kept by `TestRegistrar` in call order, apart from the subscriptions.
/// Why: a mod opts a notice out of the host's per-tick batching with it; its tests check the opt-out.
#[test]
fn the_test_registrar_keeps_the_immediate_hooks() {
    struct Eager;
    impl Hooks for Eager {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::CommuteTrip);
            r.immediate(Hook::CommuteTrip);
            r.immediate(Hook::BuildingPlaced);
        }
    }
    let registrar = TestRegistrar::of(&Eager);
    assert_eq!(registrar.hooks(), [Hook::CommuteTrip]);
    assert_eq!(registrar.immediates(), [Hook::CommuteTrip, Hook::BuildingPlaced]);
    assert!(registrar.is_immediate(Hook::BuildingPlaced));
    assert!(!registrar.is_immediate(Hook::Month));
}
