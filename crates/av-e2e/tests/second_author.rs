//! The "second author" gate against a frozen engine (docs/WASM-MODDING-PLAN.md, "The practical test is a second mod"
//! and "Independent proof"): the engine binary and the public SDK are hashed, every guest is resolved and built for
//! wasm32 from its own crate against `avenue-mod-api` alone, the economy guests answer the `economy.demand@1` slot
//! through the av-mods runtime linked into this test binary, every guest boots in the frozen game binary
//! (`avenue --mod-run`), and the engine and the SDK are hashed again: a guest that needs an engine change, or whose
//! build touches the engine, fails the gate.
//!
//! The gate itself (`second_author_needs_no_engine_change`) is ignored in the ordinary run: it builds wasm guests and
//! runs the game binary. The dependency checker's own tests run in the ordinary run. The full gate, from the
//! repository root, with the `wasm32-unknown-unknown` target installed (to freeze a binary already built, skip the
//! first line and point `AVENUE_FROZEN_BIN` at it; on Windows the binary is `avenue.exe`):
//!
//! ```sh
//! cargo build --release -j 4 -p avenue --bin avenue
//! export AVENUE_FROZEN_BIN="$PWD/target/release/avenue"
//! export AVENUE_FROZEN_SHA256="$(shasum -a 256 "$AVENUE_FROZEN_BIN" | cut -d ' ' -f 1)"
//! export AVENUE_EVIDENCE="$(mktemp -d)"
//! cargo test -q -j 4 -p av-e2e --test it second_author -- --include-ignored --test-threads=1
//! ```
//!
//! The binary's hash is taken before the test binary is built, so the test sees a rebuilt engine as a changed one; it
//! hashes the engine and the SDK again at the end. The evidence goes to `$AVENUE_EVIDENCE/second_author.json`. Every
//! boot uses its own temp mods and settings folders; the player's folders are never used.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

use av_mods::bundled::sha256_hex;
use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site::{self, Session};
use av_mods::site_slots::{SlotAnswer, economy_demand, economy_demand_system};
use av_mods::{
    ChoiceStore, Choices, LoadOptions, ModId, ModPaths, ModStatus, Mods, RunState, Timing, WorldView, run_inline,
};
use avenue_mod_api::provider::economy::validate_modifiers;
use avenue_mod_api::provider::schema::{DemandBlockFacts, DemandModifiersRecord, DemandModifiersReply};
use avenue_mod_api::{CellXZ, Date, Money, ObjRef, ZoneType};
use serde_json::{Value, json};

/// The binary the gate freezes; unset, the workspace's release build.
const FROZEN_BIN_ENV: &str = "AVENUE_FROZEN_BIN";
/// The binary's SHA-256 as the gate script recorded it before this test binary was built (optional).
const FROZEN_SHA_ENV: &str = "AVENUE_FROZEN_SHA256";
/// The folder the evidence JSON goes to; unset, a fresh temp folder.
const EVIDENCE_ENV: &str = "AVENUE_EVIDENCE";

// ---------------------------------------------------------------------------------------------
// Where things are.
// ---------------------------------------------------------------------------------------------

fn repo() -> PathBuf {
    std::fs::canonicalize(std::env::current_dir().expect("cargo test runs from the package directory").join("../.."))
        .expect("the repository")
}

fn fixtures() -> PathBuf {
    repo().join("crates/av-mods/tests/fixtures")
}

/// The public SDK crate.
fn sdk() -> PathBuf {
    repo().join("crates/mod-api")
}

fn guest_target() -> PathBuf {
    repo().join("target/second-author-guests")
}

/// A fresh, empty folder under the system's temp folder.
fn scratch(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("a clock").as_nanos();
    let dir = std::env::temp_dir().join(format!("avenue-second-author-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    dir
}

// ---------------------------------------------------------------------------------------------
// The dependency checker.
// ---------------------------------------------------------------------------------------------

/// Why a guest's resolved dependency graph is not the public SDK alone.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Violation {
    /// An engine crate (by name), wherever it comes from.
    EngineCrate { name: String },
    /// A path package that is neither the guest's own crate nor the public SDK.
    ForeignPath { name: String, manifest: PathBuf },
}

/// A guest workspace's resolved graph, once it passed: per workspace member, the packages it pulls in (transitive,
/// itself excluded).
#[derive(Debug, Default)]
struct Closure {
    deps: BTreeMap<String, BTreeSet<String>>,
}

/// The engine's crate names: every `crates/*/Cargo.toml` package of this repository except the public SDK.
fn engine_crates() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(repo().join("crates")).expect("the crates folder") {
        let manifest = entry.expect("an entry").path().join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
        let name = text
            .lines()
            .find_map(|line| line.strip_prefix("name = \"").and_then(|rest| rest.strip_suffix('"')))
            .unwrap_or_else(|| panic!("{} names its package", manifest.display()));
        if name != SDK_NAME {
            names.insert(normal(name));
        }
    }
    names
}

const SDK_NAME: &str = "avenue-mod-api";

/// A package name with `_` read as `-` (Cargo treats both spellings as one name).
fn normal(name: &str) -> String {
    name.replace('_', "-")
}

/// The deny list: the engine's own crates, and the engine's name patterns (`av-*`, `avenue`, `avenue-*`,
/// `framework`, `graphic`), the public SDK excepted.
fn is_engine_crate(name: &str, engine: &BTreeSet<String>) -> bool {
    let name = normal(name);
    name != SDK_NAME
        && (engine.contains(&name)
            || name == "avenue"
            || name == "framework"
            || name == "graphic"
            || name.starts_with("av-")
            || name.starts_with("avenue-"))
}

/// The full resolve of the Cargo workspace of `manifest` (`cargo metadata`, dependencies included, offline).
fn metadata(manifest: &Path) -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args(["metadata", "-q", "--format-version", "1", "--offline", "--manifest-path"])
        .arg(manifest)
        .output()
        .expect("cargo runs");
    assert!(output.status.success(), "{}: {}", manifest.display(), String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).expect("cargo metadata answers JSON")
}

/// The folder of a manifest path, canonical when it exists (temp folders are links on some systems).
fn folder_of(manifest: &Path) -> PathBuf {
    let dir = manifest.parent().unwrap_or(manifest);
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// Checks the resolved graph `metadata` of a guest workspace rooted at `guest_root`: no package of the graph is an
/// engine crate ([`is_engine_crate`]), and every path package is inside `guest_root` or is the SDK at `sdk`.
fn check_closure(
    metadata: &Value,
    guest_root: &Path,
    sdk: &Path,
    engine: &BTreeSet<String>,
) -> Result<Closure, Vec<Violation>> {
    let root = std::fs::canonicalize(guest_root).unwrap_or_else(|_| guest_root.to_path_buf());
    let sdk = std::fs::canonicalize(sdk).unwrap_or_else(|_| sdk.to_path_buf());
    let packages: BTreeMap<&str, &Value> = metadata["packages"]
        .as_array()
        .expect("cargo metadata lists the packages")
        .iter()
        .map(|package| (package["id"].as_str().expect("a package id"), package))
        .collect();
    let name_of = |id: &str| packages[id]["name"].as_str().expect("a package name").to_owned();
    let nodes: BTreeMap<&str, Vec<&str>> = metadata["resolve"]["nodes"]
        .as_array()
        .expect("a full resolve (no --no-deps)")
        .iter()
        .map(|node| {
            let deps = node["dependencies"].as_array().expect("the node's dependencies");
            (node["id"].as_str().expect("a node id"), deps.iter().filter_map(Value::as_str).collect())
        })
        .collect();
    let mut violations = BTreeSet::new();
    for &id in nodes.keys() {
        let package = packages[id];
        let name = name_of(id);
        if is_engine_crate(&name, engine) {
            violations.insert(Violation::EngineCrate { name: name.clone() });
        }
        if package["source"].is_null() {
            let manifest = PathBuf::from(package["manifest_path"].as_str().expect("a manifest path"));
            let dir = folder_of(&manifest);
            if !dir.starts_with(&root) && dir != sdk {
                violations.insert(Violation::ForeignPath { name, manifest });
            }
        }
    }
    if !violations.is_empty() {
        return Err(violations.into_iter().collect());
    }
    let mut closure = Closure::default();
    for member in
        metadata["workspace_members"].as_array().expect("the workspace members").iter().filter_map(Value::as_str)
    {
        let mut seen = BTreeSet::new();
        let mut queue: VecDeque<&str> = nodes[member].iter().copied().collect();
        while let Some(id) = queue.pop_front() {
            if id != member && seen.insert(id) {
                queue.extend(nodes[id].iter().copied());
            }
        }
        closure.deps.insert(name_of(member), seen.into_iter().map(name_of).collect());
    }
    Ok(closure)
}

// ---------------------------------------------------------------------------------------------
// The guests.
// ---------------------------------------------------------------------------------------------

/// What a guest does, which says how its package's manifest reads and how the gate exercises it.
#[derive(Clone, Copy, Debug)]
enum Role {
    /// Replaces `economy.demand@1`; its crate ships its own `mod.toml` fragment.
    Economy,
    /// Replaces `traffic.routes@1` with the `[[providers]]` row `name`.
    Router(&'static str),
    /// A route cost transform.
    Pricer,
    /// A route observer with a panel.
    Observer,
}

/// One guest of the gate.
struct Guest {
    /// The package id (and the Cargo package name).
    id: &'static str,
    /// The fixture folder holding the Cargo workspace the gate resolves and builds.
    workspace: &'static str,
    role: Role,
}

impl Guest {
    /// The guest's own crate folder.
    fn crate_dir(&self) -> PathBuf {
        let workspace = fixtures().join(self.workspace);
        if self.workspace == self.id { workspace } else { workspace.join(self.id) }
    }

    fn wasm_path(&self) -> PathBuf {
        guest_target().join(format!("wasm32-unknown-unknown/debug/{}.wasm", self.id.replace('-', "_")))
    }

    /// The package's `mod.toml`: the identity lines, then the crate's own fragment (economy guests) or the route
    /// proof's manifest for its role.
    fn manifest(&self) -> String {
        let tail = match self.role {
            Role::Economy => std::fs::read_to_string(self.crate_dir().join(MANIFEST_FILE))
                .unwrap_or_else(|e| panic!("{} ships a manifest: {e}", self.id)),
            Role::Router(name) => format!(
                "api = \"1.3\"\nkind = \"wasm\"\ncapabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \
                 \"{name}\"\nreplaces = \"traffic.routes@1\"\n"
            ),
            Role::Pricer => "api = \"1.3\"\nkind = \"wasm\"\ncapabilities = [\"transform-traffic-costs\"]\n".to_owned(),
            Role::Observer => "api = \"1.3\"\nkind = \"wasm\"\ncapabilities = [\"traffic\", \"ui\"]\n".to_owned(),
        };
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n{tail}", id = self.id)
    }
}

/// The guests of the gate: the two `economy.demand@1` implementations (the second by an independent author who had
/// only the SDK docs) and the route proof's providers, pricer and dashboard.
const GUESTS: [Guest; 6] = [
    Guest { id: "housing-market", workspace: "housing-market", role: Role::Economy },
    Guest { id: "flat-demand", workspace: "flat-demand", role: Role::Economy },
    Guest { id: "time-min", workspace: "route-guests", role: Role::Router("router") },
    Guest { id: "transfer-min", workspace: "route-guests", role: Role::Router("fewest-changes") },
    Guest { id: "pricing", workspace: "route-guests", role: Role::Pricer },
    Guest { id: "dashboard", workspace: "route-guests", role: Role::Observer },
];

/// Builds the guest for wasm32 (debug profile) from its own workspace into the gate's target folder.
fn build(guest: &Guest) -> Vec<u8> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = Command::new(cargo)
        .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "-p", guest.id, "--manifest-path"])
        .arg(fixtures().join(guest.workspace).join("Cargo.toml"))
        .arg("--target-dir")
        .arg(guest_target())
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the guest {} builds against the SDK", guest.id);
    std::fs::read(guest.wasm_path()).unwrap_or_else(|e| panic!("{}: {e}", guest.wasm_path().display()))
}

// ---------------------------------------------------------------------------------------------
// Hashes and packages.
// ---------------------------------------------------------------------------------------------

/// The files under `root`, `target` folders skipped, in path order.
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "target") {
                    stack.push(path);
                }
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// The SHA-256 over every file under `root` (its path relative to `root`, a NUL, then its bytes), in path order;
/// lock files are left out (a build may write one).
fn tree_sha256(root: &Path) -> String {
    let mut bytes = Vec::new();
    for file in files_under(root) {
        if file.file_name().is_some_and(|name| name == "Cargo.lock") {
            continue;
        }
        bytes.extend_from_slice(file.strip_prefix(root).expect("inside").to_string_lossy().as_bytes());
        bytes.push(0);
        bytes.extend(std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display())));
    }
    sha256_hex(&bytes)
}

/// The SDK freeze: the hash of the sorted `crates/mod-api/src/**` sources.
fn sdk_sha256() -> String {
    tree_sha256(&sdk().join("src"))
}

fn file_sha256(path: &Path) -> String {
    sha256_hex(&std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// The IEEE CRC-32 of `bytes`, as a zip entry records it.
fn crc32(bytes: &[u8]) -> u32 {
    let table: Vec<u32> = (0..256u32)
        .map(|mut c| {
            for _ in 0..8 {
                c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            c
        })
        .collect();
    !bytes.iter().fold(!0u32, |c, &b| table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8))
}

/// A zip archive of `entries`, stored without compression (a `.citymod` package).
fn zip_stored(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let u16_of = |n: usize| u16::try_from(n).expect("fits a zip field").to_le_bytes();
    let u32_of = |n: usize| u32::try_from(n).expect("fits a zip field").to_le_bytes();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len();
        let crc = crc32(data).to_le_bytes();
        // Version 2.0, no flags, stored, 1980-01-01 00:00.
        let common = [&[20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0][..], &crc, &u32_of(data.len()), &u32_of(data.len())].concat();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&common);
        out.extend_from_slice(&u16_of(name.len()));
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&[20, 0]);
        central.extend_from_slice(&common);
        central.extend_from_slice(&u16_of(name.len()));
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&u32_of(offset));
        central.extend_from_slice(name.as_bytes());
    }
    let central_at = out.len();
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&u16_of(entries.len()));
    out.extend_from_slice(&u16_of(entries.len()));
    out.extend_from_slice(&u32_of(central.len()));
    out.extend_from_slice(&u32_of(central_at));
    out.extend_from_slice(&[0, 0]);
    out
}

/// Fresh mods and settings folders with the package of `guest` installed, switched on and trusted.
fn install(guest: &Guest, wasm: &[u8]) -> (PathBuf, ModPaths) {
    let dir = scratch(guest.id);
    let paths = ModPaths { mods_dir: dir.join("Mods"), settings_dir: dir.join("ModSettings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let manifest = guest.manifest();
    let package = zip_stored(&[(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, wasm)]);
    std::fs::write(paths.mods_dir.join(format!("{}.{PACKAGE_EXTENSION}", guest.id)), package).expect("the package");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(guest.id).expect("a valid id"), true);
    choices.set_trusted(format!("{}@1.0.0", guest.id), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("the choices are saved");
    (dir, paths)
}

// ---------------------------------------------------------------------------------------------
// Running the guests.
// ---------------------------------------------------------------------------------------------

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

/// The demand types of the game's twelve tax blocks, in block order.
const BLOCK_TYPES: [u32; 12] =
    [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300, 0x4400];

/// One modifier update's facts: twelve blocks with taxes either side of the 9 % floor, an ordinance on one block,
/// stored economy on the industrial blocks and residential markets with and without vacancies.
fn facts() -> DemandModifiersRecord {
    let blocks = BLOCK_TYPES
        .iter()
        .zip((0usize..).zip(0i32..))
        .map(|(&demand_type, (at, i))| DemandBlockFacts {
            demand: 0x2_0000 | demand_type,
            demand_type,
            tax_min_milli: 7_000,
            tax_max_milli: [9_000, 10_500, 7_500, 20_000][at % 4],
            tax_avg_milli: [8_500, 9_800, 7_000, 15_000][at % 4],
            ordinance_factor_milli: if i == 1 { 1_100 } else { 1_000 },
            nation_economy_milli: 900 + 25 * i,
            stored_economy_milli: if i >= 8 { 150 - 10 * i } else { 0 },
            supply: [1_000, 800, 0][at % 3] + 10 * i,
            demand_value: [1_200, 600, 90][at % 3],
        })
        .collect();
    DemandModifiersRecord { system: economy_demand_system().0, date_day: 730_120, neutral_floor_milli: 9_000, blocks }
}

/// The economy guest alone, loaded by the av-mods runtime (deterministic) and asked through the slot's site as the
/// demand simulator asks it: its validated answer.
fn ask_economy(guest: &Guest, wasm: &[u8]) -> Result<DemandModifiersReply, String> {
    let (dir, paths) = install(guest, wasm);
    let mut mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: Vec::new(),
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    mods.bind_base_catalogue();
    let status = mods.rows().into_iter().find(|row| row.id.as_str() == guest.id).map(|row| row.status);
    let answer = if status == Some(ModStatus::Loaded(RunState::Running)) {
        let facts = facts();
        site::install(Session { mods, world: Box::new(Bare) });
        let answer = economy_demand(|| facts.clone());
        drop(site::uninstall());
        match answer {
            SlotAnswer::Values(reply) => validate_modifiers(&facts, &reply)
                .map(|()| reply)
                .map_err(|fault| format!("the answer is refused by the slot's validator: {fault:?}")),
            other => Err(format!("the owner answered no values: {other:?}")),
        }
    } else {
        Err(format!("the guest is not running: {status:?}"))
    };
    let _ = std::fs::remove_dir_all(&dir);
    answer
}

/// Boots the guest alone in the frozen game binary (`avenue --mod-run <id>`, no window, no city): its exit code and
/// error stream. A guest that booted and runs but has no command line answers `EXIT_NOT_SUBSCRIBED`.
fn boot_in_binary(engine: &Path, guest: &Guest, wasm: &[u8]) -> (Option<i32>, String) {
    let (dir, paths) = install(guest, wasm);
    let output = Command::new(engine)
        .args([avenue::mod_cli::FLAG, guest.id])
        .env(av_mods::names::MODS_ENV, &paths.mods_dir)
        .env(av_mods::names::SETTINGS_ENV, &paths.settings_dir)
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", engine.display()));
    let _ = std::fs::remove_dir_all(&dir);
    (output.status.code(), String::from_utf8_lossy(&output.stderr).into_owned())
}

/// The frozen engine binary: `AVENUE_FROZEN_BIN`, else the workspace's release build.
fn frozen_engine() -> PathBuf {
    let path = std::env::var_os(FROZEN_BIN_ENV)
        .map_or_else(|| repo().join(format!("target/release/avenue{}", std::env::consts::EXE_SUFFIX)), PathBuf::from);
    assert!(path.is_file(), "no engine binary at {} (the module docs give the gate command)", path.display());
    path
}

// ---------------------------------------------------------------------------------------------
// The gate.
// ---------------------------------------------------------------------------------------------

/// Behaviour: with the engine binary and the SDK frozen, every guest resolves to the SDK alone, builds for wasm32
/// from its own crate, the two economy implementations answer the same facts with different validated modifiers,
/// every guest boots and runs in the frozen binary, and the binary and the SDK hash the same afterwards.
/// Why: the plan's practical test is a second mod written against the public SDK with no engine change.
#[test]
#[ignore = "the second-author gate: needs the frozen engine binary (the module docs give the command)"]
fn second_author_needs_no_engine_change() {
    let engine = frozen_engine();
    let engine_sha256 = file_sha256(&engine);
    if let Some(recorded) = std::env::var_os(FROZEN_SHA_ENV) {
        assert_eq!(engine_sha256, recorded.to_string_lossy(), "the engine binary changed before the gate ran");
    }
    let sdk_before = sdk_sha256();
    let engine_names = engine_crates();

    let mut failures = Vec::new();
    let mut closures: BTreeMap<&str, Closure> = BTreeMap::new();
    for guest in &GUESTS {
        if !closures.contains_key(guest.workspace) {
            let root = fixtures().join(guest.workspace);
            match check_closure(&metadata(&root.join("Cargo.toml")), &root, &sdk(), &engine_names) {
                Ok(closure) => {
                    closures.insert(guest.workspace, closure);
                }
                Err(violations) => {
                    failures.push(format!("{}: {violations:?}", guest.workspace));
                    closures.insert(guest.workspace, Closure::default());
                }
            }
        }
    }

    let mut guests = Vec::new();
    let mut results = Vec::new();
    let mut economy_answers = BTreeMap::new();
    for guest in &GUESTS {
        let deps: Vec<String> =
            closures[guest.workspace].deps.get(guest.id).map(|deps| deps.iter().cloned().collect()).unwrap_or_default();
        if deps != [SDK_NAME] {
            failures.push(format!("{}: depends on {deps:?}, not the SDK alone", guest.id));
        }
        let wasm = build(guest);
        guests.push(json!({
            "id": guest.id,
            "fixture_sha256": tree_sha256(&guest.crate_dir()),
            "wasm_sha256": sha256_hex(&wasm),
            "wasm_bytes": wasm.len(),
            "deps": deps,
        }));

        let (code, stderr) = boot_in_binary(&engine, guest, &wasm);
        if code != Some(avenue::mod_cli::EXIT_NOT_SUBSCRIBED) {
            failures.push(format!("{}: the frozen binary did not run it (exit {code:?}): {stderr}", guest.id));
        }
        let mut result = json!({ "id": guest.id, "binary_exit": code });
        if matches!(guest.role, Role::Economy) {
            match ask_economy(guest, &wasm) {
                Ok(reply) => {
                    let values: Vec<[i64; 3]> = reply
                        .values
                        .iter()
                        .map(|v| {
                            [i64::from(v.demand), i64::from(v.tax_modifier_milli), i64::from(v.economy_modifier_milli)]
                        })
                        .collect();
                    result["economy_answer"] = json!(values);
                    economy_answers.insert(guest.id, values);
                }
                Err(why) => failures.push(format!("{}: {why}", guest.id)),
            }
        }
        results.push(result);
    }
    let mut answers = economy_answers.values();
    if let (Some(first), Some(second)) = (answers.next(), answers.next())
        && first == second
    {
        failures.push("the two economy implementations answered the same modifiers".to_owned());
    }
    if economy_answers.len() != 2 {
        failures.push(format!("{} of 2 economy implementations answered", economy_answers.len()));
    }

    let engine_after = file_sha256(&engine);
    let sdk_after = sdk_sha256();
    if engine_after != engine_sha256 {
        failures.push(format!("the engine binary changed: {engine_sha256} -> {engine_after}"));
    }
    if sdk_after != sdk_before {
        failures.push(format!("the SDK sources changed: {sdk_before} -> {sdk_after}"));
    }

    let evidence = std::env::var_os(EVIDENCE_ENV).map_or_else(|| scratch("evidence"), PathBuf::from);
    std::fs::create_dir_all(&evidence).expect("the evidence folder");
    let report = json!({
        "engine": engine.display().to_string(),
        "engine_sha256": engine_sha256,
        "engine_sha256_after": engine_after,
        "sdk_sha256": sdk_before,
        "sdk_sha256_after": sdk_after,
        "guests": guests,
        "results": results,
        "failures": failures,
    });
    let file = evidence.join("second_author.json");
    std::fs::write(&file, serde_json::to_vec_pretty(&report).expect("json")).expect("the evidence is written");
    println!("second-author evidence: {}", file.display());
    assert!(failures.is_empty(), "the second-author gate failed:\n{}", failures.join("\n"));
}

// ---------------------------------------------------------------------------------------------
// The checker's own tests (ordinary run).
// ---------------------------------------------------------------------------------------------

/// Behaviour: a guest manifest that adds `av-sim` next to the SDK is refused, both by the deny list (an engine
/// crate) and by the path rule (a path package outside the guest).
/// Why: a second implementation that imports the engine proves nothing about the public SDK.
#[test]
fn second_author_dependency_check_refuses_an_engine_crate() {
    let dir = scratch("negative");
    std::fs::create_dir_all(dir.join("src")).expect("a source folder");
    std::fs::write(dir.join("src/lib.rs"), "").expect("a source");
    let manifest = format!(
        "[package]\nname = \"probe\"\nversion = \"0.0.1\"\nedition = \"2024\"\n\n[dependencies]\n{SDK_NAME} = {{ path \
         = {:?} }}\nav-sim = {{ path = {:?} }}\n\n[workspace]\n",
        sdk().display().to_string(),
        repo().join("crates/av-sim").display().to_string(),
    );
    std::fs::write(dir.join("Cargo.toml"), manifest).expect("a manifest");
    // The game's lock file pins the engine's dependencies, so the offline resolve needs nothing new.
    std::fs::copy(repo().join("Cargo.lock"), dir.join("Cargo.lock")).expect("the lock file");

    let resolved = metadata(&dir.join("Cargo.toml"));
    let verdict = check_closure(&resolved, &dir, &sdk(), &engine_crates());
    let _ = std::fs::remove_dir_all(&dir);

    let violations = verdict.expect_err("a guest that pulls av-sim must be refused");
    assert!(violations.contains(&Violation::EngineCrate { name: "av-sim".to_owned() }), "{violations:?}");
    assert!(
        violations.iter().any(|v| matches!(v, Violation::ForeignPath { name, .. } if name == "av-sim")),
        "{violations:?}"
    );
    assert!(
        !violations.iter().any(|v| matches!(v, Violation::EngineCrate { name } | Violation::ForeignPath { name, .. }
            if name == SDK_NAME || name == "probe")),
        "the SDK and the guest itself are not violations: {violations:?}"
    );
}

/// Behaviour: an engine crate that does not come by path (a registry package named like one, in either spelling)
/// is refused by the deny list alone; an ordinary registry crate, the guest and the SDK are not.
/// Why: the path rule cannot see a published engine crate; only the deny list can.
#[test]
fn second_author_deny_list_refuses_an_engine_crate_from_a_registry() {
    let guest_root = scratch("registry");
    let sdk = sdk();
    let registry = "registry+https://github.com/rust-lang/crates.io-index";
    let package = |id: &str, name: &str, source: Option<&str>, manifest: &Path| json!({ "id": id, "name": name, "source": source, "manifest_path": manifest.join("Cargo.toml") });
    let elsewhere = Path::new("/registry/src");
    let resolved = json!({
        "packages": [
            package("guest", "guest", None, &guest_root),
            package("sdk", SDK_NAME, None, &sdk),
            package("fw", "framework", Some(registry), elsewhere),
            package("sim", "av_sim", Some(registry), elsewhere),
            package("serde", "serde", Some(registry), elsewhere),
        ],
        "workspace_members": ["guest"],
        "resolve": { "nodes": [
            { "id": "guest", "dependencies": ["sdk", "fw", "sim", "serde"] },
            { "id": "sdk", "dependencies": [] },
            { "id": "fw", "dependencies": [] },
            { "id": "sim", "dependencies": [] },
            { "id": "serde", "dependencies": [] },
        ]},
    });
    let verdict = check_closure(&resolved, &guest_root, &sdk, &engine_crates());
    let _ = std::fs::remove_dir_all(&guest_root);

    let mut violations = verdict.expect_err("registry engine crates must be refused");
    violations.sort();
    assert_eq!(
        violations,
        [Violation::EngineCrate { name: "av_sim".to_owned() }, Violation::EngineCrate { name: "framework".to_owned() }]
    );
}

/// Behaviour: the independent author's guest (`flat-demand`) resolves to the SDK alone.
/// Why: the checker must pass a guest that really uses only the public SDK, or the gate proves nothing.
#[test]
fn second_author_dependency_check_accepts_the_independent_guest() {
    let root = fixtures().join("flat-demand");
    let closure = check_closure(&metadata(&root.join("Cargo.toml")), &root, &sdk(), &engine_crates())
        .unwrap_or_else(|v| panic!("flat-demand depends on the SDK only: {v:?}"));
    assert_eq!(closure.deps.get("flat-demand"), Some(&BTreeSet::from([SDK_NAME.to_owned()])), "{closure:?}");
}
