//! The city and view lifecycle hooks, placed next to the table they write. They were moved from `av_lib::sl_accessor`, which re-exports them. The bodies are unchanged, written through the context, each run inside `ctx().during(SlFn::.., ..)`.
//! The app-scope hooks (`OnAppCreate`, `OnAppInit1`, `OnAppInit2`) need the app's concrete services and live in `avenue::sl`.

use std::rc::Rc;

use super::{SlFn, ctx};
use crate::{CityInterface, TerrainMapInterface, View3DWinInterface};

/// Stores the city as the current city. Always returns true.
pub fn on_city_create(city: Option<Rc<dyn CityInterface>>) -> bool {
    let c = ctx();
    c.during(SlFn::CityCreate, || c.set_city(city));
    true
}

/// Fills the city services from the city's getters, in a fixed order. `spTerrain` and `spTerrainMap` both come from `GetTerrain`. `sp24HourClock` comes from `Get24HourClock`, between `spPropDeveloper` and `spHistoryWarehouse`. Always returns true.
/// There is no null check on the city, so a missing city is not guarded against.
/// The service slots hold an `Rc` and no extra reference is taken. The city owns these services, so their lifetime matches in practice.
pub fn on_city_init() -> bool {
    let c = ctx();
    c.during(SlFn::CityInit, || {
        let city = c.city();
        let terrain = city.get_terrain();
        c.set_terrain(terrain.clone());
        c.set_terrain_map(terrain.map(|t| t as Rc<dyn TerrainMapInterface>));
        c.set_surface_water(city.get_surface_water());
        c.set_demolition(city.get_demolition_utility());
        c.set_dispatch_manager(city.get_dispatch_manager());
        c.set_lot_manager(city.get_lot_manager());
        c.set_occupant_manager(city.get_occupant_manager());
        c.set_prop_manager(city.get_prop_manager());
        c.set_zone_manager(city.get_zone_manager());
        c.set_lot_configuration_manager(city.get_lot_configuration_manager());
        c.set_effects_manager(city.get_effects_manager());
        c.set_lot_developer(city.get_lot_developer());
        c.set_tract_developer(city.get_tract_developer());
        c.set_landfill_developer(city.get_landfill_developer());
        c.set_airport_developer(city.get_airport_developer());
        c.set_seaport_developer(city.get_seaport_developer());
        c.set_advisor_system(city.get_advisor_system());
        c.set_tutorial_system(city.get_tutorial_system());
        c.set_disaster_layer(city.get_disaster_layer());
        c.set_park_manager(city.get_park_manager());
        c.set_vehicle_manager(city.get_vehicle_manager());
        c.set_pedestrian_manager(city.get_pedestrian_manager());
        c.set_aircraft_manager(city.get_aircraft_manager());
        c.set_watercraft_manager(city.get_watercraft_manager());
        c.set_traffic_network_map(city.get_traffic_network());
        c.set_network_lot_manager(city.get_network_lot_manager());
        c.set_simulator(city.get_simulator());
        c.set_aura_sim(city.get_aura_simulator());
        c.set_budget_sim(city.get_budget_simulator());
        c.set_building_development_sim(city.get_building_development_simulator());
        c.set_commercial_sim(city.get_commercial_simulator());
        c.set_crime_sim(city.get_crime_simulator());
        c.set_demand_sim(city.get_demand_simulator());
        c.set_fire_protection_sim(city.get_fire_protection_simulator());
        c.set_flammability_sim(city.get_flammability_simulator());
        c.set_flora_sim(city.get_flora_simulator());
        c.set_industrial_sim(city.get_industrial_simulator());
        c.set_land_value_sim(city.get_land_value_simulator());
        c.set_neighbors_sim(city.get_neighbors_simulator());
        c.set_ordinance_sim(city.get_ordinance_simulator());
        c.set_plumbing_sim(city.get_plumbing_simulator());
        c.set_police_sim(city.get_police_simulator());
        c.set_pollution_sim(city.get_pollution_simulator());
        c.set_power_sim(city.get_power_simulator());
        c.set_residential_sim(city.get_residential_simulator());
        c.set_traffic_sim(city.get_traffic_simulator());
        c.set_weather_sim(city.get_weather_simulator());
        c.set_zone_developer(city.get_zone_developer());
        c.set_civic_building_sim(city.get_civic_building_simulator());
        c.set_prop_developer(city.get_prop_developer());
        c.set_clock_24_hour(city.get24_hour_clock());
        c.set_history_warehouse(city.get_history_warehouse());
    });
    true
}

/// Resets the city services in a fixed order. Always returns true.
/// `spTerrainView` is not a slot yet (see the module docs of `services`).
pub fn on_city_shutdown() -> bool {
    let c = ctx();
    c.during(SlFn::CityShutdown, || {
        c.set_surface_water(None);
        c.set_terrain(None);
        c.set_terrain_map(None);
        c.set_demolition(None);
        c.set_dispatch_manager(None);
        c.set_lot_manager(None);
        c.set_occupant_manager(None);
        c.set_prop_manager(None);
        c.set_zone_manager(None);
        c.set_lot_configuration_manager(None);
        c.set_effects_manager(None);
        c.set_simulator(None);
        c.set_lot_developer(None);
        c.set_tract_developer(None);
        c.set_landfill_developer(None);
        c.set_airport_developer(None);
        c.set_seaport_developer(None);
        c.set_advisor_system(None);
        c.set_tutorial_system(None);
        c.set_disaster_layer(None);
        c.set_park_manager(None);
        c.set_vehicle_manager(None);
        c.set_pedestrian_manager(None);
        c.set_aircraft_manager(None);
        c.set_watercraft_manager(None);
        c.set_traffic_network_map(None);
        c.set_network_lot_manager(None);
        c.set_aura_sim(None);
        c.set_budget_sim(None);
        c.set_building_development_sim(None);
        c.set_commercial_sim(None);
        c.set_crime_sim(None);
        c.set_demand_sim(None);
        c.set_fire_protection_sim(None);
        c.set_flammability_sim(None);
        c.set_flora_sim(None);
        c.set_industrial_sim(None);
        c.set_land_value_sim(None);
        c.set_neighbors_sim(None);
        c.set_ordinance_sim(None);
        c.set_plumbing_sim(None);
        c.set_police_sim(None);
        c.set_pollution_sim(None);
        c.set_power_sim(None);
        c.set_residential_sim(None);
        c.set_traffic_sim(None);
        c.set_weather_sim(None);
        c.set_zone_developer(None);
        c.set_civic_building_sim(None);
        c.set_prop_developer(None);
        c.set_clock_24_hour(None);
        c.set_history_warehouse(None);
    });
    true
}

/// The address the original compares (`CityInterface*`): the data pointer of the Rc.
fn city_addr(c: Option<&Rc<dyn CityInterface>>) -> *const () {
    c.map_or(std::ptr::null(), |c| Rc::as_ptr(c).cast::<()>())
}

/// Clears the city slot only if it refers to this city. Always returns true.
pub fn on_city_destroy(city: Option<&Rc<dyn CityInterface>>) -> bool {
    let c = ctx();
    c.during(SlFn::CityDestroy, || {
        if city_addr(c.try_city().as_ref()) == city_addr(city) {
            c.set_city(None);
        }
    });
    true
}

/// Stores the view as given, without taking an extra reference. Always returns true.
pub fn on_view3d_create(view: Option<Rc<dyn View3DWinInterface>>) -> bool {
    let c = ctx();
    c.during(SlFn::View3DCreate, || c.set_view3d(view));
    true
}

/// Returns false if there is no app window. Otherwise fills the view services in a fixed order: the 3D view from the app window, its window interface from the view, then the model maker, renderer, view utilities and lighting manager (the last three from the renderer). Returns true.
/// There are no null checks on the 3D view or the renderer, so a missing one is not guarded against.
pub fn on_view3d_init() -> bool {
    let c = ctx();
    c.during(SlFn::View3DInit, || {
        let Some(app) = c.try_win_sc4_app() else { return false };
        let view = app.view_3d();
        c.set_view3d(view.clone());
        let view = view.expect("SL::spView3D null: SL::OnView3DInit calls through it");
        c.set_view3d_win(view.as_igz_win());
        c.set_model_maker(view.get_model_maker());
        let renderer = view.get_renderer();
        c.set_renderer(renderer.clone());
        let renderer = renderer.expect("SL::spRenderer null: SL::OnView3DInit calls through it");
        c.set_view_utilities(renderer.get_view_utilities());
        c.set_lighting_manager(renderer.get_lighting_manager());
        true
    })
}

/// Resets the view services in a fixed order: 3D view, its window interface, model maker, renderer, view utilities and lighting manager. Always returns true.
pub fn on_view3d_shutdown() -> bool {
    let c = ctx();
    c.during(SlFn::View3DShutdown, || {
        c.set_view3d(None);
        c.set_view3d_win(None);
        c.set_model_maker(None);
        c.set_renderer(None);
        c.set_view_utilities(None);
        c.set_lighting_manager(None);
    });
    true
}
