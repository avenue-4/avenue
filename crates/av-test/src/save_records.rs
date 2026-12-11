//! Compares two city saves record by record without the bytes that depend on the writing process. Two checks use it:
//! the port's save of a city the original saved, against the original's own save of it
//! (`crates/av-e2e/tests/original_save_records.rs`), and the invariant "save -> reload -> save holds the same state"
//! (`sc4test.save_records_diff`, `scenarios/lua/invariants.lua`).
//!
//! Records are compared after decompression, so the compressor's choices do not count, and without the bytes that
//! depend on the writing process:
//! - each class stream (group 0x299b2d1b, one record per class) holds its objects as `size u32, CRC u32, id u64,
//!   body`. The id is the object's address in the writing process, and a stream lists its objects in ascending id
//!   order, so the id and the order are per-process. The CRC is the CRC-32 of the id and the body (at most 250000
//!   bytes): it is checked on its own, and comparing the bodies covers the rest;
//! - a reference to another object (`WriteSerializable`) is that object's id followed by its class id. The saves
//!   are compared as object graphs, so a reference counts as the object it reaches, not as its address;
//! - a list the game writes from a hash map keyed by object address comes out in an order that depends on the writing
//!   process, so its entries are compared as a set ([`unordered_entries`]).
//!
//! Everything else must be equal, apart from the records in [`NOT_COMPARED`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Cursor, Read, Seek};
use std::ops::Range;
use std::path::Path;

use av_automata::automata_com_director as automata;
use persist::dbpf::{DBPF, TGI};

/// The group of the class streams, and the type of the class directory record in that group.
pub const CLASS_GROUP: u32 = 0x299b_2d1b;
pub const CLASS_DIRECTORY: u32 = 0x499b_23fe;
/// An object's CRC covers its id and at most this many bytes after it.
pub const CRC_MAX: usize = 250_000;

/// Records that are not saved state, by type, each with the reason.
pub const NOT_COMPARED: [(u32, &str); 2] = [
    (0x8a24_82b9, "region view thumbnails: images the renderer draws when the city is saved"),
    (0xe86b_1eef, "DBPF directory: which records the writer compressed, and their sizes"),
];

/// Names for the loose records a report can show.
const RECORD_NAMES: [(u32, &str); 4] = [
    (0x49dd_6f4c, "app record"),
    (0xa9c8_647c, "3D view record"),
    (0x8a91_e7e0, "terrain vertex properties"),
    (0xca02_7edb, "regional city"),
];

/// The automata classes `ComDirector::class_table` does not list.
const AUTOMATA_NAMES: [(u32, &str); 9] = [
    (automata::CLSID_AUTOMATA_GENERATOR, "cSC4AutomataGenerator"),
    (automata::CLSID_AUTOMATA_ATTRACTOR, "cSC4AutomataAttractor"),
    (automata::CLSID_AUTOMATA_CONTROLLER_MANAGER, "cSC4AutomataControllerManager"),
    (automata::CLSID_PEDESTRIAN, "cSC4Pedestrian"),
    (automata::CLSID_HELICOPTER, "cSC4Helicopter"),
    (automata::CLSID_WATERCRAFT_MANAGER, "cSC4WatercraftManager"),
    (automata::CLSID_VEHICLE_MANAGER, "cSC4VehicleManager"),
    (automata::CLSID_PEDESTRIAN_MANAGER, "cSC4PedestrianManager"),
    (automata::CLSID_AIRCRAFT_MANAGER, "cSC4AircraftManager"),
];

/// The class name a report shows for a class id, `?` when no table lists it.
pub fn class_name(clsid: u32) -> &'static str {
    avenue::com_director::class_table()
        .iter()
        .find(|e| e.clsid == clsid)
        .map(|e| e.class_name)
        .or_else(|| AUTOMATA_NAMES.iter().find(|(c, _)| *c == clsid).map(|(_, n)| *n))
        .unwrap_or("?")
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

fn hash_of(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// One object of a class stream: its class, its id (the writer's address) and the bytes after the header.
pub struct Object {
    pub clsid: u32,
    pub id: u64,
    pub body: Vec<u8>,
}

/// A save split into its loose records and the objects of its class streams.
pub struct Save {
    pub records: BTreeMap<TGI, Vec<u8>>,
    pub objects: Vec<Object>,
    /// Objects whose stored CRC is not the CRC of their id and body.
    pub bad_crc: Vec<String>,
}

/// What a report calls the two saves: `a` and `b` in a byte window, `only_a` and `only_b` after "only in".
#[derive(Clone, Copy, Debug)]
pub struct Sides {
    pub a: &'static str,
    pub b: &'static str,
    pub only_a: &'static str,
    pub only_b: &'static str,
}

/// The original's save (`a`) against the port's (`b`).
pub const ORIGINAL_AND_PORT: Sides =
    Sides { a: "original", b: "port", only_a: "the original", only_b: "the port's save" };

/// A city's save (`a`) against the save of the same city after it was loaded back (`b`).
pub const BEFORE_AND_AFTER_RELOAD: Sides =
    Sides { a: "before", b: "after", only_a: "the first save", only_b: "the save after the reload" };

/// Every record of a DBPF file, decompressed, by type, group and instance.
fn records<R: Read + Seek>(f: &mut R, name: &str) -> Result<BTreeMap<TGI, Vec<u8>>, String> {
    let dbpf = DBPF::read(f).map_err(|e| format!("{name}: not a DBPF file: {e}"))?;
    let mut out = BTreeMap::new();
    for e in &dbpf.entries {
        let bytes = dbpf.read_entry(f, e).map_err(|err| format!("{name}: record {:?}: {err}", e.tgi))?;
        out.insert(e.tgi, bytes);
    }
    Ok(out)
}

/// Reads a save file (see [`parse`]).
pub fn read_save(path: &Path) -> Result<Save, String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&mut f, &path.display().to_string())
}

/// A save held in memory (see [`parse`]).
pub fn save_from_bytes(bytes: &[u8], name: &str) -> Result<Save, String> {
    parse(&mut Cursor::new(bytes), name)
}

/// Reads a save and takes apart the class streams the class directory lists (format `u32 1, u32 class count, s32
/// object count`, then `u32 class id, u32 objects` per class). `name` names the save in errors.
pub fn parse<R: Read + Seek>(f: &mut R, name: &str) -> Result<Save, String> {
    let mut records = records(f, name)?;
    let dir_key = TGI { type_id: CLASS_DIRECTORY, group_id: CLASS_GROUP, instance_id: 0 };
    let dir = records.get(&dir_key).ok_or_else(|| format!("{name}: no class directory"))?.clone();
    let classes = if dir.len() >= 12 { u32_at(&dir, 4) as usize } else { 0 };
    if dir.len() < 12 + 8 * classes {
        return Err(format!("{name}: class directory of {} bytes for {classes} classes", dir.len()));
    }
    let mut objects = Vec::new();
    let mut bad_crc = Vec::new();
    for k in 0..classes {
        let clsid = u32_at(&dir, 12 + 8 * k);
        let Some(s) = records.remove(&TGI { type_id: clsid, group_id: CLASS_GROUP, instance_id: 0 }) else {
            continue;
        };
        let mut p = 0;
        while p < s.len() {
            let size = if p + 16 <= s.len() { u32_at(&s, p) as usize } else { 0 };
            if size < 16 || p + size > s.len() {
                return Err(format!("{name}: class {clsid:08x}: bad object header at {p}"));
            }
            let id = u64_at(&s, p + 8);
            let crc_end = p + 8 + (size - 8).min(CRC_MAX);
            if framework::crc32(&s[p + 8..crc_end]) != u32_at(&s, p + 4) {
                bad_crc.push(format!("{clsid:08x} {} object at {p}", class_name(clsid)));
            }
            objects.push(Object { clsid, id, body: s[p + 16..p + size].to_vec() });
            p += size;
        }
    }
    Ok(Save { records, objects, bad_crc })
}

/// The references in `bytes`: an object's id followed by that object's class id, as (offset, object index).
fn find_refs(bytes: &[u8], ids: &HashMap<u64, usize>, objects: &[Object]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 12 <= bytes.len() {
        if let Some(&t) = ids.get(&u64_at(bytes, i))
            && u32_at(bytes, i + 8) == objects[t].clsid
        {
            out.push((i, t));
            i += 12;
        } else {
            i += 1;
        }
    }
    out
}

/// A save's object graph: the references of each object and of each loose record, and two colours per object.
/// `local` hashes the class and the body with the referenced ids zeroed. `deep` hashes the whole graph the object
/// reaches; equal colours mean equal graphs in both saves.
struct Graph {
    refs: Vec<Vec<(usize, usize)>>,
    record_refs: BTreeMap<TGI, Vec<(usize, usize)>>,
    layouts: Vec<Layout>,
    local: Vec<u64>,
    deep: Vec<u64>,
}

/// An object's references split into those of its fixed part (in order) and the entries of its unordered lists.
struct Layout {
    fixed: Vec<usize>,
    entries: Vec<ListEntry>,
}

/// One entry of an unordered list: the hash of its bytes (references zeroed) and the objects its references reach.
struct ListEntry {
    bytes: u64,
    targets: Vec<usize>,
}

/// An object's own colour: its class and bytes with the references zeroed, the entries of its unordered lists taken
/// as a set. Also returns its [`Layout`].
fn local_colour(o: &Object, refs: &[(usize, usize)]) -> (u64, Layout) {
    let body = zeroed(&o.body, refs);
    let Some(lists) = unordered_entries(o.clsid, &o.body) else {
        let layout = Layout { fixed: refs.iter().map(|&(_, t)| t).collect(), entries: Vec::new() };
        return (hash_of((o.clsid, body)), layout);
    };
    let inside = |at: usize| lists.iter().any(|(_, r)| r.contains(&at));
    let fixed_bytes: Vec<u8> = body.iter().enumerate().filter(|&(i, _)| !inside(i)).map(|(_, &b)| b).collect();
    let entries: Vec<ListEntry> = lists
        .iter()
        .map(|(list, r)| ListEntry {
            bytes: hash_of((list, &body[r.clone()])),
            targets: refs.iter().filter(|(at, _)| r.contains(at)).map(|&(_, t)| t).collect(),
        })
        .collect();
    let mut set: Vec<u64> = entries.iter().map(|e| e.bytes).collect();
    set.sort_unstable();
    let fixed = refs.iter().filter(|(at, _)| !inside(*at)).map(|&(_, t)| t).collect();
    (hash_of((o.clsid, fixed_bytes, set)), Layout { fixed, entries })
}

/// The next deep colour of an object: its colour, the colours its fixed part reaches in order, and the set of its
/// list entries, each with the colours it reaches.
fn deep_colour(colour: u64, layout: &Layout, deep: &[u64]) -> u64 {
    let fixed: Vec<u64> = layout.fixed.iter().map(|&t| deep[t]).collect();
    let mut set: Vec<u64> = layout
        .entries
        .iter()
        .map(|e| hash_of((e.bytes, e.targets.iter().map(|&t| deep[t]).collect::<Vec<_>>())))
        .collect();
    set.sort_unstable();
    hash_of((colour, fixed, set))
}

/// The entries of the lists a class writes from a hash map keyed by object address, as (list, byte range of the
/// entry); None for other classes and for a body that does not parse as the class writes it.
fn unordered_entries(clsid: u32, body: &[u8]) -> Option<Vec<(u8, Range<usize>)>> {
    let mut w = Walk { body, at: 0 };
    let entries = match clsid {
        automata::CLSID_AUTOMATA_CONTROLLER_MANAGER => controller_manager_entries(&mut w)?,
        avenue::traffic_network_map::TNM_GZCLSID => traffic_network_map_entries(&mut w)?,
        _ => return None,
    };
    (w.at == body.len()).then_some(entries)
}

/// `AutomataControllerManager` writes version u16, the clock reference, two times (f32 hour, i16 day), then its
/// controllers by occupant (occupant reference, u32 count, the controllers) and its queues by occupant (occupant
/// reference, u32 count, the automata, two 3-float vectors, a u8 flag), each list after its u32 length; both maps
/// are keyed by the occupant's address.
fn controller_manager_entries(w: &mut Walk) -> Option<Vec<(u8, Range<usize>)>> {
    w.skip(2)?;
    w.reference()?;
    w.skip(12)?;
    let mut out = Vec::new();
    for (list, tail) in [(0u8, 0usize), (1, 25)] {
        for _ in 0..w.u32()? {
            let start = w.at;
            w.reference()?;
            w.references()?;
            w.skip(tail)?;
            out.push((list, start..w.at));
        }
    }
    Some(out)
}

/// `TrafficNetworkMap` writes version u16, the cell count u32 and its tiles after their u32 count: each the cell
/// index, the occupant reference, the lane ticks (u32 count of layers, each the layer index, a u32 count and that
/// many key u32 and tick f32 pairs), the automata references after their u32 count, a u8 flag, three u32 masks, four
/// rows of an f32 and four u16, a u16 0 and the trip frequencies after their u32 count (i32, f32, u16 each). Then its
/// intersections (occupant reference, u8 flag, the automata references after their u32 count, four edges of a u32
/// type, a u8 light state and three f32 times), its unusable roads (u32 cell key, the occupant references after their
/// u32 count), the visible rectangle (four i32), the street and avenue light cycles (f32 and u8 each) and its train
/// junctions (occupant reference, four edges of the u32 keys after their u32 count and a u16 index). The
/// intersections and the train junctions are hash maps keyed by the occupant's address.
fn traffic_network_map_entries(w: &mut Walk) -> Option<Vec<(u8, Range<usize>)>> {
    w.skip(2 + 4)?;
    for _ in 0..w.u32()? {
        w.skip(4)?;
        w.reference()?;
        for _ in 0..w.u32()? {
            w.skip(4)?;
            let ticks = w.u32()?;
            w.skip_each(ticks, 8)?;
        }
        w.references()?;
        w.skip(1 + 3 * 4 + 4 * (4 + 4 * 2) + 2)?;
        let trips = w.u32()?;
        w.skip_each(trips, 10)?;
    }
    let mut out = Vec::new();
    for _ in 0..w.u32()? {
        let start = w.at;
        w.reference()?;
        w.skip(1)?;
        w.references()?;
        w.skip(4 * (4 + 1 + 3 * 4))?;
        out.push((0, start..w.at));
    }
    for _ in 0..w.u32()? {
        w.skip(4)?;
        w.references()?;
    }
    w.skip(4 * 4 + 2 * (4 + 1))?;
    for _ in 0..w.u32()? {
        let start = w.at;
        w.reference()?;
        for _ in 0..4 {
            let keys = w.u32()?;
            w.skip_each(keys, 4)?;
            w.skip(2)?;
        }
        out.push((1, start..w.at));
    }
    Some(out)
}

/// A reader over an object body for [`unordered_entries`]; each step returns None when it would pass the end.
struct Walk<'a> {
    body: &'a [u8],
    at: usize,
}

impl Walk<'_> {
    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n).filter(|&end| end <= self.body.len())?;
        Some(())
    }

    /// Skips `count` items of `size` bytes each.
    fn skip_each(&mut self, count: u32, size: usize) -> Option<()> {
        self.skip(usize::try_from(count).ok()?.checked_mul(size)?)
    }

    fn u32(&mut self) -> Option<u32> {
        let v = u32::from_le_bytes(self.body.get(self.at..self.at.checked_add(4)?)?.try_into().ok()?);
        self.at += 4;
        Some(v)
    }

    /// A reference: an id (8 bytes), then the class id when the id is not 0.
    fn reference(&mut self) -> Option<()> {
        let null = self.body.get(self.at..self.at.checked_add(8)?)?.iter().all(|&b| b == 0);
        self.skip(if null { 8 } else { 12 })
    }

    /// A u32 count, then that many references.
    fn references(&mut self) -> Option<()> {
        for _ in 0..self.u32()? {
            self.reference()?;
        }
        Some(())
    }
}

/// Colours both saves together (colour refinement, run until the partition of all objects stops splitting).
fn graphs(saves: [&Save; 2]) -> [Graph; 2] {
    let mut out = saves.map(|s| {
        let ids: HashMap<u64, usize> = s.objects.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
        let refs: Vec<_> = s.objects.iter().map(|o| find_refs(&o.body, &ids, &s.objects)).collect();
        let record_refs = s.records.iter().map(|(k, b)| (*k, find_refs(b, &ids, &s.objects))).collect();
        let (local, layouts): (Vec<u64>, Vec<Layout>) =
            s.objects.iter().zip(&refs).map(|(o, r)| local_colour(o, r)).unzip();
        Graph { refs, record_refs, layouts, deep: local.clone(), local }
    });
    let distinct = |g: &[Graph; 2]| g.iter().flat_map(|g| g.deep.iter()).collect::<HashSet<_>>().len();
    let mut count = distinct(&out);
    for _ in 0..10_000 {
        let next: Vec<Vec<u64>> = out
            .iter()
            .map(|g| g.deep.iter().zip(&g.layouts).map(|(&c, l)| deep_colour(c, l, &g.deep)).collect())
            .collect();
        for (g, n) in out.iter_mut().zip(next) {
            g.deep = n;
        }
        let n = distinct(&out);
        if n == count {
            break;
        }
        count = n;
    }
    out
}

/// `bytes` with each reference replaced by the deep colour of the object it reaches.
fn canonical(bytes: &[u8], refs: &[(usize, usize)], g: &Graph) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, t) in refs {
        out[at..at + 8].copy_from_slice(&g.deep[t].to_le_bytes());
    }
    out
}

/// `bytes` with the id of each reference zeroed (the class id after it stays).
fn zeroed(bytes: &[u8], refs: &[(usize, usize)]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, _) in refs {
        out[at..at + 8].fill(0);
    }
    out
}

/// The first differing offset and a few bytes around it on both sides.
fn first_difference(a: &[u8], b: &[u8], sides: Sides) -> String {
    let at = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let window = |s: &[u8]| {
        let from = at.saturating_sub(4).min(s.len());
        let to = (at + 12).min(s.len());
        s[from..to].iter().fold(String::new(), |mut out, x| {
            let _ = write!(out, "{x:02x}");
            out
        })
    };
    format!(
        "{} vs {} bytes, first difference at {at}: {} {} {} {} (from {})",
        a.len(),
        b.len(),
        sides.a,
        window(a),
        sides.b,
        window(b),
        at.saturating_sub(4)
    )
}

/// Pops one index with the given colour from `pool`, if any.
fn take(pool: &mut HashMap<u64, Vec<usize>>, colour: u64) -> bool {
    pool.get_mut(&colour).and_then(Vec::pop).is_some()
}

/// The objects of `xs` (by index) that have no partner with the same colour in `ys`, and the partners left over.
fn unmatched(xs: &[usize], ys: &[usize], cx: &[u64], cy: &[u64]) -> (Vec<usize>, Vec<usize>) {
    let mut pool: HashMap<u64, Vec<usize>> = HashMap::new();
    for &y in ys {
        pool.entry(cy[y]).or_default().push(y);
    }
    let left: Vec<usize> = xs.iter().copied().filter(|&x| !take(&mut pool, cx[x])).collect();
    // order-free: sorted right after.
    let mut rest: Vec<usize> = pool.into_values().flatten().collect();
    rest.sort_unstable();
    (left, rest)
}

/// One line per difference between the expected save `a` and the save `b` under test.
pub fn differences(a: &Save, b: &Save, sides: Sides) -> Vec<String> {
    difference_list(a, b, sides).into_iter().map(|d| d.line).collect()
}

/// One difference of [`differences`]: `own` when the record's or the class's own bytes differ (or one side lacks
/// it), not only what its references reach.
struct Difference {
    own: bool,
    line: String,
}

fn difference_list(a: &Save, b: &Save, sides: Sides) -> Vec<Difference> {
    let [ga, gb] = graphs([a, b]);
    let mut out = Vec::new();
    let keys: BTreeSet<&TGI> = a.records.keys().chain(b.records.keys()).collect();
    for k in keys {
        if NOT_COMPARED.iter().any(|(t, _)| *t == k.type_id) {
            continue;
        }
        let name = RECORD_NAMES.iter().find(|(t, _)| *t == k.type_id).map_or("", |(_, n)| *n);
        let key = format!("record {:08x} {:08x} {:08x} {name}", k.type_id, k.group_id, k.instance_id);
        match (a.records.get(k), b.records.get(k)) {
            (Some(x), Some(y)) => {
                let (rx, ry) = (&ga.record_refs[k], &gb.record_refs[k]);
                if canonical(x, rx, &ga) != canonical(y, ry, &gb) {
                    let (x, y) = (zeroed(x, rx), zeroed(y, ry));
                    if x == y {
                        let line = format!("{key}: own bytes equal, its references reach a difference");
                        out.push(Difference { own: false, line });
                    } else {
                        let line = format!("{key}: {}", first_difference(&x, &y, sides));
                        out.push(Difference { own: true, line });
                    }
                }
            }
            (Some(x), None) => {
                let line = format!("{key}: only in {} ({} bytes)", sides.only_a, x.len());
                out.push(Difference { own: true, line });
            }
            (None, Some(y)) => {
                let line = format!("{key}: only in {} ({} bytes)", sides.only_b, y.len());
                out.push(Difference { own: true, line });
            }
            (None, None) => {}
        }
    }
    let by_class = |s: &Save| {
        let mut m: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (i, o) in s.objects.iter().enumerate() {
            m.entry(o.clsid).or_default().push(i);
        }
        m
    };
    let (ca, cb) = (by_class(a), by_class(b));
    let classes: BTreeSet<u32> = ca.keys().chain(cb.keys()).copied().collect();
    let none = Vec::new();
    for c in classes {
        let (xs, ys) = (ca.get(&c).unwrap_or(&none), cb.get(&c).unwrap_or(&none));
        let (left_a, left_b) = unmatched(xs, ys, &ga.deep, &gb.deep);
        if left_a.is_empty() && left_b.is_empty() {
            continue;
        }
        // Objects whose own bytes match but whose references reach something that differs.
        let (own_a, own_b) = unmatched(&left_a, &left_b, &ga.local, &gb.local);
        let mut line = format!(
            "class {c:08x} {}: {} vs {} objects; own bytes differ in {} vs {}, {} more reach a difference",
            class_name(c),
            xs.len(),
            ys.len(),
            own_a.len(),
            own_b.len(),
            left_a.len() - own_a.len()
        );
        if let Some(&x) = own_a.first() {
            let bx = zeroed(&a.objects[x].body, &ga.refs[x]);
            // The closest object of `b`: same size first, then the longest common prefix.
            let best = own_b
                .iter()
                .take(4000)
                .map(|&y| zeroed(&b.objects[y].body, &gb.refs[y]))
                .max_by_key(|by| (by.len() == bx.len(), bx.iter().zip(by).take_while(|(p, q)| p == q).count()));
            if let Some(by) = best {
                let _ = write!(line, "; e.g. {}", first_difference(&bx, &by, sides));
            }
        }
        let own = !own_a.is_empty() || !own_b.is_empty();
        out.push(Difference { own, line });
    }
    out
}

/// The save -> reload -> save check: every difference between the save a city was loaded from (`before`) and its
/// save after the reload (`after`), wrong object CRCs of either save first, then the records and classes whose own
/// bytes differ, then those that only reach a difference through their references. Empty when both hold the same
/// state.
pub fn reload_differences(before: &Path, after: &Path) -> Result<Vec<String>, String> {
    let (a, b) = (read_save(before)?, read_save(after)?);
    let mut out: Vec<String> = a.bad_crc.iter().map(|o| format!("bad CRC in the first save: {o}")).collect();
    out.extend(b.bad_crc.iter().map(|o| format!("bad CRC after the reload: {o}")));
    let (own, reached): (Vec<Difference>, Vec<Difference>) =
        difference_list(&a, &b, BEFORE_AND_AFTER_RELOAD).into_iter().partition(|d| d.own);
    out.extend(own.into_iter().chain(reached).map(|d| d.line));
    Ok(out)
}

/// [`reload_differences`] as one line naming the count and the first `shown`; None when there is none.
pub fn reload_diff(before: &Path, after: &Path, shown: usize) -> Result<Option<String>, String> {
    let mut out = reload_differences(before, after)?;
    if out.is_empty() {
        return Ok(None);
    }
    let n = out.len();
    out.truncate(shown);
    Ok(Some(format!("{n} difference(s): {}", out.join(" | "))))
}

#[cfg(test)]
mod tests;
