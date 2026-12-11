//! B0285 contract: a city closed in-process leaves nothing behind for the next one, and the
//! scenario worker's reset brings the game back to where a fresh worker starts.
//!
//! The game runs in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=1`) on a 64 MB
//! stack thread that ends with `_exit`, as `tests/contract_demolish.rs` does. Skips without the
//! game data.

use av_iface::prelude::ctx;
use std::io::Write;

use av_test::runner::Host;
use av_testkit::{Original, original};

/// What a new city looks like: `LoadCity "" small empty` (size 0, empty) on the active region, the date right after the load (the first value `scenarios/regress/new_city_schedule.lua` reads), the virtual clock reads of each of the 30 frames after it (one sim step each, deterministic mode) and the city dump after them.
#[derive(Debug, PartialEq)]
struct NewCity {
    day: u32,
    reads: Vec<u64>,
    dump: String,
}

fn new_city(k: &av_test::Kernel) -> Result<NewCity, String> {
    k.launch_city("", 0, true)?;
    if !k.frames_until(300, av_test::Kernel::in_city) {
        return Err("new city: no city view after 300 frames".into());
    }
    let day = jday();
    let mut reads = Vec::new();
    let mut r0 = framework::clock::step_reads();
    for _ in 0..30 {
        k.frame();
        let r = framework::clock::step_reads();
        reads.push(r - r0);
        r0 = r;
    }
    let dump =
        avenue::city_dump::dump_current_city(0, avenue::city_dump::DumpOptions::default()).ok_or("no city to dump")?;
    k.quit_city()?;
    Ok(NewCity { day, reads, dump })
}

/// The simulator's date as a julian day (0 without one).
fn jday() -> u32 {
    let d = ctx().try_city().and_then(|c| c.get_simulator()).and_then(|s| s.get_sim_date());
    d.map_or(0, |d| framework::date::JulianDate::to_jday(d.month(), d.day_of_month(), d.year()))
}

/// GameData/Regions/London/City - Kensington.sc4 copied into the kernel's user dir, then the
/// region and `LoadCity` "Kensington" (as tests/determinism.rs); paused, as the play family's
/// `base_city` leaves it, and 30 frames.
fn visit_kensington(k: &av_test::Kernel) -> Result<(), String> {
    let (region, file) = ("London", "City - Kensington.sc4");
    let src = k.game_data.join("Regions").join(region).join(file);
    let dst = k.user_dir.join("Regions").join(region);
    std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    k.load_region(region)?;
    k.load_city("Kensington")?;
    k.pause();
    k.frames(30);
    Ok(())
}

/// The first line where two dumps differ, for the failure message.
fn first_diff(a: &str, b: &str) -> String {
    match a.lines().zip(b.lines()).position(|(x, y)| x != y) {
        Some(i) => {
            format!("line {}: {:?} vs {:?}", i + 1, a.lines().nth(i).unwrap_or(""), b.lines().nth(i).unwrap_or(""))
        }
        None => format!("{} vs {} lines", a.lines().count(), b.lines().count()),
    }
}

/// Behaviour: closing a city destroys everything the next city reads, except two things that belong to the nation and to the process: the active region, and libc++'s `random_shuffle` engine. With the same region and the same engine state, a new city founded after another city was loaded, paused and quit starts on the same date, makes the same clock reads in each sim step and has the same state after 30 steps as the first new city of the game.
/// Shutdown resets the date to 1/1/2000, sets simSpeed to 3, removes all agents, removes the message and command registrations, and removes the city from the tick and the system service. The next city's init starts from that.
/// Only `SetActiveRegion` changes the region, so the active region outlives a city.
/// `std::random_shuffle`, called by `RandomIterator::Reset` (which the flora simulator's monthly pass runs), uses libc++'s static mt19937. There is one per process, and the game never reseeds it.
/// Why: cities are loaded one after another in one process, so state that survived a city would make the second city's simulation differ from the same city loaded first. The scenario worker runs its cases the same way (B0285: `regress.new_city_schedule` read the date one day late after play/kensington.load, because the reset left London active and a new London city starts a day later; the flora then differed through the shuffle engine), so its reset goes back to the boot region and the post-boot engine state, where a fresh worker starts.
#[test]
fn a_city_closed_in_process_leaves_nothing_for_the_next() {
    let shutdown = original!(
        "cSC4Simulator::Shutdown",
        "a closed city's simulator is back at 1/1/2000, speed 3, no agents, off the tick list"
    );
    let region = original!(
        "cSC4WinRegionScreen::LoadRegion",
        "the active region changes only by SetActiveRegion: it outlives a city"
    );
    let shuffle = original!(
        "__1::random_shuffle<std::__1::__wrap_iter<unsigned short*>>",
        "random_shuffle draws from libc++'s __rs_get(): one engine per process, never reseeded"
    );
    let name = "a_city_closed_in_process_leaves_nothing_for_the_next";
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{shutdown}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: same as above.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = av_test::KernelHost::boot().and_then(|mut h| run(&mut h, [&shutdown, &region, &shuffle]));
            let code = match r {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{name}: {e}");
                    1
                }
            };
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors.
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    // SAFETY: as above; the game thread normally exits the process first.
    unsafe { libc::_exit(2) }
}

/// Err(`what` and the first difference) when two new cities differ.
fn same(what: &str, got: &NewCity, want: &NewCity) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    Err(format!(
        "{what}: day {} vs {}, reads {:?} vs {:?}, dump {}",
        got.day,
        want.day,
        got.reads,
        want.reads,
        first_diff(&got.dump, &want.dump)
    ))
}

/// In the child: the first new city of the game; the real game's sequence (Kensington, its region
/// kept, back to the boot region, a new city from the same shuffle state); then the worker's
/// reset after a case left Kensington open, and a new city as the next case founds it.
fn run(h: &mut av_test::KernelHost, [shutdown, region, shuffle]: [&Original; 3]) -> Result<(), String> {
    h.reset()?;
    let boot_region = h.k.region_name().ok_or("no active region at boot")?;
    let engine = av_test::shuffle_engine_state();
    let first = new_city(&h.k)?;
    eprintln!(
        "contract_city_reload: boot region {boot_region}, first new city day {}, reads {:?}",
        first.day, first.reads
    );

    visit_kensington(&h.k)?;
    h.k.quit_city()?;
    if h.k.region_name().as_deref() != Some("London") {
        return Err(format!("{region}: after QuitCity the region is {:?}, want London", h.k.region_name()));
    }
    h.k.load_region(&boot_region)?;
    av_test::restore_shuffle_engine(&engine);
    let second = new_city(&h.k)?;
    same(&format!("{shutdown} / {shuffle}: the new city after Kensington, same region and engine"), &second, &first)?;

    visit_kensington(&h.k)?;
    h.reset()?;
    if h.k.region_name().as_deref() != Some(boot_region.as_str()) {
        return Err(format!(
            "{region}: after the worker reset the region is {:?}, want the boot region {boot_region}",
            h.k.region_name()
        ));
    }
    let third = new_city(&h.k)?;
    same(&format!("{shuffle}: the new city after the worker reset"), &third, &first)?;
    eprintln!("contract_city_reload: three new cities identical");
    Ok(())
}
