//! `HitMan` against the game's data: the .hit bytecode record, the sound INI,
//! the 214 hit lists and the 869 track definitions of Sound.dat, and the VM
//! running every entry point. Skipped when the game is not installed.
//!
//! `cargo test -p sound --features hitman --test hitman_real -- --nocapture`
//! prints the disassembly of TracksMain.hit and what each entry point does.

#[path = "hitman_common.rs"]
mod common;

use framework::object::RoleLookup as _;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use common::*;
use framework::cast::*;
use sound::hitman::hit_list::HitList;
use sound::hitman::hitman::{HitAppDataRequestHandler, HitMan};
use sound::hitman::ini::{HitIniFile, IniFile};
use sound::hitman::opcodes;
use sound::hitman::regs;
use sound::hitman::resource::HitPropertySetResource;
use sound::hitman::track::HitTrackPlayer;
use sound::interfaces::*;
use sound::{ids, property_set, resources};

const HIT_KEY: (u32, u32, u32) = (0x2026_960B, 0xCA4D_19E3, 0xEA76_8228);

fn hit_key() -> persist::ResourceKey {
    resources::key(HIT_KEY.0, HIT_KEY.1, HIT_KEY.2)
}

fn ini_bytes() -> Option<Vec<u8>> {
    let (t, g, i) = ids::KEY_SOUND_INI;
    resources::read_record(&resources::key(t, g, i))
}

/// The game's app data handler is the game code; this one answers 0 and logs.
struct ZeroAppData;
impl HitAppDataRequestHandler for ZeroAppData {
    fn get_source_data_field(&self, object: i32, field: i32) -> Option<i32> {
        log(format!("app_data obj {object:08x} field {field}"));
        Some(0)
    }
}

/// setup + game data + the INI applied (`EnumDefaultEntries`).
fn boot_with_ini() -> Option<Env> {
    let env = setup();
    load_game_data()?;
    let ini = HitIniFile::new(&ini_bytes().expect("sound INI record"));
    assert!(ini.enum_default_entries());
    Some(env)
}

#[test]
fn parse_real_hit_file() {
    let _env = setup();
    if load_game_data().is_none() {
        return;
    }
    let raw = resources::read_record(&hit_key()).expect("hit record");
    assert_eq!(raw.len(), 869);
    assert_eq!(&raw[0..4], b"HIT!");
    assert_eq!(&raw[12..16], b"TRAX");
    let hm = sound::hitman::hm().unwrap();
    assert!(hm.parse_hit_file_from_igz_persist_record_as_igz_file(&hit_key()));
    let blocks = hm.track_data_blocks();
    assert_eq!(blocks.len(), 1);
    let b = &blocks[0];
    assert_eq!(b.data_size(), 869);
    let eps = b.entry_points();
    // 22 (id, offset) pairs between "ENTP" (685) and "EENT" (865).
    assert_eq!(eps.len(), 22);
    assert_eq!(eps[0], (0xa912_03fb, 16));
    assert_eq!(eps[21], (0x691b_c6ec, 659));
    assert_eq!(hm.track_data_entry_point(0xe921_1787).map(|p| p.pos), Some(119));
    assert!(hm.track_data_entry_point(0x1234_5678).is_none());
}

#[test]
fn filepath_embedded_key() {
    let k = HitMan::filepath_has_embedded_key("Sound\\TLO\\TracksMain_2026960b_ca4d19e3_ea768228.hit").unwrap();
    assert_eq!((k.type_id, k.group_id, k.instance_id), HIT_KEY);
    // the scan resumes at the last digit of the previous run: 16 hex digits
    // give two overlapping runs, so a third is still needed
    assert!(HitMan::filepath_has_embedded_key("x0123456789abcdef.hit").is_none());
    assert!(HitMan::filepath_has_embedded_key("TracksMain.hit").is_none());
    // a zero run fails the key
    assert!(HitMan::filepath_has_embedded_key("00000000_11111111_22222222").is_none());
}

#[test]
fn disassemble_real_bytecode() {
    let _env = setup();
    if load_game_data().is_none() {
        return;
    }
    let raw = resources::read_record(&hit_key()).unwrap();
    let entp = raw.windows(4).position(|w| w == b"ENTP").unwrap();
    let mut eps = BTreeMap::new();
    let mut q = entp + 4;
    while &raw[q..q + 4] != b"EENT" {
        let id = u32::from_le_bytes(raw[q..q + 4].try_into().unwrap());
        let off = u32::from_le_bytes(raw[q + 4..q + 8].try_into().unwrap());
        eps.insert(off as usize, id);
        q += 8;
    }
    let listing = opcodes::disassemble(&raw, 16, entp);
    let mut starts = BTreeSet::new();
    let mut end = 16;
    println!("TracksMain.hit: code 16..{entp}, {} instructions", listing.len());
    for i in &listing {
        if let Some(id) = eps.get(&i.offset) {
            println!("entry_{id:08x}:");
        }
        println!("  {}", i.text());
        assert!(i.info.is_some(), "illegal byte {} at {}", i.byte, i.offset);
        starts.insert(i.offset);
        end = i.offset + i.size();
    }
    assert_eq!(end, entp, "the sweep must end exactly at ENTP");
    for (off, id) in &eps {
        assert!(starts.contains(off), "entry {id:08x} at {off} is not an instruction boundary");
    }
    // Jump/call targets are instruction boundaries too.
    for i in &listing {
        if let Some(info) = i.info {
            for (k, v) in info.operands.iter().zip(&i.operands) {
                if *k == opcodes::Operand::J {
                    assert!(
                        starts.contains(&((*v).wrap::<usize>())),
                        "{} jumps into the middle of an instruction",
                        i.text()
                    );
                }
                if *k == opcodes::Operand::E {
                    assert!(eps.values().any(|id| *id == (*v).trunc::<u32>()), "{} calls an unknown entry", i.text());
                }
            }
        }
    }
    let mut used = BTreeMap::new();
    for i in &listing {
        *used.entry(i.info.unwrap().name).or_insert(0) += 1;
    }
    println!("opcodes used: {used:?}");
}

#[test]
fn real_ini_parsed_and_applied() {
    let Some(env) = boot_with_ini() else { return };
    let ini = IniFile::from_bytes(&ini_bytes().unwrap());
    assert_eq!(ini.read_entry("config", "DefaultSndDataSourcePlayer2DClassId").as_deref(), Some("0xfded7f31 ; cGZSnd"));
    assert_eq!(
        ini.read_entry("TrackDataBlocks", "0x5b84113f").as_deref(),
        Some("Sound\\TLO\\TracksMain_2026960b_ca4d19e3_ea768228.hit")
    );
    assert_eq!(ini.entries("TrackDefSegments").len(), 7);
    assert_eq!(ini.entries("SampleDataSegments").len(), 41);
    // [Config]
    assert_eq!(env.mgr.get_default_snd_data_source_player_2d_class_id(), 0xfded_7f31);
    assert_eq!(env.mgr.get_default_snd_data_source_player_3d_class_id(), 0xfded_7f34);
    // [SndFileDefaultDataSourceClassIds]
    assert_eq!(env.sys.get_extension_default_data_source_class_id("xa"), Some(0x1d07_eb4b));
    assert_eq!(env.sys.get_extension_default_data_source_class_id("MP3"), Some(0x3cec_2b47));
    // [TrackDataBlocks]: the .hit from the DB record (embedded key)
    let blocks = env.hm.track_data_blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].entry_points().len(), 22);
    // type groups: [DBSegmentDirectoryFiles] (type, group) and
    // [HitManTypeGroups] (group, type)
    let tg = env.hm.type_groups();
    assert_eq!(tg.get(&0x7b1a_cfcd), Some(&vec![0x9dbd_bf74]));
    assert_eq!(tg.get(&0x2026_960b), Some(&vec![0x9dbd_bf74, 0xca4d_19e3]));
    assert_eq!(tg.get(&0x9d79_6db4), Some(&vec![0xca4d_19e3]));
    assert_eq!(tg.get(&0x9dbd_bf74), Some(&vec![0x7b1a_cfcd]));
    // [SndDataSourceCreators]: creator 0xdc1f73db with the sample groups
    let sections = sound::hitman::ini::snd_data_source_creator_sections();
    assert_eq!(sections.get(&0xdc1f_73db).map(std::string::String::as_str), Some("SampleDataSegments"));
    let c = env.mgr.get_snd_data_source_creator(0xdc1f_73db).expect("data source creator");
    // The creator got the 41 groups of [SampleDataSegments]: a sound of each
    // group present in Sound.dat gets a data source through it, an id of no
    // listed group does not.
    let ini = sound::hitman::ini::IniFile::from_bytes(&ini_bytes().unwrap());
    let groups: Vec<u32> = ini.string_map("SampleDataSegments").into_keys().collect();
    assert_eq!(groups.len(), 41);
    let dir = sound::testdata::game_dir().unwrap();
    let keys = persist_entries(&dir.join("Sound.dat"));
    let mut served = 0;
    for g in &groups {
        // (an XA or WAV record: Freshness scores share the sound type)
        let audio = |k: &&persist::ResourceKey| {
            resources::read_record(k).is_some_and(|r| r.starts_with(b"XA") || r.starts_with(b"RIFF"))
        };
        if let Some(k) = keys.iter().filter(|k| k.type_id == ids::TYPE_SOUND && k.group_id == *g).find(audio) {
            assert!(c.create_snd_data_source(k.instance_id, 0, None).is_some(), "{g:08x}");
            served += 1;
        }
    }
    assert!(served > 30, "{served}");
    if let Some(k) = keys.iter().find(|k| k.type_id == ids::TYPE_SOUND && !groups.contains(&k.group_id)) {
        let other = keys
            .iter()
            .any(|o| o.type_id == ids::TYPE_SOUND && o.instance_id == k.instance_id && groups.contains(&o.group_id));
        if !other {
            assert!(c.create_snd_data_source(k.instance_id, 0, None).is_none());
        }
    }
    // [SndCreators]: cHitSegmentTrackCreator finds a shipped track
    // definition through the [TrackDefSegments] groups; an unknown id finds
    // no track definition and no sample.
    assert!(env.mgr.get_sound(0xEA76_214F, 0, None, ids::IID_IGZSND).is_some());
    assert!(env.mgr.get_sound(0x0000_0001, 0, None, ids::IID_IGZUNKNOWN).is_none());
    // [ResourceFactories]: 0x0B8D821A has the Hit factory
    assert!(resources::find_object_factory(ids::TYPE_TRACKDEF).is_some());
    // [DBSegments]: segments created and registered with HitMan; their Init
    // fails because the directories the INI names do not exist.
    assert!(env.hm.find_db_segment(0x9dbd_bf74).is_some());
    assert!(env.hm.find_db_segment(0xca4d_19e3).is_some());
    assert!(!dir.join("Sound/HitLists").exists() && !dir.join("Sound/TLO").exists());
}

#[test]
fn real_hit_lists() {
    let Some(env) = boot_with_ini() else { return };
    let dir = sound::testdata::game_dir().unwrap();
    let ents: Vec<_> =
        persist_entries(&dir.join("Sound.dat")).into_iter().filter(|k| k.type_id == ids::TYPE_HITLIST).collect();
    assert_eq!(ents.len(), 214);
    let mut total = 0;
    for k in &ents {
        let data = resources::read_record(k).unwrap();
        let l = HitList::new();
        assert!(l.read_resource(&data), "{:08x}", k.instance_id);
        let n = l.num_items();
        assert!(n > 0);
        assert_eq!(l.threshold(), (n / 3 + 1).cast_signed());
        total += n;
        // through HitMan: {0x7B1ACFCD, 0x9dbdbf74, id} (cached resource)
        let via = env.hm.get_hit_list(k.instance_id).expect("GetHitList");
        assert_eq!(via.num_items(), n);
        let mut items: Vec<i32> = (0..n).map(|i| via.get_value_by_index(i).unwrap()).collect();
        items.sort_unstable();
        for _ in 0..(3 * n) {
            let v = via.choose();
            assert!(items.binary_search(&v).is_ok());
            // the multiset of items is preserved; `recent` holds at most
            // `threshold` picks, none of which can be picked again while
            // `unused` is not empty
            let (u, r) = via.lists();
            let mut all: Vec<i32> = u.iter().chain(r.iter()).copied().collect();
            all.sort_unstable();
            assert_eq!(all, items);
            assert!(
                r.len().trunc::<i32>() <= via.threshold().max(1),
                "{} recent > threshold {}",
                r.len(),
                via.threshold()
            );
            assert_eq!(r.last(), Some(&v));
        }
        // the cached object keeps its history
        let again = env.hm.get_hit_list(k.instance_id).unwrap();
        assert!(Rc::ptr_eq(&again, &via));
        assert_eq!(l.write_resource(), data);
    }
    println!("214 hit lists, {total} items");
}

fn persist_entries(path: &std::path::Path) -> Vec<persist::ResourceKey> {
    let mut m = persist::PersistResourceManager::new();
    m.load_archive_from_path(path).unwrap();
    let mut v: Vec<persist::ResourceKey> = m.keys().copied().collect();
    v.sort_by_key(|k| (k.type_id, k.group_id, k.instance_id));
    v
}

/// Runs `track` for `ticks` × 20 ms and returns what it did.
fn run_track(env: &Env, track: &HitTrackPlayer, ticks: u32) -> (bool, Vec<String>, Vec<String>) {
    let ok = track.play_args(1024, 0, 0, 0);
    run_ticks(env, ticks, 20);
    (ok, take_log(), take_errors())
}

#[test]
fn run_every_entry_point() {
    let Some(env) = boot_with_ini() else { return };
    env.hm.register_source_data_request_handler(Some(Rc::new(ZeroAppData)));
    let have_codec = property_set::codec().is_some();
    // The patch of a real track definition using each entry point (when
    // the hitres serializers are available).
    let mut patch_of: BTreeMap<u32, u32> = BTreeMap::new();
    if have_codec {
        let dir = sound::testdata::game_dir().unwrap();
        for k in persist_entries(&dir.join("Sound.dat")).into_iter().filter(|k| k.type_id == ids::TYPE_TRACKDEF) {
            if let Some(d) = resources::get_property_set(&k) {
                let ep = sound::hitman::any::value_u32(&d, regs::ENTRY_POINT.cast_unsigned()).unwrap_or(0);
                let p = sound::hitman::any::value_u32(&d, regs::PATCH.cast_unsigned()).unwrap_or(0);
                if ep != 0 && p != 0 {
                    patch_of.entry(ep).or_insert(p);
                }
            }
        }
    } else {
        println!("NOTE: no property-set codec (hitres) installed: track definitions are built from the defaults table");
    }
    let block = env.hm.track_data_blocks()[0].clone();
    let before = sound::hitman::track::num_sound_objects();
    let mut all_errors: Vec<String> = Vec::new();
    for (n, (id, off)) in block.entry_points().into_iter().enumerate() {
        // A minimal definition: parent = the track defaults (0xAB903A1B),
        // the entry point, and a patch when one is known.
        let def = HitPropertySetResource::new_track(resources::key(
            ids::TYPE_TRACKDEF,
            0x7e57_0000,
            0x7e57_0000 + n.trunc::<u32>(),
        ));
        let s = def.property_set();
        sound::hitman::any::set_u32(&s, regs::PARENT.cast_unsigned(), ids::INSTANCE_HIT_TRACK_DEFAULTS);
        sound::hitman::any::set_u32(&s, regs::ENTRY_POINT.cast_unsigned(), id);
        if let Some(p) = patch_of.get(&id) {
            sound::hitman::any::set_u32(&s, regs::PATCH.cast_unsigned(), *p);
        }
        let t = HitTrackPlayer::new();
        assert!(t.set_track_def(s));
        t.reset();
        let (ok, log, errors) = run_track(&env, &t, 500);
        println!(
            "entry {id:08x} @{off:3}: play {ok}, running after 10 s: {}, pc {:?}, wait {} ms",
            t.is_running(),
            t.pc_offset(),
            t.wait_ms()
        );
        for l in log.iter().take(12) {
            println!("    {l}");
        }
        if log.len() > 12 {
            println!("    … {} more events", log.len() - 12);
        }
        for e in &errors {
            println!("    error: {e}");
        }
        all_errors.extend(errors.iter().map(|e| e.split_once(": ").map_or(e.as_str(), |x| x.1).to_string()));
        t.as_snd().kill();
    }
    run_ticks(&env, 5, 20);
    let alive = sound::hitman::track::num_sound_objects();
    println!("track objects alive: {alive} (before: {before})");
    // The shipped bytecode is well formed (no illegal instruction or
    // register, no runaway loop); with these minimal definitions the only
    // flow errors are the missing channel, hit list, global property and
    // sequence group the game would provide.
    let known = [
        "Attempt to play note with no channel",
        "HitList is NULL",
        "Undefined Hit List",
        "Could not get global property at kTrackCmdSetGlobalLocal",
        "kTrackCmdSeqGroupKill: No group ID",
    ];
    for e in &all_errors {
        assert!(known.contains(&e.as_str()), "unexpected flow error: {e}");
    }
    assert_eq!(alive, before, "every track object is released");
}

#[test]
fn real_track_definitions_through_get_sound() {
    let Some(env) = boot_with_ini() else { return };
    if property_set::codec().is_none() {
        println!(
            "NOTE: no property-set codec (hitres) installed: the 869 legacy track definitions cannot be read; skipped"
        );
        return;
    }
    env.hm.register_source_data_request_handler(Some(Rc::new(ZeroAppData)));
    let dir = sound::testdata::game_dir().unwrap();
    let defs: Vec<_> =
        persist_entries(&dir.join("Sound.dat")).into_iter().filter(|k| k.type_id == ids::TYPE_TRACKDEF).collect();
    assert_eq!(defs.len(), 869);
    let (mut made, mut played, mut errs) = (0, 0, 0);
    let mut kinds: BTreeMap<String, u32> = BTreeMap::new();
    for k in &defs {
        let Some(s) =
            env.mgr.get_sound(k.instance_id, 0, None, ids::IID_IGZSND).and_then(|f| f.role::<dyn SndInterface>())
        else {
            continue;
        };
        made += 1;
        if s.play(1024, false, 1) {
            played += 1;
        }
        run_ticks(&env, 25, 20);
        s.kill();
        let _ = take_log();
        for e in take_errors() {
            errs += 1;
            *kinds.entry(e.split_once(": ").map(|x| x.1.to_string()).unwrap_or(e)).or_insert(0u32) += 1;
        }
    }
    println!("{made} tracks created, {played} played, {errs} flow errors: {kinds:#?}");
    // All explained by the data: global properties the game layer sets, and
    // the 6 definitions whose patch has no sound record (their note then
    // has no channel).
    for k in kinds.keys() {
        assert!(
            [
                "Could not get global property at kTrackCmdSetGlobalLocal",
                "Sample file not found",
                "Attempt to play note with no channel"
            ]
            .contains(&k.as_str()),
            "unexpected flow error: {k}"
        );
    }
    assert!(made > 800);
}
