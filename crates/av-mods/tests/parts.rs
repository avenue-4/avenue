//! Parts (`runtime/parts.rs`): behaviour a native mod attaches to one kind of object. An event reaches only the Parts
//! of that very kind, in load order across mods; each of the seven site methods calls its own Part method with its
//! argument; a Part's commands leave with its mod and pass the same capability checks as a hook's; a panicking Part
//! switches only its own mod off; and a live disable takes a mod's Parts away while a live enable puts them back in
//! load order.

use av_mods::{Disabled, Linked, ModStatus, Mods, Order, RunState, Timing};
use avenue_mod_api::{
    BuildingPart, BuildingTypeId, CellXZ, Hooks, LotConfigId, LotPart, NetworkPart, NetworkType, ObjRef, Registrar,
    SimHost, VehicleId, VehiclePart, VehicleType,
};

use super::support::{ALL_CAPABILITIES, Recorder, deposit, entry, load, native, note, orders, take_journal};

/// One Part of every kind; it journals each call as `<tag> <what> <kind> #<argument>` and, when `pays`, deposits the
/// object's raw id on `placed`.
struct Watch {
    tag: char,
    kind: u32,
    pays: bool,
}

impl LotPart for Watch {
    fn placed(&self, host: &mut dyn SimHost, lot: ObjRef) {
        note(format!("{} placed lot {} #{}", self.tag, self.kind, lot.raw()));
        if self.pays {
            host.command(deposit(i64::try_from(lot.raw()).expect("small")));
        }
    }
    fn removed(&self, _host: &mut dyn SimHost, lot: ObjRef) {
        note(format!("{} removed lot {} #{}", self.tag, self.kind, lot.raw()));
    }
}

impl BuildingPart for Watch {
    fn built(&self, _host: &mut dyn SimHost, building: ObjRef) {
        note(format!("{} built building {} #{}", self.tag, self.kind, building.raw()));
    }
    fn demolished(&self, _host: &mut dyn SimHost, building: ObjRef) {
        note(format!("{} demolished building {} #{}", self.tag, self.kind, building.raw()));
    }
}

impl NetworkPart for Watch {
    fn changed(&self, _host: &mut dyn SimHost, cell: CellXZ) {
        note(format!("{} changed network {} #{},{}", self.tag, self.kind, cell.x, cell.z));
    }
}

impl VehiclePart for Watch {
    fn spawned(&self, _host: &mut dyn SimHost, vehicle: VehicleId) {
        note(format!("{} spawned vehicle {} #{}", self.tag, self.kind, vehicle.0));
    }
    fn despawned(&self, _host: &mut dyn SimHost, vehicle: VehicleId) {
        note(format!("{} despawned vehicle {} #{}", self.tag, self.kind, vehicle.0));
    }
}

fn watch(tag: char, kind: u32) -> Watch {
    Watch { tag, kind, pays: true }
}

/// Attaches a Part to lot 7, building 3, network 2 and vehicle 4.
#[derive(Default)]
struct Alpha;

impl Hooks for Alpha {
    fn register(&self, r: &mut dyn Registrar) {
        r.lot_part(LotConfigId(7), Box::new(watch('a', 7)));
        r.building_part(BuildingTypeId(3), Box::new(watch('a', 3)));
        r.network_part(NetworkType(2), Box::new(watch('a', 2)));
        r.vehicle_part(VehicleType(4), Box::new(watch('a', 4)));
    }
}

/// Attaches a Part to lots 7 and 8.
#[derive(Default)]
struct Beta;

impl Hooks for Beta {
    fn register(&self, r: &mut dyn Registrar) {
        r.lot_part(LotConfigId(7), Box::new(watch('b', 7)));
        r.lot_part(LotConfigId(8), Box::new(watch('b', 8)));
    }
}

/// A lot Part on lot 7 that panics when a lot is placed.
struct Boom;

impl LotPart for Boom {
    fn placed(&self, _host: &mut dyn SimHost, _lot: ObjRef) {
        note("boom placed");
        panic!("the part broke");
    }
}

#[derive(Default)]
struct Faulty;

impl Hooks for Faulty {
    fn register(&self, r: &mut dyn Registrar) {
        r.lot_part(LotConfigId(7), Box::new(Boom));
    }
}

/// Subscribes to nothing and attaches nothing.
#[derive(Default)]
struct Plain;

impl Hooks for Plain {
    fn register(&self, _r: &mut dyn Registrar) {}
}

fn alpha_and_beta(dir: &std::path::Path) -> Mods {
    let linked = vec![
        Linked { locales: &[], manifest: native("alpha", ALL_CAPABILITIES, ""), entry: entry::<Alpha> },
        Linked { locales: &[], manifest: native("beta", ALL_CAPABILITIES, ""), entry: entry::<Beta> },
    ];
    load(dir, linked, &["alpha", "beta"], Timing::Deterministic)
}

/// Behaviour: with no Part attached, `has_parts` says so and every Part site is an empty loop: nothing is called and
/// nothing is queued.
#[test]
fn with_no_part_attached_every_part_site_is_an_empty_loop() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: native("plain", ALL_CAPABILITIES, ""), entry: entry::<Plain> }];
    let mut mods = load(dir.path(), linked, &["plain"], Timing::Deterministic);
    assert!(mods.is_running("plain"));
    assert!(!mods.has_parts());
    assert!(!Mods::none().has_parts());
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.lot_placed(&world, LotConfigId(7), ObjRef::from_raw(1), &mut out);
    mods.building_built(&world, BuildingTypeId(3), ObjRef::from_raw(1), &mut out);
    mods.network_changed(&world, NetworkType(2), CellXZ { x: 0, z: 0 }, &mut out);
    mods.vehicle_spawned(&world, VehicleType(4), VehicleId(1), &mut out);
    assert!(out.is_empty());
    assert!(take_journal().is_empty());
}

/// Behaviour: a lot event reaches only the Parts attached to that lot configuration, in load order across mods; a
/// lot no Part is attached to reaches none.
#[test]
fn a_lot_event_reaches_only_the_parts_of_that_lot_in_load_order() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = alpha_and_beta(dir.path());
    assert!(mods.has_parts());
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.lot_placed(&world, LotConfigId(7), ObjRef::from_raw(11), &mut out);
    assert_eq!(take_journal(), ["a placed lot 7 #11", "b placed lot 7 #11"]);
    mods.lot_placed(&world, LotConfigId(8), ObjRef::from_raw(12), &mut out);
    assert_eq!(take_journal(), ["b placed lot 8 #12"]);
    mods.lot_placed(&world, LotConfigId(9), ObjRef::from_raw(13), &mut out);
    assert!(take_journal().is_empty());
}

/// Behaviour: each of the seven Part sites calls its own Part method, with its argument, on the Parts of its kind;
/// an object of another kind reaches nothing.
#[test]
fn each_part_site_calls_its_own_method_with_its_argument() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = alpha_and_beta(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.lot_removed(&world, LotConfigId(8), ObjRef::from_raw(1), &mut out);
    mods.building_built(&world, BuildingTypeId(3), ObjRef::from_raw(2), &mut out);
    mods.building_demolished(&world, BuildingTypeId(3), ObjRef::from_raw(3), &mut out);
    mods.building_built(&world, BuildingTypeId(4), ObjRef::from_raw(99), &mut out);
    mods.network_changed(&world, NetworkType(2), CellXZ { x: 5, z: -6 }, &mut out);
    mods.network_changed(&world, NetworkType(3), CellXZ { x: 9, z: 9 }, &mut out);
    mods.vehicle_spawned(&world, VehicleType(4), VehicleId(7), &mut out);
    mods.vehicle_despawned(&world, VehicleType(4), VehicleId(8), &mut out);
    mods.vehicle_despawned(&world, VehicleType(5), VehicleId(99), &mut out);
    assert_eq!(
        take_journal(),
        [
            "b removed lot 8 #1",
            "a built building 3 #2",
            "a demolished building 3 #3",
            "a changed network 2 #5,-6",
            "a spawned vehicle 4 #7",
            "a despawned vehicle 4 #8",
        ]
    );
    assert!(out.is_empty(), "only `placed` queues commands");
}

/// Behaviour: a Part's commands leave as orders of its own mod, in the order the Parts ran.
#[test]
fn a_parts_commands_leave_as_orders_of_its_mod_in_order() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = alpha_and_beta(dir.path());
    let mut out: Vec<Order> = Vec::new();
    mods.lot_placed(&Recorder::default(), LotConfigId(7), ObjRef::from_raw(11), &mut out);
    assert_eq!(orders(&out), [("alpha", &deposit(11)), ("beta", &deposit(11))]);
}

/// Behaviour: a Part's command passes the same capability check as a hook's: without `funds` the deposit is dropped,
/// with a line in the mod's log, and nothing reaches the world.
#[test]
fn a_parts_command_without_its_capability_is_dropped_and_logged() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: native("alpha", "[\"lots\"]", ""), entry: entry::<Alpha> }];
    let mut mods = load(dir.path(), linked, &["alpha"], Timing::Deterministic);
    let mut out = Vec::new();
    mods.lot_placed(&Recorder::default(), LotConfigId(7), ObjRef::from_raw(11), &mut out);
    assert_eq!(take_journal(), ["a placed lot 7 #11"], "the Part itself still runs");
    assert!(out.is_empty());
    let log = mods.log_lines("alpha").join("\n");
    assert!(log.contains("the manifest does not list the capability \"funds\""), "{log}");
}

/// Behaviour: a Part that panics switches its own mod off with the panic's message; the other mods' Parts on the same
/// event still run, and the switched-off mod's Part is not called again.
#[test]
fn a_part_that_panics_switches_only_its_mod_off() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: native("alpha", ALL_CAPABILITIES, ""), entry: entry::<Alpha> },
        Linked { locales: &[], manifest: native("faulty", ALL_CAPABILITIES, ""), entry: entry::<Faulty> },
    ];
    let mut mods = load(dir.path(), linked, &["alpha", "faulty"], Timing::Deterministic);
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.lot_placed(&world, LotConfigId(7), ObjRef::from_raw(1), &mut out);
    assert_eq!(take_journal(), ["a placed lot 7 #1", "boom placed"]);
    let row = mods.rows().into_iter().find(|row| row.id.as_str() == "faulty").expect("its row");
    assert_eq!(row.status, ModStatus::Loaded(RunState::Disabled(Disabled::Panicked("the part broke".to_owned()))));
    mods.lot_placed(&world, LotConfigId(7), ObjRef::from_raw(2), &mut out);
    assert_eq!(take_journal(), ["a placed lot 7 #2"]);
    assert!(mods.is_running("alpha"));
    assert_eq!(orders(&out), [("alpha", &deposit(1)), ("alpha", &deposit(2))]);
}

/// Behaviour: a live disable takes the mod's Parts away with it; a live enable puts them back where the load order
/// says (before the mods that load after it), not at the end.
#[test]
fn a_live_disable_takes_the_parts_away_and_a_live_enable_restores_load_order() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = alpha_and_beta(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.disable_live("alpha").expect("alpha goes off");
    mods.lot_placed(&world, LotConfigId(7), ObjRef::from_raw(1), &mut out);
    mods.building_built(&world, BuildingTypeId(3), ObjRef::from_raw(1), &mut out);
    assert_eq!(take_journal(), ["b placed lot 7 #1"]);
    mods.enable_live("alpha").expect("alpha comes back");
    mods.lot_placed(&world, LotConfigId(7), ObjRef::from_raw(2), &mut out);
    mods.building_built(&world, BuildingTypeId(3), ObjRef::from_raw(2), &mut out);
    assert_eq!(take_journal(), ["a placed lot 7 #2", "b placed lot 7 #2", "a built building 3 #2"]);
    mods.disable_live("beta").expect("beta goes off");
    mods.disable_live("alpha").expect("alpha goes off");
    assert!(!mods.has_parts(), "no Part is left once every owner is gone");
}
