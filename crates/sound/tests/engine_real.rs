//! The engine booted the way the application boots it, on the installed
//! game: the service order, the sound INI applied, and sounds going the
//! whole way through `HitMan` with the real data (track definition → cHitMan
//! track player → bytecode → cHitChannel patch → data source → Snd →
//! mixer voice).

use framework::object::RoleLookup as _;

use std::collections::HashSet;

use framework::cast::*;
use sound::hitman::regs;
use sound::{SndInterface, SndRegisterSet, backend, clock, com, engine, ids, resources};

thread_local! {
    static ERRORS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The default handler (Kill + `SetErrorCondition`), recording the message.
fn recording_handler(track: &std::rc::Rc<sound::hitman::track::HitTrackPlayer>, msg: &str) {
    ERRORS.with(|e| e.borrow_mut().push(msg.trim_end().to_string()));
    sound::hitman::hitman::handle_track_flow_control_error(track, msg);
}

/// The mixer is process-wide: one test at a time renders it.
static MIXER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn boot() -> Option<engine::SoundEngine> {
    let Some(cfg) = engine::BootConfig::installed_game() else {
        sound::testdata::skip("GameData");
        return None;
    };
    com::reset_thread_registries();
    resources::reset();
    sound::hitman::ini::reset_static_state();
    sound::gzsound::property_cache::reset_message_statics();
    clock::set_manual(1_000);
    Some(engine::boot_with(&cfg).expect("boot"))
}

fn run(eng: &engine::SoundEngine, ms: u64) {
    for _ in 0..ms / 20 {
        clock::advance(20);
        eng.pump();
    }
}

#[test]
fn boot_follows_the_application_order() {
    let _g = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(eng) = boot() else { return };
    // The framework's list (Init from the end, Shutdown from the start).
    assert_eq!(eng.service_order(), ["cRZRadio", "cGZSndMgr", "cHitDebugInfo", "cHitMan", "cGZSndSys", "cGZSndSysMac"]);
    // [Config] of the sound INI.
    assert_eq!(eng.mgr.get_default_snd_data_source_player_2d_class_id(), 0xFDED_7F31);
    assert_eq!(eng.mgr.get_default_snd_data_source_player_3d_class_id(), 0xFDED_7F34);
    // [TrackDataBlocks]: the .hit bytecode of Sound.dat.
    assert_eq!(eng.hitman.track_data_blocks().len(), 1);
    // [DBSegmentDirectoryFiles] gives GetHitList its type → group map.
    assert_eq!(eng.hitman.type_groups().get(&0x7B1A_CFCD), Some(&vec![0x9DBD_BF74]));
    // The radio initialised from the data directory and ticks.
    let radio = eng.radio.as_ref().expect("cRZRadio");
    assert!(radio.is_initialized() && radio.is_ticking());
    eng.shutdown();
    assert!(!radio.is_initialized());
}

/// The PCM the mixer voice of a channel note holds for the sound `id`.
/// A note decodes its sound twice with one data source object. Loading sets the reload flag, decodes once, and sets the flag again. Playing then sees the flag, unloads, and loads again, so decode #2 is the one that plays.
/// An XA data source keeps its predictor across open, so decode #2 starts from the state decode #1 ended in.
fn note_pcm(eng: &engine::SoundEngine, id: u32) -> Option<Vec<i16>> {
    let ds = eng.mgr.get_snd_data_source(id, 0, None)?;
    let mut pcm = None;
    for _ in 0..2 {
        if !ds.open() {
            return None;
        }
        let mut buf = vec![0u8; ds.get_data_size() as usize];
        let n = ds.read_part(&mut buf).max(0).wrap::<usize>();
        ds.close();
        pcm = Some(buf[..n].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect());
    }
    pcm
}

#[test]
fn track_definitions_play_their_patches_through_the_mixer() {
    let _g = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(eng) = boot() else { return };
    let dir = sound::testdata::game_dir().unwrap();
    let mut m = persist::PersistResourceManager::new();
    m.load_archive_from_path(&dir.join("Sound.dat")).unwrap();
    let mut defs: Vec<_> = m.keys().copied().filter(|k| k.type_id == ids::TYPE_TRACKDEF).collect();
    defs.sort_by_key(|k| (k.group_id, k.instance_id));
    assert_eq!(defs.len(), 869);

    let mixer = backend::output::mixer();
    eng.hitman.set_track_flow_error_handler(recording_handler);
    let debug = std::env::var("ENGINE_REAL_DEBUG").is_ok();
    let mut silent: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::default();
    let (mut created, mut voiced, mut exact, mut checked) = (0, 0, 0, 0);
    for k in &defs {
        let before: HashSet<u64> = mixer.voices().iter().map(|v| v.0).collect();
        let Some(snd) =
            eng.mgr.get_sound(k.instance_id, 0, None, ids::IID_IGZSND).and_then(|f| f.role::<dyn SndInterface>())
        else {
            continue;
        };
        created += 1;
        snd.play(1024, false, 1);
        run(&eng, 500);
        let new: Vec<_> = mixer.voices().into_iter().filter(|v| !before.contains(&v.0)).collect();
        let errors = ERRORS.with(|e| std::mem::take(&mut *e.borrow_mut()));
        if new.is_empty() {
            let why = errors.first().cloned().unwrap_or_else(|| "no note within 500 ms, no error".into());
            if debug {
                println!("{:08x}: silent: {why}", k.instance_id);
            }
            *silent.entry(why).or_default() += 1;
        }
        if !new.is_empty() {
            voiced += 1;
            // The patch the track ended on, and the PCM its data source gives.
            let regs_iface = snd.role::<dyn SndRegisterSet>();
            if let Some(track_regs) = regs_iface {
                let patch = track_regs.get_register_val(regs::PATCH).cast_unsigned();
                if let Some(pcm) = note_pcm(&eng, patch) {
                    checked += 1;
                    if new.iter().any(|v| v.1.samples.read().unwrap().as_slice() == pcm.as_slice()) {
                        exact += 1;
                    } else {
                        println!("{:08x}: no voice holds the PCM of patch {patch:08x}", k.instance_id);
                    }
                }
            }
        }
        snd.kill();
        run(&eng, 40);
    }
    println!(
        "{created} of {} track definitions created, {voiced} put a voice in the mixer, \
         {exact} of {checked} checked voices hold exactly the PCM of the track's patch",
        defs.len()
    );
    println!("tracks without a voice, by first flow error: {silent:#?}");
    // Every silent track is explained by the data: a global property the
    // game layer sets (AudioEventHandler et al., not part of this
    // module), a patch with no sound record in Sound.dat, or a script that
    // plays no note in the first 500 ms.
    for why in silent.keys() {
        assert!(
            why == "Could not get global property at kTrackCmdSetGlobalLocal"
                || why == "Sample file not found"
                || why == "no note within 500 ms, no error",
            "unexpected: {why}"
        );
    }
    assert!(created > 800, "{created}");
    assert!(voiced > 600, "{voiced}");
    assert!(checked > 600 && exact == checked, "{exact}/{checked}");
    eng.shutdown();
}

/// Counts `DoCompletionFunction` calls.
struct Completions(std::cell::Cell<u32>);
impl sound::com::Object for Completions {
    framework::interfaces! { Completions { dyn sound::interfaces::SndCompletionFunctionObject } }
}
impl sound::interfaces::SndCompletionFunctionObject for Completions {
    fn do_completion_function(&self, _s: Option<std::rc::Rc<dyn SndInterface>>) {
        self.0.set(self.0.get() + 1);
    }
}

/// Pumps the engine in 20 ms steps and renders the mixer like the output
/// device does (voices only advance when rendered), until `done` or `ms`.
fn run_rendering(eng: &engine::SoundEngine, ms: u64, done: impl Fn() -> bool) -> u64 {
    const RATE: u32 = 44_100;
    let mut out = vec![0.0f32; 2 * (RATE as usize / 50)];
    let mut t = 0;
    while t < ms && !done() {
        clock::advance(20);
        eng.pump();
        backend::mixer().render(&mut out, 2, RATE);
        t += 20;
    }
    t
}

/// A one-shot track ends when its bytecode's wait on its note (opcode 10) finishes. The track then kills itself and the completion function fires.
/// If the player's completion flag were sticky, that wait would never end. The sound manager would then keep every one-shot, and resume would replay them all on focus regain.
/// Track `0x09dc2007` is one of the 391 one-shot track definitions in Sound.dat that hung this way.
#[test]
fn one_shot_tracks_end_and_fire_their_completion() {
    let _g = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(eng) = boot() else { return };
    let snd = eng
        .mgr
        .get_sound(0x09dc_2007, 0, None, ids::IID_IGZSND)
        .and_then(|f| f.role::<dyn SndInterface>())
        .expect("track definition 0x09dc2007");
    let done = std::rc::Rc::new(Completions(std::cell::Cell::new(0)));
    let cn = snd.role::<dyn sound::interfaces::SndCompletionNotification>().expect("completion face");
    cn.set_completion_notification(Some(done.clone()));
    snd.role::<dyn SndRegisterSet>().unwrap().set_register_val(16, 3, false);
    assert!(snd.play_args(1, 1024, 512, 0));
    assert!(snd.is_playing());
    let t = run_rendering(&eng, 30_000, || done.0.get() > 0);
    assert_eq!(done.0.get(), 1, "completion after {t} ms");
    assert!(!snd.is_playing(), "the track is over");
    eng.shutdown();
}
