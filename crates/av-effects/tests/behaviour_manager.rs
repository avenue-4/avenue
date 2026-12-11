//! Behaviour tests of the effects manager as the game reaches it: the effect names and priorities
//! of its collection, `CreateVisualEffect` by name and by binding, and the visual effects
//! it hands out. Through the test facade only (docs/CONTRACT-TESTS.md); the inventory is
//! tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_EFFECTS_MANAGER: u32 = 0x4982_2f75;

fn world() -> World {
    World::builder().classes(av_effects::CLASSES).no_resources().build()
}

/// The render properties with every switch off (`NewParticlesEffect` reads property 25, the vertex buffer extension).
struct Props;
impl Object for Props {}
impl FakeRenderPropertiesInterface for Props {
    fn bool_value(&self, _id: u32) -> bool {
        false
    }
}

/// A 64 x 64 cell terrain of 16 m cells: what a particle system's Init reads.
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
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
}

fn manager(w: &World) -> Rc<dyn EffectsManagerInterface> {
    w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager")
}

fn collection(w: &World, m: &Rc<dyn EffectsManagerInterface>) -> Rc<dyn EffectsCollectionInterface> {
    w.role::<dyn EffectsCollectionInterface, _>(m)
        .expect("cSC4EffectsManager answers cISC4EffectsCollection (this+0xd0)")
}

/// An effect description with the flags word and the priority given.
fn effect(flags: u64, priority: u32) -> FxEffectDescription {
    FxEffectDescription { id: flags, value: priority, ..Default::default() }
}

fn create(m: &Rc<dyn EffectsManagerInterface>, name: &str) -> Option<Rc<dyn VisualEffectInterface>> {
    let mut out = None;
    if m.create_visual_effect_by_name(name, &mut out) {
        assert!(out.is_some(), "a true CreateVisualEffect stores the effect");
        out
    } else {
        assert!(out.is_none(), "a false CreateVisualEffect stores nothing");
        None
    }
}

/// Behaviour: the manager answers a query for the collection interface with its collection base, and for the maps interface only once Init has made the maps. It also answers for the manager and unknown interfaces.
/// Why: the effects parser asks the manager for its collection so it can add the descriptions of every script it parses.
#[test]
fn the_manager_answers_its_collection_face() {
    let qi = original!("cSC4EffectsManager::InterfaceLookup", "0xc97cf5ce answers this+0xd0, the collection");
    let maps =
        original!("cSC4EffectsManager::InterfaceLookup", "0x0a5eaa1a goes to the maps +0x1060, null before Init");
    let w = world();
    let m = manager(&w);
    assert!(w.role::<dyn EffectsCollectionInterface, _>(&m).is_some(), "{qi}");
    assert!(w.role::<dyn Object, _>(&m).is_some(), "{qi}");
    assert!(w.role::<dyn EffectMapsInterface, _>(&m).is_none(), "{maps}");
    assert!(m.get_effect_maps().is_none(), "{maps}");
}

/// Behaviour: effect names are case-insensitive. Adding a description lowers the name it is filed under, and `HasVisualEffect` and `CreateVisualEffect` lower the name they look up.
/// Why: the exemplars name their effects in mixed case ("`Fire_Large`", "`fire_large`"); the effects scripts and the resources file them in whatever case they were written.
#[test]
fn effect_names_are_case_insensitive() {
    let add = original!("cSC4EffectsCollection::AddEffectDescription", "the key is lowered");
    let has = original!("cSC4EffectsManager::HasVisualEffect", "the name looked up is lowered");
    let w = world();
    let m = manager(&w);
    let c = collection(&w, &m);
    c.add_effect_description("Smoke_Plume", &effect(0, 1));
    assert!(m.has_visual_effect("smoke_plume"), "{add} {has}");
    assert!(m.has_visual_effect("SMOKE_PLUME"), "{add} {has}");
    assert!(create(&m, "sMoKe_pLuMe").is_some(), "{add}");
    assert!(!m.has_visual_effect("smoke"), "{has}");
}

/// Behaviour: a null or empty name is never an effect: `HasVisualEffect` answers false and `CreateVisualEffect` fails without storing anything. An unknown name fails too.
/// Why: occupants whose exemplar has no effect name ask with an empty string.
#[test]
fn empty_and_unknown_names_make_no_effect() {
    let empty = original!("cSC4EffectsManager::HasVisualEffect", "an empty name answers 0");
    let unknown = original!("cSC4EffectsManager::CreateVisualEffect", "no description of the name: 0");
    let w = world();
    let m = manager(&w);
    collection(&w, &m).add_effect_description("x", &effect(0, 1));
    assert!(!m.has_visual_effect(""), "{empty}");
    assert!(create(&m, "").is_none(), "{empty}");
    assert!(create(&m, "y").is_none(), "{unknown}");
}

/// Behaviour: of the descriptions filed under one name, `CreateVisualEffect` takes the one of the highest priority that is not above the detail level (5 by default). A second description with the same name and priority replaces the first instead of adding one.
/// Why: the shipped effects have low, medium and high versions of one name; the render properties' effect detail picks among them.
#[test]
fn the_best_priority_under_the_detail_level_wins() {
    let pick = original!("cSC4EffectsManager::CreateVisualEffect", "the highest priority <= +0xce4 wins");
    let replace = original!("cSC4EffectsCollection::AddEffectDescription", "same name and priority: overwritten");
    let w = world();
    let m = manager(&w);
    let c = collection(&w, &m);
    // the flags word is the bitset `CheckEffectFlag` tests
    c.add_effect_description("fx", &effect(1 << 1, 1));
    c.add_effect_description("fx", &effect(1 << 2, 1));
    let e = create(&m, "fx").expect("fx");
    assert!(e.check_effect_flag(2) && !e.check_effect_flag(1), "{replace}");
    c.add_effect_description("fx", &effect(1 << 3, 3));
    c.add_effect_description("fx", &effect(1 << 4, 7));
    let e = create(&m, "fx").expect("fx");
    assert!(e.check_effect_flag(3), "{pick}");
    assert!(!e.check_effect_flag(4) && !e.check_effect_flag(2), "{pick}");
}

/// Behaviour: a name whose descriptions are all above the detail level still makes an effect, one with no description. It shows nothing and tests no flag.
/// Why: the caller holds an effect and starts and stops it like any other; on a low detail setting a high-only effect is a silent one, not a failure.
#[test]
fn an_effect_above_the_detail_level_is_silent() {
    let silent =
        original!("cSC4EffectsManager::CreateVisualEffect", "found but no priority fits: an effect with index -1");
    let w = world();
    let m = manager(&w);
    collection(&w, &m).add_effect_description("hi_only", &effect(0x1ff, 9));
    let e = create(&m, "hi_only").expect("{silent}");
    assert!((0..9).all(|f| !e.check_effect_flag(f)), "{silent}");
}

/// Behaviour: `CreateVisualEffect` by (group, instance) uses the bindings gathered by `AddEffectBinding`, keyed by the group and instance pair: a bound pair makes the effect of the bound name, an unbound pair fails.
/// Why: the exemplars of buildings and props name their effects by resource ID, not by name.
#[test]
fn bindings_map_resource_ids_to_effects() {
    let bind = original!("cSC4EffectsCollection::AddEffectBinding", "the (name, ids) pair is kept");
    let by_ids = original!("cSC4EffectsManager::CreateVisualEffect", "the ids are looked up in +0xf60");
    let w = world();
    let m = manager(&w);
    let c = collection(&w, &m);
    c.begin_collection();
    // one camera height: EndCollection then reads no zoom (`(n - 1) != 0` asks SL::spViewUtilities)
    c.set_camera_params(&CameraParameters { zoom_heights: vec![1.0], raw_words: [0; 4] });
    c.add_effect_description("bound_fx", &effect(1 << 5, 1));
    c.add_effect_binding("bound_fx", 0x1234, 0x5678);
    c.end_collection();
    let mut out = None;
    assert!(m.create_visual_effect_by_ids(0x1234, 0x5678, &mut out), "{bind} {by_ids}");
    assert!(out.expect("bound").check_effect_flag(5), "{by_ids}");
    let mut none = None;
    assert!(!m.create_visual_effect_by_ids(0x5678, 0x1234, &mut none), "{by_ids}");
    assert!(none.is_none(), "{by_ids}");
}

/// Behaviour: a visual effect starts as started and not stopping. Stop with the hard transition (1) or the immediate one (2) clears "started" at once. Stop(0) takes the description's flag 2 (soft-stop off) as hard; otherwise the effect stays started and stopping until its components finish.
/// Why: occupants stop their smoke softly (it fades out) and the bulldozer stops effects hard.
#[test]
fn stop_transitions_clear_started_or_set_stopping() {
    let start = original!("cSC4VisualEffect::Start", "isStarted = 1, isStopping = 0");
    let stop = original!("cSC4VisualEffect::Stop", "0: soft unless flag 2; 1, 2: hard");
    let w = world();
    let m = manager(&w);
    let c = collection(&w, &m);
    c.add_effect_description("soft", &effect(0, 1));
    c.add_effect_description("hard", &effect(1 << 2, 1));
    let soft = create(&m, "soft").expect("soft");
    assert!(!soft.is_started() && !soft.is_stopping(), "{start}");
    soft.start(VisualEffectTransitionType::SOFT);
    assert!(soft.is_started() && !soft.is_stopping(), "{start}");
    soft.stop(VisualEffectTransitionType::SOFT);
    assert!(soft.is_started() && soft.is_stopping(), "{stop}");
    soft.start(VisualEffectTransitionType::SOFT);
    assert!(soft.is_started() && !soft.is_stopping(), "{start}");
    soft.stop(VisualEffectTransitionType::HARD);
    assert!(!soft.is_started() && !soft.is_stopping(), "{stop}");
    soft.start(VisualEffectTransitionType::IMMEDIATE);
    soft.stop(VisualEffectTransitionType::IMMEDIATE);
    assert!(!soft.is_started() && !soft.is_stopping(), "{stop}");

    let hard = create(&m, "hard").expect("hard");
    hard.start(VisualEffectTransitionType::SOFT);
    hard.stop(VisualEffectTransitionType::SOFT);
    assert!(!hard.is_started() && !hard.is_stopping(), "{stop}");
}

/// Behaviour: the tallest building altitude starts at 0.
/// Why: the camera effects clamp their height above it.
#[test]
fn the_tallest_building_altitude_starts_at_zero() {
    let alt = original!("cSC4EffectsManager::GetTallestBuildingAltitude", "+0x106c");
    let w = world();
    assert_eq!(manager(&w).get_tallest_building_altitude(), 0.0, "{alt}");
}

/// Behaviour: the stats line counts the visual effects: "A" the active list, "F" the free slots, "T" every effect of the pool. A created effect that has a description is active at once.
/// Why: the effects debug display (the `effect` cheat's stats) reads it to find leaking effects.
#[test]
fn the_stats_line_counts_the_pool() {
    let stats = original!("cSC4EffectsManager::GetStatsString", "A = +0xd18, F = +0xd30, T = the pool +0xce8");
    let w = world();
    let m = manager(&w);
    let line = |m: &Rc<dyn EffectsManagerInterface>| {
        let mut s = EngineString::default();
        m.get_stats_string(&mut s);
        s.as_str().to_owned()
    };
    assert!(line(&m).starts_with("Active effects: N/0 A/0 F/0 T/0, decals: N/0 A/0 F/0"), "{stats}");
    collection(&w, &m).add_effect_description("fx", &effect(0, 1));
    let _a = create(&m, "fx").expect("fx");
    let _b = create(&m, "fx").expect("fx");
    assert!(line(&m).starts_with("Active effects: N/0 A/2 F/0 T/2,"), "{stats}: {}", line(&m));
}

/// Behaviour: a visual effect is made of its description's components. A particles record names a particle description of the collection, and `CreateVisualEffect` makes a particle system for it. Starting the effect starts each component before the effect is marked started, so the system is started too, and the stats count it among the particle systems.
/// Why: every smoke, fire and dust effect of the city is particles under a visual effect.
#[test]
fn an_effect_starts_its_particle_components() {
    let comp = original!(
        "cSC4EffectsManager::CreateComponentFromDescription",
        "type 0: a particles effect of the description"
    );
    let start = original!("cSC4VisualEffect::Start", "every component's Start");
    let w = World::builder()
        .classes(av_effects::CLASSES)
        .no_resources()
        .terrain_map(Rc::new(Terrain))
        .render_properties(Rc::new(Props))
        .build();
    let m = manager(&w);
    let c = collection(&w, &m);
    c.add_particle_description("smoke_p", &FxParticlesDescription::default());
    // `f60` and `f61`: the zoom range [min, max) the component shows in; `f62`: the number of particle systems it makes.
    let rec = DescriptionRec {
        name: "smoke_p".into(),
        byte_18: 0,
        byte_60: 0,
        byte_61: 6,
        word_62: 1,
        int_7c: -1,
        ..Default::default()
    };
    c.add_effect_description("smoke", &FxEffectDescription { value: 1, descriptions: vec![rec], ..Default::default() });
    let e = create(&m, "smoke").expect("smoke");
    e.start(VisualEffectTransitionType::SOFT);
    assert!(e.is_started(), "{start}");
    let mut s = EngineString::default();
    m.get_stats_string(&mut s);
    assert!(s.as_str().contains("particle systems: N/0 A/1"), "{comp} {start}: {}", s.as_str());
}
