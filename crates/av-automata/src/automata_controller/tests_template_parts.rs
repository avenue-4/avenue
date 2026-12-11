//! The `tControllerTemplate` record from av_iface, with av_automata's derived parts: the `tTemplate` constructors (an attractor constructor and a 344-byte generator that creates template instances) and the `ext` each controller reads.
use super::*;

#[test]
fn new_attractor_has_the_attractor_part_only() {
    let t = ControllerTemplate::new_attractor();
    assert!(t.attractor().groups.borrow().is_empty());
    assert!(t.attractor().group_names.borrow().is_empty());
    assert!(!matches!(t.ext, Some(ControllerTemplateExt::Generator(_))));
    assert_eq!((t.controller_type, t.capacity), (0, 0));
}

#[test]
fn new_generator_has_the_generator_part_only() {
    let t = ControllerTemplate::new_generator();
    assert_eq!((t.generator().range_min, t.generator().range_max, t.generator().radius), (0, 0, 0.0));
    assert!(!matches!(t.ext, Some(ControllerTemplateExt::Attractor(_))));
}

#[test]
#[should_panic(expected = "cSC4AutomataGenerator::tTemplate")]
fn generator_of_an_attractor_template_panics() {
    let _ = ControllerTemplate::new_attractor().generator().range_min;
}

#[test]
fn template_of_is_the_record_itself() {
    let mut t = ControllerTemplate::new_attractor();
    t.radius = 12.5;
    t.attractor().groups.borrow_mut().push(0x4002);
    let rc: Rc<tControllerTemplate> = Rc::new(t);
    let r = template_of(&rc);
    assert!(std::ptr::eq(r, &raw const *rc));
    assert_eq!(r.radius, 12.5);
    assert_eq!(*r.attractor().groups.borrow(), vec![0x4002]);
}
