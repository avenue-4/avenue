//! `add_model_with` refuses positions that cannot be placed in the world (NaN, infinite or absurdly
//! distant) before touching any resource, and still accepts positions off the city edge.
use super::*;
use av_testkit::occupants::FakeOccupant;

/// An environment that fails the test when asked for anything: a rejected position must stop first.
struct NoCalls;
impl AddModelEnv for NoCalls {
    fn model_class(&self, _: &Rc<dyn OccupantInterface>) -> u32 {
        unreachable!("model_class")
    }
    fn animated_model(&self, _: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        unreachable!("animated_model")
    }
    fn res_model(&self, _: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        unreachable!("res_model")
    }
    fn view_scale(&self) -> f32 {
        unreachable!("view_scale")
    }
    fn min_model_size(&self) -> f32 {
        unreachable!("min_model_size")
    }
    fn place_holder(
        &self,
        _: &Rc<dyn OccupantInterface>,
        _: i32,
        _: i32,
        _: i32,
        _: bool,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        unreachable!("place_holder")
    }
    fn find_model_transform(
        &self,
        _: &dyn PropertyHolderInterface,
        _: bool,
        _: i32,
        _: &[f32; 3],
        _: Option<&[f32; 3]>,
        _: &mut Transform,
    ) {
        unreachable!("find_model_transform")
    }
}

fn add(pos: [f32; 3], offset: Option<[f32; 3]>) -> Option<Rc<dyn ModelInstanceInterface>> {
    let mm = ModelMaker::new();
    let occ = FakeOccupant::at_cell(0, 0, 0).occupant();
    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    mm.add_model_with(&NoCalls, &occ, &key, 0, 0, false, &pos, offset.as_ref())
}

/// Behaviour: a NaN, infinite or absurd coordinate adds nothing and does not panic.
#[test]
fn unplaceable_positions_add_no_model() {
    for pos in [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::NAN, 0.0],
        [0.0, 0.0, f32::NAN],
        [f32::INFINITY, 0.0, 0.0],
        [0.0, 0.0, f32::NEG_INFINITY],
        [1.0e12, 0.0, 0.0],
    ] {
        assert!(add(pos, None).is_none(), "{pos:?}");
    }
    assert!(add([1.0, 2.0, 3.0], Some([f32::NAN, 0.0, 0.0])).is_none());
}

/// Behaviour: off-edge positions, as props, clouds and bridge ends use, are still placeable.
#[test]
fn off_edge_positions_are_placeable() {
    assert!(position_is_placeable(&[-512.0, 3000.0, 70_000.0]));
    assert!(position_is_placeable(&[0.0, 0.0, 0.0]));
    assert!(!position_is_placeable(&[f32::NAN, 0.0, 0.0]));
    assert!(!position_is_placeable(&[0.0, f32::INFINITY, 0.0]));
}
