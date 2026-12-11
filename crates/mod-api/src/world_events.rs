//! The events and answers of the world, lot, ordinance, query, resource and region hooks.

use crate::command::ToolRef;
use crate::query::{OccupantKind, Property};
use crate::types::{CellRect, CellXZ, Date, Edge, LotConfigId, Money, ObjRef, Tgi};
use crate::wire::{wire_enum, wire_struct, wire_tag};
use crate::world::{NetworkKind, NetworkSet, ZoneKind};

/// A lot developed, abandoned or demolished.
#[derive(Clone, PartialEq, Debug)]
pub struct LotEvent {
    pub lot: ObjRef,
    pub rect: CellRect,
    pub zone: ZoneKind,
    pub lot_config: LotConfigId,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ZoneChangedEvent {
    pub rect: CellRect,
    pub zone: ZoneKind,
}

#[derive(Clone, PartialEq, Debug)]
pub struct NetworkChangedEvent {
    pub rect: CellRect,
    /// The networks that were built or removed.
    pub networks: NetworkSet,
}

#[derive(Clone, PartialEq, Debug)]
pub struct DisasterEvent {
    /// The game's disaster id.
    pub disaster: u32,
    pub cell: CellXZ,
}

#[derive(Clone, PartialEq, Debug)]
pub struct BudgetClosedEvent {
    pub date: Date,
    pub income: Money,
    pub expense: Money,
    pub funds: Money,
}

#[derive(Clone, PartialEq, Debug)]
pub struct BuildingPlacedEvent {
    pub building: ObjRef,
    pub exemplar: Tgi,
    pub rect: CellRect,
}

/// The building the growth simulation is about to put on a tract.
#[derive(Clone, PartialEq, Debug)]
pub struct Candidate {
    pub building: Tgi,
    pub lot_config: LotConfigId,
    pub wealth: u8,
    pub stage: u8,
    pub styles: Vec<u32>,
    pub wall_to_wall: bool,
}

/// `Cancel` rejects the candidate.
#[derive(Clone, PartialEq, Debug)]
pub struct GrowthCandidateEvent {
    pub tract: CellRect,
    /// The lot being redeveloped, if there is one.
    pub lot: Option<ObjRef>,
    /// Bit `w - 1`: a household or job of wealth `w` is on the lot.
    pub occupied_wealth_mask: u8,
    pub current_stage: u8,
    pub candidate: Candidate,
}

/// What the player queried.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueryTarget {
    Occupant { id: ObjRef, exemplar: Tgi, kind: OccupantKind },
    Network { cell: CellXZ, kind: NetworkKind },
    Lot { id: ObjRef },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct QueryEvent {
    pub target: QueryTarget,
    /// The hover tooltip, not the dialog.
    pub tooltip: bool,
}

/// One line a mod adds to a query.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct QueryLine {
    pub section: String,
    pub label: String,
    pub value: String,
}

/// A build menu about to be shown, with the ids of its items.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BuildMenuEvent {
    pub menu: u32,
    pub items: Vec<u32>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MenuEdit {
    AddSubmenu { id: u32, label: String, icon: Option<Tgi> },
    MoveInto { item: u32, submenu: u32 },
    Hide { item: u32 },
    AddTool { label: String, icon: Option<Tgi>, tool: ToolRef },
}

/// An exemplar read while the plugins load; the answer edits it.
#[derive(Clone, PartialEq, Debug)]
pub struct ExemplarLoadedEvent {
    pub tgi: Tgi,
    pub properties: Vec<Property>,
}

/// A resource read while the plugins load; the answer replaces its bytes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ResourceEvent {
    pub tgi: Tgi,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OrdinanceMonthlyEvent {
    pub id: u32,
    pub date: Date,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OrdinanceAvailableEvent {
    pub id: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OrdinanceChangedEvent {
    pub id: u32,
    pub on: bool,
}

/// An occupant standing where something is being placed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Blocker {
    pub object: ObjRef,
    pub kind: OccupantKind,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PlacementConflictEvent {
    pub placing: Tgi,
    pub placing_kind: OccupantKind,
    pub blocking: Vec<Blocker>,
    /// The game's reason code for the conflict.
    pub cause: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ConflictAnswer {
    /// Place it and leave the blockers standing.
    Keep,
    /// Place it and remove the blockers.
    Remove,
    Refuse,
}

/// One tile as the network rules see it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RuleCell {
    pub network: NetworkKind,
    pub edge_flags: u32,
    pub piece: u32,
    pub rotation: u8,
    pub flipped: bool,
}

/// Two adjacent network tiles; `b` is on the side `dir` of `a`. Native mods only: it runs on every drag preview.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NetworkTilePairEvent {
    pub a: RuleCell,
    pub b: RuleCell,
    pub dir: Edge,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PairAnswer {
    Patch { a: RuleCell, b: RuleCell },
    Forbid,
}

wire_struct!(LotEvent { lot, rect, zone, lot_config });
wire_struct!(ZoneChangedEvent { rect, zone });
wire_struct!(NetworkChangedEvent { rect, networks });
wire_struct!(DisasterEvent { disaster, cell });
wire_struct!(BudgetClosedEvent { date, income, expense, funds });
wire_struct!(BuildingPlacedEvent { building, exemplar, rect });
wire_struct!(Candidate { building, lot_config, wealth, stage, styles, wall_to_wall });
wire_struct!(GrowthCandidateEvent { tract, lot, occupied_wealth_mask, current_stage, candidate });
wire_enum!(QueryTarget { 0 => Occupant { id, exemplar, kind }, 1 => Network { cell, kind }, 2 => Lot { id } });
wire_struct!(QueryEvent { target, tooltip });
wire_struct!(QueryLine { section, label, value });
wire_struct!(BuildMenuEvent { menu, items });
wire_enum!(MenuEdit {
    0 => AddSubmenu { id, label, icon },
    1 => MoveInto { item, submenu },
    2 => Hide { item },
    3 => AddTool { label, icon, tool },
});
wire_struct!(ExemplarLoadedEvent { tgi, properties });
wire_struct!(ResourceEvent { tgi });
wire_struct!(OrdinanceMonthlyEvent { id, date });
wire_struct!(OrdinanceAvailableEvent { id });
wire_struct!(OrdinanceChangedEvent { id, on });
wire_struct!(Blocker { object, kind });
wire_struct!(PlacementConflictEvent { placing, placing_kind, blocking, cause });
wire_tag!(ConflictAnswer { Keep = 0, Remove = 1, Refuse = 2 });
wire_struct!(RuleCell { network, edge_flags, piece, rotation, flipped });
wire_struct!(NetworkTilePairEvent { a, b, dir });
wire_enum!(PairAnswer { 0 => Patch { a, b }, 1 => Forbid });
