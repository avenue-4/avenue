//! tControllerTemplate as the automata interfaces pass it (`Rc<tControllerTemplate>`): the
//! base record, the derived part in `ext`, and the in-place import through `Rc::get_mut`.
use super::*;

#[test]
fn default_is_the_zeroed_base_part() {
    let t = tControllerTemplate::default();
    assert_eq!(t.name.as_str(), "");
    assert_eq!((t.controller_type, t.class_id, t.day_mask, t.capacity, t.flags), (0, 0, 0, 0, 0));
    assert_eq!((t.radius, t.lifetime, t.anim_length, t.exclusion_radius), (0.0, 0.0, 0.0, 0.0));
    assert!(t.behavior_templates.is_empty() && t.triggers_on.is_empty() && t.triggers_off.is_empty());
    assert!(t.sfx.is_empty() && t.excluded_states.is_empty());
    assert!(t.ext.is_none());
}

#[test]
fn shared_record_and_derived_part() {
    let part = GeneratorTemplateExt { range_min: 5, ..Default::default() };
    let mut rc =
        Rc::new(tControllerTemplate { ext: Some(ControllerTemplateExt::Generator(part)), ..Default::default() });
    // The importers write through the map's only pointer.
    let t = Rc::get_mut(&mut rc).expect("only the map holds it");
    t.controller_type = 0x6a1628ba;
    t.capacity = 3;
    let held = rc.clone();
    assert!(Rc::get_mut(&mut rc).is_none(), "shared once a controller holds it");
    assert_eq!(held.controller_type, 0x6a1628ba);
    assert_eq!(held.capacity, 3);
    let f130 = match &held.ext {
        Some(ControllerTemplateExt::Generator(g)) => Some(g.range_min),
        _ => None,
    };
    assert_eq!(f130, Some(5));
}
