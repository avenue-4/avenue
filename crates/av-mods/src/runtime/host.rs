//! The hosts a hook is lent. Each is a struct of borrows built for one call and dropped when it ends.

use avenue_mod_api::{
    CameraPose, CarInstance, CellGrid, CellRect, CellXZ, Command, Date, DrawHost, GRID_CELLS, GridData, GridMap,
    Holder, Hook, JobHost, JobId, JobKind, Money, Query, QueryReply, SettingValue, SimHost, SimView, ZoneType,
};

use super::attachments::{Store, holder_key};
use super::generator::Generator;
use super::grid_pages::GridPages;
use super::interfaces::ReadModels;
use super::limits::{CARS_PER_CALL, COMMANDS_PER_CALL, JOB_INPUT_BYTES, JOB_OUTPUT_BYTES, JOBS_PER_MOD, fit_line};
use super::registration::Registration;
use super::scratch::{JobRequest, Scratch};
use crate::settings::Values;
use crate::wasm::Lend;
use crate::world::WorldView;

/// What a hook may read: the world, the mod's settings and its own records.
pub(crate) struct ViewImpl<'a> {
    pub world: &'a dyn WorldView,
    pub values: &'a Values,
    pub store: &'a Store,
    /// The mod holds the `sim-read` capability; without it every sim read answers its default.
    pub sim_read: bool,
    /// The mod holds the `camera` capability; without it `camera_pose` answers `None`.
    pub camera: bool,
    /// The mod asking.
    pub owner: &'a str,
    /// The interfaces' read models, which `Query::ReadModel` reads.
    pub read_models: &'a ReadModels,
    /// The watch of the maps the mods read, for the grid page notice.
    pub grid_pages: &'a GridPages,
}

impl ViewImpl<'_> {
    /// The reply of the world, with the maps the v0.1 read already serves filled in.
    fn ask_world(&self, q: &Query) -> QueryReply {
        match q {
            Query::PlacedObjects { request } => return self.world.placed_objects(self.owner, *request),
            Query::ReadModel { provider, interface, major } => {
                return self.read_models.reply(provider, interface, *major);
            }
            _ => self.grid_pages.note_read(self.world, q),
        }
        let reply = self.world.query(q);
        if reply == QueryReply::Unsupported
            && let Query::Grid { kind } = q
            && let Some(map) = kind.as_map()
        {
            let (width, height) = self.world.city_cells();
            let last = |cells: u32| i32::try_from(cells).unwrap_or(i32::MAX).saturating_sub(1);
            let city = CellRect { x0: 0, z0: 0, x1: last(width), z1: last(height) };
            return self.grid(map, city).map_or(QueryReply::Unsupported, |grid| QueryReply::Grid(Some(grid)));
        }
        reply
    }
}

impl ViewImpl<'_> {
    /// Whether `cell` lies inside the city.
    fn cell_in_city(&self, cell: CellXZ) -> bool {
        let (width, height) = self.world.city_cells();
        u32::try_from(cell.x).is_ok_and(|x| x < width) && u32::try_from(cell.z).is_ok_and(|z| z < height)
    }

    /// Clamps `rect` to the city bounds. Returns `None` when the rect is unordered, falls entirely outside the
    /// city or covers more than [`GRID_CELLS`] cells after clamping. The world is only asked about the result.
    fn clamp_rect_to_city(&self, rect: CellRect) -> Option<CellRect> {
        let (w, h) = self.world.city_cells();
        if w == 0 || h == 0 {
            return None;
        }
        if rect.x0 > rect.x1 || rect.z0 > rect.z1 {
            return None;
        }
        let x0 = rect.x0.max(0);
        let z0 = rect.z0.max(0);
        let x1 = rect.x1.min(i32::try_from(w - 1).unwrap_or(i32::MAX));
        let z1 = rect.z1.min(i32::try_from(h - 1).unwrap_or(i32::MAX));
        if x0 > x1 || z0 > z1 {
            return None;
        }
        let area = i64::from(x1 - x0 + 1).checked_mul(i64::from(z1 - z0 + 1))?;
        (area <= GRID_CELLS as i64).then_some(CellRect { x0, z0, x1, z1 })
    }
}

impl SimView for ViewImpl<'_> {
    fn query(&self, q: &Query) -> QueryReply {
        if !self.sim_read {
            return QueryReply::Denied;
        }
        let reply = self.ask_world(q);
        if reply.within_caps() { reply } else { QueryReply::TooLarge }
    }

    fn date(&self) -> Date {
        self.world.date()
    }

    fn funds(&self) -> Money {
        self.world.funds()
    }

    fn residential_population(&self) -> u32 {
        self.world.residential_population()
    }

    fn city_cells(&self) -> (u32, u32) {
        self.world.city_cells()
    }

    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        if !self.cell_in_city(cell) {
            return None;
        }
        self.world.zone_at(cell)
    }

    fn setting(&self, key: &str) -> Option<SettingValue> {
        self.values.get(key).cloned()
    }

    fn attachment(&self, holder: Holder, name: &str) -> Option<Vec<u8>> {
        let (kind, id) = holder_key(self.world, holder)?;
        self.store.get(name, kind, id).map(<[u8]>::to_vec)
    }

    fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
        self.sim_read.then(|| self.world.tax_rate(zone, wealth)).flatten()
    }

    fn funding(&self, department: u32) -> Option<u32> {
        self.sim_read.then(|| self.world.funding(department)).flatten()
    }

    fn ordinance_active(&self, id: u32) -> bool {
        self.sim_read && self.world.ordinance_active(id)
    }

    fn demand(&self, id: u32) -> f32 {
        if self.sim_read { self.world.demand(id) } else { 0.0 }
    }

    fn population_by_wealth(&self, wealth: u32) -> u32 {
        if self.sim_read { self.world.population_by_wealth(wealth) } else { 0 }
    }

    fn grid(&self, map: GridMap, rect: CellRect) -> Option<GridData> {
        if !self.sim_read {
            return None;
        }
        let rect = self.clamp_rect_to_city(rect)?;
        self.world.grid(map, rect).filter(|grid| grid.bytes().len() <= grid.kind().cap())
    }

    fn camera_pose(&self) -> Option<CameraPose> {
        self.camera.then(|| self.world.camera_pose()).flatten()
    }

    fn cells(&self, rect: CellRect) -> Option<CellGrid> {
        if !self.sim_read {
            return None;
        }
        let rect = self.clamp_rect_to_city(rect)?;
        self.world.cells(rect).filter(|grid| grid.cells().len() <= GRID_CELLS)
    }

    fn hovered_cell(&self) -> Option<CellXZ> {
        self.sim_read.then(|| self.world.hovered_cell()).flatten()
    }

    fn ground_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        if !(self.sim_read && x.is_finite() && y.is_finite()) {
            return None;
        }
        self.world.ground_at(x, y).filter(|point| point.iter().all(|value| value.is_finite()))
    }

    fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
        self.sim_read && self.world.resource_loaded(type_id, group, instance)
    }

    fn plugin_file_loaded(&self, name_part: &str) -> bool {
        self.sim_read
            && (1..=avenue_mod_api::world::MAX_PLUGIN_NAME_BYTES).contains(&name_part.len())
            && self.world.plugin_file_loaded(name_part)
    }
}

/// What a hook on the sim thread may do.
pub(crate) struct SimHostImpl<'a> {
    pub view: ViewImpl<'a>,
    pub registration: &'a Registration,
    pub generator: &'a mut Generator,
    pub scratch: &'a mut Scratch,
    pub next_job: &'a mut u32,
}

impl SimView for SimHostImpl<'_> {
    fn query(&self, q: &Query) -> QueryReply {
        self.view.query(q)
    }

    fn date(&self) -> Date {
        self.view.date()
    }

    fn funds(&self) -> Money {
        self.view.funds()
    }

    fn residential_population(&self) -> u32 {
        self.view.residential_population()
    }

    fn city_cells(&self) -> (u32, u32) {
        self.view.city_cells()
    }

    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        self.view.zone_at(cell)
    }

    fn setting(&self, key: &str) -> Option<SettingValue> {
        self.view.setting(key)
    }

    fn attachment(&self, holder: Holder, name: &str) -> Option<Vec<u8>> {
        self.view.attachment(holder, name)
    }

    fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
        self.view.tax_rate(zone, wealth)
    }

    fn funding(&self, department: u32) -> Option<u32> {
        self.view.funding(department)
    }

    fn ordinance_active(&self, id: u32) -> bool {
        self.view.ordinance_active(id)
    }

    fn demand(&self, id: u32) -> f32 {
        self.view.demand(id)
    }

    fn population_by_wealth(&self, wealth: u32) -> u32 {
        self.view.population_by_wealth(wealth)
    }

    fn grid(&self, map: GridMap, rect: CellRect) -> Option<GridData> {
        self.view.grid(map, rect)
    }

    fn camera_pose(&self) -> Option<CameraPose> {
        self.view.camera_pose()
    }

    fn cells(&self, rect: CellRect) -> Option<CellGrid> {
        self.view.cells(rect)
    }

    fn hovered_cell(&self) -> Option<CellXZ> {
        self.view.hovered_cell()
    }

    fn ground_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        self.view.ground_at(x, y)
    }

    fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
        self.view.resource_loaded(type_id, group, instance)
    }

    fn plugin_file_loaded(&self, name_part: &str) -> bool {
        self.view.plugin_file_loaded(name_part)
    }
}

impl SimHost for SimHostImpl<'_> {
    fn command(&mut self, c: Command) {
        if self.scratch.commands.len() < COMMANDS_PER_CALL {
            self.scratch.commands.push(c);
        }
    }

    fn rand(&mut self) -> u32 {
        self.generator.draw()
    }

    fn log(&mut self, line: &str) {
        self.scratch.push_log(fit_line(line));
    }

    fn spawn_job(&mut self, kind: JobKind, input: &[u8], join_after_ticks: u32) -> JobId {
        let id = JobId(*self.next_job);
        *self.next_job = self.next_job.wrapping_add(1);
        if !self.registration.job_kinds.contains(&kind) {
            self.scratch.push_log(format!("job kind {} was not declared; nothing was queued", kind.0));
        } else if input.len() > JOB_INPUT_BYTES {
            let line =
                format!("a job input of {} bytes is over the {JOB_INPUT_BYTES} byte cap; it was dropped", input.len());
            self.scratch.push_log(line);
        } else if self.scratch.jobs.len() >= JOBS_PER_MOD {
            self.scratch.push_log(format!("more than {JOBS_PER_MOD} jobs in one call; the job was dropped"));
        } else {
            self.scratch.jobs.push(JobRequest { id, kind, input: input.to_vec(), join_after_ticks });
        }
        id
    }
}

/// What a hook may do while the city is drawn.
pub(crate) struct DrawHostImpl<'a> {
    pub scratch: &'a mut Scratch,
}

impl DrawHost for DrawHostImpl<'_> {
    fn car(&mut self, car: &CarInstance) {
        if self.scratch.cars.len() < CARS_PER_CALL {
            self.scratch.cars.push(*car);
        }
    }

    fn log(&mut self, line: &str) {
        self.scratch.push_log(fit_line(line));
    }
}

/// What a job on a worker sees.
pub(crate) struct JobHostImpl<'a> {
    pub input: &'a [u8],
    pub output: Vec<u8>,
}

impl JobHost for JobHostImpl<'_> {
    fn input(&self) -> &[u8] {
        self.input
    }

    fn output(&mut self, bytes: &[u8]) {
        if bytes.len() <= JOB_OUTPUT_BYTES {
            self.output = bytes.to_vec();
        }
    }
}

/// A host that can be lent to a wasm guest for one call.
pub(crate) trait Lender {
    fn lend(&mut self, hook: Hook) -> Lend<'_>;
    /// Keeps a line the guest logged while it was lent only a read-only view, which has no log of its own.
    fn keep_log(&mut self, line: &str);
}

impl Lender for SimHostImpl<'_> {
    fn lend(&mut self, hook: Hook) -> Lend<'_> {
        if hook.is_view_only() { Lend::View(&*self) } else { Lend::Sim(self) }
    }

    fn keep_log(&mut self, line: &str) {
        SimHost::log(self, line);
    }
}

impl Lender for DrawHostImpl<'_> {
    fn lend(&mut self, _hook: Hook) -> Lend<'_> {
        Lend::Draw(self)
    }

    fn keep_log(&mut self, line: &str) {
        DrawHost::log(self, line);
    }
}
