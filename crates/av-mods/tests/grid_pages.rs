//! The grid page change notice (API 1.3, hook 79, `runtime/grid_pages.rs`): a mod that read a map and listens is
//! told, at the start of the next tick, which pages of 16×16 cells of it changed, and only those; a game whose mods
//! do not listen reads and keeps nothing for it.

use std::cell::{Cell, RefCell};

use av_mods::{Linked, Mods, Timing, WorldView};
use avenue_mod_api::{
    CellRect, CellXZ, Date, GridData, GridPagesChangedEvent, GridValueKind, Hook, Hooks, Money, ObjRef, Query,
    QueryReply, Registrar, SimGrid, SimHost, TickEvent, ZoneType,
};

use super::support::{entry, load, note, take_journal};

/// The city's side in cells; the power map has one value per tract of 2×2 cells.
const CELLS: u32 = 64;
const TRACTS: u32 = CELLS / 2;

/// A city whose power map can be edited between ticks, counting the whole-map reads it answers.
struct Paged {
    power: RefCell<Vec<u8>>,
    whole_reads: Cell<u32>,
}

impl Paged {
    fn new() -> Paged {
        Paged { power: RefCell::new(vec![0; (TRACTS * TRACTS) as usize]), whole_reads: Cell::new(0) }
    }

    /// Sets the power tract `(x, z)` (cells `2x..=2x+1`, `2z..=2z+1`).
    fn set(&self, x: u32, z: u32, value: u8) {
        self.power.borrow_mut()[(z * TRACTS + x) as usize] = value;
    }
}

impl WorldView for Paged {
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
            Query::Grid { kind: SimGrid::Power } => {
                self.whole_reads.set(self.whole_reads.get() + 1);
                QueryReply::Grid(GridData::new(TRACTS, TRACTS, 1, GridValueKind::U8, self.power.borrow().clone()))
            }
            _ => QueryReply::Unsupported,
        }
    }
}

thread_local! {
    static NOW: Cell<u32> = const { Cell::new(0) };
}

/// Reads one page of the power map on every `Tick`.
fn read_power(host: &mut dyn SimHost) {
    host.query(&Query::GridRect { kind: SimGrid::Power, rect: CellRect { x0: 0, z0: 0, x1: 15, z1: 15 } });
}

/// Reads the power map and journals each page notice as `t<tick> r<revision> [<map>:<page>, ...]`.
#[derive(Default)]
struct Listener;

impl Hooks for Listener {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::GridPagesChanged);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        read_power(host);
    }
    fn grid_pages_changed(&self, _host: &mut dyn SimHost, e: &mut GridPagesChangedEvent) {
        let pages: Vec<String> = e.pages.iter().map(|p| format!("{:?}:{}", p.kind, p.page)).collect();
        note(format!("t{} r{} [{}]", NOW.with(Cell::get), e.revision, pages.join(", ")));
    }
}

/// Reads the power map and listens to nothing else.
#[derive(Default)]
struct Reader;

impl Hooks for Reader {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        read_power(host);
    }
}

fn start(id: &'static str, entry: fn() -> avenue_mod_api::NativeMod) -> (tempfile::TempDir, Mods) {
    let dir = tempfile::tempdir().expect("a temp folder");
    take_journal();
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
         capabilities = [\"sim-read\"]\n[native]\nbuild = \"test\"\n"
    )
    .leak();
    let mods = load(dir.path(), vec![Linked { locales: &[], manifest, entry }], &[id], Timing::Deterministic);
    assert!(mods.problems().is_empty(), "{:?}", mods.problems());
    assert_eq!(mods.load_order().len(), 1, "{:?}", mods.rows());
    (dir, mods)
}

fn tick(mods: &mut Mods, world: &Paged, n: u32) -> Vec<String> {
    NOW.with(|now| now.set(n));
    let mut out = Vec::new();
    mods.tick(world, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
    take_journal()
}

/// Behaviour: a listener that read the power map is told nothing while nothing changes; after one tract changes
/// it is told exactly that tract's page, once, at the start of the next tick; two tracts in two pages are two
/// pages, sorted, under the next revision. A change made after the read but before the first notice is reported.
/// Why: 6.2a: the notice is what lets a mod read again only what changed, so it must list the touched pages and
/// nothing else.
#[test]
fn grid_pages_changed_lists_only_touched_pages() {
    let (_dir, mut mods) = start("heating", entry::<Listener>);
    let world = Paged::new();
    assert!(tick(&mut mods, &world, 1).is_empty(), "the first read only keeps a copy");
    // Tract (20, 9) is cells 40..=41 × 18..=19: page 2 of row 1, and the city is 4 pages across.
    world.set(20, 9, 7);
    assert_eq!(tick(&mut mods, &world, 2), ["t2 r1 [Power:6]"]);
    assert!(tick(&mut mods, &world, 3).is_empty(), "nothing changed since");
    world.set(0, 0, 1);
    world.set(31, 31, 1);
    assert_eq!(tick(&mut mods, &world, 4), ["t4 r2 [Power:0, Power:15]"]);
}

/// Behaviour: a mod that reads the power map every tick but does not listen to hook 79 costs no whole-map read and
/// gets no notice, however the map changes.
/// Why: 6.2a: the comparison is paid for only while a mod listens; a game without listeners is unchanged.
#[test]
fn without_a_listener_no_map_is_read_or_compared() {
    let (_dir, mut mods) = start("reader", entry::<Reader>);
    let world = Paged::new();
    for n in 1..=3 {
        world.set(n, n, 9);
        assert!(tick(&mut mods, &world, n).is_empty());
    }
    assert_eq!(world.whole_reads.get(), 0, "no whole map was read for the notice");
}

/// The side in cells of a city whose maps are too big to read whole: a one-byte-per-cell map of it is 1 MiB, past
/// `MAX_GRID_BYTES` (256 KiB), so `Query::Grid` answers nothing and only `Query::GridRect` reads it.
const BIG: u32 = 1024;

/// The most `GridRect` reads the watch makes in one tick (`grid_pages::BLOCKS_PER_TICK`), each of at most 256×256
/// cells (`GRID_PAGE_CELLS`).
const BLOCKS_PER_TICK: usize = 4;

/// A city of [`BIG`] cells a side whose land value map (one byte per cell) can be edited between ticks. It answers
/// only `GridRect` for it, as the game does past the grid answer cap, and records every read.
struct Giant {
    values: RefCell<Vec<u8>>,
    whole_reads: Cell<u32>,
    rects: RefCell<Vec<CellRect>>,
}

impl Giant {
    fn new() -> Giant {
        Giant {
            values: RefCell::new(vec![0; (BIG * BIG) as usize]),
            whole_reads: Cell::new(0),
            rects: RefCell::new(Vec::new()),
        }
    }

    fn set(&self, x: u32, z: u32, value: u8) {
        self.values.borrow_mut()[(z * BIG + x) as usize] = value;
    }
}

impl WorldView for Giant {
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
        (BIG, BIG)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
    fn query(&self, q: &Query) -> QueryReply {
        match q {
            Query::Grid { kind: SimGrid::LandValue } => {
                self.whole_reads.set(self.whole_reads.get() + 1);
                QueryReply::Grid(None)
            }
            Query::GridRect { kind: SimGrid::LandValue, rect } => {
                self.rects.borrow_mut().push(*rect);
                let side = |first: i32, last: i32| i64::from(last) - i64::from(first) + 1;
                if side(rect.x0, rect.x1) > 256 || side(rect.z0, rect.z1) > 256 {
                    return QueryReply::TooLarge;
                }
                let clip = |c: i32| u32::try_from(c.max(0)).unwrap_or(0).min(BIG - 1);
                let (x0, z0, x1, z1) = (clip(rect.x0), clip(rect.z0), clip(rect.x1), clip(rect.z1));
                let values = self.values.borrow();
                let mut bytes = Vec::new();
                for z in z0..=z1 {
                    bytes.extend_from_slice(&values[(z * BIG + x0) as usize..=(z * BIG + x1) as usize]);
                }
                QueryReply::GridRect(GridData::new(x1 - x0 + 1, z1 - z0 + 1, 0, GridValueKind::U8, bytes))
            }
            _ => QueryReply::Unsupported,
        }
    }
}

/// Reads the first page of the land value map on every `Tick`.
fn read_land_value(host: &mut dyn SimHost) {
    host.query(&Query::GridRect { kind: SimGrid::LandValue, rect: CellRect { x0: 0, z0: 0, x1: 15, z1: 15 } });
}

/// Reads the first land value page and journals each page notice as `<map>:<page>`, one line per page.
#[derive(Default)]
struct GiantListener;

impl Hooks for GiantListener {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
        r.subscribe(Hook::GridPagesChanged);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        read_land_value(host);
    }
    fn grid_pages_changed(&self, _host: &mut dyn SimHost, e: &mut GridPagesChangedEvent) {
        for page in &e.pages {
            note(format!("{:?}:{}", page.kind, page.page));
        }
    }
}

/// Reads the first land value page and listens to nothing else.
#[derive(Default)]
struct GiantReader;

impl Hooks for GiantReader {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
    }
    fn tick(&self, host: &mut dyn SimHost, _e: &mut TickEvent) {
        read_land_value(host);
    }
}

/// One tick of the giant city: the notices it journaled and the rectangles the world was asked for in it.
fn giant_tick(mods: &mut Mods, world: &Giant) -> (Vec<String>, Vec<CellRect>) {
    world.rects.borrow_mut().clear();
    let mut out = Vec::new();
    mods.tick(world, &mut TickEvent { date: Date::default(), speed: 1 }, f32::INFINITY, &mut out);
    (take_journal(), world.rects.take())
}

/// The ticks one full comparison of the giant map takes: 16 blocks of 256×256 cells, [`BLOCKS_PER_TICK`] a tick.
const SWEEP: usize = ((BIG / 256) * (BIG / 256)) as usize / BLOCKS_PER_TICK;

/// Behaviour: on a city whose map is too big for a whole read, a listener that read the map is told, within one
/// sweep of the map, exactly the pages holding a changed cell, each once; nothing while nothing changes. A change
/// made after the read and before the first notice is reported. Every tick the watch asks the world for at most
/// [`BLOCKS_PER_TICK`] rectangles of at most 256×256 cells (besides the mod's own one page read), and it asks for
/// the whole map once only, to learn that it cannot have it.
/// Why: the notice must work on big cities too (a mod reading pages of one would otherwise keep a stale picture),
/// and the comparison must cost a bounded amount per tick however big the city is.
#[test]
fn a_map_too_big_to_read_whole_reports_exactly_the_touched_pages() {
    let (_dir, mut mods) = start("giant-heating", entry::<GiantListener>);
    let world = Giant::new();
    let own_read = CellRect { x0: 0, z0: 0, x1: 15, z1: 15 };
    let mut ticks = Vec::new();
    ticks.push(giant_tick(&mut mods, &world));
    // Cell (3, 3) is in the page the mod read: changed before the watch's first sweep came by.
    world.set(3, 3, 1);
    for _ in 0..2 * SWEEP {
        ticks.push(giant_tick(&mut mods, &world));
    }
    let first: Vec<String> = ticks.iter().flat_map(|(notes, _)| notes.clone()).collect();
    assert_eq!(first, ["LandValue:0"], "the change after the read, once; the first copies report nothing");

    // Pages: the city is 64 pages across. (600, 300) is page 18 * 64 + 37; (1023, 1023) is the last page; the two
    // cells of (40..=41, 18) share page 1 * 64 + 2.
    world.set(600, 300, 5);
    world.set(1023, 1023, 5);
    world.set(40, 18, 5);
    world.set(41, 18, 5);
    let mut later = Vec::new();
    for _ in 0..SWEEP {
        later.push(giant_tick(&mut mods, &world));
    }
    let mut pages: Vec<String> = later.iter().flat_map(|(notes, _)| notes.clone()).collect();
    pages.sort();
    assert_eq!(pages, ["LandValue:1189", "LandValue:4095", "LandValue:66"], "within one sweep, each page once");
    for _ in 0..2 * SWEEP {
        let (notes, rects) = giant_tick(&mut mods, &world);
        assert!(notes.is_empty(), "nothing changed since: {notes:?}");
        ticks.push((notes, rects));
    }

    ticks.extend(later);
    for (n, (_, rects)) in ticks.iter().enumerate() {
        let watch: Vec<&CellRect> = rects.iter().filter(|r| **r != own_read).collect();
        assert!(watch.len() <= BLOCKS_PER_TICK, "tick {n}: {} watch reads", watch.len());
        for rect in watch {
            assert!(rect.x1 - rect.x0 < 256 && rect.z1 - rect.z0 < 256, "tick {n}: {rect:?} is one block");
        }
    }
    assert!(world.whole_reads.get() <= 1, "the whole map is asked for once: {}", world.whole_reads.get());
}

/// Behaviour: on the same giant city, a mod that reads a page every tick but does not listen to hook 79 makes the
/// world answer only its own reads: no block of the map is read for the notice and no notice comes.
/// Why: the comparison is paid for only while a mod listens.
#[test]
fn without_a_listener_a_giant_map_is_not_read() {
    let (_dir, mut mods) = start("giant-reader", entry::<GiantReader>);
    let world = Giant::new();
    for n in 1..=SWEEP as u32 + 2 {
        world.set(n, n, 9);
        let (notes, rects) = giant_tick(&mut mods, &world);
        assert!(notes.is_empty());
        assert_eq!(rects, [CellRect { x0: 0, z0: 0, x1: 15, z1: 15 }], "only the mod's own read");
    }
    assert_eq!(world.whole_reads.get(), 0);
}
