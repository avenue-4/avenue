use super::*;
use std::cell::Cell;
use std::cell::RefCell;
use std::ffi::c_void;

/// Fake VisualEffectInterface: logs Start/Stop and keeps a started flag.
struct FakeEffect {
    id: &'static str,
    started: Cell<bool>,
    log: Rc<RefCell<Vec<String>>>,
}
impl Object for FakeEffect {}
impl VisualEffectInterface for FakeEffect {
    fn start(&self, t: VisualEffectTransitionType) {
        self.log.borrow_mut().push(format!("{}.start({})", self.id, t.0));
        self.started.set(true);
    }
    fn stop(&self, t: VisualEffectTransitionType) {
        self.log.borrow_mut().push(format!("{}.stop({})", self.id, t.0));
        self.started.set(false);
    }
    fn is_started(&self) -> bool {
        self.started.get()
    }
    fn is_stopping(&self) -> bool {
        false
    }
    fn set_effect_transform(&self, _: &Transform) {}
    fn set_source_transform(&self, _: &Transform) {}
    fn set_model_from_occupant(&self, _: Option<&Rc<dyn OccupantInterface>>) -> i32 {
        0
    }
    fn set_finish_notify_message(&self, _: u32, _: u32) {}
    fn set_vector_params(&self, _: VisualEffectParamType, _: &[Vector3]) -> bool {
        true
    }
    fn set_float_params(&self, _: VisualEffectParamType, _: &[f32]) -> bool {
        true
    }
    fn set_void_params(&self, _: VisualEffectParamType, _: &[*mut c_void]) -> bool {
        true
    }
    fn get_effect_transform(&self, _: &mut Transform) -> bool {
        true
    }
    fn get_source_transform(&self, _: &mut Transform) -> bool {
        true
    }
    fn add_component_effect(&self, _: Option<&Rc<dyn ComponentEffect>>, _: Option<&Transform>) -> bool {
        true
    }
    fn check_effect_flag(&self, _: u32) -> bool {
        false
    }
}

/// Three entries (map keys b, a, c; effect names in mixed case), one without effect, and the log.
fn fixture(started: [bool; 3]) -> (ModelRegEffects, Rc<RefCell<Vec<String>>>) {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut m = ModelRegEffects::new();
    for (i, (key, id, name)) in
        [("b", "e1", "Smoke"), ("a", "e0", "steam"), ("c", "e2", "SMOKE")].into_iter().enumerate()
    {
        let effect: Rc<dyn VisualEffectInterface> =
            Rc::new(FakeEffect { id, started: Cell::new(started[i]), log: log.clone() });
        m.effects.insert(key.into(), RegEffect { effect: Some(effect), reg_points: None, name: name.into() });
    }
    m.effects.insert("d".into(), RegEffect::default());
    (m, log)
}

fn take(log: &RefCell<Vec<String>>) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

/// Entries are visited in `std::string` key order. `StartAllEffects` starts only the stopped effects, and `StopAllEffects` stops only the started ones. Entries without an effect are skipped.
#[test]
fn start_stop_all() {
    let (mut m, log) = fixture([true, false, false]);
    m.start_all_effects(VisualEffectTransitionType(2));
    assert_eq!(take(&log), ["e0.start(2)", "e2.start(2)"]);
    m.stop_all_effects(VisualEffectTransitionType(1));
    assert_eq!(take(&log), ["e0.stop(1)", "e1.stop(1)", "e2.stop(1)"]);
}

/// `StartNamedEffects` matches the effect name case-insensitively and starts an effect even if it is already started. `StopNamedEffects` only stops effects that are currently started. Toggle flips each matching effect's state.
#[test]
fn named_effects() {
    let (mut m, log) = fixture([true, false, false]);
    assert!(m.start_named_effects(&EngineString::from_str("smoke"), VisualEffectTransitionType(0), false));
    assert_eq!(take(&log), ["e1.start(0)", "e2.start(0)"]);
    assert!(!m.start_named_effects(&EngineString::from_str("fire"), VisualEffectTransitionType(0), false));
    assert_eq!(take(&log), [] as [std::string::String; 0]);
    m.stop_named_effects(&EngineString::from_str("STEAM"), VisualEffectTransitionType(1));
    assert!(take(&log).is_empty(), "e0 is not started");
    m.stop_named_effects(&EngineString::from_str("Smoke"), VisualEffectTransitionType(1));
    assert_eq!(take(&log), ["e1.stop(1)", "e2.stop(1)"]);
    m.effects.get("c").unwrap().effect.as_ref().unwrap().start(VisualEffectTransitionType(0));
    take(&log);
    m.toggle_named_effects(&EngineString::from_str("smoke"), VisualEffectTransitionType(2), false);
    assert_eq!(take(&log), ["e1.start(2)", "e2.stop(2)"]);
}

/// `ClearEffectsList` stops every effect in map order, then empties the map. `RemoveRegEffect` stops the effect and erases it. `FindRegEffect` looks up the key, not the name.
#[test]
fn find_remove_clear() {
    let (mut m, log) = fixture([false; 3]);
    assert!(m.find_reg_effect(&EngineString::from_str("a")).is_some());
    assert!(m.find_reg_effect(&EngineString::from_str("steam")).is_none());
    assert!(m.find_reg_effect(&EngineString::from_str("d")).is_none());
    m.remove_reg_effect(&EngineString::from_str("b"));
    assert_eq!(take(&log), ["e1.stop(1)"]);
    assert!(!m.effects.contains_key("b"));
    m.remove_reg_effect(&EngineString::from_str("zz"));
    m.clear_effects_list();
    assert_eq!(take(&log), ["e0.stop(0)", "e2.stop(0)"]);
    assert!(m.effects.is_empty());
}

/// Without a model, `Update` and `GetCurrentEffects` return immediately. `GetCurrentEffects` still empties the vector first and returns false. Shutdown stops everything with `Stop(0)`.
#[test]
fn no_model() {
    let (mut m, log) = fixture([true; 3]);
    assert!(m.update());
    assert!(m.update_with(&Vector3::default(), &Vector3::new(1.0, 2.0, 3.0), 2.0));
    let mut out = vec![CurrentEffectItem { effect: None, transform: Transform::default() }];
    assert!(!m.get_current_effects(&mut out));
    assert!(out.is_empty());
    assert!(m.init());
    assert!(m.shutdown());
    assert_eq!(take(&log), ["e0.stop(0)", "e1.stop(0)", "e2.stop(0)"]);
}

/// Name rules for `InitEffectsList`: the prefix is the three-byte string "fx_", matched case-sensitively with `BeginsWith`. The "<digit>..._" strip applies only when the first character after the prefix is a digit.
#[test]
fn reg_effect_names() {
    assert_eq!(K_REG_EFFECT_PREFIX.as_bytes(), [0x66, 0x78, 0x5f]);
    assert_eq!(reg_effect_name("fx_smoke").as_deref(), Some("smoke"));
    assert_eq!(reg_effect_name("fx_1_smoke").as_deref(), Some("smoke"));
    assert_eq!(reg_effect_name("fx_12a_b_c").as_deref(), Some("b_c"));
    assert_eq!(reg_effect_name("fx_1smoke").as_deref(), Some("1smoke"));
    assert_eq!(reg_effect_name("fx_a_b").as_deref(), Some("a_b"));
    assert_eq!(reg_effect_name("fx_").as_deref(), Some(""));
    assert_eq!(reg_effect_name("FX_smoke"), None);
    assert_eq!(reg_effect_name("smoke"), None);
}
