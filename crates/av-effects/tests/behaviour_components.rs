//! Behaviour tests of the components a visual effect is made of, reached as the game reaches
//! them: an effects script parsed into the manager, the effect created by name and started. The
//! services each component calls are fakes by interface. Through the test facade only
//! (docs/CONTRACT-TESTS.md); the inventory is tests/BEHAVIOURS.md.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_EFFECTS_PARSER: u32 = 0xa956_ad14;
const CLSID_EFFECTS_MANAGER: u32 = 0x4982_2f75;

/// The city's camera control: the zoom level and what the camera effect asks of it.
#[derive(Default)]
struct CameraControl {
    zoom: Cell<i32>,
    zooms: RefCell<Vec<f32>>,
    rotations: RefCell<Vec<i32>>,
    targets: RefCell<Vec<[f32; 3]>>,
}
impl Object for CameraControl {}
impl FakeSerializable for CameraControl {}
impl av_api::FakeCameraControlInterface for CameraControl {
    fn get_zoom(&self) -> i32 {
        self.zoom.get()
    }
    fn set_zoom(&self, zoom: f32) -> bool {
        self.zooms.borrow_mut().push(zoom);
        true
    }
    fn set_rotation(&self, rotation: i32) -> bool {
        self.rotations.borrow_mut().push(rotation);
        true
    }
    fn set_view_target_position(&self, position: &Vector3) -> bool {
        self.targets.borrow_mut().push([position.x, position.y, position.z]);
        true
    }
}

/// `SL::spRenderer`: only `GetCameraControl` (slot 16).
struct Renderer(Rc<CameraControl>);
impl Object for Renderer {}
impl FakeRender3DInterface for Renderer {
    fn get_camera_control(&self) -> Option<Rc<CameraControlImpl>> {
        Some(self.0.clone() as Rc<CameraControlImpl>)
    }
}

/// `SL::spRenderProperties`: BoolValue(37), the camera effects switch; everything else off.
struct Props(bool);
impl Object for Props {}
impl FakeRenderPropertiesInterface for Props {
    fn bool_value(&self, id: u32) -> bool {
        id == 37 && self.0
    }
}

struct Setup {
    _w: World,
    camera: Rc<CameraControl>,
    m: Rc<dyn EffectsManagerInterface>,
    p: Rc<dyn EffectsParserInterface>,
}

fn setup(camera_effects: bool, zoom: i32) -> Setup {
    let camera = Rc::new(CameraControl::default());
    camera.zoom.set(zoom);
    let w = World::builder()
        .classes(av_effects::CLASSES)
        .no_resources()
        .renderer(Rc::new(Renderer(camera.clone())))
        .render_properties(Rc::new(Props(camera_effects)))
        .build();
    let p = w.create::<dyn EffectsParserInterface>(CLSID_EFFECTS_PARSER).expect("cISC4EffectsParser");
    let m = w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager");
    p.init();
    p.set_manager(Some(&m));
    Setup { _w: w, camera, m, p }
}

fn parse(p: &dyn EffectsParserInterface, lines: &[&str]) {
    p.parse_begin();
    for l in lines {
        p.parse_command(l);
    }
    p.parse_end_success();
    p.parse_end();
}

/// The scripts give each component `-lodRange 0 5`: the manager's level is 0 until its first `DoZoomChanged`, and `UpdateVisualEffect` makes a component active only inside its range.
fn start(m: &dyn EffectsManagerInterface, name: &str) -> Rc<dyn VisualEffectInterface> {
    let mut out = None;
    assert!(m.create_visual_effect_by_name(name, &mut out), "{name} exists");
    let e = out.expect("a true CreateVisualEffect stores the effect");
    e.start(VisualEffectTransitionType::SOFT);
    e
}

/// Behaviour: a `cameraEffect -zoom n` component zooms the city camera in to n when the camera effects are on and the camera is more than one step out (SetZoom((float)(n - 1)) only when `n - 2 > zoom`); with the render property off, or the camera already close, nothing.
/// Why: the disaster and landmark effects pull the camera close only when the player allows camera effects.
#[test]
fn a_camera_effect_zooms_in_when_camera_effects_are_on() {
    let parsed = original!("cGroupCameraCommand::Parse", "-zoom n: +0x20 = n - 1, flag 1");
    let start_c =
        original!("cSC4CameraEffect::Start", "BoolValue(37), (float)(+0x20 - 1) > zoom, SetZoom((float)+0x20)");
    let script = ["effect cam_fx", "cameraEffect -zoom 5 -lodRange 0 5", "end"];
    let s = setup(true, 1);
    parse(&*s.p, &script);
    start(&*s.m, "cam_fx");
    assert_eq!(*s.camera.zooms.borrow(), vec![4.0], "{parsed} {start_c}");
    let s = setup(true, 3);
    parse(&*s.p, &script);
    start(&*s.m, "cam_fx");
    assert!(s.camera.zooms.borrow().is_empty(), "{start_c}: 3 > 3 is false");
    let s = setup(false, 1);
    parse(&*s.p, &script);
    start(&*s.m, "cam_fx");
    assert!(s.camera.zooms.borrow().is_empty(), "{start_c}: camera effects off");
}

/// Behaviour: `cameraEffect -rotation r` never turns the camera to r: the parser writes the rotation over the zoom byte, so the effect rotates to the byte after it, which is always 0. Kept as a gameplay quirk.
/// Why: keeping this behaviour exactly means a `-rotation` effect turns the camera to the north.
#[test]
fn a_camera_effect_rotation_lands_on_the_zoom_byte() {
    let bug = original!("cGroupCameraCommand::Parse", "the rotation is stored at +0x20, the zoom byte");
    let rot = original!("cSC4CameraEffect::Start", "SetRotation(+0x21)");
    let s = setup(true, 1);
    parse(&*s.p, &["effect turn_fx", "cameraEffect -rotation 2 -lodRange 0 5", "end"]);
    start(&*s.m, "turn_fx");
    assert_eq!(*s.camera.rotations.borrow(), vec![0], "{bug} {rot}");
    assert!(s.camera.zooms.borrow().is_empty(), "{bug}: flag 1 is not set");
}

/// Behaviour: `cameraEffect -target` moves the camera's view target to the effect's position when it starts (the camera effects switch does not apply to it).
/// Why: effects such as the UFO or a disaster centre the view on themselves.
#[test]
fn a_camera_target_effect_moves_the_view_target() {
    let target = original!("cSC4CameraEffect::Start", "flag 4: SetViewTargetPosition(pos), not gated by BoolValue(37)");
    let s = setup(false, 1);
    parse(&*s.p, &["effect look_fx", "cameraEffect -target -lodRange 0 5", "end"]);
    let e = start(&*s.m, "look_fx");
    assert_eq!(s.camera.targets.borrow().len(), 1, "{target}");
    let _ = e;
}

/// `SL::spSS`: the events posted through slot 10 PostEvent(id, d1, d2, d3, d4).
#[derive(Default)]
struct SoundSystem {
    posted: RefCell<Vec<(u32, u32)>>,
}
impl SndSysInterface for SoundSystem {
    fn event_create(
        &self,
        _class: u32,
        _iid: u32,
        _sound_id: u32,
        _a: u32,
        _b: u32,
        _c: u32,
    ) -> Option<Rc<dyn SndEventStd>> {
        unreachable!("EventCreate")
    }
    fn do_event(&self, _event: &Rc<dyn SndEventStd>) -> bool {
        unreachable!("DoEvent")
    }
    fn post_event_data(&self, id: u32, d1: u32, _d2: u32, d3: u32, d4: u32) -> bool {
        assert_eq!((d3, d4), (0, 0));
        self.posted.borrow_mut().push((id, d1));
        true
    }
}

/// Behaviour: a `soundEffect -name n` component posts the start event of the sound id that `soundID n id` registered with the sound system when the effect starts, and the stop event when it stops; without a sound system nothing is posted and the effect still starts.
/// Why: the effects' sounds (fires, explosions, sirens) reach the audio only through these events.
#[test]
fn a_sound_effect_posts_its_sound_to_the_sound_system() {
    let start_s = original!("cSC4SoundEffect::Start", "PostEvent(0xea451903, sound id, this, 0, 0) on SL::spSS");
    let stop_s = original!("cSC4SoundEffect::Stop", "PostEvent(0x6a451908, this, 0, 0, 0)");
    let ss = Rc::new(SoundSystem::default());
    let w = World::builder().classes(av_effects::CLASSES).no_resources().ss(ss.clone()).build();
    let p = w.create::<dyn EffectsParserInterface>(CLSID_EFFECTS_PARSER).expect("cISC4EffectsParser");
    let m = w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager");
    p.init();
    p.set_manager(Some(&m));
    parse(&*p, &["soundID Boom 0x1234", "effect boom_fx", "soundEffect -name boom -lodRange 0 5", "end"]);
    let e = start(&*m, "boom_fx");
    assert_eq!(*ss.posted.borrow(), vec![(0xea45_1903, 0x1234)], "{start_s}");
    e.stop(VisualEffectTransitionType::HARD);
    let posted = ss.posted.borrow().clone();
    assert_eq!(posted.len(), 2, "{stop_s}");
    assert_eq!(posted[1].0, 0x6a45_1908, "{stop_s}");
    drop(w);
    let w = World::builder().classes(av_effects::CLASSES).no_resources().build();
    let p = w.create::<dyn EffectsParserInterface>(CLSID_EFFECTS_PARSER).expect("cISC4EffectsParser");
    let m = w.create::<dyn EffectsManagerInterface>(CLSID_EFFECTS_MANAGER).expect("cISC4EffectsManager");
    p.init();
    p.set_manager(Some(&m));
    parse(&*p, &["soundID Boom 0x1234", "effect boom_fx", "soundEffect -name boom -lodRange 0 5", "end"]);
    let e = start(&*m, "boom_fx");
    assert!(e.is_started(), "{start_s}: without SL::spSS the effect starts silent");
}
