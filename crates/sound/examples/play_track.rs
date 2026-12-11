//! Boots the sound module (directors, services, the sound INI from `SimCity_1.dat`, `HitMan`, the radio) and plays, through the audio output:
//! - a `HitMan` track: the sound manager looks up the track id → segment track creator → track player running the .hit bytecode → channel patch → data source (XA) → sound stream → PCM player → mixer → cpal;
//! - with `--radio`, the region station's music: radio → disk radio station → remote player (streamed MP3 decode).
//!
//! cargo run -p sound --example `play_track` [-- <track id hex>]
//! cargo run -p sound --example `play_track` -- --radio [seconds]

use framework::object::RoleLookup as _;

use std::time::{Duration, Instant};

use framework::cast::*;
use sound::hitman::regs;
use sound::{SndInterface, SndRegisterSet, backend, engine, ids, radio};

fn main() {
    let Some(cfg) = engine::BootConfig::installed_game() else {
        eprintln!("SimCity 4 Deluxe not found");
        std::process::exit(1);
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let eng = engine::boot_with(&cfg).expect("boot");
    println!("services (framework order): {:?}", eng.service_order());
    let out = backend::start();
    match &out {
        Ok(o) => println!("output: {} ({} ch, {} Hz)", o.device, o.channels, o.rate),
        Err(e) => println!("no audio output ({e}); the mixer still runs"),
    }
    let mixer = backend::mixer();

    if args.first().map(String::as_str) == Some("--radio") {
        let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(15);
        let r = eng.radio.clone().expect("cRZRadio");
        // Initialises the audio event handler with music on at full volume, then selects the region station ("krgn", no fade).
        radio::director::audio_event_handler_init(&r, cfg.data_directory.as_deref(), true, radio::MAX_RADIO_VOLUME);
        radio::director::set_radio_station(&r, "krgn", 0, false);
        let start = Instant::now();
        let mut shown = String::new();
        while start.elapsed() < Duration::from_secs(secs) {
            eng.pump();
            let song = r.current_song();
            if song != shown {
                println!("radio on = {}, song: {song}", r.is_on());
                shown = song;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("{} mixer voice(s) playing after {secs} s", mixer.playing_count());
        r.turn_on(false);
    } else {
        let parse = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).expect("hex track id");
        let id = args.first().map_or(0xEA76_214F, |s| parse(s));
        let snd = eng
            .mgr
            .get_sound(id, 0, None, ids::IID_IGZSND)
            .and_then(|f| f.role::<dyn SndInterface>())
            .expect("no such track");
        assert!(snd.play(1024, false, 1), "Play failed");
        let start = Instant::now();
        let mut reported = false;
        let mut limit = Duration::from_secs(10);
        // Until the note's voice ends (the Mac player reports playing
        // forever, so the mixer is what tells), or twice its length for a
        // looping note.
        loop {
            eng.pump();
            std::thread::sleep(Duration::from_millis(5));
            let voices = mixer.voices();
            if !reported {
                if let Some(v) = voices.iter().find(|v| v.2) {
                    let patch = framework::object::role::<dyn SndRegisterSet, _>(&snd)
                        .map_or(0, |r| r.get_register_val(regs::PATCH).cast_unsigned());
                    let frames = v.1.frames();
                    println!(
                        "track 0x{id:08X} → patch 0x{patch:08X}: {} ch, {} Hz, {frames} frames ({:.2} s), volume {:.3}, pan {:.3}",
                        v.1.channels,
                        v.1.rate,
                        frames.to_f64_lossy() / f64::from(v.1.rate),
                        v.3,
                        v.4
                    );
                    limit = Duration::from_secs_f64(2.0 * frames.to_f64_lossy() / f64::from(v.1.rate) + 1.0);
                    reported = true;
                }
            } else if mixer.playing_count() == 0 {
                break;
            }
            if start.elapsed() > limit {
                break;
            }
        }
        let still = mixer.playing_count();
        println!(
            "{} after {:.2} s",
            if still == 0 { "finished".to_string() } else { format!("{still} voice(s) still playing (looping note)") },
            start.elapsed().as_secs_f64()
        );
        snd.kill();
    }
    eng.shutdown();
    backend::stop();
}
