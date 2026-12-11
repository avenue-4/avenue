//! Covers the two debug pick dialogs and the connection occupants of `PlaceLot`, run without an event canvas, so `DoModalWin` returns at once instead of looping.
use super::*;
use ::av_networks::fakes::Val;
use av_iface::prelude::ctx;

use ::av_networks::fakes::{
    FakeApplicationInterface, FakeCityInterface, FakeFireProtectionSimulatorInterface, FakeISLWinLocationSaver,
    FakeLotConfigurationInterface, FakeLotConfigurationManagerInterface, FakeOccupantInterface,
    FakeOccupantManagerInterface, FakePoliceSimulatorInterface, FakePropManagerInterface, FakePropOccupantInterface,
    FakeResidentialSimulatorInterface, FakeTerrainInterface, FakeView3DWinInterface,
};

fn saver() -> Rc<FakeISLWinLocationSaver> {
    let s = FakeISLWinLocationSaver::new("saver");
    ctx().set_win_location_saver(Some(s.clone() as Rc<dyn ISLWinLocationSaver>));
    s
}

#[test]
fn type_pick_dialog_returns_the_selected_row() {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let s = saver();
    let before = wm.valid_windows().len();
    let mut names = Vec::new();
    let r = type_pick_dialog(&TYPE_PICK_LOT, 0x22, &[0x11, 0x22, 0x33], &mut |id, t| {
        names.push((id, t.as_str().to_string()));
        *t = EngineString::from_str(&format!("name {id:x}"));
    });
    // The name callback sees the "0x%08x" text of its row; the selected row (0x22) comes back.
    assert_eq!(names, vec![(0x11, "0x00000011".into()), (0x22, "0x00000022".into()), (0x33, "0x00000033".into())]);
    assert_eq!(r, 0x22);
    assert_eq!(s.count("RestoreWindowLocation"), 1);
    assert_eq!(s.count("SaveWindowLocation"), 1);
    // The dialog is destroyed.
    assert_eq!(wm.valid_windows().len(), before);
    // A current id that is not in the list: the grid in listbox mode keeps its first row
    // selected, so that row's id comes back.
    assert_eq!(type_pick_dialog(&TYPE_PICK_BUILDING, 0x99, &[0x11, 0x22], &mut |_, _| {}), 0x11);
    // No ids at all: no row, the current id stays.
    assert_eq!(type_pick_dialog(&TYPE_PICK_BUILDING, 0x99, &[], &mut |_, _| {}), 0x99);
    ctx().set_win_location_saver(None);
}

#[test]
fn lot_pick_names_come_from_the_lot_configuration() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let _s = saver();
    let p = ViewInputControlPlaceLot::new_rc(0, 0, 0, false);
    p.lot_config_ids.borrow_mut().insert(0x500);
    let lcm = FakeLotConfigurationManagerInterface::new("lcm");
    let cfg = FakeLotConfigurationInterface::new("cfg");
    lcm.ret("GetLotConfiguration", Val::obj(cfg.clone() as Rc<dyn LotConfigurationInterface>));
    *p.lot_config_manager.borrow_mut() = Some(lcm.clone() as Rc<dyn LotConfigurationManagerInterface>);
    let _ = ::av_networks::fakes::log_take();
    assert_eq!(p.do_user_lot_configuration_type_pick(0x500), 0x500);
    let log = ::av_networks::fakes::log_take();
    assert!(log.contains("lcm.GetLotConfiguration(0x500)"), "{log}");
    assert!(log.contains("cfg.GetName("), "{log}");
    ctx().set_win_location_saver(None);
}

#[test]
fn connection_occupants_are_inserted() {
    // StaticInit of the connection occupants registers a shutdown callback on SL::spSC4.
    let app = FakeApplicationInterface::new("app");
    ctx().set_app(Some(app.clone() as Rc<dyn ApplicationInterface>));
    // Posting an occupant message reads the second message server, which is reset here first.
    ::av_lib::occupant::reset_message_server2();
    ctx().set_ms2(Some(MessageServer2::new() as Rc<dyn MessageServer2Interface>));
    // Init places the connection at its cell (spCity, its terrain).
    let city = FakeCityInterface::new("city");
    let terrain = FakeTerrainInterface::new("terrain");
    city.ret("GetTerrain", Val::obj(terrain.clone() as Rc<dyn TerrainInterface>));
    city.ret("CellWidthX", Val::F32(16.0)).ret("CellWidthZ", Val::F32(16.0));
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    let om = FakeOccupantManagerInterface::new("om");
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    let b = FakeOccupantInterface::new("bld");
    let building: Rc<dyn OccupantInterface> = b.clone();
    let p = ViewInputControlPlaceLot::new_rc(0, 0, 0, false);
    let seen = Rc::new(RefCell::new(Vec::<u32>::new()));
    let s2 = seen.clone();
    om.on("InsertOccupant", move |c| {
        let o = c.any::<Rc<dyn OccupantInterface>>(0).expect("occupant");
        let com = ::av_networks::underground_connection_occupant_com::UndergroundConnectionOccupantCom::of(o)
            .expect("connection occupant");
        s2.borrow_mut().push(com.clsid());
        assert!(com.base().building_occupant.borrow().is_some());
        c.ret = Val::Int(1);
    });
    p.insert_connection_occupant(false, &[1.0, 2.0, 3.0], &building);
    p.insert_connection_occupant(true, &[4.0, 5.0, 6.0], &building);
    assert_eq!(om.count("InsertOccupant"), 2);
    let pipe = ::av_networks::underground_connection_occupant_com::UndergroundConnectionOccupantCom::new_pipe().clsid();
    let subway =
        ::av_networks::underground_connection_occupant_com::UndergroundConnectionOccupantCom::new_subway().clsid();
    assert_eq!(*seen.borrow(), vec![pipe, subway]);
    ctx().set_occupant_manager(None);
    ctx().set_app(None);
    ctx().set_city(None);
    ctx().set_ms2(None);
    ::av_lib::occupant::reset_message_server2();
}

/// `get_building_preview_model` sets the bool property 0x029244db to true (never 0x029144db) on both the primary building preview prop and each preview prop created from the lot configuration.
#[test]
fn get_building_preview_model_sets_property_0x029244db() {
    let fire = FakeFireProtectionSimulatorInterface::new("fire");
    let police = FakePoliceSimulatorInterface::new("police");
    let res = FakeResidentialSimulatorInterface::new("res");
    let pm = FakePropManagerInterface::new("pm");
    let terrain = FakeTerrainInterface::new("terrain");
    terrain.ret("CellWidth", Val::F32(16.0));
    ctx().set_fire_protection_sim(Some(fire as Rc<dyn FireProtectionSimulatorInterface>));
    ctx().set_police_sim(Some(police as Rc<dyn PoliceSimulatorInterface>));
    ctx().set_residential_sim(Some(res as Rc<dyn ResidentialSimulatorInterface>));
    ctx().set_prop_manager(Some(pm.clone() as Rc<dyn PropManagerInterface>));
    ctx().set_terrain(Some(terrain as Rc<dyn TerrainInterface>));

    let view = FakeView3DWinInterface::new("view");
    view.ret("GetCoverageHelper", Val::obj(Rc::new(CoverageRadiusEffectHelper::new())));

    let p = ViewInputControlPlaceLot::new_rc(0, 0, 0, false);
    *p.base.view3d.borrow_mut() = Some(view as Rc<dyn View3DWinInterface>);

    // The preview property is set in `setup_preview_building` on the primary preview prop.
    let occ1_real = ::av_lib::occupant::Occupant::new();
    let h1 = occ1_real.as_property_holder().expect("holder1");
    let occ1 = FakeOccupantInterface::new("occ1");
    occ1.ret("AsPropertyHolder", Val::obj(h1.clone()));
    let prop1 = FakePropOccupantInterface::new("prop1");
    prop1.ret("AsOccupant", Val::obj(occ1 as Rc<dyn OccupantInterface>));
    *p.preview_prop.borrow_mut() = Some(prop1 as Rc<dyn PropOccupantInterface>);
    p.setup_preview_building();
    let mut b1 = false;
    assert!(prop_bool(&*h1, 0x0292_44db, &mut b1) && b1);
    assert!(!h1.has_property(0x0291_44db));

    // The preview property is also set inside the loop over preview props in `get_building_preview_model`.
    let occ2_real = ::av_lib::occupant::Occupant::new();
    let h2 = occ2_real.as_property_holder().expect("holder2");
    ::av_lib::property::PropertyHelp::set_property_value_bool(&*h2, 0x4a89_fcf3, true);
    let occ2 = FakeOccupantInterface::new("occ2");
    occ2.ret("AsPropertyHolder", Val::obj(h2.clone()));
    let prop2 = FakePropOccupantInterface::new("prop2");
    prop2.ret("AsOccupant", Val::obj(occ2 as Rc<dyn OccupantInterface>));
    let prop2_rc: Rc<dyn PropOccupantInterface> = prop2;
    pm.ret("IsPropTypeValid", Val::Int(1));
    pm.on("CreateProp", move |c| {
        *c.any_mut::<Option<Rc<dyn PropOccupantInterface>>>(1).expect("out prop") = Some(prop2_rc.clone());
        c.ret = Val::Int(1);
    });
    let lc = FakeLotConfigurationInterface::new("lc");
    let objs = Rc::new(vec![Rc::new(LotConfigObject { kind: 1, flags_1: 0, ids: vec![0x77], ..Default::default() })]);
    lc.ret("GetLotConfigurationObjectArray", Val::obj(objs));
    let lcm = FakeLotConfigurationManagerInterface::new("lcm");
    lcm.ret("GetLotConfiguration", Val::obj(lc as Rc<dyn LotConfigurationInterface>));
    *p.lot_config_manager.borrow_mut() = Some(lcm as Rc<dyn LotConfigurationManagerInterface>);
    *p.texture_binding.borrow_mut() =
        Some(Rc::new(::av_scene3d::texture_binding::TextureBindingRef::standalone(vec![0])));

    p.get_building_preview_model();
    let mut b2 = false;
    assert!(prop_bool(&*h2, 0x0292_44db, &mut b2) && b2);
    assert!(!h2.has_property(0x0291_44db));

    ctx().set_fire_protection_sim(None);
    ctx().set_police_sim(None);
    ctx().set_residential_sim(None);
    ctx().set_prop_manager(None);
    ctx().set_terrain(None);
    let _ = ::av_networks::fakes::log_take();
}
