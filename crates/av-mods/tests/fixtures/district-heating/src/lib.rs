//! district-heating: an added city system (an Extend, not a replacement) that pipes heat from plant buildings along
//! the powered cells, owns the resulting supply field, saves it with the city, paints it on the ground, bills it
//! monthly through the mod ledger and publishes it to other mods.
//!
//! Inputs:
//! - The zone map (`SimGrid::Zone`) and the power map (`SimGrid::Power`), read only in pages of 16 × 16 cells
//!   (`Query::GridRect` of `grid_page_rect`). Every page of both maps is read once; after that a page is read again
//!   only when the page change notice (hook 79) lists it. A value other than 0 means zoned, or powered. A step reads
//!   at most 64 pages (map by map, page by page); the others wait for the next steps. A page the host does not
//!   answer is asked for again at the next step. The field is never computed from a partial or stale picture: until
//!   every page of both maps is held as it is, the field in force stays as it is (the saved one after a reload, or
//!   none).
//! - The plants: buildings of type [`PLANT_TYPE`], learnt from the object handler (hook 78: created, restored and
//!   updated add or move a plant, removed drops it). A plant sits at its anchor cell.
//! - The season: the month of the system step's date (0 = January), giving the heat demand [`DEMAND`].
//!
//! The field (one byte per city cell, row by row from the north-west corner):
//! - From each plant whose anchor cell is powered, a breadth-first walk over powered cells, side neighbours only,
//!   in the order north (z - 1), east (x + 1), south (z + 1), west (x - 1). A plant reaches at most [`CAPACITY`]
//!   cells, its own included, the first ones in walk order. The distance of a cell is its number of walk steps.
//! - A reached cell that is zoned gets `max(1, demand - FALLOFF × distance)`; where plants overlap, the largest
//!   supply wins. Every other cell is 0.
//! - The field is computed again at a system step when a page was read, the plants changed or the month moved.
//!
//! Outputs, whenever the field in force changes (and once when a city opens with a saved field):
//! - Saved data: the [`Model`] bytes in the chunked city record `district-heating` / `field`, version 1.
//! - Read model `utility.heat@1`: the same [`Model`] bytes; the field is left empty (length 0) when the city has more
//!   than [`MODEL_FIELD_MAX`] cells.
//! - Overlay [`OVERLAY_ID`]: the field over the city from cell (0, 0), one overlay cell per `span` city cells a side
//!   (the smallest of 1, 2, 4 or 8 that keeps each side within 256 overlay cells), holding the largest supply under
//!   it: 0 is clear (255), a supply `s` is palette index `(s - 1) × 8 / 255` of [`PALETTE`], at opacity [`OPACITY`].
//!
//! Fees: at each month hook, the field in force bills `sum / FEE_DIVISOR` simoleons (truncated) as one balanced
//! ledger transaction `heating_fees`: city funds `+fee`, the mod account `customers` `-fee`. A fee of 0 posts
//! nothing.
//!
//! [`Model`] layout (the API's wire encoding, little-endian): month `u8`, demand `u8`, plants `u32` (plants known
//! when it was computed), served `u32` (cells with supply), sum `u64` (of every cell's supply), width `u32`, height
//! `u32` (city cells), field (`u32` length, then the bytes).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use avenue_mod_api::command::MAX_READ_MODEL_BYTES;
use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
use avenue_mod_api::wire::{Wire, WireError, from_bytes, to_bytes};
use avenue_mod_api::{
    CellRect, CellXZ, ChangeKind, Command, EconomyCommand, GridData, GridOverlay, GridPagesChangedEvent, Holder, Hook,
    Hooks, InterfaceCommand, MonthEvent, ObjectChangeEvent, ObjectHandlerSpec, ObjectKind, OverlayCommand, Query,
    QueryReply, Registrar, SimGrid, SimHost, SystemSpec, SystemStepEvent, grid_page_rect, object_events,
};

/// The building type of a heating plant.
pub const PLANT_TYPE: u32 = 0x4845_4154;
/// The most cells one plant reaches, its own included.
pub const CAPACITY: usize = 256;
/// The supply lost per walk step.
pub const FALLOFF: u32 = 2;
/// The heat demand of each month, January first.
pub const DEMAND: [u8; 12] = [250, 230, 180, 120, 70, 40, 30, 40, 80, 140, 200, 240];
/// Supply units per simoleon of the monthly fee.
pub const FEE_DIVISOR: u64 = 100;
/// The interface the read model is published on, and its major.
pub const HEAT: &str = "utility.heat";
pub const MAJOR: u16 = 1;
/// The id of the supply overlay.
pub const OVERLAY_ID: u32 = 1;
/// The overlay's colours, from the lowest supply up.
pub const PALETTE: [[u8; 4]; 8] = [
    [255, 236, 179, 255],
    [255, 213, 128, 255],
    [255, 190, 92, 255],
    [255, 167, 64, 255],
    [247, 140, 46, 255],
    [234, 110, 33, 255],
    [214, 80, 24, 255],
    [186, 50, 18, 255],
];
pub const OPACITY: u8 = 160;
/// The most cells whose field goes into the read model.
pub const MODEL_FIELD_MAX: usize = MAX_READ_MODEL_BYTES - 64;

/// The handler id of the plant buildings.
const PLANTS_HANDLER: u32 = 1;
/// The maps it reads, by index.
const MAPS: [SimGrid; 2] = [SimGrid::Zone, SimGrid::Power];
const ZONE: usize = 0;
const POWER: usize = 1;
/// The most pages read in one step; the rest wait for the next steps.
const PAGES_PER_STEP: usize = 64;
/// The most overlay cells a side.
const OVERLAY_SIDE: u32 = 256;

avenue_mod_api::chunked_attachment!(static FIELD: "district-heating", "field", version = 1, chunks = 32);

/// The supply field in force with its summary: what is saved and published.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Model {
    pub month: u8,
    pub demand: u8,
    pub plants: u32,
    pub served: u32,
    pub sum: u64,
    pub width: u32,
    pub height: u32,
    pub field: Vec<u8>,
}

impl Wire for Model {
    fn encode(&self, out: &mut Vec<u8>) {
        self.month.encode(out);
        self.demand.encode(out);
        self.plants.encode(out);
        self.served.encode(out);
        self.sum.encode(out);
        self.width.encode(out);
        self.height.encode(out);
        self.field.encode(out);
    }

    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        Ok(Model {
            month: u8::decode(input)?,
            demand: u8::decode(input)?,
            plants: u32::decode(input)?,
            served: u32::decode(input)?,
            sum: u64::decode(input)?,
            width: u32::decode(input)?,
            height: u32::decode(input)?,
            field: Vec::<u8>::decode(input)?,
        })
    }
}

/// The pages of both maps the instance holds, at cell resolution.
struct Pages {
    cells: (u32, u32),
    /// Per map, one flag per cell: the value is not 0.
    set: [Vec<bool>; 2],
    /// (map, page) whose values the instance does not hold as they are: never read, asked for without an answer,
    /// or listed by the change notice since they were read.
    stale: BTreeSet<(usize, u32)>,
}

impl Pages {
    fn new(cells: (u32, u32)) -> Pages {
        let count = cells.0 as usize * cells.1 as usize;
        let mut stale = BTreeSet::new();
        for map in 0..MAPS.len() {
            let mut page = 0;
            while grid_page_rect(page, cells).is_some() {
                stale.insert((map, page));
                page += 1;
            }
        }
        Pages { cells, set: [vec![false; count], vec![false; count]], stale }
    }

    /// Reads up to [`PAGES_PER_STEP`] stale pages, in map then page order; answers whether any page was read.
    fn refresh(&mut self, host: &mut dyn SimHost) -> bool {
        let wanted: Vec<(usize, u32)> = self.stale.iter().take(PAGES_PER_STEP).copied().collect();
        let mut read = false;
        for (map, page) in wanted {
            let Some(rect) = grid_page_rect(page, self.cells) else {
                self.stale.remove(&(map, page));
                continue;
            };
            if let QueryReply::GridRect(Some(data)) = host.query(&Query::GridRect { kind: MAPS[map], rect }) {
                self.fill(map, rect, &data);
                self.stale.remove(&(map, page));
                read = true;
            }
        }
        read
    }

    /// Copies one page's values into the cells it covers.
    fn fill(&mut self, map: usize, rect: CellRect, data: &GridData) {
        let shift = data.tract_shift();
        let tract = |cell: i32| u32::try_from(cell).unwrap_or(0) >> shift;
        let (x0, z0) = (tract(rect.x0), tract(rect.z0));
        for z in rect.z0..=rect.z1 {
            for x in rect.x0..=rect.x1 {
                let value = data.get_f32(tract(x) - x0, tract(z) - z0).unwrap_or(0.0);
                let at = z as usize * self.cells.0 as usize + x as usize;
                self.set[map][at] = value != 0.0;
            }
        }
    }

    fn complete(&self) -> bool {
        self.stale.is_empty()
    }
}

#[derive(Default)]
struct Heating {
    /// The city record was read into `model`.
    opened: bool,
    pages: Option<Pages>,
    /// Plant anchor cells by the building's saved key.
    plants: BTreeMap<u64, CellXZ>,
    plants_changed: bool,
    /// The field in force.
    model: Option<Model>,
}

thread_local! {
    static STATE: RefCell<Heating> = RefCell::new(Heating::default());
}

impl Heating {
    /// Reads the saved field once per city.
    fn open(&mut self, host: &mut dyn SimHost) {
        if !self.opened {
            self.opened = true;
            self.model = FIELD.get(host, Holder::City).and_then(|bytes| from_bytes::<Model>(&bytes).ok());
        }
    }

    fn step(&mut self, host: &mut dyn SimHost, month: u8) {
        self.open(host);
        let cells = host.city_cells();
        if self.pages.as_ref().is_none_or(|pages| pages.cells != cells) {
            self.pages = Some(Pages::new(cells));
        }
        let Some(pages) = self.pages.as_mut() else { return };
        let read = pages.refresh(host);
        if !pages.complete() {
            return;
        }
        let moved = self.model.as_ref().is_none_or(|model| model.month != month % 12);
        if !(read || moved || self.plants_changed) {
            return;
        }
        self.plants_changed = false;
        let model = compute(pages, &self.plants, month % 12);
        if self.model.as_ref() != Some(&model) {
            let bytes = to_bytes(&model);
            if let Err(error) = FIELD.set(host, Holder::City, &bytes) {
                host.log(&format!("the supply field is not saved: {error}"));
            }
            show(host, &model);
            self.model = Some(model);
        }
    }
}

/// The supply field of `pages` fed by `plants` in `month`.
fn compute(pages: &Pages, plants: &BTreeMap<u64, CellXZ>, month: u8) -> Model {
    let (width, height) = pages.cells;
    let (w, h) = (width as usize, height as usize);
    let demand = DEMAND[usize::from(month)];
    let mut field = vec![0u8; w * h];
    let mut distance = vec![u32::MAX; w * h];
    let powered = &pages.set[POWER];
    let zoned = &pages.set[ZONE];
    for cell in plants.values() {
        let (Ok(x), Ok(z)) = (usize::try_from(cell.x), usize::try_from(cell.z)) else { continue };
        if x >= w || z >= h || !powered[z * w + x] {
            continue;
        }
        let mut visited = vec![z * w + x];
        let mut queue = VecDeque::from([(x, z)]);
        distance[z * w + x] = 0;
        while let Some((x, z)) = queue.pop_front() {
            let at = z * w + x;
            let steps = distance[at];
            if zoned[at] {
                let supply = u32::from(demand).saturating_sub(FALLOFF.saturating_mul(steps)).max(1);
                field[at] = field[at].max(u8::try_from(supply).unwrap_or(u8::MAX));
            }
            let neighbours = [
                (z > 0).then(|| (x, z - 1)),
                (x + 1 < w).then(|| (x + 1, z)),
                (z + 1 < h).then(|| (x, z + 1)),
                (x > 0).then(|| (x - 1, z)),
            ];
            for (nx, nz) in neighbours.into_iter().flatten() {
                let next = nz * w + nx;
                if visited.len() < CAPACITY && powered[next] && distance[next] == u32::MAX {
                    distance[next] = steps + 1;
                    visited.push(next);
                    queue.push_back((nx, nz));
                }
            }
        }
        for at in visited {
            distance[at] = u32::MAX;
        }
    }
    let served = field.iter().filter(|supply| **supply > 0).count();
    Model {
        month,
        demand,
        plants: u32::try_from(plants.len()).unwrap_or(u32::MAX),
        served: u32::try_from(served).unwrap_or(u32::MAX),
        sum: field.iter().map(|supply| u64::from(*supply)).sum(),
        width,
        height,
        field,
    }
}

/// Publishes the model and paints the field.
fn show(host: &mut dyn SimHost, model: &Model) {
    let published = if model.field.len() > MODEL_FIELD_MAX {
        to_bytes(&Model { field: Vec::new(), ..model.clone() })
    } else {
        to_bytes(model)
    };
    host.command(Command::Interface(InterfaceCommand::Publish {
        interface: HEAT.to_owned(),
        major: MAJOR,
        bytes: published,
    }));
    if let Some(overlay) = overlay(model) {
        host.command(Command::Overlay(OverlayCommand::SetGridOverlay { id: OVERLAY_ID, overlay: Box::new(overlay) }));
    }
}

/// The overlay of a field; `None` for an empty city.
fn overlay(model: &Model) -> Option<GridOverlay> {
    let (width, height) = (model.width, model.height);
    if width == 0 || height == 0 {
        return None;
    }
    let span = [1u32, 2, 4, 8]
        .into_iter()
        .find(|span| width.div_ceil(*span) <= OVERLAY_SIDE && height.div_ceil(*span) <= OVERLAY_SIDE)
        .unwrap_or(8);
    let (across, down) = (width.div_ceil(span).min(OVERLAY_SIDE), height.div_ceil(span).min(OVERLAY_SIDE));
    let mut values = Vec::with_capacity((across * down) as usize);
    for oz in 0..down {
        for ox in 0..across {
            let mut most = 0u8;
            for z in oz * span..((oz + 1) * span).min(height) {
                for x in ox * span..((ox + 1) * span).min(width) {
                    most = most.max(model.field[(z * width + x) as usize]);
                }
            }
            values.push(if most == 0 { u8::MAX } else { u8::try_from((u32::from(most) - 1) * 8 / 255).unwrap_or(7) });
        }
    }
    Some(GridOverlay {
        origin: CellXZ { x: 0, z: 0 },
        width: u16::try_from(across).ok()?,
        height: u16::try_from(down).ok()?,
        cell_span: u8::try_from(span).ok()?,
        values,
        palette: PALETTE.to_vec(),
        opacity: OPACITY,
        order: 0,
    })
}

#[derive(Default)]
struct DistrictHeating;

impl Hooks for DistrictHeating {
    fn register(&self, r: &mut dyn Registrar) {
        r.system(SystemSpec { name: "heating", replaces: None });
        r.subscribe(Hook::SystemStep);
        r.subscribe(Hook::GridPagesChanged);
        r.subscribe(Hook::Month);
        r.subscribe(Hook::CityOpened);
        r.subscribe(Hook::CityClosed);
        r.object_handler(ObjectHandlerSpec {
            handler: PLANTS_HANDLER,
            kind: ObjectKind::Building,
            type_filter: Some(PLANT_TYPE),
            events: object_events::ALL,
        });
        FIELD.register(r);
    }

    /// Forgets the last city's pages and field and shows the saved field of this one. The plants stay: the host
    /// restores them through the object handler.
    fn city_opened(&self, host: &mut dyn SimHost) {
        STATE.with_borrow_mut(|state| {
            state.opened = false;
            state.pages = None;
            state.model = None;
            state.open(host);
            if let Some(model) = &state.model {
                show(host, model);
            }
        });
    }

    fn city_closed(&self, _host: &mut dyn SimHost) {
        STATE.with_borrow_mut(|state| *state = Heating::default());
    }

    fn object_changed(&self, _host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        if e.object_kind() != Some(ObjectKind::Building) || e.type_id != PLANT_TYPE {
            return;
        }
        STATE.with_borrow_mut(|state| {
            let changed = match e.change_kind() {
                Some(ChangeKind::Created | ChangeKind::Restored | ChangeKind::Updated) => {
                    state.plants.insert(e.key.saved, e.cell) != Some(e.cell)
                }
                Some(ChangeKind::Removed) => state.plants.remove(&e.key.saved).is_some(),
                None => false,
            };
            state.plants_changed |= changed;
        });
    }

    fn grid_pages_changed(&self, _host: &mut dyn SimHost, e: &mut GridPagesChangedEvent) {
        STATE.with_borrow_mut(|state| {
            let Some(pages) = state.pages.as_mut() else { return };
            for page in &e.pages {
                if let Some(map) = MAPS.iter().position(|kind| *kind == page.kind) {
                    pages.stale.insert((map, page.page));
                }
            }
        });
    }

    fn system_step(&self, host: &mut dyn SimHost, e: &mut SystemStepEvent) {
        STATE.with_borrow_mut(|state| state.step(host, e.date.month));
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let fee = STATE.with_borrow_mut(|state| {
            state.open(host);
            state.model.as_ref().map_or(0, |model| model.sum / FEE_DIVISOR)
        });
        let Ok(fee) = i64::try_from(fee) else { return };
        if fee > 0 {
            host.command(Command::Economy(EconomyCommand::PostLedger {
                transaction: LedgerTransaction {
                    line: "heating_fees".to_owned(),
                    entries: vec![
                        LedgerEntry { account: LedgerAccount::CityFunds, amount: fee },
                        LedgerEntry { account: LedgerAccount::Mod { name: "customers".to_owned() }, amount: -fee },
                    ],
                },
            }));
        }
    }
}

avenue_mod_api::export!(DistrictHeating);
