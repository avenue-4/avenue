use super::*;
use framework::collections::HashMap;
use std::cell::{Cell, RefCell};

thread_local! {
    pub static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
pub fn log(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}
pub fn take() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// The highway tool: logs every call, answers from its tables.
#[derive(Default)]
pub struct Tool {
    pub test: HashMap<u32, i32>,
    /// (rule, x, z) -> `InsertIsolatedHighwayIntersection`(…, false) answer (default false).
    pub insert: HashMap<(u32, i32, i32), bool>,
    pub cost: Cell<u32>,
    pub reason: Cell<u32>,
    pub reason_text: RefCell<String>,
}
impl IntersectionTool for Tool {
    fn init(&self) -> bool {
        log("tool.Init".into());
        true
    }
    fn shutdown(&self) -> bool {
        log("tool.Shutdown".into());
        true
    }
    fn reset(&self) {
        log("tool.Reset".into());
    }
    fn get_cost_of_solution(&self) -> u32 {
        log("tool.GetCostOfSolution".into());
        self.cost.get()
    }
    fn rule_test(&self, rule: u32, x: i32, z: i32) -> i32 {
        log(format!("tool.Test({rule},{x},{z})"));
        *self.test.get(&rule).unwrap_or(&1)
    }
    fn rule_do_auto_complete(&self, rule: u32, x: i32, z: i32) {
        log(format!("tool.DoAutoComplete({rule},{x},{z})"));
    }
    fn insert_isolated_highway_intersection(&self, x: i32, z: i32, rule: u32, build: bool) -> bool {
        log(format!("tool.Insert({x},{z},{rule},{build})"));
        if build {
            return true;
        }
        *self.insert.get(&(rule, x, z)).unwrap_or(&false)
    }
    fn failure_reason(&self) -> u32 {
        self.reason.get()
    }
    fn get_failure_reason_string(&self, reason: i32, out: &mut EngineString) {
        log(format!("tool.GetFailureReasonString({reason})"));
        *out = EngineString::from_str(&self.reason_text.borrow());
    }
}

/// `SL::spEffectsManager`: `CreateVisualEffect` by name logs the name and hands out `fx`.
pub struct Effects {
    pub fx: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
}
impl Object for Effects {}
impl EffectsManagerInterface for Effects {
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
    fn has_visual_effect(&self, _a0: &str) -> bool {
        unreachable!()
    }
    fn create_visual_effect_by_name(
        &self,
        name: &str,
        out_visual_effect: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) -> bool {
        log(format!("em.CreateVisualEffect({name})"));
        *out_visual_effect = self.fx.borrow().clone();
        out_visual_effect.is_some()
    }
    fn create_visual_effect_by_ids(&self, _a0: u32, _a1: u32, _a2: &mut Option<Rc<dyn VisualEffectInterface>>) -> bool {
        unreachable!()
    }
    fn get_stats_string(&self, _a0: &mut EngineString) {
        unreachable!()
    }
    fn get_effect_maps(&self) -> Option<Rc<dyn EffectMapsInterface>> {
        unreachable!()
    }
    fn get_tallest_building_altitude(&self) -> f32 {
        unreachable!()
    }
}

pub struct Ss;
impl sl::SndSysInterface for Ss {
    fn event_create(&self, _: u32, _: u32, _: u32, _: u32, _: u32, _: u32) -> Option<Rc<dyn sl::SndEventStd>> {
        None
    }
    fn do_event(&self, _: &Rc<dyn sl::SndEventStd>) -> bool {
        false
    }
    fn post_event_data(&self, a: u32, b: u32, c: u32, d: u32, e: u32) -> bool {
        log(format!("ss.PostEvent({a},{b:#x},{c},{d},{e})"));
        false
    }
}

/// A rule with the fields both bodies read.
pub fn rule(
    id: u32,
    fd0: u32,
    fd4: u32,
    name: &str,
    piece: Option<crate::network_intersections::IntPiece>,
) -> crate::network_intersections::IntRule {
    crate::network_intersections::IntRule {
        id,
        value_d0: fd0,
        value_d4: fd4,
        name_bytes: name.as_bytes().to_vec(),
        pieces: piece.into_iter().collect(),
        ..crate::network_intersections::IntRule::default()
    }
}

pub fn set_rules(rules: Vec<crate::network_intersections::IntRule>) {
    with_s_intersection_rules(|m| {
        m.clear();
        for r in rules {
            m.insert(r.id, r);
        }
    });
}
