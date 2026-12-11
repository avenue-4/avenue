//! Soak and corruption survival: entering and leaving a city many times does not leak, a Plugins and Mods folder
//! full of broken files does not stop the boot, and a real wasm guest packed as a `.citymod` runs in a city.
//!
//! Boots its own game in a child process per test and skips without game data. This exists only in Avenue: the
//! original has no mods, and its leaks are not a behaviour to compare against.

use std::path::{Path, PathBuf};

use av_e2e::{Game, child, ids};
use avenue_mod_api::{Command, EconomyCommand, Money};

/// The mods folder and the settings folder of this process, under the temp dir (the boot reads
/// `AVENUE_MODS` and `AVENUE_MODS_SETTINGS` once, so they are set before it).
fn mod_roots(tag: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("av-e2e-{tag}-{}", std::process::id()));
    (root.join("Mods"), root.join("ModSettings"))
}

fn point_mods_at(mods: &Path, settings: &Path) {
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", mods);
        std::env::set_var("AVENUE_MODS_SETTINGS", settings);
    }
}

/// Behaviour: entering the same city and leaving it for the region screen ten times in one game never
/// panics and the process's resident size grows by at most 150 MB net, and by at most 20 MB per cycle on average,
/// between the second and the last cycle.
/// Why: port-only; a render-state or city reference that survives each cycle (the leaks fixed in the
/// 3D render and the app's city reference count) would add a city's worth of memory per cycle. The size
/// is read only where the platform reports it (macOS, Linux).
#[test]
fn region_city_roundtrip_ten_times_without_panic_or_runaway_rss() {
    child::run(
        concat!(module_path!(), "::region_city_roundtrip_ten_times_without_panic_or_runaway_rss"),
        |g: &mut Game| -> Result<(), String> {
            const CYCLES: usize = 10;
            const MAX_NET_GROWTH_MB: u64 = 150;
            const MAX_GROWTH_PER_CYCLE_MB: u64 = 20;
            let mut after_warmup = 0u64;
            let mut sizes = Vec::new();
            for cycle in 1..=CYCLES {
                g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
                g.ensure(g.in_city(), format!("cycle {cycle}: no city view after loading"))?;
                g.tap(ids::speed::FAST)?; // load_city_from_data leaves the city paused
                g.frames(30);
                g.to_region("London")?;
                g.ensure(g.on_region_screen(), format!("cycle {cycle}: no region screen after leaving the city"))?;
                let mb = av_test::rss_mb();
                sizes.push(mb);
                if cycle == 2 {
                    after_warmup = mb;
                }
            }
            g.ensure(sizes.len() == CYCLES, format!("only {} of {CYCLES} cycles ran", sizes.len()))?;
            let last = *sizes.last().unwrap_or(&0);
            eprintln!("soak: resident MB after each cycle {sizes:?}");
            if after_warmup == 0 {
                // `rss_mb()` reports 0 where the platform gives no resident size (everything but macOS and Linux).
                eprintln!(
                    "soak: NOTE the resident size is not reported on this platform: the {CYCLES} cycles ran \
                     without a panic, but memory growth was NOT checked"
                );
            } else {
                let growth = last.saturating_sub(after_warmup);
                g.ensure(
                    growth <= MAX_NET_GROWTH_MB,
                    format!("resident size grew {growth} MB between cycle 2 ({after_warmup}) and {CYCLES} ({last}): {sizes:?}"),
                )?;
                let per_cycle = growth / u64::try_from(CYCLES - 2).unwrap_or(1);
                g.ensure(
                    per_cycle <= MAX_GROWTH_PER_CYCLE_MB,
                    format!("resident size grows {per_cycle} MB per cycle after the warm-up: {sizes:?}"),
                )?;
            }
            Ok(())
        },
    );
}

/// The files of a broken Plugins folder: a truncated database, an empty `.dat` and garbage with a plugin
/// extension.
fn write_broken_plugins() {
    let user = av_test::user_dirs_root().join(format!("{:010}", std::process::id()));
    let plugins = user.join("Plugins");
    std::fs::create_dir_all(&plugins).expect("Plugins folder");
    let mut truncated = b"DBPF\x01\x00\x00\x00".to_vec();
    truncated.extend_from_slice(&[
        0xa7, 0x13, 0x5c, 0xee, 0x01, 0x80, 0x44, 0x9b, 0x02, 0xfd, 0x71, 0x08, 0x3e, 0xc4, 0x59, 0xd0, 0x6b, 0x12,
        0xaa, 0x37,
    ]);
    std::fs::write(plugins.join("truncated.dat"), truncated).expect("truncated.dat");
    std::fs::write(plugins.join("empty.dat"), []).expect("empty.dat");
    let garbage: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    std::fs::write(plugins.join("garbage.sc4lot"), garbage).expect("garbage.sc4lot");
}

fn write_broken_mods() {
    let (mods, settings) = mod_roots("corrupt");
    let _ = std::fs::remove_dir_all(mods.parent().expect("root"));
    std::fs::create_dir_all(&mods).expect("Mods folder");
    std::fs::create_dir_all(&settings).expect("settings folder");
    std::fs::write(mods.join("garbage.citymod"), [0x13u8, 0x37, 0xde, 0xad, 0xbe, 0xef, 0x00, 0xff, 0x50, 0x4b])
        .expect("garbage.citymod");
    let folder = mods.join("broken_folder");
    std::fs::create_dir_all(&folder).expect("mod folder");
    std::fs::write(folder.join("mod.toml"), "id = \"broken\nname = [[[\nkind == wasm").expect("mod.toml");
    point_mods_at(&mods, &settings);
}

/// Behaviour: with truncated, empty and garbage plugin files and a corrupt `.citymod` and a mod folder with
/// a malformed `mod.toml` in the user's folders, the game boots, loads a city and runs it for days.
/// Why: port-only; files a player drops in by mistake (a half-downloaded plugin, a broken mod) must never
/// stop the game.
#[test]
fn corrupt_dbpf_and_corrupt_mod_files_do_not_crash_boot() {
    child::before_boot(|| {
        write_broken_plugins();
        write_broken_mods();
    });
    child::run(
        concat!(module_path!(), "::corrupt_dbpf_and_corrupt_mod_files_do_not_crash_boot"),
        |g: &mut Game| -> Result<(), String> {
            g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
            g.ensure(g.in_city(), "no city view with broken plugin and mod files around")?;
            // Discovery really saw both broken mods and rejected them (they are not just absent): each shows up in
            // the host's problem list, and neither runs.
            let problems =
                av_mods::site::with_mods(|m| m.problems().iter().map(ToString::to_string).collect::<Vec<_>>())
                    .ok_or("no mod host: the broken mods were never looked at")?;
            for broken in ["garbage.citymod", "broken_folder"] {
                g.ensure(
                    problems.iter().any(|p| p.contains(broken)),
                    format!("discovery did not report {broken} as a problem: {problems:?}"),
                )?;
            }
            let rows = av_mods::site::with_mods(|m| m.rows()).ok_or("no mod host")?;
            g.ensure(
                rows.iter().all(|r| r.status != av_mods::ModStatus::Loaded(av_mods::RunState::Running)),
                format!("a broken mod runs: {rows:?}"),
            )?;
            let date0 = g.date()?;
            g.tap(ids::speed::FAST)?;
            g.wait_until("the city clock moves", 20_000, |g| g.date().is_ok_and(|d| d != date0))?;
            g.check_invariants()
        },
    );
}

// ---- a real wasm guest ---------------------------------------------------------------------------

/// The bytes the guest sends to the host as its command: `Economy(Deposit(Money(5)))`, which needs the `funds`
/// capability.
fn deposit() -> Vec<u8> {
    avenue_mod_api::wire::to_bytes(&Command::Economy(EconomyCommand::Deposit(Money(5))))
}
/// Where the guest keeps [`deposit`] in its memory.
const DEPOSIT_AT: u8 = 0x80;

fn leb(mut value: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn section(id: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![id];
    leb(content.len(), &mut out);
    out.extend_from_slice(content);
    out
}

fn vector(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    leb(items.len(), &mut out);
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn name(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    leb(text.len(), &mut out);
    out.extend_from_slice(text.as_bytes());
    out
}

fn body(code: &[u8]) -> Vec<u8> {
    // No locals, then the code and the closing `end`.
    let mut inner = vec![0u8];
    inner.extend_from_slice(code);
    inner.push(0x0b);
    let mut out = Vec::new();
    leb(inner.len(), &mut out);
    out.extend_from_slice(&inner);
    out
}

/// A wasm guest assembled by hand, so the test needs no text-format reader. It subscribes to the month hook, asks
/// for 1% of a tick and, on every call, sends [`deposit`] to the host (a command it holds no capability for) and
/// answers nothing. Its manifest lists no capability.
fn guest_wasm() -> Vec<u8> {
    const I32: u8 = 0x7f;
    const I64: u8 = 0x7e;
    const F32: u8 = 0x7d;
    let func = |params: &[u8], results: &[u8]| {
        let mut out = vec![0x60];
        leb(params.len(), &mut out);
        out.extend_from_slice(params);
        leb(results.len(), &mut out);
        out.extend_from_slice(results);
        out
    };
    // 0 command (i32 i32), 1 subscribe (i32), 2 share (f32), 3 alloc, 4 free, 5 api, 6 register, 7 call, 8 job
    let types = vector(&[
        func(&[I32, I32], &[]),
        func(&[I32], &[]),
        func(&[F32], &[]),
        func(&[I32], &[I32]),
        func(&[I32, I32], &[]),
        func(&[], &[I32]),
        func(&[], &[]),
        func(&[I32, I32, I32], &[I64]),
        func(&[I32, I32, I32], &[]),
    ]);
    let import = |function: &str, ty: u8| {
        let mut out = name("host");
        out.extend_from_slice(&name(function));
        out.extend_from_slice(&[0x00, ty]);
        out
    };
    let imports = vector(&[import("command", 0), import("subscribe", 1), import("share", 2)]);
    let functions = vector(&[vec![3], vec![4], vec![5], vec![6], vec![7], vec![8]]);
    let memory = vector(&[vec![0x00, 0x01]]);
    let export = |export_name: &str, kind: u8, index: u8| {
        let mut out = name(export_name);
        out.extend_from_slice(&[kind, index]);
        out
    };
    let exports = vector(&[
        export("memory", 0x02, 0),
        export("mod_alloc", 0x00, 3),
        export("mod_free", 0x00, 4),
        export("mod_api", 0x00, 5),
        export("mod_register", 0x00, 6),
        export("mod_call", 0x00, 7),
        export("mod_job", 0x00, 8),
    ]);
    let mut share = vec![0x43];
    share.extend_from_slice(&0.01f32.to_le_bytes());
    let code = vector(&[
        body(&[0x41, 0x80, 0xc0, 0x00]),                                        // mod_alloc: 8192
        body(&[]),                                                              // mod_free
        body(&[0x41, 0x80, 0x80, 0x04]),                                        // mod_api: 1.0 packed
        body(&[&[0x41, 0x02, 0x10, 0x01][..], &share, &[0x10, 0x02]].concat()), // subscribe(2), share(0.01)
        body(&[0x41, DEPOSIT_AT, 0x01, 0x41, deposit().len() as u8, 0x10, 0x00, 0x42, 0x00]), // command(...); 0i64
        body(&[]),                                                              // mod_job
    ]);
    let mut segment = vec![0x00, 0x41, DEPOSIT_AT, 0x01, 0x0b];
    leb(deposit().len(), &mut segment);
    segment.extend_from_slice(&deposit());
    let data = vector(&[segment]);
    let mut module = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
    for (id, content) in [(1, types), (2, imports), (3, functions), (5, memory), (7, exports), (10, code), (11, data)] {
        module.extend_from_slice(&section(id, &content));
    }
    module
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zip archive with the files stored uncompressed.
fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let le16 = |v: usize| u16::try_from(v).expect("fits").to_le_bytes();
    let le32 = |v: usize| u32::try_from(v).expect("fits").to_le_bytes();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let offset = out.len();
        let crc = crc32(data).to_le_bytes();
        // local header
        out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
        out.extend_from_slice(&crc);
        out.extend_from_slice(&le32(data.len()));
        out.extend_from_slice(&le32(data.len()));
        out.extend_from_slice(&le16(name.len()));
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        // central directory entry
        central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]);
        central.extend_from_slice(&crc);
        central.extend_from_slice(&le32(data.len()));
        central.extend_from_slice(&le32(data.len()));
        central.extend_from_slice(&le16(name.len()));
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&le32(offset));
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len();
    out.extend_from_slice(&central);
    out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
    out.extend_from_slice(&le16(files.len()));
    out.extend_from_slice(&le16(files.len()));
    out.extend_from_slice(&le32(central.len()));
    out.extend_from_slice(&le32(cd_offset));
    out.extend_from_slice(&[0, 0]);
    out
}

const GOOD: &str = "echo_guest";
/// Brings a `[ui]` part without listing the `ui` capability, so the manifest is refused.
const DENIED: &str = "no_ui_capability";

fn enable_wasm_mods() {
    let (mods, settings) = mod_roots("wasm");
    let _ = std::fs::remove_dir_all(mods.parent().expect("root"));
    std::fs::create_dir_all(&mods).expect("Mods folder");
    std::fs::create_dir_all(&settings).expect("settings folder");
    let manifest = |id: &str, extra: &str| {
        format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = []\n{extra}"
        )
    };
    for (id, extra) in [(GOOD, ""), (DENIED, "\n[ui]\ntheme = \"x\"\n")] {
        let manifest = manifest(id, extra);
        let zip = stored_zip(&[("mod.toml", manifest.as_bytes()), ("mod.wasm", &guest_wasm())]);
        std::fs::write(mods.join(format!("{id}.citymod")), zip).expect("package");
    }
    let mut choices = av_mods::Choices::default();
    for id in [GOOD, DENIED] {
        choices.set_enabled(av_mods::ModId::new(id).expect("id"), true);
    }
    av_mods::ChoiceStore::in_folder(&settings).save(&choices).expect("choices.toml");
    point_mods_at(&mods, &settings);
}

/// Why the host turned a mod away, whichever list it is in: a Mods-screen row that is refused or failed, or (when
/// the package could not even be read into a row) a load problem that names the mod.
fn refusal_of(id: &str) -> Option<String> {
    av_mods::site::with_mods(|m| {
        let row = m.rows().into_iter().find(|r| r.id.as_str() == id);
        match row.map(|r| r.status) {
            Some(av_mods::ModStatus::Refused(why)) => return Some(format!("refused: {why}")),
            Some(av_mods::ModStatus::Failed(why)) => return Some(format!("failed: {why}")),
            Some(av_mods::ModStatus::Loaded(av_mods::RunState::Running)) => return None,
            Some(other) => return Some(format!("not running: {other:?}")),
            None => {}
        }
        m.problems().iter().map(ToString::to_string).find(|p| p.contains(id)).map(|p| format!("problem: {p}"))
    })
    .flatten()
}

/// Behaviour: a wasm guest packed as a `.citymod` and enabled loads in a real city, is called when its
/// month hook fires and ends Running with no cut; when it sends a command it holds no capability for (a deposit
/// without `funds`) the host drops it, says so in the mod's log, and the guest stays healthy; a package whose
/// manifest asks for a `[ui]` part without the `ui` capability is refused with a stated reason, not just absent.
/// Why: port-only (docs/MODDING.md); the sandbox runs player code, so a guest must run, a command outside its
/// capabilities must be dropped cleanly, and a manifest that overreaches must be refused.
#[test]
fn wasm_guest_mod_loads_and_executes_in_sandbox() {
    child::before_boot(enable_wasm_mods);
    child::run(
        concat!(module_path!(), "::wasm_guest_mod_loads_and_executes_in_sandbox"),
        |g: &mut Game| -> Result<(), String> {
            g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
            g.tap(ids::speed::FAST)?; // load_city_from_data leaves the city paused
            g.wait_until("the guest was called", 20_000, |_| {
                av_mods::site::with_mods(|m| m.stats(GOOD)).flatten().is_some_and(|s| s.calls > 0)
            })?;
            // Several months, so the dropped command is seen more than once and the guest keeps being called.
            let calls_before = av_mods::site::with_mods(|m| m.stats(GOOD)).flatten().map_or(0, |s| s.calls);
            g.wait_until("the guest was called again", 20_000, |_| {
                av_mods::site::with_mods(|m| m.stats(GOOD)).flatten().is_some_and(|s| s.calls > calls_before)
            })?;
            let stats = av_mods::site::with_mods(|m| m.stats(GOOD)).flatten().ok_or("no stats for the guest")?;
            g.ensure(stats.cuts == 0 && stats.overruns == 0, format!("the guest was cut or overran: {stats:?}"))?;
            let rows = av_mods::site::with_mods(|m| m.rows()).ok_or("no mod host")?;
            let status = |id: &str| rows.iter().find(|r| r.id.as_str() == id).map(|r| r.status.clone());
            g.ensure(
                status(GOOD) == Some(av_mods::ModStatus::Loaded(av_mods::RunState::Running)),
                format!("the guest is not Running: {:?}", status(GOOD)),
            )?;
            // The gated command: a deposit is an economy command, dropped by the host for the missing `funds`
            // capability with a line in the mod's log on every call, the guest not penalised.
            let log = av_mods::site::with_mods(|m| m.log_lines(GOOD).join("\n")).ok_or("no mod host")?;
            let dropped = "the economy command was dropped: the manifest does not list the capability \"funds\"";
            g.ensure(
                log.matches(dropped).count() >= 2,
                format!("the host did not report dropping the guest's deposit on each of its calls: {log:?}"),
            )?;
            // The mod without the `ui` capability: an explicit refusal with a reason, never `Running`, never silent.
            let why = refusal_of(DENIED).ok_or("the mod without the ui capability was neither refused nor reported")?;
            eprintln!("wasm: {DENIED} was turned away: {why}");
            g.ensure(
                why.contains("ui"),
                format!("the refusal of the mod without the ui capability does not say why: {why}"),
            )?;
            g.check_invariants()
        },
    );
}
