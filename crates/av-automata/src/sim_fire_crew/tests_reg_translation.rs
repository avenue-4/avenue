//! Initialises the registration translation array over a real av_scene3d resource model's reg point map, driven by the model's animation-info lookup.
use super::*;
use av_iface::ModelInstanceAnimatedInterface;
use av_iface::*;

/// A model instance whose animation info the test sets; counts the lookups.
struct Model {
    anim: Cell<*mut av_iface::AnimInfo>,
    lookups: Cell<u32>,
}
impl Object for Model {}
impl FakeModelInstanceInterface for Model {}
impl FakeModelInstanceAnimatedInterface for Model {
    fn get_anim_info(&self) -> *mut av_iface::AnimInfo {
        self.lookups.set(self.lookups.get() + 1);
        self.anim.get()
    }
}

fn model_with(points: &[(&str, Vec<[f32; 7]>)]) -> Box<::av_scene3d::res_model::ResModel> {
    let mut m = Box::new(::av_scene3d::res_model::ResModel::empty(persist::dbpf::TGI {
        type_id: 0,
        group_id: 0,
        instance_id: 0,
    }));
    for (k, v) in points {
        m.reg_points.insert(k.as_bytes().to_vec(), v.clone());
    }
    m
}

/// The model's animation info as `GetAnimInfo` answers it.
fn anim_ptr(m: &::av_scene3d::res_model::ResModel) -> *mut av_iface::AnimInfo {
    std::ptr::from_ref(m.anim_info()) as *mut av_iface::AnimInfo
}

/// "regpoint01" found: the translations replace the vector's existing contents
/// (the first three floats of each transform);
/// no such key: the vector is left alone; null anim info: nothing.
#[test]
fn init_reg_translation_array_reads_regpoint01() {
    let crew = crate::automata_leaves::SC4SimFireCrewCom::new();
    let fake = Rc::new(Model { anim: Cell::new(std::ptr::null_mut()), lookups: Cell::new(0) });
    crew.automaton().models.borrow_mut().push(fake.clone() as Rc<dyn ModelInstanceAnimatedInterface>);
    crew.c.reg_translations.borrow_mut().push(Vector3 { x: 9.0, y: 9.0, z: 9.0 });

    fake.anim.set(std::ptr::null_mut());
    SimFireCrew::init_reg_translation_array(&*crew);
    assert_eq!(crew.c.reg_translations.borrow().len(), 1);

    let other = model_with(&[("regpoint02", vec![[1.0; 7]])]);
    fake.anim.set(anim_ptr(&other));
    SimFireCrew::init_reg_translation_array(&*crew);
    assert_eq!(crew.c.reg_translations.borrow()[0].x, 9.0);

    let m = model_with(&[
        ("regpoint01", vec![[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0], [-1.0, 0.5, 8.0, 0.0, 0.0, 0.0, 1.0]]),
        ("regpoint02", vec![[7.0; 7]]),
    ]);
    fake.anim.set(anim_ptr(&m));
    SimFireCrew::init_reg_translation_array(&*crew);
    let v: Vec<(f32, f32, f32)> = crew.c.reg_translations.borrow().iter().map(|p| (p.x, p.y, p.z)).collect();
    assert_eq!(v, vec![(1.0, 2.0, 3.0), (-1.0, 0.5, 8.0)]);
    assert_eq!(fake.lookups.get(), 3);
}
