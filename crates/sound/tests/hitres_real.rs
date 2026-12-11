//! The property-set serializers on the real game data: every track
//! definition of Sound.dat (869 legacy "TKDT" records), `Write_OldFormat`
//! round trips, the absence of binary/XML property-set records in the
//! install, and the 12 records of type 0x9D796DB4.
//!
//! Run with `--nocapture` to see the statistics and three parsed
//! definitions.

use std::collections::BTreeMap;

use persist::ResourceKey;
use sound::hitres::{self, any, legacy, serializer, xml};
use sound::{PropertySet, resources, testdata};

fn sound_dat() -> Option<(persist::DBPF, std::path::PathBuf)> {
    let path = testdata::game_file("Sound.dat").or_else(|| testdata::skip("Sound.dat"))?;
    resources::reset();
    resources::add_dat_file(&path).unwrap();
    let mut r = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
    Some((persist::DBPF::read(&mut r).unwrap(), path))
}

fn track_keys(dbpf: &persist::DBPF) -> Vec<ResourceKey> {
    dbpf.entries.iter().filter(|e| e.tgi.type_id == hitres::TYPE_TRACK_LEGACY).map(|e| e.tgi).collect()
}

/// What the game's resource manager does: `CreateInstance` (two initial
/// values) then Read.
fn load(key: &ResourceKey, raw: &[u8]) -> (bool, PropertySet) {
    let set = PropertySet::new();
    hitres::init_new_track_set(&set);
    let ok = hitres::track_read(&set, key, raw);
    (ok, set)
}

fn dump(set: &PropertySet) -> String {
    use std::fmt::Write as _;
    let mut s = String::new();
    for (k, img) in set.entries() {
        let _ = writeln!(s, "    0x{k:08X} = {}", any::AnyValue::from_image(&img).describe());
    }
    s
}

#[test]
fn every_track_definition_parses() {
    let Some((dbpf, _)) = sound_dat() else { return };
    let keys = track_keys(&dbpf);
    assert_eq!(keys.len(), 869);
    let mut failed = Vec::new();
    let mut per_def: BTreeMap<u32, u32> = BTreeMap::new();
    let mut per_prop: BTreeMap<u32, u32> = BTreeMap::new();
    let mut versions: BTreeMap<u32, u32> = BTreeMap::new();
    let mut headers: BTreeMap<&str, u32> = BTreeMap::new();
    let mut types: BTreeMap<u32, u32> = BTreeMap::new();
    let mut shown = 0;
    for key in &keys {
        let raw = resources::read_record(key).unwrap();
        let h = if raw.starts_with(b"2DKT") {
            "2DKT+len"
        } else if raw.starts_with(b"TKDT") {
            "TKDT"
        } else {
            "other"
        };
        *headers.entry(h).or_default() += 1;
        let text = legacy::legacy_text(&raw);
        let mut line = text.clone();
        let _ = hitres::text::split_token(&mut line, b",");
        let version = hitres::text::convert_to_u32(&hitres::text::split_token(&mut line, b","));
        *versions.entry(version).or_default() += 1;
        let (ok, set) = load(key, &raw);
        if !ok {
            failed.push(*key);
            continue;
        }
        *per_def.entry(set.num_values()).or_default() += 1;
        for (k, img) in set.entries() {
            *per_prop.entry(k).or_default() += 1;
            *types.entry(any::AnyValue::image_type_id(&img)).or_default() += 1;
        }
        if shown < 3 && (shown == 0 || raw.starts_with(b"2DKT") == (shown == 1)) {
            println!(
                "{:08X} {:08X} {:08X}: {:?}",
                key.type_id,
                key.group_id,
                key.instance_id,
                String::from_utf8_lossy(&raw)
            );
            print!("{}", dump(&set));
            shown += 1;
        }
    }
    println!("headers: {headers:?}");
    println!("versions: {versions:?}");
    println!("values per definition (incl. the 2 CreateInstance values and the instance id): {per_def:?}");
    println!("value types: {:?}", types.iter().map(|(t, n)| (format!("0x{t:08X}"), *n)).collect::<Vec<_>>());
    println!("definitions per property:");
    for (k, n) in &per_prop {
        println!("    0x{k:08X}: {n}");
    }
    println!("failed (patch == own instance): {failed:08x?}");
    assert!(failed.is_empty(), "{} definitions refer to themselves", failed.len());
    assert_eq!(headers.get("other"), None);
}

#[test]
fn write_old_format_round_trips() {
    let Some((dbpf, _)) = sound_dat() else { return };
    let (mut identical, mut total, mut plain, mut plain_identical) = (0, 0, 0, 0);
    for key in track_keys(&dbpf) {
        let raw = resources::read_record(&key).unwrap();
        let (ok, set) = load(&key, &raw);
        assert!(ok);
        let out = legacy::write_old_format(&set);
        // deterministic
        assert_eq!(out, legacy::write_old_format(&set));
        let (ok2, back) = load(&key, &out);
        assert!(ok2);
        assert_eq!(set.entries(), back.entries(), "{key:08x?}");
        // and through the codec entry point
        assert_eq!(hitres::track_write(&set, &key), Some(out.clone()));
        total += 1;
        identical += u32::from(out == raw);
        if raw.starts_with(b"TKDT") {
            plain += 1;
            plain_identical += u32::from(out == raw);
        }
    }
    println!(
        "Write_OldFormat byte-identical to the shipped record: {identical} of {total} ({plain_identical} of the {plain} without a 2DKT header)"
    );
    assert_eq!(identical, plain_identical, "a 2DKT record cannot be identical (no header is written)");
}

#[test]
fn no_binary_or_xml_property_set_in_the_install() {
    let Some(gd) = testdata::game_dir().or_else(|| testdata::skip("GameData")) else { return };
    let wanted = [hitres::TYPE_TRACK, hitres::TYPE_PROPERTY_SET_XML, hitres::TYPE_PROPERTY_SET_BINARY, 0xDB9A_4F83];
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    let mut files = 0;
    let mut stack = vec![gd];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let Ok(f) = std::fs::File::open(&p) else { continue };
            let mut r = std::io::BufReader::new(f);
            let Ok(dbpf) = persist::DBPF::read(&mut r) else { continue };
            files += 1;
            for e in &dbpf.entries {
                *counts.entry(e.tgi.type_id).or_default() += 1;
            }
        }
    }
    println!("{files} DBPF files");
    for t in wanted {
        assert_eq!(counts.get(&t).copied().unwrap_or(0), 0, "type 0x{t:08X}");
    }
    assert_eq!(counts.get(&hitres::TYPE_TRACK_LEGACY).copied(), Some(869));
}

/// The 12 records of type 0x9D796DB4 (group 0xCA4D19E3, the group of the
/// .hit record) are not property sets: their first u32 is 0, so the
/// serializer would hand them to the XML reader, which fails (no parser in
/// the game; not XML either). Nothing in the binary references the type.
/// Their instance ids are track-data entry points: values of field 1
/// (0xFF5F15E1) of track definitions and/or ids in the entry table of the
/// compiled .hit record (9 of the 12); two are referenced by nothing. They
/// look like per-entry-point compiled track scripts that the .hit record
/// superseded.
#[test]
fn the_9d796db4_records() {
    let Some((dbpf, _)) = sound_dat() else { return };
    let recs: Vec<ResourceKey> = dbpf.entries.iter().filter(|e| e.tgi.type_id == 0x9D79_6DB4).map(|e| e.tgi).collect();
    assert_eq!(recs.len(), 12);
    let hit = resources::read_record(&resources::key(0x2026_960B, 0xCA4D_19E3, 0xEA76_8228)).unwrap();
    assert_eq!(&hit[..4], b"HIT!");
    let mut entry_points: BTreeMap<u32, u32> = BTreeMap::new();
    for key in track_keys(&dbpf) {
        let (_, set) = load(&key, &resources::read_record(&key).unwrap());
        if let Some(v) = any::value_u32(&set, legacy::FIELDS[1].0) {
            *entry_points.entry(v).or_default() += 1;
        }
    }
    xml::register_mini_expat();
    let mut in_hit = 0;
    let mut orphans = Vec::new();
    for k in &recs {
        assert_eq!(k.group_id, 0xCA4D_19E3);
        let raw = resources::read_record(k).unwrap();
        assert_eq!(&raw[..4], &[0, 0, 0, 0]);
        assert!(!serializer::read(&raw, &PropertySet::new()));
        let used = entry_points.get(&k.instance_id).copied().unwrap_or(0);
        let found = hit.windows(4).any(|w| w == k.instance_id.to_le_bytes());
        in_hit += usize::from(found);
        println!(
            "0x{:08X}: {} bytes, {} instructions?, entry point of {used} track defs, in .hit: {found}",
            k.instance_id,
            raw.len(),
            u32::from_le_bytes(raw[4..8].try_into().unwrap())
        );
        if used == 0 && !found {
            orphans.push(k.instance_id);
        }
    }
    // Two of them are referenced by nothing at all.
    assert_eq!(orphans, vec![0xCA21_EE2F, 0xEB9D_AE7E]);
    sound::com::unregister::<dyn xml::ExpatParser>(xml::CLSID_EXPAT_PARSER);
    assert_eq!(in_hit, 9);
}
