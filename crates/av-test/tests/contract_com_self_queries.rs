//! Regression tests for scenario-bank games that call the interface lookup through a plain reference on a converted class, which panics. The kernel's other tests and the smoke never placed a prebuilt network piece or a building, so they missed both:
//! - every networks.{Highway,LightRail,Monorail,GroundHighway}.* case panicked in `NetworkOccupantWithPreBuiltModelCom`'s `&self` the interface lookup: the traffic network map's `OccupantInserted` handler asked each new piece for the tunnel class through `query_rc`;
//! - `diff/reload_sims.lua`, `diff/reload_props.lua` and `diff/mayor_new_2m.lua` aborted when the first building was placed or developed: posting an occupant message puts `this` in its payload from `&self` (`OccupantInterface::self_occupant`), and the building occupant type had lost its `&self` answer in the COM conversion.
//!   The game runs in a child process of this test binary (`SC4TEST_CONTRACT_CHILD=1`) on a 64 MB stack thread that ends with `_exit`, as `tests/contract_city_reload.rs` does. Skips without the game data.

use std::io::Write;

use av_testkit::{Original, original};

/// A new small empty city on the boot region (`LoadCity` "" small empty, as
/// `tests/contract_city_reload.rs` founds one), paused.
fn new_city(k: &av_test::Kernel) -> Result<(), String> {
    k.launch_city("", 0, true)?;
    if !k.frames_until(300, av_test::Kernel::in_city) {
        return Err("new city: no city view after 300 frames".into());
    }
    k.pause();
    Ok(())
}

/// The city dump's `cell X Z zone=.. net=.. occ=..` record of a cell (None: empty).
fn cell_record(x: i32, z: i32) -> Result<Option<String>, String> {
    let opts = avenue::city_dump::DumpOptions { extended: false, cells: true };
    let text = avenue::city_dump::dump_current_city(0, opts).ok_or("no city to dump")?;
    let blocks = avenue::city_dump::parse_dump(&text);
    Ok(blocks.first().and_then(|b| b.cell(x, z)).map(str::to_string))
}

/// What the city dump says the cell holds: `network`/`zone`/`building`/`empty` and its detail
/// (sc4test.cell, crates/av-test/src/lua.rs).
fn cell(x: i32, z: i32) -> Result<(&'static str, Option<String>), String> {
    Ok(av_test::lua::classify_cell(cell_record(x, z)?.as_deref()))
}

/// The occupants the dump counts on a cell (its `occ=` field).
fn occupants_on(x: i32, z: i32) -> Result<i64, String> {
    let rec = cell_record(x, z)?.unwrap_or_default();
    Ok(rec.split(' ').find_map(|f| f.strip_prefix("occ=")).and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// The child's game thread: boot, run `f`, `_exit` with its verdict.
fn in_child(name: &str, doc: &Original, f: fn(&mut av_test::KernelHost) -> Result<(), String>) {
    if std::env::var_os("SC4TEST_CONTRACT_CHILD").is_none() {
        let st = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([name, "--exact", "--nocapture", "--test-threads", "1"])
            .env("SC4TEST_CONTRACT_CHILD", "1")
            .status()
            .expect("child test process");
        assert!(st.success(), "{doc}: the game child failed ({st})");
        return;
    }
    let Some(gd) = av_test::game_data() else {
        eprintln!("skip: no GameData");
        // SAFETY: ends the child at once (see the module doc).
        unsafe { libc::_exit(0) }
    };
    // SAFETY: the child runs this one test (--test-threads 1); nothing else reads the environment.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: as above.
    unsafe { std::env::set_var("TZ", "UTC") };
    let name = name.to_string();
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                av_test::KernelHost::boot().and_then(|mut h| {
                    use av_test::runner::Host;
                    h.reset()?;
                    f(&mut h)
                })
            }));
            let code = match r {
                Ok(Ok(())) => 0,
                Ok(Err(e)) => {
                    eprintln!("{name}: {e}");
                    1
                }
                Err(_) => {
                    eprintln!("{name}: the game thread panicked");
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

/// Behaviour: `PlaceNetwork 2 8 20 40 20` (a highway along z = 20) in a new city answers 0 and leaves highway pieces on the cells, and the frames after it deliver their `OccupantInserted` messages to the traffic network map.
/// On `OccupantInserted` the traffic network map queries the new piece for the network occupant interface, and, for a network piece not of type 7, queries it for the tunnel class to choose between `HandleInsertNetworkOccupant` and `HandleNetworkOccupantUsable`. Highway pieces are prebuilt-model network occupants.
/// Why: in an earlier revision that second query went through `&self` (`query_rc`) on the prebuilt-model class, which is in the `T: Rc` form, and panicked: no highway, light rail, monorail or ground highway could be built (all 28 such cases of the scenario bank).
#[test]
fn a_highway_in_a_new_city_reaches_the_traffic_network_map() {
    let doc = original!(
        "cSC4TrafficNetworkMap::DoMessage",
        "OccupantInserted: QI cISC4NetworkOccupant, then the tunnel class 0x8a4bd52b of the piece"
    );
    in_child("a_highway_in_a_new_city_reaches_the_traffic_network_map", &doc, |h| {
        let k = &h.k;
        new_city(k)?;
        let r = k.exec("PlaceNetwork 2 8 20 40 20");
        if r.status != 0 {
            return Err(format!("PlaceNetwork 2 (Highway) 8 20 40 20: status {} (the original: 0)", r.status));
        }
        k.frames(2);
        let (kind, detail) = cell(8, 20)?;
        if kind != "network" || detail.as_deref() != Some("Highway") {
            return Err(format!("cell 8,20 after the highway: {kind} {detail:?} (want network Highway)"));
        }
        k.frames(30);
        eprintln!("contract_com_self_queries: highway placed, 32 frames after it");
        Ok(())
    });
}

/// Behaviour: `PlaceLot 0x02000002 12 12 0 0 0` (`Up4x4_CoalPowerPlant` at 10..13 x 10..13 facing north, as `diff/reload_sims.lua` places its plant) in a new city answers 0 and leaves the building's occupants on its cells, and the frames after it run.
/// Building occupant initialisation runs the base occupant init, whose post-occupant message carries the occupant itself as its payload.
/// Why: the building occupant type is in the `T: Rc` form, and fetching that `this` (`OccupantInterface::self_occupant`, a `&self` the interface lookup) panicked on the first building of every city.
#[test]
fn a_power_plant_in_a_new_city_posts_its_occupant_messages() {
    let doc = original!(
        "cSC4Occupant::PostOccupantMessage",
        "the message carries the occupant itself: SetVoid1(this), SetIGZUnknown(this)"
    );
    in_child("a_power_plant_in_a_new_city_posts_its_occupant_messages", &doc, |h| {
        let k = &h.k;
        new_city(k)?;
        let r = k.exec("PlaceLot 33554434 12 12 0 0 0");
        if r.status != 0 {
            return Err(format!(
                "PlaceLot 0x02000002 (Up4x4_CoalPowerPlant) 12 12 0: status {} (the original: 0)",
                r.status
            ));
        }
        k.frames(2);
        // A plopped lot's cells carry its zone too, so the dump's occupant count is what says the
        // plant is there.
        let n = occupants_on(11, 11)?;
        if n == 0 {
            return Err(format!("cell 11,11 after the coal plant: no occupant ({:?})", cell_record(11, 11)?));
        }
        k.frames(30);
        eprintln!("contract_com_self_queries: coal plant placed, 32 frames after it");
        Ok(())
    });
}
