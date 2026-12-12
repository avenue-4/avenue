//! Packet P3 (audit A8 section 2): queries and world commands in a real city. Move an id from `KNOWN_GAPS` to
//! `EVIDENCE` when its effect test lands.

use super::{Gate, Row};

/// A linked mod's queries, each compared with the same fact read from the game objects of a real city.
const QUERIES: &[&str] =
    &["crates/av-e2e/tests/mod_ops_city_e2e.rs::every_city_query_of_a_mod_answers_what_the_city_holds"];
/// A linked mod's world commands, each followed by the city state the game left.
const COMMANDS: &[&str] = &["crates/av-e2e/tests/mod_ops_city_e2e.rs::every_world_command_of_a_mod_changes_the_city"];

const fn row(op: &'static str, tests: &'static [&'static str]) -> Row {
    Row { op, tests, gate: Gate::Default }
}

pub const EVIDENCE: &[Row] = &[
    row("query:HeightField", QUERIES),
    row("query:SeaLevel", QUERIES),
    row("query:LotAt", QUERIES),
    row("query:LotsInRect", QUERIES),
    row("query:OccupantsInRect", QUERIES),
    row("query:BudgetSummary", QUERIES),
    row("query:DemandDetail", QUERIES),
    row("query:Ordinances", QUERIES),
    row("query:RegionInfo", QUERIES),
    row("query:Clock", QUERIES),
    row("query:Exemplar", QUERIES),
    row("query:NetworkTilesInRect", QUERIES),
    row("query:ResourceList", QUERIES),
    row("query:OccupantProperty", QUERIES),
    row("query:BuildingStyles", QUERIES),
    row("query:LanePolylines", QUERIES),
    row("query:BudgetLineItems", QUERIES),
    row("query:OccupiedBuildingTypes", QUERIES),
    // The objects a placement request made are read back in the command test.
    row("query:PlacedObjects", COMMANDS),
    row("command:Lots::SetZone", COMMANDS),
    row("command:Lots::PlaceProp", COMMANDS),
    row("command:Lots::PlaceFlora", COMMANDS),
    row("command:Lots::PlopLot", COMMANDS),
    row("command:Lots::Bulldoze", COMMANDS),
    row("command:Lots::RemoveOccupant", COMMANDS),
    row("command:Lots::SetHistorical", COMMANDS),
    row("command:Lots::SetActiveStyles", COMMANDS),
    row("command:Network::Drag", COMMANDS),
    row("command:Terrain::SetAltitudes", COMMANDS),
    row("command:Terrain::Flatten", COMMANDS),
    row("command:Economy::Deposit", COMMANDS),
    row("command:Economy::Withdraw", COMMANDS),
    row("command:Economy::SetTaxRate", COMMANDS),
    row("command:Economy::SetFunding", COMMANDS),
    row("command:Economy::SetOrdinance", COMMANDS),
    row("command:Economy::IssueBond", COMMANDS),
];

pub const KNOWN_GAPS: &[&str] = &[];
