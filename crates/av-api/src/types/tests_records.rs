//! The records etapa A2 made concrete: PickContext, CameraParameters and the
//! CameraControlImpl face.
use super::*;
use crate::CameraControlInterface;

/// Fills every field of the pick result and starts the distance at the largest finite `f32` (`f32::MAX`), so any real hit is closer.
#[test]
fn pick_context_new_is_the_stack_record() {
    let c = PickContext::new([1.0, 2.0, 3.0], [0.0, -1.0, 0.0], 17, -4, None, None);
    assert_eq!(c.origin, [1.0, 2.0, 3.0]);
    assert_eq!(c.dir, [0.0, -1.0, 0.0]);
    assert_eq!((c.x, c.y), (17, -4));
    assert!(c.view_utilities.is_none() && c.filter.is_none());
    assert_eq!(c.dist.to_bits(), 0x7f7f_ffff);
    assert_eq!(c.dist, f32::MAX);
}

#[test]
fn pick_context_from_ray_keeps_the_distance() {
    let mut c = PickContext::from_ray([5.0, 6.0, 7.0], [1.0, 0.0, 0.0], 50.0);
    assert_eq!((c.x, c.y, c.dist), (0, 0, 50.0));
    assert!(c.view_utilities.is_none() && c.filter.is_none());
    // The models' Pick lower value is changed in place; a clone is an independent record.
    let d = c.clone();
    c.dist = 10.0;
    assert_eq!(d.dist, 50.0);
}

/// Constructor defaults: the qword at offset 0x18 is 0, and the qword at offset 0x20 is 0x40e0000040800000 (the `f32` values 4.0 and 7.0, low word first).
/// Five heights are then pushed in order.
#[test]
fn camera_params_ctor_constants() {
    let p = CameraParameters::new();
    let bits: Vec<u32> = p.zoom_heights.iter().map(|f| f.to_bits()).collect();
    assert_eq!(bits, [0x451c_4000, 0x449c_4000, 0x441c_4000, 0x439c_0000, 0x431c_0000]);
    assert_eq!(p.zoom_heights, [2500.0, 1250.0, 625.0, 312.0, 156.0]);
    let q = u64::from(p.raw_words[2]) | (u64::from(p.raw_words[3]) << 32);
    assert_eq!(q, 0x40e0_0000_4080_0000);
    assert_eq!(&p.raw_words[..2], &[0, 0]);
    assert_eq!(CameraParameters::default(), p);
}

struct Cam(Cell<i32>, std::rc::Weak<Cam>);
/// A test IID for the concrete face of `Cam` (what avenue's port-only class faces are).
const IID_TEST_CAM: u32 = 0x7e57_ca30;
impl framework::object::InterfaceId for Cam {
    const IID: u32 = IID_TEST_CAM;
}
framework::role_slot!(Cam);
/// Another concrete face, which `Cam` does not answer.
struct OtherClass;
impl framework::object::InterfaceId for OtherClass {
    const IID: u32 = 0x7e57_ca31;
}
framework::role_slot!(OtherClass);
impl framework::Object for Cam {
    framework::interfaces! { Cam { struct Cam => |o| o.1.upgrade() } }
}
impl Serializable for Cam {
    fn write(&self, _: &dyn OStream) -> bool {
        unreachable!()
    }
    fn read(&self, _: &dyn IStream) -> bool {
        unreachable!()
    }
    framework::gzclsid! {
        return 0xc9c6_28ec
    }
}
impl CameraControlInterface for Cam {
    fn init(&self, _: &Vector3, _: Option<&Rc<std::cell::RefCell<Camera>>>) -> bool {
        unreachable!()
    }
    fn shutdown(&self) {
        unreachable!()
    }
    fn set_zoom(&self, _: f32) -> bool {
        unreachable!()
    }
    fn get_custom_magnification(&self) -> f32 {
        unreachable!()
    }
    fn set_custom_magnification(&self, _: f32) {
        unreachable!()
    }
    fn set_rotation(&self, r: i32) -> bool {
        self.0.set(r);
        true
    }
    fn set_view_target_position(&self, _: &Vector3) -> bool {
        unreachable!()
    }
    fn set_view_target_velocity(&self, _: &Vector3) -> bool {
        unreachable!()
    }
    fn get_viewport_size(&self, _: &mut i32, _: &mut i32) {
        unreachable!()
    }
    fn set_viewport_size(&self, _: i32, _: i32) {
        unreachable!()
    }
    fn set_city_size(&self, _: f32, _: f32) {
        unreachable!()
    }
    fn send_view_change_message(&self) {
        unreachable!()
    }
    fn get_rotation(&self) -> i32 {
        self.0.get()
    }
    fn get_zoom(&self) -> i32 {
        unreachable!()
    }
    fn screen_target_position(&self) -> (f32, f32) {
        unreachable!()
    }
    fn view_target_position(&self) -> Vector3 {
        unreachable!()
    }
}

/// The face the interfaces hand out reaches the class behind it through its concrete face
/// (what avenue does with its concrete CameraControlImpl): the same object, and no other
/// class's face.
#[test]
fn camera_control_face_reaches_its_class() {
    use framework::object::RoleLookup as _;
    let c: Rc<CameraControlImpl> = Rc::new_cyclic(|me| Cam(Cell::new(0), me.clone()));
    assert!(c.set_rotation(3));
    assert_eq!(c.get_rotation(), 3);
    let back = c.role::<Cam>().expect("the same object");
    assert_eq!(back.0.get(), 3);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&back), Rc::as_ptr(&c)));
    assert!(c.role::<OtherClass>().is_none());
}
