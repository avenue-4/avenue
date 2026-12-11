//! The seam to the game (`world.rs`): a world that implements only the required reads answers every optional one as
//! "no city open", refuses every command as unsupported, and those defaults reach a mod with `sim-read` through the
//! host unchanged. An `Order` keeps its mod and command; the plain seam values compare by value.

use av_mods::{BaseSystem, HolderKind, Linked, Order, Timing, WorldView};
use avenue_mod_api::{
    CameraCommand, CameraMode, CellRect, CellXZ, Command, EconomyCommand, GridMap, Hook, Hooks, Money, MonthEvent,
    ObjRef, Query, QueryReply, Registrar, Scope, SimHost, SystemId,
};

use super::support::{ALL_CAPABILITIES, Bare, deposit, entry, load, native, note, take_journal};

const RECT: CellRect = CellRect { x0: 0, z0: 0, x1: 3, z1: 3 };

/// Behaviour: the optional reads default to what the game answers with no city open: the city view, running, no tax
/// rate, funding, ordinance, demand, residents, map, camera, cells, cursor or ground, nothing loaded, and every typed
/// read unsupported. A world crate can wire one domain at a time.
#[test]
fn a_world_with_only_the_required_reads_answers_every_other_as_no_city() {
    let world = Bare;
    assert_eq!(world.scope(), Scope::City);
    assert!(!world.paused());
    assert_eq!(world.tax_rate(1, 1), None);
    assert_eq!(world.funding(0), None);
    assert!(!world.ordinance_active(0x42));
    assert_eq!(world.demand(0x1010), 0.0);
    assert_eq!(world.population_by_wealth(2), 0);
    assert_eq!(world.grid(GridMap::Power, RECT), None);
    assert_eq!(world.camera_pose(), None);
    assert_eq!(world.cells(RECT), None);
    assert_eq!(world.hovered_cell(), None);
    assert_eq!(world.ground_at(100.0, 200.0), None);
    assert!(!world.resource_loaded(0x6534_284A, 1, 2));
    assert!(!world.plugin_file_loaded("sample_b"));
    assert_eq!(world.query(&Query::SeaLevel), QueryReply::Unsupported);
    assert_eq!(world.query(&Query::LotAt { cell: CellXZ { x: 1, z: 1 } }), QueryReply::Unsupported);
    assert_eq!(world.placed_objects("probe", 3), QueryReply::Unsupported);
}

/// Behaviour: a world that does not act on commands refuses each one, whatever its kind, with "unsupported" so the
/// host can log it for the mod.
#[test]
fn a_world_without_apply_command_refuses_every_command_as_unsupported() {
    let world = Bare;
    for command in [
        deposit(5),
        Command::Economy(EconomyCommand::SetOrdinance { id: 1, enabled: true }),
        Command::Camera(CameraCommand::SetMode(CameraMode::Classic)),
    ] {
        assert_eq!(world.apply_command("probe", &command), Err("unsupported".to_owned()), "{command:?}");
    }
}

/// Reads every sim and world read a mod with `sim-read` may make, on each month, into the journal.
#[derive(Default)]
struct Reader;

impl Hooks for Reader {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        note(format!(
            "{:?} {:?} {} {} {} {:?} {:?} {:?} {:?} {} {} {:?}",
            host.tax_rate(1, 1),
            host.funding(0),
            host.ordinance_active(1),
            host.demand(0),
            host.population_by_wealth(1),
            host.grid(GridMap::Power, RECT),
            host.cells(RECT),
            host.hovered_cell(),
            host.ground_at(1.0, 2.0),
            host.resource_loaded(1, 2, 3),
            host.plugin_file_loaded("sample_b"),
            host.query(&Query::SeaLevel),
        ));
    }
}

/// Behaviour: the defaults reach a mod with `sim-read` through the host unchanged: it reads "nothing" for each
/// optional read and "unsupported" for a typed one, and its call does not fail.
#[test]
fn the_defaults_reach_a_mod_with_sim_read_unchanged() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked =
        vec![Linked { locales: &[], manifest: native("reader", ALL_CAPABILITIES, ""), entry: entry::<Reader> }];
    let mut mods = load(dir.path(), linked, &["reader"], Timing::Deterministic);
    let mut out = Vec::new();
    mods.month(&Bare, &mut MonthEvent { date: avenue_mod_api::Date::default() }, &mut out);
    assert_eq!(take_journal(), ["None None false 0 0 None None None None false false Unsupported"]);
    assert!(out.is_empty());
    assert!(mods.is_running("reader"));
}

/// Behaviour: an order keeps the mod that sent it and the command as sent; two orders are equal only when both match.
#[test]
fn an_order_keeps_its_mod_and_command() {
    let order = Order::new("probe", deposit(5));
    assert_eq!(order.owner, "probe");
    assert_eq!(order.command, deposit(5));
    assert_eq!(order.clone(), order);
    assert_ne!(Order::new("other", deposit(5)), order, "another mod");
    assert_ne!(Order::new("probe", deposit(6)), order, "another command");
    assert_eq!(Order::new("probe", Command::Economy(EconomyCommand::Deposit(Money(5)))), order);
}

/// Behaviour: a base system is its id and name; holder kinds tell a lot from an occupant.
#[test]
fn base_systems_and_holder_kinds_compare_by_value() {
    let name = String::from("traffic");
    let traffic = BaseSystem { id: SystemId(1), name: &name };
    assert_eq!(traffic, BaseSystem { id: SystemId(1), name: "traffic" });
    assert_ne!(traffic, BaseSystem { id: SystemId(2), name: "traffic" });
    assert_ne!(traffic, BaseSystem { id: SystemId(1), name: "power" });
    assert_ne!(HolderKind::Lot, HolderKind::Occupant);
    let copied = HolderKind::Occupant;
    assert_eq!(copied, HolderKind::Occupant);
    assert_eq!(Bare.saved_id(ObjRef::from_raw(9)), None, "a bare world saves no object");
}
