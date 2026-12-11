//! B0390 (harness = false): checks that the city load makes the same number of clock reads in deterministic mode as the reference run. Run with `cargo test -p av-test --test load_reads`; skips without the game data.
//! In deterministic mode, every clock read during a load or simulation step advances a virtual clock by 0.1 ms. The number of reads made during load therefore sets the sub-millisecond phase at which every later step starts, which in turn decides which simulator agents receive idle time in each step (the 15 ms idle budget).
//! This implementation made 77 fewer reads than the reference on the canon city. The progress-message send used a different message type, so five captions from the effects manager's load and the 3D view's pre-init never reached the progress screen's caption setter, which performs one elapsed-time read each. The rest of the gap came from GL driver reads inside each repaint's buffer swap, which the shim no longer counts.
//! The expected count is the read total from the `T 0 reads=` line that the reference end-to-end harness logs before the first step. It comes from running `run.py --city "London/City - Kensington.sc4" --months 1` with `SC4E2E_TRACE=1`. That load is the same shipped Kensington city this test loads.

use std::io::Write;

/// The original's clock reads of `LoadCity` "Kensington" (see the module doc).
const ORIGINAL_LOAD_READS: u64 = 16851;

fn child() -> ! {
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(|| {
            let r = (|| -> Result<u64, String> {
                let k = av_test::Kernel::boot(av_test::KernelConfig::default())?;
                let (region, file) = ("London", "City - Kensington.sc4");
                let src = k.game_data.join("Regions").join(region).join(file);
                let dst = k.user_dir.join("Regions").join(region);
                std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
                std::fs::copy(&src, dst.join(file)).map_err(|e| e.to_string())?;
                k.load_region(region)?;
                k.launch_city("Kensington", 3, false)?;
                // The reads before the frame that makes the first sim step (the dylib's trace_step
                // line is logged before each step).
                use av_ui::simulator::e2e;
                for _ in 0..300 {
                    let reads = framework::clock::step_reads();
                    let steps = e2e::steps();
                    k.frames(1);
                    if e2e::steps() != steps {
                        return Ok(reads);
                    }
                }
                Err("no sim step within 300 frames of LaunchCity".into())
            })();
            let code = match r {
                Ok(reads) => {
                    println!("load reads {reads} (original {ORIGINAL_LOAD_READS})");
                    i32::from(reads != ORIGINAL_LOAD_READS)
                }
                Err(e) => {
                    eprintln!("load_reads: {e}");
                    2
                }
            };
            let _ = std::io::stdout().flush();
            let _ = std::io::stderr().flush();
            // SAFETY: ends the process without running the game thread's TLS destructors
            // (crates/avenue/src/bin/avenue/main.rs: they crash after cSCLua::Close).
            unsafe { libc::_exit(code) }
        })
        .expect("game thread");
    let _ = h.join();
    std::process::exit(2)
}

fn main() {
    if std::env::var_os("SC4TEST_LOAD_READS_CHILD").is_some() {
        child();
    }
    // libtest's listing protocol, which cargo-nextest uses (`--list --format terse`; nothing is
    // ignored), so the test runs under `tools/sc4 test` like a libtest one.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            println!("load_reads: test");
        }
        return;
    }
    let Some(gd) = av_test::game_data() else {
        println!(
            "running 0 tests\nskip: no GameData\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        );
        return;
    };
    println!("running 1 test");
    // TZ=UTC, matching how the e2e run script launches the game; the child has a process of its own.
    let st = std::process::Command::new(std::env::current_exe().expect("exe"))
        .env("SC4TEST_LOAD_READS_CHILD", "1")
        .env("AVENUE_GAMEDATA", &gd)
        .env("TZ", "UTC")
        .status()
        .expect("child");
    if st.success() {
        println!(
            "test load_reads ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        );
    } else {
        println!(
            "test load_reads ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
        );
        std::process::exit(101);
    }
}
