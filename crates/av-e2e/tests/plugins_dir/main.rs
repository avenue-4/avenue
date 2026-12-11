//! Smoke tests of the game with any user's `Plugins/` folder, named by `AVENUE_TEST_PLUGINS_DIR`.
//!
//! A test binary of its own, in a subfolder of `tests/`, so the `it` binary neither contains nor
//! lists it. No plugin file is part of the checkout: without the variable each test says so and
//! passes. The folder is only read. `tools/sc4plugins_bisect.py` runs these tests and narrows a
//! failure down to the plugin that causes it.
//!
//! The game tests run on the wall clock, so plugins load in the order a player gets.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use av_e2e::{Game, Menu, Template, child, templates};
use persist::{DBPF, ResourceKey};

const PLUGINS_ENV: &str = "AVENUE_TEST_PLUGINS_DIR";
/// The record type of a database's compression directory, which is no resource.
const DIRECTORY_TYPE: u32 = 0xE86B_1EEF;

/// Every menu with a catalog that a player opens to place something.
const MENUS: [Menu; 16] = [
    Menu::Roads,
    Menu::Highways,
    Menu::Rail,
    Menu::Transit,
    Menu::Air,
    Menu::Sea,
    Menu::Power,
    Menu::Water,
    Menu::Garbage,
    Menu::Police,
    Menu::Fire,
    Menu::Health,
    Menu::Education,
    Menu::Parks,
    Menu::Landmarks,
    Menu::Rewards,
];

/// The folder under test, or `None` after saying why `test` does not run.
fn plugins_dir(test: &str) -> Option<PathBuf> {
    let gated = av_test::skips_fail();
    let Some(value) = std::env::var_os(PLUGINS_ENV).filter(|v| !v.is_empty()) else {
        assert!(
            !gated,
            "{test}: {PLUGINS_ENV} is not set and {} is set: the test cannot run, and a skip would pass it",
            av_test::NO_SKIP_ENV
        );
        eprintln!("skip {test}: {PLUGINS_ENV} is not set (name a Plugins folder to run it)");
        return None;
    };
    match std::fs::canonicalize(&value) {
        Ok(dir) if dir.is_dir() => Some(dir),
        _ => {
            assert!(
                !gated,
                "{test}: {PLUGINS_ENV}={} is not a directory and {} is set: a skip would pass it",
                value.display(),
                av_test::NO_SKIP_ENV
            );
            eprintln!("skip {test}: {PLUGINS_ENV}={} is not a directory", value.display());
            None
        }
    }
}

/// Every file below `dir` that has a database extension, following links, each folder once.
fn database_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if !std::fs::canonicalize(&d).is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&d) else {
            eprintln!("plugins_dir: cannot list {}", d.display());
            continue;
        };
        for path in entries.flatten().map(|e| e.path()) {
            if path.is_dir() {
                stack.push(path);
            } else if persist::dbpf::is_plugin_file_name(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// Opens one database, checks that its index and records lie inside the file and unpacks every
/// compressed record. The index bounds are checked first because the reader reserves memory for
/// as many entries as the header claims.
/// Records whose strict RefPack decode failed but the game's tolerant decoder accepts.
static TOLERANT_RECORDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn read_database(path: &Path) -> Result<DBPF, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let mut reader = BufReader::new(file);
    let mut header = [0u8; 48];
    reader.read_exact(&mut header).map_err(|e| format!("header: {e}"))?;
    if header[0..4] != persist::dbpf::DBPF_MAGIC {
        return Err("no DBPF header at offset 0".into());
    }
    let word = |at: usize| u64::from(u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]));
    let (count, offset) = (word(0x24), word(0x28));
    if offset + count * 20 > len {
        return Err(format!("the index ({count} entries at {offset}) passes the end of the file ({len} bytes)"));
    }
    reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let db = DBPF::read(&mut reader).map_err(|e| e.to_string())?;
    for entry in &db.entries {
        let end = u64::from(entry.offset) + u64::from(entry.size);
        if end > len {
            return Err(format!("record {:x?} ends at {end}, past the end of the file ({len} bytes)", entry.tgi));
        }
        if entry.compressed {
            if let Err(e) = db.read_entry(&mut reader, entry) {
                // The game decodes a valid-header stream even when its body is damaged: count it, do not fail.
                let raw = db.read_entry_raw(&mut reader, entry).map_err(|e| format!("record {:x?}: {e}", entry.tgi))?;
                let tolerant = raw.len() >= 9
                    && framework::refpack::is_compressed(&raw[4..])
                    && framework::refpack::decompress_like_game(&raw[4..]).is_some();
                if !tolerant {
                    return Err(format!("record {:x?}: {e}", entry.tgi));
                }
                TOLERANT_RECORDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    Ok(db)
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).expect("a link to a plugin");
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    let made = if from.is_dir() {
        std::os::windows::fs::symlink_dir(from, to)
    } else {
        std::os::windows::fs::symlink_file(from, to)
    };
    // Without the symlink privilege a file can be copied; a folder's link must work.
    if made.is_err() && from.is_file() {
        std::fs::copy(from, to).expect("a copy of a plugin");
    } else {
        made.expect("a link to a plugin folder");
    }
}

/// Makes the folder under test the user `Plugins/` folder of this child's game.
///
/// The boot empties the user directory before it creates `Regions/` in it, so anything put there
/// earlier is lost. A folder of links is therefore prepared beside it, and a watcher thread moves
/// it in with one rename as soon as `Regions/` appears, well before the game reads its plugins.
/// [`check_mounted`] fails the test if that did not happen.
fn mount_plugins() {
    let source = plugins_dir("mount").expect("the parent checked the folder");
    let pid = std::process::id();
    let user = av_test::user_dirs_root().join(format!("{pid:010}"));
    let stage = std::env::temp_dir().join(format!("av-e2e-plugins-{pid}"));
    let _ = std::fs::remove_dir_all(&user);
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).expect("the staging folder");
    for entry in std::fs::read_dir(&source).expect("the Plugins folder under test") {
        let entry = entry.expect("a Plugins entry");
        link(&entry.path(), &stage.join(entry.file_name()));
    }
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !user.join("Regions").is_dir() {
            if Instant::now() > deadline {
                return;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        if let Err(e) = std::fs::rename(&stage, user.join("Plugins")) {
            eprintln!("plugins_dir: cannot move the Plugins folder into the user directory: {e}");
        }
    });
    // SAFETY: runs in the child before the game boots; the watcher thread reads no environment.
    unsafe { std::env::set_var("SC4TEST_WALLCLOCK", "1") };
}

/// Fails unless the booted game has the folder under test mounted and knows a resource of it.
fn check_mounted(g: &Game) -> Result<(), String> {
    let source = plugins_dir("check").ok_or("the Plugins folder under test is gone")?;
    let mounted = g.k.user_dir.join("Plugins");
    for entry in std::fs::read_dir(&source).map_err(|e| e.to_string())? {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        g.ensure(mounted.join(&name).exists(), format!("{} is not mounted in {}", name.display(), mounted.display()))?;
    }
    // The first and the last plugin in load order: a tail dropped past a descriptor limit must not pass.
    let probe_of = |p: &PathBuf| {
        let db = read_database(p).ok()?;
        let tgi = db.entries.iter().map(|e| e.tgi).find(|t| t.type_id != DIRECTORY_TYPE)?;
        Some((p.clone(), ResourceKey { type_id: tgi.type_id, group_id: tgi.group_id, instance_id: tgi.instance_id }))
    };
    let files: Vec<PathBuf> = database_files(&mounted)
        .into_iter()
        .filter(|p| !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sc4")))
        .collect();
    let probes: Vec<_> =
        files.iter().find_map(probe_of).into_iter().chain(files.iter().rev().find_map(probe_of)).collect();
    if probes.is_empty() {
        eprintln!("plugins_dir: no readable plugin database to probe the resource manager with");
        return Ok(());
    }
    let resources = avenue::res::resource_manager_service().ok_or("no resource manager")?;
    for (path, key) in probes {
        g.ensure(
            resources.test_for_key(&key),
            format!("the game did not load {}: {key:x?} is unknown", path.display()),
        )?;
    }
    Ok(())
}

fn check_no_modal(g: &Game, after: &str) -> Result<(), String> {
    g.ensure(g.modal().is_none(), format!("modal window {:x?} is stuck after {after}", g.modal()))
}

/// Opens a menu and lists it; a first open that shows nothing is tried once more.
fn menu_rows(g: &Game, menu: Menu) -> Result<usize, String> {
    let mut rows = 0;
    for _ in 0..2 {
        g.open_menu(menu)?;
        g.frames(3);
        rows = g.catalog().len();
        if rows > 0 {
            break;
        }
    }
    Ok(rows)
}

/// The game boots with the plugins, and every catalog menu of a new city opens and lists rows.
/// Landmarks and Rewards may be closed to a new city, so they are only reported.
#[test]
fn boot_and_scan_all_catalog_menus() {
    if plugins_dir("boot_and_scan_all_catalog_menus").is_none() {
        return;
    }
    child::before_boot(mount_plugins);
    child::run(concat!(module_path!(), "::boot_and_scan_all_catalog_menus"), |g: &mut Game| {
        eprintln!("plugins_dir: boot {:.1} s", g.k.boot_time.as_secs_f64());
        check_mounted(g)?;
        let t = Instant::now();
        g.load_template(Template::FlatEmpty)?;
        eprintln!("plugins_dir: city load {:.1} s", t.elapsed().as_secs_f64());
        check_no_modal(g, "the city load")?;
        let mut problems = Vec::new();
        for menu in MENUS {
            let optional = matches!(menu, Menu::Landmarks | Menu::Rewards);
            let t = Instant::now();
            match menu_rows(g, menu) {
                Ok(rows) => {
                    eprintln!("plugins_dir: {menu:?}: {rows} rows in {:.2} s", t.elapsed().as_secs_f64());
                    if rows == 0 && !optional {
                        problems.push(format!("{menu:?}: the catalog lists no row"));
                    }
                }
                Err(e) if optional => {
                    eprintln!("plugins_dir: {menu:?}: not open: {}", e.lines().next().unwrap_or_default());
                }
                Err(e) => problems.push(format!("{menu:?}: the menu did not open: {e}")),
            }
            check_no_modal(g, &format!("{menu:?}"))?;
        }
        g.cancel()?;
        g.ensure(problems.is_empty(), problems.join("\n"))?;
        g.check_state()
    });
}

/// A grown city loads with the plugins, runs two months, and survives a save, a return to the
/// region and a reload.
#[test]
fn load_basic_city_simulate_and_save_reload() {
    if plugins_dir("load_basic_city_simulate_and_save_reload").is_none() {
        return;
    }
    child::before_boot(mount_plugins);
    child::run(concat!(module_path!(), "::load_basic_city_simulate_and_save_reload"), |g: &mut Game| {
        eprintln!("plugins_dir: boot {:.1} s", g.k.boot_time.as_secs_f64());
        check_mounted(g)?;
        g.load_template(Template::Basic)?;
        g.check_state()?;
        let start = g.date()?;
        let run = g.run_months(2)?;
        let end = g.date()?;
        eprintln!("plugins_dir: {} days in {} ms, {start:?} -> {end:?}", run.days, run.wall_ms);
        g.ensure(
            end.month_index() >= start.month_index() + 2,
            format!("the date went only from {start:?} to {end:?}"),
        )?;
        check_no_modal(g, "two months")?;
        g.check_state()?;
        let state = format!("{:?}", g.snapshot()?);
        g.ensure(!state.contains("NaN"), "the city state holds a NaN after two months")?;
        let saved = g.k.save_city_now()?;
        eprintln!("plugins_dir: saved {}", saved.display());
        g.to_region(templates::REGION)?;
        g.ensure(g.on_region_screen(), "no region screen after leaving the city")?;
        g.reload_city(Template::Basic.city_name())?;
        g.ensure(g.date()? == end, format!("the reloaded date is {:?}, saved at {end:?}", g.date()?))?;
        check_no_modal(g, "the reload")?;
        g.check_state()
    });
}

/// Every database below the folder opens, and every compressed record in it unpacks.
/// Needs no game data.
#[test]
fn parse_every_dbpf_in_plugins_dir() {
    let Some(dir) = plugins_dir("parse_every_dbpf_in_plugins_dir") else {
        return;
    };
    let t = Instant::now();
    let files = database_files(&dir);
    let mut entries = 0;
    let mut bad = Vec::new();
    for path in &files {
        let read = std::panic::catch_unwind(|| read_database(path))
            .unwrap_or_else(|_| Err("the reader panicked (message above)".into()));
        match read {
            Ok(db) => entries += db.entry_count(),
            Err(e) => bad.push(format!("{}: {e}", path.display())),
        }
    }
    eprintln!(
        "plugins_dir: {} files, {entries} entries, {} unreadable, {:.2} s",
        files.len(),
        bad.len(),
        t.elapsed().as_secs_f64()
    );
    let tolerant = TOLERANT_RECORDS.load(std::sync::atomic::Ordering::Relaxed);
    if tolerant > 0 {
        eprintln!("plugins_dir: warning: {tolerant} records decode only with the game's tolerant RefPack reader");
    }
    assert!(bad.is_empty(), "unreadable or corrupt databases:\n{}", bad.join("\n"));
}
