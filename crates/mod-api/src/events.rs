//! The events a hook receives: plain values, built by the site after its own branch says a mod is listening.

use crate::registrar::SettingValue;
use crate::types::{CellRect, CellXZ, Date, Edge, JobId, JobKind, LotConfigId, SystemId, VehicleId, ZoneType};

mod extension;
mod grid_pages;
mod interface;
mod objects;
mod palette;
mod receipt;
mod route;
pub use extension::*;
pub use grid_pages::*;
pub use interface::*;
pub use objects::*;
pub use palette::*;
pub use receipt::*;
pub use route::*;

/// One pass of the simulator's tick, run after time passage and agent simulation, when not paused. Several passes
/// can run in one frame.
#[derive(Clone, PartialEq, Debug)]
pub struct TickEvent {
    pub date: Date,
    /// The simulation speed the game set.
    pub speed: u8,
}

/// The data of a day is ready.
#[derive(Clone, PartialEq, Debug)]
pub struct DayEvent {
    pub date: Date,
}

/// The first day of a month, right after time passage posts the month message.
#[derive(Clone, PartialEq, Debug)]
pub struct MonthEvent {
    pub date: Date,
}

/// A lot configuration about to be placed on a cell.
#[derive(Clone, PartialEq, Debug)]
pub struct PlaceLotEvent {
    pub lot: LotConfigId,
    pub cell: CellXZ,
    pub zone: ZoneType,
}

/// A lane about to get a vehicle, at the point where the game has decided to spawn and before it picks a model.
#[derive(Clone, PartialEq, Debug)]
pub struct VehicleSpawnEvent {
    pub cell: CellXZ,
    pub layer: u32,
    /// The path type (1 = car).
    pub path_type: u32,
    pub edge: Edge,
    pub lane: u8,
    /// The lane's traffic density the game computed.
    pub density: f32,
}

/// A vehicle choosing its path through a tile, before the game's own choice. Two sites ask:
/// - a car's lookahead entering `cell` across `entry`: the key's exit byte is `0xff`, and an answer
///   `type << 24 | entry << 8 | exit` steers it out across `exit` (ignored when the tile has no such path);
/// - a vehicle leaving the network or stopping at a station: the key is its full path key, and the answer is
///   a path key of the tile it is on.
#[derive(Clone, PartialEq, Debug)]
pub struct VehiclePathEvent {
    pub vehicle: VehicleId,
    /// The tile being chosen (the lookahead's next tile, or the vehicle's own).
    pub cell: CellXZ,
    pub path_type: u32,
    pub entry: Edge,
    /// The path key the game starts from (type << 24 | lane << 16 | entry edge << 8 | exit edge).
    pub key: u32,
}

/// Why the game is about to let a vehicle go.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ReleaseReason {
    /// No cell lifespan left, outside the kept layers: the vehicle is removed when it leaves its tile.
    Lifespan,
    /// The lane's density fell and a random visible vehicle is faded out mid-trip.
    Recall,
    /// The vehicle left the view frustum and the automata manager would drop it (`DoAnimationTick`).
    Offscreen,
}

/// A vehicle the game is about to let go; `Cancel` keeps it.
#[derive(Clone, PartialEq, Debug)]
pub struct VehicleReleaseEvent {
    pub vehicle: VehicleId,
    pub cell: CellXZ,
    pub layer: u32,
    pub path_type: u32,
    pub reason: ReleaseReason,
}

/// A vehicle leaving: the automata manager removes it, on every removal.
#[derive(Clone, PartialEq, Debug)]
pub struct VehicleDespawnEvent {
    pub vehicle: VehicleId,
    pub cell: CellXZ,
    pub path_type: u32,
    /// No fade out.
    pub immediate: bool,
}

/// A commute the traffic simulator routed: found, or not found (a search out of work time resumes on the next call
/// and is not reported).
#[derive(Clone, PartialEq, Debug)]
pub struct CommuteTripEvent {
    pub origin: CellXZ,
    pub destination: CellXZ,
    pub found: bool,
    /// The route's cells in travel order, empty when not found.
    pub route: Vec<CellXZ>,
    /// The travel type of each route cell (0 walk, 1 car, 2 bus, ...), as long as `route`.
    pub modes: Vec<u8>,
    /// The commuters this search routes.
    pub commuters: u32,
    /// The trip's cost as the path finder measured it (travel time).
    pub cost: f32,
}

/// The commute cost the simulation is about to keep for a routed trip. The fields are those of
/// [`CommuteTripEvent`].
#[derive(Clone, PartialEq, Debug)]
pub struct TripGoalCostEvent {
    pub origin: CellXZ,
    pub destination: CellXZ,
    pub route: Vec<CellXZ>,
    pub modes: Vec<u8>,
    pub commuters: u32,
    /// The path finder's own cost.
    pub cost: f32,
}

/// The traffic the tile carries from `from` to `to`, to be answered in the game's units (commuters per day).
#[derive(Clone, PartialEq, Debug)]
pub struct EdgeDensityEvent {
    pub cell: CellXZ,
    pub from: Edge,
    pub to: Edge,
    pub travel: u8,
    /// The traffic counts in both directions.
    pub both: bool,
}

/// The road network types a car can drive. A ramp is a highway piece that also carries a road type.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RoadKind {
    Street,
    Road,
    OneWay,
    Avenue,
    /// The elevated highway.
    Highway,
    GroundHighway,
    Ramp,
}

/// One road tile of the city, as the traffic network map holds it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RoadTile {
    pub cell: CellXZ,
    pub kind: RoadKind,
    /// Bit `e`: a car path enters the tile across edge `e` and leaves across edge `x` when bit `x` of `turns[e]` is
    /// set. A one-way tile has paths from one side only.
    pub turns: [u8; 4],
    /// The tile is above the ground (elevated highway, its ramps).
    pub elevated: bool,
}

impl RoadTile {
    /// Bit `e`: a car can cross edge `e` in either direction.
    #[must_use]
    pub fn edges(&self) -> u8 {
        let mut mask = 0;
        for (edge, turns) in self.turns.iter().enumerate() {
            if *turns != 0 {
                mask |= 1 << edge;
            }
            mask |= *turns;
        }
        mask
    }
}

/// The city's drivable network, handed to the mod at city load and again whenever the network changes.
#[derive(Clone, PartialEq, Debug)]
pub struct TrafficNetworkEvent {
    /// The map size in cells (x, z).
    pub cells: (u32, u32),
    pub tiles: Vec<RoadTile>,
    /// Cells of the map edge with a neighbour connection for cars.
    pub connections: Vec<CellXZ>,
}

/// One rendered frame of the city view, handled before the cars are drawn.
#[derive(Clone, PartialEq, Debug)]
pub struct TrafficFrameEvent {
    /// Seconds since the last frame, scaled by the simulation speed (0 while paused).
    pub seconds: f32,
    /// The visible cells.
    pub view: CellRect,
}

/// The cars to draw inside `view`, given to the host one by one with `DrawHost::car`.
#[derive(Clone, PartialEq, Debug)]
pub struct TrafficDrawEvent {
    pub view: CellRect,
}

/// A car to draw this frame, in world metres (the cell side is 16 m), heading as a unit vector.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct CarInstance {
    /// A stable id while the car lives (the game keeps one model per id, so nothing pops).
    pub id: u32,
    pub x: f32,
    pub z: f32,
    /// Height above the terrain (the elevated highway), metres.
    pub lift: f32,
    pub heading: [f32; 2],
    /// Which model family: 0 work, 1 shopping, 2 home, 3 regional (the trip's purpose).
    pub style: u8,
    /// Parked at a lot.
    pub parked: bool,
    /// Debug overlay tint: 0 none, 1 waiting at a junction, 2 on a detour, 3 inside a junction box.
    pub tint: u8,
}

/// A script command the game does not know, offered to the mods.
#[derive(Clone, PartialEq, Debug)]
pub struct ScriptCommandEvent {
    pub name: String,
    pub arguments: Vec<String>,
}

/// A background job finished.
#[derive(Clone, PartialEq, Debug)]
pub struct JobDoneEvent {
    pub job: JobId,
    pub kind: JobKind,
    pub output: Vec<u8>,
    /// Ticks the result waited past the tick it was due.
    pub late_ticks: u32,
}

/// One step of a system a mod declared.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemStepEvent {
    pub system: SystemId,
    pub date: Date,
}

/// An agent of a system, to be advanced.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemAgentEvent {
    pub system: SystemId,
    pub agent: u32,
}

/// A message to a system.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemMessageEvent {
    pub system: SystemId,
    pub message: u32,
}

/// One drawn frame, for camera control. Sent also while the city is paused, so a camera mod keeps moving.
#[derive(Clone, PartialEq, Debug)]
pub struct CameraInputEvent {
    /// The wall time since the previous frame, in seconds.
    pub seconds: f32,
    /// The simulation is paused.
    pub paused: bool,
    /// The screen the frame belongs to.
    pub scope: crate::types::Scope,
}

/// A key went down or up; `Cancel` consumes it.
#[derive(Clone, PartialEq, Debug)]
pub struct KeyEvent {
    /// The platform-neutral key code the game's input layer uses.
    pub code: u32,
    /// Bit 0 shift, bit 1 control, bit 2 alt, bit 3 command.
    pub modifiers: u32,
    pub pressed: bool,
    /// The key is still down (sent once per frame while held, so a camera mod can move smoothly).
    pub held: bool,
    /// The platform's auto-repeat sent this press.
    pub repeat: bool,
    /// The screen the key went down on.
    pub scope: crate::types::Scope,
}

/// The player triggered a UI element the mod registered (a toolbar button, a panel control or a key binding). Sent
/// only to the mod that registered the element, after the game updated its own copy of it (a toggle is flipped, a
/// slider moved, a closed panel closed), so the mod never has to send the same change back.
///
/// | The player | `id` | `value` |
/// |---|---|---|
/// | clicks a toolbar button, presses a key binding | the element's id | `None` |
/// | clicks a button of a panel | `panel/widget` | `None` |
/// | clicks a toggle | `panel/widget` | `Bool`, the new state |
/// | moves a slider | `panel/widget` | `Float`, the new value |
/// | picks a tab | the panel's id | `Text`, the tab's id |
/// | closes a panel with its close button | the panel's id | `Bool(false)` |
#[derive(Clone, PartialEq, Debug)]
pub struct UiActionEvent {
    /// A stable number for the element: [`crate::ui::action_id`] of `id`.
    pub action: u32,
    /// The element's id, as the mod registered it (`panel/widget` for a control inside a panel or HUD).
    pub id: String,
    /// What the element is now (the table above); `None` for a button, a toolbar button or a key binding.
    pub value: Option<SettingValue>,
    /// The screen the element is on.
    pub scope: crate::types::Scope,
}

/// A mouse button.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

/// What the mouse did.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MouseAction {
    Down,
    Up,
    Move,
    Wheel,
}

/// A mouse event over the city view; `EventAction::Consume` keeps the game from acting on it.
#[derive(Clone, PartialEq, Debug)]
pub struct MouseInputEvent {
    /// The button of a `Down` / `Up` (and the held button of a drag `Move`); `None` otherwise.
    pub button: Option<MouseButton>,
    pub action: MouseAction,
    /// The cursor in window points, origin top left.
    pub x: f32,
    pub y: f32,
    /// The motion since the previous event, in points (also while the cursor is captured).
    pub dx: f32,
    pub dy: f32,
    /// Wheel notches of a `Wheel`, positive away from the player; 0 otherwise.
    pub wheel_delta: f32,
    /// Bit 0 shift, bit 1 control, bit 2 alt, bit 3 command (as [`KeyEvent::modifiers`]).
    pub modifiers: u8,
    /// The screen the cursor is over.
    pub scope: crate::types::Scope,
}

/// The player typed a cheat code the mod registered (`crate::CheatCommand::Register`). Sent only to that mod.
#[derive(Clone, PartialEq, Debug)]
pub struct CheatCodeEvent {
    /// The code as the mod registered it.
    pub code: String,
    /// What followed the code on the cheat line, trimmed.
    pub args: String,
}

/// A week of the calendar passed (API 1.1).
#[derive(Clone, PartialEq, Debug)]
pub struct WeekEvent {
    pub date: Date,
}

/// A save of the city finished (API 1.1): after the file was written, or after the attempt failed.
#[derive(Clone, PartialEq, Debug)]
pub struct CitySavedEvent {
    /// The file was written.
    pub ok: bool,
}

/// A region was converted into one city (API 1.1).
#[derive(Clone, PartialEq, Debug)]
pub struct RegionConvertedEvent {
    /// The region tiles (cities and empty tiles) the conversion merged.
    pub tiles: u32,
    /// The conversion finished and the city was written.
    pub ok: bool,
}

/// The weather simulator recomputed the city's weather (API 1.1).
#[derive(Clone, PartialEq, Debug)]
pub struct WeatherEvent {
    pub date: Date,
    /// 0 spring, 1 summer, 2 autumn, 3 winter.
    pub season: u8,
    /// The ambient temperature, degrees Celsius.
    pub temperature: f32,
    /// The relative humidity, 0..=1.
    pub humidity: f32,
    /// The wind speed of the season, in the simulator's units.
    pub wind: f32,
}

/// The simulator recomputed the demand (API 1.1). Read it with `SimView::demand` or `Query::DemandDetail`.
#[derive(Clone, PartialEq, Debug)]
pub struct DemandEvent {
    pub date: Date,
}

/// The player picked another language for the game (API 1.1). A mod's `SimView::text` now answers in it.
#[derive(Clone, PartialEq, Debug)]
pub struct LocaleEvent {
    /// The BCP 47 tag of the language (`en`, `pt-BR`, ...).
    pub tag: String,
}

/// The traffic of every way through one tile, asked once per tile instead of once per pair of edges (API 1.1).
/// The answer `table[from][to]` is the traffic from edge `from` to edge `to` (`Edge` order: west, north, east, south),
/// in the units of [`EdgeDensityEvent`]'s answer, rounded to a whole number.
#[derive(Clone, PartialEq, Debug)]
pub struct EdgeTableEvent {
    pub cell: CellXZ,
    pub travel: u8,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::{OccupantKind, Property, PropertyValue};
    use crate::types::{Money, ObjRef, Scope, Tgi};
    use crate::wire::{Wire, from_bytes, to_bytes};
    use crate::world::{NetworkKind, NetworkSet, ZoneKind};
    use crate::world_events::*;
    use std::fmt::Debug;
    use std::fmt::Write as _;

    /// Encodes `event`, checks it decodes back, and records its name when its bytes are not `pinned` (hex).
    fn pin<T: Wire + PartialEq + Debug>(drift: &mut Vec<String>, name: &str, event: &T, pinned: &str) {
        let bytes = to_bytes(event);
        assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(event), "{name} round trips");
        let hex = bytes.iter().fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        });
        if hex != pinned {
            drift.push(format!("{name}: \"{hex}\""));
        }
    }

    /// Behaviour: one instance of every event a hook hands a guest, with a distinct value in each field, encodes
    /// to exactly these bytes.
    /// Why: a guest's decoder refuses trailing bytes, so a field appended to an event within major 1 would make
    /// every older guest fail to read it, and the hook would silently answer its default. Fields can be neither
    /// added, removed, reordered nor resized; a new field is a new event (and hook) in a minor.
    #[test]
    fn event_layouts_are_frozen_for_1_x() {
        let date = Date { day_number: 1, day: 2, month: 3, year: 4 };
        let cell = CellXZ { x: 5, z: -6 };
        let rect = CellRect { x0: 1, z0: 2, x1: 3, z1: 4 };
        let tgi = Tgi { type_id: 7, group_id: 8, instance_id: 9 };
        let obj = ObjRef::from_raw(10);
        let rule =
            |network, edge_flags, piece, rotation, flipped| RuleCell { network, edge_flags, piece, rotation, flipped };
        let drift = &mut Vec::new();
        pin(drift, "TickEvent", &TickEvent { date, speed: 3 }, "0100000002030400000003");
        pin(drift, "DayEvent", &DayEvent { date }, "01000000020304000000");
        pin(drift, "MonthEvent", &MonthEvent { date }, "01000000020304000000");
        pin(
            drift,
            "PlaceLotEvent",
            &PlaceLotEvent { lot: LotConfigId(11), cell, zone: ZoneType(12) },
            "0b00000005000000faffffff0c000000",
        );
        let spawn = VehicleSpawnEvent { cell, layer: 13, path_type: 14, edge: Edge::East, lane: 15, density: 0.5 };
        pin(drift, "VehicleSpawnEvent", &spawn, "05000000faffffff0d0000000e000000020f0000003f");
        let path = VehiclePathEvent { vehicle: VehicleId(16), cell, path_type: 17, entry: Edge::South, key: 18 };
        pin(drift, "VehiclePathEvent", &path, "100000000000000005000000faffffff110000000312000000");
        let release = VehicleReleaseEvent {
            vehicle: VehicleId(19),
            cell,
            layer: 20,
            path_type: 21,
            reason: ReleaseReason::Offscreen,
        };
        pin(drift, "VehicleReleaseEvent", &release, "130000000000000005000000faffffff140000001500000002");
        let despawn = VehicleDespawnEvent { vehicle: VehicleId(22), cell, path_type: 23, immediate: true };
        pin(drift, "VehicleDespawnEvent", &despawn, "160000000000000005000000faffffff1700000001");
        let commute = CommuteTripEvent {
            origin: cell,
            destination: CellXZ { x: 24, z: 25 },
            found: true,
            route: vec![CellXZ { x: 26, z: 27 }],
            modes: vec![28, 29],
            commuters: 30,
            cost: 1.5,
        };
        pin(
            drift,
            "CommuteTripEvent",
            &commute,
            "05000000faffffff180000001900000001010000001a0000001b000000020000001c1d1e0000000000c03f",
        );
        let goal = TripGoalCostEvent {
            origin: cell,
            destination: CellXZ { x: 24, z: 25 },
            route: vec![CellXZ { x: 26, z: 27 }],
            modes: vec![28, 29],
            commuters: 31,
            cost: 2.5,
        };
        pin(
            drift,
            "TripGoalCostEvent",
            &goal,
            "05000000faffffff1800000019000000010000001a0000001b000000020000001c1d1f00000000002040",
        );
        let density = EdgeDensityEvent { cell, from: Edge::West, to: Edge::North, travel: 32, both: true };
        pin(drift, "EdgeDensityEvent", &density, "05000000faffffff00012001");
        let network = TrafficNetworkEvent {
            cells: (33, 34),
            tiles: vec![RoadTile { cell, kind: RoadKind::Avenue, turns: [1, 2, 3, 4], elevated: true }],
            connections: vec![CellXZ { x: 35, z: 36 }],
        };
        pin(
            drift,
            "TrafficNetworkEvent",
            &network,
            "21000000220000000100000005000000faffffff030102030401010000002300000024000000",
        );
        pin(
            drift,
            "TrafficFrameEvent",
            &TrafficFrameEvent { seconds: 0.25, view: rect },
            "0000803e01000000020000000300000004000000",
        );
        pin(drift, "TrafficDrawEvent", &TrafficDrawEvent { view: rect }, "01000000020000000300000004000000");
        let script = ScriptCommandEvent { name: "go".to_owned(), arguments: vec!["a".to_owned(), "bc".to_owned()] };
        pin(drift, "ScriptCommandEvent", &script, "02000000676f020000000100000061020000006263");
        let job = JobDoneEvent { job: JobId(37), kind: JobKind(38), output: vec![39, 40], late_ticks: 41 };
        pin(drift, "JobDoneEvent", &job, "250000002600000002000000272829000000");
        pin(drift, "SystemStepEvent", &SystemStepEvent { system: SystemId(42), date }, "2a00000001000000020304000000");
        pin(drift, "SystemAgentEvent", &SystemAgentEvent { system: SystemId(43), agent: 44 }, "2b0000002c000000");
        pin(drift, "SystemMessageEvent", &SystemMessageEvent { system: SystemId(45), message: 46 }, "2d0000002e000000");
        let camera = CameraInputEvent { seconds: 0.125, paused: true, scope: Scope::Region };
        pin(drift, "CameraInputEvent", &camera, "0000003e0101");
        let key = KeyEvent { code: 47, modifiers: 48, pressed: true, held: false, repeat: true, scope: Scope::Region };
        pin(drift, "KeyEvent", &key, "2f0000003000000001000101");
        let action =
            UiActionEvent { action: 49, id: "ok".to_owned(), value: Some(SettingValue::Int(-2)), scope: Scope::City };
        pin(drift, "UiActionEvent", &action, "31000000020000006f6b0101feffffffffffffff00");
        let mouse = MouseInputEvent {
            button: Some(MouseButton::Middle),
            action: MouseAction::Wheel,
            x: 1.0,
            y: 2.0,
            dx: 3.0,
            dy: 4.0,
            wheel_delta: -1.0,
            modifiers: 50,
            scope: Scope::Region,
        };
        pin(drift, "MouseInputEvent", &mouse, "0102030000803f000000400000404000008040000080bf3201");
        let cheat = CheatCodeEvent { code: "moolah".to_owned(), args: "9".to_owned() };
        pin(drift, "CheatCodeEvent", &cheat, "060000006d6f6f6c61680100000039");
        pin(drift, "WeekEvent", &WeekEvent { date }, "01000000020304000000");
        pin(drift, "CitySavedEvent", &CitySavedEvent { ok: true }, "01");
        pin(drift, "RegionConvertedEvent", &RegionConvertedEvent { tiles: 51, ok: true }, "3300000001");
        let weather = WeatherEvent { date, season: 2, temperature: 20.0, humidity: 0.5, wind: 3.0 };
        pin(drift, "WeatherEvent", &weather, "01000000020304000000020000a0410000003f00004040");
        pin(drift, "DemandEvent", &DemandEvent { date }, "01000000020304000000");
        pin(drift, "LocaleEvent", &LocaleEvent { tag: "pt-BR".to_owned() }, "0500000070742d4252");
        pin(drift, "EdgeTableEvent", &EdgeTableEvent { cell, travel: 52 }, "05000000faffffff34");
        let lot = LotEvent { lot: obj, rect, zone: ZoneKind::CommercialHigh, lot_config: LotConfigId(53) };
        pin(drift, "LotEvent", &lot, "0a00000000000000010000000200000003000000040000000635000000");
        pin(
            drift,
            "ZoneChangedEvent",
            &ZoneChangedEvent { rect, zone: ZoneKind::ResidentialMedium },
            "0100000002000000030000000400000002",
        );
        let networks = NetworkSet::EMPTY.with(NetworkKind::Road).with(NetworkKind::Pipe);
        pin(
            drift,
            "NetworkChangedEvent",
            &NetworkChangedEvent { rect, networks },
            "010000000200000003000000040000001100",
        );
        pin(drift, "DisasterEvent", &DisasterEvent { disaster: 54, cell }, "3600000005000000faffffff");
        let budget = BudgetClosedEvent { date, income: Money(55), expense: Money(-56), funds: Money(57) };
        pin(
            drift,
            "BudgetClosedEvent",
            &budget,
            "010000000203040000003700000000000000c8ffffffffffffff3900000000000000",
        );
        let placed = BuildingPlacedEvent { building: obj, exemplar: tgi, rect };
        pin(
            drift,
            "BuildingPlacedEvent",
            &placed,
            "0a0000000000000007000000080000000900000001000000020000000300000004000000",
        );
        let growth = GrowthCandidateEvent {
            tract: rect,
            lot: Some(obj),
            occupied_wealth_mask: 58,
            current_stage: 59,
            candidate: Candidate {
                building: tgi,
                lot_config: LotConfigId(60),
                wealth: 2,
                stage: 3,
                styles: vec![61],
                wall_to_wall: true,
            },
        };
        pin(
            drift,
            "GrowthCandidateEvent",
            &growth,
            "01000000020000000300000004000000010a000000000000003a3b0700000008000000090000003c0000000203010000003d00000001",
        );
        let occupant = QueryTarget::Occupant { id: obj, exemplar: tgi, kind: OccupantKind::Flora };
        pin(
            drift,
            "QueryEvent/Occupant",
            &QueryEvent { target: occupant, tooltip: true },
            "000a000000000000000700000008000000090000000201",
        );
        let on_network = QueryTarget::Network { cell, kind: NetworkKind::Monorail };
        pin(drift, "QueryEvent/Network", &QueryEvent { target: on_network, tooltip: false }, "0105000000faffffff0900");
        pin(
            drift,
            "QueryEvent/Lot",
            &QueryEvent { target: QueryTarget::Lot { id: obj }, tooltip: true },
            "020a0000000000000001",
        );
        pin(
            drift,
            "BuildMenuEvent",
            &BuildMenuEvent { menu: 62, items: vec![63, 64] },
            "3e000000020000003f00000040000000",
        );
        let properties = vec![Property { id: 65, value: PropertyValue::U16(vec![66]) }];
        pin(
            drift,
            "ExemplarLoadedEvent",
            &ExemplarLoadedEvent { tgi, properties },
            "070000000800000009000000010000004100000002010000004200",
        );
        pin(drift, "ResourceEvent", &ResourceEvent { tgi }, "070000000800000009000000");
        pin(drift, "OrdinanceMonthlyEvent", &OrdinanceMonthlyEvent { id: 67, date }, "4300000001000000020304000000");
        pin(drift, "OrdinanceAvailableEvent", &OrdinanceAvailableEvent { id: 68 }, "44000000");
        pin(drift, "OrdinanceChangedEvent", &OrdinanceChangedEvent { id: 69, on: true }, "4500000001");
        let conflict = PlacementConflictEvent {
            placing: tgi,
            placing_kind: OccupantKind::Building,
            blocking: vec![Blocker { object: obj, kind: OccupantKind::Network }],
            cause: 70,
        };
        pin(drift, "PlacementConflictEvent", &conflict, "07000000080000000900000000010000000a000000000000000346000000");
        let pair = NetworkTilePairEvent {
            a: rule(NetworkKind::Rail, 71, 72, 1, true),
            b: rule(NetworkKind::Street, 73, 74, 2, false),
            dir: Edge::East,
        };
        pin(drift, "NetworkTilePairEvent", &pair, "014700000048000000010103490000004a000000020002");
        assert!(drift.is_empty(), "event layouts changed:\n{}", drift.join("\n"));
    }
}
