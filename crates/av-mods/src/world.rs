//! The seam between the mod host and the game. A crate above implements [`WorldView`] over the game state; the
//! host reads the world only through it and hands changes back as [`Order`]s for the site to apply.

use avenue_mod_api::{
    CameraPose, CellGrid, CellRect, CellXZ, Command, Date, GridData, GridMap, Money, ObjRef, Query, QueryReply, Scope,
    SystemId, ZoneType,
};

/// What the host reads of the game during one call.
pub trait WorldView {
    fn date(&self) -> Date;
    fn funds(&self) -> Money;
    fn residential_population(&self) -> u32;
    /// The city's size in cells (x, z).
    fn city_cells(&self) -> (u32, u32);
    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType>;
    /// The id an object keeps across save and load; `None` for an object that is not saved.
    fn saved_id(&self, object: ObjRef) -> Option<u64>;
    /// The screen the game is on (`avenue_mod_api::Scope`); the frame hook asks it once per frame. The default says the
    /// city view.
    fn scope(&self) -> Scope {
        Scope::City
    }
    /// Whether the simulation is paused (what `CameraInput` reports). The default says it runs.
    fn paused(&self) -> bool {
        false
    }

    // The sim reads (`avenue_mod_api::SimView`'s of the same names). The host lends them only to a mod with the
    // `sim-read` capability; the defaults answer as with no city open, so older worlds keep compiling.

    /// The tax rate of a tax group and wealth, in percent.
    fn tax_rate(&self, _zone: u32, _wealth: u32) -> Option<f32> {
        None
    }
    /// A department's funding, in percent of its full funding.
    fn funding(&self, _department: u32) -> Option<u32> {
        None
    }
    fn ordinance_active(&self, _id: u32) -> bool {
        false
    }
    fn demand(&self, _id: u32) -> f32 {
        0.0
    }
    fn population_by_wealth(&self, _wealth: u32) -> u32 {
        0
    }
    /// One map under a rectangle of cells; the host refuses an answer over `avenue_mod_api::GRID_BYTES`.
    fn grid(&self, _map: GridMap, _rect: CellRect) -> Option<GridData> {
        None
    }
    /// The free camera's pose (`avenue_mod_api::SimView::camera_pose`); lent only to a mod with the `camera` capability.
    /// The default answers as with no city view.
    fn camera_pose(&self) -> Option<CameraPose> {
        None
    }

    // The world reads (`avenue_mod_api::SimView`'s of the same names), lent only to a mod with `sim-read`.

    /// What is on each cell of a rectangle, clipped to the city; the host refuses an answer over
    /// `avenue_mod_api::GRID_CELLS`.
    fn cells(&self, _rect: CellRect) -> Option<CellGrid> {
        None
    }
    /// The city cell under the cursor, while the cursor is over the city view's ground.
    fn hovered_cell(&self) -> Option<CellXZ> {
        None
    }
    /// The ground point under a window point (`avenue_mod_api::SimView::ground_at`), in world metres. The default answers
    /// as with no city view.
    fn ground_at(&self, _x: f32, _y: f32) -> Option<[f32; 3]> {
        None
    }
    /// Whether the game loaded a resource with this type, group and instance.
    fn resource_loaded(&self, _type_id: u32, _group: u32, _instance: u32) -> bool {
        false
    }
    /// Whether the game loaded a plugin file whose name holds `name_part` (letter case ignored); the host only
    /// asks with 1..=`avenue_mod_api::world::MAX_PLUGIN_NAME_BYTES` bytes.
    fn plugin_file_loaded(&self, _name_part: &str) -> bool {
        false
    }

    // The typed reads and the one way in. The defaults answer "unsupported", so a world wires one domain at a time.

    /// A typed read (`avenue_mod_api::SimView::query`), asked only for a mod with `sim-read`. The host cuts a reply over
    /// its caps.
    fn query(&self, _q: &Query) -> QueryReply {
        QueryReply::Unsupported
    }
    /// The objects `owner`'s placement `request` made (`Query::PlacedObjects`).
    fn placed_objects(&self, _owner: &str, _request: u32) -> QueryReply {
        QueryReply::Unsupported
    }
    /// A command that acts on the game, after the host checked the mod's capability, the quota and the command's own
    /// bounds and pulled its numbers into range. The site hands them over in the order the mods queued them, after the
    /// mod's call is over and with no mod session at hand, so a world may act on one at once. Never a `Batch`: the host
    /// has already unpacked it. `Camera::SetRenderHint` arrives only when the hint is meant for the world as well.
    ///
    /// # Errors
    /// Why it cannot be done; the host puts it in the mod's log.
    fn apply_command(&self, _owner: &str, _command: &Command) -> Result<(), String> {
        Err("unsupported".to_owned())
    }
}

/// A command the host checked and queued for the game, with the mod that sent it. The site applies the orders of a
/// call in the order they came out, through [`WorldView::apply_command`].
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub owner: String,
    pub command: Command,
}

impl Order {
    #[must_use]
    pub fn new(owner: &str, command: Command) -> Order {
        Order { owner: owner.to_owned(), command }
    }
}

/// A system the game itself runs, offered to the mods that replace systems.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BaseSystem<'a> {
    pub id: SystemId,
    pub name: &'a str,
}

/// What a saved record can be attached to besides the city.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HolderKind {
    Lot,
    Occupant,
}
