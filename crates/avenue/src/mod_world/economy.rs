//! The money, demand and region reads of the typed queries.

use av_iface::prelude::ctx;
use av_iface::{BudgetSimulatorInterface, RegionalCityInterface};
use av_sim::demand_simulator::{DemandSimulator, LINK_DEMAND_CAP};
use avenue_mod_api::query::{
    BondLine, BudgetSummary, CapRelief, DemandDetail, DepartmentLine, MAX_REGION_CITIES, OrdinanceInfo, RegionCity,
    RegionInfo,
};
use avenue_mod_api::{Date, Money, QueryReply};
use framework::EngineString;
use framework::cast::FloatCast;
use framework::object::RoleLookup;

/// City cells per side of one region tile.
const CELLS_PER_TILE: u32 = 64;
/// The most ordinances listed.
const MAX_ORDINANCES: u32 = 1024;
/// The population kinds of the three residential wealth levels.
const RESIDENT_KINDS: [u32; 3] = [0x1010, 0x1020, 0x1030];

/// A funding fraction as a whole percent; 0 for what is not a number.
pub(super) fn percent(fraction: f32) -> u32 {
    if fraction.is_finite() { (fraction * 100.0).round().max(0.0).trunc_sat::<u32>() } else { 0 }
}

/// A bond with `years` whole years and `months` months still to pay.
pub(super) fn bond_line(principal: i64, monthly_payment: i64, years: i32, months: i32) -> BondLine {
    let months_left = i64::from(years) * 12 + i64::from(months);
    BondLine {
        principal: Money(principal),
        monthly_payment: Money(monthly_payment),
        months_left: u32::try_from(months_left.max(0)).unwrap_or(u32::MAX),
    }
}

fn departments(budget: &dyn BudgetSimulatorInterface) -> Vec<DepartmentLine> {
    let mut groups = Vec::new();
    budget.get_all_groups(&mut groups);
    let mut lines = Vec::new();
    for group in &groups {
        let mut members = Vec::new();
        budget.get_department_budgets_in_group(group.id, &mut members);
        lines.extend(members.iter().map(|d| DepartmentLine {
            department: d.get_department_id().cast_unsigned(),
            funding_pct: percent(d.get_funding_percentage().0),
            expense: Money(d.get_total_expenses()),
        }));
    }
    lines.sort_by_key(|line| line.department);
    lines.dedup_by_key(|line| line.department);
    lines
}

/// `Query::BudgetSummary`. The tax rates are read with `tax_rate`.
pub(super) fn budget_summary() -> QueryReply {
    let Some(budget) = ctx().try_city().and_then(|c| c.get_budget_simulator()) else { return QueryReply::Unsupported };
    let mut loans = Vec::new();
    budget.get_all_loans(&mut loans);
    QueryReply::Budget(BudgetSummary {
        funds: Money(budget.get_total_funds()),
        monthly_income: Money(budget.get_total_monthly_income()),
        monthly_expense: Money(budget.get_total_monthly_expense()),
        departments: departments(&*budget),
        bonds: loans.iter().map(|l| bond_line(l.amount, l.monthly_payment, l.years_left, l.months_left)).collect(),
    })
}

/// `Query::DemandDetail`: `Demand(None)` for an id the city has no demand for. `raw` is the demand before the cap and
/// the smoothing of the meter, `cap` the fraction of it the caps let through, and `cap_relief_by_source` what each cap
/// acting on this demand holds, by the cap's own demand id.
pub(super) fn demand_detail(id: u32) -> QueryReply {
    let Some(simulator) = ctx().try_city().and_then(|c| c.get_demand_simulator()) else {
        return QueryReply::Unsupported;
    };
    let Some(demand) = simulator.get_demand(id, 0) else { return QueryReply::Demand(None) };
    let sources: Vec<u32> = simulator.role::<DemandSimulator>().map_or_else(Vec::new, |concrete| {
        cap_sources(concrete.links.borrow().values().flatten().map(|l| (l.source, l.target, l.kind)), id)
    });
    let cap_relief_by_source = sources
        .into_iter()
        .filter_map(|source| {
            let cap = simulator.get_demand(source, 0)?;
            Some(CapRelief { source, amount: cap.query_supply_value() })
        })
        .collect();
    QueryReply::Demand(Some(DemandDetail {
        id,
        raw: demand.query_demand_value(),
        active: demand.query_active_demand_value(),
        supply: demand.query_supply_value(),
        cap: demand.get_demand_cap().0,
        cap_relief_by_source,
    }))
}

/// The demands whose cap link acts on `target`, from `(source, target, kind)` links.
pub(super) fn cap_sources(links: impl Iterator<Item = (u32, u32, u32)>, target: u32) -> Vec<u32> {
    let mut sources: Vec<u32> =
        links.filter(|&(_, to, kind)| to == target && kind == LINK_DEMAND_CAP).map(|(from, _, _)| from).collect();
    sources.sort_unstable();
    sources.dedup();
    sources
}

/// `Query::Ordinances`, in id order.
pub(super) fn ordinances() -> QueryReply {
    let Some(simulator) = ctx().try_city().and_then(|c| c.get_ordinance_simulator()) else {
        return QueryReply::Unsupported;
    };
    let mut ids = vec![0u32; MAX_ORDINANCES as usize];
    let mut count = MAX_ORDINANCES;
    simulator.get_ordinance_id_array(&mut ids, &mut count);
    ids.truncate(count as usize);
    ids.sort_unstable();
    let list = ids
        .into_iter()
        .filter_map(|id| {
            let ordinance = simulator.get_ordinance_by_id(id)?;
            Some(OrdinanceInfo {
                id,
                name: ordinance.get_name().as_str().to_owned(),
                available: ordinance.is_available(),
                on: ordinance.is_on(),
                monthly: Money(ordinance.get_monthly_adjusted_income()),
            })
        })
        .collect();
    QueryReply::Ordinances(list)
}

/// What the region keeps about one city, as read from its cache.
#[derive(Debug, Default)]
pub(super) struct Census {
    pub name: String,
    pub tile: (i32, i32),
    /// Region tiles per side.
    pub tiles: i32,
    pub residents: [i32; 3],
    pub commercial_jobs: i32,
    pub industrial_jobs: i32,
    pub funds: f64,
    pub mayor_rating: i32,
    pub established: bool,
}

/// What the open city knows better than the region's cache, which is as old as the last save.
#[derive(Clone, Copy, Debug)]
pub(super) struct Live {
    pub funds: i64,
    pub mayor_rating: i32,
    pub date: Date,
}

/// One city of the reply. Only the open city (`live`) has a date: the region keeps none for the others.
pub(super) fn region_city(census: Census, live: Option<Live>) -> RegionCity {
    let count = |value: i32| u32::try_from(value).unwrap_or(0);
    let cached_funds = if census.funds.is_finite() { census.funds.trunc_sat::<i64>() } else { 0 };
    RegionCity {
        name: census.name,
        tile: [count(census.tile.0), count(census.tile.1)],
        size: count(census.tiles).saturating_mul(CELLS_PER_TILE),
        residents_by_wealth: census.residents.map(count),
        commercial_jobs: count(census.commercial_jobs),
        industrial_jobs: count(census.industrial_jobs),
        funds: Money(live.map_or(cached_funds, |l| l.funds)),
        mayor_rating: live.map_or(census.mayor_rating, |l| l.mayor_rating),
        date: live.map_or_else(Date::default, |l| l.date),
        established: census.established,
        current: live.is_some(),
    }
}

fn position(city: &dyn RegionalCityInterface) -> (i32, i32) {
    let (mut x, mut z) = (0, 0);
    city.get_position(&mut x, &mut z);
    (x, z)
}

fn census(city: &dyn RegionalCityInterface) -> Census {
    let mut name = EngineString::new();
    city.get_city_name(&mut name);
    let (mut width, mut height) = (0, 0);
    city.get_city_size(&mut width, &mut height);
    Census {
        name: name.as_str().to_owned(),
        tile: position(city),
        tiles: width,
        residents: RESIDENT_KINDS.map(|kind| city.get_population_by_type(kind)),
        commercial_jobs: city.get_commercial_jobs(),
        industrial_jobs: city.get_industrial_jobs(),
        funds: city.get_budget(),
        mayor_rating: city.get_mayor_rating(),
        established: city.get_established(),
    }
}

/// `Query::RegionInfo`, the cities west to east within north to south. `date` is the open city's date.
pub(super) fn region_info(date: Date) -> QueryReply {
    let Some(app) = ctx().try_sc4() else { return QueryReply::Unsupported };
    let Some(region) = app.get_region() else { return QueryReply::Unsupported };
    let open = ctx().try_city();
    let open_tile = open.is_some().then(|| app.get_regional_city()).flatten().map(|c| position(&*c));
    let live = open.as_ref().map(|city| Live {
        funds: city.get_budget_simulator().map_or(0, |b| b.get_total_funds()),
        mayor_rating: city.get_aura_simulator().map_or(0, |a| a.get_mayor_rating()),
        date,
    });
    let mut cities = Vec::new();
    region.get_all_cities(&mut cities);
    let mut list: Vec<RegionCity> = cities
        .iter()
        .map(|city| {
            let census = census(&**city);
            let current = open_tile == Some(census.tile);
            region_city(census, live.filter(|_| current))
        })
        .collect();
    list.sort_by_key(|c| (c.tile[1], c.tile[0]));
    if list.len() > MAX_REGION_CITIES {
        return QueryReply::TooLarge;
    }
    QueryReply::Region(RegionInfo { name: region.get_name().as_str().to_owned(), cities: list })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn funding_fractions_become_whole_percents() {
        assert_eq!(percent(1.0), 100);
        assert_eq!(percent(0.555), 56);
        assert_eq!(percent(-0.2), 0);
        assert_eq!(percent(f32::NAN), 0);
    }

    #[test]
    fn a_bond_counts_its_years_and_months() {
        let bond = bond_line(5000, 60, 8, 5);
        assert_eq!((bond.principal, bond.monthly_payment, bond.months_left), (Money(5000), Money(60), 101));
        assert_eq!(bond_line(5000, 60, -1, 0).months_left, 0);
    }

    #[test]
    fn only_cap_links_onto_the_demand_are_relief_sources() {
        let links = [
            (0x4c00, 0x4400, LINK_DEMAND_CAP),
            (0x4b00, 0x4400, LINK_DEMAND_CAP),
            (0x4c00, 0x4400, LINK_DEMAND_CAP),
            (0x4a00, 0x4300, LINK_DEMAND_CAP),
            (0x4d00, 0x4400, 0),
        ];
        assert_eq!(cap_sources(links.into_iter(), 0x4400), [0x4b00, 0x4c00]);
        assert!(cap_sources(links.into_iter(), 0x1010).is_empty());
    }

    #[test]
    fn a_cached_city_has_no_date_and_the_open_one_reads_live() {
        let cache = || Census {
            name: "Old Town".to_owned(),
            tile: (2, 3),
            tiles: 4,
            residents: [100, 20, -1],
            commercial_jobs: 7,
            industrial_jobs: 9,
            funds: 1234.9,
            mayor_rating: 30,
            established: true,
        };
        let cached = region_city(cache(), None);
        assert_eq!(cached.tile, [2, 3]);
        assert_eq!(cached.size, 256);
        assert_eq!(cached.residents_by_wealth, [100, 20, 0]);
        assert_eq!((cached.funds, cached.mayor_rating, cached.current), (Money(1234), 30, false));
        assert_eq!(cached.date, Date::default());
        let date = Date { day_number: 10, day: 3, month: 1, year: 2005 };
        let open = region_city(cache(), Some(Live { funds: -5, mayor_rating: -20, date }));
        assert_eq!((open.funds, open.mayor_rating, open.current, open.date), (Money(-5), -20, true, date));
    }

    #[test]
    fn with_no_city_the_economy_reads_are_unsupported() {
        assert_eq!(budget_summary(), QueryReply::Unsupported);
        assert_eq!(demand_detail(0x1010), QueryReply::Unsupported);
        assert_eq!(ordinances(), QueryReply::Unsupported);
        assert_eq!(region_info(Date::default()), QueryReply::Unsupported);
    }
}
