use super::*;
use av_iface::prelude::ctx;

struct FakeRm(RefCell<Vec<(u32, u32, u32, u32)>>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for FakeRm {
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        self.0.borrow_mut().push((key.type_id, key.group_id, key.instance_id, iid));
        None
    }
    fn db_segment_keys(&self, _segment_id: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<std::rc::Rc<dyn av_iface::PersistDBSegment + 'static>> {
        unreachable!("test fake: find_db_segment_by_id outside this test")
    }
    fn find_db_segment_for_key(
        &self,
        _: &av_iface::PersistResourceKey,
    ) -> Option<std::rc::Rc<dyn av_iface::PersistDBSegment + 'static>> {
        unreachable!("test fake: find_db_segment_for_key outside this test")
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!("test fake: force_garbage_collection outside this test")
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a av_iface::PersistResourceKey) -> bool>,
    ) -> Option<Vec<av_iface::PersistResourceKey>> {
        unreachable!("test fake: get_available_resource_list outside this test")
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<av_iface::PersistResourceKey>> {
        unreachable!("test fake: get_available_resource_list_for_type outside this test")
    }
    fn get_new_resource(&self, _: &av_iface::PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!("test fake: get_new_resource outside this test")
    }
    fn get_private_resource(&self, _: &av_iface::PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!("test fake: get_private_resource outside this test")
    }
    fn register_db_segment_back(&self, _: &std::rc::Rc<dyn av_iface::PersistDBSegment + 'static>) -> bool {
        unreachable!("test fake: register_db_segment_back outside this test")
    }
    fn save_resource(
        &self,
        _: &std::rc::Rc<dyn av_iface::PersistResourceInterface + 'static>,
        _: &av_iface::PersistResourceKey,
        _: Option<&std::rc::Rc<dyn av_iface::PersistDBSegment + 'static>>,
    ) -> bool {
        unreachable!("test fake: save_resource outside this test")
    }
    fn test_for_key(&self, _: &av_iface::PersistResourceKey) -> bool {
        unreachable!("test fake: test_for_key outside this test")
    }
    fn unregister_db_segment(&self, _: &std::rc::Rc<dyn av_iface::PersistDBSegment + 'static>) -> bool {
        unreachable!("test fake: unregister_db_segment outside this test")
    }
}

/// Type 0x5AD0E817 is routed to the mesh-animation lookup, which asks the resource manager for a 3D model resource and fails with it. Any other type returns false without consulting the resource manager.
#[test]
fn dispatch_by_type() {
    let rm = Rc::new(FakeRm(RefCell::new(Vec::new())));
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(rm.clone()))));
    let mut key = PersistResourceKey { type_id: 0x1234_5678, group_id: 7, instance_id: 9 };
    assert!(animated_model_from_key(&key).is_none());
    assert!(rm.0.borrow().is_empty());
    key.type_id = 0x5AD0_E817;
    assert!(animated_model_from_key(&key).is_none());
    assert_eq!(*rm.0.borrow(), vec![(0x5AD0_E817, 7, 9, 0x9AD0_E7E3)]);
    ctx().set_rm(None);
}
