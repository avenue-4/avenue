//! Behaviour tests of the toxic spill (DisasterManagerToxic, DisasterInstanceToxic,
//! ToxicOccupant) and of the volcano (DisasterManagerVolcano,
//! DisasterInstanceVolcano), through the test facade only (docs/CONTRACT-TESTS.md): the
//! real layer and disaster classes, fakes by interface around them. Inventory:
//! tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;
use framework::cast::*;

const CLSID_DISASTER_LAYER: u32 = 0x61f6_abf5;
const CLSID_TOXIC_MANAGER: u32 = 0xebfb_0402;
const CLSID_VOLCANO_MANAGER: u32 = 0xa9b5_ab9f;
/// DisasterManagerFire: the lava asks the layer for it (0x621cda33) in its Init.
const CLSID_FIRE_MANAGER: u32 = 0x69c1_718e;
/// The disaster managers' IDs (toxic and volcano).
const TOXIC_ID: u32 = 0xebfb_0404;
const VOLCANO_ID: u32 = 0xc4c9_0997;

struct Flat;
impl Object for Flat {}
impl FakeTerrainMapInterface for Flat {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
}
impl FakeTerrainInterface for Flat {}

/// The volcano's `StaticInit` registers its `StaticShutdown` as a shutdown hook.
struct App;
impl Object for App {}
impl FakeApplicationInterface for App {
    fn register_shutdown_callback_function(
        &self,
        _f: Option<fn(*mut std::ffi::c_void) -> bool>,
        _d: *mut std::ffi::c_void,
    ) -> bool {
        true
    }
}

/// A visual effect that records its finish message and whether it runs.
#[derive(Default)]
struct Effect {
    name: String,
    finish: Cell<Option<(u32, u32)>>,
    started: Cell<bool>,
}
impl Object for Effect {}
impl FakeVisualEffectInterface for Effect {
    fn set_finish_notify_message(&self, msg: u32, notify_data: u32) {
        self.finish.set(Some((msg, notify_data)));
    }
    fn set_source_transform(&self, _t: &Transform) {}
    fn set_effect_transform(&self, _t: &Transform) {}
    fn start(&self, _t: VisualEffectTransitionType) {
        self.started.set(true);
    }
    fn stop(&self, _t: VisualEffectTransitionType) {
        self.started.set(false);
    }
    fn is_started(&self) -> bool {
        self.started.get()
    }
}

/// An effects manager that makes a recording [`Effect`] for every name.
#[derive(Default)]
struct Effects(RefCell<Vec<Rc<Effect>>>);
impl Effects {
    fn named(&self, name: &str) -> Vec<Rc<Effect>> {
        self.0.borrow().iter().filter(|e| e.name == name).cloned().collect()
    }
}
impl Object for Effects {}
impl FakeEffectsManagerInterface for Effects {
    fn create_visual_effect_by_name(
        &self,
        effect_name: &str,
        out_effect: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) -> bool {
        let e = Rc::new(Effect { name: effect_name.to_string(), ..Default::default() });
        self.0.borrow_mut().push(e.clone());
        *out_effect = Some(e);
        true
    }
}

/// A 64x64 city with the real layer and the managers of `clsids`.
struct Disasters {
    sim: Rc<FakeSimulator>,
    om: Rc<FakeOccupantManager>,
    atm: Rc<FakeAnimationTickManager>,
    effects: Rc<Effects>,
    layer: Rc<dyn DisasterLayerInterface>,
    w: World,
}

impl Drop for Disasters {
    /// The city shutdown runs while the World's context is still current.
    fn drop(&mut self) {
        self.layer.shutdown();
        self.atm.targets.borrow_mut().clear();
    }
}

/// The demolition service: the fire manager's Init holds it (the lava needs that manager).
struct Demolition;
impl Object for Demolition {}
impl FakeDemolitionInterface for Demolition {}

fn world(clsid: u32) -> Disasters {
    world_of(&[clsid], Rc::new(Flat))
}

/// A real terrain of the size the terrain's Init gives this 1024 x 1024 city: 64 x 64 cells, 65 x 65 vertices (all at altitude 0), world size cells * 16.
/// The lava's Init keeps the city's terrain and reads its vertices.
fn small_terrain() -> Rc<dyn TerrainInterface> {
    let t = av_terrain::terrain::Terrain::new_rc();
    t.cell_count_x.set(64);
    t.cell_count_z.set(64);
    t.last_cell_x.set(63);
    t.last_cell_z.set(63);
    t.vert_count_x.set(65);
    t.vert_count_z.set(65);
    t.vertex_count.set(65 * 65);
    t.world_size_x.set(1024.0);
    t.world_size_z.set(1024.0);
    *t.vertices.borrow_mut() = vec![av_terrain::terrain::TVertex::default(); 65 * 65];
    t
}

fn world_of(clsids: &[u32], terrain: Rc<dyn TerrainInterface>) -> Disasters {
    let classes: Vec<Class> = av_disasters::CLASSES
        .iter()
        .filter(|c| c.clsid == CLSID_DISASTER_LAYER || clsids.contains(&c.clsid))
        .copied()
        .collect();
    let om = FakeOccupantManager::new().rc();
    let sim = FakeSimulator::new().rc();
    let effects = Rc::new(Effects::default());
    let city =
        FakeCity::new().with_size(1024.0, 1024.0).with_occupant_manager(om.clone()).with_simulator(sim.clone()).rc();
    *city.effects_manager.borrow_mut() = Some(effects.clone());
    *city.terrain.borrow_mut() = Some(terrain.clone());
    let atm = FakeAnimationTickManager::rc();
    let w = World::builder()
        .classes(&classes)
        .city(city.clone())
        .simulator(sim.clone())
        .occupant_manager(om.clone())
        .terrain(terrain)
        .terrain_map(Rc::new(Flat))
        .effects_manager(effects.clone())
        .command_server(Rc::new(FakeCommandServer::default()))
        .demolition(Rc::new(Demolition))
        .sc4(Rc::new(App))
        .service::<dyn AnimationTickManagerInterface>(SERVICE_ANIMATION_TICK_MANAGER, atm.clone())
        .no_resources()
        .bus()
        .build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    *city.disaster_layer.borrow_mut() = Some(layer.clone());
    assert!(layer.init());
    Disasters { sim, om, atm, effects, layer, w }
}

impl Disasters {
    fn posted(&self, id: u32) -> usize {
        self.w.sent().iter().filter(|s| s.id == id).count()
    }
}

/// Behaviour: asking for the toxic count of a city with no spill answers 0 and starts nothing.
/// The count returns 0 early when there is no spill, before `GetInstance` (which would make and Init an instance, beginning a disaster).
/// Why: the pollution and health views ask for the toxic count every refresh; making an instance there would pause the game with a phantom disaster.
#[test]
fn counting_toxic_waste_starts_nothing() {
    let count = original!("cSC4DisasterManagerToxic::GetToxicCount", "no instance (+0x38 == 0): 0, no GetInstance");
    let rect =
        original!("cSC4DisasterManagerToxic::GetToxicCountInCellRect", "no instance (+0x38 == 0): 0, no GetInstance");
    let d = world(CLSID_TOXIC_MANAGER);
    let m = d.layer.get_disaster_manager(TOXIC_ID).expect("toxic manager");
    let toxic = d.w.role::<dyn DisasterManagerToxicInterface, _>(&m).expect("cISC4DisasterManagerToxic");
    assert_eq!(toxic.get_toxic_count(), 0, "{count}");
    assert_eq!(toxic.get_toxic_count_in_cell_rect(&GridRect { x1: 0, y1: 0, x2: 63, y2: 63 }), 0, "{rect}");
    assert!(m.get_instances().is_empty(), "{count}");
    assert_eq!(d.posted(<msg::DisasterBegun as MessageId>::ID), 0, "{count}");
}

/// Behaviour: a toxic spill at a cell begins a toxic disaster: one instance for the city, a toxic occupant with the "`toxic_disaster_fx`" effect on the cell, its location registered with the layer, the instance on the animation ticks at priority 255. A second spill on the same cell adds to that cloud instead of making another; a spill elsewhere makes a second cloud.
/// The spill adds 120 to the existing occupant's amount when the cell has one; otherwise a new occupant is given the cell, initialised, inserted into the city's occupant list and its location registered. The occupant's initialisation creates the "`toxic_disaster_fx`" effect and starts it at 0. The instance is added to the layer's list and marked as begun.
/// Why: the toxic cloud is what the player sees and what the hazmat trucks are sent to; adding to one cell's cloud keeps one dispatch target per cell.
#[test]
fn a_toxic_spill_begins_a_disaster_on_its_cell() {
    let start = original!("cSC4DisasterManagerToxic::AttemptDisasterStart", "GetInstance, SpillToxicWaste(x, z, 120)");
    let init =
        original!("cSC4DisasterInstanceToxic::Init", "AddInstanceToList, AddTickableObject(255), DisasterHasBegun");
    let spill = original!(
        "cSC4DisasterInstanceToxic::SpillToxicWaste",
        "same cell: amount added; else a new occupant inserted and its location registered"
    );
    let fx = original!("cSC4ToxicOccupant::Init", "CreateVisualEffect(\"toxic_disaster_fx\") and Start(0)");
    let d = world(CLSID_TOXIC_MANAGER);
    let m = d.layer.get_disaster_manager(TOXIC_ID).expect("toxic manager");
    let toxic = d.w.role::<dyn DisasterManagerToxicInterface, _>(&m).expect("cISC4DisasterManagerToxic");

    assert!(!m.attempt_disaster_start_at(5, 6), "AttemptDisasterStart(int, int) answers 0: {start}");
    assert_eq!(m.get_instances().len(), 1, "{init}");
    assert_eq!(d.atm.priorities(), vec![255], "{init}");
    assert_eq!(d.posted(<msg::DisasterBegun as MessageId>::ID), 1, "{init}");
    assert_eq!(d.sim.emergency_pauses.get(), 1, "{init}");
    assert_eq!(toxic.get_toxic_count(), 1, "{spill}");
    assert_eq!(d.om.inserted.borrow().len(), 1, "{spill}");
    let cloud = d.effects.named("toxic_disaster_fx");
    assert_eq!(cloud.len(), 1, "{fx}");
    assert!(cloud[0].started.get(), "{fx}");
    let mut inst = None;
    let (mut x, mut z) = (0, 0);
    assert!(d.layer.get_disaster_location_by_index(0, &mut inst, Some(&mut x), Some(&mut z)), "{spill}");
    assert_eq!((x, z, inst.map(|i| i.get_id().cast_unsigned())), (5, 6, Some(TOXIC_ID)), "{spill}");

    m.attempt_disaster_start_at(5, 6);
    assert_eq!(toxic.get_toxic_count(), 1, "the same cell adds to its cloud: {spill}");
    assert_eq!(d.om.inserted.borrow().len(), 1, "{spill}");
    assert_eq!(m.get_instances().len(), 1, "one instance for the city: {start}");
    m.attempt_disaster_start_at(9, 6);
    assert_eq!(toxic.get_toxic_count(), 2, "{spill}");
    assert_eq!(d.layer.get_disaster_location_count(), 2, "{spill}");
    assert_eq!(
        toxic.get_toxic_count_in_cell_rect(&GridRect { x1: 0, y1: 0, x2: 6, y2: 6 }),
        1,
        "cSC4DisasterInstanceToxic::GetToxicCountInCellRect"
    );
    assert_eq!(toxic.get_toxic_count_in_cell_rect(&GridRect { x1: 5, y1: 6, x2: 9, y2: 6 }), 2, "edges included");
    assert_eq!(d.posted(<msg::DisasterBegun as MessageId>::ID), 1, "one disaster: {init}");
}

/// Behaviour: starting a volcano at a point creates the instance, sets its location to the point's cell, initialises it and puts it in state 3 (rumbling), which starts the "`volcano_control`" particle effect at the point. The point's cell is registered as the disaster's location and the disaster begun; the instance is on the animation ticks at priority 192 and its phase is 1.
/// The phase maps states 0 to 4 to 0, 2, 1, 1, 3 and any other state to 2.
/// Why: the volcano's rumble and its smoke column are this state; the disaster bar shows it.
#[test]
fn a_volcano_starts_rumbling_at_its_point() {
    let start = original!(
        "cSC4DisasterManagerVolcano::AttemptDisasterStart",
        "CreateVolcanoInstance, SetLocation, Init, SetState(3)"
    );
    let init = original!(
        "cSC4DisasterInstanceVolcano::Init",
        "AddTickableObject(192), SetState(1), RegisterDisasterLocation, DisasterHasBegun"
    );
    let deform =
        original!("cSC4DisasterInstanceVolcano::StartDeformation", "CreateParticleEffect(\"volcano_control\"), once");
    let phase = original!("cSC4DisasterInstanceVolcano::GetPhase", "state 3 is phase 1");
    let d = world(CLSID_VOLCANO_MANAGER);
    let m = d.layer.get_disaster_manager(VOLCANO_ID).expect("volcano manager");
    assert!(m.attempt_disaster_start_at(100, 200), "{start}");
    let inst = m.get_instances().first().cloned().expect("an instance");
    let v = d.w.role::<dyn DisasterInstanceVolcanoInterface, _>(&inst).expect("cISC4DisasterInstanceVolcano");
    assert_eq!(v.get_state().0, 3, "{start}");
    assert_eq!(inst.get_phase(), 1, "{phase}");
    assert_eq!(d.atm.priorities(), vec![192], "{init}");
    assert_eq!(d.posted(<msg::DisasterBegun as MessageId>::ID), 1, "{init}");
    let fx = d.effects.named("volcano_control");
    assert_eq!(fx.len(), 1, "{deform}");
    assert!(fx[0].started.get(), "{deform}");
    let mut i = None;
    let (mut x, mut z) = (0, 0);
    assert!(d.layer.get_disaster_location_by_index(0, &mut i, Some(&mut x), Some(&mut z)));
    assert_eq!((x, z), (100 / 16, 200 / 16), "the point's cell: cSC4DisasterInstanceVolcano::SetLocation");
    assert!(
        !v.set_state(DisasterInstanceVolcano_eState(3)),
        "the same state answers 0: cSC4DisasterInstanceVolcano::SetState"
    );
}

/// Behaviour: with the tuning's "lava should flow" on, the volcano's rumble (state 3) also builds the lava object (`new VolcanoLava`, stored in the lava field), initialises it with both rates set to 0, and goes on to lava production (state 5).
/// Why: in the owner's game the first volcano with lava panicked with a missing-factory error: nothing ever built the lava object.
#[test]
fn a_volcano_with_lava_builds_its_lava_and_produces() {
    let set_state = original!(
        "cSC4DisasterInstanceVolcano::SetState",
        "3: StartDeformation; lava allowed: InitializeVolcanoLava, SetState(5)"
    );
    let d = world_of(&[CLSID_VOLCANO_MANAGER, CLSID_FIRE_MANAGER], small_terrain());
    av_disasters::disaster_volcano::LAVA_SHOULD_FLOW.set(true);
    let m = d.layer.get_disaster_manager(VOLCANO_ID).expect("volcano manager");
    assert!(m.attempt_disaster_start_at(100, 200), "{set_state}");
    let inst = m.get_instances().first().cloned().expect("an instance");
    let v = d.w.role::<dyn DisasterInstanceVolcanoInterface, _>(&inst).expect("cISC4DisasterInstanceVolcano");
    av_disasters::disaster_volcano::LAVA_SHOULD_FLOW.set(false);
    assert_eq!(v.get_state().0, 5, "{set_state}");
}

/// Behaviour: with no lava (the tuning's "lava should flow" off), the volcano's end state 7 goes straight to 8: the control effect stops, the instance leaves its manager and the animation ticks, the lava end is skipped, its locations are unregistered and the disaster ends.
/// The lava flag is read from the exemplar's property when the volcano is set up; it is off unless that property is present.
/// Why: the volcano disaster must end and unpause the game once its eruption is over.
#[test]
fn a_volcano_without_lava_ends_from_state_7() {
    let seven =
        original!("cSC4DisasterInstanceVolcano::SetState", "7: +0x62 = 1, no lava: SetState(8); 8: EndDeformation");
    let end = original!(
        "cSC4DisasterInstanceVolcano::Shutdown",
        "ATM removed, effect stopped, EndVolcanoLava (DisasterHasEnded, locations unregistered)"
    );
    let d = world(CLSID_VOLCANO_MANAGER);
    let m = d.layer.get_disaster_manager(VOLCANO_ID).expect("volcano manager");
    assert!(m.attempt_disaster_start_at(100, 200));
    let inst = m.get_instances().first().cloned().expect("an instance");
    let v = d.w.role::<dyn DisasterInstanceVolcanoInterface, _>(&inst).expect("cISC4DisasterInstanceVolcano");
    assert!(v.set_state(DisasterInstanceVolcano_eState(7)), "{seven}");
    assert_eq!(v.get_state().0, 8, "{seven}");
    assert!(m.get_instances().is_empty(), "{seven}");
    assert!(d.atm.priorities().is_empty(), "{end}");
    assert!(!d.effects.named("volcano_control")[0].started.get(), "{end}");
    assert_eq!(d.layer.get_disaster_location_count(), 0, "{end}");
    assert_eq!(d.posted(<msg::DisasterEnded as MessageId>::ID), 1, "{end}");
    assert_eq!(d.sim.emergency_resumes.get(), 1, "{end}");
    assert!(!d.layer.is_a_disaster_ongoing(), "{end}");
}

/// Behaviour: the "`volcano_control`" effect announces its end with a finish message carrying the low 32 bits of the instance's address. The instance compares that with the low 32 bits of its own address, and on a match goes to state 7 and then, on the same call, to state 8, so the volcano finishes.
/// Why: the 64-bit build compares the zero-extended 32 bits with the full 64-bit address; with addresses above 4 GB the two never match, so a volcano would wait in state 3 forever and block the next one. The 32-bit build compared two 32-bit values, so this code compares the low halves unconditionally (see `do_message_impl` in `disaster_volcano.rs`, like the effect's fix in `disaster_effect.rs`), and the instance here, which sits above 4 GB, still finishes.
#[test]
fn the_control_effect_end_matches_the_low_32_bits() {
    let notify = original!(
        "cSC4DisasterInstanceVolcano::CreateParticleEffect",
        "SetFinishNotifyMessage(0xca493c1d, the low 32 bits of this)"
    );
    let compare = original!(
        "cSC4DisasterInstanceVolcano::DoMessage",
        "GetData1 zero-extended compared with the 64-bit this; equal: SetState(7)"
    );
    let d = world(CLSID_VOLCANO_MANAGER);
    let m = d.layer.get_disaster_manager(VOLCANO_ID).expect("volcano manager");
    assert!(m.attempt_disaster_start_at(100, 200));
    let inst = m.get_instances().first().cloned().expect("an instance");
    let v = d.w.role::<dyn DisasterInstanceVolcanoInterface, _>(&inst).expect("cISC4DisasterInstanceVolcano");
    let address = Rc::as_ptr(&v).cast::<()>() as u64;
    let (msg, data) = d.effects.named("volcano_control")[0].finish.get().expect("a finish message");
    assert_eq!((msg, data), (<msg::VolcanoEffectDone as MessageId>::ID, address.trunc::<u32>()), "{notify}");
    d.w.send(<msg::VolcanoEffectDone as MessageId>::ID, Msg::new().data(1, u64::from(data)));
    assert_eq!(v.get_state().0, 8, "instance at {address:#x}: {compare} (the low 32 bits, see the doc)");
}
