use super::*;
use av_iface::*;

#[test]
fn cell_of_is_floor() {
    for v in [0.0f32, 0.5, 1.0, 2.5, 3.0, 3.5, 3.7, -0.3, -1.0, -2.5, 1023.99, 4095.0] {
        assert_eq!(cell_of(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
}

/// A model instance with a fixed 10 x 2 x 10 box at the origin and an identity transform.
struct BoxModel {
    me: std::rc::Weak<BoxModel>,
}
impl Object for BoxModel {}
impl FakeModelInstanceInterface for BoxModel {
    fn get_bounds(&self, bb: &mut BoundingBox) {
        bb.min = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        bb.max = Vector3 { x: 10.0, y: 2.0, z: 10.0 };
    }
    fn get_transform(&self, t: &mut Transform) {
        *t = identity_transform();
    }
}
impl FakeModelInstanceAnimatedInterface for BoxModel {
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn ModelInstanceInterface>)
    }
}

/// A train car that answers the interface query shrinks its OBB by 2.0 x 1.0 instead of 0.5 x 0.5.
#[test]
fn obb_new_shrinks_train_car_by_original_iid() {
    let attach = |a: &dyn AutomatonClass| {
        let m = Rc::new_cyclic(|me| BoxModel { me: me.clone() });
        a.automaton().models.borrow_mut().push(m as Rc<dyn ModelInstanceAnimatedInterface>);
    };
    let train = crate::automata_leaves::SC4TrainCarCom::new();
    attach(&*train);
    let car = crate::automata_leaves::SC4VehicleCom::new();
    attach(&*car);
    let zero = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
    let obb_train = AutomataOBB::new(&*train, &zero, 1.0);
    let obb_car = AutomataOBB::new(&*car, &zero, 1.0);
    assert_eq!((obb_train.valid, obb_train.half_extent_x, obb_train.half_extent_z), (1, 4.0, 4.5));
    assert_eq!((obb_car.valid, obb_car.half_extent_x, obb_car.half_extent_z), (1, 4.75, 4.75));
}
