//! Packet 6.2c: district heating, an added system (an Extend) on paged grids. The guest is a real wasm package
//! (`tests/fixtures/district-heating`, public SDK only), built from its own crate and booted through `Mods::load`.
//! It reads the zone and power maps in pages of 16 × 16 cells (`Query::GridRect`), reads a page again only when the
//! page change notice (hook 79) lists it, learns its plants from the object handler (hook 78), owns the supply field,
//! saves it as a chunked city record, paints it as a grid overlay, bills it monthly through the ledger and publishes
//! it as the read model `utility.heat@1`.
//!
//! Every expected number is written again from the guest's crate docs, not from its code:
//! * demand by month (0 = January): 250, 230, 180, 120, 70, 40, 30, 40, 80, 140, 200, 240;
//! * a plant walks the powered cells from its anchor (side neighbours, at most 256 cells); a reached zoned cell at
//!   `d` walk steps gets `max(1, demand - 2 d)`;
//! * the fee is `sum / 100` simoleons, posted as `heating_fees`: city funds `+fee`, account `customers` `-fee`;
//! * overlay 1 covers the city from (0, 0) at one cell per cell (64 × 64 here); supply `s` is palette index
//!   `(s - 1) × 8 / 255`, no supply is 255;
//! * the read model and the saved record are: month `u8`, demand `u8`, plants `u32`, served `u32`, sum `u64`,
//!   width `u32`, height `u32`, field (`u32` length + bytes), little-endian.
//!
//! The test city: 64 × 64 cells. The zone map has one value per cell; the power map one per tract of 2 × 2 cells.
//! Powered: tracts (0..=20, 4), so cells x 0..=41, z 8..=9. Zoned: cells x 0..=41 on row z = 9. One plant at (8, 8).
//! The plant reaches all 84 powered cells; the served cells are (x, 9) at `|x - 8| + 1` steps.
//!
//! Overlay pixels come with packet 6.2b (overlay drawing): here the stored overlay is asserted.

use std::cell::RefCell;
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site_objects::ObjectChange;
use av_mods::{Mods, SavedRecord, Timing, WorldView, record_key};
use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
use avenue_mod_api::{
    CellRect, CellXZ, ChangeKind, Command, Date, EconomyCommand, GridData, GridOverlay, GridValueKind, Money,
    MonthEvent, ObjRef, ObjectKind, Query, QueryReply, SimGrid, TickEvent, ZoneType,
};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;

use crate::support::{load, paths};

const HEATING: &str = "district-heating";
const HEAT: &str = "utility.heat";
const PLANT_TYPE: u32 = 0x4845_4154;
const DEMAND: [u32; 12] = [250, 230, 180, 120, 70, 40, 30, 40, 80, 140, 200, 240];
const JANUARY: u8 = 0;
const JULY: u8 = 6;

const CELLS: u32 = 64;
const TRACTS: u32 = CELLS / 2;
const PLANT: CellXZ = CellXZ { x: 8, z: 8 };
/// The row of zoned cells, and the powered tracts' row.
const ZONED_ROW: u32 = 9;
const POWER_ROW: u32 = 4;

// ---------------------------------------------------------------------------------------------
// The guest, built for wasm32 from its own crate.
// ---------------------------------------------------------------------------------------------

fn fixture() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("tests/fixtures").join(HEATING)
}

fn guest_target() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../../target/heating-guest")
}

/// The guest's module, built once per test binary in the debug profile into `target/heating-guest`.
fn guest() -> &'static [u8] {
    static WASM: OnceLock<Vec<u8>> = OnceLock::new();
    WASM.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let status = std::process::Command::new(cargo)
            .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
            .arg(fixture().join("Cargo.toml"))
            .arg("--target-dir")
            .arg(guest_target())
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the guest builds");
        let path = guest_target().join("wasm32-unknown-unknown/debug/district_heating.wasm");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let digest = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        eprintln!("{HEATING}.wasm sha256 {digest} ({} bytes)", bytes.len());
        bytes
    })
}

/// Installs the package: the identity lines over the crate's `mod.toml`, and the module.
fn install(dir: &Path) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let fragment = std::fs::read_to_string(fixture().join("mod.toml")).expect("the guest has a manifest");
    let manifest = format!("id = \"{HEATING}\"\nname = \"{HEATING}\"\nversion = \"1.0.0\"\n{fragment}");
    let file = std::fs::File::create(mods_dir.join(format!("{HEATING}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, guest())] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

// ---------------------------------------------------------------------------------------------
// The city: two editable maps, answered whole (for the page watch) and by rectangle (counted).
// ---------------------------------------------------------------------------------------------

struct HeatCity {
    /// One value per cell.
    zone: RefCell<Vec<i8>>,
    /// One value per tract of 2 × 2 cells.
    power: RefCell<Vec<u8>>,
    /// Whether the maps are answered at all.
    answers: bool,
    /// Every `GridRect` asked for since the last `take_reads`.
    reads: RefCell<Vec<(SimGrid, CellRect)>>,
}

impl HeatCity {
    /// The documented test city.
    fn new() -> HeatCity {
        let city = HeatCity {
            zone: RefCell::new(vec![0; (CELLS * CELLS) as usize]),
            power: RefCell::new(vec![0; (TRACTS * TRACTS) as usize]),
            answers: true,
            reads: RefCell::new(Vec::new()),
        };
        for x in 0..=41 {
            city.set_zone(x, ZONED_ROW, 1);
        }
        for tract in 0..=20 {
            city.set_power(tract, POWER_ROW, 1);
        }
        city
    }

    /// A city whose maps the host cannot answer.
    fn unanswered() -> HeatCity {
        HeatCity { answers: false, ..HeatCity::new() }
    }

    fn set_zone(&self, x: u32, z: u32, value: i8) {
        self.zone.borrow_mut()[(z * CELLS + x) as usize] = value;
    }

    /// Sets the power tract `(x, z)` (cells `2x..=2x+1`, `2z..=2z+1`).
    fn set_power(&self, x: u32, z: u32, value: u8) {
        self.power.borrow_mut()[(z * TRACTS + x) as usize] = value;
    }

    fn take_reads(&self) -> Vec<(SimGrid, CellRect)> {
        std::mem::take(&mut *self.reads.borrow_mut())
    }

    /// The map `kind` as (tract shift, tracts a side, value kind, bytes).
    fn map(&self, kind: SimGrid) -> Option<(u8, u32, GridValueKind, Vec<u8>)> {
        match kind {
            SimGrid::Zone => {
                let bytes = self.zone.borrow().iter().map(|value| value.to_le_bytes()[0]).collect();
                Some((0, CELLS, GridValueKind::I8, bytes))
            }
            SimGrid::Power => Some((1, TRACTS, GridValueKind::U8, self.power.borrow().clone())),
            _ => None,
        }
    }

    /// The tracts of `kind` under `rect`, as a host answers `GridRect`.
    fn rect(&self, kind: SimGrid, rect: CellRect) -> Option<GridData> {
        let (shift, side, value, bytes) = self.map(kind)?;
        let (x0, z0, width, height) = GridData::tracts_of(rect, shift, (side, side))?;
        let mut out = Vec::new();
        for z in z0..z0 + height {
            for x in x0..x0 + width {
                out.push(bytes[(z * side + x) as usize]);
            }
        }
        GridData::new(width, height, shift, value, out)
    }
}

impl WorldView for HeatCity {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (CELLS, CELLS)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
    fn query(&self, q: &Query) -> QueryReply {
        match q {
            Query::Grid { kind } => {
                let whole = self.map(*kind).filter(|_| self.answers);
                QueryReply::Grid(
                    whole.and_then(|(shift, side, value, bytes)| GridData::new(side, side, shift, value, bytes)),
                )
            }
            Query::GridRect { kind, rect } => {
                self.reads.borrow_mut().push((*kind, *rect));
                QueryReply::GridRect(self.rect(*kind, *rect).filter(|_| self.answers))
            }
            _ => QueryReply::Unsupported,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The game's side.
// ---------------------------------------------------------------------------------------------

/// The package installed and on, loaded deterministic, its systems bound, a city opened with `records`.
fn boot(dir: &Path, world: &HeatCity, records: Vec<SavedRecord>) -> Mods {
    install(dir);
    let mut mods = load(dir, Vec::new(), &[HEATING], Timing::Deterministic);
    mods.bind_base_catalogue();
    let mut out = Vec::new();
    mods.notify_enabled(world, &mut out);
    mods.city_opened(records);
    mods.notify_city_opened(world, &mut out);
    assert!(mods.is_running(HEATING), "{:?} {:?}", mods.rows(), mods.problems());
    mods
}

/// The guest's calls all ran to their end: none was cut for fuel or time.
fn assert_never_cut(mods: &Mods) {
    let row = mods.rows().into_iter().find(|row| row.id.as_str() == HEATING).expect("a row");
    assert_eq!(row.stats.cuts, 0, "{:?}", mods.log_lines(HEATING));
}

/// A plant lot and its plant building at the documented cell.
fn build_plant(mods: &mut Mods, world: &HeatCity) {
    let mut out = Vec::new();
    for (kind, live) in [(ObjectKind::Lot, 100), (ObjectKind::Building, 101)] {
        let change = ObjectChange {
            kind,
            change: ChangeKind::Created,
            holder: ObjRef::from_raw(100),
            live: ObjRef::from_raw(live),
            type_id: PLANT_TYPE,
            cell: PLANT,
        };
        mods.object_changed(world, &change, &mut out);
    }
}

/// One simulator tick in `month`.
fn tick(mods: &mut Mods, world: &HeatCity, month: u8) {
    let date = Date { day_number: 0, day: 1, month, year: 2000 };
    let mut out = Vec::new();
    mods.tick(world, &mut TickEvent { date, speed: 1 }, f32::INFINITY, &mut out);
}

/// One monthly pass; the ledger transactions queued, each checked balanced and owned by the guest.
fn month(mods: &mut Mods, world: &HeatCity) -> Vec<LedgerTransaction> {
    let mut out = Vec::new();
    mods.month(world, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter()
        .filter_map(|order| match order.command {
            Command::Economy(EconomyCommand::PostLedger { transaction }) => {
                assert_eq!(order.owner.as_str(), HEATING);
                assert_eq!(transaction.check(), Ok(()));
                Some(transaction)
            }
            _ => None,
        })
        .collect()
}

fn fees_posted(fee: i64) -> LedgerTransaction {
    LedgerTransaction {
        line: "heating_fees".to_owned(),
        entries: vec![
            LedgerEntry { account: LedgerAccount::CityFunds, amount: fee },
            LedgerEntry { account: LedgerAccount::Mod { name: "customers".to_owned() }, amount: -fee },
        ],
    }
}

/// The read model `utility.heat@1`, decoded from its documented layout.
#[derive(Debug, PartialEq)]
struct Heat {
    month: u8,
    demand: u8,
    plants: u32,
    served: u32,
    sum: u64,
    width: u32,
    height: u32,
    field: Vec<u8>,
}

fn decode(bytes: &[u8]) -> Heat {
    let mut at = 0;
    let mut take = |n: usize| {
        let part = &bytes[at..at + n];
        at += n;
        part
    };
    let u32_of = |part: &[u8]| u32::from_le_bytes(part.try_into().expect("four bytes"));
    let (month, demand) = (take(1)[0], take(1)[0]);
    let (plants, served) = (u32_of(take(4)), u32_of(take(4)));
    let sum = u64::from_le_bytes(take(8).try_into().expect("eight bytes"));
    let (width, height) = (u32_of(take(4)), u32_of(take(4)));
    let length = u32_of(take(4)) as usize;
    let field = take(length).to_vec();
    assert_eq!(at, bytes.len(), "nothing follows the field");
    Heat { month, demand, plants, served, sum, width, height, field }
}

fn read_model_bytes(mods: &Mods) -> Option<Vec<u8>> {
    mods.interface_read_model(HEATING, HEAT, 1).map(|(_, bytes)| bytes.to_vec())
}

fn read_model(mods: &Mods) -> Heat {
    decode(&read_model_bytes(mods).expect("the guest publishes utility.heat@1"))
}

/// The guest's supply overlay as stored by the host.
fn overlay(mods: &Mods) -> GridOverlay {
    let mut held = mods.grid_overlays().filter(|held| held.mod_id.as_str() == HEATING);
    let first = held.next().expect("the guest sets its overlay");
    assert!(held.next().is_none(), "one overlay");
    assert_eq!(first.id, 1);
    first.overlay.clone()
}

/// The documented supply of a served cell `x` of the zoned row in `month`.
fn supply(month: u8, x: u32) -> u8 {
    let steps = x.abs_diff(PLANT.x as u32) + 1;
    u8::try_from(DEMAND[usize::from(month)].saturating_sub(2 * steps).max(1)).expect("a byte")
}

/// The documented field when the cells `xs` of the zoned row are served.
fn expected_field(month: u8, xs: RangeInclusive<u32>) -> Vec<u8> {
    let mut field = vec![0; (CELLS * CELLS) as usize];
    for x in xs {
        field[(ZONED_ROW * CELLS + x) as usize] = supply(month, x);
    }
    field
}

fn sum(field: &[u8]) -> u64 {
    field.iter().map(|supply| u64::from(*supply)).sum()
}

/// The cells of the 16 × 16 page that holds the cell `(x, z)`: what the guest asks `GridRect` for.
fn page_rect(x: i32, z: i32) -> CellRect {
    let (px, pz) = (x / 16 * 16, z / 16 * 16);
    CellRect { x0: px, z0: pz, x1: px + 15, z1: pz + 15 }
}

// ---------------------------------------------------------------------------------------------
// The proofs.
// ---------------------------------------------------------------------------------------------

/// Behaviour: the same city in January and in July: the January field is exactly the documented one (42 served
/// cells, sum 9222), July's too (sum 382), and the January sum is the larger. The overlay holds the field's palette
/// indices (255 where there is no supply) and follows the season. Moving the month reads no page again.
/// Why: 6.2c: an added system owns a supply field that depends on the season and is shown.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn winter_supply_exceeds_summer_supply() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = HeatCity::new();
    let mut mods = boot(dir.path(), &world, Vec::new());
    build_plant(&mut mods, &world);
    tick(&mut mods, &world, JANUARY);
    tick(&mut mods, &world, JANUARY);
    let january = read_model(&mods);
    assert_eq!(
        (january.month, january.demand, january.plants, january.served, january.width, january.height),
        (JANUARY, 250, 1, 42, CELLS, CELLS)
    );
    assert_eq!(january.field, expected_field(JANUARY, 0..=41));
    assert_eq!(january.sum, sum(&january.field));
    assert_eq!(january.sum, 9222);
    let shown = overlay(&mods);
    assert_eq!((shown.origin, shown.width, shown.height, shown.cell_span), (CellXZ { x: 0, z: 0 }, 64, 64, 1));
    let index = |supply: u8| if supply == 0 { 255 } else { ((u32::from(supply) - 1) * 8 / 255) as u8 };
    assert_eq!(shown.values, january.field.iter().map(|s| index(*s)).collect::<Vec<u8>>());
    assert_eq!(shown.values[(ZONED_ROW * CELLS + 8) as usize], 7, "248 is the darkest colour");

    world.take_reads();
    tick(&mut mods, &world, JULY);
    tick(&mut mods, &world, JULY);
    assert_eq!(world.take_reads(), [], "the season reads no page again");
    let july = read_model(&mods);
    assert_eq!((july.month, july.demand, july.served), (JULY, 30, 42));
    assert_eq!(july.field, expected_field(JULY, 0..=41));
    assert_eq!(july.sum, 382);
    assert!(january.sum > july.sum, "winter {} > summer {}", january.sum, july.sum);
    assert_eq!(overlay(&mods).values, july.field.iter().map(|s| index(*s)).collect::<Vec<u8>>());
    assert_never_cut(&mods);
}

/// Behaviour: the first step reads every page of both maps once (16 pages each); quiet ticks read nothing. Cutting
/// the power of tract (20, 4) (cells 40..=41 × 8..=9, page 2) makes the next tick read exactly that page of the
/// power map, and the field loses cells 40 and 41. Unzoning cell (0, 9) (page 0) and powering tract (10, 20)
/// (page 9) reads exactly those two pages.
/// Why: 6.2c: a paged grid consumer reads again only what hook 79 lists.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn only_changed_pages_are_requeried() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = HeatCity::new();
    let mut mods = boot(dir.path(), &world, Vec::new());
    build_plant(&mut mods, &world);
    tick(&mut mods, &world, JANUARY);
    let first = world.take_reads();
    assert_eq!(first.len(), 32, "every page of both maps once");
    assert_eq!(first.iter().filter(|(kind, _)| *kind == SimGrid::Power).count(), 16);
    tick(&mut mods, &world, JANUARY);
    tick(&mut mods, &world, JANUARY);
    assert_eq!(world.take_reads(), [], "nothing changed, nothing is read");

    world.set_power(20, POWER_ROW, 0);
    tick(&mut mods, &world, JANUARY);
    assert_eq!(world.take_reads(), [(SimGrid::Power, page_rect(40, 8))], "one page touched, one page read");
    tick(&mut mods, &world, JANUARY);
    assert_eq!(world.take_reads(), []);
    assert_eq!(read_model(&mods).field, expected_field(JANUARY, 0..=39));

    world.set_zone(0, ZONED_ROW, 0);
    world.set_power(10, 20, 1);
    tick(&mut mods, &world, JANUARY);
    let mut reads = world.take_reads();
    reads.sort_by_key(|(kind, rect)| (format!("{kind:?}"), rect.z0, rect.x0));
    assert_eq!(reads, [(SimGrid::Power, page_rect(20, 40)), (SimGrid::Zone, page_rect(0, 9))], "two pages touched");
    tick(&mut mods, &world, JANUARY);
    assert_eq!(read_model(&mods).field, expected_field(JANUARY, 1..=39));
    assert_never_cut(&mods);
}

/// Behaviour: the January field is saved in the guest's city record; a city opened again from that record, whose
/// maps the host cannot answer (so nothing can be computed again), publishes a read model byte-equal to the one
/// before the save, shows the same overlay and bills the same fee. The same city opened without the record has no
/// field, no read model and no fee.
/// Why: 6.2c: the supply field lives in a chunked attachment on `Holder::City`, not in the instance.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn field_survives_save_reload() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = HeatCity::new();
    let mut mods = boot(dir.path(), &world, Vec::new());
    build_plant(&mut mods, &world);
    tick(&mut mods, &world, JANUARY);
    tick(&mut mods, &world, JANUARY);
    let saved_model = read_model_bytes(&mods).expect("a read model");
    assert_eq!(decode(&saved_model).field, expected_field(JANUARY, 0..=41));
    let saved_overlay = overlay(&mods);
    let records = mods.city_saving();
    let record = records.iter().find(|record| record.key == record_key(HEATING)).expect("the guest's record");
    assert!(record.bytes.len() > (CELLS * CELLS) as usize, "the record holds the whole field");

    let reopened_dir = tempfile::tempdir().expect("a temp folder");
    let blind = HeatCity::unanswered();
    let mut reopened = boot(reopened_dir.path(), &blind, records);
    tick(&mut reopened, &blind, JANUARY);
    tick(&mut reopened, &blind, JANUARY);
    assert!(!blind.take_reads().is_empty(), "the guest asked for the maps and got nothing");
    assert_eq!(read_model_bytes(&reopened), Some(saved_model), "the field is byte-equal");
    assert_eq!(overlay(&reopened), saved_overlay);
    assert_eq!(month(&mut reopened, &blind), [fees_posted(92)]);

    let fresh_dir = tempfile::tempdir().expect("a temp folder");
    let mut fresh = boot(fresh_dir.path(), &blind, Vec::new());
    tick(&mut fresh, &blind, JANUARY);
    tick(&mut fresh, &blind, JANUARY);
    assert_eq!(read_model_bytes(&fresh), None);
    assert_eq!(fresh.grid_overlays().count(), 0);
    assert_eq!(month(&mut fresh, &blind), []);
    assert_never_cut(&mods);
    assert_never_cut(&reopened);
}

/// Behaviour: before any plant the month posts nothing. With the plant, the January field (sum 9222) bills 92 and
/// the July field (sum 382) bills 3, each as one balanced `heating_fees` transaction that moves the city funds by
/// exactly the fee.
/// Why: 6.2c: the system moves money only through the 6.1d ledger, by its documented amount.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn fees_move_city_funds_by_the_documented_amount() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let world = HeatCity::new();
    let mut mods = boot(dir.path(), &world, Vec::new());
    tick(&mut mods, &world, JANUARY);
    tick(&mut mods, &world, JANUARY);
    assert_eq!(read_model(&mods).sum, 0, "no plant, no supply");
    assert_eq!(month(&mut mods, &world), [], "no supply, no fee");

    build_plant(&mut mods, &world);
    tick(&mut mods, &world, JANUARY);
    tick(&mut mods, &world, JANUARY);
    let january = month(&mut mods, &world);
    let fee = i64::try_from(sum(&expected_field(JANUARY, 0..=41)) / 100).expect("a fee");
    assert_eq!(fee, 92);
    assert_eq!(january, [fees_posted(fee)]);
    assert_eq!(january[0].city_amount(), 92, "the city funds move by the fee");

    tick(&mut mods, &world, JULY);
    let july = month(&mut mods, &world);
    assert_eq!(sum(&expected_field(JULY, 0..=41)) / 100, 3);
    assert_eq!(july, [fees_posted(3)]);
    assert_eq!(july[0].city_amount(), 3);
    assert_never_cut(&mods);
}
