//! Determinism check: the kernel in deterministic mode loads London/Kensington, runs a number of frames (one sim step each) and dumps the city (`avenue::city_dump`) in two separate processes. The two dumps must be identical. Run with `cargo test -p av-test --test determinism`. Without the game data it reports the test ignored (failed under `AVENUE_NO_SKIP`, as the merge gate runs it). `SC4TEST_DET_FRAMES` sets the frame count (default [`DEFAULT_FRAMES`]).
//! The default run must cross at least [`MIN_MONTH_ENDS`] month ends: the budget, demand and traffic path search run their monthly passes there, and the city is dumped again on the first frame of each new month, so those passes are compared, not only the days around the load (Kensington loads on 2006-03-31; a frame is about a quarter of a game day, B0017).
//! Each run is a child process of this binary (`SC4TEST_DET_OUT=<file>`), so nothing from one run (process statics, allocator state) leaks into the other.
//! The two runs load the city on frames at different phases of the idle interval (`SC4TEST_DET_PHASE`: the tick counter modulo 4 before the load, 0 and 2), as two boots of different lengths do. The dump of each run also records the 24-hour clock's time of day after every frame (an idle service). Without the phase pin (`Framework::e2e_align_tick_phase`), the clock moves on different frames and the staged-city cases drift apart from month 3.
//! The dump also records the game thread's arena allocations of every frame (blocks and bytes, `av_test::arena`). Several containers are hashed by object address (the animation tick buckets, `address >> 3`), and the arena makes those addresses repeat only while the allocation sequence repeats. A std `HashMap` on the game thread (its hasher is seeded per process) grew at different points in each run. That moved the construction occupants to other addresses, swapped the order their cranes drew from the shared occupant random source, and the staged cities lost or gained props at m05.
//! Counts alone missed a reorder: the message server's notification table (another std `HashMap`) grew at a different point of city loading in each run, with the same blocks and bytes per frame. So each alloc line also carries the arena's fingerprint of allocation order (`av_test::arena::sequence`), and runs 1 and 3 must agree on it from the boot on.
//! Run 1 goes while the first temporary file name the game tries is taken in the system's temporary folder, as another game process takes it (B0574). The game copies each region city's thumbnails to a temporary file named from `time()`, which the deterministic mode fixes, so every deterministic game on the machine tries the same names; when one was taken (concurrent kernel tests, the suite's workers), the game tried other names, allocated differently while loading the region, and every later object sat at another address. Each kernel gives its game a temporary folder of its own (`framework::os::set_temp_folder`), so run 1 must allocate as run 3 does.
//! The runs differ in their job pool too (B0536): run 1 is sequential (`AVENUE_THREADS=1`, `RAYON_NUM_THREADS=1`), runs 2 and 3 use eight workers (`=8`) with the bands of every parallel job delayed so they finish in reverse order (`AVENUE_THREADS_JITTER=1`, `framework::threads`). The game is single-threaded, so neither may change anything: each run also saves the city at the end, and the three saves must hold the same records (`av_test::save_records::differences`, without the bytes that change with every process).
//! The text also lists the simulator's agent sets after the load and at every month end (`# agents`, B0535): each agent's name and the rank of its target's address among all the agents, the order the simulation visits them in. The agents are keyed by address, so an order that changes from run to run (or with the thread count) shows up here.

use av_iface::prelude::ctx;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const RSS_LIMIT_MB: u64 = 4000;

/// The test's name in libtest's lines.
const TEST_NAME: &str = "kensington_two_processes_same_dump";

/// Frames of the default run: from the load on March 31 past May 1 with some margin (about 50 game days).
const DEFAULT_FRAMES: u32 = 200;

/// Month ends the default run must cross (April 1 and May 1 from the March 31 load).
const MIN_MONTH_ENDS: u32 = 2;

/// The line that counts the month ends of a run (its number is compared between runs too).
const MONTH_ENDS_LINE: &str = "# month ends crossed: ";

/// GameData/Regions/London/City - Kensington.sc4 copied into the kernel's user dir, then the
/// region and `LoadCity` "Kensington" (the kernel's own entry; the sc4scn driver it used before is
/// gone with the .scn path, kernel/L1c).
fn enter_kensington(k: &av_test::Kernel) -> Result<(), String> {
    let (region, file) = ("London", "City - Kensington.sc4");
    let src = k.game_data.join("Regions").join(region).join(file);
    let dst = k.user_dir.join("Regions").join(region);
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    k.load_region(region)?;
    let t = k.load_city("Kensington")?;
    eprintln!("av-test: LoadCity \"Kensington\" {:.2}s, RSS {} MB", t.as_secs_f64(), av_test::rss_mb());
    Ok(())
}

/// The city's simulation date as (year, month, day), or the reason there is none.
fn date() -> String {
    let d = ctx().try_city().and_then(|c| c.get_simulator()).and_then(|s| s.get_sim_date());
    match d {
        Some(d) => format!("({}, {}, {})", d.year(), d.month(), d.day_of_month()),
        None => "no simulator date".into(),
    }
}

/// The city's simulation (year, month), None without a simulator date.
fn year_month() -> Option<(u32, u32)> {
    let d = ctx().try_city().and_then(|c| c.get_simulator()).and_then(|s| s.get_sim_date())?;
    Some((d.year(), d.month()))
}

/// The 24-hour clock's time of day (TwentyFourHourClock GetHour/GetMinute/GetSeconds).
fn time_of_day() -> String {
    use av_iface::TwentyFourHourClockInterface;
    match avenue::twenty_four_hour_clock::TwentyFourHourClock::current() {
        Some(c) => format!("{:02}:{:02}:{:02}", c.get_hour(), c.get_minute(), c.get_seconds()),
        None => "no 24-hour clock".into(),
    }
}

/// The simulator's agent sets in the order a simulation pass visits them, one `# agents` line per non-empty set:
/// each agent as `name#rank`, rank = the place of its target's address among the targets of all the sets (so one
/// agent has the same rank in every set it is in).
fn agents() -> String {
    let Some(sim) = av_ui::simulator::Simulator::current() else { return "# agents: no simulator\n".into() };
    let sets: Vec<_> = (0..11).map(|i| sim.agent_list(i)).collect();
    let mut keys: Vec<usize> = sets.iter().flatten().map(|a| a.0).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut out = String::new();
    for (i, set) in sets.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
        let names: Vec<String> =
            set.iter().map(|(k, name, ..)| format!("{name}#{}", keys.binary_search(k).unwrap_or(usize::MAX))).collect();
        let _ = writeln!(out, "# agents set={i}: {}", names.join(" "));
    }
    out
}

/// Where a run's text at `out` puts the city's save.
fn save_file(out: &Path) -> PathBuf {
    out.with_extension("sc4")
}

fn dump() -> Result<String, String> {
    avenue::city_dump::dump_current_city(0, avenue::city_dump::DumpOptions::default())
        .ok_or_else(|| "no city loaded".into())
}

fn child(out: PathBuf, frames: u32, phase: u32) -> ! {
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = (|| -> Result<String, String> {
                let k = av_test::Kernel::boot(av_test::KernelConfig::default())?;
                eprintln!("av-test: boot {:.2}s, RSS {} MB", k.boot_time.as_secs_f64(), av_test::rss_mb());
                // The boot's length in frames, modulo the idle interval, set by the parent (B0312).
                let interval = k.fw.on_idle_interval();
                while k.fw.tick_count() % interval != phase % interval {
                    k.frames(1);
                }
                enter_kensington(&k)?;
                let mut text = String::new();
                let _ = writeln!(
                    text,
                    "# after load: {} steps={} reads={}",
                    date(),
                    av_ui::simulator::e2e::city_steps(),
                    framework::clock::step_reads()
                );
                text.push_str(&dump()?);
                text.push_str(&agents());
                let _ = writeln!(text, "# alloc after load: order {:016x}", av_test::arena::sequence());
                // A game panic is recorded with its frame (it must happen at the same point in both
                // runs) and the frames go on.
                let mut ran = 0;
                let mut month = year_month();
                let mut month_ends = 0u32;
                let mut alloc = (av_test::arena::allocations(), av_test::arena::stats().0);
                for i in 0..frames {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| k.frames(1)));
                    match r {
                        Ok(()) => {}
                        Err(p) => {
                            let msg = p
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| p.downcast_ref::<&str>().map(std::string::ToString::to_string))
                                .unwrap_or_default();
                            let _ = writeln!(text, "# game panic at frame {i}: {msg}");
                        }
                    }
                    ran = i + 1;
                    let _ = writeln!(text, "# tod frame {ran}: {}", time_of_day());
                    let now = (av_test::arena::allocations(), av_test::arena::stats().0);
                    let _ = writeln!(
                        text,
                        "# alloc frame {ran}: +{} blocks +{} bytes, order {:016x}",
                        now.0 - alloc.0,
                        now.1 - alloc.1,
                        av_test::arena::sequence()
                    );
                    alloc = now;
                    // The first frame of a new month: the month-end passes just ran, dump what they wrote.
                    let now_month = year_month();
                    if now_month != month {
                        month = now_month;
                        month_ends += 1;
                        let _ = writeln!(text, "# month end {month_ends} at frame {ran}: {}", date());
                        text.push_str(&dump()?);
                        text.push_str(&agents());
                    }
                    if ran % 10 == 0 {
                        if av_test::rss_mb() > RSS_LIMIT_MB {
                            return Err(format!("RSS {} MB above the limit at frame {i}", av_test::rss_mb()));
                        }
                        let _ = writeln!(
                            text,
                            "# frame {ran}: {} steps={} reads={}",
                            date(),
                            av_ui::simulator::e2e::city_steps(),
                            framework::clock::step_reads()
                        );
                    }
                }
                let (used, live, released) = av_test::arena::stats();
                eprintln!(
                    "determinism child: arena used {} MB, live {} MB, released {} MB, RSS {} MB",
                    used >> 20,
                    live >> 20,
                    released >> 20,
                    av_test::rss_mb()
                );
                let _ = writeln!(
                    text,
                    "# after {ran} frames: {} steps={} reads={}",
                    date(),
                    av_ui::simulator::e2e::city_steps(),
                    framework::clock::step_reads()
                );
                let _ = writeln!(text, "{MONTH_ENDS_LINE}{month_ends}");
                text.push_str(&dump()?);
                text.push_str(&agents());
                let saved = k.save_city_now()?;
                std::fs::copy(&saved, save_file(&out)).map_err(|e| format!("{}: {e}", saved.display()))?;
                Ok(text)
            })();
            let code = match r {
                Ok(text) => {
                    std::fs::write(&out, text).expect("write dump");
                    0
                }
                Err(e) => {
                    eprintln!("determinism child: {e}");
                    1
                }
            };
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors
            // (crates/avenue/src/bin/avenue/main.rs: they crash after cSCLua::Close).
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    std::process::exit(2)
}

/// The job pool of run 1: sequential.
const SEQUENTIAL: &[(&str, &str)] = &[("AVENUE_THREADS", "1"), ("RAYON_NUM_THREADS", "1")];

/// The job pool of runs 2 and 3: eight workers, bands finishing in reverse order.
const EIGHT_JITTERED: &[(&str, &str)] =
    &[("AVENUE_THREADS", "8"), ("RAYON_NUM_THREADS", "8"), ("AVENUE_THREADS_JITTER", "1")];

fn run_once(exe: &PathBuf, out: &PathBuf, frames: u32, phase: u32, pool: &[(&str, &str)]) -> Result<String, String> {
    let _ = std::fs::remove_file(out);
    let _ = std::fs::remove_file(save_file(out));
    let t = Instant::now();
    let mut c = Command::new(exe)
        .envs(pool.iter().copied())
        .env("SC4TEST_DET_OUT", out)
        .env("SC4TEST_DET_FRAMES", frames.to_string())
        .env("SC4TEST_DET_PHASE", phase.to_string())
        .spawn()
        .map_err(|e| e.to_string())?;
    loop {
        if let Some(st) = c.try_wait().map_err(|e| e.to_string())? {
            if !st.success() {
                return Err(format!("child failed: {st}"));
            }
            break;
        }
        if t.elapsed() > Duration::from_mins(15) {
            let _ = c.kill();
            return Err("child timed out".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    eprintln!("determinism: run in {:.1}s", t.elapsed().as_secs_f64());
    std::fs::read_to_string(out).map_err(|e| e.to_string())
}

/// The first temporary file name a deterministic game tries, created in the system's temporary
/// folder as another game process holds it while it reads a region's city thumbnails (the game
/// copies each thumbnail to a temporary file named from `time()`, which the deterministic mode
/// fixes, so every deterministic game on the machine tries the same names). Removed on drop.
struct HeldTempName(Option<framework::string::EngineString>);

impl HeldTempName {
    /// Creates the name, as the game does (`DiskFile::MakeTempPathName` at the fixed time, the
    /// thumbnails' default extension); holds nothing when that fails.
    fn take() -> Self {
        let mut name = framework::string::EngineString::new();
        let ext = framework::string::EngineString::from_str(
            av_lib::load_save_region_view_thumbnail::K_DEFAULT_BITMAP_FILE_EXTENSION,
        );
        let made = framework::file::make_temp_path_name_at(
            framework::clock::FIXED_EPOCH.cast_unsigned(),
            &mut name,
            Some(&ext),
        );
        HeldTempName(made.then_some(name))
    }
}

impl Drop for HeldTempName {
    fn drop(&mut self) {
        if let Some(name) = &self.0 {
            framework::file::remove(name);
        }
    }
}

/// The month ends a run's text reports, None without the line.
fn month_ends(text: &str) -> Option<u32> {
    text.lines().find_map(|l| l.strip_prefix(MONTH_ENDS_LINE)).and_then(|n| n.trim().parse().ok())
}

fn main() {
    let set: Option<u32> = std::env::var("SC4TEST_DET_FRAMES").ok().and_then(|v| v.parse().ok());
    let frames = set.unwrap_or(DEFAULT_FRAMES);
    if let Some(out) = std::env::var_os("SC4TEST_DET_OUT") {
        let phase: u32 = std::env::var("SC4TEST_DET_PHASE").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        child(out.into(), frames, phase);
    }
    let Some(gd) = av_test::game_data() else {
        av_test::skip_binary(&[TEST_NAME], "no GameData");
    };
    // SAFETY: before any other thread exists.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: before any other thread exists. TZ=UTC, matching the reference harness's launch environment.
    unsafe { std::env::set_var("TZ", "UTC") };
    println!("running 1 test");
    let exe = std::env::current_exe().expect("exe");
    let dir = std::env::temp_dir().join(format!("av-test-det-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let (a, b, c) = (dir.join("run1.txt"), dir.join("run2.txt"), dir.join("run3.txt"));
    // Two boot lengths of a different phase (B0312), and a third run with the first one's phase
    // (B0330): runs 1 and 2 must give the same dump, runs 1 and 3 also the same allocations. The
    // boot length itself changes a few allocations of the first frames, so the allocation lines
    // are only compared between runs of one boot length.
    // Run 1 goes while another game holds the first temporary file name the game tries (B0574).
    let held = HeldTempName::take();
    // Run 1 is sequential, runs 2 and 3 use eight jittered workers (B0536).
    let r1 = run_once(&exe, &a, frames, 0, SEQUENTIAL);
    drop(held);
    let r = r1.and_then(|x| {
        let y = run_once(&exe, &b, frames, 2, EIGHT_JITTERED)?;
        let z = run_once(&exe, &c, frames, 0, EIGHT_JITTERED)?;
        Ok((x, y, z))
    });
    let ok = match r {
        Ok((x, y, z)) => {
            let hdr: Vec<&str> = x
                .lines()
                .filter(|l| l.starts_with('#') && !l.starts_with("# tod") && !l.starts_with("# alloc"))
                .collect();
            eprintln!("determinism: {} lines; {:?}", x.lines().count(), hdr);
            let no_alloc = |t: &str| t.lines().filter(|l| !l.starts_with("# alloc")).collect::<Vec<_>>().join("\n");
            // A shorter run asked through SC4TEST_DET_FRAMES is a quick look; the default one must reach the
            // monthly passes.
            let crossed = month_ends(&x).unwrap_or(0);
            let long_enough = set.is_some() || crossed >= MIN_MONTH_ENDS;
            if !long_enough {
                eprintln!(
                    "determinism: the run crossed {crossed} month end(s) in {frames} frames, fewer than {MIN_MONTH_ENDS}: the monthly passes were not compared"
                );
            }
            let agents_listed = x.lines().any(|l| l.starts_with("# agents set="));
            if !agents_listed {
                eprintln!("determinism: run1 listed no simulator agents");
            }
            same("run2", &no_alloc(&x), &no_alloc(&y))
                & same("run3", &x, &z)
                & same_save("run2", &a, &b)
                & same_save("run3", &a, &c)
                & agents_listed
                & long_enough
        }
        Err(e) => {
            eprintln!("determinism: {e}");
            false
        }
    };
    if ok {
        let _ = std::fs::remove_dir_all(&dir);
        println!(
            "test {TEST_NAME} ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        );
    } else {
        println!(
            "test {TEST_NAME} ... FAILED (dumps kept in {})\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
            dir.display()
        );
        std::process::exit(101);
    }
}

/// True when the saves of run 1 (next to `a`) and of the run `name` (next to `b`) hold the same records once the
/// bytes that change with every process are taken out; else the differences go to stderr.
fn same_save(name: &'static str, a: &Path, b: &Path) -> bool {
    use av_test::save_records::{Sides, differences, read_save};
    let sides = Sides { a: "run1", b: name, only_a: "run1's save", only_b: "the other run's save" };
    match (read_save(&save_file(a)), read_save(&save_file(b))) {
        (Ok(x), Ok(y)) => {
            let d = differences(&x, &y, sides);
            for l in d.iter().take(10) {
                eprintln!("determinism: the saves of run1 and {name} differ: {l}");
            }
            d.is_empty()
        }
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("determinism: {e}");
            false
        }
    }
}

/// True when the two dumps are equal; else the first difference goes to stderr.
fn same(name: &str, x: &str, y: &str) -> bool {
    match x.lines().zip(y.lines()).enumerate().find(|(_, (p, q))| p != q) {
        None if x.lines().count() == y.lines().count() => true,
        None => {
            eprintln!(
                "determinism: run1 and {name} differ in length ({} vs {} lines)",
                x.lines().count(),
                y.lines().count()
            );
            false
        }
        Some((i, (p, q))) => {
            eprintln!("determinism: first difference from {name} at line {}:\n  run1: {p}\n  {name}: {q}", i + 1);
            false
        }
    }
}
