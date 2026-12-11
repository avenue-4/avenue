//! Reading the city into the HUD's state: the core fields here, each area's fields in its own module.

use av_iface::prelude::ctx;
use avenue_ui::{CityMode, UiStateSnapshot};
use framework::cast::*;

use super::game::{DEMAND_REGION, DEMAND_TYPES, date_label, demand_fraction, rating_score, speed_of};
use super::{advisors, budget, build, extras, media, mod_ui, query, views};
use crate::view3_d_win::View3DWin;

/// The city's state for the HUD. Runs every frame: each reader must stay cheap.
pub(super) fn read(view: &View3DWin) -> UiStateSnapshot {
    let mut snap = UiStateSnapshot::default();
    let Some(city) = ctx().try_city() else { return snap };
    "city".clone_into(&mut snap.scene);
    let mut name = framework::string::EngineString::default();
    city.get_city_name(&mut name);
    name.as_str().clone_into(&mut snap.city.name);
    snap.city.established = city.get_established();
    snap.city.mode = match view.o2c.current_panel.get() {
        1 => CityMode::Mayor,
        2 => CityMode::MySim,
        0 | 4 => CityMode::God,
        _ if city.get_established() => CityMode::Mayor,
        _ => CityMode::God,
    }
    .name()
    .to_owned();
    if let Some(sim) = view.simulator.borrow().clone() {
        let (mut y, mut m, mut d) = (0, 0, 0);
        sim.get_sim_date_fields(Some(&mut y), Some(&mut m), Some(&mut d), None, None);
        snap.date.year = y;
        snap.date.month = m;
        snap.date.day = d;
        snap.date.label = date_label(m, y);
        snap.speed = speed_of(sim.is_paused(), sim.get_sim_speed());
    }
    if let Some(budget) = city.get_budget_simulator() {
        snap.funds.balance = budget.get_total_funds();
        snap.funds.monthly_income = budget.get_total_monthly_income();
        snap.funds.monthly_expense = budget.get_total_monthly_expense();
        snap.funds.monthly_net = snap.funds.monthly_income - snap.funds.monthly_expense;
    }
    snap.city.population = city.get_residential_simulator().map_or(0, |r| i64::from(r.get_population()));
    // The classic rating bar reads the rating as a signed byte.
    let rating = city.get_aura_simulator().map_or(0, |a| a.get_mayor_rating());
    snap.city.rating = rating_score(i32::from(rating.wrap::<i8>()));
    if let Some(demand) = city.get_demand_simulator() {
        let mut bars = [0.0f32; 3];
        for (bar, types) in bars.iter_mut().zip(DEMAND_TYPES) {
            let (mut value, mut min, mut max) = (0.0f32, 0.0f32, 0.0f32);
            for d in types.iter().filter_map(|t| demand.get_demand(*t, DEMAND_REGION)) {
                value += d.query_active_demand_value();
                min += d.query_active_demand_min();
                max += d.query_active_demand_max();
            }
            *bar = demand_fraction(value, min, max);
        }
        // Two decimals: the bars are a few pixels tall, and a finer value would render every frame.
        let round = |v: f32| (v * 100.0).round() / 100.0;
        snap.rci.residential = round(bars[0]);
        snap.rci.commercial = round(bars[1]);
        snap.rci.industrial = round(bars[2]);
    }
    let camera = view.camera.borrow().as_ref().and_then(crate::camera_control::CameraControlImpl::concrete);
    if let Some(camera) = camera {
        snap.camera.zoom = camera.zoom.get() + 1;
        snap.camera.rotation = camera.rotation.get();
    }
    build::read(view, &mut snap);
    budget::read(view, &mut snap);
    advisors::read(view, &mut snap);
    media::read(view, &mut snap);
    query::read(view, &mut snap);
    views::read(view, &mut snap);
    extras::read(view, &mut snap);
    mod_ui::read(&mut snap);
    snap
}
