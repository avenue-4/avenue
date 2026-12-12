//! The proving guests of `economy.demand@1` (packet 6.1e): two independently written wasm packages that replace the
//! game's tax and economy modifier update, booted through `Mods::load` and asked through the slot's site
//! (`site_slots::economy_demand`), as the demand simulator asks.
//!
//! * `tests/fixtures/housing-market`: rent and vacancy of the three residential wealths from the blocks' supply and
//!   demand, a vanilla-shaped tax curve plus a rent pressure term, a monthly balanced `housing_levy` ledger
//!   transaction, and the rent history kept in the city record `housing-market/rents`.
//! * `tests/fixtures/flat-demand`: another author's linear tax curve; no ledger, no state.
//!
//! Each guest's answer is checked against its documented formula, written again here from the documentation (the
//! crate docs of `housing-market/src/lib.rs`, the README of `flat-demand`), not from the guests' code.
//!
//! The money side stops at the ledger transaction the guest queues: the host applies its city side
//! (`LedgerTransaction::city_amount`) once at the monthly budget pass, which `av-sim`'s `tests_ledger` proves; the
//! funds below are the start funds plus those city sides.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site::{self, Session};
use av_mods::site_slots::{SlotAnswer, economy_demand, economy_demand_system};
use av_mods::{ModStatus, Mods, Refused, Timing};
use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerTransaction};
use avenue_mod_api::provider::economy::validate_modifiers;
use avenue_mod_api::provider::schema::{
    DemandAnswer, DemandBlockAnswer, DemandBlockFacts, DemandModifiersRecord, DemandModifiersReply,
};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{Command, Date, EconomyCommand, MonthEvent};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;

use crate::support::{Bare, load, paths};

const HOUSING: &str = "housing-market";
const FLAT: &str = "flat-demand";

// ---------------------------------------------------------------------------------------------
// The guests, built for wasm32 from their own crates.
// ---------------------------------------------------------------------------------------------

fn fixture(name: &str) -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("tests/fixtures").join(name)
}

fn guest_target() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../../target/economy-guests")
}

/// Builds the guest crate `name` for wasm32 in the debug profile into `target/economy-guests` and answers its
/// module.
fn build(name: &str) -> Vec<u8> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = std::process::Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
        .arg(fixture(name).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(guest_target())
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the guest {name} builds");
    let path = guest_target().join(format!("wasm32-unknown-unknown/debug/{}.wasm", name.replace('-', "_")));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Each guest's module, built once per test binary.
fn guest(name: &str) -> &'static [u8] {
    static HOUSING_WASM: OnceLock<Vec<u8>> = OnceLock::new();
    static FLAT_WASM: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = if name == HOUSING { &HOUSING_WASM } else { &FLAT_WASM };
    cell.get_or_init(|| build(name))
}

/// Installs the package of the guest `name`: its crate's own `mod.toml` fragment under the identity lines, and its
/// module.
fn install(dir: &Path, name: &str) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let fragment = std::fs::read_to_string(fixture(name).join("mod.toml")).expect("the guest has a manifest");
    let manifest = format!("id = \"{name}\"\nname = \"{name}\"\nversion = \"1.0.0\"\n{fragment}");
    let file = std::fs::File::create(mods_dir.join(format!("{name}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, guest(name))] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// The guests `names` installed and enabled in `dir`, loaded deterministic and bound against the game's systems.
fn boot(dir: &Path, names: &[&str]) -> Mods {
    for name in names {
        install(dir, name);
    }
    let mut mods = load(dir, Vec::new(), names, Timing::Deterministic);
    mods.bind_base_catalogue();
    mods
}

/// Runs `site_calls` with `mods` installed as this thread's session, and gives the runtime back.
fn installed<R>(mods: Mods, site_calls: impl FnOnce() -> R) -> (R, Mods) {
    site::install(Session { mods, world: Box::new(Bare) });
    let result = site_calls();
    let session = site::uninstall().expect("the session is installed");
    (result, session.mods)
}

/// One modifier update: the slot's site asked with `facts`.
fn ask(mods: Mods, facts: &DemandModifiersRecord) -> (SlotAnswer<DemandModifiersReply>, Mods) {
    installed(mods, || economy_demand(|| facts.clone()))
}

/// The answered values of an update, or a panic naming what came back instead.
fn values(answer: SlotAnswer<DemandModifiersReply>) -> DemandModifiersReply {
    match answer {
        SlotAnswer::Values(reply) => reply,
        other => panic!("the owner answered no values: {other:?}"),
    }
}

/// One monthly pass of the mods; the ledger transactions queued, in order.
fn month(mods: &mut Mods) -> Vec<LedgerTransaction> {
    let mut out = Vec::new();
    mods.month(&Bare, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter()
        .filter_map(|order| match order.command {
            Command::Economy(EconomyCommand::PostLedger { transaction }) => Some(transaction),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The facts.
// ---------------------------------------------------------------------------------------------

/// The demand types of the game's twelve tax blocks, in block order.
const BLOCK_TYPES: [u32; 12] =
    [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300, 0x4400];
/// The residential ones (low, middle and high wealth).
const RESIDENTIAL: [u32; 3] = [0x1010, 0x1020, 0x1030];

/// The facts of one update in month `m`: twelve blocks, taxes either side of the 9 % floor (one far over it), an
/// ordinance on two blocks, a stored economy value on the commercial-office and industrial blocks, and residential
/// markets that move with the month: low wealth over-demanded, middle wealth with vacancies, high wealth without
/// supply in the first month.
fn city_facts(m: i32) -> DemandModifiersRecord {
    let blocks = BLOCK_TYPES
        .iter()
        .zip(0i32..)
        .map(|(&demand_type, i)| {
            let at = i.unsigned_abs() as usize;
            let (supply, demand_value) = match demand_type {
                0x1010 => (1_000 + 50 * m, 1_200 + 20 * m),
                0x1020 => (800, 600 + 30 * m),
                0x1030 => (if m == 0 { 0 } else { 100 * m }, 90 + 10 * m),
                _ => (300 + i, 200 - i),
            };
            DemandBlockFacts {
                demand: 0x2_0000 | demand_type,
                demand_type,
                tax_min_milli: 7_000,
                tax_max_milli: [9_000, 10_500, 7_500, 20_000, 8_000, 9_250][at % 6] + 125 * m,
                tax_avg_milli: [8_500, 9_800, 7_000, 15_000, 7_900, 9_100][at % 6] + 100 * m,
                ordinance_factor_milli: if at == 1 || at == 7 { 1_100 } else { 1_000 },
                nation_economy_milli: 900 + 25 * i,
                stored_economy_milli: if at >= 6 { 150 - 10 * i } else { 0 },
                supply,
                demand_value,
            }
        })
        .collect();
    DemandModifiersRecord {
        system: economy_demand_system().0,
        date_day: 730_120 + 30 * m.unsigned_abs(),
        neutral_floor_milli: 9_000,
        blocks,
    }
}

// ---------------------------------------------------------------------------------------------
// The documented formulas, written again from the documentation.
// ---------------------------------------------------------------------------------------------

/// A clamped value as the slot's `i32` milli.
fn milli(value: i64) -> i32 {
    i32::try_from(value).expect("a clamped modifier fits")
}

/// housing-market: the vacancy of a block in milli, `1 - demand / supply` clamped to `0..=1`; a block without
/// supply is neutral (500).
fn vacancy(block: &DemandBlockFacts) -> i64 {
    let supply = i64::from(block.supply.max(0));
    let demand = i64::from(block.demand_value.max(0));
    if supply == 0 { 500 } else { (1_000 - demand * 1_000 / supply).clamp(0, 1_000) }
}

/// housing-market: the occupied units of a block, `min(demand, supply)` (negatives read as 0).
fn occupied(block: &DemandBlockFacts) -> i64 {
    i64::from(block.demand_value.max(0)).min(i64::from(block.supply.max(0)))
}

/// housing-market's documented answer.
fn housing_formula(facts: &DemandModifiersRecord) -> DemandModifiersReply {
    let floor = i64::from(facts.neutral_floor_milli).max(100);
    let values = facts
        .blocks
        .iter()
        .map(|block| {
            let x = i64::from(block.tax_max_milli) * 100 / floor;
            let over = x - 100;
            let curve = if over >= 0 { 1_000 - 20 * over } else { 1_000 - 10 * over }.clamp(200, 1_600);
            let pressure = if RESIDENTIAL.contains(&block.demand_type) { (vacancy(block) - 500) / 2 } else { 0 };
            let tax = curve + i64::from(block.ordinance_factor_milli) - 1_000 + pressure;
            let economy = i64::from(block.nation_economy_milli) + i64::from(block.stored_economy_milli);
            DemandBlockAnswer {
                demand: block.demand,
                tax_modifier_milli: milli(tax.clamp(-10_000, 10_000)),
                economy_modifier_milli: milli(economy.clamp(-10_000, 10_000)),
            }
        })
        .collect();
    DemandModifiersReply { kind: DemandAnswer::Values, values }
}

/// flat-demand's documented answer (its README): `clamp(1000 - 500 * (avg - floor) / 1000, 200, 2000)` and the
/// nation's economy modifier.
fn flat_formula(facts: &DemandModifiersRecord) -> DemandModifiersReply {
    let values = facts
        .blocks
        .iter()
        .map(|block| {
            let over = i64::from(block.tax_avg_milli) - i64::from(facts.neutral_floor_milli);
            DemandBlockAnswer {
                demand: block.demand,
                tax_modifier_milli: milli((1_000 - 500 * over / 1_000).clamp(200, 2_000)),
                economy_modifier_milli: block.nation_economy_milli,
            }
        })
        .collect();
    DemandModifiersReply { kind: DemandAnswer::Values, values }
}

/// housing-market's base rent per unit and month, by wealth.
const BASE_RENT: [i64; 3] = [40, 80, 160];

/// housing-market's rents after a month with the markets of `facts`, from last month's `before`: each moves a
/// quarter of the way (truncated) to `base * (1500 - vacancy) / 1000`.
fn next_rents(facts: &DemandModifiersRecord, before: [i64; 3]) -> [i64; 3] {
    std::array::from_fn(|w| {
        let block = facts.blocks.iter().find(|block| block.demand_type == RESIDENTIAL[w]).expect("a block");
        let target = BASE_RENT[w] * (1_500 - vacancy(block)) / 1_000;
        before[w] + (target - before[w]) / 4
    })
}

/// housing-market's levy of a month: 50 per mille of the rent of every occupied unit.
fn levy(facts: &DemandModifiersRecord, rents: [i64; 3]) -> i64 {
    let rent_roll: i64 = (0..3)
        .map(|w| {
            let block = facts.blocks.iter().find(|block| block.demand_type == RESIDENTIAL[w]).expect("a block");
            occupied(block) * rents[w]
        })
        .sum();
    rent_roll * 50 / 1_000
}

/// The transaction housing-market posts for a levy of `amount`.
fn levy_transaction(amount: i64) -> LedgerTransaction {
    LedgerTransaction {
        line: "housing_levy".to_owned(),
        entries: vec![
            LedgerEntry { account: LedgerAccount::CityFunds, amount },
            LedgerEntry { account: LedgerAccount::Mod { name: "households".to_owned() }, amount: -amount },
        ],
    }
}

// ---------------------------------------------------------------------------------------------
// The proofs.
// ---------------------------------------------------------------------------------------------

/// Behaviour: the same facts asked of each guest alone give two different answers; both keep the slot's rules, and
/// each is exactly its own documented formula.
/// Why: plan 6.1e and the anti-stub rule (plan line 260): a replacement must compute the slot, not delegate or
/// echo, and two authors' models are told apart by what they answer.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn two_implementations_give_different_documented_modifiers() {
    let facts = city_facts(0);
    let mut answers = Vec::new();
    for name in [HOUSING, FLAT] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let mods = boot(dir.path(), &[name]);
        assert!(mods.is_running(name), "{name}: {:?} {:?}", mods.rows(), mods.problems());
        assert!(mods.replaces(economy_demand_system()), "{name} holds the slot");
        let (answer, mods) = ask(mods, &facts);
        let reply = values(answer);
        assert_eq!(validate_modifiers(&facts, &reply), Ok(()), "{name}");
        assert!(mods.is_running(name), "{name} keeps running");
        answers.push(reply);
    }
    let (housing, flat) = (&answers[0], &answers[1]);
    assert_eq!(*housing, housing_formula(&facts));
    assert_eq!(*flat, flat_formula(&facts));
    assert_ne!(housing, flat);
    // The rent pressure is what sets the residential blocks apart from a plain curve: over-demanded low wealth
    // (vacancy 0) loses 0.25, middle wealth (vacancy 0.25) loses 0.125, high wealth without supply loses nothing.
    let residential: Vec<i32> = housing.values[..3].iter().map(|answer| answer.tax_modifier_milli).collect();
    assert_eq!(residential, [1_000 - 250, 1_000 - 20 * 16 + 100 - 125, 1_000 + 10 * 17]);
}

/// Behaviour: with both guests on, both are refused as contesting `economy.demand@1`, neither holds it, and the
/// slot's site answers `Unclaimed` without building facts, so the game runs its own update.
/// Why: contract section 3 item 5; two replacements of one system never race, the game keeps it.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn a_contested_slot_refuses_both() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = boot(dir.path(), &[HOUSING, FLAT]);
    for (name, other) in [(HOUSING, FLAT), (FLAT, HOUSING)] {
        let status = mods.rows().into_iter().find(|row| row.id.as_str() == name).expect("the row exists").status;
        match status {
            ModStatus::Refused(Refused::SystemContested { name: system, with }) => {
                assert_eq!(system, "economy.demand@1", "{name}");
                assert_eq!(with.iter().map(av_mods::ModId::as_str).collect::<Vec<_>>(), [other], "{name}");
            }
            other => panic!("{name} is not refused as contested: {other:?}; {:?} {:?}", mods.rows(), mods.problems()),
        }
    }
    assert!(!mods.replaces(economy_demand_system()), "the game keeps its own update");
    let (answer, _mods) = installed(mods, || economy_demand(|| unreachable!("the game's slot builds no facts")));
    assert_eq!(answer, SlotAnswer::Unclaimed);
}

/// Behaviour: a city saved after one month and opened again gives the rent history back byte for byte, and the
/// next month's levy is the one the unsaved city posts, the documented rent-smoothed levy; a city opened without
/// the record starts its rents again and posts another levy.
/// Why: plan 6.1e; the guest's state lives in the city's record (`housing-market/rents`), not in its instance.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn levy_round_trips_save_and_reload() {
    let (first, second) = (city_facts(1), city_facts(2));
    let rents_1 = next_rents(&first, BASE_RENT);
    let rents_2 = next_rents(&second, rents_1);
    let start = |dir: &Path| {
        let mods = boot(dir, &[HOUSING]);
        let (answer, mut mods) = ask(mods, &first);
        values(answer);
        assert_eq!(month(&mut mods), [levy_transaction(levy(&first, rents_1))]);
        mods
    };
    let dir = tempfile::tempdir().expect("a temp folder");
    let kept = start(dir.path());
    let records = kept.city_saving();
    let (answer, mut kept) = ask(kept, &second);
    values(answer);
    let unsaved = month(&mut kept);
    assert_eq!(unsaved, [levy_transaction(levy(&second, rents_2))]);

    let reopened_dir = tempfile::tempdir().expect("a temp folder");
    let mut reopened = boot(reopened_dir.path(), &[HOUSING]);
    reopened.city_opened(records.clone());
    assert_eq!(reopened.city_saving(), records, "the rent history comes back byte for byte");
    let (answer, mut reopened) = ask(reopened, &second);
    values(answer);
    assert_eq!(month(&mut reopened), unsaved, "the next month's levy is the unsaved city's");

    let fresh_dir = tempfile::tempdir().expect("a temp folder");
    let mut fresh = boot(fresh_dir.path(), &[HOUSING]);
    fresh.city_opened(Vec::new());
    let (answer, mut fresh) = ask(fresh, &second);
    values(answer);
    let restarted = month(&mut fresh);
    assert_eq!(restarted, [levy_transaction(levy(&second, next_rents(&second, BASE_RENT)))]);
    assert_ne!(restarted, unsaved, "without the record the rents start again");
}

/// One deterministic run of housing-market over six months: the digest of every answer and of the funds after
/// every month (10 000 plus the city side of each transaction), with the number of transactions.
fn replay(dir: &Path) -> (String, usize) {
    let mut mods = boot(dir, &[HOUSING]);
    let mut hash = Sha256::new();
    let mut funds = 10_000i64;
    let mut posted = 0;
    for m in 0..6 {
        let facts = city_facts(m);
        let (answer, back) = ask(mods, &facts);
        let reply = values(answer);
        assert_eq!(reply, housing_formula(&facts), "month {m}");
        hash.update(to_bytes(&reply));
        mods = back;
        for transaction in month(&mut mods) {
            assert_eq!(transaction.check(), Ok(()), "month {m}");
            funds += transaction.city_amount();
            posted += 1;
        }
        hash.update(funds.to_le_bytes());
    }
    let digest = hash.finalize().iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    });
    (digest, posted)
}

/// Behaviour: two deterministic runs of the same packages over the same facts give the same digest of modifiers
/// and funds, with a levy posted every month.
/// Why: determinism rule; a replacement and its ledger must replay bit for bit.
#[test]
#[ignore = "needs the wasm32-unknown-unknown target"]
fn replay_is_equal_for_identical_configs() {
    let (a, b) = (tempfile::tempdir().expect("a temp folder"), tempfile::tempdir().expect("a temp folder"));
    let (first, posted) = replay(a.path());
    assert_eq!(posted, 6, "one levy a month");
    assert_eq!(replay(b.path()), (first, posted));
}
