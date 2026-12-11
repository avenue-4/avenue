//! The hosts a hook is lent, split by the thread it runs on. A host never leaves the call it is lent to.

use crate::attachment::Holder;
use crate::camera::CameraPose;
use crate::command::Command;
use crate::events::CarInstance;
use crate::query::{Query, QueryReply};
use crate::registrar::SettingValue;
use crate::sim::{GridData, GridMap};
use crate::types::{CellRect, CellXZ, Date, JobId, JobKind, Money, ZoneType};
use crate::wire::Wire;
use crate::world::CellGrid;

/// What a hook on the sim thread reads of the world. Small on purpose.
pub trait SimView {
    fn date(&self) -> Date;
    fn funds(&self) -> Money;
    fn residential_population(&self) -> u32;
    /// The city's size in cells (x, z).
    fn city_cells(&self) -> (u32, u32);
    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType>;
    /// The current value of one of the mod's settings.
    fn setting(&self, key: &str) -> Option<SettingValue>;
    /// The bytes of the mod's own record on a holder; never another mod's.
    fn attachment(&self, holder: Holder, name: &str) -> Option<Vec<u8>>;

    // The reads below need the `sim-read` capability: without it (or with no city open) each answers its
    // default. The defaults also keep every older implementation compiling.

    /// The tax rate of a tax group (`sim::TAX_*`) and wealth (1..=3), in percent; `None` for no such rate.
    fn tax_rate(&self, _zone: u32, _wealth: u32) -> Option<f32> {
        None
    }
    /// A department's funding, in percent of its full funding; `None` for no such department.
    fn funding(&self, _department: u32) -> Option<u32> {
        None
    }
    /// Whether the ordinance is on.
    fn ordinance_active(&self, _id: u32) -> bool {
        false
    }
    /// The active demand of a demand id (0x1010 = R$, 0x3110 = Cs$, 0x4200 = I-D, ...).
    fn demand(&self, _id: u32) -> f32 {
        0.0
    }
    /// The residents of a wealth (1..=3).
    fn population_by_wealth(&self, _wealth: u32) -> u32 {
        0
    }
    /// The values of one map under a rectangle of cells, at most [`crate::sim::GRID_BYTES`].
    fn grid(&self, _map: GridMap, _rect: CellRect) -> Option<GridData> {
        None
    }
    /// The free camera's pose. Needs the `camera` capability; `None` without it or with no city view.
    fn camera_pose(&self) -> Option<CameraPose> {
        None
    }
    /// What is on each cell of a rectangle (networks, zone, water, a lot), clipped to the city; at most
    /// [`crate::world::GRID_CELLS`] cells. Needs `sim-read`; `None` without it, with no city open or for a
    /// rectangle that misses the city.
    fn cells(&self, _rect: CellRect) -> Option<CellGrid> {
        None
    }
    /// The city cell under the cursor. Needs `sim-read`; `None` without it, or while the cursor is not over the
    /// city view's ground.
    fn hovered_cell(&self) -> Option<CellXZ> {
        None
    }
    /// The point of the city's ground under a window point (the `x`, `y` of a `MouseInputEvent`), in world metres
    /// (x east, y up, z south; 16 m per cell). Needs `sim-read`; `None` without it, with no city view, or off the
    /// ground.
    fn ground_at(&self, _x: f32, _y: f32) -> Option<[f32; 3]> {
        None
    }
    /// Whether the game loaded a resource with this type, group and instance (from its own files or a plugin).
    /// Needs `sim-read`.
    fn resource_loaded(&self, _type_id: u32, _group: u32, _instance: u32) -> bool {
        false
    }
    /// Whether the game loaded a plugin file whose name holds `name_part` (letter case ignored, at most
    /// [`crate::world::MAX_PLUGIN_NAME_BYTES`] bytes and not empty), e.g. `"NetworkAddonMod"`. Needs `sim-read`.
    fn plugin_file_loaded(&self, _name_part: &str) -> bool {
        false
    }
    /// A typed read. Most need `sim-read` ([`QueryReply::Denied`] without it); a game that cannot answer yet
    /// says [`QueryReply::Unsupported`].
    fn query(&self, _q: &Query) -> QueryReply {
        QueryReply::Unsupported
    }
    /// [`SimView::query`] left encoded in `buffer` (cleared first), so a mod that reads often can reuse one
    /// allocation. In a wasm mod the host writes straight into the buffer. Decode with `wire::from_bytes`.
    fn query_into(&self, q: &Query, buffer: &mut Vec<u8>) {
        buffer.clear();
        self.query(q).encode(buffer);
    }
    /// API 1.1: the mod's text for `key`, from the `[strings]` table of its `locales/<tag>.toml` in the player's
    /// language, else from `locales/en.toml`; `None` when neither has the key, or on a game that cannot answer
    /// ([`Query::Text`]). Needs no capability.
    fn text(&self, key: &str) -> Option<String> {
        match self.query(&Query::Text { key: key.to_owned() }) {
            QueryReply::Text(text) => text,
            _ => None,
        }
    }
}

/// What a hook on the sim thread may do.
pub trait SimHost: SimView {
    /// Queues a change; the site applies it after the hook returns, in queue order.
    fn command(&mut self, c: Command);
    /// The mod's own random generator, never the game's.
    fn rand(&mut self) -> u32;
    fn log(&mut self, line: &str);
    /// Starts a background job of a kind the mod declared; its result comes as a `JobDone` event at least
    /// `join_after_ticks` ticks later.
    fn spawn_job(&mut self, kind: JobKind, input: &[u8], join_after_ticks: u32) -> JobId;
}

/// What a hook may do while the city is drawn.
pub trait DrawHost {
    /// Adds a car to this frame.
    fn car(&mut self, car: &CarInstance);
    fn log(&mut self, line: &str);
}

/// What a job running on a worker sees.
pub trait JobHost {
    fn input(&self) -> &[u8];
    fn output(&mut self, bytes: &[u8]);
}
