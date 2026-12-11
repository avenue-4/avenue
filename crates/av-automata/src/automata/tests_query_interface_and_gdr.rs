//! Exercises the interface lookup on a real leaf automaton, in the in-game data registry (GDR) context seen by the registration path, the chase branch of `DoMessage`, and `AddToCollisionSystem`.
use super::*;
use crate::automata_leaves::SC4BlimpCom;
use av_iface::prelude::ctx;
use av_iface::*;

/// A game data registry whose entry id is 7 and whose entry context is set by the test; counts context lookups.
struct Gdr {
    ctx: Cell<*mut std::ffi::c_void>,
    lookups: Cell<u32>,
}
impl Object for Gdr {}
impl FakeGameDataRegistryInterface for Gdr {
    fn get_entry_id_value(&self, _data: *mut std::ffi::c_void) -> u64 {
        7
    }
    fn get_entry_context(&self, value: u64) -> *mut std::ffi::c_void {
        assert_eq!(value, 7);
        self.lookups.set(self.lookups.get() + 1);
        self.ctx.get()
    }
}

/// A visual effect that records which setters ran, in order, and what they received.
#[derive(Default)]
struct Fx {
    calls: RefCell<Vec<&'static str>>,
    transform: RefCell<Option<av_iface::Transform>>,
    velocity: Cell<[f32; 3]>,
    void_param: Cell<(u32, usize)>,
    float_param_type: Cell<u32>,
    start_type: Cell<u32>,
}
impl Object for Fx {}
impl FakeVisualEffectInterface for Fx {
    fn set_source_transform(&self, t: &av_iface::Transform) {
        self.calls.borrow_mut().push("SetSourceTransform");
        *self.transform.borrow_mut() = Some(t.clone());
    }
    fn set_float_params(&self, ty: av_iface::VisualEffectParamType, v: &[f32]) -> bool {
        self.calls.borrow_mut().push("SetFloatParams");
        self.float_param_type.set(ty.0);
        self.velocity.set([v[0], v[1], v[2]]);
        true
    }
    fn set_void_params(&self, ty: av_iface::VisualEffectParamType, v: &[*mut std::ffi::c_void]) -> bool {
        self.calls.borrow_mut().push("SetVoidParams");
        self.void_param.set((ty.0, v[0] as usize));
        true
    }
    fn start(&self, ty: av_iface::VisualEffectTransitionType) {
        self.calls.borrow_mut().push("Start");
        self.start_type.set(ty.0);
    }
}

/// An effects manager that hands out one effect and records the names it was asked for.
struct Em {
    made: Option<Rc<Fx>>,
    names: RefCell<Vec<String>>,
}
impl Object for Em {}
impl FakeEffectsManagerInterface for Em {
    fn create_visual_effect_by_name(&self, name: &str, out: &mut Option<Rc<dyn VisualEffectInterface>>) -> bool {
        self.names.borrow_mut().push(name.to_string());
        if let Some(m) = &self.made {
            *out = Some(m.clone() as Rc<dyn VisualEffectInterface>);
        }
        true
    }
}

/// An animated model that has no base model instance view.
struct Model;
impl Object for Model {}
impl FakeModelInstanceInterface for Model {}
impl FakeModelInstanceAnimatedInterface for Model {
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        None
    }
}

fn blimp() -> Rc<SC4BlimpCom> {
    SC4BlimpCom::new()
}

#[test]
fn gdr_context_maps_back_to_the_automaton() {
    let b = blimp();
    let me = b.me_automaton().unwrap();
    let occ = b.as_occupant().map(|o| o as Rc<dyn Object>);
    let ctx = gdr_context_of(occ.as_ref());
    assert!(!ctx.is_null());
    assert!(std::ptr::addr_eq(ctx as *const (), Rc::as_ptr(&b).cast::<()>()), "the occupant's Rc value");
    let gdr = Gdr { ctx: Cell::new(std::ptr::null_mut()), lookups: Cell::new(0) };
    // Null context: none.
    assert!(gdr_automaton(std::ptr::null_mut(), &gdr).is_none());
    // A context nobody registered: none.
    gdr.ctx.set(ctx);
    assert!(gdr_automaton(std::ptr::null_mut(), &gdr).is_none());
    gdr_context_register(ctx, &me);
    let got = gdr_automaton(std::ptr::null_mut(), &gdr).expect("registered");
    assert!(Rc::ptr_eq(&got, &me));
    assert_eq!(gdr.lookups.get(), 3);
    gdr_context_unregister(ctx);
    assert!(gdr_automaton(std::ptr::null_mut(), &gdr).is_none());
    // A registered automaton that is gone: none (the map holds it weakly).
    gdr_context_register(ctx, &me);
    drop((got, me, occ));
    drop(b);
    assert!(gdr_automaton(std::ptr::null_mut(), &gdr).is_none());
    gdr_context_unregister(ctx);
}

fn callback(t: u32, d1: u64, d2: u64) -> framework::message2::MessageRef {
    use framework::message2::Message2 as _;
    let m = framework::message2::StandardMessage::new();
    m.set_type(t);
    m.set_data(1, d1);
    m.set_data(2, d2);
    m
}

fn push_chase(b: &SC4BlimpCom, target: Option<Rc<dyn AutomatonInterface>>) -> Rc<RefCell<tAutomataState>> {
    let s = create_automata_state(0x34);
    s.borrow_mut().as_state_mut::<AutomataStateChase>().unwrap().target = target;
    b.automaton().state_stack.borrow_mut().push(s.clone());
    s
}

#[test]
fn do_message_pops_the_chase_of_the_sender() {
    let b = blimp();
    let other = blimp();
    let other_a = other.me_automaton().unwrap();
    let addr = Rc::as_ptr(&other).cast::<()>() as u64;
    // Wrong type or event: false, nothing touched.
    assert!(!b.automaton().do_message(&*b, &callback(0x1234, addr, 2)));
    assert!(!b.automaton().do_message(&*b, &callback(MSG_AUTOMATON_CALLBACK, addr, 4)));
    // No chase state: true.
    assert!(b.automaton().do_message(&*b, &callback(MSG_AUTOMATON_CALLBACK, addr, 3)));
    // A chase of another automaton: true, kept.
    let s = push_chase(&b, Some(blimp().me_automaton().unwrap()));
    assert!(b.automaton().do_message(&*b, &callback(MSG_AUTOMATON_CALLBACK, addr, 2)));
    assert_eq!(b.automaton().state_stack.borrow().len(), 1);
    b.automaton().state_stack.borrow_mut().clear();
    drop(s);
    // The sender's chase: the target released and the state popped.
    let n = Rc::strong_count(&other);
    let s = push_chase(&b, Some(other_a.clone()));
    assert_eq!(Rc::strong_count(&other), n + 1);
    assert!(b.automaton().do_message(&*b, &callback(MSG_AUTOMATON_CALLBACK, addr, 3)));
    assert!(b.automaton().state_stack.borrow().is_empty(), "PopState");
    assert!(s.borrow().as_state::<AutomataStateChase>().unwrap().target.is_none());
    assert_eq!(Rc::strong_count(&other), n);
    // A null target and a null void 1 are equal: popped as well.
    push_chase(&b, None);
    assert!(b.automaton().do_message(&*b, &callback(MSG_AUTOMATON_CALLBACK, 0, 2)));
    assert!(b.automaton().state_stack.borrow().is_empty());
}

#[test]
fn add_to_collision_system_without_models_only_answers() {
    let b = blimp();
    let s = create_automata_state(20);
    assert!(!b.automaton().add_to_collision_system(&*b, &s));
    let fx = Rc::new(Fx::default());
    set_collide_state_effect(&s, Some(fx.clone() as Rc<dyn VisualEffectInterface>));
    assert!(b.automaton().add_to_collision_system(&*b, &s));
    assert!(fx.calls.borrow().is_empty(), "no effect work without models");
}

#[test]
fn add_to_collision_system_creates_and_sets_the_effect() {
    let b = blimp();
    let a = b.automaton();
    a.position.set(Vector3 { x: 10.0, y: 20.0, z: 30.0 });
    a.orientation.set(Vector3 { x: 0.0, y: 0.0, z: 2.0 });
    a.put_actual_speed(0.5);
    // AsModelInstance gives none here: SetVoidParams(7) gets null.
    a.models.borrow_mut().push(Rc::new(Model) as Rc<dyn ModelInstanceAnimatedInterface>);
    let fx = Rc::new(Fx::default());
    let em = Rc::new(Em { made: Some(fx.clone()), names: RefCell::default() });
    ctx().set_effects_manager(Some(em.clone() as Rc<dyn av_iface::EffectsManagerInterface>));
    let s = create_automata_state(20);
    assert!(a.add_to_collision_system(&*b, &s));
    ctx().set_effects_manager(None);
    assert_eq!(em.names.borrow().as_slice(), ["vehicle_collide_fx"]);
    assert!(collide_state_effect(&s).is_some());
    assert_eq!(fx.calls.borrow().as_slice(), ["SetSourceTransform", "SetFloatParams", "SetVoidParams", "Start"]);
    assert_eq!(fx.float_param_type.get(), 15);
    assert_eq!(fx.void_param.get().0, 7);
    assert_eq!(fx.start_type.get(), 0);
    let t = fx.transform.borrow().clone().expect("transform");
    assert_eq!((t.generation, t.flags), (2, 5));
    assert_eq!(t.trans_scale, [10.0, 20.0, 30.0, 1.0]);
    let m = ::av_scene3d::utilities::align_dir_to_x_with_y_up(&[0.0, 0.0, 2.0]);
    assert_eq!([t.rot.rows[0].x, t.rot.rows[0].y, t.rot.rows[0].z], [m[0], m[1], m[2]]);
    assert_eq!([t.rot.rows[2].x, t.rot.rows[2].y, t.rot.rows[2].z], [m[6], m[7], m[8]]);
    // (0.5 * 1500) / sqrt(4) = 375 along the orientation.
    assert_eq!(fx.velocity.get(), [0.0, 0.0, 750.0]);
    assert_eq!(fx.void_param.get().1, 0, "no model instance: a null pointer");
    // The flags: 0x1_0000, 0x2000, 0x2000000 on, 1 off.
    assert!(b.check_automata_flag(0x1_0000) && b.check_automata_flag(0x2000) && b.check_automata_flag(0x200_0000));
    assert!(!b.check_automata_flag(1));
    // A zero orientation keeps the vector as it is.
    a.orientation.set(Vector3 { x: 0.0, y: 0.0, z: 0.0 });
    let fx2 = Rc::new(Fx::default());
    let s2 = create_automata_state(20);
    set_collide_state_effect(&s2, Some(fx2.clone() as Rc<dyn VisualEffectInterface>));
    let em2 = Rc::new(Em { made: None, names: RefCell::default() });
    ctx().set_effects_manager(Some(em2 as Rc<dyn av_iface::EffectsManagerInterface>));
    assert!(a.add_to_collision_system(&*b, &s2), "the out pointer kept its effect");
    ctx().set_effects_manager(None);
    assert_eq!(fx2.velocity.get(), [0.0, 0.0, 0.0]);
}

#[test]
fn collide_fx_names_are_the_binary_strings() {
    assert_eq!(K_VEHICLE_COLLIDE_FX, "vehicle_collide_fx");
    assert_eq!(K_TRAIN_COLLIDE_FX, "train_engine_collide_fx");
    assert_eq!(K_TRAIN_FREIGHT_CAR_COLLIDE_FX, "train_car_collide_fx");
}
