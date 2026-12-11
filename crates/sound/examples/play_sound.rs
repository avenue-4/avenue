//! Plays a real sound of the game through the whole pipeline:
//! Sound.dat (DBPF) → SndSegmentDataSourceCreator (XA → `UTalk` → WAV
//! probe) → Snd (Mac player: full decode in Load) → `CPCMPlayer` → mixer →
//! cpal output, driven by the 20 ms sound timer.
//!
//! cargo run -p sound --example `play_sound` [-- <group hex> <instance hex>]
//! (default: the first sound of the "`Am_Subway`" ambient group).

use std::rc::Rc;
use std::time::{Duration, Instant};

use sound::com::{self};
use sound::gzsound::datasource::creator::SndSegmentDataSourceCreator;
use sound::interfaces::*;
use sound::{SndInterface, backend, engine, ids, testdata};

fn main() {
    let Some(sound_dat) = testdata::game_file("Sound.dat") else {
        eprintln!("SimCity 4 Deluxe not found");
        std::process::exit(1);
    };
    let args: Vec<String> = std::env::args().collect();
    let parse = |s: &String| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap();
    let (group, id) = if args.len() >= 3 { (parse(&args[1]), parse(&args[2])) } else { (0x4a54e387, 0x3ec13e1a) };

    let eng = engine::boot(&[sound_dat.as_path()]).expect("boot");
    // What cHitIniFile does for [SndDataSourceCreators] SampleDataSegments=0xdc1f73d6,0xdc1f73db
    // and the [SampleDataSegments] groups (here only the one we play).
    let creator = SndSegmentDataSourceCreator::new();
    creator.add_snd_data_source_def(group, &format!("0x{group:08x}"));
    eng.mgr.register_snd_data_source_creator(creator, 0xdc1f73db);
    eng.mgr.set_default_snd_data_source_player_2d_class_id(ids::CLSID_GZSND);

    let ds = eng.mgr.get_snd_data_source(id, 0, None).expect("data source");
    let snd =
        com::create::<dyn SndInterface>(eng.mgr.get_default_snd_data_source_player_2d_class_id()).expect("cGZSnd");
    let holder = snd.clone().query_data_source_holder().unwrap();
    holder.set_data_source(Some(ds.clone()), 2);

    let out = backend::start();
    match &out {
        Ok(o) => println!("output: {} ({} ch, {} Hz)", o.device, o.channels, o.rate),
        Err(e) => println!("no audio output ({e}); the mixer still runs"),
    }
    assert!(snd.play(1024, false, 1), "Play failed");
    let fmt = ds.get_wave_format();
    let size = ds.get_data_size();
    let secs = f64::from(size) / f64::from(fmt.avg_bytes_per_sec.max(1));
    println!(
        "playing {{0x2026960B, 0x{group:08X}, 0x{id:08X}}}: {} ch, {} Hz, {} bits, {} bytes ({secs:.2} s)",
        fmt.channels, fmt.samples_per_sec, fmt.bits_per_sample, size
    );
    let mixer = backend::mixer();
    let start = Instant::now();
    // The mixer voice tells when the AVAudioPlayer stand-in finished; the
    // Mac Snd itself keeps reporting IsPlaying() (CPCMPlayer quirk).
    while mixer.playing_count() > 0 && start.elapsed() < Duration::from_secs_f64(secs + 2.0) {
        eng.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    let elapsed = start.elapsed().as_secs_f64();
    println!("finished after {elapsed:.2} s; cGZSnd::IsPlaying() = {} (sticky on the Mac)", snd.is_playing());
    if out.is_ok() {
        assert!(elapsed + 0.25 >= secs, "stopped early");
    }
    drop(Rc::clone(&snd));
    eng.shutdown();
    backend::stop();
}
