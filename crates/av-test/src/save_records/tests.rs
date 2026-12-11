use super::*;

/// A class id of a class stream and one of a loose simulator record, for the synthetic saves.
const LOTS: u32 = 0xc97f_987c;
const SIM: (u32, u32, u32) = (0x0990_c005, 0x1234_5678, 0);
const THUMBNAIL: (u32, u32, u32) = (0x8a24_82b9, 0x4a6f_8d39, 1);

/// One object of a class stream as the game's serializer writes it: size, CRC-32 of id and body, id, body.
fn object(id: u64, body: &[u8]) -> Vec<u8> {
    let mut crc_input = id.to_le_bytes().to_vec();
    crc_input.extend_from_slice(body);
    let mut o = Vec::new();
    o.extend_from_slice(&u32::try_from(16 + body.len()).unwrap().to_le_bytes());
    o.extend_from_slice(&framework::crc32(&crc_input).to_le_bytes());
    o.extend_from_slice(&id.to_le_bytes());
    o.extend_from_slice(body);
    o
}

/// A reference as `WriteSerializable` writes it: the object's id, then its class id.
fn reference(id: u64, clsid: u32) -> Vec<u8> {
    [id.to_le_bytes().as_slice(), &clsid.to_le_bytes()].concat()
}

/// The class directory record listing `classes` as (class id, object count).
fn class_directory(classes: &[(u32, u32)]) -> Vec<u8> {
    let mut d = Vec::new();
    for v in [1, u32::try_from(classes.len()).unwrap(), classes.iter().map(|c| c.1).sum()] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    for (c, n) in classes {
        d.extend_from_slice(&c.to_le_bytes());
        d.extend_from_slice(&n.to_le_bytes());
    }
    d
}

/// One record of a synthetic save: (type, group, instance), its bytes, whether it is stored compressed.
type Entry = ((u32, u32, u32), Vec<u8>, bool);

/// A DBPF 1.0 file of `records`, with a DBPF directory record when any is compressed. Header: count at 36, index
/// offset at 40; index entries of 20 bytes.
fn dbpf(records: &[Entry]) -> Vec<u8> {
    let mut file = vec![0u8; 96];
    file[..4].copy_from_slice(b"DBPF");
    let mut index = Vec::new();
    let mut dir = Vec::new();
    for ((t, g, n), data, packed) in records {
        let stored = if *packed {
            let stream = framework::refpack::compress(data, false);
            let mut s = u32::try_from(stream.len() + 4).unwrap().to_le_bytes().to_vec();
            s.extend_from_slice(&stream);
            for v in [*t, *g, *n, u32::try_from(data.len()).unwrap()] {
                dir.extend_from_slice(&v.to_le_bytes());
            }
            s
        } else {
            data.clone()
        };
        index.push((*t, *g, *n, file.len(), stored.len()));
        file.extend_from_slice(&stored);
    }
    if !dir.is_empty() {
        index.push((0xe86b_1eef, 0xe86b_1eef, 0x286b_1f03, file.len(), dir.len()));
        file.extend_from_slice(&dir);
    }
    let at = file.len();
    for (t, g, n, off, size) in &index {
        for v in [*t, *g, *n, u32::try_from(*off).unwrap(), u32::try_from(*size).unwrap()] {
            file.extend_from_slice(&v.to_le_bytes());
        }
    }
    file[36..40].copy_from_slice(&u32::try_from(index.len()).unwrap().to_le_bytes());
    file[40..44].copy_from_slice(&u32::try_from(at).unwrap().to_le_bytes());
    file
}

/// A save with one class stream of lot objects (`objects` as (id, body), in stream order) and a simulator record.
fn save(objects: &[(u64, &[u8])], sim: Vec<u8>, packed: bool) -> Save {
    let stream: Vec<u8> = objects.iter().flat_map(|(id, body)| object(*id, body)).collect();
    let n = u32::try_from(objects.len()).unwrap();
    let file = dbpf(&[
        ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[(LOTS, n)]), false),
        ((LOTS, CLASS_GROUP, 0), stream, packed),
        (SIM, sim, !packed),
    ]);
    save_from_bytes(&file, "test save").expect("a readable save")
}

fn diff(a: &Save, b: &Save) -> Vec<String> {
    differences(a, b, BEFORE_AND_AFTER_RELOAD)
}

/// The same city written by two processes: other addresses as ids (so other CRCs and another object order) and as
/// the references to them, the other record compressed. Behaviour: no difference. Why: the game's serializer writes
/// an object's address as its id and in every reference to it, and orders a class stream's objects by that id
/// (`COMSerializer::SaveClassObjects`, `WriteSerializable`).
#[test]
fn addresses_crcs_and_object_order_are_not_differences() {
    let first = save(&[(0x7000_1000, b"lot A"), (0x7000_2000, b"lot B")], reference(0x7000_2000, LOTS), true);
    let second = save(&[(0x6100_0040, b"lot B"), (0x6100_0080, b"lot A")], reference(0x6100_0040, LOTS), false);
    assert!(first.bad_crc.is_empty() && second.bad_crc.is_empty());
    assert_eq!(diff(&first, &second), Vec::<String>::new());
}

/// Behaviour: a changed object body is reported with its class name. Why: everything but the addresses is city
/// state that a reload must keep.
#[test]
fn a_changed_body_is_a_difference() {
    let first = save(&[(0x7000_1000, b"lot A")], vec![], false);
    let second = save(&[(0x7000_1000, b"lot Z")], vec![], false);
    let d = diff(&first, &second);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(
        d[0].starts_with("class c97f987c cSC4LotBaseTextureOccupant: 1 vs 1 objects; own bytes differ in 1 vs 1"),
        "{d:?}"
    );
}

/// The simulator record points at lot A in the first save and at lot B in the second, with the same bytes at each
/// address. Behaviour: a difference of that record through its reference. Why: a reference counts as the object it
/// reaches, so the same address bytes can still mean another object.
#[test]
fn a_reference_to_another_object_is_a_difference() {
    let first = save(&[(0x7000_1000, b"lot A"), (0x7000_2000, b"lot B")], reference(0x7000_1000, LOTS), false);
    let second = save(&[(0x7000_1000, b"lot B"), (0x7000_2000, b"lot A")], reference(0x7000_1000, LOTS), false);
    let d = diff(&first, &second);
    assert_eq!(
        d,
        vec!["record 0990c005 12345678 00000000 : own bytes equal, its references reach a difference".to_string()]
    );
}

/// Behaviour: 8 bytes equal to an object id but not followed by its class id are data and are compared. Why: the
/// serializer writes a reference as id and class id; anything else is a value.
#[test]
fn an_id_without_its_class_id_is_compared_as_data() {
    let first = save(&[(0x7000_1000, b"lot A")], 0x7000_1000u64.to_le_bytes().to_vec(), false);
    let second = save(&[(0x6100_0040, b"lot A")], 0x6100_0040u64.to_le_bytes().to_vec(), false);
    let d = diff(&first, &second);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(
        d[0].starts_with("record 0990c005 12345678 00000000 : 8 vs 8 bytes, first difference at 0: before"),
        "{d:?}"
    );
}

/// Behaviour: a record only one save has is named with the side it is on. Why: a reload must not lose or add one.
#[test]
fn a_missing_record_is_a_difference() {
    let a = dbpf(&[((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[]), false), (SIM, b"x".to_vec(), false)]);
    let b = dbpf(&[((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[]), false)]);
    let (a, b) = (save_from_bytes(&a, "a").unwrap(), save_from_bytes(&b, "b").unwrap());
    assert_eq!(diff(&a, &b), vec!["record 0990c005 12345678 00000000 : only in the first save (1 bytes)".to_string()]);
}

/// Behaviour: thumbnails are not compared. Why: the renderer draws them when the city is saved; they are not
/// simulation state.
#[test]
fn thumbnails_are_not_compared() {
    let dir = || ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[]), false);
    let a = save_from_bytes(&dbpf(&[dir(), (THUMBNAIL, vec![1, 2, 3], false)]), "a").unwrap();
    let b = save_from_bytes(&dbpf(&[dir(), (THUMBNAIL, vec![9], false)]), "b").unwrap();
    assert!(diff(&a, &b).is_empty());
}

/// Behaviour: an object whose CRC is not the CRC-32 of its id and body is listed. Why: the original's loader
/// checks that CRC, so a wrong one is a broken save even when the bodies compare equal.
#[test]
fn a_wrong_crc_is_reported() {
    let mut stream = object(0x7000_1000, b"lot A");
    stream[4] ^= 1;
    let file = dbpf(&[
        ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[(LOTS, 1)]), false),
        ((LOTS, CLASS_GROUP, 0), stream, false),
    ]);
    let s = save_from_bytes(&file, "a").unwrap();
    assert_eq!(s.bad_crc, vec!["c97f987c cSC4LotBaseTextureOccupant object at 0".to_string()]);
}

/// Behaviour: a file that is not a DBPF, or a save without a class directory, is an error, not "no difference".
/// Why: a check that cannot read its input has not checked anything.
#[test]
fn an_unreadable_save_is_an_error() {
    assert!(save_from_bytes(b"nope", "a").is_err());
    assert!(save_from_bytes(&dbpf(&[(SIM, b"x".to_vec(), false)]), "a").is_err());
}

/// Behaviour: the reload check reads both files and names the count and the differences in one line, None when
/// equal. Why: the Lua invariant reports it as one failure line.
#[test]
fn reload_diff_reads_both_files() {
    let dir = std::env::temp_dir().join(format!("av-test-save-records-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |objects: &[(u64, &[u8])]| {
        let stream: Vec<u8> = objects.iter().flat_map(|(id, body)| object(*id, body)).collect();
        dbpf(&[
            ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[(LOTS, 1)]), false),
            ((LOTS, CLASS_GROUP, 0), stream, true),
        ])
    };
    let (a, b, c) = (dir.join("a.sc4"), dir.join("b.sc4"), dir.join("c.sc4"));
    std::fs::write(&a, file(&[(0x7000_1000, b"lot A")])).unwrap();
    std::fs::write(&b, file(&[(0x6100_0040, b"lot A")])).unwrap();
    std::fs::write(&c, file(&[(0x6100_0040, b"lot Z")])).unwrap();
    assert_eq!(reload_diff(&a, &b, 8), Ok(None));
    let d = reload_diff(&a, &c, 8).unwrap().expect("a difference");
    assert!(d.starts_with("1 difference(s): class c97f987c cSC4LotBaseTextureOccupant: 1 vs 1 objects"), "{d}");
    assert!(reload_diff(&a, &dir.join("missing.sc4"), 8).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A lot changes and the simulator record points at it. Behaviour: the lot's class comes first, the record that only
/// reaches it after. Why: the failure line shows the first few, and the objects whose own bytes changed are the
/// causes; what references them follows from them.
#[test]
fn reload_differences_list_own_bytes_first() {
    let dir = std::env::temp_dir().join(format!("av-test-save-records-order-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |body: &[u8]| {
        dbpf(&[
            ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[(LOTS, 1)]), false),
            ((LOTS, CLASS_GROUP, 0), object(0x7000_1000, body), false),
            (SIM, reference(0x7000_1000, LOTS), false),
        ])
    };
    let (a, b) = (dir.join("a.sc4"), dir.join("b.sc4"));
    std::fs::write(&a, file(b"lot A")).unwrap();
    std::fs::write(&b, file(b"lot Z")).unwrap();
    let d = reload_differences(&a, &b).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(d.len(), 2, "{d:?}");
    assert!(d[0].starts_with("class c97f987c"), "{d:?}");
    assert_eq!(d[1], "record 0990c005 12345678 00000000 : own bytes equal, its references reach a difference");
}

/// A save holding lot objects (id, body) and one controller manager listing `controllers` as (occupant id,
/// controller ids), all lots, in that order, with an empty queue list.
fn manager_save(lots: &[(u64, &[u8])], controllers: &[(u64, &[u64])]) -> Save {
    const MANAGER: u32 = automata::CLSID_AUTOMATA_CONTROLLER_MANAGER;
    let mut body = 1u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0; 8]);
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&u32::try_from(controllers.len()).unwrap().to_le_bytes());
    for (occupant, list) in controllers {
        body.extend(reference(*occupant, LOTS));
        body.extend_from_slice(&u32::try_from(list.len()).unwrap().to_le_bytes());
        for c in *list {
            body.extend(reference(*c, LOTS));
        }
    }
    body.extend_from_slice(&0u32.to_le_bytes());
    let stream: Vec<u8> = lots.iter().flat_map(|(id, b)| object(*id, b)).collect();
    let n = u32::try_from(lots.len()).unwrap();
    let file = dbpf(&[
        ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[(LOTS, n), (MANAGER, 1)]), false),
        ((LOTS, CLASS_GROUP, 0), stream, false),
        ((MANAGER, CLASS_GROUP, 0), object(0x7000_9000, &body), false),
    ]);
    save_from_bytes(&file, "manager save").expect("a readable save")
}

/// The same controllers listed by occupant in another order; then one occupant with another controller. Behaviour:
/// the order is not a difference, the other controller is. Why: `AutomataControllerManager::Write` walks hash
/// maps keyed by the occupant's address, so the order of its lists depends on the writing process.
#[test]
fn the_controller_managers_lists_are_compared_as_sets() {
    let lots: [(u64, &[u8]); 4] =
        [(0x7000_1000, b"lot A"), (0x7000_2000, b"lot B"), (0x7000_3000, b"lot C"), (0x7000_4000, b"lot D")];
    let first = manager_save(&lots, &[(0x7000_1000, &[0x7000_3000]), (0x7000_2000, &[0x7000_4000])]);
    let reordered = manager_save(&lots, &[(0x7000_2000, &[0x7000_4000]), (0x7000_1000, &[0x7000_3000])]);
    let swapped = manager_save(&lots, &[(0x7000_2000, &[0x7000_3000]), (0x7000_1000, &[0x7000_4000])]);
    assert_eq!(diff(&first, &reordered), Vec::<String>::new());
    let d = diff(&first, &swapped);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].starts_with("class ca14ca03 cSC4AutomataControllerManager: 1 vs 1 objects"), "{d:?}");
}

/// A save holding lot objects (id, body) and one traffic network map with no tiles that lists `intersections` as
/// (intersection occupant id, green time of its first edge), in that order.
fn network_map_save(lots: &[(u64, &[u8])], intersections: &[(u64, f32)]) -> Save {
    const MAP: u32 = avenue::traffic_network_map::TNM_GZCLSID;
    let mut body = 7u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0; 8]);
    body.extend_from_slice(&u32::try_from(intersections.len()).unwrap().to_le_bytes());
    for (occupant, green_time) in intersections {
        body.extend(reference(*occupant, LOTS));
        body.extend_from_slice(&[0; 5]);
        for edge in 0..4u32 {
            body.extend_from_slice(&edge.to_le_bytes());
            body.push(1);
            let time = if edge == 0 { *green_time } else { 6.0 };
            for v in [time, 6.0f32, 3.0] {
                body.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    body.extend_from_slice(&[0; 4 + 16 + 4 + 1 + 4 + 1 + 4]);
    let stream: Vec<u8> = lots.iter().flat_map(|(id, b)| object(*id, b)).collect();
    let n = u32::try_from(lots.len()).unwrap();
    let file = dbpf(&[
        ((CLASS_DIRECTORY, CLASS_GROUP, 0), class_directory(&[(LOTS, n), (MAP, 1)]), false),
        ((LOTS, CLASS_GROUP, 0), stream, false),
        ((MAP, CLASS_GROUP, 0), object(0x7000_9000, &body), false),
    ]);
    save_from_bytes(&file, "network map save").expect("a readable save")
}

/// The same intersections in another order; then the two intersections with their light timings swapped. Behaviour:
/// the order is not a difference, the timings are. Why: `TrafficNetworkMap::Write` walks its intersections from a
/// hash map keyed by the intersection occupant's address, so the order of that list depends on the writing process.
#[test]
fn the_traffic_network_maps_intersections_are_compared_as_a_set() {
    let lots: [(u64, &[u8]); 2] = [(0x7000_1000, b"lot A"), (0x7000_2000, b"lot B")];
    let first = network_map_save(&lots, &[(0x7000_1000, 6.0), (0x7000_2000, 1.2)]);
    let reordered = network_map_save(&lots, &[(0x7000_2000, 1.2), (0x7000_1000, 6.0)]);
    let swapped = network_map_save(&lots, &[(0x7000_1000, 1.2), (0x7000_2000, 6.0)]);
    assert_eq!(diff(&first, &reordered), Vec::<String>::new());
    let d = diff(&first, &swapped);
    assert_eq!(d.len(), 1, "{d:?}");
    assert!(d[0].starts_with("class 6a0f82b2 cSC4TrafficNetworkMap: 1 vs 1 objects"), "{d:?}");
}
