//! F14: the `SetOrGet`* of the control table that were missing, the null-parent script window,
//! the second enum context and the path view's Update, with the generated fakes and small
//! window doubles.
use super::*;
use ::av_networks::fakes::{Call, Val};
use av_iface::prelude::ctx;
use av_win::controls::slider::{WinSlider, WinSliderInterface};

use ::av_networks::fakes::{
    FakeFireProtectionSimulatorInterface, FakeOccupantInterface, FakePoliceSimulatorInterface,
    FakePowerSimulatorInterface, FakeResidentialSimulatorInterface,
};

/// A dialog whose every child lookup gives the same slider.
struct Dlg {
    win: av_win::win::Window,
    slider: Rc<WinSlider>,
}
impl WinInterface for Dlg {
    av_win::impl_win_plumbing!(win);
    fn get_child_as_recursive(&self, _id: u32, _iid: u32) -> Option<WinRef> {
        Some(self.slider.clone())
    }
}
fn dlg(value: i32) -> Dlg {
    // SetStaticControlSimoleons needs LM()->GetLanguageUtility(0): the real manager's.
    let lm = Rc::new(RefCell::new(framework::language::LanguageManager::new()));
    av_win::controls::value_support::set_language_utility(Some(Rc::new(
        av_win::controls::value_support::LanguageManagerUtility::new(lm),
    )));
    let s = WinSlider::new();
    s.set_minimum_value(0);
    s.set_maximum_value(1000);
    s.set_value(value);
    Dlg { win: av_win::win::Window::new(), slider: s }
}
fn param(d: &Dlg, key: u32) -> Option<framework::variant::VariantValue> {
    d.slider.get_param(key).map(|v| v.borrow().clone())
}
fn pct_arg(c: &Call<'_, '_>, n: usize) -> f32 {
    c.any::<Percentage>(n).expect("SC4Percentage").0
}

/// The control table names 103 functions; spot checks of entries that read and write funding,
/// a building statistic and the commute.
#[test]
fn table_entries_name_their_functions() {
    assert_eq!(CONTROL_VALUE_FUNCTIONS.iter().filter(|f| f.is_some()).count(), 103);
    assert!(control_value_function(127).is_none());
    let same = |idx: u32, f: ControlValueFn| {
        assert_eq!(control_value_function(idx).map(|g| g as usize), Some(f as usize), "entry {idx}");
    };
    same(2, ViewInputControlQuery::set_or_get_fire_station_local_funding);
    same(99, ViewInputControlQuery::set_or_get_power_plant_local_funding);
    same(107, ViewInputControlQuery::set_or_get_occupant_goofy_stat);
    same(87, ViewInputControlQuery::set_or_get_residential_building_commute);
}

/// A slider function survives the trip through the window parameter: handles are non-zero, distinct
/// and name the same function again; zero and unknown values name none.
#[test]
fn slider_function_handles_round_trip() {
    for (i, f) in SliderFunction::ALL.iter().enumerate() {
        assert_eq!(f.handle(), i + 1);
        assert_eq!(SliderFunction::from_handle(f.handle()), Some(*f));
    }
    assert_eq!(SliderFunction::from_handle(0), None);
    assert_eq!(SliderFunction::from_handle(SliderFunction::ALL.len() + 1), None);
    assert_eq!(SliderFunction::from_handle(usize::MAX), None);
}

#[test]
fn funding_slider_value_rounds_to_nearest_even() {
    assert_eq!(funding_slider_value(0.5), 50);
    assert_eq!(funding_slider_value(1.0), 100);
    assert_eq!(funding_slider_value(0.125), 12); // 12.5 -> 12 (ties to even)
    assert_eq!(funding_slider_value(0.135), 14); // 13.5000005 -> 14
    assert_eq!(funding_slider_value(0.0), 0);
    assert_eq!(funding_slider_value(-0.2), -20);
}

#[test]
fn police_local_funding_get_and_set() {
    let ps = FakePoliceSimulatorInterface::new("police");
    ctx().set_police_sim(Some(ps.clone() as Rc<dyn PoliceSimulatorInterface>));
    let got = Rc::new(Cell::new(0f32));
    let g = got.clone();
    ps.on("SetStationFunding", move |c| g.set(pct_arg(c, 1)));
    // Get: the slider's 75 becomes 0.75 for SetStationFunding.
    let d = dlg(75);
    assert!(ViewInputControlQuery::set_or_get_police_station_local_funding(&d, 7, false, None));
    assert_eq!(got.get(), 75f32 * 0.01f32);
    // Set: GetStationFunding's money (-40, sign-extended) and 0.62 -> slider 62.
    ps.on("GetStationFunding", |c| {
        c.out(1, u64::from((-40i32).cast_unsigned()));
        c.any_mut::<Percentage>(2).expect("pct").0 = 0.62;
        c.ret = Val::Int(1);
    });
    let d = dlg(3);
    assert!(ViewInputControlQuery::set_or_get_police_station_local_funding(&d, 7, true, None));
    assert_eq!(d.slider.get_value(), 62);
    assert!(matches!(param(&d, PARAM_SLIDER_MONEY), Some(framework::variant::VariantValue::Sint64(-40))));
    // The slider keeps the function as a typed handle, never as a code address.
    let f = SliderFunction::PoliceStationLocalFunding.handle();
    assert!(matches!(param(&d, PARAM_SLIDER_FUNCTION), Some(framework::variant::VariantValue::VoidPtr(p)) if p == f));
    assert!(param(&d, PARAM_SLIDER_IDS).is_none());
    ctx().set_police_sim(None);
}

#[test]
fn fire_local_funding_get_and_set() {
    let fs = FakeFireProtectionSimulatorInterface::new("fire");
    ctx().set_fire_protection_sim(Some(fs.clone() as Rc<dyn FireProtectionSimulatorInterface>));
    let got = Rc::new(Cell::new(0f32));
    let g = got.clone();
    fs.on("SetStationFunding", move |c| g.set(pct_arg(c, 1)));
    let d = dlg(120);
    assert!(ViewInputControlQuery::set_or_get_fire_station_local_funding(&d, 7, false, None));
    assert_eq!(got.get(), 120f32 * 0.01f32);
    fs.on("GetStationFunding", |c| {
        c.out(1, 900);
        c.any_mut::<Percentage>(2).expect("pct").0 = 1.1;
        c.ret = Val::Int(1);
    });
    let d = dlg(0);
    assert!(ViewInputControlQuery::set_or_get_fire_station_local_funding(&d, 7, true, None));
    assert_eq!(d.slider.get_value(), 110);
    assert!(matches!(param(&d, PARAM_SLIDER_MONEY), Some(framework::variant::VariantValue::Sint64(900))));
    ctx().set_fire_protection_sim(None);
}

#[test]
fn power_plant_local_funding_branches() {
    let pw = FakePowerSimulatorInterface::new("power");
    ctx().set_power_sim(Some(pw.clone() as Rc<dyn PowerSimulatorInterface>));
    let got = Rc::new(Cell::new(0f32));
    let g = got.clone();
    pw.on("SetPowerPlantFundingPercentage", move |c| g.set(pct_arg(c, 1)));
    let d = dlg(40);
    assert!(ViewInputControlQuery::set_or_get_power_plant_local_funding(&d, 7, false, None));
    assert_eq!(got.get(), 40f32 * 0.01f32);
    // Set: the percentage query fails -> false and the slider untouched.
    pw.ret("GetPowerPlantFundingPercentage", Val::Int(0));
    let d = dlg(5);
    assert!(!ViewInputControlQuery::set_or_get_power_plant_local_funding(&d, 7, true, None));
    assert_eq!(d.slider.get_value(), 5);
    // The cost query fails -> false.
    pw.on("GetPowerPlantFundingPercentage", |c| {
        c.any_mut::<Percentage>(1).expect("pct").0 = 0.9;
        c.ret = Val::Int(1);
    });
    pw.ret("GetMonthlyPowerGenerationCost", Val::Int(0));
    assert!(!ViewInputControlQuery::set_or_get_power_plant_local_funding(&d, 7, true, None));
    // Both: the slider gets 90 and the cost.
    pw.on("GetMonthlyPowerGenerationCost", |c| {
        c.out(1, 1234);
        c.ret = Val::Int(1);
    });
    assert!(ViewInputControlQuery::set_or_get_power_plant_local_funding(&d, 7, true, None));
    assert_eq!(d.slider.get_value(), 90);
    assert!(matches!(param(&d, PARAM_SLIDER_MONEY), Some(framework::variant::VariantValue::Sint64(1234))));
    ctx().set_power_sim(None);
}

#[test]
fn school_and_hospital_local_funding() {
    let rs = FakeResidentialSimulatorInterface::new("res");
    ctx().set_residential_sim(Some(rs.clone() as Rc<dyn ResidentialSimulatorInterface>));
    // Query fails: false, nothing else.
    rs.ret("GetSchoolQueryData", Val::Int(0));
    let d = dlg(10);
    assert!(!ViewInputControlQuery::set_or_get_school_local_staff_funding(&d, 7, true, None));
    assert_eq!(rs.count("SetOccupantFundingPercentages"), 0);
    let fill = |c: &mut Call<'_, '_>| {
        let q = c.any_mut::<ResidentialSimulatorQueryData>(1).expect("tQueryData");
        q.budget_factor_40 = 0.25;
        q.budget_value_44 = 0xffff_fff0;
        q.budget_factor_48 = 0.75;
        q.budget_value_4c = 33;
        c.ret = Val::Int(1);
    };
    rs.on("GetSchoolQueryData", fill);
    rs.on("GetHospitalQueryData", fill);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let s = seen.clone();
    rs.on("SetOccupantFundingPercentages", move |c| s.borrow_mut().push((pct_arg(c, 1), pct_arg(c, 2), c.int(3) != 0)));
    // Get of the staff slider: staff = 0.6, bus kept, school flag on.
    let d = dlg(60);
    assert!(ViewInputControlQuery::set_or_get_school_local_staff_funding(&d, 7, false, None));
    // Get of the ambulance slider: ambulance = 0.3, staff kept, hospital (flag off).
    let d = dlg(30);
    assert!(ViewInputControlQuery::set_or_get_hospital_local_ambulance_funding(&d, 7, false, None));
    assert_eq!(*seen.borrow(), vec![(60f32 * 0.01, 0.75, true), (0.25, 30f32 * 0.01, false)]);
    // Set of the staff slider: 25, the money zero-extended, the school ids.
    let d = dlg(0);
    assert!(ViewInputControlQuery::set_or_get_school_local_staff_funding(&d, 7, true, None));
    assert_eq!(d.slider.get_value(), 25);
    assert!(matches!(param(&d, PARAM_SLIDER_MONEY), Some(framework::variant::VariantValue::Sint64(0xffff_fff0))));
    assert!(
        matches!(param(&d, PARAM_SLIDER_IDS), Some(framework::variant::VariantValue::ArrayUint32(v)) if v == SCHOOL_CONTROL_ID_ARRAY)
    );
    // Set of the bus slider: 75, money 33, no ids.
    let d = dlg(0);
    assert!(ViewInputControlQuery::set_or_get_school_local_bus_funding(&d, 7, true, None));
    assert_eq!(d.slider.get_value(), 75);
    assert!(param(&d, PARAM_SLIDER_IDS).is_none());
    // Hospital staff: the hospital ids.
    let d = dlg(0);
    assert!(ViewInputControlQuery::set_or_get_hospital_local_staff_funding(&d, 7, true, None));
    assert!(
        matches!(param(&d, PARAM_SLIDER_IDS), Some(framework::variant::VariantValue::ArrayUint32(v)) if v == HOSPITAL_CONTROL_ID_ARRAY)
    );
    ctx().set_residential_sim(None);
}

#[test]
fn occupant_wrappers_need_an_occupant() {
    let d = dlg(0);
    type F = fn(&dyn WinInterface, u32, bool, Option<&Rc<dyn OccupantInterface>>) -> bool;
    let fs: [F; 8] = [
        ViewInputControlQuery::set_or_get_airport_occupant_noise_pollution,
        ViewInputControlQuery::set_or_get_airport_occupant_lost_luggage,
        ViewInputControlQuery::set_or_get_airport_occupant_maintenance_cost,
        ViewInputControlQuery::set_or_get_airport_occupant_usage,
        ViewInputControlQuery::set_or_get_airport_occupant_capacity,
        ViewInputControlQuery::set_or_get_seaport_occupant_usage,
        ViewInputControlQuery::set_or_get_seaport_occupant_capacity,
        ViewInputControlQuery::set_or_get_seaport_occupant_maintenance_cost,
    ];
    for f in fs {
        assert!(!f(&d, 7, true, None));
    }
    // The RCI ratings and the commute: no occupant (or get) is true and touches nothing.
    let rs: [F; 7] = [
        ViewInputControlQuery::set_or_get_rci_building_pollution,
        ViewInputControlQuery::set_or_get_rci_building_garbage,
        ViewInputControlQuery::set_or_get_rci_building_crime,
        ViewInputControlQuery::set_or_get_rci_building_traffic,
        ViewInputControlQuery::set_or_get_residential_building_eq,
        ViewInputControlQuery::set_or_get_residential_building_hq,
        ViewInputControlQuery::set_or_get_residential_building_commute,
    ];
    let o = FakeOccupantInterface::new("occ");
    let occ: Rc<dyn OccupantInterface> = o.clone();
    for f in rs {
        assert!(f(&d, 7, true, None));
        assert!(f(&d, 7, false, Some(&occ)));
    }
    assert_eq!(::av_networks::fakes::log_take().matches("occ.").count(), 0);
}

#[test]
fn airport_occupant_wrapper_reads_the_cell() {
    // Get of the airport usage is true without touching the lot (the cell comes from the
    // occupant's GetBoundingCityCells, the bounding city cells call).
    let o = FakeOccupantInterface::new("occ");
    o.on("GetBoundingCityCells", |c| {
        let r = c.any_mut::<GridRect<i32>>(0).expect("rect");
        r.x1 = 3;
        r.y1 = 4;
    });
    let occ: Rc<dyn OccupantInterface> = o.clone();
    let d = dlg(0);
    let _ = ::av_networks::fakes::log_take();
    ViewInputControlQuery::set_or_get_airport_occupant_usage(&d, 7, false, Some(&occ));
    assert_eq!(o.count("GetBoundingCityCells"), 1);
}

#[test]
fn script_window_with_no_parent_needs_the_service() {
    let key = av_iface::iface::ResourceKey { type_id: 0, group_id: QUERY_DIALOG_GROUP, instance_id: 1 };
    assert!(create_window_from_script_no_parent(&key, 0x1000_0005).is_none());
}

/// A dialog whose `EnumChildren` hands one child to the callback.
struct EnumDlg {
    win: av_win::win::Window,
    child: WinRef,
}
impl WinInterface for EnumDlg {
    av_win::impl_win_plumbing!(win);
    fn enum_children(&self, iid: u32, f: &mut dyn FnMut(&dyn WinInterface, u32, &WinRef) -> bool) -> bool {
        f(self, iid, &self.child)
    }
}
thread_local! {
    static SEEN: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
}
fn record(_p: Option<&dyn WinInterface>, id: u32, _c: &WinRef, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
    SEEN.with(|s| s.borrow_mut().push((id, o.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize))));
    true
}

#[test]
fn enum_dialog_ctx2_passes_the_second_context() {
    struct H;
    impl QueryMessageHooks for H {}
    let d: WinRef = Rc::new(EnumDlg { win: av_win::win::Window::new(), child: WinSlider::new() });
    let o = FakeOccupantInterface::new("ctx2");
    let occ: Rc<dyn OccupantInterface> = o.clone();
    H.enum_dialog_ctx2(&d, record, &occ);
    let want = Rc::as_ptr(&occ).cast::<()>() as usize;
    assert_eq!(SEEN.with(|s| s.borrow().clone()), vec![(IID_QUERY_ENUM, want)]);
    ENUM_CONTEXT2.with(|c| assert!(c.borrow().is_none(), "the original only ever stores 0"));
}

#[test]
fn query_path_view_update_draws_through_the_double() {
    use ::av_networks::path_view::{PathDrawContext, PathVertex};
    struct Log(Rc<RefCell<Vec<String>>>);
    impl PathDrawContext for Log {
        fn draw_prims(&mut self, p: u32, f: u32, n: u32, _v: &[PathVertex]) {
            self.0.borrow_mut().push(format!("D {p} {f} {n}"));
        }
        fn depth_offset(&self) -> i32 {
            4
        }
        fn set_depth_offset(&mut self, o: i32) {
            self.0.borrow_mut().push(format!("DO {o}"));
        }
        fn reset_model_view_transform(&mut self) {}
        fn set_model_transform(&mut self, _t: &Transform) {}
        fn set_render_state(&mut self, _s: &::av_scene3d::packed_render_state::PackedRenderStateBits) {}
        fn set_texture(&mut self, _t: i32, _s: i32) {}
        fn set_tex_wrap_modes(&mut self, _s: i32, _t: i32, _st: i32) {}
    }
    let pv = QueryPathView::new();
    {
        let mut p = pv.pv.borrow_mut();
        p.initialized = true;
        p.new_path(0xff, 1.0, 0);
        p.add_path_vertex(&Vector3 { x: 0.0, y: 0.0, z: 0.0 });
        p.add_path_vertex(&Vector3 { x: 4.0, y: 0.0, z: 0.0 });
    }
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut dc: Box<dyn PathDrawContext> = Box::new(Log(log.clone()));
    assert!(pv.pv.borrow().update(&mut *dc));
    assert_eq!(*log.borrow(), ["DO 15", "D 1 10 4", "DO 4"]);
}
