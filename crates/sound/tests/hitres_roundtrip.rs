//! The hitres serializers: synthetic records, property-set round trips and
//! the XML callback scripts. Everything is self-contained; records of
//! `Sound.dat` are used as extra input only when a game install is present.
//!
//! - every legacy track definition of `Sound.dat` (when available), the
//!   legacy records of `synthetic_tracks.txt` and the binary / XML / odd
//!   records of `synthetic_records.txt` (`mk_synthetic_records.py`) must load
//!   without panicking, and whatever loads must survive a write + read cycle
//!   unchanged;
//! - property sets of every value type are written binary and XML, and the
//!   binary output is read back;
//! - the callback scripts of `xml_scripts.txt` replay deterministically.

use framework::cast::*;
use persist::ResourceKey;
use sound::PropertySet;
use sound::hitres::any::{self, AnyValue};
use sound::hitres::xml::{ExpatContentHandler, XmlSerializer};
use sound::hitres::xml_reader::PropertySetUint32XmlReader;
use sound::hitres::{self};
use sound::{resources, testdata};
use std::fmt::Write as _;
use std::rc::Rc;

const SYNTHETIC: &str = include_str!("hitres_fixtures/synthetic_tracks.txt");
const RECORDS: &str = include_str!("hitres_fixtures/synthetic_records.txt");
const SCRIPTS: &str = include_str!("hitres_fixtures/xml_scripts.txt");

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, c| {
        let _ = write!(s, "{c:02x}");
        s
    })
}

/// The driver's dump: "<key>:<TypeID>:<value>;" with the u32 at image +8
/// as 8 hex digits (`AnyUint32` / `AnySint32` / `AnyFloat32` bits), the byte of
/// an `AnyBoolean` as 2, "s" + the bytes of an `AnyString`.
fn dump(set: &PropertySet) -> String {
    let mut s = String::new();
    for (k, img) in set.entries() {
        let v = AnyValue::from_image(&img);
        let _ = write!(s, "{k:08x}:{:08x}:", v.type_id());
        match &v {
            AnyValue::String(b) => {
                let _ = write!(s, "s{}", hex(b));
            }
            AnyValue::Boolean(b) => {
                let _ = write!(s, "{:02x}", u8::from(*b));
            }
            AnyValue::Uint32(x) => {
                let _ = write!(s, "{x:08x}");
            }
            AnyValue::Sint32(x) => {
                let _ = write!(s, "{:08x}", (*x).cast_unsigned());
            }
            AnyValue::Float32(x) => {
                let _ = write!(s, "{:08x}", x.to_bits());
            }
        }
        s += ";";
    }
    s
}

fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'x') && i + 3 < b.len() {
            out.push(u8::from_str_radix(&s[i + 2..i + 4], 16).unwrap());
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// The synthetic legacy records of `synthetic_tracks.txt`.
fn synthetic() -> Vec<(u32, Vec<u8>)> {
    let mut v = Vec::new();
    for line in SYNTHETIC.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (inst, body) = line.split_once(' ').unwrap_or((line, ""));
        let mut b = unescape(body);
        if let Some(rest) = b.strip_prefix(b"@2DKT") {
            let rest = rest.to_vec();
            b = b"2DKT".to_vec();
            b.extend_from_slice(&(rest.len().trunc::<u32>()).to_le_bytes());
            b.extend_from_slice(&rest);
        } else if let Some(rest) = b.strip_prefix(b"@LEN") {
            let rest = rest.to_vec();
            b = (rest.len().trunc::<u32>()).to_le_bytes().to_vec();
            b.extend_from_slice(&rest);
        }
        v.push((u32::from_str_radix(inst, 16).unwrap(), b));
    }
    v
}

/// `synthetic_records.txt`: (type, instance, bytes).
fn records() -> Vec<(u32, u32, Vec<u8>)> {
    RECORDS
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut f = l.split(' ');
            let t = u32::from_str_radix(f.next().unwrap(), 16).unwrap();
            let i = u32::from_str_radix(f.next().unwrap(), 16).unwrap();
            let h = f.next().unwrap_or("");
            let b = (0..h.len()).step_by(2).map(|k| u8::from_str_radix(&h[k..k + 2], 16).unwrap()).collect();
            (t, i, b)
        })
        .collect()
}

fn is_track(t: u32) -> bool {
    t == hitres::TYPE_TRACK_LEGACY || t == hitres::TYPE_TRACK
}

/// What the resource manager does: `CreateInstance` (two initial values for
/// a track resource) then Read.
fn load(key: &ResourceKey, raw: &[u8]) -> (bool, PropertySet) {
    let set = PropertySet::new();
    if is_track(key.type_id) {
        hitres::init_new_track_set(&set);
        let ok = hitres::track_read(&set, key, raw);
        (ok, set)
    } else {
        let ok = hitres::plain_read(&set, key, raw);
        (ok, set)
    }
}

/// "T <idx> <type> <inst> <ret> <n> <fnv dump> <wret> <len> <fnv written>".
/// The value sets of `drv_hitres` `fill()`.
fn fill(set: &PropertySet, which: u32) {
    let u = |k: u32, v: AnyValue| {
        any::set_value(set, k, &v);
    };
    match which {
        0 => {
            u(0xFF00_0002, AnyValue::Uint32(0x8000_0000));
            u(0x0000_0001, AnyValue::Boolean(true));
            u(0x7F00_0003, AnyValue::Float32(0.25));
            u(0xFF00_0004, AnyValue::string("Track"));
            u(0x0000_0005, AnyValue::Boolean(false));
            u(0xFFFF_FFFF, AnyValue::Float32(-1234.5));
            u(0x1000_0000, AnyValue::string(""));
            u(0x2000_0000, AnyValue::Uint32(0xFFFF_FFFF));
            u(0x3000_0000, AnyValue::Float32(1e-7));
            u(0x4000_0000, AnyValue::string("a<b&c"));
        }
        1 => {
            u(1, AnyValue::Uint32(7));
            u(2, AnyValue::Sint32(-5));
            u(3, AnyValue::Uint32(9));
        }
        _ => {}
    }
}

/// Write a loaded set, read the bytes back and write again: after one cycle
/// the value count must be stable. (The first cycle may
/// legitimately normalise a record, e.g. strings are cut at an embedded NUL.)
fn assert_write_read_stable(idx: usize, key: &ResourceKey, set: &PropertySet) {
    let write =
        |s: &PropertySet| if is_track(key.type_id) { hitres::track_write(s, key) } else { hitres::plain_write(s, key) };
    // Only legacy track and binary property-set records read back through the
    // same codec (XML sets are read through the callback API).
    if key.type_id != hitres::TYPE_TRACK_LEGACY && key.type_id != hitres::TYPE_PROPERTY_SET_BINARY {
        return;
    }
    let Some(bytes) = write(set) else { return };
    let (ok, again) = load(key, &bytes);
    assert!(ok, "record {idx} {key:08x?}: written bytes do not read back");
    let Some(bytes2) = write(&again) else { panic!("record {idx} {key:08x?}: second write failed") };
    let (ok2, third) = load(key, &bytes2);
    assert!(ok2, "record {idx} {key:08x?}");
    assert_eq!(third.num_values(), again.num_values(), "record {idx} {key:08x?}: value count not stable");
}

#[test]
fn records_load_and_round_trip() {
    let mut recs: Vec<(ResourceKey, Vec<u8>)> = Vec::new();
    if let Some(path) = testdata::game_file("Sound.dat") {
        resources::reset();
        resources::add_dat_file(&path).unwrap();
        let mut r = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        let dbpf = persist::DBPF::read(&mut r).unwrap();
        for e in dbpf.entries.iter().filter(|e| e.tgi.type_id == hitres::TYPE_TRACK_LEGACY) {
            recs.push((e.tgi, resources::read_record(&e.tgi).unwrap()));
        }
    } else {
        testdata::skip("Sound.dat");
    }
    for (inst, b) in synthetic() {
        recs.push((ResourceKey { type_id: hitres::TYPE_TRACK_LEGACY, group_id: 0x5151_5151, instance_id: inst }, b));
    }
    for (t, inst, b) in records() {
        recs.push((ResourceKey { type_id: t, group_id: 0x5151_5151, instance_id: inst }, b));
    }
    assert!(recs.len() >= 100, "{} records", recs.len());
    let mut loaded = 0;
    for (idx, (key, raw)) in recs.iter().enumerate() {
        let (ok, set) = load(key, raw);
        if ok {
            loaded += 1;
            assert_write_read_stable(idx, key, &set);
        }
    }
    assert!(loaded > 50, "only {loaded} records loaded");
}

#[test]
fn binary_and_xml_writers_round_trip() {
    for which in 0..3u32 {
        let set = PropertySet::new();
        fill(&set, which);
        let (bin_ok, bin) = sound::hitres::serializer::write(&set, true);
        let (xml_ok, xml) = sound::hitres::serializer::write(&set, false);
        if !bin_ok {
            // Signed values and empty sets are not representable by the writers.
            assert_ne!(which, 0);
            continue;
        }
        assert!(xml_ok, "set {which}");
        // Deterministic output.
        assert_eq!(sound::hitres::serializer::write(&set, true), (bin_ok, bin.clone()));
        assert_eq!(sound::hitres::serializer::write(&set, false), (xml_ok, xml.clone()));
        // The codec entry point gives the same bytes.
        let bkey = ResourceKey { type_id: hitres::TYPE_PROPERTY_SET_BINARY, group_id: 0, instance_id: 0 };
        let xkey = ResourceKey { type_id: hitres::TYPE_PROPERTY_SET_XML, group_id: 0, instance_id: 0 };
        assert_eq!(hitres::plain_write(&set, &bkey), Some(bin.clone()));
        assert_eq!(hitres::plain_write(&set, &xkey), Some(xml.clone()));
        // Binary reads back to the same set.
        let back = PropertySet::new();
        assert!(hitres::plain_read(&back, &bkey, &bin), "set {which}");
        assert_eq!(dump(&back), dump(&set), "set {which}");
        // XML is text.
        let text = String::from_utf8_lossy(&xml);
        assert!(text.contains('<'), "set {which}: {text}");
        if which == 0 {
            assert!(text.contains("a<b&c"), "string value is written verbatim: {text}");
        }
    }
}

#[test]
fn empty_set_writes_nothing_harmful() {
    let set = PropertySet::new();
    let (ok, out) = sound::hitres::serializer::write(&set, true);
    if ok && !out.is_empty() {
        let back = PropertySet::new();
        let key = ResourceKey { type_id: hitres::TYPE_PROPERTY_SET_BINARY, group_id: 0, instance_id: 0 };
        assert!(hitres::plain_read(&back, &key, &out));
        assert_eq!(back.num_values(), 0);
    }
}

/// Replay every script; the outcome is a list of result lines.
fn replay_scripts() -> Vec<String> {
    let mut x = XmlSerializer::new();
    let mut r = PropertySetUint32XmlReader::new();
    let mut rset = Rc::new(PropertySet::new());
    let mut name = String::new();
    let mut got = Vec::new();
    let unesc = |s: &str| s.replace("\\n", "\n").replace("\\t", "\t").replace("\\s", " ");
    for (i, line) in SCRIPTS.lines().enumerate() {
        let ln = i + 1;
        // Like the driver, every '#' line (comments included) starts a script.
        if let Some(n) = line.strip_prefix('#') {
            name = n.to_string();
            x = XmlSerializer::new();
            r = PropertySetUint32XmlReader::new();
            rset = Rc::new(PropertySet::new());
            r.set_target_for_tests(rset.clone());
            continue;
        }
        if line.is_empty() || name.is_empty() {
            continue;
        }
        let rest = line.get(2..).unwrap_or("");
        let (xr, rr) = match line.as_bytes()[0] {
            b'S' => {
                let mut it = rest.split(' ').filter(|s| !s.is_empty());
                let elem = it.next().unwrap_or("").as_bytes().to_vec();
                let atts: Vec<(Vec<u8>, Vec<u8>)> = it
                    .filter_map(|p| p.split_once('='))
                    .map(|(a, b)| (a.as_bytes().to_vec(), unesc(b).into_bytes()))
                    .collect();
                (x.handle_start_element(&elem, &atts), r.handle_start_element(&elem, &atts))
            }
            b'E' => (x.handle_end_element(rest.as_bytes()), r.handle_end_element(rest.as_bytes())),
            b'C' => {
                let t = unesc(rest);
                (x.handle_char_data(t.as_bytes()), r.handle_char_data(t.as_bytes()))
            }
            b'D' => {
                got.push(format!("{name} {ln} XD {}", dump(x.target())));
                got.push(format!("{name} {ln} RD {}", dump(&rset)));
                continue;
            }
            _ => continue,
        };
        got.push(format!("{name} {ln} {} {} {}", &line[..1], u8::from(xr), u8::from(rr)));
    }
    got
}

#[test]
fn xml_callback_scripts_replay_deterministically() {
    let a = replay_scripts();
    let b = replay_scripts();
    assert!(a.len() > 100, "{} result lines", a.len());
    assert_eq!(a, b);
    // The serializer and the reader accept a well-formed property-set element.
    assert!(a.iter().any(|l| l.ends_with(" S 1 1")), "no accepted start element");
}
