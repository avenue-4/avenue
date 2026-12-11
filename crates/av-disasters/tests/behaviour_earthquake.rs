//! Behaviour tests of the earthquake (DisasterManagerEarthquake,
//! DisasterInstanceEarthquake) through the test facade only (docs/CONTRACT-TESTS.md): the
//! real layer and earthquake classes, fakes by interface around them. Inventory:
//! tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_DISASTER_LAYER: u32 = 0x61f6_abf5;
const CLSID_EARTHQUAKE_MANAGER: u32 = 0x0a08_6bd3;
const EARTHQUAKE_ID: u32 = 0x4296_3812;

/// A flat terrain that counts its long operations.
#[derive(Default)]
struct Terrain {
    long_ops: Cell<u32>,
}
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
}
impl FakeTerrainInterface for Terrain {
    fn begin_long_terrain_operation(&self) {
        self.long_ops.set(self.long_ops.get() + 1);
    }
}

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

/// An effects manager that records the names and makes no effect.
#[derive(Default)]
struct Effects(RefCell<Vec<String>>);
impl Object for Effects {}
impl FakeEffectsManagerInterface for Effects {
    fn create_visual_effect_by_name(&self, name: &str, out_effect: &mut Option<Rc<dyn VisualEffectInterface>>) -> bool {
        self.0.borrow_mut().push(name.to_string());
        *out_effect = None;
        false
    }
}

/// Behaviour: an earthquake started at a point outside the city starts at the nearest point inside it (each coordinate clamped to [0, size - 1]); its cell is the disaster's location, the disaster begins, the instance joins the animation ticks at priority 192, the "`QuakeStart`" effect plays at the epicentre, and the manager moves it straight to the deformation: the two "Quaker" effects and a long terrain operation. Its phase is always 1.
/// Start-up: the instance is created and added to the manager's list. Unless the manager is already in state 2, a per-instance value is reset to 0, the manager enters state 2, and the deformation starts.
/// Initialisation: the largest valid index on each axis is the city size minus one. Negative coordinates become 0 and coordinates past the maximum become the maximum. The fault line is computed, the instance is added to the tick list at priority 192, the "`QuakeStart`" effect is created, the epicentre is converted to a cell, that location is registered with the disaster system, and the disaster is marked as begun.
/// Deformation: two "Quaker" effects play and the terrain's long operation begins. Phase: always 1.
/// Why: the earthquake tool can be dragged past the city's edge; the quake must happen on the map and pause the game while the ground shakes.
#[test]
fn an_earthquake_starts_on_the_map_and_shakes_at_once() {
    let start = original!(
        "cSC4DisasterManagerEarthquake::AttemptDisasterStart",
        "new, AddInstanceToList, Init(x, z), state 2 and StartDeformation"
    );
    let clamp = original!(
        "cSC4DisasterInstanceEarthquake::Init",
        "epicentre clamped to [0, size - 1]; ATM 192; QuakeStart; location of its cell; DisasterHasBegun"
    );
    let deform = original!(
        "cSC4DisasterInstanceEarthquake::StartDeformation",
        "two Quaker effects and BeginLongTerrainOperation"
    );
    let phase = original!("cSC4DisasterInstanceEarthquake::GetPhase", "return 1");
    let classes: Vec<Class> = av_disasters::CLASSES
        .iter()
        .filter(|c| c.clsid == CLSID_DISASTER_LAYER || c.clsid == CLSID_EARTHQUAKE_MANAGER)
        .copied()
        .collect();
    let sim = FakeSimulator::new().rc();
    let terrain = Rc::new(Terrain::default());
    let effects = Rc::new(Effects::default());
    let city = FakeCity::new().with_size(1024.0, 1024.0).with_simulator(sim.clone()).rc();
    *city.terrain.borrow_mut() = Some(terrain.clone());
    *city.effects_manager.borrow_mut() = Some(effects.clone());
    let atm = FakeAnimationTickManager::rc();
    let w = World::builder()
        .classes(&classes)
        .city(city.clone())
        .simulator(sim.clone())
        .sc4(Rc::new(App))
        .service::<dyn AnimationTickManagerInterface>(SERVICE_ANIMATION_TICK_MANAGER, atm.clone())
        .no_resources()
        .bus()
        .build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    *city.disaster_layer.borrow_mut() = Some(layer.clone());
    assert!(layer.init());
    let m = layer.get_disaster_manager(EARTHQUAKE_ID).expect("earthquake manager");

    assert!(m.attempt_disaster_start_at(-40, 5000), "{start}");
    let quakes = m.get_instances();
    assert_eq!(quakes.len(), 1, "{start}");
    assert_eq!(quakes[0].get_phase(), 1, "{phase}");
    let mut inst = None;
    let (mut x, mut z) = (-1, -1);
    assert!(layer.get_disaster_location_by_index(0, &mut inst, Some(&mut x), Some(&mut z)), "{clamp}");
    assert_eq!((x, z), (0, 1023 / 16), "the epicentre (0, 1023): {clamp}");
    assert_eq!(w.sent().iter().filter(|s| s.id == <msg::DisasterBegun as MessageId>::ID).count(), 1, "{clamp}");
    assert_eq!(sim.emergency_pauses.get(), 1, "{clamp}");
    assert_eq!(atm.priorities(), vec![192], "{clamp}");
    assert_eq!(*effects.0.borrow(), vec!["QuakeStart", "Quaker", "Quaker"], "{clamp}: {deform}");
    assert_eq!(terrain.long_ops.get(), 1, "{deform}");

    // the city shutdown while the World is current (the instance's Shutdown reads spCity)
    layer.shutdown();
    atm.targets.borrow_mut().clear();
    drop((quakes, inst, m, layer));
}
