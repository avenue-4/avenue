//! Drives the curve-from-key path end to end through the real `SpRm` resource manager hook, a real exemplar and a real property.
//! The glue fetches the resource, takes its property-holder view, reads the property and sets the curve from it; the vector-based setter is checked separately in `crates/av-iface/tests/r1_o0_04_oracle.rs`.
//! The curve built from the key must equal the curve built from the same (x, y) pairs, which is `GetCount() >> 1` of them.

use ::av_res::exemplar_cache::{PersistResourceManagerSlots, SpRm};
use av_iface::prelude::ctx;
use av_iface::types::{GridPoint, ResponseCurve};
use av_iface::*;
use std::rc::Rc;

const KEY: PersistResourceKey = PersistResourceKey { type_id: 0x6534284a, group_id: 1, instance_id: 2 };
const PROP: u32 = 0x1234;

struct Rm(Option<Rc<dyn ResExemplarInterface>>);
impl PersistResourceManagerSlots for Rm {
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        assert_eq!(iid, 0xa52160f5);
        assert_eq!((key.type_id, key.group_id, key.instance_id), (KEY.type_id, KEY.group_id, KEY.instance_id));
        self.0.clone().map(|o| framework::answer!(dyn ResExemplarInterface, o))
    }
    fn db_segment_keys(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn av_iface::PersistDBSegment + 'static>> {
        unreachable!("test fake: find_db_segment_by_id outside this test")
    }
    fn find_db_segment_for_key(&self, _: &persist::dbpf::TGI) -> Option<Rc<dyn av_iface::PersistDBSegment + 'static>> {
        unreachable!("test fake: find_db_segment_for_key outside this test")
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!("test fake: force_garbage_collection outside this test")
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn for<'a> Fn(&'a persist::dbpf::TGI) -> bool>,
    ) -> Option<Vec<persist::dbpf::TGI>> {
        unreachable!("test fake: get_available_resource_list outside this test")
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<persist::dbpf::TGI>> {
        unreachable!("test fake: get_available_resource_list_for_type outside this test")
    }
    fn get_new_resource(&self, _: &persist::dbpf::TGI, _: u32) -> Option<framework::DynObj> {
        unreachable!("test fake: get_new_resource outside this test")
    }
    fn get_private_resource(&self, _: &persist::dbpf::TGI, _: u32) -> Option<framework::DynObj> {
        unreachable!("test fake: get_private_resource outside this test")
    }
    fn register_db_segment_back(&self, _: &Rc<dyn av_iface::PersistDBSegment + 'static>) -> bool {
        unreachable!("test fake: register_db_segment_back outside this test")
    }
    fn save_resource(
        &self,
        _: &Rc<dyn av_iface::PersistResourceInterface + 'static>,
        _: &persist::dbpf::TGI,
        _: Option<&Rc<dyn av_iface::PersistDBSegment + 'static>>,
    ) -> bool {
        unreachable!("test fake: save_resource outside this test")
    }
    fn test_for_key(&self, _: &persist::dbpf::TGI) -> bool {
        unreachable!("test fake: test_for_key outside this test")
    }
    fn unregister_db_segment(&self, _: &Rc<dyn av_iface::PersistDBSegment + 'static>) -> bool {
        unreachable!("test fake: unregister_db_segment outside this test")
    }
}

fn exemplar(floats: &[f32]) -> Rc<dyn ResExemplarInterface> {
    let ex = ::av_lib::sc_res_exemplar::ResExemplar::new();
    let p: Rc<dyn PropertyInterface> = ::av_lib::property::Property::new(PROP).into_rc();
    p.get_property_value().set_float32_values(floats);
    ex.as_isc_property_holder().unwrap().add_property(Some(&p), false);
    ex
}

fn install(ex: Option<Rc<dyn ResExemplarInterface>>) {
    ctx().set_rm(Some(Rc::new(SpRm(Rc::new(Rm(ex))))));
}

#[test]
fn from_key_matches_pairs() {
    // 7 floats: the 7th is dropped by `GetCount() >> 1`.
    let f = [0.0f32, 1.0, 10.0, 5.0, 10.0, 7.0, 99.0];
    install(Some(exemplar(&f)));
    let mut c = ResponseCurve::new();
    assert!(c.set_response_curve_data_from_key(&KEY, PROP));
    let mut want = ResponseCurve::new();
    want.set_response_curve_data(&[
        GridPoint { x: 0.0, y: 1.0 },
        GridPoint { x: 10.0, y: 5.0 },
        GridPoint { x: 10.0, y: 7.0 },
    ]);
    assert_eq!(c, want);
    ctx().set_rm(None);
}

#[test]
fn from_key_missing_leaves_curve() {
    let seed = [GridPoint { x: 1.0, y: 2.0 }, GridPoint { x: 3.0, y: 4.0 }];
    let mut before = ResponseCurve::new();
    before.set_response_curve_data(&seed);
    // If the resource lookup fails, the call returns false and the curve is left untouched.
    install(None);
    let mut c = before.clone();
    assert!(!c.set_response_curve_data_from_key(&KEY, PROP));
    assert_eq!(c, before);
    // If the property is missing, the call returns false and the curve is left untouched.
    install(Some(exemplar(&[0.0, 1.0])));
    assert!(!c.set_response_curve_data_from_key(&KEY, PROP + 1));
    assert_eq!(c, before);
    // Property with no pairs: SetResponseCurveData of an empty vector clears and gives false.
    install(Some(exemplar(&[5.0])));
    assert!(!c.set_response_curve_data_from_key(&KEY, PROP));
    assert_eq!(c, ResponseCurve::new());
    ctx().set_rm(None);
}
