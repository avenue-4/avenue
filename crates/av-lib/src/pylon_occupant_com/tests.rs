use super::*;
use crate::pylon_occupant::IID_PYLON_OCCUPANT;
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use av_scene3d::model::IID_IS3D_MODEL_INSTANCE;
use framework::message2::IID_IGZMESSAGETARGET2;
use std::cell::RefCell;

use av_iface::{IID_OCCUPANT, Vector3};
use framework::message2::{Message2, MessageTarget2Interface, StandardMessage};

use crate::pylon_occupant::{
    CLSID_PYLON_OCCUPANT, MSG_ANIMATION_TICK, MSG_PYLON_DIRTY, PYLON_OCCUPANT_TYPE, set_flash_timer,
};

fn ptr<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

fn face<T: framework::object::InterfaceId + ?Sized>(o: &Rc<PylonOccupantObject>, iid: u32) -> Option<Rc<T>> {
    Rc::clone(o).by_id(iid)?.role::<T>()
}

#[test]
fn query_interface_gives_every_face_of_the_original() {
    let o = PylonOccupantObject::new();
    let me = ptr(&o);
    assert_eq!(ptr(&face::<dyn PylonOccupantInterface>(&o, IID_PYLON_OCCUPANT).unwrap()), me);
    assert_eq!(ptr(&face::<dyn MessageTarget2Interface>(&o, IID_IGZMESSAGETARGET2).unwrap()), me);
    assert_eq!(ptr(&face::<dyn OccupantInterface>(&o, IID_OCCUPANT).unwrap()), me);
    assert_eq!(ptr(&face::<dyn Serializable>(&o, av_iface::IID_IGZ_SERIALIZABLE).unwrap()), me);
    assert_eq!(ptr(&face::<dyn Object>(&o, 1).unwrap()), me);
    assert_eq!(ptr(&face::<dyn ModelInstanceInterface>(&o, IID_IS3D_MODEL_INSTANCE).unwrap()), me);
    assert!(face::<dyn av_iface::PropertyHolderInterface>(&o, av_iface::IID_ISC_PROPERTY_HOLDER).is_some());
    assert!(Rc::clone(&o).by_id(0x1234_5678).is_none());
}

#[test]
fn ctor_state_and_occupant_face() {
    let o = PylonOccupantObject::new();
    let occ: &dyn OccupantInterface = &*o;
    assert_eq!(occ.get_type(), PYLON_OCCUPANT_TYPE);
    assert_eq!(o.get_gzclsid(), CLSID_PYLON_OCCUPANT);
    assert_eq!(ModelInstanceInterface::get_properties(&*o), 3);
    assert_eq!(PylonOccupantInterface::get_ui_state(&*o).0, 1);
    assert_eq!(o.pylon.dirty.get(), 1);
    // GetPosition: the transform's translation.
    o.pylon.transform.borrow_mut().trans_scale = [1.0, 2.0, 3.0, 1.0];
    let mut p = [0.0; 3];
    occ.get_position(&mut p);
    assert_eq!(p, [1.0, 2.0, 3.0]);
    // GetBoundingBox: the world bounds.
    *o.pylon.world_bounds.borrow_mut() =
        BoundingBox { min: Vector3 { x: -1.0, y: 0.0, z: -2.0 }, max: Vector3 { x: 1.0, y: 9.0, z: 2.0 } };
    let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
    occ.get_bounding_box(&mut lo, &mut hi);
    assert_eq!((lo, hi), ([-1.0, 0.0, -2.0], [1.0, 9.0, 2.0]));
    // Flags go to the Occupant base.
    occ.set_all_flags(0x5);
    assert!(occ.is_flag_set(4));
    assert_eq!(occ.get_flags(), 5);
    // AsOccupant and GetOwner are the object itself.
    assert_eq!(ptr(&PylonOccupantInterface::as_occupant(&*o).unwrap()), ptr(&o));
    assert_eq!(ptr(&ModelInstanceInterface::get_owner(&*o).unwrap()), ptr(&o));
}

#[test]
fn pylon_face_delegates_and_dirties() {
    let o = PylonOccupantObject::new();
    let f: Rc<dyn PylonOccupantInterface> = o.clone();
    o.pylon.dirty.set(0);
    o.pylon.flash.set(1);
    f.set_dispatch_state(DispatchManagerDispatchState(4));
    assert_eq!((o.pylon.dirty.get(), o.pylon.flash.get()), (1, 0));
    assert_eq!(f.get_dispatch_state().0, 4);
    // The dispatch state query (`get_dispatch_state`) answers the same.
    assert_eq!(PylonOccupantVirtuals::get_dispatch_state(&*o).0, 4);
    f.set_dispatch_type(DispatchManagerDispatchType(5));
    assert_eq!(f.get_dispatch_type().0, 5);
    o.pylon.dirty.set(0);
    f.set_call_number(42);
    assert_eq!((f.get_call_number(), o.pylon.dirty.get()), (42, 1));
    f.set_drag_state(true);
    assert!(f.get_drag_state());
    f.set_bitmap_info(7, &EngineString::from_str("sim.png"));
    assert_eq!((o.pylon.bitmap_id.get(), o.pylon.bitmap_name.borrow().as_str()), (7, "sim.png"));
    let src = PylonOccupantObject::new();
    f.set_source_occupant(Some(&(src.clone() as Rc<dyn OccupantInterface>)));
    assert_eq!(ptr(&f.get_source_occupant().unwrap()), ptr(&src));
    f.set_pylon_owner(Some(&(src.clone() as Rc<dyn Object>)));
    assert_eq!(ptr(&f.get_pylon_owner().unwrap()), ptr(&src));
    f.set_pylon_owner(None);
    assert!(f.get_pylon_owner().is_none());
}

#[test]
fn model_face_transform_bounds_and_sort_value() {
    let o = PylonOccupantObject::new();
    let m: Rc<dyn ModelInstanceInterface> = o.clone();
    o.pylon.texture_id.set(0x99);
    let mut s = 0;
    m.get_sort_value(&mut s);
    assert_eq!(s, 0x99);
    let mut b = BoundingBox::default();
    m.get_bounds(&mut b);
    assert_eq!((b.min.x, b.max.x), (1.0, 0.0));
    let t = Transform { trans_scale: [4.0, 5.0, 6.0, 1.0], ..Transform::default() };
    m.set_transform(&t);
    let mut out = Transform::default();
    m.get_transform(&mut out);
    assert_eq!(out.trans_scale, [4.0, 5.0, 6.0, 1.0]);
}

#[derive(Default)]
struct Ctx {
    pass: i32,
    hidden: bool,
    log: RefCell<Vec<String>>,
}
impl PylonDrawContext for Ctx {
    fn pass(&self) -> i32 {
        self.pass
    }
    fn pylons_hidden(&self) -> bool {
        self.hidden
    }
    fn set_model_transform(&self, _t: &Transform) {
        self.log.borrow_mut().push("xf".into());
    }
    fn clear_tex_transform(&self, s: i32) {
        self.log.borrow_mut().push(format!("clear {s}"));
    }
    fn set_transparency(&self, a: f32) {
        self.log.borrow_mut().push(format!("alpha {a}"));
    }
    fn reset_transparency(&self) {
        self.log.borrow_mut().push("reset".into());
    }
    fn set_render_state(&self, _s: &PackedRenderStateBits) {
        self.log.borrow_mut().push("state".into());
    }
    fn set_texture(&self, id: u32, stage: i32) {
        self.log.borrow_mut().push(format!("tex {id} {stage}"));
    }
    fn draw_prims(&self, prim: i32, format: i32, count: u32, _v: &[VertexV3FT2F; 4]) {
        self.log.borrow_mut().push(format!("prims {prim} {format} {count}"));
    }
}

fn draw(o: &Rc<PylonOccupantObject>, ctx: Ctx, force: bool) -> (bool, Vec<String>) {
    let c = Rc::new(ctx);
    let r = o.pylon.draw(&**o, &*c, force) != 0;
    let log = c.log.borrow().clone();
    (r, log)
}

#[test]
fn draw_passes_through_the_model_face() {
    let o = PylonOccupantObject::new();
    o.pylon.dirty.set(0);
    o.pylon.texture_id.set(7);
    o.pylon.call_texture_id.set(8);
    // Forced or hidden: nothing drawn, 1.
    assert_eq!(draw(&o, Ctx::default(), true), (true, vec![]));
    assert_eq!(draw(&o, Ctx { hidden: true, ..Default::default() }, false), (true, vec![]));
    // Pass 0: the dim pylon at 0.4 (answer 2, true through the bool face).
    let (r, log) = draw(&o, Ctx::default(), false);
    assert!(r);
    assert_eq!(log, ["xf", "clear 0", "alpha 0.4", "state", "tex 7 0", "prims 6 2 4", "reset"]);
    // Pass 1 without a call number: the pylon only.
    let (r, log) = draw(&o, Ctx { pass: 1, ..Default::default() }, false);
    assert!(r);
    assert_eq!(log, ["xf", "clear 0", "reset", "state", "tex 7 0", "prims 6 2 4"]);
    // Pass 1 with a call number in state 2: the number quad after.
    o.pylon.call_number.set(3);
    o.pylon.dispatch_state.set(2);
    let (_, log) = draw(&o, Ctx { pass: 1, ..Default::default() }, false);
    assert_eq!(&log[4..], ["tex 7 0", "prims 6 2 4", "tex 8 0", "prims 6 2 4"]);
    // Dispatch state 4: no number.
    o.pylon.dispatch_state.set(4);
    let (_, log) = draw(&o, Ctx { pass: 1, ..Default::default() }, false);
    assert_eq!(log.len(), 6);
}

#[test]
fn pick_uses_the_world_box_and_the_view_utilities() {
    crate::test_view_utilities::install(0, 1.0, 0.0, 0.0, 1.0);
    let o = PylonOccupantObject::new();
    *o.pylon.world_bounds.borrow_mut() =
        BoundingBox { min: Vector3 { x: 0.0, y: 0.0, z: 0.0 }, max: Vector3 { x: 10.0, y: 100.0, z: 10.0 } };
    let vu = ctx().try_view_utilities();
    let ray = |origin, dir| av_iface::PickContext {
        view_utilities: vu.clone(),
        ..av_iface::PickContext::from_ray(origin, dir, 1000.0)
    };
    let mut c = ray([5.0, 200.0, 5.0], [0.0, -1.0, 0.0]);
    assert!(ModelInstanceInterface::pick(&*o, &mut c));
    assert_eq!(c.dist, 100.0);
    // A nearer hit already there: no change.
    c.dist = 50.0;
    assert!(!ModelInstanceInterface::pick(&*o, &mut c));
    assert_eq!(c.dist, 50.0);
    // The box bottom is 50 units below the top: a ray beside it at y 40 misses.
    let mut side = ray([-5.0, 40.0, 5.0], [1.0, 0.0, 0.0]);
    assert!(!ModelInstanceInterface::pick(&*o, &mut side));
    let mut side = ray([-5.0, 60.0, 5.0], [1.0, 0.0, 0.0]);
    assert!(ModelInstanceInterface::pick(&*o, &mut side));
    assert_eq!(side.dist, 5.0);
    // UI state 0: never picked.
    o.pylon.ui_state.set(0);
    c.dist = 1000.0;
    assert!(!ModelInstanceInterface::pick(&*o, &mut c));
    crate::test_view_utilities::clear();
}

#[test]
#[should_panic(expected = "cSC4PickContext +0x20 (SC4ViewUtilities) is null")]
fn pick_without_the_context_view_utilities_panics() {
    let o = PylonOccupantObject::new();
    let mut c = av_iface::PickContext::from_ray([5.0, 200.0, 5.0], [0.0, -1.0, 0.0], 1000.0);
    ModelInstanceInterface::pick(&*o, &mut c);
}

#[test]
fn messages_reach_do_message_through_the_target_face() {
    let o = PylonOccupantObject::new();
    let t: TargetRef = o.clone();
    o.pylon.dirty.set(0);
    let m: MessageRef = StandardMessage::with_type(MSG_PYLON_DIRTY);
    assert!(t.do_message(&m));
    assert_eq!(o.pylon.dirty.get(), 1);
    // The tick in dispatch state 1: 500 ms toggles the flash (GetDispatchState via the object).
    o.pylon.dispatch_state.set(1);
    o.pylon.dirty.set(0);
    set_flash_timer(0);
    let m = StandardMessage::with_type(MSG_ANIMATION_TICK);
    m.set_data(2, 500_000);
    let m: MessageRef = m;
    assert!(t.do_message(&m));
    assert_eq!((o.pylon.flash.get(), o.pylon.dirty.get()), (1, 1));
    // Another type: nothing, true.
    let m: MessageRef = StandardMessage::with_type(0x1234);
    assert!(t.do_message(&m));
    set_flash_timer(0);
}
