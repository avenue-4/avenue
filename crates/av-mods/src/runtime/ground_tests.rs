//! What a mod's ground shapes, lot zone changes, autosave requests and ground reads go through: the capability
//! checks, the limits and the life of the shapes.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use avenue_mod_api::ground::{MAX_GROUND_SHAPES, MAX_SHAPE_INDICES};
use avenue_mod_api::{
    CellXZ, Command, Date, GroundShape, GroundVertex, Hook, Hooks, Money, ObjRef, SimView, UvMap, ZoneKind, ZoneType,
};

use super::call_sim;
use super::limits::Timing;
use super::mods::{Instance, LoadedMod, Mods};
use super::registration::Registration;
use super::slots::ModKey;
use super::state::{Disabled, RunState};
use crate::id::ModId;
use crate::manifest::Capability;
use crate::screen::ModStatus;
use crate::world::WorldView;
use avenue_mod_api::{GroundCommand, LotCommand, StorageCommand};

#[derive(Default)]
struct World {
    zoned: RefCell<Vec<(i32, i32, u8, bool)>>,
    saves: Cell<u32>,
}

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
    fn ground_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        Some([x * 2.0, 270.0, y * 2.0])
    }
    fn apply_command(&self, _owner: &str, command: &Command) -> Result<(), String> {
        match command {
            Command::Lots(LotCommand::SetZone { cell_x, cell_z, zone, historical }) => {
                if *cell_x == 9 {
                    return Err("there is no lot there".to_owned());
                }
                self.zoned.borrow_mut().push((*cell_x, *cell_z, *zone, *historical));
                Ok(())
            }
            Command::Storage(StorageCommand::RequestAutoSave) => {
                self.saves.set(self.saves.get() + 1);
                Ok(())
            }
            _ => Err("unsupported".to_owned()),
        }
    }
}

struct Nothing;
impl Hooks for Nothing {
    fn register(&self, _r: &mut dyn avenue_mod_api::Registrar) {}
}

fn running(capabilities: &[Capability]) -> (Mods, ModKey) {
    let mut mods = Mods::none();
    let hooks: Arc<dyn Hooks> = Arc::new(Nothing);
    let mut loaded = LoadedMod::new(
        ModId::new("painter").expect("valid"),
        Instance::Native(hooks),
        Registration::default(),
        ModStatus::Loaded(RunState::Running),
        None,
    );
    loaded.capabilities = capabilities.iter().copied().collect();
    let key = mods.push_loaded(loaded);
    (mods, key)
}

/// One call of the mod that queues `commands`; the orders it owes the game are handed to the world in order, as the
/// site does, and why one failed goes in the mod's log.
fn send(mods: &mut Mods, key: ModKey, world: &World, commands: Vec<Command>) {
    let mut orders = Vec::new();
    let loaded = mods.loaded.get_mut(key).expect("the mod");
    let ran = call_sim(
        &mut mods.session,
        key,
        loaded,
        world,
        Some(Hook::Month),
        &[],
        &mut orders,
        |_, host| commands.into_iter().for_each(|command| avenue_mod_api::SimHost::command(host, command)),
        |_| (),
    );
    assert!(ran.is_some());
    for crate::world::Order { owner, command } in orders {
        if let Err(why) = world.apply_command(&owner, &command) {
            mods.log_for(&owner, format!("a command was not carried out: {why}"));
        }
    }
}

fn log(mods: &Mods) -> String {
    mods.log_lines("painter").join("\n")
}

fn triangle() -> GroundShape {
    let vertex = |x, z| GroundVertex { x, z, rgba: [255; 4] };
    GroundShape {
        order: 0,
        texture: None,
        uv: UvMap::default(),
        vertices: vec![vertex(0.0, 0.0), vertex(16.0, 0.0), vertex(0.0, 16.0)],
        indices: vec![0, 1, 2],
    }
}

fn set(id: u32) -> Command {
    Command::Ground(GroundCommand::SetShape { id, shape: triangle() })
}

fn ids(mods: &Mods) -> Vec<u32> {
    mods.ground_shapes().map(|entry| entry.id).collect()
}

#[test]
fn ground_shapes_need_the_terrain_capability() {
    let (mut mods, key) = running(&[]);
    let world = World::default();
    send(
        &mut mods,
        key,
        &world,
        vec![set(1), Command::Ground(GroundCommand::ClearShape { id: 1 }), Command::Ground(GroundCommand::ClearShapes)],
    );
    assert_eq!((ids(&mods), mods.ground_revision()), (Vec::new(), 0));
    assert!(log(&mods).contains("the ground shape command was dropped"), "{}", log(&mods));
}

#[test]
fn a_valid_shape_is_stored_and_can_be_cleared() {
    let (mut mods, key) = running(&[Capability::Terrain]);
    let world = World::default();
    send(&mut mods, key, &world, vec![set(7), set(3)]);
    assert_eq!(ids(&mods), [3, 7]);
    assert_eq!(mods.ground_revision(), 2);
    let first = mods.ground_shapes().next().expect("a shape");
    assert_eq!((first.mod_id.as_str(), first.shape), ("painter", &triangle()));
    send(&mut mods, key, &world, vec![Command::Ground(GroundCommand::ClearShape { id: 3 })]);
    assert_eq!((ids(&mods), mods.ground_revision()), (vec![7], 3));
    send(&mut mods, key, &world, vec![set(1), Command::Ground(GroundCommand::ClearShapes)]);
    assert_eq!(ids(&mods), Vec::<u32>::new());
}

#[test]
fn a_bad_shape_is_logged_and_dropped_and_leaves_the_old_one() {
    let (mut mods, key) = running(&[Capability::Terrain]);
    let world = World::default();
    send(&mut mods, key, &world, vec![set(1)]);
    let mut nan = triangle();
    nan.vertices[0].x = f32::NAN;
    let mut oversized = triangle();
    oversized.vertices = vec![oversized.vertices[0]; avenue_mod_api::MAX_SHAPE_VERTICES + 1];
    let mut busy = triangle();
    busy.indices = vec![0; MAX_SHAPE_INDICES + 3];
    for shape in [nan, oversized, busy] {
        send(&mut mods, key, &world, vec![Command::Ground(GroundCommand::SetShape { id: 1, shape })]);
    }
    assert_eq!((ids(&mods), mods.ground_revision()), (vec![1], 1));
    assert_eq!(mods.ground_shapes().next().expect("kept").shape, &triangle());
    for what in ["not finite", "vertices are more than", "indices are more than"] {
        assert!(log(&mods).contains(what), "{what}: {}", log(&mods));
    }
}

#[test]
fn a_mod_may_not_pass_its_shape_count() {
    let (mut mods, key) = running(&[Capability::Terrain]);
    let world = World::default();
    let cap = u32::try_from(MAX_GROUND_SHAPES).expect("small");
    send(&mut mods, key, &world, (0..=cap).map(set).collect());
    assert_eq!(ids(&mods).len(), MAX_GROUND_SHAPES);
    assert!(log(&mods).contains(&format!("the mod already has {MAX_GROUND_SHAPES} shapes")), "{}", log(&mods));
    let mut moved = triangle();
    moved.order = 1;
    send(&mut mods, key, &world, vec![Command::Ground(GroundCommand::SetShape { id: 0, shape: moved.clone() })]);
    assert_eq!(mods.ground_shapes().next().expect("replaced").shape, &moved, "a full mod may still replace");
}

#[test]
fn ground_shapes_go_when_the_mod_is_switched_off_or_disabled() {
    let world = World::default();
    let (mut mods, key) = running(&[Capability::Terrain]);
    send(&mut mods, key, &world, vec![set(1)]);
    let loaded = mods.loaded.get_mut(key).expect("the mod");
    super::disable(&mut mods.session, key, loaded, Disabled::Overrun);
    assert_eq!((ids(&mods), mods.ground_revision()), (Vec::new(), 2));

    let (mut mods, key) = running(&[Capability::Terrain]);
    send(&mut mods, key, &world, vec![set(1)]);
    mods.unload(key, &world, &mut Vec::new()).expect("it was loaded");
    assert_eq!((ids(&mods), mods.ground_revision()), (Vec::new(), 2));
}

#[test]
fn ground_shapes_go_with_the_city() {
    let world = World::default();
    let (mut mods, key) = running(&[Capability::Terrain]);
    send(&mut mods, key, &world, vec![set(1)]);
    mods.city_closed();
    assert_eq!((ids(&mods), mods.ground_revision()), (Vec::new(), 2));
    send(&mut mods, key, &world, vec![set(1)]);
    mods.city_opened(Vec::new());
    assert_eq!((ids(&mods), mods.ground_revision()), (Vec::new(), 4));
}

fn lot(cell_x: i32, zone: u8) -> Command {
    Command::Lots(LotCommand::SetZone { cell_x, cell_z: 2, zone, historical: true })
}

#[test]
fn a_lot_zone_change_needs_sim_write() {
    let world = World::default();
    let (mut mods, key) = running(&[]);
    send(&mut mods, key, &world, vec![lot(1, ZoneKind::ResidentialLow.index())]);
    assert!(world.zoned.borrow().is_empty());
    assert!(log(&mods).contains("the lot command was dropped"), "{}", log(&mods));
}

#[test]
fn a_lot_zone_change_is_checked_before_the_world_sees_it() {
    let world = World::default();
    let (mut mods, key) = running(&[Capability::SimWrite]);
    let zones = u8::try_from(ZoneKind::ALL.len()).expect("small");
    send(&mut mods, key, &world, vec![lot(1, zones), lot(1, u8::MAX), lot(-1, 1), lot(64, 1), lot(9, 1)]);
    assert!(world.zoned.borrow().is_empty());
    for what in ["16 names no zone", "255 names no zone", "(-1, 2) is outside", "(64, 2) is outside", "no lot there"] {
        assert!(log(&mods).contains(what), "{what}: {}", log(&mods));
    }
    let plopped = ZoneKind::Plopped.index();
    send(&mut mods, key, &world, vec![lot(1, 0), lot(63, plopped)]);
    assert_eq!(*world.zoned.borrow(), [(1, 2, 0, true), (63, 2, plopped, true)]);
}

#[test]
fn an_autosave_request_needs_persistence_and_live_play() {
    let world = World::default();
    let (mut mods, key) = running(&[]);
    mods.session.timing = Timing::Play;
    send(&mut mods, key, &world, vec![Command::Storage(StorageCommand::RequestAutoSave)]);
    assert_eq!(world.saves.get(), 0);
    assert!(log(&mods).contains("the storage command was dropped"), "{}", log(&mods));

    let (mut mods, key) = running(&[Capability::Persistence]);
    mods.session.timing = Timing::Deterministic;
    send(&mut mods, key, &world, vec![Command::Storage(StorageCommand::RequestAutoSave)]);
    assert_eq!(world.saves.get(), 0, "a deterministic run ignores it");
    mods.session.timing = Timing::Play;
    send(&mut mods, key, &world, vec![Command::Storage(StorageCommand::RequestAutoSave)]);
    assert_eq!(world.saves.get(), 1);
}

#[test]
fn ground_at_is_answered_only_with_sim_read() {
    let world = World::default();
    for (capabilities, expected) in [(&[][..], None), (&[Capability::SimRead][..], Some([6.0, 270.0, 8.0]))] {
        let (mut mods, key) = running(capabilities);
        let loaded = mods.loaded.get_mut(key).expect("the mod");
        let answers = call_sim(
            &mut mods.session,
            key,
            loaded,
            &world,
            Some(Hook::Month),
            &[],
            &mut Vec::new(),
            |_, host| (host.ground_at(3.0, 4.0), host.view.ground_at(3.0, 4.0), host.ground_at(f32::NAN, 4.0)),
            |_| (None, None, None),
        );
        assert_eq!(answers, Some((expected, expected, None)));
    }
}
