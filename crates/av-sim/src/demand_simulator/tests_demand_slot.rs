//! Tests for the `economy.demand@1` seam of the tax and economy modifier update: a wasm mod that owns the slot
//! answers the modifiers (checked by the slot's rules), an unowned slot keeps the original update bit for bit, a
//! delegation runs it once, and an owner that faults pauses the update and keeps the last committed modifiers.
//!
//! The owner is a real wasm package loaded by `av_mods` and bound against the game's system catalogue; the module and
//! its zip are written here byte by byte (av-sim has no text-to-wasm or zip dependency).
use super::*;
use ::av_lib::demand::Demand;
use ::av_networks::fakes::{FakeApplicationInterface, FakeNationInterface, Val};
use av_iface::prelude::{Ctx, enter};
use av_iface::{ApplicationInterface, DateInterface, HistoryWarehouseInterface, NationInterface, SimulatorInterface};
use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site_slots::economy_demand_system;
use av_mods::{
    ChoiceStore, Choices, Disabled, LoadOptions, ModId, ModPaths, ModStatus, Mods, RunState, Timing, WorldView,
    run_inline,
};
use av_testkit::api::{FakeHistoryWarehouseInterface, FakeOrdinanceSimulatorInterface, FakeSimulatorInterface};
use avenue_mod_api::provider::economy::economy_decl;
use avenue_mod_api::provider::schema::{DemandAnswer, DemandBlockAnswer, DemandModifiersReply, ProviderReply};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{CellXZ, Date, Hook, Money, ObjRef, ZoneType};
use std::sync::{Mutex, MutexGuard};

/// One test at a time installs a site session (the site's `ACTIVE` flag is process-wide).
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

// --- The fixture of the original update (as in `tests_links_tax`) ------------------------------

const TODAY: u32 = 5000;

/// Today's date.
struct Clock;
impl Object for Clock {}
impl FakeSimulatorInterface for Clock {
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(framework::date::SharedDate::new_rc(TODAY))
    }
}

/// How many history reads were made.
type HistoryReads = Rc<Cell<usize>>;

/// A history whose maximum for the history key `0xaabaaa9f + i` is 50 * (i + 1), minimum 7777 and average 8888.
/// Counts the reads.
struct History(HistoryReads);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn get_min_max_average(
        &self,
        value: u32,
        _date: &dyn DateInterface,
        _date2: &dyn DateInterface,
        out_x: &mut f32,
        out_y: &mut f32,
        out_z: &mut f32,
    ) -> bool {
        self.0.set(self.0.get() + 1);
        *out_x = 7777.0;
        *out_y = 50.0 * f32::from(u16::try_from(value - 0xaaba_aa9f + 1).unwrap());
        *out_z = 8888.0;
        true
    }
}

/// Ordinance factors: 0.5 for the first demand's ordinance id, 1 for every other.
struct Laws;
impl Object for Laws {}
impl FakeOrdinanceSimulatorInterface for Laws {
    fn get_cumulative_factor(&self, id: u32, index: u32) -> f32 {
        assert_eq!(index, 0);
        if id == 0x2a65_1010 { 0.5 } else { 1.0 }
    }
}

fn identity_curve() -> ResponseCurve {
    let mut c = ResponseCurve::new();
    for (x, y) in [(0.0f32, 0.0f32), (1000.0, 1000.0)] {
        c.data.push(ResponseCurve_ResponseCurveData { x, y, ..Default::default() });
    }
    c.count = 2;
    c
}

/// The simulator with the twelve tax blocks' demands, the world around it, and the history read count.
struct Fixture {
    t: Rc<DemandSimulator>,
    /// The twelve tax block demands, in block order.
    blocks: Vec<Rc<Demand>>,
    reads: HistoryReads,
}

/// The `tests_links_tax` world: neutral tax rate 5 (identity curve of supply 5), identity tax curve, ordinance
/// factor 0.5 on the first block, stored economy modifiers 100 (CO) and 1000 (I), and a nation answering
/// (type >> 8) * 0.5. The caller has entered a context.
fn fixture() -> Fixture {
    let t = DemandSimulator::new();
    let mut all = Vec::new();
    for id in [0x1001, 0x3001, 0x4001].into_iter().chain(TAX_BLOCKS.iter().map(|b| b.1)) {
        let d = Demand::gzcom_create();
        DemandInterface::set_id(&*d, id);
        *d.message_server.borrow_mut() = Some(framework::message2::MessageServer2::new());
        let i: Rc<dyn DemandInterface> = d.clone();
        t.add_demand_to_simulator(Some(i));
        all.push(d);
    }
    all[0].supply_value.set(5.0);
    t.st.borrow_mut().curve_138 = Some(Box::new(identity_curve()));
    t.st.borrow_mut().curve_140 = Some(Box::new(identity_curve()));
    *t.ordinance_sim.borrow_mut() = Some(Rc::new(Laws));
    t.set_economy_modifiers([100.0, 1000.0, 0.0, 0.0]);
    let nation = FakeNationInterface::new("nation");
    nation.on("GetEconomyModifier", |c| {
        c.ret = Val::from(f32::from(u16::try_from(c.int(0) >> 8).unwrap()) * 0.5);
    });
    let app = FakeApplicationInterface::new("app");
    app.ret("GetNation", Val::obj(nation.clone() as Rc<dyn NationInterface>));
    let reads: HistoryReads = Rc::default();
    ctx().set_app(Some(app.clone() as Rc<dyn ApplicationInterface>));
    ctx().set_simulator(Some(Rc::new(Clock) as Rc<dyn SimulatorInterface>));
    ctx().set_history_warehouse(Some(Rc::new(History(reads.clone())) as Rc<dyn HistoryWarehouseInterface>));
    Fixture { t, blocks: all.split_off(3), reads }
}

/// The original update's modifiers in this world (the expected values of `tests_links_tax`), (tax, economy) per
/// block: tax = k + (factor - 1) for block k - 1, economy = nation (+ stored).
fn vanilla_modifiers() -> Vec<(f32, f32)> {
    let economy: [f32; 12] = [
        8.0,
        8.0,
        8.0,
        24.5,
        24.5,
        24.5,
        100.0 + 25.5,
        100.0 + 25.5,
        1000.0 + 32.5,
        1000.0 + 33.0,
        1000.0 + 33.5,
        1000.0 + 34.0,
    ];
    (0..12u16)
        .map(|i| {
            let k = f32::from(i + 1);
            let law = if i == 0 { 0.5f32 + -1.0f32 } else { 0.0 };
            (k + law, economy[usize::from(i)])
        })
        .collect()
}

impl Fixture {
    /// Every block's (tax, economy) modifiers.
    fn modifiers(&self) -> Vec<(f32, f32)> {
        self.blocks.iter().map(|d| (d.tax_modifier.get(), d.economy_modifier.get())).collect()
    }

    /// Sets every block's modifiers to a committed value that no update in this world gives.
    fn commit_previous(&self) -> Vec<(f32, f32)> {
        for d in &self.blocks {
            d.set_tax_modifier(0.125);
            d.set_economy_modifier(-0.375);
        }
        self.modifiers()
    }
}

// --- The owner: a wasm module answering the provider frame ---------------------------------------

/// How the owner guest answers the provider frame.
#[derive(Clone, Copy)]
enum Reply {
    /// [`owner_answer`].
    Values,
    /// A delegation to the game.
    Delegate,
    /// [`owner_answer`] with the first two demand ids swapped: it decodes but breaks the slot's order rule.
    Swapped,
    /// A trap.
    Trap,
}

/// The owner's tax modifier of block `i`, in milli: 1500 for the first block (0x1010), -250 * i for the others.
fn tax_milli(i: usize) -> i32 {
    if i == 0 { 1_500 } else { -250 * i32::try_from(i).unwrap() }
}

/// The owner's economy modifier of block `i`, in milli: 500 * i - 3000.
fn economy_milli(i: usize) -> i32 {
    500 * i32::try_from(i).unwrap() - 3_000
}

/// The owner's values: one per tax block, naming the block's demand, in block order.
fn owner_answer() -> DemandModifiersReply {
    let values = TAX_BLOCKS
        .iter()
        .enumerate()
        .map(|(i, block)| DemandBlockAnswer {
            demand: block.1,
            tax_modifier_milli: tax_milli(i),
            economy_modifier_milli: economy_milli(i),
        })
        .collect();
    DemandModifiersReply { kind: DemandAnswer::Values, values }
}

fn uleb(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let byte = u8::try_from(v & 0x7f).unwrap();
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn sleb(mut v: i64, out: &mut Vec<u8>) {
    loop {
        let byte = u8::try_from(v & 0x7f).unwrap();
        v >>= 7;
        if (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn len_of<T>(items: &[T]) -> u64 {
    u64::try_from(items.len()).unwrap()
}

/// A vector: its count, then its items.
fn vector(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(len_of(items), &mut out);
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn name(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(len_of(text.as_bytes()), &mut out);
    out.extend_from_slice(text.as_bytes());
    out
}

fn section(id: u8, content: &[u8], out: &mut Vec<u8>) {
    out.push(id);
    uleb(len_of(content), out);
    out.extend_from_slice(content);
}

fn i32_const(v: i64, out: &mut Vec<u8>) {
    out.push(0x41);
    sleb(v, out);
}

fn i64_const(v: i64, out: &mut Vec<u8>) {
    out.push(0x42);
    sleb(v, out);
}

/// A function body without locals.
fn body(code: &[u8]) -> Vec<u8> {
    let mut func = vec![0x00];
    func.extend_from_slice(code);
    func.push(0x0b);
    let mut out = Vec::new();
    uleb(len_of(&func), &mut out);
    out.extend(func);
    out
}

/// An active data segment of memory 0 at `at`.
fn segment(at: i64, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00];
    i32_const(at, &mut out);
    out.push(0x0b);
    uleb(len_of(bytes), &mut out);
    out.extend_from_slice(bytes);
    out
}

const I32: u8 = 0x7f;
const I64: u8 = 0x7e;

fn func_type(params: &[u8], results: &[u8]) -> Vec<u8> {
    let mut out = vec![0x60];
    uleb(len_of(params), &mut out);
    out.extend_from_slice(params);
    uleb(len_of(results), &mut out);
    out.extend_from_slice(results);
    out
}

/// A compiled API 1.3 module that replaces `economy.demand@1` with the system `housing` and declares the economy
/// provider (no columns, as the SDK does). On the provider hook it copies the request's 68-byte header into its
/// reply, sets the reply op and the payload length, and answers `reply`; every other hook answers nothing.
fn owner_module(reply: Reply) -> Vec<u8> {
    const REQUEST_AT: i64 = 16_384;
    const HEADER: i64 = 68;
    let system = [to_bytes(&"housing".to_owned()), to_bytes(&"economy.demand@1".to_owned())].concat();
    let provider = to_bytes(&economy_decl());
    let payload = match reply {
        Reply::Values | Reply::Trap => to_bytes(&owner_answer()),
        Reply::Delegate => to_bytes(&DemandModifiersReply { kind: DemandAnswer::Delegate, values: Vec::new() }),
        Reply::Swapped => {
            let mut swapped = owner_answer();
            let first = swapped.values[0].demand;
            swapped.values[0].demand = swapped.values[1].demand;
            swapped.values[1].demand = first;
            to_bytes(&swapped)
        }
    };
    let payload_len = i64::try_from(payload.len()).unwrap();
    // Types: 0 (i32 i32 i32) -> (), 1 (i32) -> i32, 2 (i32 i32) -> (), 3 () -> i32, 4 () -> (), 5 (i32 i32 i32) -> i64.
    let types = vector(&[
        func_type(&[I32, I32, I32], &[]),
        func_type(&[I32], &[I32]),
        func_type(&[I32, I32], &[]),
        func_type(&[], &[I32]),
        func_type(&[], &[]),
        func_type(&[I32, I32, I32], &[I64]),
    ]);
    let imports = vector(&[[name("host"), name("declare"), vec![0x00, 0x00]].concat()]);
    // Functions 1..=6: mod_alloc, mod_free, mod_api, mod_register, mod_call, mod_job.
    let functions = vector(&[vec![1], vec![2], vec![3], vec![4], vec![5], vec![0]]);
    let memory = vector(&[vec![0x00, 0x01]]);
    let exports = vector(&[
        [name("memory"), vec![0x02, 0x00]].concat(),
        [name("mod_alloc"), vec![0x00, 1]].concat(),
        [name("mod_free"), vec![0x00, 2]].concat(),
        [name("mod_api"), vec![0x00, 3]].concat(),
        [name("mod_register"), vec![0x00, 4]].concat(),
        [name("mod_call"), vec![0x00, 5]].concat(),
        [name("mod_job"), vec![0x00, 6]].concat(),
    ]);
    let mut alloc = Vec::new();
    i32_const(8192, &mut alloc);
    let mut api = Vec::new();
    i32_const(0x10003, &mut api);
    let mut register = Vec::new();
    for (kind, at, bytes) in [(3, 1024, &system), (6, 2048, &provider)] {
        i32_const(kind, &mut register);
        i32_const(at, &mut register);
        i32_const(i64::try_from(bytes.len()).unwrap(), &mut register);
        register.extend([0x10, 0x00]);
    }
    let mut call = vec![0x20, 0x00];
    i32_const(i64::from(Hook::Provider.wire_id()), &mut call);
    call.extend([0x47, 0x04, 0x40]);
    i64_const(0, &mut call);
    call.extend([0x0f, 0x0b]);
    if matches!(reply, Reply::Trap) {
        call.push(0x00);
    }
    i32_const(REQUEST_AT, &mut call);
    call.extend([0x20, 0x01]);
    i32_const(HEADER, &mut call);
    call.extend([0xfc, 0x0a, 0x00, 0x00]);
    i32_const(REQUEST_AT + 2, &mut call);
    i32_const(i64::from(ProviderReply::DemandModifiers.tag()), &mut call);
    call.extend([0x3b, 0x01, 0x00]);
    i32_const(REQUEST_AT + 64, &mut call);
    i32_const(payload_len, &mut call);
    call.extend([0x36, 0x02, 0x00]);
    i64_const(REQUEST_AT, &mut call);
    i64_const(32, &mut call);
    call.push(0x86);
    i64_const(HEADER + payload_len, &mut call);
    call.push(0x84);
    let code = vector(&[body(&alloc), body(&[]), body(&api), body(&register), body(&call), body(&[])]);
    let data = vector(&[segment(1024, &system), segment(2048, &provider), segment(REQUEST_AT + HEADER, &payload)]);
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    for (id, content) in [(1, types), (2, imports), (3, functions), (5, memory), (7, exports), (10, code), (11, data)] {
        section(id, &content, &mut module);
    }
    module
}

// --- The package: a stored zip -------------------------------------------------------------------

/// The zip (IEEE) CRC-32 of `bytes`.
fn zip_crc(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zip archive of `entries`, stored without compression.
fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let u16_of = |n: usize| u16::try_from(n).unwrap().to_le_bytes();
    let u32_of = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
    // 1980-01-01 00:00.
    let (time, date) = (0u16.to_le_bytes(), 0x21u16.to_le_bytes());
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (entry, bytes) in entries {
        let offset = out.len();
        let fields = [
            20u16.to_le_bytes().to_vec(),
            0u16.to_le_bytes().to_vec(),
            0u16.to_le_bytes().to_vec(),
            time.to_vec(),
            date.to_vec(),
            zip_crc(bytes).to_le_bytes().to_vec(),
            u32_of(bytes.len()).to_vec(),
            u32_of(bytes.len()).to_vec(),
            u16_of(entry.len()).to_vec(),
            0u16.to_le_bytes().to_vec(),
        ]
        .concat();
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(&fields);
        out.extend(entry.as_bytes());
        out.extend(*bytes);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(&fields);
        // Comment length, disk, internal and external attributes, then the local header's offset.
        central.extend([0u8; 10]);
        central.extend(u32_of(offset));
        central.extend(entry.as_bytes());
    }
    let at = out.len();
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(u16_of(entries.len()));
    out.extend(u16_of(entries.len()));
    out.extend(u32_of(central.len()));
    out.extend(u32_of(at));
    out.extend([0u8; 2]);
    out
}

/// A world that answers only what `WorldView` requires.
struct Bare;
impl WorldView for Bare {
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
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

/// The installed session of the owner `housing`; dropping it uninstalls the session and lets the next test in.
struct Owner {
    _turn: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
}

impl Drop for Owner {
    fn drop(&mut self) {
        av_mods::site::uninstall();
    }
}

impl Owner {
    /// Loads the owner `housing` answering `reply`, deterministic, and installs it on this thread's site. With `bind`
    /// the game's system catalogue is bound and `housing` holds `economy.demand@1`; without it the mod runs but holds
    /// nothing.
    fn install(reply: Reply, bind: bool) -> Owner {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        av_mods::site::uninstall();
        let dir = tempfile::tempdir().expect("a temp folder");
        let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let manifest = "id = \"housing\"\nname = \"housing\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n\
                        capabilities = [\"replace-economy-demand\"]\n\
                        [[providers]]\nname = \"housing\"\nreplaces = \"economy.demand@1\"\n";
        let package = stored_zip(&[(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, &owner_module(reply))]);
        std::fs::write(paths.mods_dir.join(format!("housing.{PACKAGE_EXTENSION}")), package).expect("written");
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("housing").expect("a valid id"), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: Vec::new(),
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        if bind {
            mods.bind_base_catalogue();
        }
        assert!(mods.is_running("housing"), "{:?} {:?}", mods.rows(), mods.problems());
        assert_eq!(mods.replaces(economy_demand_system()), bind);
        av_mods::site::install(av_mods::site::Session { mods, world: Box::new(Bare) });
        Owner { _turn: turn, _dir: dir }
    }

    /// The owner's call count, its status, and whether it still holds the slot.
    fn state(&self) -> (u64, ModStatus, bool) {
        av_mods::site::with_mods(|mods| {
            let calls = mods.stats("housing").expect("loaded").calls;
            let status = mods.rows().into_iter().find(|row| row.id.as_str() == "housing").expect("a row").status;
            (calls, status, mods.replaces(economy_demand_system()))
        })
        .expect("a session is installed")
    }
}

/// Whether `status` is the owner switched off by a failed slot call of `economy.demand@1` whose reason says `why`.
fn slot_failed(status: &ModStatus, why: &str) -> bool {
    matches!(
        status,
        ModStatus::Loaded(RunState::Disabled(Disabled::SlotFailed { slot, why: reason }))
            if slot == "economy.demand@1" && reason.contains(why)
    )
}

// --- Tests -----------------------------------------------------------------------------------------

/// Behaviour: with no mod and with a running mod that holds nothing, the update gives exactly the original values
/// (those of `tests_links_tax`) and reads the history once per block (12): the slot's facts are never built and no
/// mod is called. Why: a game without an owner must stay the original game bit for bit.
#[test]
fn an_unclaimed_slot_matches_the_vanilla_values() {
    let _ctx = enter(Rc::new(Ctx::new()));
    let f = fixture();
    f.t.update_tax_and_economy_modifiers();
    assert_eq!(f.modifiers(), vanilla_modifiers());
    assert_eq!(f.reads.get(), 12, "no facts are built without a session");

    let f = fixture();
    let owner = Owner::install(Reply::Values, false);
    f.t.update_tax_and_economy_modifiers();
    assert_eq!(f.modifiers(), vanilla_modifiers());
    assert_eq!(f.reads.get(), 12, "no facts are built for an unclaimed slot");
    assert_eq!(owner.state().0, 0, "a mod that holds nothing is never asked");
}

/// Behaviour: the owner's answer becomes the modifiers: the 0x1010 block's tax modifier is 1500 milli = 1.5 exactly,
/// and every other block gets its own answer divided by 1000; the original update does not run (12 history reads,
/// the facts' own). Why: the owner of `economy.demand@1` replaces the game's tax and economy modifier algorithm.
#[test]
fn an_owned_slot_sets_the_answered_modifiers() {
    let _ctx = enter(Rc::new(Ctx::new()));
    let f = fixture();
    let owner = Owner::install(Reply::Values, true);
    f.t.update_tax_and_economy_modifiers();
    let got = f.modifiers();
    assert_eq!(TAX_BLOCKS[0].3, 0x1010);
    assert_eq!(got[0].0, 1.5, "the 0x1010 block's tax modifier");
    for (i, (tax, economy)) in got.iter().enumerate() {
        let i_f = f32::from(u8::try_from(i).unwrap());
        let want_tax = if i == 0 { 1.5 } else { -0.25 * i_f };
        assert_eq!((*tax, *economy), (want_tax, 0.5 * i_f - 3.0), "block {i}");
    }
    assert_eq!(f.reads.get(), 12, "the facts read the history once per block; the original update did not run");
    let (calls, status, holds) = owner.state();
    assert_eq!((calls, status, holds), (1, ModStatus::Loaded(RunState::Running), true));
}

/// Behaviour: an owner that delegates gets the original update once: exactly the original values; the history is
/// read for the facts and again by the original update (24). Why: a delegation is the owner's choice to keep the
/// game's algorithm for this update, with the original float operation order.
#[test]
fn a_delegating_owner_runs_the_vanilla_update_once() {
    let _ctx = enter(Rc::new(Ctx::new()));
    let f = fixture();
    let owner = Owner::install(Reply::Delegate, true);
    f.t.update_tax_and_economy_modifiers();
    assert_eq!(f.modifiers(), vanilla_modifiers());
    assert_eq!(f.reads.get(), 24);
    assert_eq!(owner.state(), (1, ModStatus::Loaded(RunState::Running), true));
}

/// Behaviour: an owner that traps leaves the modifiers committed before, is switched off with the slot's reason and
/// keeps its claim; the next update is skipped too (no facts built, no call, the original update does not resume).
/// Why: a faulted replacement pauses its work and preserves the last commit; it never falls back to vanilla.
#[test]
fn a_paused_owner_leaves_the_previous_modifiers() {
    let _ctx = enter(Rc::new(Ctx::new()));
    let f = fixture();
    let previous = f.commit_previous();
    let owner = Owner::install(Reply::Trap, true);
    f.t.update_tax_and_economy_modifiers();
    assert_eq!(f.modifiers(), previous);
    let (calls, status, holds) = owner.state();
    assert_eq!((calls, holds), (1, true));
    assert!(slot_failed(&status, "trapped"), "{status:?}");
    f.t.update_tax_and_economy_modifiers();
    assert_eq!(f.modifiers(), previous);
    assert_eq!(f.reads.get(), 12, "only the first update built facts");
    assert_eq!(owner.state().0, 1, "a switched-off owner is not asked again");
}

/// Behaviour: an answer whose first two demand ids are swapped is refused by the slot's validator: no modifier
/// changes (nothing lands on the wrong block) and the owner is switched off with the order fault, keeping its claim.
/// Why: the host checks every answer with `validate_modifiers` before it touches the simulation.
#[test]
fn a_reply_with_a_swapped_demand_id_is_refused_and_not_applied() {
    let _ctx = enter(Rc::new(Ctx::new()));
    let f = fixture();
    let previous = f.commit_previous();
    let owner = Owner::install(Reply::Swapped, true);
    f.t.update_tax_and_economy_modifiers();
    assert_eq!(f.modifiers(), previous);
    let (calls, status, holds) = owner.state();
    assert_eq!((calls, holds), (1, true));
    assert!(slot_failed(&status, "out of block order"), "{status:?}");
}

/// Behaviour: the facts carry the update's inputs in milli fixed point: today's day number, the neutral rate floor
/// (5), and per block in block order the demand id and type, the history minimum, maximum and average, the
/// ordinance factor, the nation's modifier, the stored modifier (CO 100, I 1000, else 0), and the supply and demand.
/// Why: the owner computes from the same facts the original update reads.
#[test]
fn the_facts_carry_the_inputs_of_the_original_update() {
    let _ctx = enter(Rc::new(Ctx::new()));
    let f = fixture();
    f.blocks[0].supply_value.set(41.5);
    f.blocks[0].demand_value.set(-2.5);
    let facts = f.t.modifier_facts();
    assert_eq!((facts.system, facts.date_day, facts.neutral_floor_milli), (economy_demand_system().0, TODAY, 5_000));
    let nation = [8_000, 8_000, 8_000, 24_500, 24_500, 24_500, 25_500, 25_500, 32_500, 33_000, 33_500, 34_000];
    let stored = [0, 0, 0, 0, 0, 0, 100_000, 100_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000];
    assert_eq!(facts.blocks.len(), 12);
    for (i, (block, facts)) in TAX_BLOCKS.iter().zip(&facts.blocks).enumerate() {
        let k = i32::try_from(i).unwrap() + 1;
        let ordinance = if i == 0 { 500 } else { 1_000 };
        let (supply, demand) = if i == 0 { (42, -2) } else { (0, 0) };
        assert_eq!(
            (facts.demand, facts.demand_type, facts.tax_min_milli, facts.tax_max_milli, facts.tax_avg_milli),
            (block.1, block.3, 7_777_000, 50_000 * k, 8_888_000),
            "block {i}"
        );
        assert_eq!(
            (facts.ordinance_factor_milli, facts.nation_economy_milli, facts.stored_economy_milli),
            (ordinance, nation[i], stored[i]),
            "block {i}"
        );
        assert_eq!((facts.supply, facts.demand_value), (supply, demand), "block {i} (rounded half to even)");
    }
    assert_eq!(f.reads.get(), 12);
}
