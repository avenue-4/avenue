//! `WorldView::query`: sends each typed query to the module that answers it. The host asks only for a mod with
//! `sim-read` and cuts a reply over its caps.

use std::collections::BTreeMap;

use av_iface::prelude::ctx;
use av_sim::budget_simulator::BudgetSimulator;
use av_sim::department_budget::DepartmentBudget;
use av_sim::traffic_simulator::prior_groups::PriorPolicy;
use avenue_mod_api::query::{BudgetHistoryLine, BuildingTypeCount, ClockInfo, LineItem, MAX_ITEMS};
use avenue_mod_api::rules::{OrdinanceTravelFallback, PriorGroupRow, Rule, RuleKind, TravelTypeFlags};
use avenue_mod_api::{BuildingTypeId, Date, Money, Query, QueryReply};
use framework::cast::ToFloat;
use framework::extension::rules::{self as engine, RuleSet};
use framework::object::RoleLookup;

use super::{catalog, economy, grids, networks};

/// An hour of the day with its minutes as the fraction.
fn hour(hours: u32, minutes: u32) -> f32 {
    hours.to_f32_lossy() + minutes.to_f32_lossy() / 60.0
}

/// `Query::Clock`: the visual clock and the simulation's pause and speed.
fn clock() -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let (Some(clock), Some(simulator)) = (city.get24_hour_clock(), city.get_simulator()) else {
        return QueryReply::Unsupported;
    };
    QueryReply::Clock(ClockInfo {
        hour: hour(clock.get_hour(), clock.get_minute()),
        paused: simulator.is_paused(),
        speed: u8::try_from(simulator.get_sim_speed()).unwrap_or(0),
    })
}

/// `Query::BudgetLineItems`: the line items of `department`, in id order; none for a department the city lacks.
fn budget_line_items(department: u32) -> QueryReply {
    let Some(budget) = ctx().try_city().and_then(|c| c.get_budget_simulator()) else { return QueryReply::Unsupported };
    let Some(concrete) = budget.get_department_budget(department).and_then(|d| d.role::<DepartmentBudget>()) else {
        return QueryReply::LineItems(Vec::new());
    };
    let items: Vec<LineItem> = concrete
        .line_items_snapshot()
        .into_iter()
        .map(|item| LineItem {
            id: item.id,
            full_expense: Money(item.full_expenses),
            expense: Money(item.current_expenses),
            income: Money(item.income),
        })
        .collect();
    if items.len() > MAX_ITEMS {
        return QueryReply::TooLarge;
    }
    QueryReply::LineItems(items)
}

/// `Query::BudgetHistory`: this year's months of every budget line, oldest first, the last twelve at most.
fn budget_history() -> QueryReply {
    let Some(budget) = ctx().try_city().and_then(|c| c.get_budget_simulator()) else { return QueryReply::Unsupported };
    let Some(concrete) = budget.role::<BudgetSimulator>() else { return QueryReply::Unsupported };
    QueryReply::BudgetHistory(history_lines(concrete.budget_history_snapshot()))
}

/// `Query::LedgerLines`: every line of the open city's mod ledger with its year to date, by mod then line.
fn ledger_lines() -> QueryReply {
    let Some(budget) = ctx().try_city().and_then(|c| c.get_budget_simulator()) else { return QueryReply::Unsupported };
    let Some(concrete) = budget.role::<BudgetSimulator>() else { return QueryReply::Unsupported };
    let lines = concrete.ledger_lines();
    if lines.len() > MAX_ITEMS {
        return QueryReply::TooLarge;
    }
    QueryReply::LedgerLines(lines)
}

/// The budget history lines of `snapshot`, each keeping its last [`avenue_mod_api::command::YEAR_MONTHS`] values.
fn history_lines(snapshot: Vec<(u32, Vec<i64>)>) -> Vec<BudgetHistoryLine> {
    snapshot
        .into_iter()
        .map(|(line, values)| {
            let skip = values.len().saturating_sub(avenue_mod_api::command::YEAR_MONTHS);
            BudgetHistoryLine { line, values: values.into_iter().skip(skip).map(Money).collect() }
        })
        .collect()
}

/// `Query::OccupiedBuildingTypes`: every building type standing on an occupied lot, with its count, in type order.
fn occupied_building_types() -> QueryReply {
    if ctx().try_occupant_manager().is_none() {
        return QueryReply::Unsupported;
    }
    let Some(manager) = ctx().try_city().and_then(|c| c.get_lot_manager()) else { return QueryReply::Unsupported };
    let mut counts: BTreeMap<u32, u32> = BTreeMap::new();
    let lots = manager.get_safe_lot_iterator();
    while let Some(lot) = lots.next_value().map(|l| l.0) {
        // An occupied lot (states 2 and 3) with a building on it.
        if lot.get_state().0 & 0xfe != 2 || lot.get_building().is_none() {
            continue;
        }
        let count = counts.entry(lot.get_building_type(true).cast_unsigned()).or_default();
        *count = count.saturating_add(1);
    }
    lots.release();
    if counts.len() > MAX_ITEMS {
        return QueryReply::TooLarge;
    }
    QueryReply::BuildingTypes(
        counts.into_iter().map(|(id, count)| BuildingTypeCount { building_type: BuildingTypeId(id), count }).collect(),
    )
}

/// `Query::TrafficTable`: the traffic table `kind` as the game currently uses it, a mod's rule included.
fn traffic_table(kind: RuleKind) -> QueryReply {
    if ctx().try_city().is_none() {
        return QueryReply::Unsupported;
    }
    QueryReply::TrafficTable(engine::with_current(|rules| traffic_rule(rules, kind)))
}

/// The rule of the traffic table `kind` in `rules`; `None` for a kind that is not a traffic table, or for an
/// ordinance car volume cut no rule sets.
fn traffic_rule(rules: &RuleSet, kind: RuleKind) -> Option<Rule> {
    Some(match kind {
        RuleKind::NeighborCommuteEdges => Rule::NeighborCommuteEdges(rules.neighbor_commute_edges),
        RuleKind::PathPriorCheckTravelTypes => Rule::PathPriorCheckTravelTypes(rules.path_prior_check_travel_types),
        RuleKind::TripCapacityWealthSource => Rule::TripCapacityWealthSource(rules.trip_capacity_wealth_source),
        RuleKind::OrdinanceTravelStrategyFallback => Rule::OrdinanceTravelStrategyFallback(
            rules
                .ordinance_travel_strategy_fallback
                .iter()
                .map(|f| OrdinanceTravelFallback { ordinance: f.ordinance, strategy: f.strategy })
                .collect(),
        ),
        RuleKind::OrdinanceCarVolumeCut => {
            let cut = rules.ordinance_car_volume_cut?;
            Rule::OrdinanceCarVolumeCut { ordinance: cut.ordinance, applies: cut.applies }
        }
        RuleKind::LeftHandMirroredPathTypes => Rule::LeftHandMirroredPathTypes(rules.left_hand_mirrored_path_types),
        RuleKind::SeaportTripFactorOrder => Rule::SeaportTripFactorOrder(rules.seaport_trip_factor_order),
        RuleKind::TransitNetworkTypes => Rule::TransitNetworkTypes(rules.transit_network_types),
        RuleKind::TravelTypeNetworkFlags => Rule::TravelTypeNetworkFlags(
            rules
                .travel_type_network_flags
                .iter()
                .map(|f| TravelTypeFlags { travel_type: f.travel_type, networks: f.networks })
                .collect(),
        ),
        RuleKind::PathPriorGroups => Rule::PathPriorGroups(
            PriorPolicy::resolve(rules)
                .rows()
                .into_iter()
                .map(|r| PriorGroupRow { travel_type: r.travel_type, group: r.group, rebuild_source: r.rebuild_source })
                .collect(),
        ),
        _ => return None,
    })
}

/// Answers `query` from the game. `date` is the open city's date.
pub(super) fn answer(query: &Query, date: Date) -> QueryReply {
    match *query {
        Query::HeightField { rect } => grids::height_field(rect),
        Query::SeaLevel => grids::sea_level(),
        Query::Grid { kind } => grids::grid(kind),
        Query::GridRect { kind, rect } => grids::grid_rect(kind, rect),
        Query::LotAt { cell } => catalog::lot_at(cell),
        Query::LotsInRect { rect } => catalog::lots_in_rect(rect),
        Query::OccupantsInRect { rect, kinds } => catalog::occupants_in_rect(rect, kinds),
        Query::Exemplar(tgi) => catalog::exemplar(tgi),
        Query::OccupantProperty { object, property } => catalog::occupant_property(object, property),
        Query::ResourceList { type_id, group_id, cursor } => catalog::resource_list(type_id, group_id, cursor),
        Query::BuildingStyles => catalog::building_styles(),
        Query::BudgetSummary => economy::budget_summary(),
        Query::DemandDetail { id } => economy::demand_detail(id),
        Query::Ordinances => economy::ordinances(),
        Query::RegionInfo => economy::region_info(date),
        Query::Clock => clock(),
        Query::NetworkTilesInRect { rect } => networks::tiles_in_rect(rect),
        Query::LanePolylines { rect } => networks::lanes_in_rect(rect),
        Query::BudgetLineItems { department } => budget_line_items(department),
        Query::BudgetHistory => budget_history(),
        Query::OccupiedBuildingTypes => occupied_building_types(),
        Query::TrafficTable { kind } => traffic_table(kind),
        Query::LedgerLines => ledger_lines(),
        // The game's menus are built straight into their windows; there is no list to read them from yet.
        // The host asks for placed objects with the mod's name (`WorldView::placed_objects`), and answers a read
        // model from its own interface store (`av_mods::runtime::interfaces`): neither reaches the game.
        Query::MenuCatalog { .. }
        | Query::PlacedObjects { .. }
        | Query::ReadModel { .. }
        | Query::Text { .. }
        | Query::OccupantsIn { .. }
        | Query::NetworkTypeInfo { .. } => QueryReply::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::SimGrid;
    use avenue_mod_api::{CellRect, CellXZ, ObjRef, OccupantKinds};

    use super::*;

    #[test]
    fn minutes_are_a_fraction_of_the_hour() {
        assert!((hour(13, 30) - 13.5).abs() < f32::EPSILON);
    }

    #[test]
    fn every_query_has_an_answer_with_no_city_open() {
        let rect = CellRect { x0: 0, z0: 0, x1: 1, z1: 1 };
        let queries = [
            Query::HeightField { rect },
            Query::SeaLevel,
            Query::LotAt { cell: CellXZ { x: 0, z: 0 } },
            Query::LotsInRect { rect },
            Query::OccupantsInRect { rect, kinds: OccupantKinds::ALL },
            Query::BudgetSummary,
            Query::DemandDetail { id: 0x1010 },
            Query::Ordinances,
            Query::RegionInfo,
            Query::Clock,
            Query::NetworkTilesInRect { rect },
            Query::OccupantProperty { object: ObjRef::from_raw(1), property: 1 },
            Query::BuildingStyles,
            Query::LanePolylines { rect },
            Query::MenuCatalog { menu: 0 },
            Query::PlacedObjects { request: 1 },
            Query::BudgetLineItems { department: 0 },
            Query::BudgetHistory,
            Query::OccupiedBuildingTypes,
            Query::TrafficTable { kind: RuleKind::TransitNetworkTypes },
            Query::LedgerLines,
            Query::ReadModel { provider: "p".to_owned(), interface: "a.b".to_owned(), major: 1 },
        ];
        for query in &queries {
            assert_eq!(answer(query, Date::default()), QueryReply::Unsupported, "{query:?}");
        }
        assert_eq!(answer(&Query::Grid { kind: SimGrid::Zone }, Date::default()), QueryReply::Grid(None));
        assert_eq!(answer(&Query::GridRect { kind: SimGrid::Zone, rect }, Date::default()), QueryReply::GridRect(None));
        let wide = CellRect { x0: 0, z0: 0, x1: 256, z1: 0 };
        assert_eq!(answer(&Query::GridRect { kind: SimGrid::Zone, rect: wide }, Date::default()), QueryReply::TooLarge);
    }

    #[test]
    fn a_budget_history_line_keeps_its_last_twelve_months() {
        let lines = history_lines(vec![(7, (1..=14).collect()), (8, vec![-1, 5])]);
        assert_eq!(lines[0].line, 7);
        assert_eq!(lines[0].values, (3..=14).map(Money).collect::<Vec<_>>());
        assert_eq!(lines[1].values, vec![Money(-1), Money(5)]);
    }

    #[test]
    fn the_traffic_tables_read_the_rules_in_force_and_nothing_else() {
        let mut rules = RuleSet::default();
        rules.transit_network_types = [3; 13];
        assert_eq!(traffic_rule(&rules, RuleKind::TransitNetworkTypes), Some(Rule::TransitNetworkTypes([3; 13])));
        assert_eq!(
            traffic_rule(&rules, RuleKind::NeighborCommuteEdges),
            Some(Rule::NeighborCommuteEdges(rules.neighbor_commute_edges))
        );
        assert_eq!(traffic_rule(&rules, RuleKind::OrdinanceCarVolumeCut), None);
        assert_eq!(traffic_rule(&rules, RuleKind::MaxCitySide), None);
    }

    /// Behaviour: the prior group table reads back as the game uses it: none for the original, the legacy groups
    /// for an old mod's mask alone, a mod's own table as published, and none for a refused table.
    /// Why: a mod reading `Query::TrafficTable` must see the policy in force, not a guess.
    #[test]
    fn the_prior_group_table_reads_back_as_the_game_uses_it() {
        use avenue_mod_api::rules::PriorGroupRow;
        let row = |travel_type, group, rebuild_source| PriorGroupRow { travel_type, group, rebuild_source };
        let read = |rules: &RuleSet| traffic_rule(rules, RuleKind::PathPriorGroups);
        assert_eq!(read(&RuleSet::default()), Some(Rule::PathPriorGroups(Vec::new())));
        let mut rules = RuleSet { path_prior_check_travel_types: 0x1be, ..RuleSet::default() };
        let legacy = vec![row(3, 0, true), row(5, 0, false), row(7, 1, true), row(8, 2, true)];
        assert_eq!(read(&rules), Some(Rule::PathPriorGroups(legacy)));
        rules.path_prior_groups = Some(vec![
            engine::PriorGroupRow { travel_type: 7, group: 0, rebuild_source: true },
            engine::PriorGroupRow { travel_type: 8, group: 0, rebuild_source: false },
        ]);
        assert_eq!(read(&rules), Some(Rule::PathPriorGroups(vec![row(7, 0, true), row(8, 0, false)])));
        rules.path_prior_groups = Some(vec![engine::PriorGroupRow { travel_type: 8, group: 0, rebuild_source: false }]);
        assert_eq!(read(&rules), Some(Rule::PathPriorGroups(Vec::new())), "refused: the original policy");
    }
}
