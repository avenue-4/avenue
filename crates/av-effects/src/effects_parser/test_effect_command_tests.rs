//! Exercises `Parse` against generated fakes of the manager, the effect and `SL::spTerrain`, covering the three position forms, the two transforms (flag bytes and scale), the optional params and the transition.
use super::*;

thread_local! {
    /// Calls the stubs below received, one line each.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
fn record(line: String) {
    LOG.with(|l| l.borrow_mut().push(line));
}
fn log_take() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut())).join("\n")
}

/// A terrain whose altitude is always 37.5.
struct StubTerrain;
impl Object for StubTerrain {}
impl FakeTerrainInterface for StubTerrain {}
impl FakeTerrainMapInterface for StubTerrain {
    fn get_altitude(&self, x: f32, z: f32) -> f32 {
        record(format!("ter.GetAltitude({x},{z})"));
        37.5
    }
}

/// A visual effect that keeps the two transforms it receives and logs the param setters.
struct StubEffect {
    source: RefCell<Option<Xf>>,
    effect: RefCell<Option<Xf>>,
}
impl Object for StubEffect {}
impl FakeVisualEffectInterface for StubEffect {
    fn set_source_transform(&self, t: &Transform) {
        *self.source.borrow_mut() = Some(xf(t));
    }
    fn set_effect_transform(&self, t: &Transform) {
        *self.effect.borrow_mut() = Some(xf(t));
    }
    fn set_float_params(&self, p: VisualEffectParamType, _v: &[f32]) -> bool {
        record(format!("eff.SetFloatParams(0x{:x},", p.0));
        true
    }
    fn set_vector_params(&self, p: VisualEffectParamType, _v: &[Vector3]) -> bool {
        record(format!("eff.SetVectorParams(0x{:x},", p.0));
        true
    }
}

/// A manager that knows the effect name or not, and hands out the stub effect when `create` is set.
struct StubManager {
    has: bool,
    create: bool,
    effect: Rc<StubEffect>,
}
impl Object for StubManager {}
impl FakeEffectsManagerInterface for StubManager {
    fn has_visual_effect(&self, _name: &str) -> bool {
        self.has
    }
    fn create_visual_effect_by_name(&self, _name: &str, out: &mut Option<Rc<dyn VisualEffectInterface>>) -> bool {
        record("mgr.CreateVisualEffect(".to_string());
        *out = Some(self.effect.clone());
        self.create
    }
}

fn args(v: &[&str]) -> Vec<EngineString> {
    v.iter().map(|s| EngineString::from_str(s)).collect()
}

/// (f0, f1, rotation diagonal and off-diagonal sum, f28) of a transform the effect received.
type Xf = (u8, u8, [f32; 3], f32, [f32; 4]);
fn xf(t: &Transform) -> Xf {
    let r = &t.rot.rows;
    let off = r[0].y + r[0].z + r[1].x + r[1].z + r[2].x + r[2].y;
    (t.generation, t.flags, [r[0].x, r[1].y, r[2].z], off, t.trans_scale)
}

struct Run {
    result: Result<(), ParseError>,
    source: Option<Xf>,
    effect: Option<Xf>,
    log: String,
    tests: usize,
    transitions: Vec<u32>,
}

fn run(words: &[&str], has: bool, create: bool) -> Run {
    let eff = Rc::new(StubEffect { source: RefCell::new(None), effect: RefCell::new(None) });
    ctx().set_terrain(Some(Rc::new(StubTerrain) as Rc<dyn TerrainInterface>));
    let mgr = Rc::new(StubManager { has, create, effect: eff.clone() });
    let p = EffectsParser::new();
    *p.manager.borrow_mut() = Some(mgr as Rc<dyn EffectsManagerInterface>);
    let _ = log_take();
    let result = TestEffectCommand::new().parse_t(&mut args(words), &p);
    let log = log_take();
    ctx().set_terrain(None);
    let source = *eff.source.borrow();
    let effect = *eff.effect.borrow();
    let tests = p.test_effects.borrow().len();
    let transitions = p.test_effect_transitions.borrow().clone();
    Run { result, source, effect, log, tests, transitions }
}

#[test]
fn default_position_and_identity_transforms() {
    let r = run(&["testEffect", "fire"], true, true);
    assert!(r.result.is_ok());
    assert_eq!(r.source, Some((2, 1, [1.0; 3], 0.0, [512.0, 100.0, 512.0, 1.0])));
    assert_eq!(r.effect, Some((5, 1, [1.0; 3], 0.0, [0.0, 0.0, 0.0, 1.0])));
    assert_eq!(r.tests, 1);
    assert_eq!(r.transitions, vec![0]);
    assert!(!r.log.contains("SetFloatParams") && !r.log.contains("SetVectorParams"), "{}", r.log);
    assert!(!r.log.contains("ter."), "{}", r.log);
}

/// The position words end in `#`. Without one, `count_arguments` reads past `kCloseBrackets` and panics.
#[test]
fn vector3_position_switches_and_hard() {
    let r = run(
        &[
            "testEffect",
            "fire",
            "1 2 3 #",
            "-sourceScale",
            "2",
            "-scale",
            "0.5",
            "-trans",
            "4 5 6",
            "-speed",
            "1.5",
            "-target",
            "7 8 9",
            "-hard",
        ],
        true,
        true,
    );
    assert!(r.result.is_ok());
    assert_eq!(r.source, Some((2, 3, [1.0; 3], 0.0, [1.0, 2.0, 3.0, 2.0])));
    assert_eq!(r.effect, Some((5, 3, [1.0; 3], 0.0, [4.0, 5.0, 6.0, 0.5])));
    assert!(r.log.contains("eff.SetFloatParams(0x0,"), "{}", r.log);
    assert!(r.log.contains("eff.SetVectorParams(0x5,"), "{}", r.log);
    assert_eq!(r.transitions, vec![1]);
}

/// Two numbers: (x, GetAltitude(x, z) + 4, z).
#[test]
fn vector2_position_uses_terrain_altitude() {
    let r = run(&["testEffect", "fire", "10 20 #"], true, true);
    assert!(r.result.is_ok());
    assert!(r.log.contains("ter.GetAltitude(10,20)"), "{}", r.log);
    assert_eq!(r.source.unwrap().4, [10.0, 41.5, 20.0, 1.0]);
}

#[test]
fn unknown_effect_and_failed_create() {
    let r = run(&["testEffect", "nope"], false, true);
    assert_eq!(r.result.unwrap_err().message, "No such effect");
    assert!(!r.log.contains("CreateVisualEffect"));
    let r = run(&["testEffect", "fire", "-hard"], true, false);
    assert!(r.result.is_ok());
    assert_eq!(r.tests, 0);
    assert!(r.source.is_none() && r.effect.is_none());
    assert_eq!(r.transitions, [] as [u32; 0]);
}
