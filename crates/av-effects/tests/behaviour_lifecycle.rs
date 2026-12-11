//! Behaviour tests of EffectsManager's Init and Shutdown as the game reaches them: what the
//! manager registers with the services of SL (the message server, the cheat code manager, the
//! renderer) and takes back. Through the test facade only (docs/CONTRACT-TESTS.md); the inventory
//! is tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_EFFECTS_MANAGER: u32 = 0x4982_2f75;

/// The notification types Init adds on `SL::spMS2`, in order.
const INIT_NOTIFICATIONS: [u32; 11] = [
    <msg::PostViewScroll as MessageId>::ID,
    <msg::ViewChanged as MessageId>::ID,
    <msg::EffectsTick as MessageId>::ID,
    <msg::QueryClick as MessageId>::ID,
    <msg::Daily as MessageId>::ID,
    <msg::CityPostInit as MessageId>::ID,
    <msg::CityInitB as MessageId>::ID,
    <msg::CityPreShutdown as MessageId>::ID,
    <msg::EffectsParsed as MessageId>::ID,
    <msg::OccupantInserted as MessageId>::ID,
    <msg::OccupantRemoved as MessageId>::ID,
];
const CHEAT_EFFECT: u32 = 0x4921_ff8e;
const CHEAT_SNOW: u32 = 0x4921_ff8d;
const CHEAT_HEAP_CHECK: u32 = 0x4921_ff8f;

/// A 64 x 64 cell terrain of 16 m cells at sea level 0 (Init's half extents, the maps' Init).
struct Terrain;
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn cell_width(&self) -> f32 {
        16.0
    }
    fn cell_count_x(&self) -> i32 {
        64
    }
    fn cell_count_z(&self) -> i32 {
        64
    }
    fn get_sea_level(&self) -> f32 {
        0.0
    }
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
}

/// The renderer: the view objects added (with the layer and priority) and removed.
#[derive(Default)]
struct Renderer {
    added: RefCell<Vec<(i32, u32)>>,
    removed: Cell<u32>,
}
impl Object for Renderer {}
impl FakeRender3DInterface for Renderer {
    fn get_draw_context(&self) -> Option<Rc<DrawContext>> {
        None
    }
    fn add_view_object(&self, object: Option<&Rc<dyn ViewObject3DInterface>>, layer: i32, priority: u32) -> bool {
        assert!(object.is_some(), "AddViewObject(this+8)");
        self.added.borrow_mut().push((layer, priority));
        true
    }
    fn remove_view_object(&self, object: Option<&Rc<dyn ViewObject3DInterface>>) -> bool {
        assert!(object.is_some(), "RemoveViewObject(this+8)");
        self.removed.set(self.removed.get() + 1);
        true
    }
}

/// The cheat code manager: the codes registered and unregistered, the notifications.
#[derive(Default)]
struct Ccm {
    registered: RefCell<Vec<(u32, String)>>,
    unregistered: RefCell<Vec<u32>>,
    notified: Cell<i32>,
}
impl av_api::sl::FakeCheatCodeManagerInterface for Ccm {
    fn register_cheat_code(&self, id: u32, code: &str) -> bool {
        self.registered.borrow_mut().push((id, code.to_owned()));
        true
    }
    fn unregister_cheat_code(&self, id: u32) -> bool {
        self.unregistered.borrow_mut().push(id);
        true
    }
    fn add_notification2(&self, _target: &TargetRef, id: u32) -> bool {
        assert_eq!(id, 0, "AddNotification(this+0x10, 0)");
        self.notified.set(self.notified.get() + 1);
        true
    }
    fn remove_notification2(&self, _target: &TargetRef, id: u32) -> bool {
        assert_eq!(id, 0, "RemoveNotification(this+0x10, 0)");
        self.notified.set(self.notified.get() - 1);
        true
    }
}

/// ApplicationInterface: only the debug functionality switch (slot 21) and the directories.
struct App(bool);
impl Object for App {}
impl FakeApplicationInterface for App {
    fn get_debug_functionality_enabled(&self) -> bool {
        self.0
    }
    fn get_plugin_directory(&self, _out: &mut EngineString) {}
    fn get_data_directory(&self, _out: &mut EngineString, _index: i32) {}
}

/// `SL::spViewUtilities` at zoom 0, which `EndCollection` reads.
struct ViewUtilities;
impl av_api::Object for ViewUtilities {}
impl FakeViewUtilitiesInterface for ViewUtilities {
    fn zoom(&self) -> i32 {
        0
    }
}

struct Setup {
    w: World,
    renderer: Rc<Renderer>,
    ccm: Rc<Ccm>,
    m: Rc<dyn EffectsManagerInterface>,
}

/// The services Init reaches, no resource manager (`LoadAllEffects` then loads nothing).
fn setup(debug: bool) -> Setup {
    let renderer = Rc::new(Renderer::default());
    let ccm = Rc::new(Ccm::default());
    let w = World::builder()
        .classes(av_effects::CLASSES)
        .bus()
        .terrain_map(Rc::new(Terrain))
        .renderer(renderer.clone())
        .ccm(ccm.clone())
        .sc4(Rc::new(App(debug)))
        .view_utilities(Rc::new(ViewUtilities))
        .build();
    let m = w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager");
    Setup { w, renderer, ccm, m }
}

fn sorted(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable();
    v
}

/// Behaviour: Init registers the manager once: the eleven notifications on `SL::spMS2`, the view object on `SL::spRenderer` (layer 5, priority 1900), the cheat notification and the Effect cheat code on `SL::spCCM` (Snow and `HeapCheck` only with the debug functionality). A second Init does nothing. Shutdown takes every one of them back, in the same order.
/// Why: the manager hears the occupant, zoom, rotation, tick and cheat messages only through these registrations; Shutdown must leave no dangling target on the services.
#[test]
fn init_registers_with_the_services_and_shutdown_takes_it_back() {
    let init = original!("cSC4EffectsManager::Init", "notifications, AddViewObject(5, 1900), RegisterCheatCode");
    let shut = original!("cSC4EffectsManager::Shutdown", "RemoveNotification, UnregisterCheatCode, RemoveViewObject");
    let s = setup(false);
    assert_eq!(s.w.subscriptions(&s.m), [] as [u32; 0]);
    assert!(s.m.init(), "{init}: Init is always true");
    assert_eq!(s.w.subscriptions(&s.m), sorted(INIT_NOTIFICATIONS.to_vec()), "{init}");
    assert_eq!(*s.renderer.added.borrow(), vec![(5, 1900)], "{init}");
    assert_eq!(s.ccm.notified.get(), 1, "{init}");
    assert_eq!(*s.ccm.registered.borrow(), vec![(CHEAT_EFFECT, "Effect".to_owned())], "{init}: no debug functionality");
    assert!(s.m.init(), "{init}");
    assert_eq!(s.renderer.added.borrow().len(), 1, "{init}: +0x2f0 makes Init run once");
    assert!(s.m.shutdown(), "{shut}");
    assert!(s.w.subscriptions(&s.m).is_empty(), "{shut}");
    assert_eq!(s.renderer.removed.get(), 1, "{shut}");
    assert_eq!(s.ccm.notified.get(), 0, "{shut}");
    assert_eq!(*s.ccm.unregistered.borrow(), vec![CHEAT_EFFECT], "{shut}");
    assert!(s.m.shutdown(), "{shut}: not initialized is true");
    assert_eq!(s.renderer.removed.get(), 1, "{shut}: a second Shutdown does nothing");
}

/// Behaviour: with the debug functionality on, Init registers the Effect, Snow and `HeapCheck` cheat codes in that order with their names, and Shutdown unregisters the three.
/// Why: the snow and heap-check cheats are debug tools; a release game only knows "Effect".
#[test]
fn the_debug_cheat_codes_come_with_the_debug_functionality() {
    let init = original!("cSC4EffectsManager::Init", "kSC4CheatCodeSnowString, kSC4CheatCodeHeapCheckString");
    let s = setup(true);
    assert!(s.m.init());
    let want = vec![
        (CHEAT_EFFECT, "Effect".to_owned()),
        (CHEAT_SNOW, "Snow".to_owned()),
        (CHEAT_HEAP_CHECK, "HeapCheck".to_owned()),
    ];
    assert_eq!(*s.ccm.registered.borrow(), want, "{init}");
    assert!(s.m.shutdown());
    assert_eq!(*s.ccm.unregistered.borrow(), vec![CHEAT_EFFECT, CHEAT_SNOW, CHEAT_HEAP_CHECK], "{init}");
}

/// Behaviour: once Init has made the maps, the manager answers the effect-maps interface query, and the maps cover the terrain (64 x 64 cells); Shutdown releases them and the interface goes away.
/// Why: the decal and particle components read the maps through that interface.
#[test]
fn init_makes_the_effect_maps_and_shutdown_drops_them() {
    let qi = original!("cSC4EffectsManager::InterfaceLookup", "0x0a5eaa1a goes to +0x1060");
    let s = setup(false);
    assert!(s.w.role::<dyn EffectMapsInterface, _>(&s.m).is_none(), "{qi}: before Init");
    s.m.init();
    assert!(s.w.role::<dyn EffectMapsInterface, _>(&s.m).is_some(), "{qi}: after Init");
    s.m.shutdown();
    assert!(s.w.role::<dyn EffectMapsInterface, _>(&s.m).is_none(), "{qi}: after Shutdown");
}

/// Behaviour: after Init the effects manager hears the raw ids the registry census found missing at the region point: 0x26d31ec1, 0x26d31ec2, 0x2acd2cf3, 0x66956814, 0x697d01ed (B0149, B0151, B0159, B0164, B0165).
/// The manager exists only because region-screen init runs application-services setup unconditionally.
/// Why: the census compares raw ids, so the check does not go through the catalog names.
#[test]
fn init_subscribes_the_census_raw_ids() {
    let s = setup(false);
    assert!(s.m.init());
    let got = s.w.subscriptions(&s.m);
    for id in [0x26d3_1ec1u32, 0x26d3_1ec2, 0x2acd_2cf3, 0x6695_6814, 0x697d_01ed] {
        assert!(got.contains(&id), "cSC4EffectsManager::Init must subscribe {id:#x}");
    }
}
