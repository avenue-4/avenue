//! The plain values the API is made of. All are `Copy` and cross threads.
//!
//! Rebuilt from their uses in the rewrite's host crate (the original file was lost); the wire layout of each is
//! in `wire.rs`.

use std::fmt;

/// An amount of simoleons.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Money(pub i64);

/// A cell of the city, in cell units.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct CellXZ {
    pub x: i32,
    pub z: i32,
}

/// A rectangle of cells, both corners inclusive.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct CellRect {
    pub x0: i32,
    pub z0: i32,
    pub x1: i32,
    pub z1: i32,
}

impl CellRect {
    /// Whether the cell is inside, edges included.
    #[must_use]
    pub fn contains(&self, cell: CellXZ) -> bool {
        cell.x >= self.x0 && cell.x <= self.x1 && cell.z >= self.z0 && cell.z <= self.z1
    }
}

/// A calendar date of the game.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Date {
    /// Days since the start of the city's calendar.
    pub day_number: u32,
    /// Day of the month, 1-based.
    pub day: u8,
    /// Month of the year, 0-based as the game keeps it.
    pub month: u8,
    pub year: u32,
}

impl Date {
    /// The month of the year (0 = January).
    #[must_use]
    pub fn month(&self) -> u8 {
        self.month
    }
}

/// A side of a tile, in the game's order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Edge {
    West,
    North,
    East,
    South,
}

impl Edge {
    /// 0 = west, 1 = north, 2 = east, 3 = south.
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub fn from_index(index: usize) -> Option<Edge> {
        match index {
            0 => Some(Edge::West),
            1 => Some(Edge::North),
            2 => Some(Edge::East),
            3 => Some(Edge::South),
            _ => None,
        }
    }
}

/// What a cancellable hook answers: carry on, or stop the game's own action.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Flow {
    Continue,
    Cancel,
}

/// The screen an event of the frame, input and UI hooks comes from. A mod runs in the city view by default; one that
/// lists `region` in the `scopes` of its manifest also gets the events of the region screen, and reads which screen it
/// is in from the event.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Scope {
    /// The city view: what a mod sees unless its manifest says otherwise.
    #[default]
    City,
    /// The region screen, with the map of cities.
    Region,
}

impl Scope {
    /// The name `mod.toml` uses.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Scope::City => "city",
            Scope::Region => "region",
        }
    }

    /// The scope a manifest name says.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Scope> {
        match name {
            "city" => Some(Scope::City),
            "region" => Some(Scope::Region),
            _ => None,
        }
    }
}

/// What an input hook answers: let the game act on the event, or consume it. On the wire and in the host's loop it
/// is a [`Flow`]: `Consume` is `Cancel`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum EventAction {
    #[default]
    Pass,
    Consume,
}

impl From<EventAction> for Flow {
    fn from(action: EventAction) -> Flow {
        match action {
            EventAction::Pass => Flow::Continue,
            EventAction::Consume => Flow::Cancel,
        }
    }
}

impl From<Flow> for EventAction {
    fn from(flow: Flow) -> EventAction {
        match flow {
            Flow::Continue => EventAction::Pass,
            Flow::Cancel => EventAction::Consume,
        }
    }
}

/// The key of a game resource: type, group and instance.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Tgi {
    pub type_id: u32,
    pub group_id: u32,
    pub instance_id: u32,
}

/// A handle on a game object (a lot, a building, an occupant). Opaque to the mod.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ObjRef(u64);

impl ObjRef {
    #[must_use]
    pub const fn from_raw(raw: u64) -> ObjRef {
        ObjRef(raw)
    }

    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct VehicleId(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LotConfigId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BuildingTypeId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct VehicleType(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NetworkType(pub u32);

/// A zone type as the game numbers it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ZoneType(pub u32);

/// A system a mod declared or the game has.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SystemId(pub u32);

/// A kind of background job a mod declared.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct JobKind(pub u32);

/// One started job.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct JobId(pub u32);

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "§{}", self.0)
    }
}
