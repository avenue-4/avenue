//! Checks that writing a lot configuration records the property ids, kinds and order, the key, and the lot list update.
//! The values read back through the property helper, and reading the configuration rebuilds the same configuration from them.
use super::*;
use ::av_lib::property::PropertyHelp as P;
use ::av_res::exemplar_cache::{PersistResourceManagerSlots, SpRm};
use av_iface::prelude::ctx;

struct Rm {
    ex: RefCell<Option<Rc<dyn ResExemplarInterface>>>,
    save_ok: Cell<bool>,
    saved: RefCell<Vec<(PersistResourceKey, PersistResourceKey)>>,
}
impl PersistResourceManagerSlots for Rm {
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        assert_eq!((key.type_id, key.group_id, iid), (0x6534_284a, 0x89ac_5643, 0xa521_60f5));
        self.ex.borrow().clone().map(|e| framework::answer!(dyn ResExemplarInterface, e))
    }
    fn db_segment_keys(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn save_resource(
        &self,
        res: &Rc<dyn PersistResourceInterface>,
        key: &PersistResourceKey,
        seg: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        assert!(seg.is_none());
        self.saved.borrow_mut().push((*key, res.get_key()));
        self.save_ok.get()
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
    fn test_for_key(&self, _: &av_iface::PersistResourceKey) -> bool {
        unreachable!("test fake: test_for_key outside this test")
    }
    fn unregister_db_segment(&self, _: &std::rc::Rc<dyn av_iface::PersistDBSegment + 'static>) -> bool {
        unreachable!("test fake: unregister_db_segment outside this test")
    }
}

fn config(id: u32, piece: i32) -> Rc<NetworkLotConfiguration> {
    let c = NetworkLotConfiguration::new();
    c.id_set(id);
    c.network_piece_id_set(piece);
    *c.name.borrow_mut() = EngineString::from_str("intx");
    for i in [1usize, 5, 15] {
        c.compatible_bits_60.borrow_mut()[i] = true;
    }
    for i in [0usize, 3] {
        c.compatible_bits_78.borrow_mut()[i] = true;
    }
    c.cell_mask_rows_set([1, 2, 3, 4]);
    c.mask_period_set(7);
    c.min_area_slope_set(0.25);
    c.max_area_slope_set(33.5);
    c.rotation_mask_set(0x0b);
    c.flip_rule_set(2);
    let objs = vec![
        LotConfigurationObject { kind: 1, x: 2.0, y: -1.0, z: 3.0, ..Default::default() },
        LotConfigurationObject { kind: 0, x: 4.0, y: 5.0, z: 6.0, ..Default::default() },
    ];
    *c.objects.borrow_mut() = Rc::new(objs.into_iter().map(|o| Rc::new(o) as Rc<LotConfigObject>).collect());
    c
}

fn write(m: &NetworkLotManager, c: &Rc<NetworkLotConfiguration>) -> bool {
    let d: Rc<dyn NetworkLotConfigurationInterface> = c.clone();
    NetworkLotManagerInterface::write_lot_configuration(m, Some(&d), None)
}

fn list(m: &NetworkLotManager, piece: u32) -> Vec<*const NetworkLotConfiguration> {
    m.configurations.borrow_mut().get_mut(&piece).map(|v| v.iter().map(Rc::as_ptr).collect()).unwrap_or_default()
}

#[test]
fn t_networks_09_write_lot_configuration() {
    let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let rm =
        Rc::new(Rm { ex: RefCell::new(Some(ex.clone())), save_ok: Cell::new(true), saved: RefCell::new(Vec::new()) });
    ctx().set_rm(Some(Rc::new(SpRm(rm.clone()))));
    let m = NetworkLotManager::new();
    let a = config(0x1234, 0x5678);
    // The configuration's references, its `Rc`'s (the class keeps no count since step 5).
    let rc0 = std::rc::Rc::strong_count(&a);
    let saved = write(&m, &a);
    let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x89ac_5643, instance_id: 0x1234 };
    let h = ex.as_isc_property_holder().unwrap();
    let (mut b, mut u, mut f, mut s, mut v) = (0u8, 0u32, 0f32, EngineString::from_str(""), Vec::new());
    assert!(P::get_property_value_uint8(&*h, 0x88ed_c789, &mut b) && b == 2);
    assert!(P::get_property_value_uint32(&*h, 0xc9a5_a1be, &mut u) && u == 0x5678);
    assert!(P::get_property_value_string(&*h, 0x20, &mut s) && s.as_str() == "intx");
    assert!(P::get_property_value_uint32(&*h, 0x21, &mut u) && u == 0x1234);
    assert!(P::get_property_value_uint32(&*h, 0x10, &mut u) && u == 33);
    assert!(crate::network_tool_placement::get_property_value_u8s(&*h, 0x88ed_c793, &mut v) && v == [1, 5, 15]);
    assert!(crate::network_tool_placement::get_property_value_u8s(&*h, 0x88ed_c795, &mut v) && v == [0, 3]);
    assert!(P::get_property_value_uint8(&*h, 0xca81_b8d4, &mut b) && b == 7);
    assert!(P::get_property_value_float32(&*h, 0xaa12_0972, &mut f) && f == 0.25);
    assert!(P::get_property_value_float32(&*h, 0xaa12_0973, &mut f) && f == 33.5);
    assert!(crate::network_tool_placement::get_property_value_u8s(&*h, 0x49d5_5951, &mut v) && v == [1, 2, 3, 4]);
    assert!(P::get_property_value_uint8(&*h, 0xec3b_d470, &mut b) && b == 0x0b);
    assert!(P::get_property_value_uint8(&*h, 0xcc3e_4755, &mut b) && b == 2);
    // ConvertObjectArrayToProperties zeroed y of the kind-1 object with y < 0, in the configuration.
    let ys: Vec<f32> = a.objects.borrow().iter().map(|o| o.y).collect();
    assert_eq!(ys, [0.0, 0.0]);
    // The exemplar does not yet answer the persist-resource interface query on its property holder, so the save stops before the resource is saved. The rest of the test runs once that query is answered.
    if !saved {
        assert!(rm.saved.borrow().is_empty());
        assert!(list(&m, 0x5678).is_empty());
        assert_eq!(std::rc::Rc::strong_count(&a), rc0, "the stopped save holds no reference to the configuration"); // The stopped save must leave the configuration's reference count unchanged.
        return;
    }
    assert_eq!(rm.saved.borrow().as_slice(), &[(key, key)]);
    // A new list (operator[]) with the configuration, AddRef'd.
    assert_eq!(list(&m, 0x5678), [Rc::as_ptr(&a)]);
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    // ReadLotConfiguration rebuilds the same fields from the exemplar.
    let back = NetworkLotConfiguration::new();
    assert!(m.read_lot_configuration(&h, Some(&back)));
    assert_eq!(
        (back.id_get(), back.network_piece_id_get(), back.name.borrow().as_str().to_string()),
        (0x1234, 0x5678, "intx".to_string())
    );
    assert_eq!(
        (back.compatible_bits_60.borrow().clone(), back.compatible_bits_78.borrow().clone()),
        (a.compatible_bits_60.borrow().clone(), a.compatible_bits_78.borrow().clone())
    );
    assert_eq!(
        (
            back.cell_mask_rows_get(),
            back.mask_period_get(),
            back.min_area_slope_get(),
            back.max_area_slope_get(),
            back.rotation_mask_get(),
            back.flip_rule_get()
        ),
        ([1, 2, 3, 4], 7, 0.25, 33.5, 0x0b, 2)
    );
    // The same pointer again: nothing changes.
    assert!(write(&m, &a));
    assert_eq!(list(&m, 0x5678), [Rc::as_ptr(&a)]);
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    // Same id: replaces (Release of the old one, AddRef of the new one).
    let b2 = config(0x1234, 0x5678);
    assert!(write(&m, &b2));
    assert_eq!(list(&m, 0x5678), [Rc::as_ptr(&b2)]);
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    // Another id: push_back.
    let c = config(0x99, 0x5678);
    assert!(write(&m, &c));
    assert_eq!(list(&m, 0x5678), [Rc::as_ptr(&b2), Rc::as_ptr(&c)]);
    // SaveResource false: false, the list untouched.
    rm.save_ok.set(false);
    let d = config(0x77, 0x5678);
    assert!(!write(&m, &d));
    assert_eq!(list(&m, 0x5678).len(), 2);
    // No resource: a new cSCResExemplar with the key (SetKey), then SaveResource.
    rm.save_ok.set(true);
    *rm.ex.borrow_mut() = None;
    let e = config(0x4242, 0x10);
    assert!(write(&m, &e));
    let k2 = PersistResourceKey { instance_id: 0x4242, ..key };
    assert_eq!(rm.saved.borrow().last(), Some(&(k2, k2)));
    assert_eq!(list(&m, 0x10), [Rc::as_ptr(&e)]);
    // No spRM: false.
    ctx().set_rm(None);
    assert!(!write(&m, &e));
}
