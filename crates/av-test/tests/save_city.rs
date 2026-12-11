//! Proof test (harness = false): loads London/Kensington from a user-dir copy and saves it immediately over the city's own file.
//! The save must succeed and produce a DBPF file; quitting and reloading must read it back. Without game data it reports the test ignored (failed under `AVENUE_NO_SKIP`, as the merge gate runs it).

use std::io::Write;

fn main() {
    let Some(gd) = av_test::game_data() else {
        av_test::skip_binary(&["save_city"], "no GameData");
    };
    // SAFETY: before any other thread exists.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    // SAFETY: before any other thread exists.
    unsafe { std::env::set_var("TZ", "UTC") };
    let h = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || {
            let r = (|| -> Result<(), String> {
                let k = av_test::Kernel::boot(av_test::KernelConfig::default())?;
                let (region, file) = ("London", "City - Kensington.sc4");
                let src = k.game_data.join("Regions").join(region).join(file);
                let dst = k.user_dir.join("Regions").join(region);
                std::fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
                std::fs::copy(&src, dst.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
                k.load_region(region)?;
                k.load_city("Kensington")?;
                let path = k.save_city()?;
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                if !bytes.starts_with(b"DBPF") {
                    return Err(format!("{} is not a DBPF", path.display()));
                }
                eprintln!("save_city: {} ({} bytes)", path.display(), bytes.len());
                k.quit_city()?;
                k.load_city("Kensington")?;
                let name = k.city_name().ok_or("no city after the reload")?;
                if name != "Kensington" {
                    return Err(format!("reloaded city is {name:?}"));
                }
                Ok(())
            })();
            let code = match r {
                Ok(()) => {
                    println!("running 1 tests\ntest save_city ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out");
                    0
                }
                Err(e) => {
                    println!("running 1 tests\ntest save_city ... FAILED\n{e}\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out");
                    1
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
