//! Exercises `Parse` and `EndBlock` against a test double of the resource manager, covering its slots 5, 11 and 32.
use super::*;
use crate::effects_resource::EffectsResource;
use persist::iface::*;
use std::ffi::c_void;

/// `SL::spRM`: `GetNewResource` (slot 5), FindDBSegment(unsigned) (slot 32) and Save (slot 11)
/// logged; every other slot unreachable.
#[derive(Default)]
struct FakeRm {
    has_segment: bool,
    save_ok: bool,
    calls: RefCell<Vec<String>>,
}
impl Object for FakeRm {}
impl PersistResourceManagerInterface for FakeRm {
    fn get_new_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: ResourceOut,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        self.calls
            .borrow_mut()
            .push(format!("new {:08x} {:08x} {:08x} {iid:08x}", key.type_id, key.group_id, key.instance_id));
        *out = Some(framework::answer!(dyn EffectsResourceInterface, EffectsResource::new()));
        true
    }
    fn find_db_segment_2(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>> {
        self.calls.borrow_mut().push(format!("find {segment_id:08x}"));
        self.has_segment.then(|| Rc::new(Segment(segment_id)) as Rc<dyn PersistDBSegment>)
    }
    fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool {
        self.calls.borrow_mut().push(format!("save {:08x} {:08x}", key.instance_id, seg.get_segment_id()));
        self.save_ok
    }
    fn get_resource(
        &self,
        _key: &PersistResourceKey,
        _iid: u32,
        _out: ResourceOut,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        unreachable!("get_resource")
    }
    fn get_private_resource(
        &self,
        _key: &PersistResourceKey,
        _iid: u32,
        _out: ResourceOut,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        unreachable!("get_private_resource")
    }
    fn get_new_resource_2(
        &self,
        _type_id: u32,
        _iid: u32,
        _out: ResourceOut,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        unreachable!("get_new_resource_2")
    }
    fn register_resource(&self, _key: &PersistResourceKey, _res: &Rc<dyn PersistResourceInterface>) -> bool {
        unreachable!("register_resource")
    }
    fn register_resource_2(&self, _res: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
        unreachable!("register_resource_2")
    }
    fn unregister_resource(&self, _key: &PersistResourceKey) -> bool {
        unreachable!("unregister_resource")
    }
    fn has_registered_resource(&self, _key: &PersistResourceKey) -> bool {
        unreachable!("has_registered_resource")
    }
    fn save_2(&self, _keys: &Rc<dyn PersistResourceKeyListInterface>, _seg: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!("save_2")
    }
    fn save_resource(
        &self,
        _res: Option<&Rc<dyn PersistResourceInterface>>,
        _key: &PersistResourceKey,
        _seg: &Rc<dyn PersistDBSegment>,
    ) -> bool {
        unreachable!("save_resource")
    }
    fn test_for_key(&self, _key: &PersistResourceKey) -> bool {
        unreachable!("test_for_key")
    }
    fn get_resource_list(
        &self,
        _filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        unreachable!("get_resource_list")
    }
    fn get_resource_list_for_type(&self, _type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        unreachable!("get_resource_list_for_type")
    }
    fn get_available_resource_list(
        &self,
        _filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        unreachable!("get_available_resource_list")
    }
    fn get_available_resource_list_for_type(&self, _type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
        unreachable!("get_available_resource_list_for_type")
    }
    fn register_object_factory(
        &self,
        _clsid: u32,
        _type_id: u32,
        _factory: Option<&Rc<dyn PersistResourceFactory>>,
    ) -> bool {
        unreachable!("register_object_factory")
    }
    fn unregister_object_factory(&self, _clsid: u32) -> bool {
        unreachable!("unregister_object_factory")
    }
    fn find_object_factory(&self, _res: &dyn PersistResourceInterface) -> Option<Rc<dyn PersistResourceFactory>> {
        unreachable!("find_object_factory")
    }
    fn find_object_factory_2(&self, _key: &PersistResourceKey) -> Option<Rc<dyn PersistResourceFactory>> {
        unreachable!("find_object_factory_2")
    }
    fn find_object_factory_3(&self, _type_id: u32) -> Option<Rc<dyn PersistResourceFactory>> {
        unreachable!("find_object_factory_3")
    }
    fn get_factory_count(&self) -> u32 {
        unreachable!("get_factory_count")
    }
    fn get_factory_by_index(&self, _i: u32) -> Option<Rc<dyn PersistResourceFactory>> {
        unreachable!("get_factory_by_index")
    }
    fn register_db_segment(&self, _seg: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!("register_db_segment")
    }
    fn register_db_segment_front(&self, _seg: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!("register_db_segment_front")
    }
    fn register_db_segment_back(&self, _seg: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!("register_db_segment_back")
    }
    fn unregister_db_segment(&self, _seg: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!("unregister_db_segment")
    }
    fn test_db_segment(&self, _seg: &Rc<dyn PersistDBSegment>) -> bool {
        unreachable!("test_db_segment")
    }
    fn find_db_segment(&self, _key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!("find_db_segment")
    }
    fn get_segment_count(&self) -> u32 {
        unreachable!("get_segment_count")
    }
    fn get_segment_by_index(&self, _i: u32) -> Option<Rc<dyn PersistDBSegment>> {
        unreachable!("get_segment_by_index")
    }
    fn enumerate_db_segments(&self, _out: Option<&mut Vec<Rc<dyn PersistDBSegment>>>, _count: &mut u32) -> u32 {
        unreachable!("enumerate_db_segments")
    }
    fn enumerate_db_segments_2(&self, _f: &mut dyn FnMut(&Rc<dyn PersistDBSegment>) -> bool) -> u32 {
        unreachable!("enumerate_db_segments_2")
    }
    fn open_db_record(
        &self,
        _key: &PersistResourceKey,
        _out: &mut Option<Rc<dyn PersistDBRecord>>,
        _write: bool,
    ) -> bool {
        unreachable!("open_db_record")
    }
    fn close_db_record(&self, _key: &PersistResourceKey, _rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        unreachable!("close_db_record")
    }
    fn add_cache_strategy(&self, _s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
        unreachable!("add_cache_strategy")
    }
    fn remove_cache_strategy(&self, _s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
        unreachable!("remove_cache_strategy")
    }
    fn is_garbage_collection_active(&self) -> bool {
        unreachable!("is_garbage_collection_active")
    }
    fn set_garbage_collection_active(&self, _on: bool) -> bool {
        unreachable!("set_garbage_collection_active")
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!("force_garbage_collection")
    }
}

/// The segment `FindDBSegment` hands out: only its id is read.
struct Segment(u32);
impl Object for Segment {}
impl PersistDBSegment for Segment {
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn open(&self, _a0: bool, _a1: bool) -> bool {
        unreachable!("open")
    }
    fn is_open(&self) -> bool {
        unreachable!("is_open")
    }
    fn close(&self) -> u32 {
        unreachable!("close")
    }
    fn flush(&self) -> bool {
        unreachable!("flush")
    }
    fn get_path(&self, _a0: &mut EngineString) {
        unreachable!("get_path")
    }
    fn set_path(&self, _a0: &EngineString) -> u32 {
        unreachable!("set_path")
    }
    fn lock(&self) -> bool {
        unreachable!("lock")
    }
    fn unlock(&self) -> bool {
        unreachable!("unlock")
    }
    fn get_segment_id(&self) -> u32 {
        self.0
    }
    fn set_segment_id(&self, _a0: u32) -> bool {
        unreachable!("set_segment_id")
    }
    fn get_record_count(&self, _a0: Option<&Rc<dyn PersistResourceKeyFilter>>) -> u32 {
        unreachable!("get_record_count")
    }
    fn get_resource_key_list(
        &self,
        _a0: Option<&Rc<dyn PersistResourceKeyListInterface>>,
        _a1: Option<&Rc<dyn PersistResourceKeyFilter>>,
    ) -> u32 {
        unreachable!("get_resource_key_list")
    }
    fn get_resource_key_list_2(&self, _a0: &dyn PersistResourceKeyListInterface) -> bool {
        unreachable!("get_resource_key_list_2")
    }
    fn test_for_record(&self, _a0: &PersistResourceKey) -> u32 {
        unreachable!("test_for_record")
    }
    fn get_record_size(&self, _a0: &PersistResourceKey) -> u32 {
        unreachable!("get_record_size")
    }
    fn open_record(&self, _a0: &PersistResourceKey, _a2: u32) -> Option<Rc<dyn PersistDBRecord>> {
        unreachable!("open_record")
    }
    fn create_new_record(&self, _a0: &PersistResourceKey) -> Option<Rc<dyn PersistDBRecord>> {
        unreachable!("create_new_record")
    }
    fn close_record(&self, _a0: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        unreachable!("close_record")
    }
    fn close_record_2(&self, _a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        unreachable!("close_record_2")
    }
    fn abort_record(&self, _a0: Option<&Rc<dyn PersistDBRecord>>) -> u32 {
        unreachable!("abort_record")
    }
    fn abort_record_2(&self, _a0: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
        unreachable!("abort_record_2")
    }
    fn delete_record(&self, _a0: &PersistResourceKey) -> u32 {
        unreachable!("delete_record")
    }
    fn read_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: &mut u32) -> u32 {
        unreachable!("read_record")
    }
    fn write_record(&self, _a0: &PersistResourceKey, _a1: *mut c_void, _a2: u32) -> u32 {
        unreachable!("write_record")
    }
    fn init_2(&self, _a0: u32, _a1: Option<&EngineString>, _a2: bool) -> bool {
        unreachable!("init_2")
    }
}

fn args(v: &[&str]) -> Vec<EngineString> {
    v.iter().map(|s| EngineString::from_str(s)).collect()
}

fn run_parse(rm: &Rc<FakeRm>, saving: bool) -> (Rc<EffectsParser>, Result<(), ParseError>) {
    ctx().set_rm(Some(rm.clone() as Rc<dyn PersistResourceManagerInterface>));
    let p = EffectsParser::new();
    p.set_resource_saving(saving);
    let cmd = EffectsResourceCommand::new();
    let r = cmd.parse_t(&mut args(&["effectsResource", "0x12", "fxres"]), &p);
    (p, r)
}

#[test]
fn parse_creates_named_resource_when_saving() {
    let rm = Rc::new(FakeRm::default());
    let (p, r) = run_parse(&rm, true);
    assert!(r.is_ok());
    assert_eq!(*rm.calls.borrow(), vec!["new ea5118b0 ea5118b1 00000012 ca51189b".to_string()]);
    assert_eq!(p.resource_key(), [0xea51_18b0, 0xea51_18b1, 0x12]);
    let res = p.resource.borrow().clone().expect("resource at +0xf8");
    assert_eq!(res.name(), "fxres");
    assert!(p.collection.borrow().is_some());
    ctx().set_rm(None);
}

#[test]
fn parse_without_saving_and_argument_errors() {
    let rm = Rc::new(FakeRm::default());
    let (p, r) = run_parse(&rm, false);
    assert!(r.is_ok());
    assert!(rm.calls.borrow().is_empty());
    assert!(p.resource.borrow().is_none());
    let cmd = EffectsResourceCommand::new();
    let e = cmd.parse_t(&mut args(&["effectsResource", "1"]), &p).unwrap_err();
    assert_eq!(e.message, "Wrong number of arguments");
    *p.resource.borrow_mut() = Some(EffectsResource::new());
    let e = cmd.parse_t(&mut args(&["effectsResource", "1", "x"]), &p).unwrap_err();
    assert_eq!(e.message, "Can't nest resource blocks");
    ctx().set_rm(None);
}

/// `EndBlock`'s three outcomes: no segment, Save failing, and Save succeeding (the resource
/// released, and the stored item back to the manager's collection: none without a manager).
#[test]
fn end_block_saves_through_rm() {
    let cases = [
        (false, false, Some("couldn't find segment for effect group 0xea5118b1\n")),
        (true, false, Some("couldn't save effects resource key 0x00000012\n")),
        (true, true, None),
    ];
    for (has_segment, save_ok, err) in cases {
        let rm = Rc::new(FakeRm { has_segment, save_ok, ..Default::default() });
        let (p, r) = run_parse(&rm, true);
        assert!(r.is_ok());
        let cmd = EffectsResourceCommand::new();
        let r = cmd.end_block_t(&p);
        if let Some(m) = err {
            assert_eq!(r.unwrap_err().message, m);
            assert!(p.resource.borrow().is_some());
        } else {
            assert!(r.is_ok());
            assert!(p.resource.borrow().is_none());
            assert!(p.collection.borrow().is_none());
            assert_eq!(rm.calls.borrow()[1..], ["find ea5118b1".to_string(), "save 00000012 ea5118b1".to_string()]);
        }
    }
    // Without resource saving EndBlock does nothing.
    let rm = Rc::new(FakeRm::default());
    let (p, _) = run_parse(&rm, false);
    assert!(EffectsResourceCommand::new().end_block_t(&p).is_ok());
    assert!(rm.calls.borrow().is_empty());
    ctx().set_rm(None);
}
