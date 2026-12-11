//! Covers the controller bounding box: it grows the occupant box by the radius of the concrete controller (a generator answers its own template's radius, e.g. 32 for the landfill's garbage_out), not by the base template's radius (1).
use super::*;

/// A city 1000 x 1000 with flat terrain, so only the radius shapes the box.
struct Flat;
impl BoundingBoxCity for Flat {
    fn size_x(&self) -> f32 {
        1000.0
    }
    fn size_z(&self) -> f32 {
        1000.0
    }
    fn altitudes(&self, _mn: [f32; 2], _mx: [f32; 2]) -> (f32, f32) {
        (0.0, 0.0)
    }
}

/// A generator whose base template radius is 1 and whose generator radius is 32, placed at (312, 312) without an occupant.
fn landfill_like() -> Rc<AutomataGenerator> {
    let mut t = ControllerTemplate::new_generator();
    t.radius = 1.0;
    let g = GeneratorTemplateExt { radius: 32.0, ..Default::default() };
    t.ext = Some(ControllerTemplateExt::Generator(g));
    let gr = AutomataGenerator::zeroed(1);
    *gr.base.template.borrow_mut() = Some(Rc::new(t) as Rc<tControllerTemplate>);
    gr.base.put_position([312.0, 0.0, 312.0]);
    gr
}

#[test]
fn a_generators_box_is_widened_by_its_own_template_radius() {
    let g = landfill_like();
    let (mut mn, mut mx) = ([0.0; 3], [0.0; 3]);
    g.base.get_bounding_box_with(&*g, &mut mn, &mut mx, &Flat);
    assert_eq!((mn[0], mx[0]), (280.0, 344.0), "x: 312 -/+ 32, not 312 -/+ 1");
    assert_eq!((mn[2], mx[2]), (280.0, 344.0), "z: 312 -/+ 32, not 312 -/+ 1");
}
