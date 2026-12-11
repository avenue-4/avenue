//! The street-sim object subscribes through the same subobject that the balloon and advisor initialisation run on. The message server therefore holds the street-sim type, and exactly five sim objects in the city remain as the sim type.
use super::*;
use crate::advisor::AdvisorThis;
use framework::message2::MessageTarget2Interface as Ms2Target;

struct T0;
impl TimerStream for T0 {
    fn reset(&mut self) {}
    fn set_units(&mut self, _: u32) {}
    fn set_elapsed_time(&mut self, _: u64) {}
    fn stop(&mut self) {}
    fn start(&mut self) {}
    fn get_units(&self) -> u32 {
        5
    }
    fn get_elapsed_time(&self) -> u64 {
        0
    }
    fn is_timer_running(&self) -> bool {
        false
    }
}

fn street_sim() -> Rc<MyStreetSim> {
    let sim = MySim::blank([Box::new(T0), Box::new(T0), Box::new(T0)]);
    let s = Rc::new_cyclic(|me: &Weak<MyStreetSim>| MyStreetSim {
        me: me.clone(),
        sim,
        travel_type: Cell::new(0),
        empty_landmark_name: RefCell::new(Some(EngineString::new())),
        target: RefCell::new(None),
    });
    s.install_target();
    s
}

/// The census's name of the target type (`census_type_name` = `std::any::type_name`).
fn type_name(t: &dyn Ms2Target) -> &'static str {
    t.census_type_name()
}

#[test]
fn street_sim_subscribes_as_itself() {
    let s = street_sim();
    let t = s.sim.target().expect("this+0x20");
    assert!(type_name(&*t).ends_with("::StreetSimTarget"), "{}", type_name(&*t));
    // Advisor initialisation uses this same subobject, so the test fetches it via `this_target` and expects it to be present.
    let a = s.sim.this_target().expect("this+0x20");
    assert!(Rc::ptr_eq(&t, &a));
}

#[test]
fn plain_my_sim_subscribes_as_my_sim() {
    let sim = MySim::blank([Box::new(T0), Box::new(T0), Box::new(T0)]);
    let t = sim.target().expect("this+0x20");
    assert!(type_name(&*t).ends_with("::MySim"), "{}", type_name(&*t));
}
