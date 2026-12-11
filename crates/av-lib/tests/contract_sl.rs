//! Contract tests of the game context's city and view scopes (docs/CONTRACT-TESTS.md): which scope callback writes each SL global, in which order, and which ones it leaves alone. The record of writes is the context's (`World::slot_sets`), so the facts hold whichever storage the slots have.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{FakeCity, World, original};

/// The globals the city init callback writes, in the order of its stores: spTerrain and spTerrainMap both from the one `GetTerrain` call, then one getter per global, sp24HourClock (`Get24HourClock`) before spHistoryWarehouse.
const CITY_INIT_ORDER: [&str; 52] = [
    "spTerrain",
    "spTerrainMap",
    "spSurfaceWater",
    "spDemolition",
    "spDispatchManager",
    "spLotManager",
    "spOccupantManager",
    "spPropManager",
    "spZoneManager",
    "spLotConfigurationManager",
    "spEffectsManager",
    "spLotDeveloper",
    "spTractDeveloper",
    "spLandfillDeveloper",
    "spAirportDeveloper",
    "spSeaportDeveloper",
    "spAdvisorSystem",
    "spTutorialSystem",
    "spDisasterLayer",
    "spParkManager",
    "spVehicleManager",
    "spPedestrianManager",
    "spAircraftManager",
    "spWatercraftManager",
    "spTrafficNetworkMap",
    "spNetworkLotManager",
    "spSimulator",
    "spAuraSim",
    "spBudgetSim",
    "spBuildingDevelopmentSim",
    "spCommercialSim",
    "spCrimeSim",
    "spDemandSim",
    "spFireProtectionSim",
    "spFlammabilitySim",
    "spFloraSim",
    "spIndustrialSim",
    "spLandValueSim",
    "spNeighborsSim",
    "spOrdinanceSim",
    "spPlumbingSim",
    "spPoliceSim",
    "spPollutionSim",
    "spPowerSim",
    "spResidentialSim",
    "spTrafficSim",
    "spWeatherSim",
    "spZoneDeveloper",
    "spCivicBuildingSim",
    "spPropDeveloper",
    "sp24HourClock",
    "spHistoryWarehouse",
];

/// The globals the city shutdown callback zeroes, in the order of its stores. spTerrainView, zeroed between spTerrainMap and spDemolition, has no slot here (nothing ever sets it), so it is not in the record.
const CITY_SHUTDOWN_ORDER: [&str; 52] = [
    "spSurfaceWater",
    "spTerrain",
    "spTerrainMap",
    "spDemolition",
    "spDispatchManager",
    "spLotManager",
    "spOccupantManager",
    "spPropManager",
    "spZoneManager",
    "spLotConfigurationManager",
    "spEffectsManager",
    "spSimulator",
    "spLotDeveloper",
    "spTractDeveloper",
    "spLandfillDeveloper",
    "spAirportDeveloper",
    "spSeaportDeveloper",
    "spAdvisorSystem",
    "spTutorialSystem",
    "spDisasterLayer",
    "spParkManager",
    "spVehicleManager",
    "spPedestrianManager",
    "spAircraftManager",
    "spWatercraftManager",
    "spTrafficNetworkMap",
    "spNetworkLotManager",
    "spAuraSim",
    "spBudgetSim",
    "spBuildingDevelopmentSim",
    "spCommercialSim",
    "spCrimeSim",
    "spDemandSim",
    "spFireProtectionSim",
    "spFlammabilitySim",
    "spFloraSim",
    "spIndustrialSim",
    "spLandValueSim",
    "spNeighborsSim",
    "spOrdinanceSim",
    "spPlumbingSim",
    "spPoliceSim",
    "spPollutionSim",
    "spPowerSim",
    "spResidentialSim",
    "spTrafficSim",
    "spWeatherSim",
    "spZoneDeveloper",
    "spCivicBuildingSim",
    "spPropDeveloper",
    "sp24HourClock",
    "spHistoryWarehouse",
];

/// The view globals, in the order the view init stores them and the view shutdown zeroes them.
const VIEW_ORDER: [&str; 6] =
    ["spView3D", "spView3DWin", "spModelMaker", "spRenderer", "spViewUtilities", "spLightingManager"];

fn names(sets: &[SlotSet]) -> Vec<&'static str> {
    sets.iter().map(|s| s.slot).collect()
}

/// Behaviour: `OnCityCreate` writes spCity, and nothing else, from its argument, and answers true.
/// Why: every city-scope reader before the city's init finds the city through spCity only; the other 52 globals are still null.
#[test]
fn on_city_create_writes_sp_city_only() {
    let fact = original!("SL::OnCityCreate", "OnCityCreate stores spCity and nothing else");
    let w = World::builder().build();
    let city: Rc<dyn CityInterface> = FakeCity::new().rc();
    assert!(sl_accessor::on_city_create(Some(city)), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), ["spCity"], "{fact}");
    assert!(sets[0].set && sets[0].by == Some(SlFn::CityCreate), "{fact}");
}

/// Behaviour: the city init fills the 52 other city globals from spCity's getters, in a fixed order, storing what each getter answers (null included), and answers true.
/// It makes one virtual call on spCity per global, storing each result right after the call, in the order of `CITY_INIT_ORDER`; spTerrain and spTerrainMap share one `GetTerrain` call.
/// Why: the city components' Init runs after this and reads these globals; one missing or swapped store gives a component another one's pointer.
#[test]
fn on_city_init_fills_the_city_scope_in_order() {
    let fact = original!("SL::OnCityInit", "OnCityInit stores the 52 city globals in this order");
    let om = Rc::new(NullOccupants);
    let city = FakeCity::new().with_occupant_manager(om.clone()).rc();
    let w = World::builder().city(city).build();
    assert!(sl_accessor::on_city_init(), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), CITY_INIT_ORDER, "{fact}");
    assert!(sets.iter().all(|s| s.by == Some(SlFn::CityInit)), "{fact}");
    // The stored value is the getter's answer: only the occupant manager is there.
    let stored: Vec<&str> = sets.iter().filter(|s| s.set).map(|s| s.slot).collect();
    assert_eq!(stored, ["spOccupantManager"], "{fact}");
}

/// Behaviour: the city shutdown zeroes the city globals in its own order (not the init's order) and leaves spCity alone; true.
/// Why: the city's Shutdown runs it while the city still exists; code after it that reads spCity (a later post-shutdown step, the city's destructor) still finds the city. spCity is zeroed only by the destroy callback.
#[test]
fn on_city_shutdown_zeroes_the_city_scope_but_not_sp_city() {
    let fact = original!("SL::OnCityShutdown", "OnCityShutdown zeroes the city globals in this order, not spCity");
    let city = FakeCity::new().rc();
    let w = World::builder().city(city).build();
    assert!(sl_accessor::on_city_shutdown(), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), CITY_SHUTDOWN_ORDER, "{fact}");
    assert!(sets.iter().all(|s| !s.set && s.by == Some(SlFn::CityShutdown)), "{fact}");
}

/// Behaviour: the city destroy callback zeroes spCity only when it is the city being destroyed; true either way.
/// Why: a city destroyed after another one was created (a region switch) must not clear the new city's global.
#[test]
fn on_city_destroy_zeroes_sp_city_only_for_that_city() {
    let fact = original!("SL::OnCityDestroy", "OnCityDestroy zeroes spCity only when it is this city");
    let city: Rc<dyn CityInterface> = FakeCity::new().rc();
    let other: Rc<dyn CityInterface> = FakeCity::new().rc();
    let w = World::builder().city(city.clone()).build();
    assert!(sl_accessor::on_city_destroy(Some(&other)), "{fact}");
    assert!(w.slot_sets().is_empty(), "{fact}");
    assert!(sl_accessor::on_city_destroy(Some(&city)), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), ["spCity"], "{fact}");
    assert!(!sets[0].set && sets[0].by == Some(SlFn::CityDestroy), "{fact}");
}

/// Behaviour: the view create callback stores spView3D from its argument; true.
/// Why: the view window's constructor publishes itself before the pre-city-init step runs the view init.
#[test]
fn on_view3d_create_writes_sp_view3d() {
    let fact = original!("SL::OnView3DCreate", "OnView3DCreate stores spView3D");
    let w = World::builder().build();
    let view: Rc<dyn View3DWinInterface> = Rc::new(View::default());
    assert!(sl_accessor::on_view3d_create(Some(view)), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), ["spView3D"], "{fact}");
    assert!(sets[0].set && sets[0].by == Some(SlFn::View3DCreate), "{fact}");
}

/// Behaviour: the view init answers false and writes nothing without spWinApp.
/// Why: the view is built before the app window exists in the region screen; the view globals stay null until a city view is made.
#[test]
fn on_view3d_init_without_the_app_window_writes_nothing() {
    let fact = original!("SL::OnView3DInit", "OnView3DInit is false and writes nothing without spWinSC4App");
    let w = World::builder().build();
    assert!(!sl_accessor::on_view3d_init(), "{fact}");
    assert!(w.slot_sets().is_empty(), "{fact}");
}

/// Behaviour: the view init stores the six view globals from the app window's view and its renderer, in order; true.
/// spView3D is the app window's `View3D`; spView3DWin, spModelMaker and spRenderer are further fields of the app window; spViewUtilities and spLightingManager are fields of the renderer.
/// Why: the renderer, model maker and lighting manager readers of the city view all start here.
#[test]
fn on_view3d_init_fills_the_view_scope_in_order() {
    let fact = original!("SL::OnView3DInit", "OnView3DInit stores the six view globals in this order");
    let renderer: Rc<dyn Render3DInterface> = Rc::new(Renderer);
    let view: Rc<dyn View3DWinInterface> = Rc::new(View { renderer: Some(renderer) });
    let app = Rc::new(av_testkit::FakeWinApp::new(Some(view)));
    let w = World::builder().win_app(app).build();
    assert!(sl_accessor::on_view3d_init(), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), VIEW_ORDER, "{fact}");
    assert!(sets.iter().all(|s| s.by == Some(SlFn::View3DInit)), "{fact}");
    let stored: Vec<&str> = sets.iter().filter(|s| s.set).map(|s| s.slot).collect();
    assert_eq!(stored, ["spView3D", "spRenderer"], "{fact}");
}

/// Behaviour: the view shutdown zeroes the six view globals in the same order; true.
/// spView3D is zeroed first and spLightingManager last.
/// Why: the view is destroyed after this; a reader that runs later finds null, not a dead view.
#[test]
fn on_view3d_shutdown_zeroes_the_view_scope_in_order() {
    let fact = original!("SL::OnView3DShutdown", "OnView3DShutdown zeroes the six view globals in this order");
    let w = World::builder().build();
    assert!(sl_accessor::on_view3d_shutdown(), "{fact}");
    let sets = w.slot_sets();
    assert_eq!(names(&sets), VIEW_ORDER, "{fact}");
    assert!(sets.iter().all(|s| !s.set && s.by == Some(SlFn::View3DShutdown)), "{fact}");
}

/// Behaviour: the services table names, for every SL global, the scope callbacks that write it, and its scope: what the functions above do.
/// The city init's 52 stores cover the city globals in `CITY_INIT_ORDER` (with the city create callback for spCity and the view init for the view globals).
/// Why: the table is what tooling and panic messages read to say who fills a slot; a row that disagrees with the functions sends a reader to the wrong place.
#[test]
fn the_services_table_names_who_writes_each_city_and_view_global() {
    let fact = original!("SL::OnCityInit", "the city globals are written by OnCityInit and zeroed by OnCityShutdown");
    let row =
        |sl: &str| SERVICES.iter().find(|r| r.sl == sl).unwrap_or_else(|| panic!("{sl} not in the table: {fact}"));
    for sl in CITY_INIT_ORDER {
        let r = row(sl);
        assert!(
            r.scope == Scope::City && r.set_by == [SlFn::CityInit] && r.reset_by == [SlFn::CityShutdown],
            "{sl}: {fact}"
        );
    }
    let city = row("spCity");
    assert!(city.set_by == [SlFn::CityCreate] && city.reset_by == [SlFn::CityDestroy], "{fact}");
    for sl in VIEW_ORDER {
        let r = row(sl);
        assert!(
            r.scope == Scope::View && r.set_by.contains(&SlFn::View3DInit) && r.reset_by == [SlFn::View3DShutdown],
            "{sl}: {fact}"
        );
    }
    // The table lists the city scope in OnCityInit's order, after spCity.
    let city_rows: Vec<&str> = SERVICES.iter().filter(|r| r.scope == Scope::City).map(|r| r.sl).collect();
    assert_eq!(city_rows[0], "spCity", "{fact}");
    assert_eq!(city_rows[1..], CITY_INIT_ORDER, "{fact}");
}

// ---- test doubles: interfaces only ----

struct NullOccupants;
impl Object for NullOccupants {}
impl FakeOccupantManagerInterface for NullOccupants {}

#[derive(Default)]
struct View {
    renderer: Option<Rc<dyn Render3DInterface>>,
}
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        None
    }
    fn get_model_maker(&self) -> Option<Rc<ModelMaker>> {
        None
    }
    fn get_renderer(&self) -> Option<Rc<dyn Render3DInterface>> {
        self.renderer.clone()
    }
}

struct Renderer;
impl Object for Renderer {}
impl FakeRender3DInterface for Renderer {
    fn get_view_utilities(&self) -> Option<Rc<ViewUtilities>> {
        None
    }
    fn get_lighting_manager(&self) -> Option<Rc<dyn LightingManagerInterface>> {
        None
    }
}
