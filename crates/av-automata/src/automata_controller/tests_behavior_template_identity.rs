//! Returns the first entry in the template's behavior table whose distance is at least the requested one. The returned pointer refers to the table's own entry, not a copy.
//! The automaton keeps that pointer in its state for as long as the state runs, and the random-walk tick reads through it on every pause. A copy dropped after pushing the behavior left the pointer reading freed memory, and the pedestrian soak hung in the random-walk tick.
use super::*;

fn behavior(state: u32, dist: f32) -> tBehaviorTemplate {
    let mut b = tBehaviorTemplate::new();
    b.qword_0 = u64::from(state) | u64::from(dist.to_bits()) << 32;
    b
}

#[test]
fn the_table_entry_itself_is_returned() {
    let at = AutomataAttractor::new();
    let mut t = ControllerTemplate::new_attractor();
    t.behavior_templates = vec![Rc::new(behavior(11, 5.0)), Rc::new(behavior(12, 50.0))];
    let rc: Rc<tControllerTemplate> = Rc::new(t);
    *at.base.template.borrow_mut() = Some(rc.clone());
    let p = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    let near = at.base.get_behavior_template(&*at, 3.0, &p).expect("the 5.0 entry");
    assert!(Rc::ptr_eq(&near, &rc.behavior_templates[0]));
    let far = at.base.get_behavior_template(&*at, 10.0, &p).expect("the 50.0 entry");
    assert!(Rc::ptr_eq(&far, &rc.behavior_templates[1]));
    assert!(at.base.get_behavior_template(&*at, 100.0, &p).is_none());
    // The returned template outlives the call: the automaton's raw pointer stays valid.
    let raw = &raw const *near;
    drop(near);
    // SAFETY: the table (rc) still owns the entry.
    assert_eq!(unsafe { (*raw).float_68 }, 10.0);
}
