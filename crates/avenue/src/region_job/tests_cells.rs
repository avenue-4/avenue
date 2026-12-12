//! The network cells a region job's snapshot carries, read from city saves written with the engine's own network
//! occupant writers, and the region input bound on real-size folders.

use std::cell::RefCell;
use std::fs;
use std::io::Cursor;
use std::rc::Rc;

use av_iface::gz::{OStream, Serializable, VariantInterface};
use av_mods::REGION_JOB_INPUT_BYTES;
use av_mods::site::RegionJobHost;
use av_networks::network_occupant::{AddOnPart, NetworkOccupant};
use av_networks::network_occupant_com::NetworkOccupantCom;
use av_networks::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom;
use avenue_mod_api::region_job::{CityNetworkCells, RegionNetworkCell};
use framework::{EngineString, Object};
use persist::dbpf::TGI;
use persist::dbpf_writer::DBPFWriter;

use super::network_cells::{
    APP_LOAD_SAVE_VERSION_KEY, CLASS_BRIDGE, CLASS_DIRECTORY, CLASS_GROUP, CLASS_PIECE, CLASS_PREBUILT,
};
use super::*;

/// An output stream that keeps the little-endian bytes of what the engine writes.
#[derive(Default)]
struct Bytes(RefCell<Vec<u8>>);

impl Bytes {
    fn put(&self, bytes: &[u8]) -> bool {
        self.0.borrow_mut().extend_from_slice(bytes);
        true
    }
}

impl Object for Bytes {}

impl OStream for Bytes {
    fn flush(&self) {}
    fn set_sint8(&self, v: i8) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint8(&self, v: u8) -> bool {
        self.put(&[v])
    }
    fn set_sint16(&self, v: i16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint16(&self, v: u16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint64(&self, v: i64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint64(&self, v: u64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_float32(&self, v: f32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_float64(&self, v: f64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_rz_char_str(&self, _value: &std::ffi::CStr) -> u32 {
        0
    }
    fn set_gz_str(&self, _value: &EngineString) -> bool {
        false
    }
    fn set_gz_serializable(&self, _value: &dyn Serializable) -> bool {
        false
    }
    fn set_void(&self, value: &[u8]) -> bool {
        self.put(value)
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _variant: Option<&Rc<dyn VariantInterface>>) {}
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        None
    }
}

/// A piece the test places: its cell corner, its network flags and its (type, edge config) pairs, primary first.
struct Piece {
    cell: (f32, f32),
    flags: u32,
    edges: &'static [(u32, u32)],
    add_ons: usize,
}

/// Shapes the engine's occupant `net` as `piece`.
fn shape(net: &NetworkOccupant, piece: &Piece) {
    {
        let mut vertices = net.vertices.borrow_mut();
        let (x, z) = (piece.cell.0 * 16.0, piece.cell.1 * 16.0);
        let corners = [(x, z), (x + 16.0, z), (x + 16.0, z + 16.0), (x, z + 16.0)];
        for (vertex, (cx, cz)) in vertices.iter_mut().zip(corners) {
            vertex.pos = [cx, 270.5, cz];
            vertex.color = [255; 4];
        }
    }
    net.network_flag.set(net.network_flag.get() | piece.flags);
    for &(network, config) in piece.edges {
        net.set_edge_types_flag(network, config);
    }
    net.add_on_parts.borrow_mut().resize(piece.add_ons, AddOnPart::default());
}

/// What the engine itself says of the occupant `net`: its occupied cell and, per network type it carries, its edges
/// (one bit per side whose edge byte is set, west first).
fn engine_cells(net: &NetworkOccupant, piece: &Piece) -> Vec<RegionNetworkCell> {
    let (mut x, mut z) = (0, 0);
    net.get_occupied_cell(&mut x, &mut z);
    piece
        .edges
        .iter()
        .map(|&(network, _)| {
            let config = net.get_edge_types_flag(network).to_le_bytes();
            let edges = (0..4).filter(|&side| config[side] != 0).fold(0u8, |bits, side| bits | 1 << side);
            RegionNetworkCell { x, z, network: u8::try_from(network).expect("small"), edges }
        })
        .collect()
}

/// A class stream of objects (`size u32, crc u32, id u64, body`, the 64-bit layout of save version 66 and later).
fn class_stream(bodies: &[Vec<u8>]) -> Vec<u8> {
    let mut stream = Vec::new();
    for (id, body) in bodies.iter().enumerate() {
        let size = u32::try_from(16 + body.len()).expect("small");
        stream.extend_from_slice(&size.to_le_bytes());
        stream.extend_from_slice(&0u32.to_le_bytes());
        stream.extend_from_slice(&(id as u64 + 1).to_le_bytes());
        stream.extend_from_slice(body);
    }
    stream
}

/// A city save holding `streams` (class id, objects) behind a class directory and a save version record.
fn city_save(streams: &[(u32, Vec<Vec<u8>>)]) -> Vec<u8> {
    let mut writer = DBPFWriter::new();
    let mut out = Cursor::new(Vec::new());
    let (vt, vg, vi) = APP_LOAD_SAVE_VERSION_KEY;
    let version = TGI { type_id: vt, group_id: vg, instance_id: vi };
    writer.write_record(&mut out, version, &66u32.to_le_bytes()).expect("written");
    let mut directory = vec![0u8; 4];
    directory.extend_from_slice(&u32::try_from(streams.len()).expect("small").to_le_bytes());
    directory.extend_from_slice(&0u32.to_le_bytes());
    for (class, bodies) in streams {
        directory.extend_from_slice(&class.to_le_bytes());
        directory.extend_from_slice(&u32::try_from(bodies.len()).expect("small").to_le_bytes());
        let key = TGI { type_id: *class, group_id: CLASS_GROUP, instance_id: 0 };
        writer.write_record(&mut out, key, &class_stream(bodies)).expect("written");
    }
    let key = TGI { type_id: CLASS_DIRECTORY, group_id: CLASS_GROUP, instance_id: 0 };
    writer.write_record(&mut out, key, &directory).expect("written");
    writer.flush(&mut out).expect("flushed");
    out.into_inner()
}

/// One road running west-east with an add-on part, one rail north-south, one road crossed by a street, and one
/// prebuilt road piece, written by the engine's network occupant classes; plus what the engine says each holds.
fn engine_city() -> (Vec<u8>, Vec<RegionNetworkCell>) {
    const ROAD: u32 = 0;
    const RAIL: u32 = 1;
    const STREET: u32 = 3;
    const WEST_EAST: u32 = 0x0002_0002;
    const NORTH_SOUTH: u32 = 0x0100_0100;
    let pieces = [
        Piece { cell: (3.0, 5.0), flags: 1 << ROAD, edges: &[(ROAD, WEST_EAST)], add_ons: 1 },
        Piece { cell: (4.0, 6.0), flags: 1 << RAIL, edges: &[(RAIL, NORTH_SOUTH)], add_ons: 0 },
        Piece {
            cell: (7.0, 2.0),
            flags: 1 << ROAD | 1 << STREET,
            edges: &[(ROAD, WEST_EAST), (STREET, NORTH_SOUTH)],
            add_ons: 0,
        },
    ];
    let mut expected = Vec::new();
    let mut plain = Vec::new();
    for piece in &pieces {
        let occupant = NetworkOccupantCom::new();
        shape(&occupant.net, piece);
        expected.extend(engine_cells(&occupant.net, piece));
        let out = Bytes::default();
        assert!(Serializable::write(&*occupant, &out), "the engine writes the piece");
        plain.push(out.0.into_inner());
    }
    let prebuilt_piece = Piece { cell: (10.0, 11.0), flags: 1 << ROAD, edges: &[(ROAD, 0x0202_0202)], add_ons: 0 };
    let prebuilt = NetworkOccupantWithPreBuiltModelCom::new_pre_built();
    shape(&prebuilt.net, &prebuilt_piece);
    expected.extend(engine_cells(&prebuilt.net, &prebuilt_piece));
    let out = Bytes::default();
    assert!(Serializable::write(&*prebuilt, &out), "the engine writes the prebuilt piece");
    let save = city_save(&[(CLASS_PIECE, plain), (CLASS_PREBUILT, vec![out.0.into_inner()])]);
    expected.sort_by_key(|c| (c.z, c.x, c.network, c.edges));
    (save, expected)
}

/// Behaviour: a city save's network pieces (plain and prebuilt, a crossing giving one cell per network type) reach
/// the snapshot as the cells, network types and edges the engine's own occupants report for what they wrote; a
/// game save with no network gives an empty list; a file that is no game save (no class directory, or not a DBPF)
/// gives no entry, so a guest can tell "no network" from "not read". Why: a converter needs every city's network,
/// and only the host can read the engine's records.
#[test]
fn city_saves_carry_the_network_cells_the_engine_wrote() {
    let (save, expected) = engine_city();
    assert_eq!(expected.len(), 5, "road, rail, road and street on one cell, prebuilt road");
    let root = tempfile::tempdir().expect("a temp folder");
    let regions = root.path().join("Regions");
    let region = regions.join("Net");
    fs::create_dir_all(&region).expect("made");
    fs::write(region.join("City - Built.sc4"), &save).expect("written");
    fs::write(region.join("City - Empty.SC4"), city_save(&[])).expect("written");
    fs::write(region.join("City - Raw.sc4"), b"not a save").expect("written");
    let mut bare = DBPFWriter::new();
    let mut bare_out = Cursor::new(Vec::new());
    bare.flush(&mut bare_out).expect("flushed");
    fs::write(region.join("City - Bare.sc4"), bare_out.into_inner()).expect("written");
    fs::write(region.join("config.bmp"), city_save(&[])).expect("written");
    let snapshot = RegionFolders::new(Some(regions)).pack("Net").expect("the region packs");
    assert_eq!(snapshot.files.len(), 5, "every file is still packed");
    assert_eq!(
        snapshot.cities,
        [
            CityNetworkCells { file: "City - Built.sc4".into(), cells: expected },
            CityNetworkCells { file: "City - Empty.SC4".into(), cells: Vec::new() },
        ]
    );
}

/// Behaviour: the bridge stream is read like the prebuilt one (a bridge is written by the prebuilt writer), and a
/// damaged network object leaves its city out entirely rather than handing a guest part of its network.
#[test]
fn bridges_count_and_a_damaged_network_leaves_the_city_out() {
    let piece = Piece { cell: (1.0, 2.0), flags: 1, edges: &[(0, 0x0000_0202)], add_ons: 0 };
    let bridge = NetworkOccupantWithPreBuiltModelCom::new_bridge();
    shape(&bridge.net, &piece);
    let out = Bytes::default();
    assert!(Serializable::write(&*bridge, &out), "the engine writes the bridge");
    let body = out.0.into_inner();
    let cells = network_cells::city_network_cells(&city_save(&[(CLASS_BRIDGE, vec![body.clone()])]));
    assert_eq!(cells, Some(engine_cells(&bridge.net, &piece)));
    let cut = body[..body.len() / 2].to_vec();
    assert_eq!(network_cells::city_network_cells(&city_save(&[(CLASS_BRIDGE, vec![body, cut])])), None);
}

/// Behaviour: a region over a plain job's 1 MiB input packs whole under the region bound; one over the region bound
/// is refused by name from the files' sizes, before any file is read (the oversized file here is sparse).
#[test]
fn a_real_size_region_packs_and_one_over_the_region_bound_is_refused_unread() {
    let root = tempfile::tempdir().expect("a temp folder");
    let regions = root.path().join("Regions");
    fs::create_dir_all(regions.join("Real")).expect("made");
    let big: Vec<u8> = (0..3 << 20).map(|i: u32| (i % 253) as u8).collect();
    fs::write(regions.join("Real").join("City - Big.sc4"), &big).expect("written");
    let mut host = RegionFolders::new(Some(regions.clone()));
    let snapshot = host.pack("Real").expect("a 3 MiB region packs");
    assert_eq!(snapshot.files.len(), 1);
    assert!(snapshot.files[0].bytes == big, "the whole file");
    fs::create_dir_all(regions.join("Huge")).expect("made");
    let huge = fs::File::create(regions.join("Huge").join("City - Huge.sc4")).expect("made");
    huge.set_len(REGION_JOB_INPUT_BYTES as u64 + 1).expect("sparse");
    let refused = host.pack("Huge").unwrap_err();
    assert!(refused.contains(&format!("over the {REGION_JOB_INPUT_BYTES} byte region job input cap")), "{refused}");
}
